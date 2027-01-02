#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
host=mini-server
export COPYFILE_DISABLE=1
tar --format ustar -cf - Cargo.toml Cargo.lock config.toml.example {core,indexer,media,server,storage}/{Cargo.toml,src} storage/tests web deploy client/folder_sync.py tests/{auth,security,schema6,changes,resume,camera-upload,folder-sync}.py |
 ssh -o BatchMode=yes -o ServerAliveInterval=20 -o ServerAliveCountMax=6 "$host" 'set -eu
 umask 077
 mountpoint -q /mnt/storage/disk1
 test "$(uname -m)" = x86_64
 test ! -L /mnt/storage/disk1/my_cloud_gen2
 mkdir -p "/mnt/storage/disk1/my_cloud_gen2"
 cd "/mnt/storage/disk1/my_cloud_gen2"
 exec 9>.deploy.lock
 flock -n 9
 stage=$(mktemp -d ./source.XXXXXXXX)
 tar -xf - -C "$stage"
 ln -s "$stage" .src-next
 mv -Tf .src-next src
 bash src/deploy/build.sh
 # Gate activation on isolated tests of the exact Linux binary.
 (
   cd "$stage"
   mkdir -p target/debug
   ln -s "$PWD/../cache/target/release/cloud-server" target/debug/cloud-server
   python3 -B tests/schema6.py
   python3 -B tests/changes.py
   python3 -B tests/resume.py
   SKIP_UI=1 python3 -B tests/camera-upload.py
   python3 -B tests/folder-sync.py
   SKIP_UI=1 python3 -B tests/security.py
 )
 previous=$(readlink current || true)
 bash src/deploy/activate.sh
 bash src/deploy/install-health.sh "$previous"'
