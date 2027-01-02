#!/usr/bin/env bash
# The temporary instance and destination are both under a fresh private directory.
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
tar --format ustar -cf - tests/scheduler.py deploy/{health.py,backup.py,mycloud-gen2-backup.service,mycloud-gen2-backup.timer} |
  ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && umask 077 && python3 -c "
import os, subprocess, sys, tempfile, tarfile
from pathlib import Path
base = Path.cwd()
binary = (base / \"current/cloud-server\").resolve(strict=True)
with tempfile.TemporaryDirectory(dir=base) as tmp:
    os.chdir(tmp)
    with tarfile.open(fileobj=sys.stdin.buffer,mode=\"r|\") as src:
        src.extractall(filter=\"data\")
    subprocess.run([\"systemd-analyze\", \"--user\", \"verify\", \"deploy/mycloud-gen2-backup.service\",
                    \"deploy/mycloud-gen2-backup.timer\"], check=True)
    print(binary, flush=True)
    subprocess.run([sys.executable, \"-B\", \"tests/scheduler.py\", binary],
                   env=dict(os.environ, TMPDIR=tmp, HOME=tmp),check=True)
"'
