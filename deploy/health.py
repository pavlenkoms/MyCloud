"""One-shot health report or change-only journal alerts. No storage repairs."""
import argparse
import fcntl
import http.client
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
import time

DISK = Path("/mnt/storage/disk1")
ROOT = DISK / "my_cloud_gen2"
STATE = Path.home() / ".local/state/mycloud-gen2/health"
SEAL = ".mycloud-snapshot-v1"
ERRORS = (OSError, ValueError, subprocess.SubprocessError)


def positive(name, default):
    value = int(os.environ.get(name, default))
    if value <= 0:
        raise ValueError(name)
    return value


def capacity(path, minimum):
    stats = os.statvfs(path)
    return {
        "available_bytes": stats.f_bavail * stats.f_frsize,
        "available_inodes": stats.f_favail,
        "ok": (stats.f_bavail * stats.f_frsize >= minimum
               and stats.f_favail >= positive("MIN_FREE_INODES", 1000)),
    }


def archive_ok(target, source):
    line = subprocess.check_output(
        ["findmnt", "-rn", "-M", target, "-o", "SOURCE,FSTYPE,OPTIONS"],
        text=True, timeout=5, stderr=subprocess.DEVNULL,
    )
    actual, kind, options = line.split()
    flags = set(options.split(","))
    return (actual == source and kind == "fuse.bindfs"
            and {"ro", "nosuid", "nodev", "noexec"} <= flags and "rw" not in flags)


def smart(path):
    """Query only directly attached disks. Never wake a standby disk or use sudo."""
    try:
        device = os.stat(path).st_dev
        block = Path(f"/sys/dev/block/{os.major(device)}:{os.minor(device)}").resolve(strict=True)
        if (block / "partition").exists():
            block = block.parent
        node = Path("/dev") / block.name
        if not os.access(node, os.R_OK):
            return "unknown"
        proc = subprocess.run(["/usr/sbin/smartctl", "-n", "standby", "-H", "-j", node],
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=4)
        if proc.returncode < 0:
            return "unknown"
        if proc.returncode & 8:
            return "failed"
        payload = json.loads(proc.stdout)
        if not isinstance(payload, dict) or not isinstance(payload.get("smart_status"), dict):
            return "unknown"
        passed = payload["smart_status"].get("passed")
        if passed is False:
            return "failed"
        if proc.returncode == 0 and passed is True:
            return "passed"
    except ERRORS:
        pass
    return "unknown"


def backup_status(directory, now):
    # A seal timestamp is inventory evidence only. Never open backup contents.
    newest = None
    with os.scandir(directory) as entries:
        for entry in entries:
            if not entry.is_dir(follow_symlinks=False):
                continue
            seal = Path(entry.path) / SEAL
            try:
                meta = seal.lstat()
            except FileNotFoundError:
                continue
            if not seal.is_symlink() and seal.is_file() and meta.st_size == 65:
                newest = max(newest or 0, int(meta.st_mtime))
    if newest is None or newest > now:
        return {"status": "unknown"}
    age = now - newest
    limit = positive("MAX_BACKUP_AGE_SECONDS", 48 * 3600)
    return {"status": "stale" if age > limit else "recent", "seal_age_seconds": age}


def scheduled_status(now):
    try:
        job = json.loads((STATE.parent / "backup/last.json").read_text())
    except FileNotFoundError:
        return None
    except (ValueError, OSError):
        return {"status": "failed"}
    if not isinstance(job, dict):
        return {"status": "failed"}
    point = job.get("last_verified")
    status = job.get("status")
    if status in ("preflight", "stopping", "copying", "verifying"):
        return {"status": "running"}
    result = {"status": "failed"}
    if type(point) is int and point <= now:
        result["verified_point_age_seconds"] = now - point
        if status == "passed":
            result["status"] = ("stale" if now - point > positive("MAX_BACKUP_AGE_SECONDS", 48 * 3600)
                                else "recent")
    return result


def drill_status(now):
    try:
        record = json.loads((STATE / "drill.json").read_text())
        age = now - int(record["time"])
        if age >= 0 and record["status"] in ("passed", "failed"):
            return {"status": record["status"], "age_seconds": age}
    except (OSError, ValueError, TypeError, KeyError):
        pass
    return {"status": "unknown"}


def recovery_status(now):
    scheduled = (Path.home() / ".config/systemd/user/timers.target.wants/mycloud-gen2-recovery.timer").is_symlink()
    try:
        record = json.loads((STATE / "recovery.json").read_text())
        age = now - int(record["time"])
        status = record["status"]
        if age < 0 or status not in ("passed", "failed", "running"):
            raise ValueError("invalid recovery state")
        if status == "running" and age > 360:
            status = "failed"
        if status == "passed" and scheduled and age > 9 * 86400:
            status = "stale"
        result = {"status": status, "age_seconds": age, "scheduled": scheduled}
        if record.get("last_success") is not None:
            result["success_age_seconds"] = now - int(record["last_success"])
        if "restore_seconds" in record:
            result["restore_seconds"] = int(record["restore_seconds"])
        return result
    except FileNotFoundError:
        return {"status": "unknown" if scheduled else "disabled", "scheduled": scheduled}
    except (OSError, ValueError, TypeError, KeyError):
        return {"status": "failed", "scheduled": scheduled}


def service_ok(details=None):
    if subprocess.run(["systemctl", "--user", "is-active", "--quiet", "mycloud-gen2.service"],
                      timeout=4, stderr=subprocess.DEVNULL).returncode:
        return False
    context = ssl.create_default_context(cafile=str(ROOT / "tls-m10/MyCloud-Gen2-LAN-CA.crt"))
    context.hostname_checks_common_name = False
    client = http.client.HTTPSConnection("mycloud.home.arpa", 8788, timeout=3, context=context)
    try:
        client.connect()
        if details is not None:
            cert = client.sock.getpeercert()
            expiry = int(ssl.cert_time_to_seconds(cert["notAfter"]))
            details["expires"] = expiry
            details["days_left"] = (expiry - int(time.time())) // 86400
        client.request("GET", "/api/files")
        return client.getresponse().status == 401
    except http.client.HTTPException:
        return False
    finally:
        client.close()


def collect():
    now = int(time.time())
    minimum = positive("MIN_FREE_BYTES", 1024**3)
    result = {"system": {"ok": False}, "storage": {"ok": False},
              "archive": {"ok": False}, "service": {"ok": False},
              "smart": {"system": "unknown", "storage": "unknown"},
              "backup": {"status": "unknown"}, "archive_drill": drill_status(now),
              "recovery": recovery_status(now)}
    job = scheduled_status(now)
    if job is not None:
        result["backup"] = job
    try:
        result["service"]["ok"] = service_ok(result["service"])
    except ERRORS:
        pass
    try:
        result["system"] = capacity("/", minimum)
        result["smart"]["system"] = smart("/")
    except ERRORS:
        pass
    try:
        if not os.path.ismount(DISK):
            return result
        result["storage"] = capacity(DISK, minimum)
        result["smart"]["storage"] = smart(DISK)
    except ERRORS:
        return result
    try:
        if job is None:
            result["backup"] = backup_status(ROOT / "snapshots", now)
    except ERRORS:
        pass
    target = ROOT / "data/files/1/archive"
    marker = ROOT / "data/.archive-ro"
    try:
        if (marker.is_symlink() or not marker.is_file()
                or not archive_ok(target, str(DISK / "archive"))):
            return result
        subprocess.run([sys.executable, "-c",
                        "import os,sys; next(os.scandir(sys.argv[1]), None)", target],
                       timeout=5, check=True, stderr=subprocess.DEVNULL)
        result["archive"] = {"ok": True}
    except ERRORS:
        pass
    return result


def bounded():
    # Bound the entire check, including statvfs and lookups on a stalled volume.
    try:
        data = subprocess.check_output([sys.executable, __file__, "--collect"],
                                       timeout=30, stderr=subprocess.DEVNULL)
        return json.loads(data)
    except ERRORS:
        return {"probe": {"ok": False}}


def issues(report):
    if "probe" in report:
        return {"probe": "failed"}
    problems = {key: "failed" for key in ("system", "storage", "archive", "service")
                if not report[key]["ok"]}
    if report["service"].get("days_left", 31) <= 30:
        problems["tls"] = "renew"
    for key in ("backup", "archive_drill", "recovery"):
        status = report[key]["status"]
        if status in ("unknown", "stale", "failed"):
            problems[key] = status
    for key, status in report["smart"].items():
        if status != "passed":
            problems["smart_" + key] = status
    return problems


def save(path, data):
    with tempfile.NamedTemporaryFile("w", dir=path.parent, delete=False) as tmp:
        json.dump(data, tmp, sort_keys=True)
        tmp.flush()
        os.fsync(tmp.fileno())
    os.replace(tmp.name, path)


def monitor():
    STATE.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (STATE / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        path = STATE / "status.json"
        try:
            previous = json.loads(path.read_text())["issues"]
            if not isinstance(previous, dict):
                raise ValueError("invalid state")
        except (OSError, ValueError, KeyError, TypeError):
            previous = {}
        report = bounded()
        current = issues(report)
        for key in ("backup", "recovery"):
            if report.get(key, {}).get("status") == "running" and key in previous:
                current[key] = previous[key]
        if "probe" in current:
            current = {**previous, **current}
        # Only known check names and fixed state strings may reach the journal.
        keys = ("probe", "system", "storage", "service", "tls", "archive", "smart_system",
                "smart_storage", "backup", "archive_drill", "recovery")
        for key in keys:
            if current.get(key) == previous.get(key):
                continue
            status = current.get(key)
            if status is None:
                print(f"RECOVERED {key}", flush=True)
            elif status == "unknown":
                print(f"UNKNOWN {key}", flush=True)
            else:
                print(f"ALERT {key} {status}", flush=True)
        save(path, {"time": int(time.time()), "issues": current, "report": report})


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--collect", action="store_true", help=argparse.SUPPRESS)
    mode.add_argument("--monitor", action="store_true")
    mode.add_argument("--archive-drill", choices=("passed", "failed"))
    args = parser.parse_args()
    if args.archive_drill:
        STATE.mkdir(mode=0o700, parents=True, exist_ok=True)
        save(STATE / "drill.json", {"time": int(time.time()), "status": args.archive_drill})
    elif args.monitor:
        monitor()
    else:
        report = collect() if args.collect else bounded()
        print(json.dumps(report, sort_keys=True))
        if not args.collect:
            return int(any(value != "unknown" for value in issues(report).values()))
    return 0


if __name__ == "__main__":
    sys.exit(main())
