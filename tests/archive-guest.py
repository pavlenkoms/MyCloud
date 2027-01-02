"""Run only from the diskless initramfs built by archive-vm.sh."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time

import auth
from auth import basic, call, login, password


if os.getppid() != 1 or "mycloud_archive_drill=1" not in Path("/proc/cmdline").read_text().split():
    raise SystemExit("requires the disposable archive guest")

source = Path("/mnt/storage/disk1/archive")
source.parent.mkdir(parents=True)
data, snapshot, work = Path("/data"), Path("/snapshot"), Path("/work")
target = Path("files/1/archive")
os.environ.update(CLOUD_PASSWORD=password, CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(data))


def cli(*args, fail=False, root=data):
    result = subprocess.run(["cloud-server", *args], env=dict(os.environ, CLOUD_DATA=str(root)),
                            stdout=subprocess.PIPE, text=True, timeout=40)
    assert (result.returncode != 0) == fail, args
    return result.stdout


@contextmanager
def server(root):
    proc = subprocess.Popen(["cloud-server"], env=dict(os.environ, CLOUD_DATA=str(root)),
                            stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("guest listener failed")
        yield login("admin")
    finally:
        proc.send_signal(signal.SIGINT)
        assert proc.wait(timeout=20) == 0


def mount(root, origin):
    path = root / target
    path.mkdir(exist_ok=True)
    subprocess.run(["bindfs", "-r", "--no-allow-other", "--perms=a-w",
                    "-o", "nosuid,nodev,noexec", origin, path], check=True)
    assert path.is_mount() and os.statvfs(path).f_flag & os.ST_RDONLY


def unmount(root):
    subprocess.run(["umount", root / target], check=True)


started = time.monotonic()
payload = b"synthetic archive bytes"
with server(data) as owner:
    for name in ("alice", "bob"):
        call("/api/users", "POST", owner, {"name": name, "password": password}, 201)
    call("/api/groups", "POST", owner, {"group": "team", "user": "bob"}, 204)
    endpoint = "/api/files?path=archive"
    call(endpoint, "POST", owner, expected=201)
    call(endpoint + "/a.txt", "PUT", owner, payload, 201)
    call(endpoint + "/a.txt", "PATCH", owner, {"tags": ["trip"], "favorite": True}, 204)
    call("/api/files?path=z-local.txt", "PUT", owner, b"local", 201)

(data / target).rename(source)
(data / ".archive-ro").touch()
mount(data, source)
cli("check-archive", data)
with server(data) as owner:
    link = call("/api/share?path=archive/a.txt", "POST", owner,
                {"password": password, "seconds": 0})["url"]
    grants = [call("/api/grants?path=archive", "POST", owner, dict(recipient, rights=1))["id"]
              for recipient in ({"user": "alice"}, {"group": "team"})]
    cli("backup", "/busy", fail=True)
    assert not Path("/busy").exists()
    old = owner
    token = call("/api/tokens", "POST", owner, {"label": "drill", "days": 1})["token"]
print("Read-only bindfs and synthetic grants ready")
(data / ".archive-ro").unlink()
cli("backup", "/unmarked", fail=True)
assert not Path("/unmarked").exists()
(data / ".archive-ro").touch()
Path("/small").mkdir()
subprocess.run(["mount", "-t", "tmpfs", "-o", "size=16k", "tmpfs", "/small"], check=True)
cli("backup", "/small/full", fail=True)
assert not Path("/small/full").exists()
(data / "bad-link").symlink_to("/etc/hosts")
cli("backup", "/unsafe", fail=True)
assert not Path("/unsafe").exists()
(data / "bad-link").unlink()
cli("backup", data / "nested", fail=True)
assert not (data / "nested").exists()
cli("backup", "/full")
cli("verify-backup", "/full")
cli("backup-incremental", "/seed")
cli("backup-incremental", snapshot, "/seed")
assert (snapshot / "files/1/z-local.txt").samefile("/seed/files/1/z-local.txt")
assert not Path("/seed", target).exists()
cli("backup", snapshot, fail=True)
assert (snapshot / "audit.jsonl").read_bytes() == (data / "audit.jsonl").read_bytes()
assert not (snapshot / target).exists()
unmount(data)
Path("/readonly").mkdir()
subprocess.run(["mount", "-o", "bind", snapshot, "/readonly"], check=True)
subprocess.run(["mount", "-o", "remount,bind,ro", "/readonly"], check=True)
assert os.statvfs("/readonly").f_flag & os.ST_RDONLY
cli("verify-backup", "/readonly")
bad = Path("/damaged")
shutil.copytree("/readonly", bad)
local = bad / "files/1/z-local.txt"
local.write_bytes(b"loc")
cli("verify-backup", bad, fail=True)
local.write_bytes(b"local")
cli("verify-backup", bad)
with (bad / "meta.db").open("r+b") as db:
    db.write(b"broken header")
cli("verify-backup", bad, fail=True)
cli("backup", "/corrupt", root=bad, fail=True)
assert not Path("/corrupt").exists()
print("Lock, symlink, nested path, existing target, audit, truncation and database damage checks passed")
shutil.copytree("/readonly", work)
cli("verify-backup", work)
print("Missing marker and full disk refused. Read-only verification passed")
cli("restore-archive", work, fail=True)
other = Path("/wrong")
other.mkdir()
mount(work, other)
cli("restore-archive", work, fail=True)
unmount(work)
mount(work, source)
report = cli("review-archive", work)
assert link.split("/")[-1] not in report
rows = [json.loads(line) for line in report.splitlines() if line.startswith("{")]
assert len(rows) == 3 and all(row["eligible"] for row in rows), report
assert set(grants) < {row["id"] for row in rows}
ids = [str(row["id"]) for row in rows]
cli("restore-archive", work, *ids, "-1", fail=True)
assert cli("review-archive", work) == report
print(cli("restore-archive", work, *ids))
assert (work / "audit.jsonl").read_bytes() == (data / "audit.jsonl").read_bytes()
with server(work) as owner:
    call("/api/files", headers=old, expected=401)
    assert call("/api/content?path=z-local.txt", headers=owner) == b"local"
    items = call("/api/files?view=favorites&tag=trip", headers=owner)["items"]
    assert [item["path"] for item in items] == ["archive/a.txt"]
    call(link, expected=401)
    assert call(link, headers=basic("guest")) == payload
    for name, grant, wrong in zip(("alice", "bob"), grants, reversed(grants)):
        user = login(name)
        query = f"?grant={grant}&path=a.txt"
        assert call("/api/content" + query, headers=user) == payload
        call(f"/api/content?grant={wrong}&path=a.txt", headers=user, expected=403)
        call("/api/files" + query, "PUT", user, b"deny", 403)
    assert call("/remote.php/dav/files/admin/archive/a.txt", headers=basic("admin", token)) == payload
    call(endpoint + "/a.txt", "PUT", owner, b"deny", 403)
assert (source / "a.txt").read_bytes() == payload
unmount(work)
mount(data, source)
with server(data) as owner:
    assert call("/api/content?path=archive/a.txt", headers=owner) == payload
    assert call("/api/files?view=favorites&tag=trip", headers=owner)["items"][0]["path"] == "archive/a.txt"
unmount(data)
print("Original instance rollback OK")
cli("verify-backup", "/readonly")
print("Restored link, both recipients, tags, favorites, DAV token and session reset OK",
      round(time.monotonic() - started, 1), "guest seconds")
