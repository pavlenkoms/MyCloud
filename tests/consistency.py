"""Audit isolated data before and after the normal startup indexer. No production paths."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

import auth
from auth import call, login, password

binary = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else auth.binary


@contextmanager
def serve():
    env = dict(os.environ, CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(root), CLOUD_PASSWORD=password)
    child = subprocess.Popen([binary], cwd=work, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in child.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no test listener")
        admin = login("admin")
        for _ in range(100):
            metrics = call("/api/metrics", headers=admin)["index"]
            if metrics["phase"] == "idle" and metrics["runs"]:
                break
            time.sleep(.1)
        else:
            raise AssertionError(metrics)
        yield admin
    finally:
        child.send_signal(signal.SIGINT)
        assert child.wait(timeout=10) == 0


def tree():
    return {str(p.relative_to(root)): (p.lstat().st_mtime_ns,
            hashlib.sha256(p.read_bytes()).digest() if not p.is_symlink() and p.is_file() else None)
            for p in root.rglob("*")}


def check(expected, prior=None, live=False):
    before = None if live else tree()
    cmd = [binary, "check-consistency", root]
    if prior:
        cmd.append(prior)
    result = subprocess.run(cmd, cwd=work, capture_output=True, text=True, timeout=30)
    assert result.returncode == expected, (result.stderr, result.stdout[:500])
    if not live:
        assert tree() == before
    if expected == 1:
        assert not result.stdout
        return result.stderr
    return json.loads(result.stdout)


with tempfile.TemporaryDirectory() as work:
    root = Path(work) / "data #1"
    files = root / "files/1"
    with serve() as owner:
        for path in ["gone", "resize", "version", "trashfile"]:
            call("/api/files?path=" + path, "PUT", owner, b"initial", 201)
        call("/api/files?path=version", "PUT", owner, b"second", 204)
        call("/api/files?path=trashfile", "DELETE", owner, expected=204)
        call("/api/files?path=folder", "POST", owner, expected=201)
        call("/api/files?path=folder/child", "PUT", owner, b"nested", 201)
        call("/api/files?path=folder", "DELETE", owner, expected=204)
        assert check(0, live=True)["findings"] == 0
    assert check(0)["findings"] == 0
    (files / "gone").unlink()
    (files / "resize").write_bytes(b"changed length")
    (files / "new").write_bytes(b"awaiting index")
    (root / ".archive-ro").touch()
    (files / "archive").mkdir()
    (files / "archive/ignored").write_bytes(b"external")
    next((root / "versions").iterdir()).unlink()
    (root / "versions/orphan").touch()
    next((root / "trash").glob("*/child")).write_bytes(b"changed")
    next(p for p in (root / "trash").iterdir() if p.is_file()).unlink()
    (root / "trash/999").touch()
    first = check(2)
    assert first["counts"] == {"size": 2, "missing": 3, "orphan": 3}, first
    assert first["archive_excluded"]
    prior = Path(work) / "before.json"
    prior.write_text(json.dumps(first))
    with serve():
        pass
    second = check(2, prior)
    assert second["counts"] == {"size": 1, "missing": 2, "orphan": 2}, second
    assert second["previous_samples_cleared"] == 3 and len(second["repeated"]) == 5
    (files / "link").symlink_to(Path(work))
    for i in range(300):
        (files / str(i)).touch()
    many = check(2, prior)
    assert len(many["samples"]) == 100 and many["findings"] == 306
    assert many["counts"]["unsafe_entry"] == 1 and len(many["repeated"]) == 5
    wrong = Path(work) / "wrong.json"
    wrong.write_text(json.dumps(dict(first, database=[0, 0])))
    assert "incompatible" in check(1, wrong)
    (files / "resize").unlink()
    (files / "resize").mkdir()
    assert check(2)["counts"]["type"] == 1
    with (root / "meta.db").open("r+b") as db:
        db.write(b"broken header")
    error = check(1)
    assert "preserve" in error, error
    print("Live WAL, offline immutability, index lag, persistent anomalies, bounded reporting and corruption OK")
