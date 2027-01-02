#!/usr/bin/env bash
# Synthetic loopback service only, never point tests at the live data directory.
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
tar -cf - tests/tls.py tests/smoke.py | ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && umask 077 && python3 -c "
import os,tarfile,sys,tempfile,subprocess
from pathlib import Path
base=Path.cwd()
with tempfile.TemporaryDirectory(dir=base) as tmp:
    os.chdir(tmp)
    with tarfile.open(fileobj=sys.stdin.buffer,mode=\"r|\") as src:
        for entry in src:
            if entry.name in (\"tests/tls.py\",\"tests/smoke.py\") and entry.isfile():
                Path(entry.name.split(\"/\")[-1]).write_bytes(src.extractfile(entry).read())
    Path(\"target/debug\").mkdir(parents=True)
    Path(\"target/debug/cloud-server\").symlink_to(base/\"current/cloud-server\")
    env=dict(os.environ,TMPDIR=tmp)
    for test in (\"tls.py\",\"smoke.py\"):
        subprocess.run([sys.executable,test],env=env,check=True)
"'
ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && umask 077 && python3 -u - current bench' < tests/m4.py
