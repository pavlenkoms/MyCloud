"""Synthetic HTTP share export and offline recovery refusal. No real mount."""
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import tempfile

import auth
from auth import call, login, password


with tempfile.TemporaryDirectory() as work:
    root = Path(work) / "data"
    snapshot = Path(work) / "snapshot"
    env = dict(os.environ, CLOUD_DATA=str(root), CLOUD_LISTEN="127.0.0.1:0",
               CLOUD_PASSWORD=password)
    child = subprocess.Popen([auth.binary], cwd=work, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in child.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no test listener")
        admin = login("admin")
        call("/api/users", "POST", admin, {"name": "alice", "password": password}, 201)
        call("/api/groups", "POST", admin, {"group": "team", "user": "alice"}, 204)
        folder = "/api/files?path=archive"
        call(folder, "POST", admin, expected=201)
        call(folder + "/a.txt", "PUT", admin, b"fixture", 201)
        call(folder + "/a.txt", "PATCH", admin, {"favorite": True, "tags": ["trip"]}, 204)
        (root / ".archive-ro").touch()
        link = call("/api/share?path=archive/a.txt", "POST", admin,
                    {"password": password, "seconds": 0})["url"]
        for target in [{"user": "alice"}, {"group": "team"}]:
            call("/api/grants?path=archive", "POST", admin, dict(target, rights=1))
    finally:
        child.send_signal(signal.SIGINT)
        assert child.wait(timeout=10) == 0

    def cli(*args):
        return subprocess.run([auth.binary, *args], env=env, cwd=work, capture_output=True)

    cli("backup", snapshot).check_returncode()
    cli("verify-backup", snapshot).check_returncode()
    assert not (snapshot / "files/1/archive").exists()
    with sqlite3.connect(f"file:{snapshot}/meta.db?mode=ro", uri=True) as db:
        assert db.execute("SELECT COUNT(*) FROM shares").fetchone() == (0,)
        assert db.execute("SELECT COUNT(*) FROM archive_shares_v1").fetchone() == (3,)
        assert db.execute("SELECT COUNT(*) FROM archive_shares_v1 WHERE token=? AND hash IS NOT NULL",
                          (link.split("/")[-1],)).fetchone() == (1,)
        assert db.execute("""SELECT name FROM archive_tags_v1 JOIN tags ON tags.id=tag
                             JOIN archive_favorites_v1 USING(file)""").fetchall() == [("trip",)]
    assert cli("review-archive", snapshot).returncode != 0
    assert cli("restore-archive", snapshot).returncode != 0
    cli("verify-backup", snapshot).check_returncode()
    assert (root / "files/1/archive/a.txt").read_bytes() == b"fixture"
    print("Archive HTTP export, protected link, user/group grants, favorite, tag, disconnected refusal OK")
