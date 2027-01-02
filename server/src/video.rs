use super::*;
use std::{
    fs::File,
    io::Seek,
    process::Stdio,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio::{process::Command, sync::OnceCell};

pub struct Playback {
    pub slots: Semaphore,
    limit: usize,
    probe: OnceCell<bool>,
    disabled: AtomicBool,
    hardware: AtomicU64,
    software: AtomicU64,
    fallback: AtomicU64,
    rejected: AtomicU64,
    failed: AtomicU64,
    cancelled: AtomicU64,
    completed: AtomicU64,
}

struct Pending<'a>(Option<&'a AtomicU64>);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Some(counter) = self.0 {
            counter.fetch_add(1, Relaxed);
        }
    }
}

impl Playback {
    pub fn start(limit: usize) -> Arc<Self> {
        let state = Arc::new(Self {
            slots: Semaphore::new(limit),
            limit,
            probe: OnceCell::new(),
            disabled: false.into(),
            hardware: 0.into(),
            software: 0.into(),
            fallback: 0.into(),
            rejected: 0.into(),
            failed: 0.into(),
            cancelled: 0.into(),
            completed: 0.into(),
        });
        let worker = state.clone();
        tokio::spawn(async move {
            let Ok(_slot) = worker.slots.acquire().await else {
                return;
            };
            let ok = probe().await.unwrap_or(false);
            let _ = worker.probe.set(ok);
        });
        state
    }

    pub fn status(&self) -> Value {
        json!({"limit":self.limit,"active":self.limit-self.slots.available_permits(),
            "vaapi_h264":self.probe.get(),"disabled":self.disabled.load(Relaxed),
            "hardware_attempts":self.hardware.load(Relaxed),"software_attempts":self.software.load(Relaxed),
            "fallbacks":self.fallback.load(Relaxed),"rejected":self.rejected.load(Relaxed),
            "failed":self.failed.load(Relaxed),"cancelled":self.cancelled.load(Relaxed),
            "completed":self.completed.load(Relaxed)})
    }

    pub async fn run(
        &self,
        app: &App,
        mut file: File,
        mime: &str,
        poster: bool,
    ) -> Result<NamedTempFile> {
        let format = match mime {
            "video/mp4" | "video/quicktime" => "mov",
            "video/webm" => "matroska",
            "video/ogg" => "ogg",
            _ => anyhow::bail!("invalid type"),
        };
        let _slot = self.slots.try_acquire().map_err(|_| {
            self.rejected.fetch_add(1, Relaxed);
            anyhow::anyhow!("queue full")
        })?;
        let mut pending = Pending(Some(&self.cancelled));
        let hardware =
            format == "mov" && self.probe.get() == Some(&true) && !self.disabled.load(Relaxed);
        let work = async {
            for hw in [true, false] {
                if hw && !hardware {
                    continue;
                }
                let path = NamedTempFile::new_in(app.store.root.join("tmp"))?;
                file.rewind()?;
                if hw { &self.hardware } else { &self.software }.fetch_add(1, Relaxed);
                let attempt = convert(&file, format, poster, hw, &path);
                // Leave time for a CPU retry when the driver hangs.
                let ok = if hw {
                    matches!(
                        tokio::time::timeout(
                            Duration::from_secs(if poster { 6 } else { 240 }),
                            attempt
                        )
                        .await,
                        Ok(Ok(true))
                    )
                } else {
                    attempt.await?
                };
                if ok {
                    return Ok(path);
                }
                if hw {
                    self.disabled.store(true, Relaxed);
                    self.fallback.fetch_add(1, Relaxed);
                }
            }
            anyhow::bail!("invalid type")
        };
        let result = tokio::time::timeout(Duration::from_secs(if poster { 20 } else { 600 }), work)
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("invalid type")));
        pending.0 = None;
        if result.is_ok() {
            &self.completed
        } else {
            &self.failed
        }
        .fetch_add(1, Relaxed);
        result
    }
}

fn command(hardware: bool) -> Command {
    let mut cmd = Command::new(std::env::var_os("CLOUD_FFMPEG").unwrap_or_else(|| "ffmpeg".into()));
    cmd.kill_on_drop(true)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-nostdin", "-v", "error", "-xerror"]);
    if hardware {
        cmd.args([
            "-hwaccel",
            "vaapi",
            "-hwaccel_device",
            "/dev/dri/renderD128",
            "-hwaccel_output_format",
            "vaapi",
        ]);
    }
    cmd
}

// Force a surface download so silent software fallback cannot pass the probe.
async fn probe() -> Result<bool> {
    let mut input = tempfile::tempfile()?;
    input.write_all(include_bytes!("probe.h264"))?;
    input.rewind()?;
    let mut cmd = command(true);
    cmd.stdin(input).args([
        "-threads",
        "1",
        "-f",
        "h264",
        "-i",
        "/dev/stdin",
        "-frames:v",
        "1",
        "-vf",
        "hwdownload,format=nv12",
        "-abort_on",
        "empty_output",
        "-f",
        "null",
        "-",
    ]);
    Ok(tokio::time::timeout(Duration::from_secs(4), cmd.status())
        .await??
        .success())
}

async fn convert(
    file: &File,
    format: &str,
    poster: bool,
    hardware: bool,
    path: &NamedTempFile,
) -> Result<bool> {
    let mut cmd = command(hardware);
    cmd.stdin(file.try_clone()?).args([
        "-y",
        "-max_alloc",
        "134217728",
        "-protocol_whitelist",
        "file",
        "-threads",
        "1",
        "-filter_threads",
        "1",
        "-f",
        format,
        "-i",
        "/dev/stdin",
        "-map",
        "0:v:0",
        "-map_metadata",
        "-1",
        "-threads",
        "1",
    ]);
    let filter = if hardware {
        "hwdownload,format=nv12,"
    } else {
        ""
    };
    if poster {
        cmd.args([
            "-frames:v",
            "1",
            "-vf",
            &format!("{filter}scale=480:480:force_original_aspect_ratio=decrease"),
            "-f",
            "mjpeg",
        ]);
    } else {
        cmd.args([
            "-map",
            "0:a:0?",
            "-vf",
            &format!(
                "{filter}scale=1280:720:force_original_aspect_ratio=decrease:force_divisible_by=2"
            ),
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
            "-fs",
            "2147483648",
            "-f",
            "mp4",
        ]);
    }
    let status = cmd
        .arg(path.path())
        .status()
        .await
        .map_err(|_| anyhow::anyhow!("invalid type"))?;
    let size = path.as_file().metadata()?.len();
    Ok(status.success() && size > 0 && size < 2147483648)
}
