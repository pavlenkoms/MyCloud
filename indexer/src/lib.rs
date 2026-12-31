mod budget;
mod photos;
use anyhow::Result;
use budget::Budget;
pub use budget::Monitor;
use cloud_core::now;
use cloud_core::{clean, resolve, Config};
use cloud_storage::{audit, fs, params, rusqlite, Store};
use notify::Watcher;
use std::time::Duration;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use tokio::time::sleep;
use tracing::{info, warn};
use walkdir::WalkDir;

async fn batch(s: &Store, uid: i64, paths: Vec<String>, report: Monitor) -> Result<usize> {
    let root = s.root.clone();
    s.enqueue(move |c| {
        let base = root.join("files").join(uid.to_string());
        let tx = c.transaction()?;
        let mut changed = 0;
        let n = paths.len();
        let mut errors = 0;
        for path in paths {
            let result = (|| -> Result<()> {
                let p = resolve(&base, &path)?;
                let (n, event) = match p.symlink_metadata() {
                    Ok(m) if m.is_file() || m.is_dir() => {
                        (fs::upsert(&tx, uid, &path, &m)?, "sync:upsert")
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                        tx.execute(
                            "DELETE FROM files WHERE owner=? AND path=?",
                            params![uid, path],
                        )?,
                        "sync:missing",
                    ),
                    Err(e) => return Err(e.into()),
                    _ => return Ok(()),
                };
                if n > 0 {
                    changed += n;
                    audit(&tx, &root, &uid.to_string(), event, &path)?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                errors += 1;
                warn!(%error,"entry skipped")
            }
        }
        tx.commit()?;
        report.update(|p| {
            p.examined += n;
            p.changes += changed;
            p.errors += errors
        });
        Ok(changed)
    })
    .await
}
async fn save(s: &Store, uid: i64, cursor: i64) -> Result<()> {
    let tmp = s.root.join(".index-next");
    tokio::fs::write(&tmp, format!("{uid} {cursor}")).await?;
    tokio::fs::rename(tmp, s.root.join(".index-cursor")).await?;
    Ok(())
}

async fn sweep(s: &Store, b: &Budget, uid: i64, mut cursor: i64) -> Result<()> {
    let size = b.batch;
    b.report.update(|p| p.phase = "verify");
    loop {
        let _slot = b.gate.lock().await;
        let start = Instant::now();
        let page=s.read(move|c|{
            let mut q=c.prepare("SELECT id,path FROM files WHERE owner=? AND id>? AND path NOT LIKE '/%' ORDER BY id LIMIT ?")?;
            let rows=q.query_map(params![uid,cursor,size],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        }).await?;
        let Some(last) = page.last() else { break };
        cursor = last.0;
        let n = page.len();
        batch(
            s,
            uid,
            page.into_iter().map(|(_, path)| path).collect(),
            b.report.clone(),
        )
        .await?;
        save(s, uid, cursor).await?;
        b.report.update(|p| p.cursor = cursor);
        b.pace(start, n, 0, s.queued() > 0).await;
    }
    Ok(())
}

async fn scan(s: &Store, b: &Budget) -> Result<()> {
    let checkpoint = s.root.join(".index-cursor");
    if let Ok(text) = tokio::fs::read_to_string(&checkpoint).await {
        b.report.update(|p| p.recovered = true);
        // Finish a committed keyset sweep. Always re-walk the tree afterwards:
        // directory iteration order is not stable across restarts.
        if let Some((Ok(uid), Ok(cur))) = text
            .split_once(' ')
            .map(|(x, y)| (x.parse::<i64>(), y.parse::<i64>()))
        {
            if uid > 0 && cur > 0 {
                sweep(s, b, uid, cur).await?;
            }
        }
    }
    save(s, 0, 0).await?;
    let mut uid = 0i64;
    let size = b.batch;
    loop {
        let next = s
            .read(move |c| {
                Ok(
                    c.query_row("SELECT min(id) FROM users WHERE id>?", [uid], |r| {
                        r.get::<_, Option<i64>>(0)
                    })?,
                )
            })
            .await?;
        let Some(user) = next else { break };
        uid = user;
        let base = s.root.join("files").join(uid.to_string());
        if !base.is_dir() {
            continue;
        }
        save(s, uid, 0).await?;
        b.report.update(|p| {
            p.phase = "walk";
            p.cursor = 0
        });
        let depth = b.cfg.depth;
        let mut walk = WalkDir::new(&base)
            .follow_root_links(false)
            .min_depth(1)
            .max_depth(depth)
            .max_open(depth + 1)
            .into_iter();
        loop {
            let _slot = b.gate.lock().await;
            let start = Instant::now();
            let root = base.clone();
            let (remaining, paths, seen, errors) = tokio::task::spawn_blocking(move || {
                let mut paths = Vec::new();
                let mut seen = 0;
                let mut errors = 0;
                for item in walk.by_ref().take(size) {
                    seen += 1;
                    let Ok(item) = item else {
                        errors += 1;
                        continue;
                    };
                    if item.file_type().is_symlink() {
                        continue;
                    }
                    if let Some(path) = item
                        .path()
                        .strip_prefix(&root)
                        .ok()
                        .and_then(|v| v.to_str())
                        .and_then(|v| clean(v).ok())
                    {
                        paths.push(path)
                    } else {
                        errors += 1
                    }
                }
                (walk, paths, seen, errors)
            })
            .await?;
            walk = remaining;
            b.report.update(|p| p.errors += errors);
            if seen == 0 {
                break;
            }
            batch(s, uid, paths, b.report.clone()).await?;
            b.pace(start, seen, 0, s.queued() > 0).await;
        }
        sweep(s, b, uid, 0).await?;
    }
    tokio::fs::remove_file(checkpoint).await?;
    Ok(())
}

fn in_window(hour: u64, start: u64, end: u64) -> bool {
    match start.cmp(&end) {
        std::cmp::Ordering::Equal => true,
        std::cmp::Ordering::Less => (start..end).contains(&hour),
        std::cmp::Ordering::Greater => hour >= start || hour < end,
    }
}
fn window_delay(hour: u64, end: u64, time: u64) -> u64 {
    if in_window(time / 3600 % 24, hour, end) {
        0
    } else {
        (hour * 3600 + 86400 - time % 86400) % 86400
    }
}

async fn changes(s: &Store, b: &Budget, paths: std::collections::BTreeSet<PathBuf>) -> Result<()> {
    let mut groups = std::collections::BTreeMap::<i64, Vec<String>>::new();
    let base = s.root.join("files");
    let absolute = tokio::fs::canonicalize(&base).await?;
    for path in paths {
        let Ok(rel) = path
            .strip_prefix(&absolute)
            .or_else(|_| path.strip_prefix(&base))
        else {
            return scan(s, b).await;
        };
        let Some((user, name)) = rel.to_str().and_then(|p| p.split_once('/')) else {
            return scan(s, b).await;
        };
        if let (Ok(uid), Ok(name)) = (user.parse::<i64>(), clean(name)) {
            if uid > 0 && uid.to_string() == user && !name.is_empty() {
                groups.entry(uid).or_default().push(name);
            }
        }
    }
    for (uid, paths) in groups {
        let _slot = b.gate.lock().await;
        let start = Instant::now();
        let n = paths.len();
        batch(s, uid, paths, b.report.clone()).await?;
        b.pace(start, n, 0, s.queued() > 0).await;
    }
    Ok(())
}

pub fn start(s: Store, cfg: Config) -> Monitor {
    let b = Budget::new(cfg.clone());
    let report = b.report.clone();
    photos::start(s.clone(), b.clone());
    let cleaner = s.clone();
    let (days, percent) = (cfg.trash_days, cfg.trash_percent);
    tokio::spawn(async move {
        loop {
            let root = cleaner.root.clone();
            if let Err(e) = cleaner
                .enqueue(move |db| fs::purge(db, &root, days, percent))
                .await
            {
                warn!(%e)
            }
            sleep(Duration::from_secs(3600)).await;
        }
    });
    tokio::spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::channel(b.batch);
        let full = Arc::new(AtomicBool::new(false));
        let overflow = full.clone();
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            use notify::event::{CreateKind, EventKind, ModifyKind, RemoveKind};
            let Ok(e) = ev else {
                overflow.store(true, Ordering::Release);
                let _ = tx.try_send(PathBuf::new());
                return;
            };
            if e.kind.is_access() {
                return;
            }
            if e.need_rescan()
                || matches!(
                    e.kind,
                    EventKind::Create(CreateKind::Folder)
                        | EventKind::Remove(RemoveKind::Folder)
                        | EventKind::Modify(ModifyKind::Name(_))
                        | EventKind::Other
                )
            {
                overflow.store(true, Ordering::Release);
                let _ = tx.try_send(PathBuf::new());
                return;
            }
            for path in e.paths {
                if path.as_os_str().len() > 8192 || tx.try_send(path).is_err() {
                    overflow.store(true, Ordering::Release);
                    let _ = tx.try_send(PathBuf::new());
                    break;
                }
            }
        })
        .and_then(|mut w| {
            w.watch(
                &s.root.join("files").canonicalize()?,
                notify::RecursiveMode::Recursive,
            )?;
            Ok(w)
        });
        if let Err(e) = &watcher {
            warn!(%e,"periodic scans only")
        }
        let mut next = tokio::time::Instant::now();
        let mut first = true;
        loop {
            let due = next.max(tokio::time::Instant::now());
            let mut paths = std::collections::BTreeSet::new();
            let trigger = tokio::select! {
                _=tokio::time::sleep_until(due)=>{
                    let delay=window_delay(cfg.scan_start_hour,cfg.scan_end_hour,now());
                    if delay>0{next=tokio::time::Instant::now()+Duration::from_secs(delay);continue}
                    next=tokio::time::Instant::now()+Duration::from_secs(cfg.scan_seconds);
                    if std::mem::take(&mut first){"startup"}else{"schedule"}
                },
                Some(path)=rx.recv()=>{
                    paths.insert(path);
                    sleep(Duration::from_secs(cfg.debounce_seconds)).await;
                    for _ in 1..b.batch{
                        if let Ok(path)=rx.try_recv(){paths.insert(path);}else{break}
                    }
                    if full.swap(false,Ordering::AcqRel) || !rx.is_empty(){paths.clear();}
                    "event"
                }
            };
            b.report.update(|p| {
                p.started = now();
                p.trigger = trigger;
                p.runs += 1;
                p.phase = "event";
                p.examined = 0;
                p.changes = 0;
                p.errors = 0;
                p.cursor = 0;
            });
            let result = if paths.is_empty() {
                scan(&s, &b).await
            } else {
                changes(&s, &b, paths).await
            };
            if let Err(e) = result {
                b.report.update(|p| {
                    p.phase = "failed";
                    p.errors += 1
                });
                warn!(%e,"reconciliation failed");
                next = tokio::time::Instant::now() + Duration::from_secs(10);
            } else {
                b.report.update(|p| {
                    p.phase = "idle";
                    p.completed = now()
                });
                let p = b.report.snapshot();
                info!(
                    trigger,
                    examined = p.examined,
                    total = p.changes,
                    errors = p.errors,
                    "reconciliation finished"
                );
                if next < tokio::time::Instant::now() {
                    next = tokio::time::Instant::now() + Duration::from_secs(cfg.scan_seconds)
                }
            }
        }
    });
    report
}

#[test]
fn utc_windows() {
    assert_eq!(window_delay(22, 5, 23 * 3600), 0);
    assert_eq!(window_delay(22, 5, 5 * 3600), 17 * 3600);
    assert_eq!(window_delay(2, 5, 3601), 3599);
    assert_eq!(window_delay(0, 0, 80000), 0);
}
