#!/usr/bin/env bash
# Only report counts and cache headers. Never output personal metadata.
set -euo pipefail
ssh -o BatchMode=yes mini-server 'cd /mnt/storage/disk1/my_cloud_gen2 && python3 -u -' <<'PY'
import sqlite3, time, json
from urllib.request import build_opener, ProxyHandler, Request
from urllib.parse import urlencode
from pathlib import Path
from base64 import b64encode
db=sqlite3.connect("file:data/meta.db?mode=ro",uri=True)
def stats():
    return db.execute("SELECT (SELECT count(*) FROM media_pending),count(*) FROM media").fetchone()
print("Pending / indexed:", stats())
headers={"Authorization":"Basic "+b64encode(b"admin:"+Path("data/initial-password").read_bytes().strip()).decode()}
client=build_opener(ProxyHandler({}))
def fetch(path):
    return client.open(Request("http://192.168.1.99:8788/api/"+path,headers=headers),timeout=30)
with fetch("photos?limit=100") as r:
    page=json.load(r)
    print("Gallery page:",len(page["items"]), "more:",page["more"])
    assert page["items"]
sample=db.execute("SELECT path FROM files JOIN media ON file=id WHERE owner=1 AND path LIKE 'archive/%' AND mime='image/jpeg' AND size BETWEEN 10000 AND 4000000 LIMIT 1").fetchone()
if sample:
    for attempt in range(2):
        with fetch("thumb?"+urlencode({"path":sample[0]})) as r:
            assert r.read(2)==b"\xff\xd8"
            print("Archive JPEG:",r.headers["x-thumbnail-cache"])
            if attempt: assert r.headers["x-thumbnail-cache"]=="hit"
for i in range(60):
    pending,indexed=stats()
    if not pending:break
    time.sleep(10)
    if i%3==2:print("Pending / indexed:",stats())
assert stats()[0]==0
print("Final pending / indexed:",stats())
with fetch("photos?limit=1") as r: assert not json.load(r)["pending"]
print("SQLite:",db.execute("pragma integrity_check").fetchone()[0])
PY
