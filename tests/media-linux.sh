#!/usr/bin/env bash
# Run only synthetic fixtures with the currently deployed binary and its FFmpeg.
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
tar -cf - tests/playback.py tests/duplicates.py tests/metadata.py tests/camera.py tests/grid.heic server/src/testsrc.heic tests/auth.py tests/media.py tests/preview-resources.py | ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && python3 -c "
import os,tarfile,sys,tempfile,subprocess
from pathlib import Path
base=Path.cwd()
with tempfile.TemporaryDirectory(dir=base) as tmp:
    os.chdir(tmp)
    with tarfile.open(fileobj=sys.stdin.buffer,mode=\"r|\") as src:
        for entry in src:
            if entry.name in (\"tests/grid.heic\",\"server/src/testsrc.heic\") and entry.isfile():
                dest=Path(entry.name)
                dest.parent.mkdir(parents=True,exist_ok=True)
                dest.write_bytes(src.extractfile(entry).read())
            if entry.name in (\"tests/playback.py\",\"tests/duplicates.py\",\"tests/metadata.py\",\"tests/camera.py\",\"tests/auth.py\",\"tests/media.py\",\"tests/preview-resources.py\") and entry.isfile():
                Path(entry.name.split(\"/\")[-1]).write_bytes(src.extractfile(entry).read())
    Path(\"target/debug\").mkdir(parents=True)
    Path(\"target/debug/cloud-server\").symlink_to(base/\"current/cloud-server\")
    Path(\"ffmpeg\").symlink_to(base/\"current/ffmpeg.sh\")
    env=dict(os.environ,PATH=tmp+os.pathsep+os.environ[\"PATH\"],SKIP_UI=\"1\",TMPDIR=tmp)
    subprocess.run([sys.executable,\"playback.py\"],env=env,check=True)
    subprocess.run([sys.executable,\"duplicates.py\"],env=env,check=True)
    subprocess.run([sys.executable,\"metadata.py\"],env=env,check=True)
    subprocess.run([sys.executable,\"camera.py\"],env=env,check=True)
    subprocess.run([sys.executable,\"preview-resources.py\"],env=env,check=True)
    subprocess.run([sys.executable,\"media.py\"],env=env,check=True)
"'
