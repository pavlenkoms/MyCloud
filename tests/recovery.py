"""Exercise recovery state transitions without Docker or systemd."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "deploy"))
import recovery

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    (root / ".deploy.lock").touch()
    (root / "current").mkdir()
    state = root / "health"
    path = state / "recovery.json"
    with patch.object(recovery.health, "STATE", state), patch.object(recovery.health, "ROOT", root), \
            patch.object(recovery, "drill", return_value=2) as guest:
        assert recovery.main() == 0
        passed = json.loads(path.read_text())
        assert passed["status"] == "passed" and passed["restore_seconds"] == 2
        assert passed["last_success"] == passed["time"] and path.stat().st_mode & 0o777 == 0o600
        for error in (subprocess.TimeoutExpired("guest", 210), RuntimeError("no marker"),
                      FileNotFoundError("missing image")):
            guest.side_effect = error
            assert recovery.main() == 1
            failed = json.loads(path.read_text())
            assert failed["status"] == "failed" and failed["last_success"] == passed["time"]
        guest.side_effect = None
        assert recovery.main() == 0
print("Timed success, failure, timeout, private state and recovery OK")
