#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
tar --format ustar -cf - deploy/{recovery.py,recovery-guest.sh,health.py,mycloud-gen2-recovery.service,mycloud-gen2-recovery.timer} |
  ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && umask 077 && python3 -B -c "
import os, shutil, subprocess, sys, tempfile, tarfile
from pathlib import Path
base = Path.cwd()
with tempfile.TemporaryDirectory(dir=base) as tmp:
    os.chdir(tmp)
    with tarfile.open(fileobj=sys.stdin.buffer,mode=\"r|\") as src:
        src.extractall(filter=\"data\")
    subprocess.run([\"systemd-analyze\", \"--user\", \"verify\", \"deploy/mycloud-gen2-recovery.service\",
                    \"deploy/mycloud-gen2-recovery.timer\"], check=True)
    sys.path.insert(0, \"deploy\")
    import recovery
    shutil.copy(base / \"current/cloud-server\", \"deploy/cloud-server\")
    print(\"Ubuntu restore seconds\", recovery.drill(Path(tmp) / \"deploy\"))
"'
