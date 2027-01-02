//! Offline recovery of external-volume associations. No archive file is opened for writing.
use super::*;
use anyhow::Context;
use cloud_core::{clean, resolve};
use std::os::unix::fs::MetadataExt;
use std::process::Command;

const SOURCE: &str = "/mnt/storage/disk1/archive";
pub(crate) const TARGET: &str = "files/1/archive";

pub(crate) fn export(db: &Connection) -> Result<()> {
    // Capture only associated objects. Keep the original IDs, tag dictionary,
    // users and groups in the same sealed database. No live schema changes.
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         BEGIN;
         CREATE TABLE archive_files_v1 AS
           SELECT * FROM files WHERE owner=1 AND (path='archive' OR instr(path,'archive/')=1)
           AND id IN (SELECT file FROM shares UNION SELECT file FROM file_tags UNION SELECT file FROM favorites);
         CREATE UNIQUE INDEX archive_objects_v1 ON archive_files_v1(id);
         CREATE TABLE archive_shares_v1 AS SELECT * FROM shares WHERE file IN (SELECT id FROM archive_files_v1);
         CREATE TABLE archive_tags_v1 AS SELECT * FROM file_tags WHERE file IN (SELECT id FROM archive_files_v1);
         CREATE TABLE archive_favorites_v1 AS SELECT * FROM favorites WHERE file IN (SELECT id FROM archive_files_v1);
         DELETE FROM files WHERE owner=1 AND (path='archive' OR instr(path,'archive/')=1);
         COMMIT;",
    ).context("cannot stage archive metadata (resolve any pending recovery before another backup)")?;
    Ok(())
}

fn validate_mount(line: &str) -> Result<()> {
    let mut parts = line.split_whitespace();
    ensure!(
        parts.next() == Some(SOURCE) && parts.next() == Some("fuse.bindfs"),
        "wrong archive source or type"
    );
    let flags = parts.next().unwrap_or_default();
    ensure!(
        parts.next().is_none()
            && ["ro", "nodev", "nosuid", "noexec"]
                .iter()
                .all(|f| flags.split(',').any(|v| v == *f))
            && !flags.split(',').any(|v| v == "rw"),
        "unsafe archive mount"
    );
    Ok(())
}

pub fn check_mount(root: &Path) -> Result<()> {
    let target = resolve(root, TARGET)?;
    let output = Command::new("/usr/bin/findmnt")
        .args(["-rn", "-M"])
        .arg(&target)
        .args(["-o", "SOURCE,FSTYPE,OPTIONS"])
        .output()?;
    ensure!(output.status.success(), "archive mount unavailable");
    validate_mount(std::str::from_utf8(&output.stdout)?)?;
    ensure!(
        target.is_dir() && target.metadata()?.dev() != root.metadata()?.dev(),
        "archive disconnected"
    );
    Ok(())
}

fn matches_file(root: &Path, row: &rusqlite::Row<'_>, device: u64) -> Result<bool> {
    let path: String = row.get("path")?;
    ensure!(
        row.get::<_, i64>("owner")? == 1
            && clean(&path)? == path
            && (path == "archive" || path.starts_with("archive/")),
        "invalid archive path"
    );
    let m = resolve(root, &format!("files/1/{path}"))?.symlink_metadata()?;
    Ok(m.dev() == device
        && (m.is_dir() || m.is_file())
        && m.is_dir() == row.get::<_, bool>("dir")?
        && m.ino() as i64 == row.get::<_, i64>("inode")?
        && m.len() == row.get::<_, u64>("size")?
        && m.mtime() * 1_000_000_000 + m.mtime_nsec() == row.get::<_, i64>("mtime")?)
}

pub fn recover(root: &Path, approved: Option<&[i64]>) -> Result<()> {
    run(root, approved, check_mount)
}

fn run(root: &Path, approved: Option<&[i64]>, mount: impl Fn(&Path) -> Result<()>) -> Result<()> {
    ensure!(
        root.join(".archive-ro").symlink_metadata()?.is_file(),
        "missing archive marker"
    );
    ensure!(
        root.join(".lock").symlink_metadata()?.is_file(),
        "missing lock"
    );
    let _guard = lock(root)?;
    mount(root)?;
    backup::verify_mounted(root)?;
    let device = root.join(TARGET).metadata()?.dev();
    let flags = if approved.is_some() {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut db = Connection::open_with_flags(root.join("meta.db"), flags)?;
    db.execute_batch("PRAGMA foreign_keys=ON; CREATE TEMP TABLE matched(id INTEGER PRIMARY KEY);")?;
    let tx = db.transaction()?;
    let mut skipped = 0;
    {
        let mut files = tx
            .prepare("SELECT * FROM archive_files_v1 ORDER BY id")
            .context("snapshot lacks archive recovery metadata")?;
        let mut rows = files.query([])?;
        let mut insert = tx.prepare("INSERT INTO matched VALUES(?)")?;
        while let Some(row) = rows.next()? {
            if matches_file(root, row, device).unwrap_or(false) {
                insert.execute([row.get::<_, i64>("id")?])?;
            } else {
                skipped += 1;
                println!(
                    "Missing, changed or inaccessible: {:?}",
                    row.get::<_, String>("path")?
                );
            }
        }
    }
    // Archive grants are owner-issued, never delegable. Folder, preview
    // and download links are the only public modes allowed.
    tx.execute_batch(
        "CREATE TEMP VIEW eligible AS SELECT s.* FROM archive_shares_v1 s
        JOIN matched m ON m.id=s.file JOIN archive_files_v1 f ON f.id=s.file
        WHERE s.issuer=1 AND s.parent_grant IS NULL AND (s.expires IS NULL OR s.expires>unixepoch())
        AND ((s.token IS NULL AND s.rights=1 AND ((s.uid IS NULL) != (s.gid IS NULL)))
          OR (s.token IS NOT NULL AND s.uid IS NULL AND s.gid IS NULL
             AND ((f.dir=1 AND s.rights=32) OR (f.dir=0 AND s.rights IN (1,16)))));",
    )?;
    if approved.is_none() {
        let mut q=tx.prepare("SELECT s.id,f.path,u.name,g.name,s.rights,s.expires,s.hash IS NOT NULL,e.id IS NOT NULL
           FROM archive_shares_v1 s JOIN archive_files_v1 f ON f.id=s.file
           LEFT JOIN users u ON u.id=s.uid LEFT JOIN groups g ON g.id=s.gid LEFT JOIN eligible e ON e.id=s.id")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            println!(
                "{}",
                serde_json::json!({"id":r.get::<_,i64>(0)?,"path":r.get::<_,String>(1)?,
                "user":r.get::<_,Option<String>>(2)?,"group":r.get::<_,Option<String>>(3)?,
                "rights":r.get::<_,i64>(4)?,"expires":r.get::<_,Option<i64>>(5)?,
                "password":r.get::<_,bool>(6)?,"eligible":r.get::<_,bool>(7)?})
            );
        }
    }
    let count: i64 = tx.query_row("SELECT count(*) FROM matched", [], |r| r.get(0))?;
    println!("Matched {count}, skipped {skipped}");
    mount(root)?;
    ensure!(
        root.join(TARGET).metadata()?.dev() == device,
        "mount changed"
    );
    if let Some(ids) = approved {
        tx.execute_batch("INSERT INTO files SELECT * FROM archive_files_v1 WHERE id IN (SELECT id FROM matched);
          INSERT INTO file_tags SELECT * FROM archive_tags_v1 WHERE file IN (SELECT id FROM matched);
          INSERT INTO favorites SELECT * FROM archive_favorites_v1 WHERE file IN (SELECT id FROM matched);")?;
        for id in ids {
            ensure!(
                tx.execute("INSERT INTO shares SELECT * FROM eligible WHERE id=?", [id])? == 1,
                "ineligible share {id}"
            );
        }
        tx.execute_batch(
            "DROP VIEW eligible; DROP TABLE archive_shares_v1; DROP TABLE archive_tags_v1;
          DROP TABLE archive_favorites_v1; DROP TABLE archive_files_v1;",
        )?;
        backup::check_db(&tx)?;
        mount(root)?;
        ensure!(
            root.join(TARGET).metadata()?.dev() == device,
            "mount changed"
        );
        tx.commit()?;
        println!(
            "Restored matching metadata and {} approved shares",
            ids.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs as disk;

    #[test]
    fn mount_policy() {
        let valid = format!("{SOURCE} fuse.bindfs ro,nosuid,nodev,noexec,relatime");
        validate_mount(&valid).unwrap();
        for bad in [
            valid.replace(SOURCE, "/other"),
            valid.replace("ro,", "rw,"),
            valid.replace("bindfs", "other"),
            valid.replace("nodev,", ""),
            String::new(),
        ] {
            assert!(validate_mount(&bad).is_err());
        }
    }

    #[test]
    fn round_trip() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("data");
        let archive = root.join(TARGET);
        let work = tmp.path().join("work");
        for name in [TARGET, "trash", "versions", "tmp"] {
            disk::create_dir_all(root.join(name))?;
        }
        disk::write(root.join(".archive-ro"), "")?;
        disk::write(root.join("files/1/z-local"), "local")?;
        for name in ["photo", "missing", "changed", "link"] {
            disk::write(archive.join(name), "original")?;
        }
        let mut db = Connection::open(root.join("meta.db"))?;
        migrate(&mut db)?;
        db.execute_batch("INSERT INTO users(id,name,hash) VALUES(1,'admin','x'),(2,'guest','y');
        INSERT INTO groups VALUES(1,'family'); INSERT INTO members VALUES(2,1); INSERT INTO tags VALUES(1,'trip');")?;
        for name in [
            "archive",
            "archive/photo",
            "archive/missing",
            "archive/changed",
            "archive/link",
        ] {
            fs::upsert(&db, 1, name, &root.join("files/1").join(name).metadata()?)?;
        }
        db.execute_batch("INSERT INTO file_tags SELECT id,1 FROM files;
          INSERT INTO favorites SELECT 1,id FROM files;
          INSERT INTO shares(id,file,uid,rights,issuer) VALUES(10,2,2,1,1),(11,2,2,3,1),(12,3,2,1,1),(13,4,2,1,1),(14,5,2,1,1);
          INSERT INTO shares(id,file,gid,rights,issuer) VALUES(20,1,1,1,1);
          INSERT INTO shares(id,file,token,rights,issuer,hash,expires) VALUES
          (30,2,'private-token',16,1,'protected',4102444800),(31,1,'folder',32,1,NULL,NULL),
          (32,2,'expired',1,1,NULL,1),(33,1,'request',8,1,NULL,NULL);")?;
        drop(db);
        let snapshot = tmp.path().join("snapshot");
        fs::snapshot(&root, &snapshot)?;
        backup::verify(&snapshot)?;
        assert!(!snapshot.join(TARGET).exists());
        fs::copy_tree(&snapshot, &work)?;
        assert!(Store::open(&work).is_err());
        backup::verify(&work)?;
        let count = |sql: &str| -> Result<i64> {
            Ok(Connection::open(work.join("meta.db"))?.query_row(sql, [], |r| r.get(0))?)
        };
        assert_eq!(count("SELECT count(*) FROM shares")?, 0);
        assert!(recover(&work, Some(&[10])).is_err());
        // Move only the synthetic fixture, preserving inode and timestamps.
        disk::rename(&archive, work.join(TARGET))?;
        let mounted = work.join(TARGET);
        let fake = |_: &Path| Ok(());
        run(&work, None, fake)?;
        for reject in [11, 32, 33, 999] {
            assert!(run(&work, Some(&[10, reject]), fake).is_err());
            assert_eq!(count("SELECT count(*) FROM shares")?, 0);
        }
        let calls = std::cell::Cell::new(0);
        assert!(run(&work, Some(&[10]), |_| {
            calls.set(calls.get() + 1);
            ensure!(calls.get() < 3, "simulated disconnect");
            Ok(())
        })
        .is_err());
        assert_eq!(calls.get(), 3);
        backup::verify_mounted(&work)?;
        let partial = tmp.path().join("partial");
        fs::copy_tree(&snapshot, &partial)?;
        run(&work, Some(&[10, 20, 30, 31]), fake)?;
        assert_eq!(
            count("SELECT count(*) FROM shares WHERE id IN (10,20,30,31)")?,
            4
        );
        assert_eq!(count("SELECT count(*) FROM shares WHERE token='private-token' AND hash='protected' AND expires=4102444800 AND rights=16")?,1);
        assert_eq!(
            count("SELECT count(*) FROM file_tags JOIN tags ON tag=tags.id WHERE name='trip'")?,
            5
        );
        assert_eq!(count("SELECT count(*) FROM favorites WHERE uid=1")?, 5);
        assert_eq!(disk::read(mounted.join("photo"))?, b"original");
        assert!(run(&work, Some(&[10]), fake).is_err());
        disk::rename(&mounted, partial.join(TARGET))?;
        let other = partial.join(TARGET);
        disk::remove_file(other.join("missing"))?;
        disk::write(other.join("changed"), "different")?;
        disk::remove_file(other.join("link"))?;
        std::os::unix::fs::symlink(other.join("photo"), other.join("link"))?;
        for id in [12, 13, 14] {
            assert!(run(&partial, Some(&[id]), fake).is_err());
        }
        run(&partial, Some(&[]), fake)?;
        let db = Connection::open(partial.join("meta.db"))?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM shares", [], |r| r.get::<_, usize>(0))?,
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM favorites JOIN file_tags USING(file) WHERE file=2",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            1
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM files WHERE id IN (3,4,5)", [], |r| {
                r.get::<_, usize>(0)
            })?,
            0
        );
        backup::verify(&snapshot)?;
        Ok(())
    }
}
