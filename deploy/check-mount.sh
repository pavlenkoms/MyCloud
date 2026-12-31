#!/usr/bin/env bash
set -eu
cd /mnt/storage/disk1/my_cloud_gen2
for i in {1..40}; do
  if findmnt -rn -M "$PWD/data/files/1/archive" -o FSTYPE,OPTIONS | grep -Eq '^fuse.bindfs ro,'; then
    exit 0
  fi
  sleep 0.1
done
echo 'Expected read-only bindfs at data/files/1/archive' >&2
exit 1
