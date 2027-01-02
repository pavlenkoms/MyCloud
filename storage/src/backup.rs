//! Offline snapshot seal. Only operate on trusted local directories.
use super::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use walkdir::WalkDir;

pub(crate) const SEAL: &str = ".mycloud-snapshot-v1";

pub(crate) fn check_db(db: &Connection) -> Result<()> {
    integrity(db)?;
    ensure!(
        db.prepare("PRAGMA foreign_key_check")?
            .query([])?
            .next()?
            .is_none(),
        "snapshot has broken foreign keys"
    );
    Ok(())
}

// Length-prefixed raw Unix paths keep Unicode and newlines unambiguous.
// Sort siblings only. Never resolve a path supplied by a manifest.
fn digest(root: &Path, mounted: bool) -> Result<String> {
    let device = fs::symlink_metadata(root)?.dev();
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 128 * 1024];
    for entry in WalkDir::new(root)
        .follow_root_links(false)
        .same_file_system(true)
        .sort_by_file_name()
    {
        let entry = entry?;
        let path = entry.path().strip_prefix(root)?;
        // same_file_system prevents descent into bindfs. Do not call
        // skip_current_dir on a mount that WalkDir never descended into.
        if mounted && path.starts_with(archive_recovery::TARGET) {
            continue;
        }
        let meta = entry.metadata()?;
        ensure!(meta.dev() == device, "unexpected volume");
        ensure!(meta.is_file() || meta.is_dir(), "special file");
        if path == Path::new(SEAL) {
            ensure!(meta.is_file(), "invalid seal");
            continue;
        }
        let bytes = path.as_os_str().as_encoded_bytes();
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
        hash.update([u8::from(meta.is_file())]);
        if meta.is_file() {
            hash.update(meta.len().to_le_bytes());
            let mut file = fs::File::open(entry.path())?;
            let mut remaining = meta.len();
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                remaining = remaining
                    .checked_sub(n as u64)
                    .ok_or_else(|| anyhow::anyhow!("file grew"))?;
                hash.update(&buffer[..n]);
            }
            ensure!(remaining == 0, "short read");
        }
    }
    Ok(format!("{:x}\n", hash.finalize()))
}

pub(crate) fn seal(root: &Path) -> Result<()> {
    let value = digest(root, false)?;
    fs::File::create_new(root.join(SEAL))?.write_all(value.as_bytes())?;
    Ok(())
}

pub fn verify(root: &Path) -> Result<()> {
    verify_tree(root, false)
}

pub(crate) fn verify_mounted(root: &Path) -> Result<()> {
    verify_tree(root, true)
}

fn verify_tree(root: &Path, mounted: bool) -> Result<()> {
    ensure!(
        fs::symlink_metadata(root)?.is_dir(),
        "invalid snapshot root"
    );
    let seal = root.join(SEAL);
    let meta = fs::symlink_metadata(&seal)?;
    ensure!(meta.is_file() && meta.len() == 65, "invalid snapshot seal");
    ensure!(
        fs::read_to_string(seal)? == digest(root, mounted)?,
        "snapshot checksum mismatch"
    );
    let db = Connection::open_with_flags(
        root.join("meta.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    check_db(&db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn offline_roundtrip_and_damage() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().join("data");
        let dst = d.path().join("copy");
        fs::create_dir_all(root.join("files/1"))?;
        fs::write(root.join("files/1/photo"), b"original")?;
        let mut db = Connection::open(root.join("meta.db"))?;
        db.execute_batch("PRAGMA journal_mode=WAL;")?;
        migrate(&mut db)?;
        db.execute_batch("INSERT INTO users(id,name,hash) VALUES(1,'admin','fixture');
            INSERT INTO files(id,owner,path) VALUES(1,1,'photo');
            INSERT INTO media(file,mime,captured,thumb) VALUES(1,'image/jpeg','2026',zeroblob(1048576));")?;
        let guard = lock(&root)?;
        assert!(crate::fs::snapshot(&root, &dst).is_err());
        drop(guard);
        crate::fs::snapshot(&root, &dst)?;
        verify(&dst)?;
        verify(&dst)?;
        assert_eq!(
            db.query_row("SELECT length(thumb) FROM media", [], |r| r
                .get::<_, usize>(0))?,
            1048576
        );
        let copy = Connection::open(dst.join("meta.db"))?;
        assert!(copy.query_row(
            "SELECT thumb IS NULL AND captured='2026' FROM media",
            [],
            |r| r.get::<_, bool>(0)
        )?);
        drop(copy);
        assert!(dst.join("meta.db").metadata()?.len() < 1048576);
        crate::fs::snapshot(&dst, &d.path().join("second"))?;
        verify(&d.path().join("second"))?;
        let file = dst.join("files/1/photo");
        fs::write(&file, b"tampered")?;
        assert!(verify(&dst).is_err());
        fs::remove_file(&file)?;
        assert!(verify(&dst).is_err());
        fs::write(&file, b"original")?;
        fs::create_dir(dst.join("extra"))?;
        assert!(verify(&dst).is_err());
        fs::remove_dir(dst.join("extra"))?;
        verify(&dst)?;
        symlink(&root, dst.join("link"))?;
        assert!(verify(&dst).is_err());
        Ok(())
    }

    #[test]
    fn broken_references_abort_publication() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut db = Connection::open(d.path().join("meta.db"))?;
        migrate(&mut db)?;
        db.execute_batch(
            "PRAGMA foreign_keys=OFF; INSERT INTO media(file,mime) VALUES(99,'missing')",
        )?;
        drop(db);
        let out = tempfile::tempdir()?;
        let dst = out.path().join("bad");
        let err = crate::fs::snapshot(d.path(), &dst).unwrap_err();
        assert!(err.to_string().contains("foreign keys"));
        assert!(!dst.exists());
        Ok(())
    }
}
