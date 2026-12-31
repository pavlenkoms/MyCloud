use super::*;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Default)]
pub struct Metrics {
    read_us: AtomicU64,
    decode_us: AtomicU64,
    decoded: AtomicU64,
    requests: AtomicU64,
    slow: AtomicU64,
    rejected: AtomicU64,
    elapsed_us: AtomicU64,
    cpu: AtomicU64,
    peak: AtomicU64,
    queue_high: AtomicU64,
}
fn usage() -> (f64, u64) {
    let mut data = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage initializes the struct on success. Never read it on error.
    let r = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, data.as_mut_ptr()) != 0 {
            return (0., 0);
        }
        data.assume_init()
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    (
        seconds(r.ru_utime) + seconds(r.ru_stime),
        r.ru_maxrss as u64 * unit,
    )
}
impl Metrics {
    pub fn thumb_read(&self, time: std::time::Duration) {
        self.read_us.fetch_add(time.as_micros() as u64, Relaxed);
    }
    pub fn thumb_decode(&self, time: std::time::Duration) {
        self.decode_us.fetch_add(time.as_micros() as u64, Relaxed);
        self.decoded.fetch_add(1, Relaxed);
    }
    pub fn record(&self, duration: std::time::Duration, status: u16, slow: bool) {
        self.requests.fetch_add(1, Relaxed);
        self.elapsed_us
            .fetch_add(duration.as_micros() as u64, Relaxed);
        if slow {
            self.slow.fetch_add(1, Relaxed);
        }
        if matches!(status, 429 | 503) {
            self.rejected.fetch_add(1, Relaxed);
        }
    }
    pub fn start(app: App) {
        tokio::spawn(async move {
            let mut last = Instant::now();
            let mut cpu = usage().0;
            let mut n = 0;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let (seconds, peak) = usage();
                let percent = (seconds - cpu) * 100. / last.elapsed().as_secs_f64();
                cpu = seconds;
                last = Instant::now();
                app.metrics.cpu.store((percent * 100.) as u64, Relaxed);
                app.metrics.peak.store(peak, Relaxed);
                app.metrics
                    .queue_high
                    .fetch_max(app.store.queued() as u64, Relaxed);
                n += 1;
                if n % 30 == 0 {
                    tracing::info!(metrics=%app.metrics.snapshot(&app),"resources");
                }
            }
        });
    }
    pub fn snapshot(&self, app: &App) -> Value {
        let requests = self.requests.load(Relaxed);
        let cfg = &app.cfg;
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let cpu = self.cpu.load(Relaxed) as f64 / 100.;
        json!({
            "thumbnail_work":{"decoded":self.decoded.load(Relaxed),"prefetch_ms":self.read_us.load(Relaxed)/1000,
                "render_ms":self.decode_us.load(Relaxed)/1000,"free_buffers":app.prefetch.available_permits()},
            "requests":requests,"slow_requests":self.slow.load(Relaxed),"overloaded":self.rejected.load(Relaxed),
            "mean_ms":self.elapsed_us.load(Relaxed) as f64/1000./requests.max(1) as f64,
            "cores":cores,"cpu_percent":cpu,"capacity_percent":cpu/cores as f64,"peak_rss_bytes":self.peak.load(Relaxed),
            "queue":app.store.queued(),"queue_high":self.queue_high.load(Relaxed),
            "free_io":app.io.available_permits(),"free_cpu":app.cpu.available_permits(),"free_video":app.video.available_permits(),
            "workers":tokio::runtime::Handle::current().metrics().num_workers(),"cpu_limit":cfg.cpu,
            "uploads":app.uploads.stats(),"thumb_queue":app.thumbs.queued(),"fast_jpeg":cfg!(feature="fast-jpeg"),
            "index":app.index.snapshot(),
            "limits":{"cpu_percent":cfg.index_cpu_percent,"memory_mb":cfg.index_memory_mb,
            "entries_per_second":cfg.entries_per_second,"read_kib":cfg.index_read_kib,"iowait_percent":cfg.iowait_percent}
        })
    }
}
