"""Loopback sync replay. No production data or accounts."""
from contextlib import contextmanager
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import urlencode

import auth
from auth import call, login, password


@contextmanager
def serve(root, *, crash=False, port=0):
    env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_DATA=str(root),CLOUD_LISTEN=f"127.0.0.1:{port}",CLOUD_PASSWORD=password)
    proc=subprocess.Popen([auth.binary],cwd=root.parent,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base="http://"+line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no test listener")
        admin = login("admin")
        yield (admin, proc) if crash else admin
    finally:
        if crash:
            proc.kill()
            assert proc.wait(timeout=15)==-signal.SIGKILL
        else:
            proc.send_signal(signal.SIGINT)
            assert proc.wait(timeout=15)==0


def page(user,cursor="",grant=0,limit=2,status=200):
    url="/api/changes?"+urlencode(dict(cursor=cursor,grant=grant,limit=limit))
    result=call(url,headers=user,expected=status)
    if status!=200:
        assert result["rescan"] and "items" not in result
    else:
        assert len(result["items"])<=min(limit,200)
        if grant:
            assert "private" not in str(result["items"])
    return result


def apply(tree,items):
    for item in items:
        if item.get("deleted"):
            assert set(item)=={"id","deleted"}
            tree.pop(item["id"],None)
        else:
            assert not item["path"].startswith("/")
            tree[item["id"]]=item


def drain(user,tree,cursor="",grant=0):
    for _ in range(100):
        result=page(user,cursor,grant)
        apply(tree,result["items"])
        cursor=result["cursor"]
        if not result["more"]:
            return cursor
    raise AssertionError("cursor did not advance")


def compare(user,tree,grant=0):
    def listing(path):
        url="/api/files?"+urlencode(dict(path=path,grant=grant))
        for item in call(url,headers=user)["items"]:
            yield item["path"],item["dir"],item["size"]
            if item["dir"]:
                yield from listing(item["path"])
    assert sorted(listing(""))==sorted((f["path"],f["dir"],f["size"]) for f in tree.values())


def find(tree,path):
    return next(f for f in tree.values() if f["path"]==path)


def run(root):
    tree={}
    shared={}
    with serve(root) as admin:
        call("/api/changes",expected=401)
        for name in ("alice","bob"):
            call("/api/users","POST",admin,dict(name=name,password=password),201)
        alice,bob=login("alice"),login("bob")
        initial=page(admin)
        assert initial["snapshot"] and not initial["items"]
        for folder in ("private","private/share","private/share/sub","private/share2"):
            call("/api/files?path="+folder,"POST",admin,expected=201)
        for path in ("private/share/sub/z","private/share/a","private/share2/hidden","outside"):
            call("/api/files?path="+path,"PUT",admin,b"one",201)
        call("/api/files?path=another","PUT",bob,b"unshared",201)
        assert not page(alice)["items"]
        member=dict(group="team",user="alice")
        call("/api/groups","POST",admin,member,204)
        grant=call("/api/grants?path=private/share","POST",admin,dict(group="team",rights=5))["id"]
        child=call("/api/grants?grant="+str(grant),"POST",alice,dict(user="bob",rights=1))["id"]
        single=call("/api/grants?path=outside","POST",admin,dict(user="alice",rights=1))["id"]
        result=page(alice,grant=single)
        assert len(result["items"])==1 and result["items"][0]["path"]==""
        assert result["items"][0]["name"]=="outside"
        first=page(admin,limit=1)
        assert first["snapshot"] and first["more"]
        apply(tree,first["items"])
        # Insert behind the keyset boundary during bootstrap.
        call("/api/files?path=aaa","PUT",admin,b"later",201)
        cursor=drain(admin,tree,first["cursor"])
        compare(admin,tree)
        scoped=drain(alice,shared,grant=grant)
        compare(alice,shared,grant)
        delegated=drain(bob,{},grant=child)
        assert sorted(f["path"] for f in shared.values())==["a","sub","sub/z"]
        page(alice,cursor,grant,status=409)
        page(bob,scoped,child,status=409)
        page(admin,scoped,status=409)
        page(admin,cursor[:-6]+"invalid",status=409)
        old=find(shared,"sub/z")
        call("/api/files/move?path=private/share/sub&to=private/share/moved","POST",admin,expected=201)
        call("/api/files?path=private/share/moved/z","PUT",admin,b"new version",204)
        call("/api/files/move?path=private/share/a&to=private/share2/other","POST",admin,expected=201)
        replay=page(alice,scoped,grant)
        assert replay["items"]==page(alice,scoped,grant)["items"]
        print("Keyset catch-up, owner and grant isolation, single-file scope and replay OK")

    with serve(root) as admin:
        alice,bob=login("alice"),login("bob")
        cursor=drain(admin,tree,cursor)
        scoped=drain(alice,shared,scoped,grant)
        compare(admin,tree)
        compare(alice,shared,grant)
        moved=find(shared,"moved/z")
        assert moved["id"]==old["id"] and moved["revision"]!=old["revision"]
        assert all(f["path"]!="a" for f in shared.values())
        call("/api/files?path=outside","DELETE",admin,expected=204)
        page(alice,result["cursor"],single,status=403)
        page(alice,scoped,grant,status=409)
        scoped=drain(alice,{},grant=grant)
        delegated=drain(bob,{},grant=child)
        call("/api/groups","DELETE",admin,member,204)
        page(alice,scoped,grant,status=403)
        page(bob,delegated,child,status=403)
        call("/api/groups","POST",admin,member,204)
        page(alice,scoped,grant,status=409)
        page(bob,delegated,child,status=409)
        scoped=drain(alice,{},grant=grant)
        delegated=drain(bob,{},grant=child)
        call("/api/files/move?path=private/share&to=private/newroot","POST",admin,expected=201)
        page(alice,scoped,grant,status=409)
        scoped=drain(alice,{},grant=grant)
        call("/api/grants?id="+str(grant),"DELETE",admin,expected=204)
        page(alice,scoped,grant,status=403)
        page(bob,delegated,child,status=403)
        replacement=call("/api/grants?path=private/newroot","POST",admin,dict(group="team",rights=5))["id"]
        page(alice,scoped,replacement,status=409)
        current=drain(alice,{},grant=replacement)
        same=call("/api/grants?path=private/newroot","POST",admin,dict(group="team",rights=5))["id"]
        page(alice,current,same,status=409)
        key=call("/api/files?view=trash",headers=admin)["items"][0]["trash"]
        call("/api/restore?id="+str(key),"POST",admin,expected=201)
        cursor=drain(admin,tree,cursor)
        compare(admin,tree)
        assert find(tree,"outside")
        print("Restart, stable ID, moved subtree, trash restore and cascade revocation OK")
        # A normal index scan must join the same journal as REST and DAV.
        (root/"files/1/external.txt").write_bytes(b"external")
        for _ in range(200):
            cursor=drain(admin,tree,cursor)
            if any(f["path"]=="external.txt" for f in tree.values()):break
            time.sleep(.05)
        assert find(tree,"external.txt")["size"]==8
        compare(admin,tree)
        with sqlite3.connect(root/"meta.db") as db:
            db.execute("UPDATE files SET path='rolled-back' WHERE path='outside'")
            db.rollback()
            assert not any(f.get("path")=="rolled-back" for f in page(admin,cursor)["items"])
            # Advance the synthetic sequence to exercise the real retention trigger.
            db.execute("UPDATE sqlite_sequence SET seq=262143 WHERE name='sync_log'")
            db.execute("INSERT INTO sync_log(owner,file) VALUES(1,1)")
            db.commit()
            assert db.execute("SELECT min(seq) FROM sync_log").fetchone()==(262144,)
        page(admin,cursor,status=409)
        fresh={}
        cursor=drain(admin,fresh)
        compare(admin,fresh)
        print("Indexer changes, rollback, expired history and full rescan OK")
    backup=root.parent/"backup"
    subprocess.run([auth.binary,"backup",backup],env=dict(os.environ,CLOUD_DATA=str(root)),check=True,capture_output=True)
    with serve(backup) as admin:
        page(admin,cursor,status=409)
        restored={}
        drain(admin,restored)
        compare(admin,restored)
        print("Restored database requires a new cursor OK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        run(Path(work)/"data")


def bounded_pages(root):
    with serve(root) as admin:
        call("/api/users","POST",admin,dict(name="alice",password=password),201)
        alice=login("alice")
        call("/api/files?path=shared","POST",admin,expected=201)
        grant=call("/api/grants?path=shared","POST",admin,dict(user="alice",rights=1))["id"]
        cursor=page(alice,grant=grant)["cursor"]
        owner=page(admin)["cursor"]
        # Repeat an out-of-scope journal event to force an empty grant page.
        with sqlite3.connect(root/"meta.db") as db:
            db.executemany("INSERT INTO sync_log(owner,file) SELECT owner,id FROM files WHERE path='shared'",
                           [()]*512)
        call("/api/files?path=shared/visible","PUT",admin,b"fixture",201)
        first=page(alice,cursor,grant)
        assert not first["items"] and first["more"]
        second=page(alice,first["cursor"],grant)
        assert [f["path"] for f in second["items"]]==["visible"]
        assert len(page(admin,owner,limit=500)["items"])==200
        print("512-row scan window, empty continuation and 200-item cap OK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        bounded_pages(Path(work)/"data")
