"""Rehearse the README quick start in a fresh source tree, reusing only build caches."""
import base64
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
from urllib.request import build_opener, ProxyHandler, Request

root = Path.cwd()
with tempfile.TemporaryDirectory() as work:
    clean = Path(work)
    for name in ("Cargo.toml", "Cargo.lock", "config.toml.example", "README.md"):
        shutil.copyfile(root/name, clean/name)
    for name in ("core", "storage", "media", "server", "indexer", "web"):
        shutil.copytree(root/name, clean/name, ignore=shutil.ignore_patterns("target"))
    env = {k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=str(root/"target"))
    proc = subprocess.Popen(["cargo", "run", "--locked", "-p", "cloud-server"],
                            env=env, cwd=clean, umask=0o077, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=127.0.0.1:8080" in line:
                break
            print(line.rstrip())
        else:
            raise RuntimeError("README quick start failed")
        secret = clean/"data/initial-password"
        assert secret.stat().st_mode & 0o777 == 0o600
        credentials = base64.b64encode(b"admin:"+secret.read_bytes().strip()).decode()
        client = build_opener(ProxyHandler({}))
        with client.open(Request("http://127.0.0.1:8080/api/files",
                                 headers={"Authorization":"Basic "+credentials}), timeout=10) as r:
            assert json.load(r)["items"] == []
        assert (clean/"data/meta.db").is_file()
        print("Fresh README install, initial login and empty local storage OK")
    finally:
        if proc.poll() is None:
            proc.send_signal(signal.SIGINT)
            assert proc.wait(timeout=10) == 0
