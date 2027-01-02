"""Isolated monitor tests. No real mount, SMART access or systemd operations."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch, Mock

spec = importlib.util.spec_from_file_location("health", "deploy/health.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
source = "/mnt/storage/disk1/archive"
valid = source + " fuse.bindfs ro,nosuid,nodev,noexec,relatime"
with patch("subprocess.check_output") as findmnt:
    findmnt.return_value = valid
    assert probe.archive_ok("target", source)
    for invalid in (valid.replace("ro,", "rw,"), valid.replace("nodev,", ""),
                    valid.replace(source, "/other"), valid.replace("fuse.bindfs", "ext4")):
        findmnt.return_value = invalid
        assert not probe.archive_ok("target", source)
assert not probe.capacity(Path.cwd(), 2**80)["ok"]
with patch.dict(os.environ, MIN_FREE_INODES=str(2**80)):
    assert not probe.capacity(Path.cwd(), 1)["ok"]
with patch.object(Path, "resolve", return_value=Path("/fixture/sdb")), \
     patch("os.access", return_value=False), patch("subprocess.run") as run:
    assert probe.smart("/") == "unknown"
    run.assert_not_called()
    with patch("os.access", return_value=True):
        run.return_value = Mock(returncode=8)
        assert probe.smart("/") == "failed"
        run.return_value = Mock(returncode=0, stdout=b'{"smart_status":{"passed":true}}')
        assert probe.smart("/") == "passed"
        run.side_effect = subprocess.TimeoutExpired("secret", 4)
        assert probe.smart("/") == "unknown"

with patch("subprocess.run", return_value=Mock(returncode=0)), patch("ssl.create_default_context") as context, patch("http.client.HTTPSConnection") as http:
    http.return_value.getresponse.return_value.status = 401
    assert probe.service_ok()
    http.assert_called_once_with("mycloud.home.arpa",8788,timeout=3,context=context.return_value)
    assert context.return_value.hostname_checks_common_name is False
    http.return_value.sock.getpeercert.return_value={"notAfter":"Jan  2 06:43:34 2028 GMT"}
    details={}
    assert probe.service_ok(details) and "days_left" in details
    http.return_value.getresponse.return_value.status = 200
    assert not probe.service_ok()

with tempfile.TemporaryDirectory() as work:
    probe.STATE = Path(work) / "state"
    probe.ROOT = Path(work) / "instance"
    marker = probe.ROOT / "data/.archive-ro"
    marker.parent.mkdir(parents=True)
    marker.touch()
    snapshots = probe.ROOT / "snapshots"
    snapshots.mkdir()
    assert probe.backup_status(snapshots, 1000)["status"] == "unknown"
    seal = snapshots / "sample" / probe.SEAL
    seal.parent.mkdir()
    seal.write_text("0" * 64 + "\n")
    os.utime(seal, (100, 100))
    assert probe.backup_status(snapshots, 101)["seal_age_seconds"] == 1
    assert probe.backup_status(snapshots, 200000)["status"] == "stale"
    probe.STATE.mkdir()
    probe.save(probe.STATE / "drill.json", {"time": 100, "status": "passed"})
    assert probe.drill_status(101) == {"age_seconds": 1, "status": "passed"}
    with patch.object(probe, "smart", return_value="unknown"), \
         patch("os.path.ismount", return_value=False) as mounted, \
         patch.object(probe, "archive_ok", return_value=True) as archive, \
         patch("subprocess.run", return_value=Mock(returncode=1)) as run:
        result = probe.collect()
        assert not any(result[k]["ok"] for k in ("storage", "service", "archive"))
        archive.assert_not_called()
        mounted.return_value = True
        run.side_effect = [Mock(returncode=1), subprocess.TimeoutExpired("secret", 5)]
        assert not probe.collect()["archive"]["ok"]

    def tick(report):
        output = io.StringIO()
        with patch.object(probe, "bounded", return_value=report), contextlib.redirect_stdout(output):
            probe.monitor()
        return output.getvalue().splitlines()

    healthy = {key: {"ok": True} for key in ("system", "storage", "service", "archive")}
    healthy.update(smart={"system": "passed", "storage": "passed"},
                   backup={"status": "recent"}, recovery={"status": "passed"}, archive_drill={"status": "passed"})
    assert not tick(healthy)
    renew = dict(healthy, service={"ok": True, "days_left": 30})
    assert tick(renew) == ["ALERT tls renew"]
    assert not tick(renew)
    assert tick(dict(healthy, service={"ok": True, "days_left": 31})) == ["RECOVERED tls"]
    with patch.object(Path, "home", return_value=Path(work)):
        assert probe.recovery_status(101)["status"] == "disabled"
        timer = Path(work) / ".config/systemd/user/timers.target.wants/mycloud-gen2-recovery.timer"
        timer.parent.mkdir(parents=True)
        timer.symlink_to("fixture")
        assert probe.recovery_status(101)["status"] == "unknown"
        recovery = probe.STATE / "recovery.json"
        probe.save(recovery, dict(time=100, status="passed", last_success=100, restore_seconds=1))
        assert probe.recovery_status(101)["success_age_seconds"] == 1
        assert probe.recovery_status(1000000)["status"] == "stale"
        probe.save(recovery, dict(time=100, status="running"))
        assert probe.recovery_status(461)["status"] == "failed"
        assert tick(dict(healthy, recovery=probe.recovery_status(461))) == ["ALERT recovery failed"]
        assert not tick(dict(healthy, recovery=probe.recovery_status(101)))
        assert tick(healthy) == ["RECOVERED recovery"]
    failed = dict(healthy, archive={"ok": False}, service={"ok": False},
                  backup={"status": "stale"}, archive_drill={"status": "failed"},
                  smart={"system": "unknown", "storage": "failed"})
    events = tick(failed)
    assert len(events) == 6 and "ALERT archive failed" in events
    assert "UNKNOWN smart_system" in events and "ALERT backup stale" in events
    assert not tick(failed)
    with patch("subprocess.check_output", side_effect=subprocess.TimeoutExpired("secret", 30)):
        stalled = probe.bounded()
    assert tick(stalled) == ["ALERT probe failed"]
    assert not tick(stalled)
    assert tick(failed) == ["RECOVERED probe"]
    recovered = tick(healthy)
    assert len(recovered) == 6 and all(item.startswith("RECOVERED ") for item in recovered)
    assert not tick(healthy)
    status = probe.STATE / "status.json"
    assert status.stat().st_mode & 0o777 == 0o600
    assert json.loads(status.read_text())["issues"] == {}
    status.write_text('{"issues":{"secret": "secret"}}')
    assert not tick(healthy)
print("Capacity, SMART, mount loss, timeout, backup age, drill, deduplication and recovery OK")
