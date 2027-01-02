pub mod archive_recovery;
pub mod backup;
pub mod consistency;
pub mod events;
pub mod fs;
pub mod incremental;
pub mod quota;
use anyhow::{ensure, Result};
use cloud_core::now;
pub use rusqlite::{self, params, Connection, OptionalExtension};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::{mpsc, oneshot};

fn migrate(db: &mut Connection) -> Result<()> {
    let version: usize = db.query_row("pragma user_version", [], |r| r.get(0))?;
    let steps = [
        include_str!("001.sql"),
        include_str!("002.sql"),
        include_str!("003.sql"),
        include_str!("004.sql"),
        include_str!("005.sql"),
        include_str!("006.sql"),
        include_str!("007.sql"),
    ];
    ensure!(version <= steps.len(), "database created by newer server");
    for sql in steps.iter().skip(version) {
        let tx = db.transaction()?;
        tx.execute_batch(sql)?;
        tx.commit()?;
    }
    Ok(())
}
pub fn integrity(db: &Connection) -> Result<()> {
    let status: String = db.query_row("pragma integrity_check", [], |r| r.get(0))?;
    ensure!(status == "ok", "integrity_check: {status}");
    Ok(())
}
pub fn lock(root: &Path) -> Result<std::fs::File> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(".lock"))?;
    fs2::FileExt::try_lock_exclusive(&f)?;
    Ok(f)
}
type Job = Box<dyn FnOnce(&mut Connection) + Send>;
#[derive(Clone)]
pub struct Store {
    pub root: Arc<PathBuf>,
    tx: mpsc::Sender<Job>,
    bus: events::Bus,
}
impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        for sub in ["files", "trash", "versions", "tmp"] {
            std::fs::create_dir_all(root.join(sub))?
        }
        let guard = lock(root)?;
        let mut db = Connection::open(root.join("meta.db"))?;
        ensure!(
            !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='archive_files_v1')", [], |r| r.get::<_,bool>(0))?,
            "pending archive metadata: use review-archive and restore-archive on a verified working copy before startup"
        );
        db.execute_batch("pragma foreign_keys=on;pragma journal_mode=WAL;")?;
        integrity(&db)?;
        migrate(&mut db)?;
        quota::init(&db, root)?;
        let (tx, mut rx) = mpsc::channel::<Job>(128);
        let mut cursor = events::latest(&db)?;
        let (bus, _) = tokio::sync::broadcast::channel(1024);
        let publisher = bus.clone();
        std::thread::Builder::new()
            .name("sqlite-writer".into())
            .spawn(move || {
                let _guard = guard;
                while let Some(job) = rx.blocking_recv() {
                    let before = db.total_changes();
                    job(&mut db);
                    if db.total_changes() != before && db.is_autocommit() {
                        if let Err(e) = events::publish(&db, &publisher, &mut cursor) {
                            tracing::warn!(%e,"node event dispatch failed");
                        }
                    }
                }
            })?;
        Ok(Self {
            root: Arc::new(root.into()),
            tx,
            bus,
        })
    }
    pub fn subscribe(&self) -> events::Subscription {
        self.bus.subscribe()
    }
    pub fn queued(&self) -> usize {
        self.tx.max_capacity() - self.tx.capacity()
    }
    pub async fn enqueue<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .try_send(Box::new(move |db| {
                let _ = tx.send(f(db));
            }))
            .map_err(|_| anyhow::anyhow!("queue full"))?;
        rx.await?
    }
    pub async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let path = self.root.join("meta.db");
        tokio::task::spawn_blocking(move || {
            let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.execute_batch("pragma foreign_keys=on")?;
            f(&db)
        })
        .await?
    }
}
pub fn audit(db: &Connection, root: &Path, actor: &str, event: &str, path: &str) -> Result<()> {
    let t = now();
    db.execute(
        "INSERT INTO audit_log(created,actor,event,path) VALUES(?,?,?,?)",
        params![t, actor, event, path],
    )?;
    let line = serde_json::json!({"time":t,"actor":actor,"event":event,"path":path});
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(root.join("audit.jsonl"))?;
    writeln!(file, "{line}")?;
    Ok(())
}

// Typed repositories share the same small CRUD surface. All identifiers are literals.
macro_rules! repo{
 ($trait:ident,$create:ident,$get:ident,$update:ident,$delete:ident,$table:literal,$field:literal, $( $key:ident:$ty:ty ),*)=>{
 pub trait $trait{
 fn $create(&self,value:&str,$($key:$ty),*)->Result<i64>;
 fn $get(&self,id:i64)->Result<Option<String>>;
 fn $update(&self,id:i64,value:&str)->Result<bool>;
 fn $delete(&self,id:i64)->Result<bool>;
 }
 impl $trait for Connection{
 fn $create(&self,value:&str,$($key:$ty),*)->Result<i64>{
 let sql=concat!("INSERT INTO ",$table,"(",$field,$(",",stringify!($key),)* ") VALUES(?1",$(",  :",stringify!($key),)* ")");
 let mut stmt=self.prepare(sql)?;
 stmt.raw_bind_parameter(1,value)?;
 $(stmt.raw_bind_parameter(stmt.parameter_index(concat!(":",stringify!($key)))?.unwrap(),$key)?;)*
 stmt.raw_execute()?;Ok(self.last_insert_rowid())
 }
 fn $get(&self,id:i64)->Result<Option<String>>{Ok(self.query_row(concat!("SELECT ",$field," FROM ",$table," WHERE id=?"),[id],|r|r.get(0)).optional()?)}
 fn $update(&self,id:i64,value:&str)->Result<bool>{Ok(self.execute(concat!("UPDATE ",$table," SET ",$field,"=? WHERE id=?"),params![value,id])?==1)}
 fn $delete(&self,id:i64)->Result<bool>{Ok(self.execute(concat!("DELETE FROM ",$table," WHERE id=?"),[id])?==1)}
 }
 }
}
repo!(UserRepo,add_user,user_name,rename_user,delete_user,"users","name",hash:&str);
repo!(TagRepo, add_tag, tag, rename_tag, delete_tag, "tags", "name",);
repo!(ShareRepo,add_share,share_token,rotate_share,delete_share,"shares","token",file:i64);
repo!(TrashRepo,add_trash,original,change_original,delete_trash,"trash","original",file:i64);
repo!(FileRepo,add_file,file_path,change_path,delete_file,"files","path",owner:i64,parent:&str);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("001.sql"))?;
        db.add_user("demo", "hash")?;
        migrate(&mut db)?;
        assert_eq!(db.user_name(1)?.unwrap(), "demo");
        assert_eq!(
            db.query_row("pragma user_version", [], |r| r.get::<_, usize>(0))?,
            7
        );
        integrity(&db)
    }
}
