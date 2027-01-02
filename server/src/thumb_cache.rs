//! Write derived thumbnails in short transactions. A cache miss never waits on fsync.
use super::*;
use axum::body::Bytes;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use tokio::sync::mpsc;

pub type Key = (i64, (i64, i64, i64));
const MIB: usize = 1024 * 1024;
const MAX_PENDING: usize = 8 * MIB;
const MAX_BATCH: usize = 2 * MIB;

#[derive(Default)]
struct Pending {
    entries: HashMap<Key, Bytes>,
    bytes: usize,
    peak: usize,
    peak_bytes: usize,
    stored: u64,
    evicted: u64,
    skipped: u64,
}
#[derive(Clone)]
pub struct Cache {
    tx: mpsc::Sender<Key>,
    pending: Arc<Mutex<Pending>>,
    limit: u64,
    batch: usize,
    contended: Arc<AtomicU64>,
}

// Writer-local FIFO. Rebuild once in file-ID order without reading originals.
// Both invalidations and cache writes update the ledger in their own transaction.
fn init(c: &rusqlite::Connection) -> Result<u64> {
    c.execute_batch("
    CREATE TEMP TABLE cache_size(bytes INTEGER NOT NULL);
    INSERT INTO cache_size VALUES(0);
    CREATE TEMP TABLE cached(seq INTEGER PRIMARY KEY,file INTEGER UNIQUE,bytes INTEGER NOT NULL);
    CREATE TEMP TRIGGER cache_added AFTER INSERT ON cached BEGIN
      UPDATE cache_size SET bytes=bytes+NEW.bytes;
    END;
    CREATE TEMP TRIGGER cache_removed AFTER DELETE ON cached BEGIN
      UPDATE cache_size SET bytes=bytes-OLD.bytes;
    END;
    INSERT INTO cached(file,bytes) SELECT file,length(thumb) FROM media WHERE thumb IS NOT NULL ORDER BY file;
    CREATE TEMP TRIGGER cache_deleted AFTER DELETE ON main.media WHEN OLD.thumb IS NOT NULL BEGIN
      DELETE FROM cached WHERE file=OLD.file;
    END;
    CREATE TEMP TRIGGER cache_inserted AFTER INSERT ON main.media BEGIN
      DELETE FROM cached WHERE file=NEW.file;
      INSERT INTO cached(file,bytes) SELECT NEW.file,length(NEW.thumb) WHERE NEW.thumb IS NOT NULL;
    END;
    CREATE TEMP TRIGGER cache_updated AFTER UPDATE OF thumb ON main.media BEGIN
      DELETE FROM cached WHERE file=OLD.file;
      INSERT INTO cached(file,bytes) SELECT NEW.file,length(NEW.thumb) WHERE NEW.thumb IS NOT NULL;
    END;")?;
    stored(c)
}
fn stored(c: &rusqlite::Connection) -> Result<u64> {
    Ok(c.prepare_cached("SELECT bytes FROM cache_size")?
        .query_row([], |r| r.get(0))?)
}

fn flush(
    c: &mut rusqlite::Connection,
    limit: u64,
    batch: Vec<(Key, Bytes)>,
) -> Result<(u64, u64, u64)> {
    // An optional cache batch should not hold the single writer
    // waiting for an external SQLite writer to release its lock.
    let prior: u64 = c.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    c.busy_timeout(std::time::Duration::ZERO)?;
    let attempt = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate);
    c.busy_timeout(std::time::Duration::from_millis(prior))?;
    let tx = attempt?;
    let mut evicted = 0;
    let mut skipped = 0;
    let mut used = stored(&tx)?;
    {
        let mut write = tx.prepare_cached(
            "UPDATE media SET thumb=? WHERE file=? AND thumb IS NULL AND EXISTS(
            SELECT 1 FROM files WHERE id=file AND mtime=? AND size=? AND inode=?)",
        )?;
        let mut eligible = tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM files JOIN media ON file=id
            WHERE id=? AND mtime=? AND size=? AND inode=? AND thumb IS NULL)",
        )?;
        let mut oldest = tx.prepare_cached("SELECT file,bytes FROM cached ORDER BY seq LIMIT 1")?;
        let mut clear = tx.prepare_cached("UPDATE media SET thumb=NULL WHERE file=?")?;
        let mut cleared = 0;
        // Never let one miss or a lower startup budget monopolize the writer.
        let mut trim = |used: &mut u64, wanted: u64| -> Result<()> {
            while *used + wanted > limit && evicted < 24 {
                let (id, bytes): (i64, u64) =
                    oldest.query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                if cleared > 0 && cleared + bytes > MAX_BATCH as u64 {
                    break;
                }
                clear.execute([id])?;
                cleared += bytes;
                *used -= bytes;
                evicted += 1;
            }
            Ok(())
        };
        trim(&mut used, 0)?;
        for ((id, (time, len, inode)), jpg) in batch {
            let bytes = jpg.len() as u64;
            if used + bytes > limit
                && !eligible.query_row(params![id, time, len, inode], |r| r.get::<_, bool>(0))?
            {
                continue;
            }
            trim(&mut used, bytes)?;
            if used + bytes > limit {
                skipped += 1;
                continue;
            }
            if write.execute(params![jpg.as_ref(), id, time, len, inode])? == 1 {
                used += bytes;
            }
        }
    }
    let bytes = stored(&tx)?;
    tx.commit()?;
    Ok((bytes, evicted, skipped))
}

impl Cache {
    pub async fn start(store: Store, batch: usize, limit: u64) -> Result<Self> {
        let stored = store.enqueue(|db| init(db)).await?;
        // Keep at most one waiting batch behind the in-flight write.
        // On a slow checkpoint subsequent renders can bypass persistence.
        let (tx, mut rx) = mpsc::channel::<Key>(batch);
        let pending = Arc::new(Mutex::new(Pending {
            stored,
            ..Default::default()
        }));
        let data = pending.clone();
        tokio::spawn(async move {
            let mut trim = stored > limit;
            let mut carry = None;
            loop {
                let mut keys = Vec::new();
                if trim {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                } else {
                    let first = match carry.take() {
                        Some(k) => k,
                        None => match rx.recv().await {
                            Some(k) => k,
                            None => break,
                        },
                    };
                    keys.push(first);
                    // A full batch is ready after a slow flush. Avoid adding
                    // another coalescing delay while the backlog drains.
                    if rx.len() + 1 < batch / 2 {
                        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                    }
                    let map = data.lock().unwrap();
                    let mut bytes = map.entries[&first].len();
                    while keys.len() < batch {
                        let Ok(key) = rx.try_recv() else { break };
                        bytes += map.entries[&key].len();
                        if bytes > MAX_BATCH {
                            carry = Some(key);
                            break;
                        }
                        keys.push(key);
                    }
                }
                let items = {
                    let map = data.lock().unwrap();
                    keys.iter().map(|k| (*k, map.entries[k].clone())).collect()
                };
                let result = store.enqueue(move |c| flush(c, limit, items)).await;
                let mut map = data.lock().unwrap();
                match result {
                    Ok((bytes, evicted, skipped)) => {
                        map.stored = bytes;
                        map.evicted += evicted;
                        map.skipped += skipped;
                        trim = bytes > limit;
                    }
                    Err(e) => {
                        map.skipped += keys.len() as u64;
                        tracing::warn!(%e,"thumbnail cache write skipped");
                    }
                }
                for key in keys {
                    let jpg = map.entries.remove(&key).unwrap();
                    map.bytes -= jpg.len();
                }
            }
        });
        Ok(Self {
            tx,
            pending,
            limit,
            batch,
            contended: Default::default(),
        })
    }
    // Called only after checking the grant and matching the open file's version.
    pub fn get(&self, key: Key) -> Option<Bytes> {
        self.pending.try_lock().ok()?.entries.get(&key).cloned()
    }
    pub fn insert(&self, key: Key, jpg: Bytes) {
        let Ok(mut map) = self.pending.try_lock() else {
            self.contended.fetch_add(1, Relaxed);
            return;
        };
        if map.entries.contains_key(&key) {
            return;
        }
        if jpg.len() > MIB || map.bytes + jpg.len() > MAX_PENDING || self.tx.try_send(key).is_err()
        {
            map.skipped += 1;
            return;
        }
        map.bytes += jpg.len();
        map.entries.insert(key, jpg);
        map.peak = map.peak.max(map.entries.len());
        map.peak_bytes = map.peak_bytes.max(map.bytes);
    }
    pub fn queued(&self) -> usize {
        self.pending.lock().unwrap().entries.len()
    }
    pub fn snapshot(&self) -> Value {
        let p = self.pending.lock().unwrap();
        json!({"limit_bytes":self.limit,"stored_at_flush":p.stored,"pending_bytes":p.bytes,
            "peak_pending_bytes":p.peak_bytes,"peak_queue":p.peak,"batch_limit":self.batch,
            "evicted":p.evicted,"skipped":p.skipped+self.contended.load(Relaxed)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cache_budget_and_invalidation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        store.enqueue(|db|{
            db.execute_batch("INSERT INTO users(name,hash) VALUES('fixture','test');
            INSERT INTO files(owner,path,size,mtime,inode) VALUES (1,'one',1,2,3),(1,'two',1,2,3),(1,'three',1,2,3);
            INSERT INTO media(file,mime,thumb) VALUES(1,'image/jpeg',zeroblob(6)),(2,'image/jpeg',zeroblob(6)),(3,'image/jpeg',NULL);")?;
            assert_eq!(init(db)?,12);
            assert_eq!(flush(db,10,vec![])?,(6,1,0));
            let item=|time|((3,(time,1,3)),Bytes::from_static(b"12345"));
            assert_eq!(flush(db,10,vec![item(1)])?,(6,0,0));
            assert_eq!(flush(db,10,vec![item(2)])?,(5,1,0));
            assert_eq!(db.query_row("SELECT count(*) FROM media",[],|row|row.get::<_,usize>(0))?,3);
            db.execute_batch("BEGIN; UPDATE files SET size=10 WHERE id=3;")?;
            assert_eq!(stored(db)?,0);
            db.execute_batch("ROLLBACK")?;
            assert_eq!(stored(db)?,5);
            db.execute_batch("INSERT OR REPLACE INTO media(file,mime) VALUES(3,'image/jpeg')")?;
            assert_eq!(stored(db)?,0);
            Ok(())
        }).await
    }
}
