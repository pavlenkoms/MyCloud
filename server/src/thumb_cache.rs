//! Write derived thumbnails in short transactions. A cache miss never waits on fsync.
use super::*;
use axum::body::Bytes;
use tokio::sync::mpsc;

pub type Key = (i64, (i64, i64, i64));
type Pending = Arc<Mutex<HashMap<Key, Bytes>>>;
#[derive(Clone)]
pub struct Cache {
    tx: mpsc::Sender<Key>,
    pending: Pending,
}
impl Cache {
    pub fn start(store: Store) -> Self {
        let (tx, mut rx) = mpsc::channel::<Key>(64);
        let pending: Pending = Default::default();
        let data = pending.clone();
        tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                let mut keys = vec![first];
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                while keys.len() < 24 {
                    if let Ok(key) = rx.try_recv() {
                        keys.push(key)
                    } else {
                        break;
                    }
                }
                let batch: Vec<_> = {
                    let map = data.lock().unwrap();
                    keys.iter()
                        .filter_map(|k| map.get(k).map(|v| (*k, v.clone())))
                        .collect()
                };
                let result = store
                    .enqueue(move |c| {
                        // An optional cache batch should not hold the single writer
                        // waiting for an external SQLite writer to release its lock.
                        let prior: u64 =
                            c.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
                        c.busy_timeout(std::time::Duration::ZERO)?;
                        let attempt = rusqlite::Transaction::new_unchecked(
                            c,
                            rusqlite::TransactionBehavior::Immediate,
                        );
                        c.busy_timeout(std::time::Duration::from_millis(prior))?;
                        let tx = attempt?;
                        {
                            let mut write = tx.prepare_cached(
                                "UPDATE media SET thumb=? WHERE file=? AND EXISTS(
                            SELECT 1 FROM files WHERE id=file AND mtime=? AND size=? AND inode=?)",
                            )?;
                            for ((id, (time, len, inode)), jpg) in batch {
                                write.execute(params![jpg.as_ref(), id, time, len, inode])?;
                            }
                        }
                        tx.commit()?;
                        Ok(())
                    })
                    .await;
                if let Err(e) = result {
                    tracing::warn!(%e,"thumbnail cache write skipped")
                }
                let mut map = data.lock().unwrap();
                for key in keys {
                    map.remove(&key);
                }
            }
        });
        Self { tx, pending }
    }
    // Called only after checking the grant and matching the open file's version.
    pub fn get(&self, key: Key) -> Option<Bytes> {
        self.pending.try_lock().ok()?.get(&key).cloned()
    }
    pub fn insert(&self, key: Key, jpg: Bytes) {
        let Ok(mut map) = self.pending.try_lock() else {
            return;
        };
        if jpg.len() <= 1024 * 1024 && !map.contains_key(&key) && self.tx.try_send(key).is_ok() {
            map.insert(key, jpg);
        }
    }
    pub fn queued(&self) -> usize {
        self.pending.lock().unwrap().len()
    }
}
