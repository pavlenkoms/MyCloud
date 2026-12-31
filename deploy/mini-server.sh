#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
host=mini-server
export COPYFILE_DISABLE=1
tar --format ustar -cf - Cargo.toml Cargo.lock config.toml.example {core,indexer,media,server,storage}/{Cargo.toml,src} storage/tests web deploy |
 ssh -o BatchMode=yes "$host" 'set -eu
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
 bash src/deploy/activate.sh'
