"""Resumable upload and crash-boundary fixtures. Only isolated loopback stores."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

import auth
from auth import call, login, password
from changes import serve, drain, compare, page

API = "/api/uploads"


def create(user, path, data, grant=0, status=200):
    spec = dict(size=len(data), sha256=sha256(data).hexdigest())
    r = call(f"{API}?path={path}&grant={grant}", "POST", user, spec, status)
    if status == 200:
        assert r["offset"] == 0 and not r["complete"]
        return r["upload"]


def headers(user, key):
    return {**user, "Upload-Id": key}


def chunk(user, key, off, data, status=200):
    return call(API, "PATCH", {**headers(user,key), "Upload-Offset":str(off)}, data, status)


def finish(user, key, status=200):
    return call(API+"/complete", "POST", headers(user,key), expected=status)


def run(root):
    base = root/".resume-v1"
    files = root/"files/1"
    tree = {}
    with serve(root) as admin:
        call(API,expected=401)
        call("/api/users","POST",admin,dict(name="alice",password=password),201)
        alice = login("alice")
        call("/api/files?path=f","PUT",admin,b"old",201)
        cursor = drain(admin,tree)
        key = create(admin,"f",b"abcdef")
        create(admin,"archive/x",b"a",status=403)
        call(API+"?path=x","POST",admin,dict(size=-1,sha256="0"*64),400)
        call(API+"?path=x","POST",admin,dict(size=1,sha256="bad"),400)
        call(API,headers=headers(alice,key),expected=403)
        chunk(alice,key,0,b"x",403)
        finish(alice,key,403)
        call(API,"DELETE",headers(alice,key),expected=403)
        chunk(admin,key,1,b"x",409)
        chunk(admin,key,0,b"",400)
        chunk(admin,key,0,b"x"*1048577,413)
        assert chunk(admin,key,0,b"abc")["offset"] == 3
        assert chunk(admin,key,0,b"abc")["offset"] == 3
        chunk(admin,key,0,b"abcx",409)
        chunk(admin,key,1,b"X",409)
        chunk(admin,key,3,b"defg",413)
        finish(admin,key,409)
        # Truncated HTTP body never reaches the writer.
        addr = urlsplit(auth.base)
        with socket.create_connection((addr.hostname,addr.port)) as sock:
            fields = {**headers(admin,key),"X-Cloud":"1","Upload-Offset":"3","Content-Length":"3"}
            sock.sendall(("PATCH /api/uploads HTTP/1.1\r\nHost: localhost\r\n"+
                          "".join(f"{k}: {v}\r\n" for k,v in fields.items())+"\r\nd").encode())
        assert (files/"f").read_bytes()==b"old"
        assert call(API,headers=headers(admin,key))["offset"]==3
        hidden=create(admin,"hidden",b"xy")
        chunk(admin,hidden,0,b"x")
        call("/api/content?path=hidden",headers=admin,expected=400)
        call("/remote.php/dav/files/admin/hidden",headers=auth.basic("admin"),expected=400)
        compare(admin,tree)
        assert not page(admin,cursor)["items"]
    snap=root.parent/"snap"
    subprocess.run([auth.binary,"backup",snap],env=dict(os.environ,CLOUD_DATA=str(root)),check=True,capture_output=True)
    assert not (snap/".resume-v1").exists()
    # Interrupted create, interrupted append and expiry.
    orphan=base/("0"*32)
    orphan.mkdir()
    d=base/key
    with (d/"data").open("ab") as out:
        out.write(b"unacknowledged")
    state=base/hidden/"state"
    state.write_text(json.dumps({**json.loads(state.read_text()),"updated":0}))
    with serve(root) as admin:
        assert not orphan.exists() and not state.exists()
        assert call(API,headers=headers(admin,key))["offset"]==3
        chunk(admin,key,3,b"def")
        assert (d/"data").read_bytes()==b"abcdef"
    # Stall SQLite after rename, then kill the isolated process mid-transaction.
    backup=root/"versions"/key.upper()
    with serve(root, crash=True) as (admin, proc):
        with sqlite3.connect(root/"meta.db") as db:
            db.execute("""CREATE TRIGGER pause_upload BEFORE UPDATE ON files WHEN NEW.path='f'
                BEGIN SELECT sum(x) FROM (WITH RECURSIVE n(x) AS
                (VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<100000000) SELECT x FROM n); END""")
        with ThreadPoolExecutor(1) as pool:
            request=pool.submit(finish,admin,key)
            deadline=time.monotonic()+10
            while (files/"f").read_bytes()!=b"abcdef":
                assert time.monotonic()<deadline and not request.done()
                time.sleep(.005)
            proc.kill()
            assert isinstance(request.exception(timeout=10),ConnectionError)
    assert (d/"pending").exists() and backup.read_bytes()==b"old"
    with sqlite3.connect(root/"meta.db") as db:
        db.execute("DROP TRIGGER pause_upload")
    refused=subprocess.run([auth.binary,"backup",root.parent/"unsafe"],env=dict(os.environ,CLOUD_DATA=str(root)),capture_output=True)
    assert refused.returncode and b"upload recovery" in refused.stderr
    with serve(root) as admin:
        assert (files/"f").read_bytes()==b"old" and not backup.exists()
        # Abort inside the real transaction after filesystem publication.
        with sqlite3.connect(root/"meta.db") as db:
            db.execute("CREATE TRIGGER reject_upload BEFORE UPDATE ON files WHEN NEW.path='f' BEGIN SELECT raise(ABORT,'fixture'); END")
        finish(admin,key,400)
        assert (files/"f").read_bytes()==b"old" and not backup.exists()
        with sqlite3.connect(root/"meta.db") as db:
            db.execute("DROP TRIGGER reject_upload")
        with ThreadPoolExecutor(2) as pool:
            result=list(pool.map(lambda _:finish(admin,key),range(2)))
        assert result[0]==result[1] and result[0]["complete"]
        assert backup.read_bytes()==b"old" and (files/"f").read_bytes()==b"abcdef"
        cursor=drain(admin,tree,cursor)
        compare(admin,tree)
        with sqlite3.connect(root/"meta.db") as db:
            row,=db.execute("SELECT id FROM audit_log WHERE event='upload:complete' AND path=?",(key,)).fetchall()
    # SQLite committed, response and state update lost.
    (d/"pending").write_text(str(row[0]))
    os.link(files/"f",d/"data")
    state=d/"state"
    state.write_text(json.dumps({**json.loads(state.read_text()),"done":False}))
    with serve(root) as admin:
        assert finish(admin,key)["complete"] and not (d/"data").exists()
        assert len(call("/api/versions?path=f",headers=admin))==1
        assert not page(admin,cursor)["items"]
        bad=create(admin,"digest",b"a")
        chunk(admin,bad,0,b"b")
        finish(admin,bad,422)
        assert not (files/"digest").exists()
        call(API,"DELETE",headers(admin,bad),expected=204)
        assert not (base/bad).exists()
        assert finish(admin,create(admin,"empty",b""))["complete"]
        call("/api/files?path=shared","POST",admin,expected=201)
        grant=call("/api/grants?path=shared","POST",admin,dict(user="alice",rights=3))["id"]
        alice=login("alice")
        shared=create(alice,"x",b"x",grant)
        chunk(alice,shared,0,b"x")
        finish(alice,shared)
        revoked=create(alice,"y",b"y",grant)
        chunk(alice,revoked,0,b"y")
        call("/api/grants?id="+str(grant),"DELETE",admin,expected=204)
        finish(alice,revoked,403)
        call(API,headers=headers(alice,revoked),expected=403)
        assert not (files/"shared/y").exists()
        stale=create(admin,"f",b"z")
        chunk(admin,stale,0,b"z")
        call("/api/files?path=f","PUT",admin,b"new",204)
        finish(admin,stale,409)
        assert (files/"f").read_bytes()==b"new"
        live=call("/api/quota",headers=admin)["live"]
        call("/api/quota","PUT",admin,dict(id=1,bytes=live+1),204)
        create(admin,"big",b"xx",status=507)
        keys=[create(admin,name,b"x") for name in ("left","right")]
        for k in keys:
            chunk(admin,k,0,b"x")
        def race(k):
            try:
                return auth.urlopen(auth.Request(auth.base+API+"/complete",method="POST",
                    headers={**headers(admin,k),"X-Cloud":"1"})).status
            except auth.HTTPError as e:
                return e.code
        with ThreadPoolExecutor(2) as pool:
            assert sorted(pool.map(race,keys))==[200,507]
        assert call("/api/quota",headers=admin)["live"]==live+1
        call("/api/quota","PUT",admin,dict(id=1,bytes=None),204)
        block=b"x"*1048576
        started=time.monotonic()
        large=create(admin,"large",block*8)
        for i in range(8):
            chunk(admin,large,i*len(block),block)
        finish(admin,large)
        print("8 MiB, 8 chunks including digest and commit, ms",round(1000*(time.monotonic()-started)))
        assert (files/"large").read_bytes()==block*8
        drain(admin,tree,cursor)
        compare(admin,tree)
    print("Upload interruption, recovery, retries, ACL, quota, versions and sync OK")


with tempfile.TemporaryDirectory() as work:
    root=Path(work)/"data"
    root.mkdir()
    (root/".archive-ro").touch()
    run(root)
