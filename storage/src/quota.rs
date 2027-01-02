//! Writer-local accounting. TEMP tables participate in savepoints and rollbacks.
//! Rebuild from the index at startup, without touching archive payloads.
use super::*;
use serde_json::{json, Value};
use std::fs as disk;

pub(super) fn init(db: &Connection, root: &Path) -> Result<()> {
    db.execute_batch("CREATE TEMP TABLE usage(owner INTEGER PRIMARY KEY,live INTEGER DEFAULT 0,trash INTEGER DEFAULT 0,archive INTEGER DEFAULT 0);
    CREATE TEMP TABLE version_size(id INTEGER PRIMARY KEY,bytes INTEGER);")?;
    let fields = |alias: &str| {
        let path = format!("{alias}.path");
        let size = format!("{alias}.size");
        let archive =
            format!("({alias}.owner=1 AND ({path}='archive' OR {path} GLOB 'archive/*'))");
        [
            format!("iif({path} NOT GLOB '/*',{size},0)"),
            format!("iif({path} GLOB '/*',{size},0)"),
            format!("iif({archive},{size},0)"),
        ]
    };
    let [live, trash, archive] = fields("files");
    db.execute_batch(&format!("INSERT INTO usage SELECT owner,sum({live}),sum({trash}),sum({archive}) FROM files WHERE dir=0 GROUP BY owner;"))?;
    for (name, event, alias, sign) in [
        ("added", "INSERT", "NEW", "+"),
        ("removed", "DELETE", "OLD", "-"),
        ("before_change", "UPDATE OF size,path,dir,owner", "OLD", "-"),
        ("after_change", "UPDATE OF size,path,dir,owner", "NEW", "+"),
    ] {
        let [live, trash, archive] = fields(alias);
        db.execute_batch(&format!("CREATE TEMP TRIGGER usage_{name} AFTER {event} ON main.files WHEN {alias}.dir=0 BEGIN
        INSERT INTO usage(owner) VALUES({alias}.owner) ON CONFLICT DO NOTHING;
        UPDATE usage SET live=live{sign}{live},trash=trash{sign}{trash},archive=archive{sign}{archive} WHERE owner={alias}.owner;
        END;"))?;
    }
    let mut q = db.prepare("SELECT id,object FROM file_versions")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let obj: String = row.get(1)?;
        let bytes = fs::file(&root.join("versions"), &obj)
            .and_then(|p| Ok(p.metadata()?.len()))
            .ok();
        db.execute(
            "INSERT INTO version_size VALUES(?,?)",
            params![row.get::<_, i64>(0)?, bytes],
        )?;
    }
    db.execute_batch("CREATE TEMP TRIGGER version_removed AFTER DELETE ON main.file_versions BEGIN DELETE FROM version_size WHERE id=OLD.id; END;")?;
    Ok(())
}

fn policy(root: &Path, uid: i64) -> PathBuf {
    root.join(format!("quota-{uid}.json"))
}
fn limit(root: &Path, uid: i64) -> Result<Option<u64>> {
    match disk::read(policy(root, uid)) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn set(db: &Connection, root: &Path, uid: i64, actor: &str, bytes: Option<u64>) -> Result<()> {
    let name: String = db.query_row("SELECT name FROM users WHERE id=?", [uid], |r| r.get(0))?;
    let change = json!({"id":uid,"name":name,"old":limit(root,uid)?,"bytes":bytes}).to_string();
    let mut tmp = tempfile::NamedTempFile::new_in(root.join("tmp"))?;
    serde_json::to_writer(&mut tmp, &bytes)?;
    tmp.as_file().sync_all()?;
    audit(db, root, actor, "quota:requested", &change)?;
    tmp.persist(policy(root, uid))?;
    disk::File::open(root)?.sync_all()?;
    audit(db, root, actor, "quota:changed", &change)
}
fn totals(db: &Connection, root: &Path, uid: i64) -> Result<(u64, u64)> {
    Ok(db
        .prepare_cached("SELECT live-archive*?,trash FROM usage WHERE owner=?")?
        .query_row(params![fs::external(root, uid, "archive"), uid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?
        .unwrap_or_default())
}
pub fn usage(db: &Connection, root: &Path, uid: i64) -> Result<Value> {
    let (live, trash) = totals(db, root, uid)?;
    let versions:Option<u64>=db.query_row("SELECT CASE WHEN count(*)=count(v.bytes) THEN coalesce(sum(v.bytes),0) END FROM file_versions h CROSS JOIN files f ON f.id=h.file LEFT JOIN version_size v ON v.id=h.id WHERE f.owner=? AND NOT (? AND (f.path='archive' OR f.path GLOB 'archive/*'))",params![uid,fs::external(root,uid,"archive")],|r|r.get(0))?;
    Ok(json!({"live":live,"trash":trash,"versions":versions,"limit":limit(root,uid)?}))
}

// The sole writer owns the entire check-to-publication interval. Each successful
// statement changes the next savepoint's balance, even before the batch commits.
pub(super) fn remaining(db: &Connection, root: &Path, uid: i64) -> Result<u64> {
    match limit(root, uid)? {
        Some(max) => Ok(max.saturating_sub(totals(db, root, uid)?.0)),
        None => Ok(u64::MAX),
    }
}
pub fn reserve(db: &Connection, root: &Path, uid: i64, growth: u64) -> Result<()> {
    ensure!(growth <= remaining(db, root, uid)?, "quota exceeded");
    Ok(())
}
