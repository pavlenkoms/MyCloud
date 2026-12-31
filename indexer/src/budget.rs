use super::*;
use std::time::Instant;

#[derive(Default, Clone, serde::Serialize)]
pub struct Progress {
    pub phase: &'static str,
    pub trigger: &'static str,
    pub started: u64,
    pub completed: u64,
    pub runs: u64,
    pub recovered: bool,
    pub examined: usize,
    pub changes: usize,
    pub errors: usize,
    pub media_checked: usize,
    pub read_kib: usize,
    pub iowait: f64,
    pub slowed: bool,
    pub active_ms: u64,
    pub paused_ms: u64,
    pub cursor: i64,
    pub batch_limit: usize,
}
#[derive(Clone, Default)]
pub struct Monitor(Arc<Mutex<Progress>>);
impl Monitor {
    pub fn snapshot(&self) -> Progress {
        self.0.lock().unwrap().clone()
    }
    pub fn update(&self, f: impl FnOnce(&mut Progress)) {
        f(&mut self.0.lock().unwrap())
    }
}

#[derive(Clone)]
pub struct Budget {
    pub report: Monitor,
    pub cfg: Arc<Config>,
    pub gate: Arc<tokio::sync::Mutex<()>>,
    pub batch: usize,
    cores: usize,
}

fn ticks() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let fields: Vec<u64> = text
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|s| s.parse().ok())
        .collect();
    Some((fields.iter().sum(), *fields.get(4)?))
}
fn pressure(old: (u64, u64), new: (u64, u64)) -> f64 {
    100. * new.1.saturating_sub(old.1) as f64 / new.0.saturating_sub(old.0).max(1) as f64
}

impl Budget {
    pub fn new(cfg: Config) -> Self {
        let report = Monitor::default();
        let monitor = report.clone();
        tokio::spawn(async move {
            let Some(mut old) = ticks() else { return };
            loop {
                sleep(Duration::from_secs(1)).await;
                if let Some(new) = ticks() {
                    monitor.update(|p| p.iowait = pressure(old, new));
                    old = new;
                }
            }
        });
        // Reserve at most a quarter of the budget for a batch, including temporary
        // path copies, sqlite parameters and a bounded channel of changed paths.
        let batch = cfg.batch.min(cfg.index_memory_mb * 1024 / 4 / 32);
        report.update(|p| {
            p.batch_limit = batch;
            p.phase = "waiting"
        });
        Self {
            report,
            cfg: Arc::new(cfg),
            batch,
            gate: Default::default(),
            cores: std::thread::available_parallelism().map_or(1, usize::from),
        }
    }
    // Both scanners share this gate. Charge elapsed work (including DB and disk
    // waits) as if a full core was busy. At most one batch may burst ahead.
    pub async fn pace(&self, start: Instant, entries: usize, kib: usize, busy: bool) {
        let elapsed = start.elapsed().as_secs_f64();
        let cfg = &self.cfg;
        let slow = self.report.snapshot().iowait >= cfg.iowait_percent as f64;
        let factor = if slow {
            4.
        } else if busy {
            2.
        } else {
            1.
        };
        let cpu = (self.cores * cfg.index_cpu_percent) as f64 / 100.;
        let target = (elapsed / cpu)
            .max(factor * entries as f64 / cfg.entries_per_second as f64)
            .max(factor * kib as f64 / cfg.index_read_kib as f64);
        let delay = (target - elapsed).max(0.);
        self.report.update(|p| {
            p.slowed = slow || busy;
            p.read_kib += kib;
            p.active_ms += (elapsed * 1000.).round() as u64;
            p.paused_ms += (delay * 1000.).round() as u64;
        });
        if delay > 0. {
            sleep(Duration::from_secs_f64(delay)).await
        }
    }
}
#[test]
fn iowait_samples() {
    assert_eq!(pressure((100, 5), (200, 25)), 20.);
    assert_eq!(pressure((200, 25), (300, 20)), 0.);
}
