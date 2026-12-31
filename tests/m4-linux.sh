#!/usr/bin/env bash
# Synthetic requests only. The child binds loopback and uses a fresh data dir.
set -euo pipefail
cd "$(dirname "$0")/.."
ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && umask 077 && python3 -u - current window pressure bandwidth index bench' < tests/m4.py
