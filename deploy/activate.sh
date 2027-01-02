#!/usr/bin/env bash
set -Eeuo pipefail
umask 077
cd "/mnt/storage/disk1/my_cloud_gen2"
service=mycloud-gen2.service
unit="$HOME/.config/systemd/user/$service"
url=https://mycloud.home.arpa:8788
ca=tls-m10/MyCloud-Gen2-LAN-CA.crt
# Validate the actual key, certificate, chain and LAN name before any restart.
python3 - <<'PYTLS'
import socket, ssl
from pathlib import Path
if socket.gethostbyname("mycloud.home.arpa") != "192.168.1.99":
    raise SystemExit("Unexpected MyCloud DNS address")
key = Path("tls-m10/server.key")
if key.is_symlink() or key.stat().st_mode & 0o077:
    raise SystemExit("Expected private TLS server key")
ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER).load_cert_chain("tls-m10/mycloud.home.arpa.crt", key)
PYTLS
openssl verify -x509_strict -check_ss_sig -purpose sslserver -verify_hostname mycloud.home.arpa -CAfile "$ca" tls-m10/mycloud.home.arpa.crt
release=$(mktemp -d "releases/$(date -u +%Y%m%dT%H%M%SZ).XXXXXXXX")
install -m 700 src/deploy/ffmpeg.sh "$release/ffmpeg.sh"
install -m 600 src/deploy/health.py src/deploy/mycloud-gen2-health.{service,timer} "$release/"
install -m 600 src/deploy/backup.py src/deploy/mycloud-gen2-backup.{service,timer} "$release/"
install -m 600 src/deploy/{recovery.py,recovery-guest.sh,mycloud-gen2-recovery.service,mycloud-gen2-recovery.timer} "$release/"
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
point=""
rollback() {
  trap - ERR
  if [[ -n "$previous" ]]; then
    if [[ -n "$point" ]]; then
      systemctl --user stop "$service"
      python3 src/deploy/schema6.py rollback "$point"
    fi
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
schema=""
if [[ -f data/meta.db ]]; then
  schema=$(python3 src/deploy/schema6.py version)
  [[ "$schema" == 5 || "$schema" == 6 || "$schema" == 7 ]] || { echo "Unexpected schema" >&2; exit 1; }
fi
trap rollback ERR
if [[ "$schema" == 5 || "$schema" == 6 ]]; then
  test -x "$previous/cloud-server"
  systemctl --user stop "$service"
  if ! point=$(python3 src/deploy/schema6.py prepare); then
    point=""
    rollback
  fi
  echo "Verified schema $schema rollback at $point"
fi
activate "$release"
for attempt in {1..20}; do
  if systemctl --user is-active --quiet "$service" &&
     curl --cacert "$ca" --noproxy '*' -fsS --max-time 3 "$url/" 2>/dev/null | grep -q 'MyCloud' &&
     [[ "$(curl --cacert "$ca" --noproxy '*' -s --max-time 3 -o /dev/null -w '%{http_code}' "$url/api/files")" == 401 ]]; then
    echo "$release ready at $url"
    exit 0
  fi
  sleep 1
done
false
