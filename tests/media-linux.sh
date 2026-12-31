#!/usr/bin/env bash
# Run only synthetic fixtures with the currently deployed binary and its FFmpeg.
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
tar -cf - tests/auth.py tests/media.py | ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && python3 -c "
import os,tarfile,sys,tempfile,subprocess
from pathlib import Path
base=Path.cwd()
with tempfile.TemporaryDirectory(dir=base) as tmp:
    os.chdir(tmp)
    with tarfile.open(fileobj=sys.stdin.buffer,mode=\"r|\") as src:
        for entry in src:
            if entry.name in (\"tests/auth.py\",\"tests/media.py\") and entry.isfile():
                Path(entry.name.split(\"/\")[-1]).write_bytes(src.extractfile(entry).read())
    Path(\"target/debug\").mkdir(parents=True)
    Path(\"target/debug/cloud-server\").symlink_to(base/\"current/cloud-server\")
    Path(\"ffmpeg\").symlink_to(base/\"current/ffmpeg.sh\")
    env=dict(os.environ,PATH=tmp+os.pathsep+os.environ[\"PATH\"],SKIP_UI=\"1\",TMPDIR=tmp)
    subprocess.run([sys.executable,\"media.py\"],env=env,check=True)
"'
