//! All manifest changes and publication run on the store writer. Hash only
//! sealed (offset == size) payloads, outside the writer, through an open fd.
use super::*;
use cloud_storage::{audit, quota, Connection};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self as disk, File},
    io::{Read, Seek, SeekFrom},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

const TTL: u64 = 7 * 86400;
const CHUNK: usize = 1024 * 1024;
static HASH: Semaphore = Semaphore::const_new(2);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    camera_uid: Option<String>,
    revision: Option<String>,
    size: u64,
    sha256: String,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Target {
    owner: i64,
    path: String,
    parent: u64,
    previous: Option<(u64, u64, i64, i64)>,
}

#[derive(Serialize, Deserialize)]
struct Upload {
    #[serde(default)]
    revision: Option<String>,
    uid: i64,
    grant: i64,
    sub: String,
    target: Target,
    size: u64,
    sha256: String,
    offset: u64,
    updated: u64,
    done: bool,
}

fn check(ok: bool) -> Result<()> {
    ensure!(ok, "upload conflict");
    Ok(())
}
fn directory(root: &Path) -> PathBuf {
    root.join(".resume-v1")
}
fn sync(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}
fn save(dir: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, value)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join(name))?;
    sync(dir)
}
fn destination(root: &Path, owner: i64, path: &str) -> Result<PathBuf> {
    ensure!(!fs::external(root, owner, path), "read-only archive");
    fs::file(&root.join("files").join(owner.to_string()), path)
}
fn target(
    db: &Connection,
    root: &Path,
    uid: i64,
    grant: i64,
    sub: &str,
    size: u64,
) -> Result<Target> {
    let (owner, path) = sharing::upload_target(db, uid, grant, sub)?;
    let dst = destination(root, owner, &path)?;
    let parent = dst.parent().unwrap().metadata()?;
    check(parent.is_dir())?;
    let previous = if dst.try_exists()? {
        let m = dst.metadata()?;
        check(m.is_file())?;
        fs::id(db, owner, &path)?;
        Some((m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
    } else {
        None
    };
    quota::reserve(
        db,
        root,
        owner,
        size.saturating_sub(previous.map_or(0, |p| p.1)),
    )?;
    Ok(Target {
        owner,
        path,
        parent: parent.ino(),
        previous,
    })
}

fn load(dir: &Path) -> Result<Upload> {
    Ok(serde_json::from_slice(&disk::read(dir.join("state"))?)?)
}
fn unlink(path: &Path) -> Result<()> {
    if path.try_exists()? {
        disk::remove_file(path)?;
    }
    Ok(())
}

// The audit row commits with the index and version. A pending intent without
// this exact receipt must undo only our own inode, before the indexer starts.
fn recover(db: &Connection, root: &Path, dir: &Path, id: &str, u: &mut Upload) -> Result<()> {
    let pending = dir.join("pending");
    if !pending.try_exists()? {
        return Ok(());
    }
    let row: i64 = serde_json::from_slice(&disk::read(&pending)?)?;
    let committed = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM audit_log WHERE id=? AND event='upload:complete' AND path=?)",
        params![row, id],
        |r| r.get::<_, bool>(0),
    )?;
    let data = dir.join("data");
    if committed {
        u.done = true;
        u.updated = now();
        save(dir, "state", u)?;
        unlink(&data)?;
    } else {
        let t = &u.target;
        let dst = destination(root, t.owner, &t.path)?;
        let backup = root.join("versions").join(id.to_uppercase());
        if dst.try_exists()? && dst.metadata()?.ino() == data.metadata()?.ino() {
            if t.previous.is_some() {
                disk::rename(&backup, &dst)?;
            } else {
                disk::remove_file(&dst)?;
            }
        }
        if backup.try_exists()? {
            check(backup.metadata()?.ino() == dst.metadata()?.ino())?;
            disk::remove_file(&backup)?;
        }
        sync(dst.parent().unwrap())?;
        sync(&root.join("versions"))?;
    }
    unlink(&dir.join("link"))?;
    disk::remove_file(pending)?;
    sync(dir)
}

fn publish(db: &mut Connection, root: &Path, dir: &Path, id: &str, u: &mut Upload) -> Result<()> {
    let t = &u.target;
    let dst = destination(root, t.owner, &t.path)?;
    let data = dir.join("data");
    let actor = u.uid.to_string();
    let object = id.to_uppercase();
    let backup = root.join("versions").join(&object);
    ensure!(!backup.try_exists()?);
    let result = (|| -> Result<()> {
        let tx = db.transaction()?;
        tx.execute("INSERT INTO audit_log(created,actor,event,path) VALUES(unixepoch(),?,'upload:complete',?)",params![actor,id])?;
        save(dir, "pending", &tx.last_insert_rowid())?;
        let event = if let Some((_, len, _, _)) = t.previous {
            let f = fs::id(&tx, t.owner, &t.path)?;
            tx.execute(
                "INSERT INTO file_versions(file,object) VALUES(?,?)",
                params![f, object],
            )?;
            tx.execute(
                "INSERT INTO version_size VALUES(?,?)",
                params![tx.last_insert_rowid(), len],
            )?;
            disk::hard_link(&dst, &backup)?;
            sync(&root.join("versions"))?;
            let link = dir.join("link");
            disk::hard_link(&data, &link)?;
            disk::rename(link, &dst)?;
            "files:node:updated"
        } else {
            disk::hard_link(&data, &dst)?;
            "files:node:created"
        };
        sync(dst.parent().unwrap())?;
        fs::upsert(&tx, t.owner, &t.path, &dst.metadata()?)?;
        audit(&tx, root, &actor, event, &t.path)?;
        tx.commit()?;
        Ok(())
    })();
    recover(db, root, dir, id, u)?;
    result
}

fn valid(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn sweep(db: &Connection, root: &Path) -> Result<()> {
    let base = directory(root);
    if !base.try_exists()? {
        return Ok(());
    }
    ensure!(base.symlink_metadata()?.is_dir());
    for entry in disk::read_dir(&base)? {
        let e = entry?;
        let dir = e.path();
        let id = e.file_name();
        let id = id.to_str().unwrap_or("");
        if !valid(id) || !e.file_type()?.is_dir() {
            continue;
        }
        if dir.join("state").try_exists()? {
            let mut u = load(&dir)?;
            recover(db, root, &dir, id, &mut u)?;
            if now().saturating_sub(u.updated) < TTL {
                continue;
            }
        } else {
            ensure!(!dir.join("pending").try_exists()?);
        }
        disk::remove_dir_all(dir)?;
    }
    Ok(())
}
pub async fn start(store: &Store) -> Result<()> {
    let root = store.root.clone();
    store.enqueue(move |db| sweep(db, &root)).await?;
    let store = store.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            let root = store.root.clone();
            if let Err(e) = store.enqueue(move |db| sweep(db, &root)).await {
                tracing::warn!(%e,"upload cleanup failed");
            }
        }
    });
    Ok(())
}

impl Upload {
    fn status(&self, id: &str) -> Value {
        json!({"upload":id,"offset":self.offset,"size":self.size,"complete":self.done,"expires":self.updated+TTL})
    }
    fn append(&mut self, dir: &Path, offset: u64, bytes: &[u8]) -> Result<()> {
        check(!self.done && offset <= self.offset)?;
        let end = offset
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| anyhow::anyhow!("too large"))?;
        ensure!(end <= self.size, "too large");
        let mut file = disk::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("data"))?;
        file.seek(SeekFrom::Start(offset))?;
        if offset < self.offset {
            check(end <= self.offset)?;
            let mut old = vec![0; bytes.len()];
            file.read_exact(&mut old)?;
            return check(old == bytes);
        }
        // Discard any tail written before a crash but never acknowledged.
        check(file.metadata()?.len() >= offset)?;
        file.set_len(offset)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        self.offset = end;
        self.updated = now();
        save(dir, "state", self)
    }
}

enum Action {
    Create(Spec),
    Status,
    Cancel,
    Append(u64, axum::body::Bytes),
    Finish,
}
pub async fn handle(
    app: &App,
    uid: i64,
    token: String,
    cookie: bool,
    req: Request,
    a: Args,
) -> Result<Response> {
    let id = hdr(&req, "upload-id").to_owned();
    let action = match (req.method().as_str(), req.uri().path()) {
        ("POST", "/api/uploads") if id.is_empty() => Action::Create(serde_json::from_slice(
            &axum::body::to_bytes(req.into_body(), 4096).await?,
        )?),
        ("POST", "/api/uploads/complete") => Action::Finish,
        ("GET", "/api/uploads") => Action::Status,
        ("DELETE", "/api/uploads") => Action::Cancel,
        ("PATCH", "/api/uploads") => {
            let offset = hdr(&req, "upload-offset").parse()?;
            let bytes = axum::body::to_bytes(req.into_body(), CHUNK)
                .await
                .map_err(|_| anyhow::anyhow!("too large"))?;
            ensure!(!bytes.is_empty());
            Action::Append(offset, bytes)
        }
        _ => return Ok(error(405, "Метод не поддерживается")),
    };
    let id = if matches!(action, Action::Create(_)) {
        Uuid::new_v4().simple().to_string()
    } else {
        ensure!(valid(&id));
        id
    };
    let sessions = app.sessions.clone();
    let session = move || -> Result<()> {
        if cookie {
            ensure!(
                sessions
                    .lock()
                    .unwrap()
                    .get(&token)
                    .is_some_and(|s| s.who.uid == uid && s.expires > now()),
                "forbidden"
            );
        }
        Ok(())
    };
    let root = app.store.root.clone();
    let dir = directory(&root).join(&id);
    let create_session = session.clone();
    let authorize = move |db: &Connection, root: &Path, dir: &Path, id: &str| -> Result<Upload> {
        session()?;
        ensure!(directory(root).symlink_metadata()?.is_dir() && dir.symlink_metadata()?.is_dir());
        let mut u = load(dir)?;
        ensure!(uid == u.uid, "forbidden");
        let (owner, path) = sharing::upload_target(db, uid, u.grant, &u.sub)?;
        ensure!(
            owner == u.target.owner && path == u.target.path,
            "forbidden"
        );
        destination(root, owner, &path)?;
        recover(db, root, dir, id, &mut u)?;
        check(now().saturating_sub(u.updated) < TTL)?;
        Ok(u)
    };

    let check_auth = authorize.clone();
    let key = id.clone();
    let folder = dir.clone();
    let base = root.clone();
    let (status, file) = app
        .store
        .enqueue(move |db| {
            let id = key;
            let dir = folder;
            let root = base;
            if let Action::Create(spec) = action {
                create_session()?;
                // Older strict decoders reject this field instead of falling back to replacement.
                if let Some(camera_uid) = spec.camera_uid {
                    ensure!(
                        cookie
                            && camera_uid == uid.to_string()
                            && a.grant == 0
                            && spec.revision.as_deref() == Some("absent"),
                        "forbidden"
                    );
                }
                ensure!(
                    spec.size <= i64::MAX as u64
                        && spec.sha256.len() == 64
                        && spec.sha256.bytes().all(|c| c.is_ascii_hexdigit())
                );
                let target = target(db, &root, uid, a.grant, &a.path, spec.size)?;
                if let Some(expected) = &spec.revision {
                    ensure!(
                        changes::current(db, &root, target.owner, &target.path)? == *expected,
                        "revision conflict"
                    );
                }
                fs::staging_space(&root, spec.size)?;
                let u = Upload {
                    revision: spec.revision,
                    uid,
                    grant: a.grant,
                    sub: a.path,
                    target,
                    size: spec.size,
                    sha256: spec.sha256.to_ascii_lowercase(),
                    offset: 0,
                    updated: now(),
                    done: false,
                };
                let base = directory(&root);
                if !base.try_exists()? {
                    disk::DirBuilder::new().mode(0o700).create(&base)?;
                    sync(&root)?;
                }
                ensure!(base.symlink_metadata()?.is_dir());
                ensure!(
                    disk::read_dir(&base)?.take(4096).count() < 4096,
                    "queue full"
                );
                disk::DirBuilder::new().mode(0o700).create(&dir)?;
                File::create_new(dir.join("data"))?.sync_all()?;
                save(&dir, "state", &u)?;
                sync(&directory(&root))?;
                return Ok((u.status(&id), None));
            }
            let mut u = check_auth(db, &root, &dir, &id)?;
            match action {
                Action::Cancel => {
                    check(!u.done)?;
                    disk::remove_dir_all(&dir)?;
                    sync(&directory(&root))?;
                    return Ok((Value::Null, None));
                }
                Action::Append(offset, bytes) => {
                    check(target(db, &root, uid, u.grant, &u.sub, u.size)? == u.target)?;
                    if offset == u.offset {
                        fs::staging_space(&root, bytes.len() as u64)?;
                    }
                    u.append(&dir, offset, &bytes)?;
                }
                Action::Finish if !u.done => {
                    check(u.offset == u.size)?;
                    return Ok((
                        u.status(&id),
                        Some((File::open(dir.join("data"))?, u.sha256, u.size)),
                    ));
                }
                _ => {}
            }
            Ok((u.status(&id), None))
        })
        .await?;
    let Some((mut file, expected, size)) = file else {
        if status.is_null() {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        return Ok(Json(status).into_response());
    };
    let Ok(permit) = HASH.try_acquire() else {
        return Ok(busy());
    };
    let inode = tokio::task::spawn_blocking(move || -> Result<_> {
        let _permit = permit;
        let mut hash = Sha256::new();
        let n = std::io::copy(&mut file, &mut hash)?;
        ensure!(
            n == size && format!("{:x}", hash.finalize()) == expected,
            "digest mismatch"
        );
        Ok(file.metadata()?.ino())
    })
    .await??;
    let status = app
        .store
        .enqueue(move |db| {
            let mut u = authorize(db, &root, &dir, &id)?;
            if !u.done {
                check(target(db, &root, uid, u.grant, &u.sub, u.size)? == u.target)?;
                if let Some(expected) = &u.revision {
                    ensure!(
                        changes::current(db, &root, u.target.owner, &u.target.path)? == *expected,
                        "revision conflict"
                    );
                }
                check(dir.join("data").metadata()?.ino() == inode)?;
                publish(db, &root, &dir, &id, &mut u)?;
            }
            Ok(u.status(&id))
        })
        .await?;
    Ok(Json(status).into_response())
}
