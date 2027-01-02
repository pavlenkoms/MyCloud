use super::*;
use std::{
    fs::File,
    io::{Read, Seek},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, sync::OnceCell};

const MAX_INPUT: u64 = 256 * 1024 * 1024;
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

pub struct Camera {
    slot: Semaphore,
    heic: OnceCell<bool>,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            slot: Semaphore::new(1),
            heic: OnceCell::new(),
        }
    }
}

impl Camera {
    pub fn status(&self) -> Value {
        json!({"heic_hevc":self.heic.get(),"raw_embedded_jpeg":true,
            "pixel_limit":32000000,"timeout_seconds":TIMEOUT.as_secs(),"workers":1})
    }

    pub async fn probe(&self) -> bool {
        *self
            .heic
            .get_or_init(|| async {
                let probe = || -> Result<File> {
                    let mut file = tempfile::tempfile()?;
                    file.write_all(include_bytes!("testsrc.heic"))?;
                    file.rewind()?;
                    Ok(file)
                };
                let Ok(file) = probe() else { return false };
                let Ok(_slot) = self.slot.acquire().await else {
                    return false;
                };
                decode(file, false).await.is_ok()
            })
            .await
    }

    pub async fn render(&self, app: &App, file: File, kind: &str) -> Result<Vec<u8>> {
        let raw = kind == "image/x-raw";
        ensure!(file.metadata()?.len() <= MAX_INPUT, "too large");
        if !raw {
            ensure!(self.probe().await, "invalid type");
        }
        let _slot = tokio::time::timeout(Duration::from_secs(2), async {
            let one = self.slot.acquire().await?;
            let worker = app.preview.acquire(preview::Slot::Decode).await;
            let cpu = app.cpu.acquire().await?;
            Ok::<_, tokio::sync::AcquireError>((one, worker, cpu))
        })
        .await
        .map_err(|_| anyhow::anyhow!("queue full"))??;
        let start = Instant::now();
        let data = decode(file, raw)
            .await
            .map_err(|_| anyhow::anyhow!("invalid type"))?;
        app.metrics.thumb_decode(start.elapsed());
        Ok(data)
    }
}

// The parent supplies a read-only descriptor, never a path from the request.
// Validate the container inside the same time and memory limits as the codec.
pub fn worker() -> Result<()> {
    use std::os::{fd::AsFd, unix::process::CommandExt};
    let mut file = File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    let Some(program) = std::env::args_os().nth(2) else {
        std::io::stdout().write_all(&cloud_media::camera::raw_preview(file)?)?;
        return Ok(());
    };
    let mut prefix = Vec::new();
    (&mut file).take(1024 * 1024).read_to_end(&mut prefix)?;
    let graph = cloud_media::heif::filter(&prefix)?;
    file.rewind()?;
    // Descriptor-only input. No filenames, playlists or network protocols.
    let err = std::process::Command::new(program)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-max_alloc",
            "134217728",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-protocol_whitelist",
            "fd",
            "-codec_whitelist",
            "hevc,av1,libdav1d,libaom-av1,mjpeg",
            "-max_pixels",
            "32000000",
            "-f",
            "mov",
            "-fd",
            "0",
            "-noautorotate",
            "-i",
            "fd:",
            "-filter_complex_threads",
            "1",
            "-filter_complex",
            &graph,
            "-map",
            "[out]",
            "-map_metadata",
            "-1",
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "mjpeg",
            "pipe:1",
        ])
        .exec();
    Err(err.into())
}

async fn decode(file: File, raw: bool) -> Result<Vec<u8>> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("camera-preview");
    if !raw {
        cmd.arg(std::env::var_os("CLOUD_FFMPEG").unwrap_or_else(|| "ffmpeg".into()));
    }
    cmd.kill_on_drop(true)
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_clear()
        // A tiled image creates decoder threads per input. Avoid reserving
        // a separate glibc arena per thread inside the address-space cap.
        .env("MALLOC_ARENA_MAX", "1")
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    #[cfg(target_os = "linux")]
    // SAFETY: only async-signal-safe setrlimit calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            if !raw {
                let stack = libc::rlimit {
                    rlim_cur: 2 * 1024 * 1024,
                    rlim_max: 2 * 1024 * 1024,
                };
                if libc::setrlimit(libc::RLIMIT_STACK, &stack) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            for (resource, limit) in [
                (libc::RLIMIT_AS, 640 * 1024 * 1024),
                (libc::RLIMIT_CPU, 5),
                (libc::RLIMIT_CORE, 0),
            ] {
                let bound = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(resource, &bound) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let mut out = child.stdout.take().unwrap().take(MAX_OUTPUT + 1);
    let mut bytes = Vec::new();
    let result = tokio::time::timeout(TIMEOUT, async {
        out.read_to_end(&mut bytes).await?;
        ensure!(bytes.len() as u64 <= MAX_OUTPUT);
        ensure!(child.wait().await?.success());
        cloud_media::camera::validate_preview(&bytes)
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        let _ = child.kill().await;
        anyhow::bail!("preview unavailable");
    }
    Ok(bytes)
}
