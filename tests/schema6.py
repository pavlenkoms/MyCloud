"""Exercise the additive migration and guarded fallback on synthetic data."""
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

tool=Path("deploy/schema6.py").absolute()
with tempfile.TemporaryDirectory() as work:
    root=Path(work)/"data"
    root.mkdir()
    (root/".lock").touch()
    def run(*args,ok=True):
        result=subprocess.run([sys.executable,tool,*args],cwd=work,capture_output=True,text=True)
        assert (result.returncode==0)==ok,result.stderr
        return result.stdout.strip()
    with sqlite3.connect(root/"meta.db") as db:
        db.execute("PRAGMA journal_mode=WAL")
        for n in range(1,6):
            db.executescript(Path(f"storage/src/{n:03}.sql").read_text())
        db.execute("INSERT INTO users(name,hash) VALUES('sample','fixture')")
        db.commit()
        folder=run("prepare")
        assert (Path(work)/folder).stat().st_mode & 0o777==0o700
        with sqlite3.connect(Path(work)/folder/"meta.db") as saved:
            assert saved.execute("SELECT name FROM users").fetchone()==("sample",)
        sql=Path("storage/src/006.sql").read_text()
        db.executescript(sql)
        assert run("version")=="6"
        db.execute("INSERT INTO users(name,hash) VALUES('next','fixture')")
        db.commit()
        run("rollback",folder)
        assert run("version")=="5"
        assert db.execute("SELECT count(*) FROM users").fetchone()==(2,)
        db.executescript(sql)
        db.execute("INSERT INTO otp_steps VALUES(1,1)")
        db.commit()
        run("rollback",folder,ok=False)
        assert run("version")=="6"
        (Path(work)/folder/"sha256").write_text("bad seal")
        run("rollback",folder,ok=False)
    print("Schema 5 WAL backup, upgrade, guarded fallback, re-upgrade, row preservation and seal rejection OK")
    with sqlite3.connect(root/"meta.db") as db:
        db.execute("INSERT INTO files(owner,path) VALUES(1,'before')")
        db.commit()
        folder=run("prepare")
        assert Path(folder).name.startswith("schema6-")
        sql=Path("storage/src/007.sql").read_text()
        db.executescript(sql)
        secret=db.execute("SELECT secret FROM sync_identity").fetchone()
        db.execute("INSERT INTO files(owner,path) VALUES(1,'after')")
        db.commit()
        assert run("version")=="7"
        run("rollback",folder)
        assert run("version")=="6"
        db.executescript(sql)
        assert secret!=db.execute("SELECT secret FROM sync_identity").fetchone()
        assert db.execute("SELECT count(*) FROM files").fetchone()==(2,)
        assert db.execute("SELECT count(*) FROM sync_log").fetchone()==(1,)
        assert db.execute("SELECT * FROM otp_steps").fetchall()==[(1,1)]
        run("prepare",ok=False)
    print("Schema 6 rollback, existing MFA state, journal and cursor rotation OK")
