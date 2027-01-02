//! Limit thumbnail work independently of the shared CPU pool used by ZIP.
use super::*;
use tokio::sync::Notify;

#[cfg(target_os = "linux")]
fn device(root: &std::path::Path) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let dev = root.metadata().ok()?.dev();
    let mut path = std::fs::canonicalize(format!(
        "/sys/dev/block/{}:{}",
        libc::major(dev),
        libc::minor(dev)
    ))
    .ok()?;
    if path.join("partition").exists() {
        path.pop();
    }
    // Stacked volumes may mix media types.
    if std::fs::read_dir(path.join("slaves"))
        .ok()?
        .next()
        .is_some()
    {
        return None;
    }
    match std::fs::read_to_string(path.join("queue/rotational"))
        .ok()?
        .trim()
    {
        "0" => Some("ssd"),
        "1" => Some("hdd"),
        _ => None,
    }
}
#[cfg(not(target_os = "linux"))]
fn device(_: &std::path::Path) -> Option<&'static str> {
    None
}

#[derive(Clone, Copy)]
struct Profile {
    name: &'static str,
    workers: usize,
    buffers: usize,
    slow_ms: u64,
    batch: usize,
}
impl Profile {
    fn new(name: &str, cpu: usize) -> Self {
        let (name, workers, buffers, slow_ms, batch) = match name {
            "ssd" => ("ssd", cpu.min(12), 12, 75, 24),
            "hdd" => ("hdd", cpu.min(8), 8, 300, 24),
            _ => ("conservative", cpu.min(2), 4, 150, 8),
        };
        Self {
            name,
            workers,
            buffers: buffers.min(workers * 3),
            slow_ms,
            batch,
        }
    }
}

#[derive(Default)]
struct State {
    workers: usize,
    buffers: usize,
    decoding: usize,
    reading: usize,
    busy_ticks: usize,
    quiet: usize,
    reason: &'static str,
    reads: u64,
    read_us: u64,
    last_ms: u64,
    reductions: u64,
}
impl State {
    fn sample(&mut self, profile: Profile, cpu: f64, memory: bool, queue: bool) {
        self.last_ms = self.read_us.checked_div(self.reads).unwrap_or(0) / 1000;
        self.read_us = 0;
        self.reads = 0;
        self.busy_ticks = if cpu >= 98.0 { self.busy_ticks + 1 } else { 0 };
        self.reason = if memory {
            "memory"
        } else if queue {
            "queue"
        } else if self.last_ms >= profile.slow_ms {
            "read"
        } else if self.busy_ticks >= 2 {
            "cpu"
        } else {
            "none"
        };
        if self.reason != "none" {
            let old = (self.workers, self.buffers);
            self.quiet = 0;
            self.buffers = self.buffers.div_ceil(2);
            if self.reason != "read" {
                self.workers = self.workers.saturating_sub(1).max(1);
            }
            if old != (self.workers, self.buffers) {
                self.reductions += 1;
            }
        } else {
            self.quiet += 1;
            if self.quiet >= 3 {
                self.workers = (self.workers + 1).min(profile.workers);
                self.buffers = (self.buffers + 2).min(profile.buffers);
            }
        }
    }
}

pub struct Control {
    profile: Profile,
    pub requests: Semaphore,
    state: Mutex<State>,
    changed: Notify,
}
#[derive(Clone, Copy)]
pub enum Slot {
    Buffer,
    Decode,
}
pub struct Permit(Arc<Control>, Slot);
impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        match self.1 {
            Slot::Buffer => state.reading -= 1,
            Slot::Decode => state.decoding -= 1,
        }
        drop(state);
        self.0.changed.notify_waiters();
    }
}
impl Control {
    pub fn new(cfg: &Config) -> Arc<Self> {
        let name = match cfg.preview_profile.as_str() {
            "auto" => device(&cfg.data).unwrap_or("conservative"),
            other => other,
        };
        let cpu = cfg
            .cpu
            .min(std::thread::available_parallelism().map_or(1, usize::from));
        Self::with_profile(Profile::new(name, cpu), cfg.io)
    }
    fn with_profile(profile: Profile, io: usize) -> Arc<Self> {
        Arc::new(Self {
            profile,
            // Keep capacity available for listings, Range reads and uploads.
            requests: Semaphore::new((io - io / 8).min(24)),
            state: Mutex::new(State {
                workers: profile.workers,
                buffers: profile.buffers,
                reason: "none",
                ..Default::default()
            }),
            changed: Notify::new(),
        })
    }
    pub fn batch(&self) -> usize {
        self.profile.batch
    }
    pub fn read(&self, elapsed: std::time::Duration) {
        let mut s = self.state.lock().unwrap();
        s.reads += 1;
        s.read_us += elapsed.as_micros() as u64;
    }
    pub fn sample(&self, cpu: f64, memory: bool, queue: bool) {
        self.state
            .lock()
            .unwrap()
            .sample(self.profile, cpu, memory, queue);
        self.changed.notify_waiters();
    }
    pub async fn acquire(self: &Arc<Self>, slot: Slot) -> Permit {
        loop {
            // Register before checking availability so a concurrent release
            // cannot be lost. Dropping a waiting future reserves nothing.
            let changed = self.changed.notified();
            {
                let mut s = self.state.lock().unwrap();
                match slot {
                    Slot::Buffer if s.reading < s.buffers => {
                        s.reading += 1;
                        return Permit(self.clone(), slot);
                    }
                    Slot::Decode if s.decoding < s.workers => {
                        s.decoding += 1;
                        return Permit(self.clone(), slot);
                    }
                    _ => {}
                }
            }
            changed.await;
        }
    }
    pub fn free(&self) -> usize {
        let s = self.state.lock().unwrap();
        s.buffers.saturating_sub(s.reading)
    }
    pub fn snapshot(&self) -> Value {
        let s = self.state.lock().unwrap();
        json!({"profile":self.profile.name,"workers":s.workers,"max_workers":self.profile.workers,
            "buffers":s.buffers,"max_buffers":self.profile.buffers,"active":s.decoding,"in_buffers":s.reading,
            "read_ms":s.last_ms,"pressure":s.reason,"reductions":s.reductions})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn pressure_and_recovery() {
        let c = Control::with_profile(Profile::new("hdd", 4), 16);
        assert_eq!(c.requests.available_permits(), 14);
        let slots: Vec<_> =
            futures_util::future::join_all((0..4).map(|_| c.acquire(Slot::Decode))).await;
        c.sample(0., true, false);
        assert_eq!(c.snapshot()["workers"], 3);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(5), c.acquire(Slot::Decode))
                .await
                .is_err()
        );
        drop(slots);
        let permit = c.acquire(Slot::Decode).await;
        drop(permit);
        c.sample(0., false, true);
        assert_eq!(c.snapshot()["workers"], 2);
        c.sample(99., false, false);
        c.sample(99., false, false);
        assert_eq!(c.snapshot()["workers"], 1);
        for _ in 0..6 {
            c.sample(0., false, false);
        }
        assert_eq!(c.snapshot()["workers"], 4);
        assert_eq!(c.free(), 8);
        c.read(std::time::Duration::from_millis(310));
        c.sample(0., false, false);
        assert_eq!(c.free(), 4);
        assert_eq!(c.snapshot()["pressure"], "read");
        assert_eq!(Profile::new("ssd", 4).buffers, 12);
        assert_eq!(Profile::new("unknown", 4).workers, 2);
    }
}
