"""Authenticated backup editor on an isolated instance. No real timer changes."""
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile

import auth
from auth import call, login, password


with tempfile.TemporaryDirectory() as work:
    home = Path(work)
    config = home / ".config/mycloud-gen2/backup.json"
    helper = Path("deploy/backup.py").resolve()
    # Prevent any contact with the host's systemd manager, even on Linux.
    tools = home / "tools"
    tools.mkdir()
    stub = tools / "systemctl"
    stub.write_text("#!/bin/sh\nexit 1\n")
    stub.chmod(0o700)
    env = dict(os.environ, HOME=work, CLOUD_DATA=str(home / "data"), CLOUD_PASSWORD=password,
               CLOUD_LISTEN="127.0.0.1:0", CLOUD_BACKUP_HELPER=str(helper), PATH=str(tools))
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
        user = login("alice")
        route = "/api/backup-settings"
        call(route, expected=401)
        call(route, headers=user, expected=403)
        call(route, headers=auth.basic("admin"), expected=403)
        status = call("/api/backup-status", headers=admin)
        assert not status["configured"] and not status["enabled"] and status["preview"] is None
        cfg = call(route, headers=admin)
        assert not cfg.pop("timer_active") and not cfg["enabled"] and not config.exists()
        call(route, "PUT", user, cfg, 403)
        call(route, "PUT", dict(admin, **{"X-CSRF-Token": "bad"}), cfg, 403)
        for values in ({"max_attempts": 6}, {"enabled": True}, {"other": 1},
                       {"destination": "/absent/path"}, {"enabled": "true"}):
            call(route, "PUT", admin, {**cfg, **values}, 400)
        assert not config.exists()
        call(route, "PUT", admin, dict(cfg, utc="04:30"))
        call(route, "PUT", admin, dict(cfg, utc="01:00"), 409)
        assert json.loads(config.read_text())["utc"] == "04:30"
        if not os.getenv("SKIP_UI"):
            subprocess.run(["node", "tests/backup-ui.mjs", auth.base], check=True)
            saved = json.loads(config.read_text())
            assert not saved["enabled"] and saved["utc"] == "02:15"
            assert saved["reserve_bytes"] == 2 * 1024**3 and saved["outage_seconds"] == 180
        assert "backup:settings_changed" in (home / "data/audit.jsonl").read_text()
        print("Admin session, CSRF, validation, stale edits and private draft OK")
    finally:
        child.send_signal(signal.SIGINT)
        child.wait(timeout=10)
