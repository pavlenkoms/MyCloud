"""Opt-in offline snapshot scheduler for mini-server. Never prune generations."""
import argparse
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import time
import uuid

import health

ROOT = health.ROOT
CONFIG = Path.home() / ".config/mycloud-gen2/backup.json"
STATE = Path.home() / ".local/state/mycloud-gen2/backup"
SERVICE = "mycloud-gen2.service"
ERRORS = (OSError, ValueError, subprocess.SubprocessError, RuntimeError)


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


BOUNDS = {"window_minutes": (1, 720), "max_attempts": (1, 5),
          "retry_minutes": (1, 120), "reserve_bytes": (1, 2**63 - 1),
          "outage_seconds": (1, 3600)}
DEFAULTS = {"enabled": False, "incremental": False, "window_minutes": 30, "max_attempts": 2,
            "retry_minutes": 5, "reserve_bytes": 1024**3}
TARGET = ("mount", "folder", "volume_uuid")


def settings():
    try:
        meta = CONFIG.lstat()
    except FileNotFoundError:
        return {"enabled": False}
    require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.getuid()
            and not meta.st_mode & 0o077, "unsafe configuration")
    cfg = json.loads(CONFIG.read_text())
    require(isinstance(cfg, dict) and type(cfg.get("enabled")) is bool, "invalid switch")
    return cfg


def validate(cfg, complete=True):
    require(type(cfg.get("incremental", False)) is bool, "invalid incremental setting")
    for name, (low, high) in BOUNDS.items():
        if complete or name in cfg:
            value = cfg.get(name)
            require(type(value) is int and low <= value <= high, f"{name} must be {low}–{high}")
    if complete or "utc" in cfg:
        require(isinstance(cfg.get("utc"), str)
                and re.fullmatch(r"(?:[01][0-9]|2[0-3]):[0-5][0-9]", cfg["utc"]),
                "set --utc HH:MM")
    if complete or any(key in cfg for key in TARGET):
        require(all(isinstance(cfg.get(key), str) for key in TARGET), "set --destination")
        require(str(uuid.UUID(cfg["volume_uuid"])) == cfg["volume_uuid"], "invalid volume UUID")
        mount = Path(cfg["mount"])
        require(mount.is_absolute() and mount != Path("/") and ".." not in mount.parts, "invalid mount")
        require(re.fullmatch(r"[a-zA-Z0-9_-][a-zA-Z0-9_.-]{0,99}", cfg["folder"]), "invalid folder")


def config():
    cfg = settings()
    if not cfg["enabled"]:
        return None
    validate(cfg)
    return cfg


TIMER = "mycloud-gen2-backup.timer"


def timer_active():
    try:
        return all(subprocess.run(["systemctl", "--user", action, "--quiet", TIMER],
                                  timeout=3, stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL).returncode == 0
                   for action in ("is-enabled", "is-active"))
    except ERRORS:
        return False


def set_timer(enabled):
    subprocess.run(["systemctl", "--user", "enable" if enabled else "disable", "--now", TIMER],
                   check=True, timeout=8, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def revision(cfg):
    return hashlib.sha256(json.dumps(cfg, sort_keys=True).encode()).hexdigest()


def web_settings(cfg):
    result = {key: cfg.get(key) for key in (*BOUNDS, "utc", "enabled")}
    result["incremental"] = cfg.get("incremental", False)
    result["destination"] = str(Path(cfg["mount"]) / cfg["folder"]) if "mount" in cfg else ""
    result["revision"] = revision(cfg)
    result["timer_active"] = timer_active()
    result["reserve_bytes"] = str(cfg["reserve_bytes"])
    return result


def web_update(data):
    require(isinstance(data, dict) and set(data) == {*BOUNDS, "incremental", "utc", "enabled", "destination", "revision"},
            "invalid fields")
    require(type(data["enabled"]) is bool and isinstance(data["destination"], str)
            and isinstance(data["revision"], str), "invalid types")
    require(isinstance(data["reserve_bytes"], str)
            and re.fullmatch(r"[0-9]{1,19}", data["reserve_bytes"]), "reserve_bytes")
    data["reserve_bytes"] = int(data["reserve_bytes"])
    expected = data.pop("revision")
    return configure(data, expected)


def configure(changes, expected=None):
    require(changes, "supply settings or use show")
    STATE.mkdir(parents=True, mode=0o700, exist_ok=True)
    with (STATE / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        cfg = {**DEFAULTS, **settings()}
        selected = changes.pop("destination", None)
        was_enabled = cfg["enabled"]
        if expected is not None:
            require(revision(cfg) == expected, "stale")
            original = str(Path(cfg["mount"]) / cfg["folder"]) if "mount" in cfg else ""
            if selected == original:
                selected = None  # Never silently re-pin a replacement volume.
            elif not selected:
                changes["clear_destination"] = True
                selected = None
            for key in ("utc", "outage_seconds"):
                if changes[key] is None:
                    cfg.pop(key, None)
                    changes.pop(key)
        if changes.pop("clear_destination", False):
            for key in TARGET:
                cfg.pop(key, None)
        if selected is not None:
            path = Path(selected)
            require(path.is_absolute() and path.resolve(strict=True) == path,
                    "use an existing absolute directory without symlinks")
            mount = path.parent
            require(os.path.ismount(mount), "destination must be directly under a mounted volume")
            identity = subprocess.check_output(
                ["findmnt", "-rn", "-M", mount, "-o", "UUID"], timeout=5,
                text=True, stderr=subprocess.DEVNULL).strip()
            cfg.update(mount=str(mount), folder=path.name, volume_uuid=identity)
        cfg.update(changes)
        validate(cfg, complete=cfg["enabled"])
        if selected is not None or cfg["enabled"]:
            with destination(cfg) as fd:
                capacity(cfg, fd)
        CONFIG.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
        # Enable only after validation, while the job lock blocks early ticks.
        if expected is not None and cfg["enabled"]:
            set_timer(True)
        write_json(CONFIG, cfg)
        if expected is not None and not cfg["enabled"] and (was_enabled or timer_active()):
            set_timer(False)
        return cfg


def slot(cfg, now):
    hour, minute = map(int, cfg["utc"].split(":"))
    start = now // 86400 * 86400 + hour * 3600 + minute * 60
    return start if start <= now else start - 86400


def due(cfg, record, now):
    start = slot(cfg, now)
    if now >= start + cfg["window_minutes"] * 60 or start < record.get("slot", 0):
        return False
    if start != record.get("slot"):
        return True
    return (record["status"] == "preflight_failed" and record["attempt"] < cfg["max_attempts"]
            and now >= record["finished"] + cfg["retry_minutes"] * 60)


def load():
    try:
        data = json.loads((STATE / "last.json").read_text())
    except FileNotFoundError:
        return {}
    require(isinstance(data, dict) and type(data.get("slot")) is int
            and type(data.get("attempt")) is int and type(data.get("status")) is str,
            "invalid scheduler state")
    return data


def save(record):
    write_json(STATE / "last.json", record)


def write_json(path, record):
    with tempfile.NamedTemporaryFile("w", dir=path.parent, delete=False) as out:
        json.dump(record, out, sort_keys=True)
        out.flush()
        os.fsync(out.fileno())
    os.replace(out.name, path)
    fd = os.open(path.parent, os.O_DIRECTORY | os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def volume(cfg, fd):
    mount = Path(cfg["mount"])
    folder = mount / cfg["folder"]
    require(mount.resolve(strict=True) == mount and os.path.ismount(mount), "absent volume")
    identity = subprocess.check_output(
        ["findmnt", "-rn", "-M", mount, "-o", "UUID,FSROOT"], timeout=5,
        text=True, stderr=subprocess.DEVNULL).split()
    require(identity == [cfg["volume_uuid"], "/"], "wrong volume")
    info = os.fstat(fd)
    require(info.st_dev == mount.stat().st_dev and info.st_dev not in
            (Path("/").stat().st_dev, ROOT.stat().st_dev), "unsafe target device")
    require(os.path.samestat(info, folder.lstat()) and info.st_uid == os.getuid()
            and not info.st_mode & 0o077, "unsafe target folder")
    require(os.access(folder, os.W_OK | os.X_OK), "unwritable target")


@contextlib.contextmanager
def destination(cfg):
    # Pin the opened directory. No mkdir or fallback to an underlying mount point.
    mount = Path(cfg["mount"])
    require(os.path.ismount(mount), "absent volume")
    fd = os.open(mount / cfg["folder"], os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        volume(cfg, fd)
        yield fd
    finally:
        os.close(fd)


def source():
    require(os.path.ismount(ROOT.parent) and not ROOT.is_symlink(), "source mount")
    data = ROOT / "data"
    require(data.is_dir() and not data.is_symlink() and (data / "meta.db").is_file(),
            "source data")
    require(stat.S_ISREG((data / ".archive-ro").lstat().st_mode), "marker")
    subprocess.run([ROOT / "current/cloud-server", "check-archive", data], timeout=10,
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def estimate(data, block):
    """Charge logical size per name, including hard links and SQLite workspace."""
    device = data.stat().st_dev
    size, count = 0, 0
    archive = data / "files/1/archive"

    def visit(directory, depth):
        nonlocal size, count
        require(depth <= 128, "depth")
        with os.scandir(directory) as items:
            for item in items:
                path = Path(item.path)
                if path == archive:
                    continue
                m = item.stat(follow_symlinks=False)
                require(m.st_dev == device and (stat.S_ISDIR(m.st_mode) or stat.S_ISREG(m.st_mode)),
                        "unexpected source entry")
                count += 1
                amount = max(1, (m.st_size + block - 1) // block) * block
                size += amount * (4 if path.parent == data and item.name in
                                  ("meta.db", "meta.db-wal") else 1)
                if stat.S_ISDIR(m.st_mode):
                    visit(path, depth + 1)

    visit(data, 0)
    return size, count


def capacity(cfg, fd, required=(0, 0)):
    stats = os.fstatvfs(fd)
    size, count = required
    require(not stats.f_flag & os.ST_RDONLY and stats.f_bavail * stats.f_frsize
            >= cfg["reserve_bytes"] + size and stats.f_favail >= count + 32, "space reserve")


def control(action):
    subprocess.run(["systemctl", "--user", action, SERVICE], timeout=110, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def restart(record):
    control("start")
    for _ in range(10):
        if health.service_ok():
            record["restart_pending"] = False
            record["outage_seconds"] = max(0, time.time() - record["stop_requested"])
            return
        time.sleep(1)
    raise RuntimeError("service unavailable")


def snapshot(cfg, fd, name, deadline, base=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("CLOUD_")}
    env["CLOUD_DATA"] = str(ROOT / "data")
    require(time.monotonic() < deadline, "budget elapsed")
    command = [ROOT / "current/cloud-server", "backup-incremental" if cfg.get("incremental") else "backup", name]
    if base:
        command.append(base)
    with subprocess.Popen(command, cwd=ROOT, env=env,
                          pass_fds=(fd,), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as child:
        try:
            while child.poll() is None:
                capacity(cfg, fd)
                remaining = deadline - time.monotonic()
                require(remaining > 0, "backup timeout")
                try:
                    child.wait(timeout=min(1, remaining))
                except subprocess.TimeoutExpired:
                    pass
            require(child.returncode == 0, "backup failed")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()


def verify(fd, name):
    subprocess.run([ROOT / "current/cloud-server", "verify-backup", name], cwd=ROOT,
                   pass_fds=(fd,), timeout=3600, check=True, stdout=subprocess.DEVNULL,
                   stderr=subprocess.DEVNULL)


def attempt(cfg, record):
    record["stage"] = "source"
    source()
    require(health.service_ok(), "inactive service")
    record["stage"] = "destination"
    with destination(cfg) as fd:
        record["stage"] = "base"
        base = None
        target = [cfg["volume_uuid"], cfg["folder"]]
        previous = record.get("verified_generation")
        if cfg.get("incremental") and previous and record.get("verified_target") == target:
            require(re.fullmatch(r"gen2-[0-9]+-[0-9a-f]{32}", previous), "invalid base")
            require(stat.S_ISDIR(os.stat(previous, dir_fd=fd, follow_symlinks=False).st_mode), "missing base")
            base = f"/proc/self/fd/{fd}/{previous}"
        record["stage"] = "estimate"
        required = estimate(ROOT / "data", os.fstatvfs(fd).f_frsize)
        record["stage"] = "reserve"
        capacity(cfg, fd, required)
        record["stage"] = "recheck"
        volume(cfg, fd)
        source()
        require(health.service_ok(), "service changed")
        require(time.time() < record["slot"] + cfg["window_minutes"] * 60, "window closed")
        generation = f'gen2-{record["slot"]}-{uuid.uuid4().hex}'
        name = f"/proc/self/fd/{fd}/{generation}"
        record.pop("stage")
        record.update(status="stopping", restart_pending=True, generation=generation,
                      stop_requested=time.time())
        save(record)
        deadline = time.monotonic() + cfg["outage_seconds"]
        try:
            control("stop")
            record["status"] = "copying"
            record["recovery_point"] = int(time.time())
            source()
            volume(cfg, fd)
            capacity(cfg, fd, required)
            snapshot(cfg, fd, name, deadline, base)
        finally:
            restart(record)
            save(record)
        record["status"] = "verifying"
        save(record)
        volume(cfg, fd)
        verify(fd, name)
        volume(cfg, fd)
        capacity(cfg, fd)
        record["last_verified"] = record["recovery_point"]
        record["verified_generation"] = generation
        record["verified_target"] = target
        record["status"] = "over_budget" if record["outage_seconds"] > cfg["outage_seconds"] else "passed"


def tick(recover_only=False):
    cfg = None if recover_only else config()
    if not cfg and not (STATE / "last.json").exists():
        return
    STATE.mkdir(parents=True, mode=0o700, exist_ok=True)
    with (STATE / "lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        # A settings change may have completed while this tick waited for the lock.
        if not recover_only:
            cfg = config()
        old = load()
        if old.get("restart_pending"):
            restart(old)
            old["status"] = "interrupted"
            old["finished"] = int(time.time())
            save(old)
            return
        if old.get("status") in ("preflight", "stopping", "copying", "verifying"):
            old.update(status="interrupted", finished=int(time.time()))
            save(old)
            return
        now = int(time.time())
        if not cfg or not due(cfg, old, now):
            return
        start = slot(cfg, now)
        record = {"slot": start, "attempt": old["attempt"] + 1 if old.get("slot") == start else 1,
                  "started": now, "last_verified": old.get("last_verified"),
                  "verified_target": old.get("verified_target"),
                  "verified_generation": old.get("verified_generation"),
                  "stage": "deployment_lock", "status": "preflight"}
        save(record)
        try:
            with (ROOT / ".deploy.lock").open("r") as deploy:
                fcntl.flock(deploy, fcntl.LOCK_EX | fcntl.LOCK_NB)
                attempt(cfg, record)
        except ERRORS:
            if record.get("restart_pending"):
                record["status"] = "restart_failed"
            elif record["status"] == "preflight":
                record["status"] = "preflight_failed"
            else:
                record["status"] += "_failed"
            raise
        finally:
            record["finished"] = int(time.time())
            save(record)
            print("backup", record["status"], flush=True)


def dashboard():
    cfg = settings()
    validate(cfg, complete=cfg["enabled"])
    record = load()
    try:
        summary = json.loads((STATE / "preview.json").read_text())
    except FileNotFoundError:
        summary = {}
    preview = None
    if "mount" in cfg and summary.get("revision") == revision(cfg):
        preview = {k: int(summary[k]) for k in ("at", "keep", "candidates", "releasable_bytes",
                                               "shared_with_kept_bytes", "external_only_dependencies_bytes")}
    target = [cfg.get("volume_uuid"), cfg.get("folder")]
    verified = record.get("last_verified") if record.get("verified_target") == target else None
    return dict(enabled=cfg["enabled"], configured="mount" in cfg, status=record.get("status"),
                verified=verified, preview=preview)


def preview(keep):
    # Explicit offline operator command. Never verify whole generations on HTTP polls.
    require(keep > 0, "keep at least one generation")
    STATE.mkdir(parents=True, mode=0o700, exist_ok=True)
    with (STATE / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        cfg = settings()
        validate(cfg, complete=False)
        require("mount" in cfg, "no target")
        with destination(cfg) as fd:
            report = json.loads(subprocess.check_output(
                [ROOT / "current/cloud-server", "retention-preview", f"/proc/self/fd/{fd}", str(keep)],
                pass_fds=(fd,), timeout=86400))
            volume(cfg, fd)
            require(report["preview_only"] is True, "unexpected report")
            summary = {k: report[k] for k in ("releasable_bytes", "shared_with_kept_bytes",
                                               "external_only_dependencies_bytes")}
            summary.update(at=int(time.time()), revision=revision(cfg),
                           keep=len(report["keep"]), candidates=len(report["candidates"]))
            write_json(STATE / "preview.json", summary)
            return report


def main():
    parser = argparse.ArgumentParser()
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("status", "tick", "recover"):
        actions.add_parser(action)
    actions.add_parser("web-status")
    actions.add_parser("preview").add_argument("--keep", type=int, required=True)
    actions.add_parser("web-show")
    actions.add_parser("web-save")
    actions.add_parser("show", help="show settings and defaults, without writing")
    edit = actions.add_parser("configure", help="update only the specified settings",
                              argument_default=argparse.SUPPRESS, allow_abbrev=False)
    edit.add_argument("--utc", metavar="HH:MM", help="daily UTC start time")
    target = edit.add_mutually_exclusive_group()
    target.add_argument("--destination", metavar="PATH", help="existing private folder under a mount")
    target.add_argument("--clear-destination", action="store_true", help="forget target, retain all files")
    for name, (low, high) in BOUNDS.items():
        edit.add_argument("--" + name.replace("_", "-"), type=int, help=f"{low}–{high}")
    mode = edit.add_mutually_exclusive_group()
    mode.add_argument("--incremental", action="store_true", help="reuse verified read-only payloads")
    mode.add_argument("--full", dest="incremental", action="store_false", help="copy all payloads")
    switch = edit.add_mutually_exclusive_group()
    switch.add_argument("--enable", dest="enabled", action="store_true", help="allow jobs when timer runs")
    switch.add_argument("--disable", dest="enabled", action="store_false", help="block new jobs")
    args = parser.parse_args()
    os.umask(0o077)
    try:
        if args.action == "web-status":
            print(json.dumps(dashboard()))
        elif args.action == "preview":
            print(json.dumps(preview(args.keep)))
        elif args.action == "web-show":
            print(json.dumps(web_settings({**DEFAULTS, **settings()})))
        elif args.action == "web-save":
            print(json.dumps(web_settings(web_update(json.load(sys.stdin)))))
        elif args.action == "show":
            print(json.dumps({**DEFAULTS, **settings()}, sort_keys=True, indent=2))
        elif args.action == "configure":
            values = {k: v for k, v in vars(args).items() if k != "action"}
            print(json.dumps(configure(values), sort_keys=True, indent=2))
        elif args.action == "status":
            print(json.dumps({"configured": bool(config()), "last": load()}, sort_keys=True))
        else:
            tick(args.action == "recover")
    except ERRORS as error:
        if args.action.startswith("web-"):
            if isinstance(error, BlockingIOError) or str(error) == "stale":
                return 3
            if isinstance(error, subprocess.SubprocessError):
                return 4
            if isinstance(error, (ValueError, FileNotFoundError, PermissionError)):
                return 2
            return 1
        if args.action in ("configure", "show"):
            print(f"Backup settings error: {error}", file=sys.stderr)
            return 1
        print("Backup scheduler failed. Inspect private status and service health.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
