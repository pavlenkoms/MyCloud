"""Run an isolated synthetic recovery. Never pass host data paths to Docker."""
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import time

import health


def drill(release):
    # Stream exactly two files. No persistent guest volumes, ports or host mounts.
    cmd = ["docker", "run", "--pull=never", "--rm", "-i", "--network=none",
           "--read-only", "--cap-drop=ALL", "--security-opt=no-new-privileges",
           "--memory=512m", "--cpus=1", "--pids-limit=96", "--user=1000:1000",
           "--tmpfs=/drill:rw,exec,nosuid,nodev,size=160m,mode=1777", "-w", "/drill",
           "ubuntu:24.04", "timeout", "180", "bash", "-ec",
           "tar xf - && exec bash recovery-guest.sh"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        try:
            with tarfile.open(fileobj=child.stdin, mode="w|") as files:
                for name in ("cloud-server", "recovery-guest.sh"):
                    path = release / name
                    if not path.is_file() or path.is_symlink():
                        raise ValueError("invalid release")
                    files.add(path, arcname=name, recursive=False)
            child.stdin.close()
            child.stdin = None
            output, _ = child.communicate(timeout=210)
        except BaseException:
            child.kill()
            raise
    match = re.search(rb"^RECOVERY_OK ([0-9]+)\n\Z", output, re.M)
    if child.returncode or not match:
        raise RuntimeError("guest failed")
    return int(match[1])


def main():
    os.umask(0o077)
    health.STATE.mkdir(parents=True, mode=0o700, exist_ok=True)
    path = health.STATE / "recovery.json"
    with (health.STATE / "recovery.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            last = json.loads(path.read_text()).get("last_success")
        except (OSError, ValueError, AttributeError):
            last = None
        record = dict(status="running", time=int(time.time()), last_success=last)
        health.save(path, record)
        try:
            with (health.ROOT / ".deploy.lock").open("r") as deployment:
                fcntl.flock(deployment, fcntl.LOCK_SH)
                release = (health.ROOT / "current").resolve(strict=True)
                seconds = drill(release)
            now = int(time.time())
            record.update(status="passed", time=now, last_success=now,
                          restore_seconds=seconds, release=release.name)
        except (OSError, ValueError, subprocess.SubprocessError, tarfile.TarError, RuntimeError):
            record.update(status="failed", time=int(time.time()))
        health.save(path, record)
        print("Synthetic Ubuntu recovery", record["status"], flush=True)
        return int(record["status"] != "passed")


if __name__ == "__main__":
    sys.exit(main())
