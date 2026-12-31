use super::*;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use tokio::sync::{mpsc, oneshot};

type Job = (fs::Upload, oneshot::Sender<Result<()>>);
#[derive(Clone)]
pub struct Uploads {
    tx: mpsc::Sender<Job>,
    commits: Arc<AtomicU64>,
    files: Arc<AtomicU64>,
}
impl Uploads {
    pub fn start(store: Store) -> Self {
        let (tx, mut rx) = mpsc::channel::<Job>(64);
        let commits = Arc::new(AtomicU64::new(0));
        let files = Arc::new(AtomicU64::new(0));
        let (batches, count) = (commits.clone(), files.clone());
        tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                let mut jobs = vec![first];
                tokio::time::sleep(std::time::Duration::from_millis(4)).await;
                while jobs.len() < 16 {
                    if let Ok(job) = rx.try_recv() {
                        jobs.push(job)
                    } else {
                        break;
                    }
                }
                let (items, replies): (Vec<_>, Vec<_>) = jobs.into_iter().unzip();
                let root = store.root.clone();
                match store
                    .enqueue(move |c| fs::create_batch(c, &root, items))
                    .await
                {
                    Ok(results) => {
                        batches.fetch_add(1, Relaxed);
                        count.fetch_add(
                            results.iter().filter(|r| r.is_ok()).count() as u64,
                            Relaxed,
                        );
                        for (reply, result) in replies.into_iter().zip(results) {
                            let _ = reply.send(result);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(%e,"upload batch failed");
                        for reply in replies {
                            let _ = reply.send(Err(anyhow::anyhow!(e.to_string())));
                        }
                    }
                }
            }
        });
        Self { tx, commits, files }
    }
    pub async fn put(&self, item: fs::Upload) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .try_send((item, reply))
            .map_err(|_| anyhow::anyhow!("queue full"))?;
        rx.await?
    }
    pub fn stats(&self) -> Value {
        json!({"commits":self.commits.load(Relaxed),"files":self.files.load(Relaxed),"queued":self.tx.max_capacity()-self.tx.capacity()})
    }
}
