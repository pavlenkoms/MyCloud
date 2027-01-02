#!/usr/bin/env bash
# Sequential temporary servers using the current release and its FFmpeg.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-all}" in
  all) scenarios="regression rss-soak" ;;
  regression|rss-soak) scenarios=$1 ;;
  *) echo "Usage: bash tests/m8-bulk-linux.sh [all|regression|rss-soak]" >&2; exit 2 ;;
esac
ssh -o BatchMode=yes mini-server 'set -eu
cd /mnt/storage/disk1/my_cloud_gen2
umask 077
pid=$(systemctl --user show mycloud-gen2.service -p MainPID --value)
test "$(readlink /proc/$pid/exe)" = "$(readlink -f current/cloud-server)"
bash current/check-mount.sh
date -u
sha256sum current/cloud-server
python3 -u - current' "$scenarios" < tests/m4.py
