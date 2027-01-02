"""No production config, mounts or service operations. Optional Linux binary round trip."""
from contextlib import contextmanager
import base64
import shutil
import fcntl
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch
from urllib.request import Request, build_opener, ProxyHandler

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "deploy"))
import backup as job

cfg = dict(enabled=True, utc="23:55", window_minutes=15, max_attempts=2, retry_minutes=3,
           reserve_bytes=1024**2, outage_seconds=60, mount="/synthetic", folder="private",
           volume_uuid="aaaaaaaa-1111-2222-3333-444444444444")
start = 86400 * 100 + 23 * 3600 + 55 * 60
assert job.due(cfg, {}, start + 600)
assert not job.due(cfg, {}, start + 900)
failed = dict(slot=start, attempt=1, status="preflight_failed", finished=start)
assert not job.due(cfg, failed, start + 179)
assert job.due(cfg, failed, start + 180)
for changes in (dict(attempt=2), dict(status="passed"), dict(status="copying_failed")):
    assert not job.due(cfg, {**failed, **changes}, start + 300)


def setup(base):
    job.ROOT = base / "instance"
    job.CONFIG = base / "backup.json"
    job.STATE = base / "state/backup"
    job.health.STATE = base / "state/health"
    job.ROOT.mkdir()
    (job.ROOT / ".deploy.lock").touch()
    (job.ROOT / "data").mkdir()
    (base / "private").mkdir(mode=0o700)
    cfg.update(utc=time.strftime("%H:%M", time.gmtime()), mount=str(base))


def configure():
    job.CONFIG.write_text(json.dumps(cfg))
    job.CONFIG.chmod(0o600)
    assert job.config() == cfg


@contextmanager
def local_destination(_):
    fd = os.open(job.CONFIG.parent / "private", os.O_DIRECTORY | os.O_RDONLY)
    try:
        yield fd
    finally:
        os.close(fd)


def fails(fn):
    try:
        fn()
    except job.ERRORS:
        return
    raise AssertionError("unexpected success")


with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp).resolve()
    env = dict(os.environ, HOME=str(home))
    config_path = home / ".config/mycloud-gen2/backup.json"

    def cli(*args, expected=0):
        proc = subprocess.run([sys.executable, "-B", job.__file__, *args], env=env,
                              capture_output=True, text=True)
        assert proc.returncode == expected, (proc.stderr, proc.stdout)
        return json.loads(proc.stdout) if not expected else proc.stderr

    assert not cli("show")["enabled"] and not config_path.exists()
    initial = cli("configure", "--utc", "03:30", "--window-minutes", "45")
    assert not initial["enabled"] and "mount" not in initial
    assert config_path.stat().st_mode & 0o777 == 0o600
    changed = cli("configure", "--outage-seconds", "300", "--max-attempts", "3",
                  "--retry-minutes", "10", "--reserve-bytes", "1048576")
    assert changed == dict(initial, outage_seconds=300, max_attempts=3,
                           retry_minutes=10, reserve_bytes=1048576)
    for options in [("--utc", "24:00"), ("--enable",), ("--window-minutes", "0"),
                    ("--destination", str(home / "missing")), ("--max-attempts", "6")]:
        cli("configure", *options, expected=1)
        assert cli("show") == changed
    job.CONFIG = config_path
    job.STATE = home / ".local/state/mycloud-gen2/backup"
    (home / "private").mkdir(mode=0o700)
    with patch("os.path.ismount", return_value=True), \
            patch("subprocess.check_output", return_value=cfg["volume_uuid"]), \
            patch.object(job, "volume") as volume:
        saved = job.configure({"destination": str(home / "private")})
        assert saved["volume_uuid"] == cfg["volume_uuid"] and not saved["enabled"]
        assert job.configure({"enabled": True})["enabled"]
        assert job.configure({"utc": "02:00"})["enabled"]
        assert volume.call_count == 3
    assert not cli("configure", "--disable")["enabled"]
    with patch("os.path.ismount", return_value=True), patch.object(job, "volume") as volume, \
            patch.object(job, "timer_active", return_value=False), \
            patch.object(job, "set_timer") as timer:
        def web_save(enabled):
            fields = job.web_settings(job.settings())
            fields.pop("timer_active")
            return job.web_update(dict(fields, enabled=enabled))

        timer.side_effect = subprocess.CalledProcessError(1, ["systemctl"])
        fails(lambda: web_save(True))
        timer.assert_called_once_with(True)
        assert not job.settings()["enabled"]
        timer.side_effect = None
        assert web_save(True)["enabled"]
        timer.assert_called_with(True)
        assert not web_save(False)["enabled"]
        timer.assert_called_with(False)
        assert volume.call_count == 2
    report = dict(preview_only=True, keep=["recent"], candidates=["old"], releasable_bytes=500,
                  shared_with_kept_bytes=20, external_only_dependencies_bytes=10)
    with patch("os.path.ismount", return_value=True), patch.object(job, "volume"), \
            patch("subprocess.check_output", return_value=json.dumps(report)):
        assert job.preview(1) == report
    dashboard = cli("web-status")
    assert dashboard["preview"]["releasable_bytes"] == 500
    assert dashboard["preview"]["candidates"] == 1
    assert "private" not in str(dashboard) and "recent" not in str(dashboard)
    assert "mount" not in cli("configure", "--clear-destination")
    assert cli("web-status")["preview"] is None
    assert (home / "private").is_dir()
    with (job.STATE / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        cli("configure", "--utc", "01:00", expected=1)
        assert cli("show")["utc"] == "02:00"
    print("CLI draft, partial updates, target detection, switches, permissions and rejected edits OK")


with tempfile.TemporaryDirectory() as tmp, patch.object(job, "control") as control:
    base = Path(tmp)
    setup(base)
    job.tick()
    assert not job.STATE.exists()
    job.CONFIG.write_text('{"enabled":false}')
    job.CONFIG.chmod(0o600)
    job.tick()
    assert not job.STATE.exists()
    configure()
    job.CONFIG.chmod(0o644)
    fails(job.config)
    configure()
    with patch.object(job, "source"), patch.object(job.health, "service_ok", return_value=True):
        with patch("os.path.ismount", return_value=False):
            fails(job.tick)
        assert job.load()["status"] == "preflight_failed"
        assert not list((base / "private").iterdir())
        job.tick()
        assert job.load()["attempt"] == 1
        with local_destination(cfg) as fd, patch("os.path.ismount", return_value=True), \
                patch("subprocess.check_output", return_value="wrong /"):
            fails(lambda: job.volume(cfg, fd))
        job.save(dict(slot=1, status="passed", attempt=1))
        with (job.STATE / "lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            job.tick()
            assert job.load()["slot"] == 1
        with patch.object(job, "destination", local_destination), patch.object(job, "volume"):
            cfg["reserve_bytes"] = 2**62
            configure()
            fails(job.tick)
            assert job.load()["status"] == "preflight_failed"
            cfg["reserve_bytes"] = 1024**2
            configure()
            control.assert_not_called()
            for error in (RuntimeError("disk full"), subprocess.TimeoutExpired("synthetic", 5)):
                job.save(dict(slot=1, status="passed", attempt=1))
                with patch.object(job, "snapshot", side_effect=error):
                    fails(job.tick)
                assert [c.args for c in control.call_args_list] == [("stop",), ("start",)]
                control.reset_mock()
                assert job.load()["status"] == "copying_failed"
                assert not job.load()["restart_pending"]
                job.tick()
                control.assert_not_called()
            cfg["incremental"] = True
            configure()
            job.save(dict(slot=1, status="passed", attempt=1, verified_generation="gen2-1-" + "a"*32,
                          verified_target=[cfg["volume_uuid"], cfg["folder"]]))
            fails(job.tick)
            assert job.load()["stage"] == "base"
            control.assert_not_called()
            # Simulate reboot after a kill between stop and restart.
            job.save(dict(slot=start, status="stopping", attempt=1, restart_pending=True,
                          stop_requested=time.time()-5))
            job.tick(recover_only=True)
            job.tick(recover_only=True)
            control.assert_called_once_with("start")
            assert job.load()["status"] == "interrupted"
            assert job.health.scheduled_status(int(time.time())) == {"status": "failed"}
    print("Default off, UTC midnight, missed window, retries, overlap, absent/wrong disk, reserve, restart and reboot OK")


def integration(binary):
    """Use a real Linux child and real backup CLI with a pinned temporary directory."""
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        setup(base)
        cfg["incremental"] = True
        configure()
        (job.ROOT / "current").mkdir()
        (job.ROOT / "current/cloud-server").symlink_to(binary)
        data = job.ROOT / "data"
        env = dict(os.environ, CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(data),
                   CLOUD_PASSWORD="synthetic-drill-only")
        child = None
        client = build_opener(ProxyHandler({}))

        def ready():
            with client.open(url, timeout=5) as response:
                return response.status == 200

        def control(action):
            nonlocal child, url
            if action == "stop":
                child.send_signal(signal.SIGINT)
                assert child.wait(timeout=10) == 0
            else:
                assert action == "start" and (child is None or child.poll() is not None)
                child = subprocess.Popen([binary], env=env, cwd=job.ROOT,
                                         stderr=subprocess.PIPE, text=True)
                for line in child.stderr:
                    if "address=" in line:
                        url = "http://" + line.split("address=")[-1].strip()
                        assert ready()
                        return
                raise RuntimeError("no test listener")

        def api(path, method="GET", body=None):
            token = base64.b64encode(b"admin:synthetic-drill-only").decode()
            req = Request(url + "/api/" + path, method=method, data=body,
                          headers={"Authorization": "Basic " + token, "X-Cloud": "1"})
            with client.open(req, timeout=5) as response:
                return response.read()

        url = ""
        try:
            control("start")
            api("files?path=probe", "PUT", b"fixture")
            api("files?path=probe", "PATCH", b'{"tags":["verified"],"favorite":true}')
            api("files?path=edit", "PUT", b"original")
            with patch.object(job, "control", control), patch.object(job.health, "service_ok", ready), \
                    patch.object(job, "source"), patch.object(job, "volume"), \
                    patch.object(job, "destination", local_destination):
                # Exercise a real stop and restart, failing the copy before publication.
                with patch.object(job, "snapshot", side_effect=OSError("simulated full volume")):
                    fails(job.tick)
                assert ready() and job.load()["status"] == "copying_failed"
                assert not list((base / "private").iterdir())
                job.STATE = base / "second-state/backup"
                job.health.STATE = base / "second-state/health"
                job.tick()
                result = job.load()
                assert result["status"] == "passed" and ready()
                snapshot = base / "private" / result["generation"]
                assert (snapshot / "files/1/probe").read_bytes() == b"fixture"
                job.tick()
                assert len(list((base / "private").iterdir())) == 1
                api("files/move?path=probe&to=moved", "POST")
                api("files?path=edit", "PUT", b"changed")
                result["slot"] -= 86400
                job.save(result)
                job.tick()
                second = job.load()
                assert second["status"] == "passed" and ready()
                latest = base / "private" / second["generation"]
                assert (snapshot / "files/1/probe").samefile(latest / "files/1/moved")
                api("files?path=edit", "DELETE")
                second["slot"] -= 86400
                job.save(second)
                job.tick()
                third = job.load()
                assert third["status"] == "passed" and ready()
                final = base / "private" / third["generation"]
                plan = json.loads(subprocess.check_output([binary, "retention-preview", final.parent, "1"]))
                assert plan["keep"] == [final.name] and len(plan["candidates"]) == 2
                assert plan["shared_with_kept_bytes"] >= len(b"fixture")
                assert len(list(final.parent.iterdir())) == 3
                now = int(time.time())
                status = job.health.scheduled_status(now)
                assert status["status"] == "recent"
                print("Verified synthetic backup, restart and deduplication. Outage seconds",
                      round(result["outage_seconds"], 3), "point age seconds",
                      status["verified_point_age_seconds"])
                control("stop")
                # Marked snapshots require a separate bindfs recovery before startup.
                # Test exclusion independently, leaving the three local restores intact.
                (data / ".archive-ro").touch()
                (data / "files/1/archive").mkdir()
                (data / "files/1/archive/excluded").write_bytes(b"external")
                marked = final.parent / "marked"
                subprocess.run([binary, "backup-incremental", marked, final], env=env, cwd=base, check=True)
                assert not (marked / "files/1/archive").exists()
                for i, generation in enumerate((snapshot, latest, final)):
                    restore = base / f"restore{i}"
                    shutil.copytree(generation, restore)
                    subprocess.run([binary, "verify-backup", restore], check=True)
                    env["CLOUD_DATA"] = str(restore)
                    control("start")
                    name = "probe" if i == 0 else "moved"
                    assert api("content?path=" + name) == b"fixture"
                    assert name.encode() in api("files?view=favorites&tag=verified")
                    if i < 2:
                        assert api("content?path=edit") == (b"original" if i == 0 else b"changed")
                    else:
                        assert b"edit" in api("files?view=trash")
                        assert not (restore / "files/1/edit").exists()
                    control("stop")
                print("Three independent incremental restores and retention preview OK")
        finally:
            if child and child.poll() is None:
                control("stop")


if len(sys.argv) > 1:
    integration(Path(sys.argv[1]).resolve(strict=True))
