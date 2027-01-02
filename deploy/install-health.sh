#!/usr/bin/env bash
# Keep the timer and its probe available even when disk1 is offline.
set -euo pipefail
umask 077
cd /mnt/storage/disk1/my_cloud_gen2
lib="$HOME/.local/lib/mycloud-gen2"
units="$HOME/.config/systemd/user"
mkdir -p "$lib" "$units"
# Backup units are installed only. Never enable, start or configure them here.
files=(recovery.py mycloud-gen2-recovery.service mycloud-gen2-recovery.timer
       health.py mycloud-gen2-health.service mycloud-gen2-health.timer
       backup.py mycloud-gen2-backup.service mycloud-gen2-backup.timer)
destinations=("$lib/recovery.py" "$units/mycloud-gen2-recovery.service" "$units/mycloud-gen2-recovery.timer"
              "$lib/health.py" "$units/mycloud-gen2-health.service" "$units/mycloud-gen2-health.timer"
              "$lib/backup.py" "$units/mycloud-gen2-backup.service" "$units/mycloud-gen2-backup.timer")
for i in "${!files[@]}"; do
  dest=${destinations[i]}
  if [[ -L "$dest" ]] || { [[ -e "$dest" ]] && ! cmp -s "$dest" "current/${files[i]}" &&
     ! cmp -s "$dest" "${1:-/dev/null}/${files[i]}"; }; then
    echo "Local deployment changes detected in ${files[i]}" >&2
    exit 1
  fi
done
for i in "${!files[@]}"; do
  dest=${destinations[i]}
  staged=$(mktemp "$dest.XXXXXXXX")
  install -m 600 "current/${files[i]}" "$staged"
  mv -Tf "$staged" "$dest"
done
systemctl --user daemon-reload
systemctl --user enable --now mycloud-gen2-health.timer
systemctl --user start mycloud-gen2-health.service
