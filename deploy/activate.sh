#!/usr/bin/env bash
set -euo pipefail
umask 077
cd "/mnt/storage/disk1/my_cloud_gen2"
service=mycloud-gen2.service
unit="$HOME/.config/systemd/user/$service"
url=http://192.168.1.99:8788
release=$(mktemp -d "releases/$(date -u +%Y%m%dT%H%M%SZ).XXXXXXXX")
install -m 700 src/deploy/ffmpeg.sh "$release/ffmpeg.sh"
install -m 700 cache/target/release/cloud-server "$release/cloud-server"
install -m 600 src/deploy/"$service" "$release/$service"
mkdir -p "$(dirname "$unit")"
previous=$(readlink current || true)
if [[ -z "$previous" ]]; then
  [[ ! -e "$unit" && ! -L "$unit" && -z "$(ss -H -ltn 'sport = :8788')" ]] || { echo 'Unit or port already in use' >&2; exit 1; }
else
  cmp "$unit" "$previous/$service" || { echo 'Local unit changes detected' >&2; exit 1; }
fi
archive=mycloud-gen2-archive.service
archive_unit="$HOME/.config/systemd/user/$archive"
if [[ -f "$archive_unit" ]]; then
  cmp "$archive_unit" "$previous/$archive"
fi
install -m 600 src/deploy/"$archive" src/deploy/check-mount.sh "$release/"
bash src/deploy/prepare-archive.sh
activate() {
  ln -s "$1" .current-next
  mv -Tf .current-next current
  install -m 600 "$1/$service" "$unit"
  if [[ -f "$1/$archive" ]]; then
    install -m 600 "$1/$archive" "$archive_unit"
  fi
  systemctl --user daemon-reload
  systemctl --user enable "$service"
  systemctl --user restart "$service"
}
rollback() {
  trap - ERR
  if [[ -n "$previous" ]]; then
    echo 'Rolling back binary and unit' >&2
    if [[ ! -f "$previous/$archive" ]]; then
      systemctl --user stop "$archive"
      mv "$archive_unit" "$release/failed-archive.unit"
    fi
    activate "$previous"
  else
    systemctl --user disable --now "$service" || true
  fi
  exit 1
}
trap rollback ERR
activate "$release"
for attempt in {1..20}; do
  if systemctl --user is-active --quiet "$service" &&
     curl --noproxy '*' -fsS --max-time 3 "$url/" 2>/dev/null | grep -q 'MyCloud' &&
     [[ "$(curl --noproxy '*' -s --max-time 3 -o /dev/null -w '%{http_code}' "$url/api/files")" == 401 ]]; then
    echo "$release ready at $url"
    exit 0
  fi
  sleep 1
done
false
