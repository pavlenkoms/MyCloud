//! Read-only, on-demand comparison. Never enqueue index work or repair data.
use super::*;
use anyhow::Context;
use rusqlite::OpenFlags;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs as disk;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::time::Duration;

const PAGE: usize = 128;
const LIMIT: usize = 100;

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
struct Finding {
    issue: String,
    path: String,
}

#[derive(Deserialize, Serialize)]
pub struct Report {
    database: (u64, u64),
    checked_at: u64,
    archive_excluded: bool,
    rows: u64,
    entries: u64,
    pub findings: u64,
    counts: BTreeMap<String, u64>,
    samples: Vec<Finding>,
    repeated: Vec<Finding>,
    previous_samples_cleared: usize,
}

struct Audit {
    db: Connection,
    root: PathBuf,
    device: u64,
    previous: BTreeSet<Finding>,
    report: Report,
}

fn positive(s: &str) -> Option<i64> {
    s.parse::<i64>()
        .ok()
        .filter(|v| *v > 0 && v.to_string() == s)
}

fn valid(s: &str) -> bool {
    !s.is_empty() && cloud_core::clean(s).is_ok_and(|clean| clean == s)
}

fn pace(n: u64) {
    if n % PAGE as u64 == 0 {
        std::thread::sleep(Duration::from_millis(25));
    }
}

impl Audit {
    fn flag(&mut self, issue: &str, path: &str) {
        self.report.findings += 1;
        *self.report.counts.entry(issue.into()).or_default() += 1;
        let finding = Finding {
            issue: issue.into(),
            path: path.into(),
        };
        if self.previous.remove(&finding) {
            self.report.repeated.push(finding.clone());
        }
        if self.report.samples.len() < LIMIT {
            self.report.samples.push(finding);
        }
    }

    fn excluded(&self, path: &str) -> bool {
        self.report.archive_excluded && Path::new(path).starts_with(archive_recovery::TARGET)
    }

    // Reject links and mount boundaries even in intermediate components.
    fn inspect(&mut self, path: &str, dir: bool, size: Option<u64>) -> Result<()> {
        let mut current = self.root.clone();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            current.push(part);
            let meta = match current.symlink_metadata() {
                Ok(m) => m,
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    self.flag("missing", path);
                    break;
                }
                Err(e) => return Err(e.into()),
            };
            if meta.dev() != self.device || meta.is_symlink() {
                self.flag("unsafe_reference", path);
                break;
            }
            if dir || parts.peek().is_some() {
                if !meta.is_dir() {
                    self.flag("type", path);
                    break;
                }
            } else if !meta.is_file() {
                self.flag("type", path);
            } else if size.is_some_and(|expected| expected != meta.len()) {
                self.flag("size", path);
            }
        }
        Ok(())
    }

    fn rows(&mut self, versions: bool) -> Result<()> {
        let (table, sql) = if versions {
            ("file_versions", "SELECT id,file,object,0,NULL FROM file_versions WHERE id>? AND id<=? ORDER BY id LIMIT ?")
        } else {
            (
                "files",
                "SELECT id,owner,path,dir,size FROM files WHERE id>? AND id<=? ORDER BY id LIMIT ?",
            )
        };
        let end: i64 = self.db.query_row(
            &format!("SELECT coalesce(max(id),0) FROM {table}"),
            [],
            |r| r.get(0),
        )?;
        let mut cursor = 0i64;
        while cursor < end {
            // Release each SQLite read transaction before filesystem I/O and sleep.
            let page = self
                .db
                .prepare_cached(sql)?
                .query_map(params![cursor, end, PAGE], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, Option<u64>>(4)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if page.is_empty() {
                break;
            }
            for (id, owner, name, dir, size) in page {
                cursor = id;
                self.report.rows += 1;
                pace(self.report.rows);
                let path = if versions {
                    if !valid(&name) || name.contains('/') {
                        self.flag("invalid_version", &format!("file_versions#{id}"));
                        continue;
                    }
                    format!("versions/{name}")
                } else if let Some(internal) = name.strip_prefix('/') {
                    let key = internal.split('/').next().and_then(positive);
                    if !valid(internal) || key.is_none() || !self.db.prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM trash t JOIN files f ON f.id=t.file WHERE t.id=?1 AND f.owner=?2 AND f.path='/'||t.id)"
                    )?.query_row(params![key,owner],|r|r.get::<_,bool>(0))? {
                        self.flag("invalid_trash", &format!("files#{id}"));
                        continue;
                    }
                    format!("trash/{internal}")
                } else {
                    if !valid(&name) || owner <= 0 {
                        self.flag("invalid_file", &format!("files#{id}"));
                        continue;
                    }
                    format!("files/{owner}/{name}")
                };
                if !self.excluded(&path) {
                    self.inspect(&path, dir, size)?;
                }
            }
        }
        Ok(())
    }

    fn indexed(&self, path: &str, dir: bool) -> Result<bool> {
        let (area, rest) = path.split_once('/').unwrap();
        if area == "versions" {
            return Ok(!dir
                && self
                    .db
                    .prepare_cached("SELECT EXISTS(SELECT 1 FROM file_versions WHERE object=?)")?
                    .query_row([rest], |r| r.get(0))?);
        }
        let (first, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let Some(id) = positive(first) else {
            return Ok(false);
        };
        if area == "trash" {
            return Ok(self.db.prepare_cached("SELECT EXISTS(SELECT 1 FROM trash t JOIN files f ON f.id=t.file JOIN files child ON child.owner=f.owner AND child.path=?2 WHERE t.id=?1 AND f.path='/'||t.id)")?
                .query_row(params![id,format!("/{rest}")], |r|r.get(0))?);
        }
        if tail.is_empty() {
            return Ok(dir
                && self
                    .db
                    .prepare_cached("SELECT EXISTS(SELECT 1 FROM users WHERE id=?)")?
                    .query_row([id], |r| r.get(0))?);
        }
        Ok(self
            .db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM files WHERE owner=? AND path=?)")?
            .query_row(params![id, tail], |r| r.get(0))?)
    }

    fn walk(&mut self, base: &str, depth: usize) -> Result<()> {
        ensure!(depth <= 128, "audit depth limit reached");
        for entry in disk::read_dir(self.root.join(base))? {
            let entry = entry?;
            self.report.entries += 1;
            pace(self.report.entries);
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("non-UTF8 directory entry"))?;
            let path = format!("{base}/{name}");
            if self.excluded(&path) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    self.flag("vanished", &path);
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if meta.dev() != self.device || !(meta.is_file() || meta.is_dir()) {
                self.flag("unsafe_entry", &path);
                continue;
            }
            if !self.indexed(&path, meta.is_dir())? {
                self.flag("orphan", &path);
            }
            if meta.is_dir() {
                self.walk(&path, depth + 1)?;
            }
        }
        Ok(())
    }
}

pub fn check(root: &Path, baseline: Option<&Path>) -> Result<Report> {
    let root_meta = root.symlink_metadata()?;
    ensure!(root_meta.is_dir(), "invalid storage root");
    let device = root_meta.dev();
    for dir in ["files", "versions", "trash"] {
        let m = root.join(dir).symlink_metadata()?;
        ensure!(m.is_dir() && m.dev() == device, "invalid storage directory");
    }
    let path = root.join("meta.db");
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.dev() == device, "invalid database");
    let database = (device, meta.ino());
    let archive_excluded = root.join(".archive-ro").try_exists()?;
    if archive_excluded {
        ensure!(
            root.join(".archive-ro").symlink_metadata()?.is_file(),
            "invalid archive marker"
        );
    }
    let previous = if let Some(file) = baseline {
        ensure!(file.symlink_metadata()?.is_file(), "invalid prior report");
        let prior: Report = serde_json::from_reader(disk::File::open(file)?.take(4 * 1024 * 1024))?;
        ensure!(
            prior.database == database
                && prior.archive_excluded == archive_excluded
                && prior.samples.len() <= LIMIT,
            "incompatible prior report"
        );
        prior.samples.into_iter().collect()
    } else {
        BTreeSet::new()
    };
    let lock = root.join(".lock");
    ensure!(lock.symlink_metadata()?.is_file(), "invalid store lock");
    let guard = disk::File::open(lock)?;
    let offline = match fs2::FileExt::try_lock_shared(&guard) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::WouldBlock => false,
        Err(e) => return Err(e.into()),
    };
    let mut wal = None;
    for side in ["meta.db-wal", "meta.db-shm", "meta.db-journal"] {
        match root.join(side).symlink_metadata() {
            Ok(m) => {
                ensure!(m.is_file() && m.dev() == device, "invalid SQLite sidecar");
                ensure!(side!="meta.db-journal", "pending SQLite journal: preserve all sidecars and verify a recovery copy first");
                if side == "meta.db-wal" {
                    wal = Some(m.len());
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                ensure!(
                    offline || side == "meta.db-journal",
                    "live WAL not ready, retry later"
                );
            }
            Err(e) => return Err(e.into()),
        }
    }
    // A stopped process may leave committed frames in WAL. Let SQLite
    // rebuild shared memory only in private scratch, never in the store.
    let scratch;
    let database_path = if offline {
        let temp = std::env::temp_dir().canonicalize()?;
        ensure!(
            !temp.starts_with(root.canonicalize()?),
            "choose TMPDIR outside storage"
        );
        ensure!(
            fs2::available_space(&temp)?
                > meta
                    .len()
                    .saturating_add(wal.unwrap_or(0))
                    .saturating_add(128 * 1024 * 1024),
            "insufficient scratch space"
        );
        scratch = tempfile::Builder::new()
            .permissions(disk::Permissions::from_mode(0o700))
            .tempdir_in(temp)?;
        let copy = scratch.path().join("meta.db");
        disk::copy(&path, &copy)?;
        if wal.is_some() {
            disk::copy(root.join("meta.db-wal"), scratch.path().join("meta.db-wal"))?;
        }
        copy
    } else {
        path.clone()
    };
    // A valid first page in WAL can mask damage to the main database header.
    let mut header = [0; 16];
    disk::File::open(&database_path)?.read_exact(&mut header)?;
    ensure!(
        &header == b"SQLite format 3\0",
        "invalid main database header"
    );
    let db = Connection::open_with_flags(database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA cache_size=-2048; PRAGMA trusted_schema=OFF;")?;
    backup::check_db(&db).context("database integrity failed: preserve data and WAL, verify an isolated backup before recovery")?;
    ensure!(
        matches!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            5..=7
        ),
        "unsupported database version"
    );
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='archive_files_v1')",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "archive recovery pending, review a working copy first"
    );
    let report = Report {
        database,
        checked_at: now(),
        archive_excluded,
        rows: 0,
        entries: 0,
        findings: 0,
        counts: BTreeMap::new(),
        samples: vec![],
        repeated: vec![],
        previous_samples_cleared: 0,
    };
    let mut audit = Audit {
        db,
        root: root.into(),
        device,
        previous,
        report,
    };
    audit.rows(false)?;
    audit.rows(true)?;
    let mut cursor = 0i64;
    let end: i64 = audit
        .db
        .query_row("SELECT coalesce(max(id),0) FROM trash", [], |r| r.get(0))?;
    while cursor < end {
        let page = audit.db.prepare_cached("SELECT t.id, f.id IS NULL OR f.path!='/'||t.id FROM trash t LEFT JOIN files f ON t.file=f.id WHERE t.id>? AND t.id<=? ORDER BY t.id LIMIT ?")?
            .query_map(params![cursor,end,PAGE], |r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if page.is_empty() {
            break;
        }
        for (id, invalid) in page {
            cursor = id;
            audit.report.rows += 1;
            pace(audit.report.rows);
            if invalid {
                audit.flag("invalid_trash", &format!("trash/{id}"));
            }
        }
    }
    for area in ["files", "versions", "trash"] {
        audit.walk(area, 0)?;
    }
    let after = path.symlink_metadata()?;
    ensure!(
        (after.dev(), after.ino()) == database
            && archive_excluded == fs::external(root, 1, "archive"),
        "store changed during audit"
    );
    audit.report.previous_samples_cleared = audit.previous.len();
    Ok(audit.report)
}
