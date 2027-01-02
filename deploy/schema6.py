"""One-time mini-server SQLite rollback point. Never replace the live database."""
from contextlib import closing
import fcntl
import hashlib
import os
from pathlib import Path
import sqlite3
import sys
import tempfile


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def connect(path, mode="ro"):
    require(path.is_file() and not path.is_symlink(), "expected regular database")
    return closing(sqlite3.connect(path.resolve().as_uri() + "?mode=" + mode, uri=True))


def version(db):
    return db.execute("PRAGMA user_version").fetchone()[0]


def check(db):
    require(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "integrity failure")
    require(db.execute("PRAGMA foreign_key_check").fetchone() is None, "foreign key failure")


def fingerprint(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def prepare(live, parent):
    parent.mkdir(mode=0o700, exist_ok=True)
    require(not parent.is_symlink() and parent.is_dir(), "invalid rollback parent")
    with connect(live) as source:
        prior = version(source)
        require(prior in (5, 6), "expected schema 5 or 6")
        folder = Path(tempfile.mkdtemp(prefix=f"schema{prior}-", dir=parent))
        copy = folder/"meta.db"
        with closing(sqlite3.connect(copy)) as dest:
            source.backup(dest)
            dest.execute("PRAGMA journal_mode=DELETE")
    with connect(copy) as saved:
        require(version(saved) == prior, "rollback version mismatch")
        check(saved)
    seal = folder/"sha256"
    seal.write_text(fingerprint(copy))
    for path in (copy, seal, folder, parent):
        fd = os.open(path, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    require(fingerprint(copy) == seal.read_text(), "rollback checksum mismatch")
    return folder


def rollback(live, folder):
    # Only for a failed initial activation. Preserve the current WAL and all data.
    saved = folder/"meta.db"
    require(fingerprint(saved) == (folder/"sha256").read_text(), "bad rollback seal")
    with connect(saved) as old, connect(live,"rw") as db:
        prior = version(old)
        require(prior in (5, 6), "unexpected rollback schema")
        check(old)
        if version(db)==prior:
            return
        db.execute("BEGIN IMMEDIATE")
        require(prior < version(db) <= 7, "unexpected live schema")
        existing = set(db.execute("SELECT type,name,sql FROM sqlite_schema"))
        require(set(old.execute("SELECT type,name,sql FROM sqlite_schema")) <= existing,
                "original schema changed")
        for table in ("trusted_devices","recovery_codes","otp_steps") if prior == 5 else ():
            require(db.execute("SELECT 1 FROM "+table+" LIMIT 1").fetchone() is None,
                    "security features already in use, manual review required")
        check(db)
        db.execute(f"PRAGMA user_version={prior}")
        db.commit()


if __name__ == "__main__":
    os.umask(0o077)
    root = Path("data")
    live = root/"meta.db"
    if sys.argv[1:] == ["version"]:
        with connect(live) as db:
            print(version(db))
    else:
        with (root/".lock").open("rb") as guard:
            fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if sys.argv[1:] == ["prepare"]:
                print(prepare(live,Path("rollback")))
            elif len(sys.argv)==3 and sys.argv[1]=="rollback":
                rollback(live,Path(sys.argv[2]))
            else:
                raise SystemExit("use version, prepare or rollback DIR")
