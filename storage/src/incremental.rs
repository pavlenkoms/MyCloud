//! Offline operations on a private, quiescent directory of sealed generations.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::{self as disk, Permissions};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, PermissionsExt},
};
use walkdir::WalkDir;

pub(crate) fn payload(relative: &Path) -> bool {
    ["files", "trash", "versions"]
        .iter()
        .any(|dir| relative.starts_with(dir))
}

fn digest(path: &Path) -> Result<Vec<u8>> {
    let mut hash = Sha256::new();
    std::io::copy(&mut disk::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().to_vec())
}

pub(crate) struct Index(Connection);
impl Index {
    pub fn new(parent: &Path, base: Option<&Path>) -> Result<Self> {
        let db = Connection::open("")?;
        db.execute_batch(
            "CREATE TABLE objects(hash BLOB PRIMARY KEY, path BLOB) WITHOUT ROWID; BEGIN",
        )?;
        if let Some(root) = base {
            ensure!(
                root.parent()
                    .ok_or_else(|| anyhow::anyhow!("invalid base"))?
                    .canonicalize()?
                    == parent
                    && disk::symlink_metadata(root)?.dev() == parent.metadata()?.dev(),
                "base must be a sibling on the same volume"
            );
            backup::verify(root)?;
            let mut add = db.prepare("INSERT OR IGNORE INTO objects VALUES (?,?)")?;
            for entry in WalkDir::new(root).same_file_system(true) {
                let item = entry?;
                let path = item.path();
                if item.file_type().is_file()
                    && payload(path.strip_prefix(root)?)
                    && item.metadata()?.mode() & 0o222 == 0
                {
                    add.execute(params![digest(path)?, path.as_os_str().as_bytes()])?;
                }
            }
        }
        db.execute_batch("COMMIT")?;
        Ok(Self(db))
    }

    pub fn copy(&self, src: &Path, target: &Path) -> Result<()> {
        let hash = digest(src)?;
        let prior: Option<Vec<u8>> = self
            .0
            .query_row("SELECT path FROM objects WHERE hash=?", [&hash], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(path) = prior {
            let path = Path::new(std::ffi::OsStr::from_bytes(&path));
            disk::hard_link(path, target)?;
            let meta = disk::symlink_metadata(target)?;
            ensure!(meta.is_file() && meta.mode() & 0o222 == 0, "base changed");
        } else {
            disk::copy(src, target)?;
            disk::set_permissions(target, Permissions::from_mode(0o400))?;
        }
        ensure!(digest(target)? == hash, "payload changed during snapshot");
        Ok(())
    }
}

pub fn preview(root: &Path, keep: usize) -> Result<serde_json::Value> {
    ensure!(keep > 0, "keep at least one generation");
    let mut generations = Vec::new();
    let mut skipped = 0;
    for entry in disk::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_dir()
            || entry.file_name().as_bytes().starts_with(b".")
            || !path.join(backup::SEAL).try_exists()?
        {
            skipped += 1;
            continue;
        }
        backup::verify(&path)?;
        generations.push((disk::metadata(path.join(backup::SEAL))?.modified()?, path));
    }
    generations.sort_unstable_by(|a, b| b.cmp(a));
    let db = Connection::open("")?;
    db.execute_batch("CREATE TABLE refs(dev INTEGER, ino INTEGER, bytes INTEGER, links INTEGER, seen INTEGER, kept INTEGER, PRIMARY KEY(dev,ino)) WITHOUT ROWID; BEGIN")?;
    let mut add=db.prepare("INSERT INTO refs VALUES(?,?,?,?,1,?) ON CONFLICT(dev,ino) DO UPDATE SET seen=seen+1, kept=kept+excluded.kept")?;
    let mut retained = Vec::new();
    let mut candidates = Vec::new();
    for (i, (_, path)) in generations.iter().enumerate() {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow::anyhow!("invalid generation name"))?;
        if i < keep {
            retained.push(name)
        } else {
            candidates.push(name)
        }
        for entry in WalkDir::new(path).same_file_system(true) {
            let meta = entry?.metadata()?;
            if meta.is_file() {
                add.execute(params![
                    meta.dev() as i64,
                    meta.ino() as i64,
                    meta.len(),
                    meta.nlink(),
                    i < keep
                ])?;
            }
        }
    }
    let (unique, shared, external, releasable): (i64, i64, i64, i64) = db.query_row(
        "SELECT coalesce(sum(bytes),0),coalesce(sum(bytes) FILTER(WHERE kept>0 AND seen>kept),0),
         coalesce(sum(bytes) FILTER(WHERE kept=0 AND links>seen),0),
         coalesce(sum(bytes) FILTER(WHERE kept=0 AND links=seen),0) FROM refs",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    Ok(
        serde_json::json!({"preview_only":true,"keep":retained,"candidates":candidates,"skipped":skipped,
        "unique_bytes":unique,"shared_with_kept_bytes":shared,"external_only_dependencies_bytes":external,"releasable_bytes":releasable}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn independent_generations() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let data = root.join("live");
        let files = data.join("files/1");
        disk::create_dir_all(files.join("archive"))?;
        disk::write(data.join(".archive-ro"), "")?;
        disk::write(files.join("archive/original"), "untouched")?;
        migrate(&mut Connection::open(data.join("meta.db"))?)?;
        let catalog = root.join("backups");
        disk::create_dir(&catalog)?;
        let [a, b, c] = ["a", "b", "c"].map(|name| catalog.join(name));
        let inode = |p: &Path| p.metadata().unwrap().ino();
        disk::write(files.join("one"), "same")?;
        disk::write(files.join("edit"), "old")?;
        fs::incremental_snapshot(&data, &a, None)?;
        assert_ne!(inode(&files.join("one")), inode(&a.join("files/1/one")));
        disk::rename(files.join("one"), files.join("two"))?;
        disk::write(files.join("edit"), "new")?;
        fs::incremental_snapshot(&data, &b, Some(&a))?;
        assert_eq!(inode(&a.join("files/1/one")), inode(&b.join("files/1/two")));
        disk::remove_file(files.join("edit"))?;
        fs::incremental_snapshot(&data, &c, Some(&b))?;
        for (i, path) in [&a, &b, &c].iter().enumerate() {
            disk::File::open(path.join(backup::SEAL))?
                .set_modified(UNIX_EPOCH + Duration::from_secs(1000 + i as u64))?;
            assert!(!path.join("files/1/archive").exists());
        }
        disk::hard_link(a.join("files/1/edit"), root.join("external"))?;
        let plan = preview(&catalog, 1)?;
        assert_eq!(plan["keep"], serde_json::json!(["c"]));
        assert_eq!(plan["candidates"], serde_json::json!(["b", "a"]));
        assert_eq!(plan["shared_with_kept_bytes"], 4);
        assert_eq!(plan["external_only_dependencies_bytes"], 3);
        assert!(plan["releasable_bytes"].as_u64().unwrap() > 0);
        assert!(preview(&catalog, 0).is_err());
        assert_eq!(preview(&catalog, 3)?["releasable_bytes"], 0);
        assert_eq!(disk::read_dir(&catalog)?.count(), 3);
        for (i, path) in [&a, &b, &c].iter().enumerate() {
            let restore = root.join(format!("restore{i}"));
            fs::copy_tree(path, &restore)?;
            backup::verify(&restore)?;
            let dir = restore.join("files/1");
            assert_eq!(
                disk::read(dir.join(if i == 0 { "one" } else { "two" }))?,
                b"same"
            );
            assert!(!dir.join(if i == 0 { "two" } else { "one" }).exists());
            if i == 2 {
                assert!(!dir.join("edit").exists());
            } else {
                assert_eq!(
                    disk::read_to_string(dir.join("edit"))?,
                    if i == 0 { "old" } else { "new" }
                );
            }
        }
        let dst = catalog.join("d");
        disk::rename(&b, root.join("offline"))?;
        assert!(fs::incremental_snapshot(&data, &dst, Some(&b)).is_err());
        backup::verify(&c)?;
        disk::write(a.join(backup::SEAL), "broken")?;
        assert!(fs::incremental_snapshot(&data, &dst, Some(&a)).is_err());
        assert!(preview(&catalog, 1).is_err());
        assert!(!dst.exists());
        assert_eq!(disk::read(files.join("archive/original"))?, b"untouched");
        Ok(())
    }
}
