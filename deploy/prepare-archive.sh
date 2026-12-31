#!/usr/bin/env bash
set -euo pipefail
cd /mnt/storage/disk1/my_cloud_gen2
mountpoint -q /mnt/storage/disk1
test -d ../archive && test ! -L ../archive || exit 1
test -x tools/usr/bin/bindfs
test -d data/files/1
for d in data data/files data/files/1 data/files/1/archive; do test ! -L "$d"; done
if [[ ! -e data/.archive-ro ]]; then
  # Never cover a local folder that happens to have the same name.
  test ! -e data/files/1/archive
  mkdir -m 700 data/files/1/archive
  touch data/.archive-ro
elif ! mountpoint -q data/files/1/archive; then
  mkdir -p data/files/1/archive
  test -z "$(ls -A data/files/1/archive)"
else
  bash src/deploy/check-mount.sh
fi
