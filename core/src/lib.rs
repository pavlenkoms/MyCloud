use anyhow::{ensure, Result};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
#[derive(serde::Deserialize, Clone)]
pub struct Config {
    pub x_accel: bool,
    pub slow_ms: u64,
    pub session_seconds: u64,
    pub log_level: String,
    pub log_target: String,
    pub trash_percent: u64,
    pub listen: String,
    pub data: PathBuf,
    pub io: usize,
    pub video_workers: usize,
    pub cpu: usize,
    pub trash_days: u64,
    pub scan_seconds: u64,
    pub debounce_seconds: u64,
    pub batch: usize,
    pub entries_per_second: usize,
    pub depth: usize,
    pub scan_start_hour: u64,
    pub scan_end_hour: u64,
    pub index_cpu_percent: usize,
    pub index_memory_mb: usize,
    pub index_read_kib: usize,
    pub iowait_percent: usize,
}
impl Config {
    pub fn load() -> Result<Self> {
        let file = match std::fs::read_to_string("config.toml") {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        Self::parse(&file, |k| std::env::var(k).ok())
    }
    fn parse(file: &str, env: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut t: toml::Table = toml::from_str(include_str!("../../config.toml.example"))?;
        for (k, v) in toml::from_str::<toml::Table>(file)? {
            ensure!(t.contains_key(&k), "unknown field {k}");
            t.insert(k, v);
        }
        if let Some(raw) = env("RAYON_NUM_THREADS") {
            if !raw.eq("0") {
                t.insert("cpu".into(), toml::Value::Integer(raw.parse()?));
            }
        }
        for (k, v) in t.iter_mut() {
            if let Some(raw) = env(&format!("CLOUD_{}", k.to_uppercase())) {
                *v = if v.is_integer() {
                    toml::Value::Integer(
                        raw.parse()
                            .map_err(|_| anyhow::anyhow!("{k}: expected integer"))?,
                    )
                } else if v.is_bool() {
                    toml::Value::Boolean(
                        raw.parse()
                            .map_err(|_| anyhow::anyhow!("{k}: expected true/false"))?,
                    )
                } else {
                    toml::Value::String(raw)
                }
            }
        }
        let c: Self = toml::Value::Table(t).try_into()?;
        ensure!(
            c.listen.parse::<std::net::SocketAddr>().is_ok(),
            "listen: expected IP:port"
        );
        ensure!(!c.data.as_os_str().is_empty(), "data: empty");
        ensure!(
            matches!(
                c.log_level.as_str(),
                "trace" | "debug" | "info" | "warn" | "error"
            ),
            "log_level: invalid"
        );
        ensure!(!c.log_target.is_empty(), "log_target: empty");
        ensure!(
            c.scan_start_hour < 24 && c.scan_end_hour < 24,
            "scan hours expected 0..23"
        );
        ensure!(c.index_memory_mb >= 32, "index_memory_mb minimum 32");
        for (name, value, max) in [
            ("index_cpu_percent", c.index_cpu_percent, 100),
            ("index_memory_mb", c.index_memory_mb, 16384),
            ("index_read_kib", c.index_read_kib, 1048576),
            ("iowait_percent", c.iowait_percent, 100),
            ("batch", c.batch, 1000),
            ("cpu", c.cpu, 1024),
            ("io", c.io, 65536),
            ("video_workers", c.video_workers, 16),
            ("entries_per_second", c.entries_per_second, 10000000),
            ("depth", c.depth, 1024),
            ("trash_percent", c.trash_percent as usize, 50),
            ("trash_days", c.trash_days as usize, 36500),
            ("slow_ms", c.slow_ms as usize, 3600000),
            ("session_seconds", c.session_seconds as usize, 2592000),
            ("scan_seconds", c.scan_seconds as usize, 31536000),
            ("debounce_seconds", c.debounce_seconds as usize, 3600),
        ] {
            ensure!((1..=max).contains(&value), "{name}: expected 1..={max}")
        }
        Ok(c)
    }
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn user(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}
pub fn clean(s: &str) -> Result<String> {
    let s = s.trim_matches('/');
    ensure!(s.len() <= 4096);
    if !s.is_empty() {
        for part in s.split('/') {
            ensure!(
                !part.is_empty()
                    && part.len() <= 255
                    && !part.ends_with(['.', ' '])
                    && !part.chars().any(|c| c.is_control() || "\\:".contains(c)),
                "invalid name"
            )
        }
    }
    Ok(s.into())
}
pub fn resolve(root: &Path, s: &str) -> Result<PathBuf> {
    ensure!(!root.symlink_metadata()?.is_symlink(), "symlink root");
    let mut p = root.to_owned();
    for part in clean(s)?.split('/').filter(|v| !v.is_empty()) {
        p.push(part);
        match p.symlink_metadata() {
            Ok(m) => ensure!(!m.is_symlink(), "symlink"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(p)
}
pub fn mime(s: &str) -> String {
    mime_guess::from_path(s).first_or_octet_stream().to_string()
}
pub fn join(a: &str, b: &str) -> String {
    format!("{a}/{b}").trim_matches('/').into()
}
pub fn parent(s: &str) -> &str {
    s.rsplit_once('/').map_or("", |x| x.0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config() {
        assert_eq!(
            Config::parse("cpu=7", |k| (k == "CLOUD_CPU").then(|| "2".into()))
                .unwrap()
                .cpu,
            2
        );
        for k in ["batch", "io", "cpu", "slow_ms", "depth", "trash_percent"] {
            assert!(Config::parse(&format!("{k}=0"), |_| None)
                .err()
                .unwrap()
                .to_string()
                .contains(k))
        }
    }
    #[test]
    fn paths() {
        for v in ["../x", "a/..", "a//b", "a\\b", "a/./b", "a:b", "x\n"] {
            assert!(clean(v).is_err())
        }
        assert_eq!(clean("/Фото/май/").unwrap(), "Фото/май");
    }
}
