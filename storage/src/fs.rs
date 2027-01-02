use super::*;
use cloud_core::{clean, parent, resolve};
use std::fs as disk;
use std::os::unix::fs::MetadataExt;
use tempfile::NamedTempFile;
use walkdir::WalkDir;

/// The deployment creates the marker before mounting the external volume.
/// Keep the path reserved even when the mount is temporarily unavailable.
pub fn external(root: &Path, uid: i64, path: &str) -> bool {
    uid == 1
        && path.trim_start_matches('/').split('/').next() == Some("archive")
        && root.join(".archive-ro").try_exists().unwrap_or(true)
}
fn writable(root: &Path, uid: i64, path: &str) -> Result<()> {
    ensure!(!external(root, uid, path), "read-only archive");
    Ok(())
}
pub fn file(base: &Path, name: &str) -> Result<PathBuf> {
    let s = clean(name)?;
    ensure!(!s.is_empty(), "empty name");
    resolve(base, &s)
}
pub fn upsert(db: &Connection, uid: i64, path: &str, m: &disk::Metadata) -> Result<usize> {
    let t = m.mtime() * 1000000000 + m.mtime_nsec();
    Ok(db.execute("INSERT INTO files(owner,path,parent,dir,size,mtime,inode) VALUES(?,?,?,?,?,?,?)
 ON CONFLICT(owner,path) DO UPDATE SET parent=excluded.parent,dir=excluded.dir,size=excluded.size,mtime=excluded.mtime,inode=excluded.inode
 WHERE (dir,size,mtime,inode)!=(excluded.dir,excluded.size,excluded.mtime,excluded.inode)",
 params![uid,path,parent(path),m.is_dir(),m.len(),t,m.ino() as i64])?)
}
pub fn id(db: &Connection, uid: i64, path: &str) -> Result<i64> {
    Ok(db.query_row(
        "SELECT id FROM files WHERE owner=? AND path=?",
        params![uid, path],
        |r| r.get(0),
    )?)
}
fn relocate(db: &Connection, uid: i64, a: &str, b: &str) -> Result<()> {
    db.execute("UPDATE files SET path=?3||substr(path,length(?2)+1),parent=CASE WHEN path=?2 THEN ?4 ELSE ?3||substr(parent,length(?2)+1) END WHERE owner=?1 AND (path=?2 OR instr(path,?2||'/')=1)",params![uid,a,b,parent(b)])?;
    Ok(())
}
pub fn staging_space(root: &Path, bytes: u64) -> Result<()> {
    ensure!(
        fs2::available_space(root)?.saturating_sub(256 * 1024 * 1024) >= bytes,
        "staging full"
    );
    Ok(())
}
pub fn snapshot(src: &Path, dst: &Path) -> Result<()> {
    snapshot_with_base(src, dst, false, None)
}
pub fn incremental_snapshot(src: &Path, dst: &Path, base: Option<&Path>) -> Result<()> {
    snapshot_with_base(src, dst, true, base)
}
fn snapshot_with_base(src: &Path, dst: &Path, increment: bool, base: Option<&Path>) -> Result<()> {
    ensure!(src.join("meta.db").is_file(), "missing meta.db");
    let _guard = lock(src)?;
    let uploads = src.join(".resume-v1");
    if uploads.try_exists()? {
        for entry in disk::read_dir(&uploads)? {
            ensure!(
                !entry?.path().join("pending").try_exists()?,
                "restart service for upload recovery before snapshot"
            );
        }
    }
    let skip = external(src, 1, "archive").then(|| src.join("files/1/archive"));
    let parent = dst
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid destination"))?;
    ensure!(
        !dst.try_exists()? && !parent.canonicalize()?.starts_with(src.canonicalize()?),
        "invalid destination"
    );
    if let Some(base) = base {
        let root = base.canonicalize()?;
        let live = src.canonicalize()?;
        ensure!(
            !live.starts_with(&root) && !root.starts_with(live),
            "base overlaps live data"
        );
    }
    let index = increment
        .then(|| incremental::Index::new(&parent.canonicalize()?, base))
        .transpose()?;
    let stage = tempfile::tempdir_in(parent)?;
    let tree = stage.path().join("snapshot");
    copy_filtered(src, &tree, skip.as_deref(), true, index.as_ref(), u64::MAX)?;
    disk::set_permissions(&tree, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    {
        let db = Connection::open(tree.join("meta.db"))?;
        if skip.is_some() {
            archive_recovery::export(&db)?;
        }
        // A restored snapshot starts a new cursor domain, even if later writes
        // happen to reuse the same sequence numbers as the original server.
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 7 {
            db.execute_batch(
                "DELETE FROM sync_log; UPDATE sync_identity SET secret=randomblob(32);",
            )?;
        }
        // Compact the staged copy only. A standalone rollback-mode DB
        // allows read-only verification without creating WAL sidecars.
        db.execute_batch("PRAGMA journal_mode=DELETE; UPDATE media SET thumb=NULL WHERE thumb IS NOT NULL; VACUUM;")?;
        backup::check_db(&db)?;
    }
    backup::seal(&tree)?;
    disk::rename(tree, dst)?;
    Ok(())
}
pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    copy_filtered(src, dst, None, false, None, u64::MAX)
}
fn copy_filtered(
    src: &Path,
    dst: &Path,
    skip: Option<&Path>,
    snapshot: bool,
    index: Option<&incremental::Index>,
    mut available: u64,
) -> Result<()> {
    ensure!(!dst.try_exists()?, "exists");
    ensure!(
        !dst.parent()
            .unwrap()
            .canonicalize()?
            .starts_with(src.canonicalize()?),
        "recursive copy"
    );
    let staging = src.join(".resume-v1");
    let device = disk::symlink_metadata(src)?.dev();
    for item in WalkDir::new(src)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|e| Some(e.path()) != skip && !(snapshot && e.path() == staging))
    {
        let item = item?;
        let p = item.path();
        if snapshot {
            ensure!(
                item.metadata()?.dev() == device,
                "unexpected volume in backup"
            );
            if p.strip_prefix(src)? == Path::new(backup::SEAL) {
                ensure!(item.file_type().is_file(), "invalid prior seal");
                continue;
            }
        }
        let target = if p == src {
            dst.into()
        } else {
            dst.join(p.strip_prefix(src)?)
        };
        if item.file_type().is_dir() {
            disk::create_dir(target)?
        } else {
            ensure!(item.file_type().is_file(), "special file");
            let relative = p.strip_prefix(src)?;
            if let Some(index) = index.filter(|_| incremental::payload(relative)) {
                index.copy(p, &target)?;
            } else {
                if !snapshot {
                    ensure!(item.metadata()?.len() <= available, "quota exceeded");
                }
                let copied = disk::copy(p, target)?;
                if !snapshot {
                    available = available
                        .checked_sub(copied)
                        .ok_or_else(|| anyhow::anyhow!("quota exceeded"))?;
                }
            }
        }
    }
    Ok(())
}
pub fn archive(base: &Path, names: &[String], out: std::fs::File) -> Result<std::fs::File> {
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let mut z = ZipWriter::new(out);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);
    for name in names {
        let source = resolve(base, name)?;
        for item in WalkDir::new(&source)
            .follow_root_links(false)
            .same_file_system(true)
        {
            let e = item?;
            let p = e.path();
            if p == base {
                continue;
            }
            let rel = p
                .strip_prefix(if name.is_empty() {
                    base
                } else {
                    source.parent().unwrap()
                })?
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("utf8"))?;
            clean(rel)?;
            if e.file_type().is_dir() {
                z.add_directory(rel, options)?
            } else if e.file_type().is_file() {
                z.start_file(rel, options)?;
                std::io::copy(&mut disk::File::open(p)?, &mut z)?;
            }
        }
    }
    let mut f = z.finish()?;
    std::io::Seek::rewind(&mut f)?;
    Ok(f)
}
pub enum Op {
    Mkdir,
    Put(NamedTempFile),
    Move(String),
    Copy(String),
    Delete,
    Restore(i64),
    Version(i64),
    Mark(Option<bool>, Option<Vec<String>>),
}
pub fn mutate(db: &mut Connection, root: &Path, uid: i64, path: &str, op: Op) -> Result<()> {
    mutate_as(db, root, uid, path, op, &uid.to_string())
}
pub fn mutate_as(
    db: &mut Connection,
    root: &Path,
    uid: i64,
    path: &str,
    op: Op,
    actor: &str,
) -> Result<()> {
    let base = root.join("files").join(uid.to_string());
    let tx = db.transaction()?;
    let mut name = clean(path)?;
    writable(root, uid, &name)?;
    let mut op = op;
    if let Op::Version(v) = op {
        let obj: String = tx.query_row(
            "SELECT object FROM file_versions WHERE file=? AND id=?",
            params![id(&tx, uid, &name)?, v],
            |r| r.get(0),
        )?;
        let mut tmp = NamedTempFile::new_in(root.join("tmp"))?;
        std::io::copy(
            &mut disk::File::open(file(&root.join("versions"), &obj)?)?,
            &mut tmp,
        )?;
        op = Op::Put(tmp);
    }
    let mut undo = None;
    let mut created = None;
    let result = (|| -> Result<()> {
        let event = match op {
            Op::Restore(key) => {
                let (old,original):(String,String)=tx.query_row("SELECT path,original FROM files JOIN trash ON file=files.id WHERE owner=? AND trash.id=?",params![uid,key],|r|Ok((r.get(0)?,r.get(1)?)))?;
                let src = root.join("trash").join(key.to_string());
                writable(root, uid, &original)?;
                let dst = file(&base, &original)?;
                ensure!(!dst.try_exists()?, "exists");
                let bytes:u64=tx.query_row("SELECT coalesce(sum(size),0) FROM files WHERE owner=?1 AND dir=0 AND (path=?2 OR instr(path,?2||'/')=1)",params![uid,old],|r|r.get(0))?;
                quota::reserve(&tx, root, uid, bytes)?;
                relocate(&tx, uid, &old, &original)?;
                tx.delete_trash(key)?;
                disk::rename(&src, &dst)?;
                undo = Some((dst, src));
                name = original;
                "restored"
            }
            Op::Mkdir => {
                let dst = file(&base, &name)?;
                disk::create_dir(&dst)?;
                created = Some(dst);
                "created"
            }
            Op::Put(tmp) => {
                let dst = file(&base, &name)?;
                let exists = dst.try_exists()?;
                let previous = if exists {
                    ensure!(dst.is_file(), "directory");
                    let m = dst.metadata()?;
                    id(&tx, uid, &name)?;
                    upsert(&tx, uid, &name, &m)?;
                    m.len()
                } else {
                    0
                };
                quota::reserve(
                    &tx,
                    root,
                    uid,
                    tmp.as_file().metadata()?.len().saturating_sub(previous),
                )?;
                if exists {
                    let f = id(&tx, uid, &name)?;
                    let object: String =
                        tx.query_row("SELECT hex(randomblob(16))", [], |r| r.get(0))?;
                    let backup = root.join("versions").join(&object);
                    tx.execute(
                        "INSERT INTO file_versions(file,object) VALUES(?,?)",
                        params![f, object],
                    )?;
                    tx.execute(
                        "INSERT INTO version_size VALUES(?,?)",
                        params![tx.last_insert_rowid(), previous],
                    )?;
                    disk::hard_link(&dst, &backup)?;
                    undo = Some((backup, dst.clone()));
                }
                tmp.persist(&dst)?;
                if !exists {
                    created = Some(dst);
                    "created"
                } else {
                    "updated"
                }
            }
            Op::Move(ref target) | Op::Copy(ref target) => {
                let dest = clean(target)?;
                writable(root, uid, &dest)?;
                let src = file(&base, &name)?;
                let dst = file(&base, &dest)?;
                ensure!(!dst.try_exists()?, "exists");
                let moving = matches!(op, Op::Move(_));
                if moving {
                    relocate(&tx, uid, &name, &dest)?;
                    disk::rename(&src, &dst)?;
                    undo = Some((dst, src));
                } else {
                    let stage = tempfile::tempdir_in(root.join("tmp"))?;
                    let temp = stage.path().join("copy");
                    let available = quota::remaining(&tx, root, uid)?;
                    copy_filtered(&src, &temp, None, false, None, available)?;
                    disk::rename(temp, &dst)?;
                    created = Some(dst.clone());
                    for entry in WalkDir::new(&dst).min_depth(1) {
                        let e = entry?;
                        upsert(
                            &tx,
                            uid,
                            e.path()
                                .strip_prefix(&base)?
                                .to_str()
                                .ok_or_else(|| anyhow::anyhow!("invalid UTF-8"))?,
                            &e.metadata()?,
                        )?;
                    }
                }
                audit(
                    &tx,
                    root,
                    actor,
                    if moving { "move:source" } else { "copy:source" },
                    &name,
                )?;
                name = dest;
                if moving {
                    "moved"
                } else {
                    "created"
                }
            }
            Op::Delete => {
                let src = file(&base, &name)?;
                let f = id(&tx, uid, &name)?;
                let key = tx.add_trash(&name, f)?;
                tx.execute("DELETE FROM shares WHERE file IN (SELECT id FROM files WHERE owner=?1 AND (path=?2 OR instr(path,?2||'/')=1))",params![uid,name])?;
                let dst = root.join("trash").join(key.to_string());
                ensure!(!dst.try_exists()?, "trash conflict");
                tx.execute("UPDATE trash SET bytes=(SELECT coalesce(sum(size),0) FROM files WHERE owner=?1 AND (path=?2 OR instr(path,?2||'/')=1)) WHERE id=?3",params![uid,name,key])?;
                relocate(&tx, uid, &name, &format!("/{key}"))?;
                disk::rename(&src, &dst)?;
                undo = Some((dst, src));
                "deleted"
            }
            Op::Mark(fav, tags) => {
                let f = id(&tx, uid, &name)?;
                if let Some(flag) = fav {
                    tx.execute(
                        if flag {
                            "INSERT OR IGNORE INTO favorites VALUES(?,?)"
                        } else {
                            "DELETE FROM favorites WHERE uid=? AND file=?"
                        },
                        params![uid, f],
                    )?;
                }
                if let Some(tags) = tags {
                    ensure!(tags.len() <= 50);
                    tx.execute("DELETE FROM file_tags WHERE file=?", [f])?;
                    for tag in tags {
                        let tag = tag.trim();
                        ensure!(!tag.is_empty() && tag.len() <= 100);
                        tx.execute("INSERT OR IGNORE INTO tags(name) VALUES(?)", [tag])?;
                        tx.execute(
                            "INSERT OR IGNORE INTO file_tags SELECT ?,id FROM tags WHERE name=?",
                            params![f, tag],
                        )?;
                    }
                }
                "updated"
            }
            Op::Version(_) => unreachable!(),
        };
        if event != "deleted" {
            upsert(&tx, uid, &name, &file(&base, &name)?.metadata()?)?;
        }
        audit(&tx, root, actor, &format!("files:node:{event}"), &name)?;
        tx.commit()?;
        Ok(())
    })();
    if result.is_err() {
        if let Some((from, to)) = undo {
            disk::rename(from, to)?;
        }
        if let Some(p) = created {
            if p.is_dir() {
                disk::remove_dir_all(p)?
            } else {
                disk::remove_file(p)?
            }
        }
    }
    result
}
pub fn purge(db: &mut Connection, root: &Path, days: u64, percent: u64) -> Result<usize> {
    let mut count = 0;
    loop {
        let Some((key,owner,t,total))=db.query_row("SELECT trash.id,owner,created,(SELECT sum(bytes) FROM trash) FROM trash JOIN files ON files.id=file ORDER BY created LIMIT 1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,u64>(2)?,r.get::<_,u64>(3)?))).optional()? else{break};
        if t + days * 86400 > now() && total <= fs2::available_space(root)? / 100 * percent {
            break;
        }
        let tx = db.transaction()?;
        let p = root.join("trash").join(key.to_string());
        let prefix = format!("/{key}");
        let versions=tx.prepare("SELECT object FROM file_versions JOIN files ON files.id=file WHERE owner=?1 AND (path=?2 OR instr(path,?2||'/')=1)")?.query_map(params![owner,prefix],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if p.is_dir() {
            disk::remove_dir_all(p)?
        } else if p.try_exists()? {
            disk::remove_file(p)?
        }
        tx.execute(
            "DELETE FROM files WHERE owner=?1 AND (path=?2 OR instr(path,?2||'/')=1)",
            params![owner, prefix],
        )?;
        audit(&tx, root, "system", "purge", &prefix)?;
        tx.commit()?;
        for obj in versions {
            disk::remove_file(file(&root.join("versions"), &obj)?)?;
        }
        count += 1;
    }
    Ok(count)
}
/// Only new, private files enter this path. Never coalesce overwrites or ACL updates.
pub struct Upload {
    pub owner: i64,
    pub path: String,
    pub tmp: NamedTempFile,
}

struct Linked {
    path: std::path::PathBuf,
    dev: u64,
    ino: u64,
    committed: bool,
}
impl Drop for Linked {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if let Ok(m) = self.path.symlink_metadata() {
            if (m.dev(), m.ino()) == (self.dev, self.ino) {
                if let Err(e) = disk::remove_file(&self.path) {
                    tracing::error!(%e,"upload rollback failed")
                }
            }
        }
    }
}

pub fn create_batch(
    db: &mut Connection,
    root: &Path,
    items: Vec<Upload>,
) -> Result<Vec<Result<()>>> {
    let mut tx = db.transaction()?;
    let mut links = Vec::new();
    let mut results = Vec::with_capacity(items.len());
    let mut log = Vec::new();
    let timestamp = now();
    for Upload { owner, path, tmp } in items {
        let result = (|| -> Result<()> {
            let path = clean(&path)?;
            writable(root, owner, &path)?;
            let dst = file(&root.join("files").join(owner.to_string()), &path)?;
            ensure!(!dst.try_exists()?, "exists");
            let save = tx.savepoint()?;
            let m = tmp.as_file().metadata()?;
            quota::reserve(&save, root, owner, m.len())?;
            let time = m.mtime() * 1000000000 + m.mtime_nsec();
            let inserted=save.prepare_cached(
                "INSERT INTO files(owner,path,parent,dir,size,mtime,inode) VALUES(?,?,?,0,?,?,?)
                 ON CONFLICT(owner,path) DO NOTHING"
            )?.execute(params![owner,path,parent(&path),m.len(),time,m.ino() as i64])?;
            ensure!(inserted == 1, "exists");
            let actor = owner.to_string();
            let event = "files:node:created";
            save.prepare_cached("INSERT INTO audit_log(created,actor,event,path) VALUES(?,?,?,?)")?
                .execute(params![timestamp, actor, event, path])?;
            // Link without clobbering a destination that appeared during the PUT.
            disk::hard_link(tmp.path(), &dst)?;
            let link = Linked {
                path: dst,
                dev: m.dev(),
                ino: m.ino(),
                committed: false,
            };
            save.commit()?;
            links.push(link);
            log.push(serde_json::json!({"time":timestamp,"actor":actor,"event":event,"path":path}));
            Ok(())
        })();
        results.push(result);
    }
    tx.commit()?;
    for link in &mut links {
        link.committed = true;
    }
    // SQLite is authoritative. Mirror only committed events, opening the log once.
    if !log.is_empty() {
        let mirror = (|| -> Result<()> {
            let mut out = std::io::BufWriter::new(
                disk::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(root.join("audit.jsonl"))?,
            );
            for line in log {
                writeln!(out, "{line}")?;
            }
            out.flush()?;
            Ok(())
        })();
        if let Err(e) = mirror {
            tracing::error!(%e,"audit mirror failed after upload commit")
        }
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path();
        std::os::unix::fs::symlink("/", root.join("link"))?;
        for p in ["", "/", "../x", "a/../x", "link/etc", "link"] {
            assert!(file(root, p).is_err())
        }
        assert_eq!(file(root, "Фото/Я")?, root.join("Фото/Я"));
        Ok(())
    }
    #[test]
    fn backup_excludes_external_volume() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().join("data");
        disk::create_dir_all(root.join("files/1/archive"))?;
        disk::write(root.join(".archive-ro"), "")?;
        disk::write(root.join("files/1/archive/private"), "keep outside")?;
        disk::write(root.join("files/1/local"), "included")?;
        let mut db = Connection::open(root.join("meta.db"))?;
        migrate(&mut db)?;
        let uid = db.add_user("admin", "test")?;
        db.add_file("archive/private", uid, "archive")?;
        for op in [
            Op::Delete,
            Op::Mkdir,
            Op::Move("local".into()),
            Op::Mark(Some(true), None),
        ] {
            assert!(mutate(&mut db, &root, uid, "archive/private", op).is_err());
        }
        for op in [
            Op::Copy("archive/copy".into()),
            Op::Move("/archive/file".into()),
        ] {
            assert!(mutate(&mut db, &root, uid, "local", op).is_err());
        }
        drop(db);
        let dst = d.path().join("backup");
        snapshot(&root, &dst)?;
        assert!(!dst.join("files/1/archive").exists());
        assert_eq!(disk::read(dst.join("files/1/local"))?, b"included");
        let copy = Connection::open(dst.join("meta.db"))?;
        assert!(id(&copy, uid, "archive/private").is_err());
        assert!(snapshot(&root, &dst).is_err());
        assert!(snapshot(&root, &root.join("nested")).is_err());
        Ok(())
    }
    #[tokio::test]
    async fn expired() -> Result<()> {
        let d = tempfile::tempdir()?;
        let s = Store::open(d.path())?;
        let root = s.root.clone();
        s.enqueue(move |c| {
            let uid = c.add_user("u", "hash")?;
            disk::create_dir(root.join("files/1"))?;
            mutate(c, &root, uid, "a", Op::Mkdir)?;
            mutate(c, &root, uid, "a", Op::Delete)?;
            c.execute("UPDATE trash SET created=0", [])?;
            assert_eq!(purge(c, &root, 30, 50)?, 1);
            assert!(!root.join("trash/1").exists());
            Ok(())
        })
        .await
    }
}
