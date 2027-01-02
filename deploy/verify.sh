#!/usr/bin/env bash
# Run from the development machine. Never print the bootstrap password.
set -euo pipefail
url=https://mycloud.home.arpa:8788
ssh -o BatchMode=yes mini-server 'bash -se' <<'REMOTE'
set -eu
base=/mnt/storage/disk1/my_cloud_gen2
cd "$base"
mountpoint -q /mnt/storage/disk1
systemctl --user is-enabled mycloud-gen2.service
systemctl --user is-active mycloud-gen2.service
pid=$(systemctl --user show mycloud-gen2.service -p MainPID --value)
test "$(readlink /proc/$pid/cwd)" = "$base"
test "$(readlink /proc/$pid/exe)" = "$(readlink -f current/cloud-server)"
test -f data/meta.db
systemctl --user is-active mycloud-gen2-archive.service
bash current/check-mount.sh
cmp current/health.py "$HOME/.local/lib/mycloud-gen2/health.py"
cmp current/backup.py "$HOME/.local/lib/mycloud-gen2/backup.py"
cmp current/recovery.py "$HOME/.local/lib/mycloud-gen2/recovery.py"
for suffix in service timer; do
  cmp "current/mycloud-gen2-recovery.$suffix" "$HOME/.config/systemd/user/mycloud-gen2-recovery.$suffix"
  cmp "current/mycloud-gen2-backup.$suffix" "$HOME/.config/systemd/user/mycloud-gen2-backup.$suffix"
done
python3 "$HOME/.local/lib/mycloud-gen2/backup.py" status
systemctl --user is-enabled mycloud-gen2-health.timer
systemctl --user is-active mycloud-gen2-health.timer
systemctl --user start mycloud-gen2-health.service
python3 current/health.py
python3 src/deploy/check-tls.py --ca tls-m10/MyCloud-Gen2-LAN-CA.crt
current/cloud-server check-archive data
findmnt -rn -M "$PWD/data/files/1/archive" -o TARGET,FSTYPE,OPTIONS
file current/cloud-server
ss -H -ltn 'sport = :8788'
if [[ -f data/initial-password ]]; then
 test "$(stat -c %a data/initial-password)" = 600
 python3 - <<'PY'
from base64 import b64encode
from pathlib import Path
from urllib.request import build_opener, ProxyHandler, Request, HTTPSHandler
import ssl
import json
secret = Path('data/initial-password').read_bytes().strip()
headers = dict(Authorization='Basic '+b64encode(b'admin:'+secret).decode())
context = ssl.create_default_context(cafile="tls-m10/MyCloud-Gen2-LAN-CA.crt")
context.hostname_checks_common_name = False
client = build_opener(ProxyHandler({}), HTTPSHandler(context=context))
base = 'https://mycloud.home.arpa:8788'
with client.open(Request(base+'/api/files', headers=headers),timeout=10) as r:
    assert isinstance(json.load(r)['items'],list)
with client.open(Request(base+'/remote.php/dav/files/admin/', headers={**headers, 'Depth':'0'}, method='PROPFIND'),timeout=10) as r:
    assert r.status==207
from urllib.error import HTTPError
with client.open(Request(base+'/api/files?path=archive',headers=headers),timeout=10) as r:
    page=json.load(r)
    assert page['readonly'] and page['items'] and all(i['readonly'] for i in page['items'])
dav=base+'/remote.php/dav/files/admin/archive/'
with client.open(Request(dav,headers={**headers,'Depth':'0'},method='PROPFIND'),timeout=10) as r:
    assert b'<oc:permissions>R</oc:permissions>' in r.read()
for url,method in [(base+'/api/files?path=archive','POST'),(dav,'MKCOL')]:
    try:
        client.open(Request(url,headers={**headers,'X-Cloud':'1'},method=method),timeout=10)
        raise AssertionError('write was allowed')
    except HTTPError as e:
        assert e.code==403
print('Authenticated REST and WebDAV OK, archive read-only, writes denied (403)')
PY
fi
REMOTE
curl --noproxy '*' -fsS --max-time 10 "$url/" | grep -q MyCloud
test "$(curl --noproxy '*' -sS --max-time 10 -o /dev/null -w '%{http_code}' "$url/api/files")" = 401
echo "LAN OK: $url"
