use super::*;
use cloud_indexer::Budget;
use cloud_storage::Connection;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, Metadata, OpenOptions},
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        OnceLock,
    },
    time::Duration,
};
use tokio::sync::OwnedSemaphorePermit;

const GROUPS: usize = 10;
const MEMBERS: usize = 50;
const TTL: Duration = Duration::from_secs(1800);

#[derive(Clone, Copy)]
struct Candidate {
    id: i64,
    size: u64,
    grant: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}
impl From<&Metadata> for Identity {
    fn from(m: &Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        }
    }
}
#[derive(Clone, Copy)]
struct Entry {
    file: Candidate,
    identity: Identity,
}
struct Report {
    groups: Vec<Vec<Entry>>,
    skipped: bool,
    _memory: OwnedSemaphorePermit,
}
#[derive(Default)]
struct Job {
    cancelled: AtomicBool,
    checked: AtomicUsize,
    total: AtomicUsize,
    result: OnceLock<(Instant, std::result::Result<Report, &'static str>)>,
}
pub struct Scans {
    budget: Budget,
    memory: Arc<Semaphore>,
    planning: tokio::sync::Mutex<()>,
    users: Mutex<HashMap<i64, Arc<Job>>>,
}
impl Scans {
    pub fn new(budget: Budget) -> Arc<Self> {
        // Reserve conservatively for candidates, SHA keys, grouping and results.
        let memory = Arc::new(Semaphore::new(
            budget.cfg.index_memory_mb * 1024 * 1024 / 320,
        ));
        let scans = Arc::new(Self {
            budget,
            planning: Default::default(),
            memory,
            users: Default::default(),
        });
        let weak = Arc::downgrade(&scans);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let Some(scans) = weak.upgrade() else { break };
                scans
                    .users
                    .lock()
                    .unwrap()
                    .retain(|_, j| j.result.get().is_none_or(|(t, _)| t.elapsed() < TTL));
            }
        });
        scans
    }
    fn start(self: &Arc<Self>, store: Store, uid: i64) -> Result<Response> {
        let job = Arc::new(Job::default());
        {
            let mut users = self.users.lock().unwrap();
            users.retain(|_, j| j.result.get().is_none_or(|(t, _)| t.elapsed() < TTL));
            if users.get(&uid).is_some_and(|j| j.result.get().is_none()) {
                return Ok(error(409, "Поиск уже запущен"));
            }
            if users.len() >= 8 && !users.contains_key(&uid) {
                return Ok(busy());
            }
            users.insert(uid, job.clone());
        }
        let scans = self.clone();
        tokio::spawn(async move {
            let result = scan(&scans, &store, uid, &job).await.map_err(|e| {
                if e.to_string() == "limit" {
                    "limit"
                } else {
                    "failed"
                }
            });
            let _ = job.result.set((Instant::now(), result));
        });
        Ok((StatusCode::ACCEPTED, Json(json!({"state":"running"}))).into_response())
    }
}

// Read only regular files matching the indexed version. O_NOFOLLOW also
// protects the final component if replaced between resolution and open.
fn open(
    db: &Connection,
    root: &Path,
    uid: i64,
    c: Candidate,
) -> Result<(File, PathBuf, Identity, String)> {
    let (owner, path, mtime, ino): (i64, String, i64, i64) = db
        .prepare_cached(
            "SELECT owner,path,mtime,inode FROM files
         WHERE id=? AND size=? AND dir=0 AND path NOT LIKE '/%'",
        )?
        .query_row(params![c.id, c.size], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
    let relative = sharing::duplicate_path(db, uid, c.grant, owner, &path)?;
    let p = fs::file(&root.join("files").join(owner.to_string()), &path)?;
    ensure!(p.symlink_metadata()?.is_file());
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&p)?;
    let m = file.metadata()?;
    ensure!(
        m.is_file()
            && m.len() == c.size
            && m.ino() as i64 == ino
            && m.mtime() * 1_000_000_000 + m.mtime_nsec() == mtime
    );
    Ok((file, p, Identity::from(&m), relative))
}

async fn hash(
    scans: &Scans,
    store: &Store,
    uid: i64,
    c: Candidate,
    job: &Job,
) -> Result<([u8; 32], Entry)> {
    let root = store.root.clone();
    let (mut file, mut path, identity, _) = store
        .read(move |db| {
            let tx = db.unchecked_transaction()?;
            open(&tx, &root, uid, c)
        })
        .await?;
    let budget = &scans.budget;
    let chunk = (budget.cfg.index_read_kib / 8).clamp(1, 256) * 1024;
    let mut buffer = vec![0u8; chunk.min(c.size as usize)];
    let mut hasher = Sha256::new();
    let mut left = c.size;
    let mut authorized = Instant::now();
    loop {
        // Long archive reads must not keep processing a revoked grant.
        if c.grant != 0 && authorized.elapsed() >= Duration::from_secs(1) {
            let root = store.root.clone();
            store
                .read(move |db| {
                    let tx = db.unchecked_transaction()?;
                    ensure!(open(&tx, &root, uid, c)?.2 == identity);
                    Ok(())
                })
                .await?;
            authorized = Instant::now();
        }
        let _slot = budget.gate.lock().await;
        ensure!(!job.cancelled.load(Relaxed));
        let start = Instant::now();
        let n = buffer.len().min(left as usize);
        let last = left == n as u64;
        let result = tokio::task::spawn_blocking(move || -> Result<_> {
            file.read_exact(&mut buffer[..n])?;
            hasher.update(&buffer[..n]);
            if last {
                ensure!(Identity::from(&file.metadata()?) == identity);
                ensure!(Identity::from(&path.symlink_metadata()?) == identity);
            }
            Ok((file, path, hasher, buffer))
        })
        .await?;
        budget
            .pace(
                start,
                usize::from(last),
                n.div_ceil(1024),
                store.queued() > 0,
            )
            .await;
        let (f, p, h, b) = result?;
        if last {
            return Ok((h.finalize().into(), Entry { file: c, identity }));
        }
        (file, path, hasher, buffer) = (f, p, h, b);
        left -= n as u64;
    }
}

async fn scan(scans: &Scans, store: &Store, uid: i64, job: &Job) -> Result<Report> {
    let planning = scans.planning.lock().await;
    ensure!(!job.cancelled.load(Relaxed));
    let capacity = scans.memory.clone();
    let (candidates, mut memory) = store
        .read(move |db| {
            let tx = db.unchecked_transaction()?;
            let scopes = sharing::media_scopes(&tx, uid)?.to_string();
            let mut stmt = tx.prepare(include_str!("duplicates.sql"))?;
            let mut rows = stmt.query(params![uid, scopes])?;
            let mut items = Vec::new();
            let mut memory = capacity.clone().try_acquire_many_owned(0)?;
            while let Some(row) = rows.next()? {
                if items.len() % 256 == 0 {
                    memory.merge(
                        capacity
                            .clone()
                            .try_acquire_many_owned(256)
                            .map_err(|_| anyhow::anyhow!("limit"))?,
                    );
                }
                items.push(Candidate {
                    id: row.get(0)?,
                    size: row.get(1)?,
                    grant: row.get(2)?,
                });
            }
            Ok((items, memory))
        })
        .await?;
    drop(planning);
    job.total.store(candidates.len(), Relaxed);
    let mut skipped = false;
    let mut hashes = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        ensure!(!job.cancelled.load(Relaxed));
        match hash(scans, store, uid, candidate, job).await {
            Ok(pair) => hashes.push(pair),
            Err(_) => skipped = true,
        }
        job.checked.fetch_add(1, Relaxed);
    }
    // Never persist or return a digest. Split very large groups into bounded
    // chunks with one common reference so each page still shows a match.
    tokio::task::spawn_blocking(move || {
        hashes.sort_unstable_by_key(|(digest, e)| {
            (std::cmp::Reverse(e.file.size), *digest, e.file.id)
        });
        let mut groups = Vec::new();
        for group in hashes.chunk_by(|a, b| a.0 == b.0 && a.1.file.size == b.1.file.size) {
            for rest in group[1..].chunks(MEMBERS - 1) {
                let mut entries = Vec::with_capacity(rest.len() + 1);
                entries.push(group[0].1);
                entries.extend(rest.iter().map(|(_, e)| *e));
                groups.push(entries);
            }
        }
        drop(hashes);
        // Release the scan reservation. A retained entry needs at most one
        // half of a 320-byte slot, including group headers and page anchors.
        let retained = groups.iter().map(Vec::len).sum::<usize>().div_ceil(2);
        let release = memory.num_permits().saturating_sub(retained);
        drop(memory.split(release));
        Ok(Report {
            groups,
            skipped,
            _memory: memory,
        })
    })
    .await?
}

pub async fn handle(app: &App, uid: i64, method: &str, offset: usize) -> Result<Response> {
    let scans = &app.duplicates;
    if method == "POST" {
        return scans.start(app.store.clone(), uid);
    }
    if method == "DELETE" {
        if let Some(job) = scans.users.lock().unwrap().remove(&uid) {
            job.cancelled.store(true, Relaxed);
        }
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    ensure!(method == "GET");
    let job = scans.users.lock().unwrap().get(&uid).cloned();
    let Some(job) = job else {
        return Ok(Json(json!({"state":"idle"})).into_response());
    };
    let Some((at, result)) = job.result.get() else {
        let total = job.total.load(Relaxed);
        let checked = job.checked.load(Relaxed);
        return Ok(
            Json(json!({"state":"running","checked":checked,"total":total})).into_response(),
        );
    };
    if at.elapsed() >= TTL {
        return Ok(Json(json!({"state":"idle"})).into_response());
    }
    let report = match result {
        Ok(report) => report,
        Err(state) => return Ok(Json(json!({"state":state})).into_response()),
    };
    let end = offset.saturating_add(GROUPS).min(report.groups.len());
    let page = report.groups.get(offset..end).unwrap_or_default().to_vec();
    let next = (end < report.groups.len()).then_some(end);
    let root = app.store.root.clone();
    let (groups, stale) = app
        .store
        .read(move |db| {
            let tx = db.unchecked_transaction()?;
            let mut stale = false;
            let mut groups = Vec::new();
            for group in page {
                let mut files = Vec::new();
                for entry in group {
                    let c = entry.file;
                    let Ok((_, path, identity, relative)) = open(&tx, &root, uid, c) else {
                        stale = true;
                        continue;
                    };
                    if entry.identity != identity {
                        stale = true;
                        continue;
                    }
                    let name = path.file_name().unwrap().to_string_lossy();
                    files.push(json!({
                        "name":name, "path":relative, "grant":c.grant,
                        "size":c.size, "mime":mime(&name)
                    }));
                }
                if files.len() > 1 {
                    groups.push(files);
                }
            }
            Ok((groups, stale))
        })
        .await?;
    if job.cancelled.load(Relaxed) {
        return Ok(Json(json!({"state":"idle"})).into_response());
    }
    Ok(
        Json(
            json!({"state":"done","groups":groups,"next":next,"incomplete":stale||report.skipped}),
        )
        .into_response(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn reservations_and_cancellation() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("files/1");
        let store = Store::open(temp.path())?;
        std::fs::create_dir_all(&root)?;
        store
            .enqueue(move |db| {
                db.execute("INSERT INTO users(name,hash) VALUES('fixture','test')", [])?;
                for name in ["a", "b"] {
                    let path = root.join(name);
                    std::fs::write(&path, b"same")?;
                    fs::upsert(db, 1, name, &path.metadata()?)?;
                }
                Ok(())
            })
            .await?;
        let mut cfg = Config::load()?;
        cfg.index_memory_mb = 32;
        cfg.index_read_kib = 8192;
        let scans = Scans::new(Budget::new(cfg));
        let available = || scans.memory.available_permits();
        let initial = available();
        let held = scans.memory.try_acquire_many((initial - 255) as u32)?;
        let job = Job::default();
        assert!(matches!(scan(&scans,&store,1,&job).await,Err(e) if e.to_string()=="limit"));
        assert_eq!(job.checked.load(Relaxed), 0);
        drop(held);
        let report = scan(&scans, &store, 1, &job).await?;
        assert_eq!(report.groups.len(), 1);
        assert_eq!(available(), initial - 1);
        drop(report);
        assert_eq!(available(), initial);
        job.cancelled.store(true, Relaxed);
        assert!(scan(&scans, &store, 1, &job).await.is_err());
        assert_eq!(available(), initial);
        Ok(())
    }
}
