//! Keyset bootstrap followed by a durable stream of current-state projections.
//! Clients apply upserts and tombstones by file ID, then persist the cursor.
use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cloud_storage::Connection;
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use serde::Serialize;

pub(super) fn revision(id: i64, dir: bool, size: u64, mtime: i64, inode: i64) -> Result<String> {
    use sha2::{Digest, Sha256};
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(serde_json::to_vec(&(
        id, dir, size, mtime, inode,
    ))?)))
}

// Use current filesystem identity even when the background index is behind.
pub(super) fn current(
    db: &Connection,
    root: &std::path::Path,
    uid: i64,
    path: &str,
) -> Result<String> {
    use std::os::unix::fs::MetadataExt;
    ensure!(!fs::external(root, uid, path), "read-only archive");
    let file = fs::file(&root.join("files").join(uid.to_string()), path)?;
    if !file.try_exists()? {
        return Ok("absent".into());
    }
    let m = file.metadata()?;
    ensure!(m.is_file(), "revision conflict");
    revision(
        fs::id(db, uid, path)?,
        false,
        m.len(),
        m.mtime() * 1000000000 + m.mtime_nsec(),
        m.ino() as i64,
    )
}

pub(super) async fn sync_file(app: &App, uid: i64, path: String, req: Request) -> Result<Response> {
    let method = req.method().clone();
    let expected = hdr(&req, "x-cloud-revision").to_owned();
    let root = app.store.root.clone();
    app.store
        .enqueue(move |db| {
            let rev = current(db, &root, uid, &path)?;
            match method.as_str() {
                "GET" => Ok(Json(json!({"revision":rev})).into_response()),
                "DELETE" => {
                    ensure!(rev != "absent" && expected == rev, "revision conflict");
                    fs::mutate(db, &root, uid, &path, Op::Delete)?;
                    Ok(StatusCode::NO_CONTENT.into_response())
                }
                _ => Ok(error(405, "Метод не поддерживается")),
            }
        })
        .await
}

const WINDOW: usize = 512;
const LIFETIME: u64 = 30 * 86400;

#[derive(Serialize, Deserialize)]
struct Cursor {
    seq: i64,
    after: Option<String>,
    expires: u64,
}

struct Scope {
    owner: i64,
    base: String,
    folder: bool,
    key: aead::LessSafeKey,
    context: Vec<u8>,
}

impl Scope {
    fn new(db: &Connection, uid: i64, grant: i64) -> Result<Self> {
        let (owner, base) = sharing::media_target(db, uid, grant, "")?;
        let (root, folder) = if grant == 0 {
            (0, true)
        } else {
            db.query_row(
                "SELECT id,dir FROM files WHERE owner=? AND path=?",
                params![owner, base],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )?
        };
        let (secret, epoch): (Vec<u8>, i64) = db.query_row(
            "SELECT secret,grant_epoch FROM sync_identity WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &secret)
            .map_err(|_| anyhow::anyhow!("invalid sync identity"))?;
        let context = serde_json::to_vec(&(
            "changes-v1",
            uid,
            grant,
            owner,
            root,
            &base,
            folder,
            if grant == 0 { 0 } else { epoch },
        ))?;
        Ok(Self {
            owner,
            base,
            folder,
            context,
            key: aead::LessSafeKey::new(key),
        })
    }

    fn seal(&self, cursor: &Cursor) -> Result<String> {
        let mut nonce = [0u8; 12];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| anyhow::anyhow!("random source unavailable"))?;
        let mut data = serde_json::to_vec(cursor)?;
        self.key
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(&self.context),
                &mut data,
            )
            .map_err(|_| anyhow::anyhow!("cursor encoding failed"))?;
        data.extend_from_slice(&nonce);
        Ok(URL_SAFE_NO_PAD.encode(data))
    }

    fn open(&self, token: &str) -> Option<Cursor> {
        if token.len() > 8192 {
            return None;
        }
        let mut data = URL_SAFE_NO_PAD.decode(token).ok()?;
        let end = data.len().checked_sub(12)?;
        let (body, nonce) = data.split_at_mut(end);
        let plaintext = self
            .key
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(nonce).ok()?,
                aead::Aad::from(&self.context),
                body,
            )
            .ok()?;
        serde_json::from_slice(plaintext).ok()
    }

    fn relative<'a>(&self, path: &'a str) -> Option<&'a str> {
        if path.starts_with('/') {
            return None;
        }
        if self.base.is_empty() {
            return Some(path);
        }
        if !self.folder {
            return (path == self.base).then_some("");
        }
        path.strip_prefix(&self.base)?.strip_prefix('/')
    }

    fn item(&self, row: &rusqlite::Row<'_>) -> Result<Option<Value>> {
        let id: i64 = row.get(0)?;
        if let Some(full) = row.get::<_, Option<String>>(1)? {
            if let Some(path) = self.relative(&full) {
                let dir: bool = row.get(2)?;
                let size: u64 = row.get(3)?;
                let mtime: i64 = row.get(4)?;
                let inode: i64 = row.get(5)?;
                let revision = revision(id, dir, size, mtime, inode)?;
                return Ok(Some(
                    json!({"id":id,"path":path,"name":full.rsplit('/').next(),"dir":dir,
                    "size":size,"modified":mtime/1_000_000,"revision":revision}),
                ));
            }
        }
        // Never send the former name, trash path or destination outside this grant.
        let old: Option<String> = row.get(6)?;
        Ok(old
            .as_deref()
            .and_then(|path| self.relative(path))
            .map(|_| json!({"id":id,"deleted":true})))
    }

    fn snapshot(
        &self,
        db: &Connection,
        cursor: &mut Cursor,
        limit: usize,
        items: &mut Vec<Value>,
    ) -> Result<()> {
        if !self.folder {
            let mut query = db.prepare(
                "SELECT id,path,dir,size,mtime,inode,NULL FROM files WHERE owner=? AND path=?",
            )?;
            let mut rows = query.query(params![self.owner, self.base])?;
            if let Some(row) = rows.next()? {
                items.extend(self.item(row)?);
            }
            cursor.after = None;
            return Ok(());
        }
        // SQLite BINARY order places all descendants between root/ and root0.
        // A BLOB sorts after every TEXT path in the owner's unscoped tree.
        let (lower, upper) = if self.base.is_empty() {
            (String::new(), rusqlite::types::Value::Blob(Vec::new()))
        } else {
            (
                format!("{}/", self.base),
                rusqlite::types::Value::Text(format!("{}0", self.base)),
            )
        };
        let after = cursor
            .after
            .take()
            .filter(|v| !v.is_empty())
            .unwrap_or(lower);
        let mut query = db.prepare(
            "SELECT id,path,dir,size,mtime,inode,NULL FROM files
            WHERE owner=? AND path>? AND path<? ORDER BY path LIMIT ?",
        )?;
        let mut rows = query.query(params![self.owner, after, upper, WINDOW + 1])?;
        let mut last = None;
        let mut scanned = 0;
        while let Some(row) = rows.next()? {
            if items.len() == limit || scanned == WINDOW {
                cursor.after = last;
                break;
            }
            last = Some(row.get(1)?);
            scanned += 1;
            items.extend(self.item(row)?);
        }
        Ok(())
    }

    fn delta(
        &self,
        db: &Connection,
        cursor: &mut Cursor,
        head: i64,
        limit: usize,
        items: &mut Vec<Value>,
    ) -> Result<bool> {
        let mut query = db.prepare(
            "SELECT l.file,f.path,f.dir,f.size,f.mtime,f.inode,l.old_path,l.seq
            FROM sync_log l LEFT JOIN files f ON f.id=l.file AND f.owner=l.owner
            WHERE l.owner=? AND l.seq>? ORDER BY l.seq LIMIT ?",
        )?;
        let mut rows = query.query(params![self.owner, cursor.seq, WINDOW + 1])?;
        let mut scanned = 0;
        while let Some(row) = rows.next()? {
            if items.len() == limit || scanned == WINDOW {
                return Ok(true);
            }
            cursor.seq = row.get(7)?;
            scanned += 1;
            items.extend(self.item(row)?);
        }
        cursor.seq = head;
        Ok(false)
    }
}

fn rescan(status: StatusCode) -> Response {
    (
        status,
        Json(json!({"rescan":true,"error":"Обновите список доступных файлов"})),
    )
        .into_response()
}

pub async fn page(app: &App, uid: i64, a: Args) -> Result<Response> {
    ensure!(a.path.is_empty() && a.offset == 0, "invalid scope");
    let limit = if a.limit == 0 { 100 } else { a.limit.min(200) };
    app.store
        .read(move |db| {
            let tx = db.unchecked_transaction()?;
            let scope = match Scope::new(&tx, uid, a.grant) {
                Ok(scope) => scope,
                Err(e) if e.to_string() == "forbidden" => return Ok(rescan(StatusCode::FORBIDDEN)),
                Err(e) => return Err(e),
            };
            let head: i64 = tx.query_row("SELECT coalesce(max(seq),0) FROM sync_log", [], |r| {
                r.get(0)
            })?;
            let mut cursor = if a.cursor.is_empty() {
                Cursor {
                    seq: head,
                    after: Some(String::new()),
                    expires: now() + LIFETIME,
                }
            } else {
                let Some(cursor) = scope.open(&a.cursor) else {
                    return Ok(rescan(StatusCode::CONFLICT));
                };
                let floor: i64 =
                    tx.query_row("SELECT coalesce(min(seq)-1,0) FROM sync_log", [], |r| {
                        r.get(0)
                    })?;
                if cursor.expires <= now() || cursor.seq < floor || cursor.seq > head {
                    return Ok(rescan(StatusCode::CONFLICT));
                }
                cursor
            };
            let mut items = Vec::new();
            let initial = cursor.after.is_some();
            let more = if initial {
                scope.snapshot(&tx, &mut cursor, limit, &mut items)?;
                cursor.after.is_some() || head > cursor.seq
            } else {
                scope.delta(&tx, &mut cursor, head, limit, &mut items)?
            };
            cursor.expires = now() + LIFETIME;
            Ok(Json(
                json!({"items":items,"snapshot":initial,"more":more,"cursor":scope.seal(&cursor)?}),
            )
            .into_response())
        })
        .await
}
