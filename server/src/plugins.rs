//! Built-in modules only. Each module has its own cursor and worker, never the DB handle.
use super::*;
use cloud_storage::events::NodeEvent;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use tokio::sync::broadcast::error::RecvError;

pub trait Plugin: Send + 'static {
    fn name(&self) -> &'static str;
    fn on_event(&mut self, event: &NodeEvent);
}

#[derive(Default)]
struct State {
    processed: AtomicU64,
    missed: AtomicU64,
    failed: AtomicBool,
}

#[derive(Default)]
pub struct Registry {
    modules: HashMap<&'static str, Arc<State>>,
    counts: Arc<[AtomicU64; 5]>,
}

struct FileStats(Arc<[AtomicU64; 5]>);
const OPERATIONS: [&str; 5] = ["created", "updated", "moved", "deleted", "restored"];
impl Plugin for FileStats {
    fn name(&self) -> &'static str {
        "file_stats"
    }
    fn on_event(&mut self, event: &NodeEvent) {
        if let Some(idx) = OPERATIONS
            .iter()
            .position(|op| Some(*op) == event.event.strip_prefix("files:node:"))
        {
            self.0[idx].fetch_add(1, Relaxed);
        }
    }
}

impl Registry {
    pub fn start(store: &Store) -> Result<Self> {
        let mut registry = Self::default();
        registry.register(store, FileStats(registry.counts.clone()))?;
        Ok(registry)
    }
    pub fn register(&mut self, store: &Store, mut module: impl Plugin) -> Result<()> {
        let name = module.name();
        ensure!(
            !name.is_empty() && !self.modules.contains_key(name),
            "duplicate or empty plugin name"
        );
        let mut events = store.subscribe();
        let state = Arc::new(State::default());
        let stats = state.clone();
        std::thread::Builder::new()
            .name(format!("plugin-{name}"))
            .spawn(move || loop {
                match events.blocking_recv() {
                    Ok(event) => {
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            module.on_event(&event)
                        }))
                        .is_err()
                        {
                            stats.failed.store(true, Relaxed);
                            tracing::error!(name, "plugin stopped");
                            break;
                        }
                        stats.processed.fetch_add(1, Relaxed);
                    }
                    Err(RecvError::Lagged(n)) => {
                        stats.missed.fetch_add(n, Relaxed);
                    }
                    Err(RecvError::Closed) => break,
                }
            })?;
        self.modules.insert(name, state);
        Ok(())
    }
    pub fn snapshot(&self) -> Value {
        let mut out = json!({});
        for (name, s) in &self.modules {
            out[*name] = json!({"processed":s.processed.load(Relaxed),"missed":s.missed.load(Relaxed),"failed":s.failed.load(Relaxed)});
        }
        for (key, n) in OPERATIONS.iter().zip(self.counts.iter()) {
            out["file_stats"][*key] = json!(n.load(Relaxed));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fault;
    impl Plugin for Fault {
        fn name(&self) -> &'static str {
            "fault"
        }
        fn on_event(&mut self, _: &NodeEvent) {
            panic!("fixture")
        }
    }
    #[tokio::test]
    async fn panic_isolated_and_duplicate_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let mut registry = Registry::start(&store)?;
        registry.register(&store, Fault)?;
        assert!(registry.register(&store, Fault).is_err());
        let root = store.root.clone();
        store
            .enqueue(move |c| {
                let uid = c.add_user("test", "unused")?;
                std::fs::create_dir(root.join("files/1"))?;
                fs::mutate(c, &root, uid, "x", Op::Mkdir)?;
                fs::mutate(c, &root, uid, "x", Op::Delete)
            })
            .await?;
        for _ in 0..100 {
            let stats = registry.snapshot();
            if stats["fault"]["failed"] == true && stats["file_stats"]["deleted"] == 1 {
                assert_eq!(stats["file_stats"]["created"], 1);
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        anyhow::bail!("plugin timeout")
    }
}
