#!/usr/bin/env bash
# Run only synthetic loopback fixtures, using the deployed binary.
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
tar --format ustar -cf - tests/consistency.py tests/auth.py |
  ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && umask 077 && python3 -c "
import os, subprocess, sys, tarfile, tempfile
from pathlib import Path
base = Path.cwd()
binary = (base / \"current/cloud-server\").resolve(strict=True)
with tempfile.TemporaryDirectory(dir=base) as tmp:
    os.chdir(tmp)
    with tarfile.open(fileobj=sys.stdin.buffer, mode=\"r|\") as src:
        for entry in src:
            if entry.name in (\"tests/consistency.py\", \"tests/auth.py\") and entry.isfile():
                Path(entry.name.split(\"/\")[-1]).write_bytes(src.extractfile(entry).read())
    print(binary, flush=True)
    subprocess.run([sys.executable, \"consistency.py\", binary], env=dict(os.environ, TMPDIR=tmp), check=True)
"'
