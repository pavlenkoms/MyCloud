"""Opt-in wide directory test. All files and server state live in scratch space."""
import os
import json
from pathlib import Path
import resource
import signal
import subprocess
import tempfile
import time
from urllib.request import build_opener, ProxyHandler

binary = Path("target/debug/cloud-server").resolve()
with tempfile.TemporaryDirectory() as work:
    os.chdir(work)
    env = {k: v for k, v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_DATA="data", CLOUD_LISTEN="127.0.0.1:0")
    server = subprocess.Popen([binary], env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in server.stderr:
            if "address=" in line:
                url = "http://" + line.split("address=")[-1].strip()
                with build_opener(ProxyHandler({})).open(url, timeout=10) as response:
                    assert response.status == 200
                break
        else:
            raise RuntimeError("test server startup failed")
    finally:
        server.send_signal(signal.SIGINT)
        assert server.wait(timeout=10) == 0
    folder = Path("data/files/1/wide")
    folder.mkdir()
    for i in range(100_000):
        (folder / str(i)).touch()
    start = time.monotonic()
    audit = subprocess.run([binary, "check-consistency", "data"], env=env,
                           capture_output=True, text=True, timeout=180)
    assert audit.returncode == 2, audit.stderr
    report = json.loads(audit.stdout)
    assert report["counts"] == {"orphan": 100_001} and len(report["samples"]) == 100
    print("audit", round(time.monotonic() - start, 2), "seconds, child peak RSS (platform units)",
          resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss, flush=True)
    for action in ("backup", "verify-backup"):
        start = time.monotonic()
        subprocess.run([binary, action, "snapshot"], env=env, check=True)
        print(action, round(time.monotonic() - start, 2), "seconds", flush=True)
    assert sum(1 for _ in Path("snapshot/files/1/wide").iterdir()) == 100_000
    print("Child peak RSS (platform units)", resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
