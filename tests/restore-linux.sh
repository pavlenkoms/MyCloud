#!/usr/bin/env bash
# Synthetic macOS snapshot -> new Ubuntu amd64 container. No live data or network in the guest.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --offline --locked
export COPYFILE_DISABLE=1
python3 - <<'PY' | ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && docker run --rm -i --network none --read-only --cap-drop ALL --security-opt=no-new-privileges --user 1000:1000 --tmpfs /restore:rw,mode=1777,size=64m -v "$PWD/current/cloud-server:/bin/cloud-server:ro" -w /restore ubuntu:24.04 bash -ec "tar xf -; exec bash verify.sh"'
import base64, json, os, pathlib, signal, subprocess, sys, tarfile, tempfile
from urllib.request import Request, urlopen
binary=pathlib.Path('target/debug/cloud-server').absolute()
with tempfile.TemporaryDirectory() as work:
    os.chdir(work)
    env=dict(os.environ,CLOUD_LISTEN='127.0.0.1:0',CLOUD_PASSWORD='restore-fixture-only',CLOUD_DATA='data')
    child=subprocess.Popen([binary],env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in child.stderr:
            if 'address=' in line:
                url='http://'+line.split('address=')[-1].strip()
                break
        auth=base64.b64encode(b'admin:restore-fixture-only').decode()
        def request(path,method,payload=None):
            with urlopen(Request(url+path,method=method,data=payload,headers={'Authorization':'Basic '+auth,'X-Cloud':'1'})) as r:
                return r.read()
        for v in [b'original',b'after-restore']:
            request('/api/files?path=probe.txt','PUT',v)
        request('/api/files?path=probe.txt','PATCH',b'{"tags":["verified"],"favorite":true}')
        request('/api/files?path=trash.txt','PUT',b'deleted')
        request('/api/files?path=trash.txt','DELETE')
    finally:
        child.send_signal(signal.SIGINT)
        assert child.wait(timeout=10)==0
    subprocess.run([binary,'backup','snapshot'],check=True,env=env)
    pathlib.Path('verify.sh').write_text(r"""set -eu
export CLOUD_DATA=/restore/snapshot
cloud-server verify-backup "$CLOUD_DATA"
cloud-server &
pid=$!
trap 'kill -INT "$pid"; wait "$pid"' EXIT
sleep 1
request(){
 exec 3<>/dev/tcp/127.0.0.1/8080
 printf 'GET %s HTTP/1.1\r\nHost: localhost\r\nAuthorization: Basic %s\r\nConnection: close\r\n\r\n' "$1" 'AUTH' >&3
 result=$(cat <&3)
 exec 3>&-
 [[ "$result" == HTTP/1.1\ 200* && "$result" == *"$2"* ]]
}
request '/api/content?path=probe.txt' 'after-restore'
request '/api/files?view=favorites&tag=verified' 'probe.txt'
request '/api/versions?path=probe.txt' 'created'
request '/api/files?view=trash' 'trash.txt'
grep -q 'files:node:deleted' snapshot/audit.jsonl
echo 'Clean Ubuntu restore OK: login, content, tag, favorite, version, trash and audit'
""".replace("'AUTH'",repr(auth)))
    with tarfile.open(fileobj=sys.stdout.buffer,mode='w|') as t:
        t.add('snapshot')
        t.add('verify.sh')
PY
