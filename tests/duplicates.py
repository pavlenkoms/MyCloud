"""Loopback only. No production files or account access."""
import hashlib
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

import auth
from auth import call, login, password

api="/api/duplicates"


def wait(check, timeout=18):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        value=check()
        if value:
            return value
        time.sleep(.04)
    raise AssertionError("timed out")


def report(user):
    def done():
        data=call(api,headers=user)
        return data if data["state"]!="running" else None
    data=wait(done)
    assert data["state"]=="done",data
    return data


def scan(user):
    call(api,"POST",user,expected=202)
    return report(user)


def names(data):
    return sorted(sorted(f["name"] for f in group) for group in data["groups"])


def run(root):
    admin=login("admin")
    home=root/"files/1"

    def put(path,data,user=admin):
        call("/api/files?path="+path,"PUT",user,data,201)

    def folder(path):
        call("/api/files?path="+path,"POST",admin,expected=201)

    def digest():
        return {p.relative_to(home):(p.stat().st_ino,p.stat().st_mtime_ns,hashlib.sha256(p.read_bytes()).digest())
                for p in home.rglob("*") if p.is_file()}

    call(api,expected=401)
    call(api,"POST",{"Cookie":admin["Cookie"]},expected=403)
    assert call(api,headers=admin)=={"state":"idle"}
    for user in ["alice","bob"]:
        call("/api/users","POST",admin,{"name":user,"password":password},201)
    alice,bob=login("alice"),login("bob")
    payload=b"same content"
    folder("private")
    folder("private/photos")
    folder("archive")
    put("private/photos/copy.txt",payload)
    put("archive/source.txt",payload)
    put("different.txt",b"same contenX")
    put("unique.bin",b"Z"*32768)
    put("empty1",b"")
    put("empty2",b"")
    put("deleted.txt",payload)
    call("/api/files?path=deleted.txt","DELETE",admin,expected=204)
    put("mine.txt",payload,alice)
    put("hidden.txt",payload,bob)
    (root/".archive-ro").touch()
    before=digest()
    checked=lambda:call("/api/metrics",headers=admin)["index"]["read_kib"]
    initial=checked()
    result=scan(admin)
    assert names(result)==[["copy.txt","source.txt"],["empty1","empty2"]],result
    assert not result["incomplete"] and "digest" not in str(result) and "hidden" not in str(result)
    assert checked()-initial==3 # three nonempty candidates, no read of unique.bin
    assert digest()==before
    assert scan(bob)["groups"]==[] and scan(alice)["groups"]==[]
    print("Identical bytes, size prefilter, same-size differences, empty files, trash and owner isolation OK")
    member={"user":"alice","group":"readers"}
    call("/api/groups","POST",admin,member,204)
    key=call("/api/grants?path=private/photos","POST",admin,{"group":"readers","rights":1})["id"]
    shared=scan(alice)
    assert names(shared)==[["copy.txt","mine.txt"]] and "private" not in str(shared),shared
    item=next(f for f in shared["groups"][0] if f["grant"])
    assert item["grant"]==key and item["path"]=="copy.txt"
    assert call(f"/api/content?grant={key}&path=copy.txt",headers=alice)==payload
    call("/api/groups","DELETE",admin,member,204)
    assert report(alice)["groups"]==[]
    grant=call("/api/grants?path=private/photos/copy.txt","POST",admin,{"user":"alice","rights":1})["id"]
    call("/api/groups","POST",admin,member,204)
    assert names(scan(alice))==[["copy.txt","mine.txt"]]
    call("/api/groups","DELETE",admin,member,204)
    direct=scan(alice)
    assert names(direct)==[["copy.txt","mine.txt"]] and "private" not in str(direct)
    item=next(f for f in direct["groups"][0] if f["grant"])
    assert item["grant"]==grant and item["path"]==""
    call(f"/api/grants?id={grant}","DELETE",admin,expected=204)
    assert report(alice)["groups"]==[]
    assert report(bob)["groups"]==[]
    call(api,"DELETE",alice,expected=204)
    assert call(api,headers=alice)=={"state":"idle"}
    assert report(admin)==result
    print("Overlapping grants counted once, relative names, removed membership and revoked file OK")
    if not os.getenv("SKIP_UI"):
        subprocess.run(["node","tests/duplicates.mjs",auth.base,password],timeout=45,check=True)
    assert digest()==before
    # Change bytes without changing the indexed inode, size or mtime.
    original=home/"private/photos/copy.txt"
    old=original.stat()
    original.write_bytes(b"same contenX")
    os.utime(original,ns=(old.st_atime_ns,old.st_mtime_ns))
    stale=report(admin)
    assert names(stale)==[["empty1","empty2"]] and stale["incomplete"],stale
    # The digest reads at 1 MiB/s. Replace the first file after one block.
    large=b"q"*(1024*1024)
    put("in-flight.bin",large)
    put("reference.bin",large)
    initial=checked()
    call(api,"POST",admin,expected=202)
    wait(lambda:checked()>initial)
    assert call(api,headers=admin)["state"]=="running"
    call(api,"POST",admin,expected=409)
    changed=home/"in-flight.bin"
    swap=root/"replacement"
    swap.write_bytes(b"x"*len(large))
    os.replace(swap,changed)
    stale=report(admin)
    assert stale["incomplete"] and "reference.bin" not in str(stale),stale
    assert (home/"archive/source.txt").read_bytes()==payload
    call(api,"POST",admin,expected=202)
    call(api,"DELETE",admin,expected=204)
    assert call(api,headers=admin)=={"state":"idle"}
    assert changed.read_bytes()==b"x"*len(large)
    print("Read-only archive fixture, changed identity, streaming replacement, conflict and cancellation OK")
    # Exercise bounded result pages and a group spanning two chunks.
    for i in range(11):
        for suffix in ("left","right"):
            put(f"pair{i}-{suffix}",bytes([i])*100,bob)
    for i in range(52):
        put(f"many{i}",b"repeated",bob)
    page=scan(bob)
    assert len(page["groups"])==10 and page["next"]==10
    last=call(api+"?offset=10",headers=bob)
    assert last["next"] is None
    groups=page["groups"]+last["groups"]
    assert len(groups)==13 and all(2<=len(g)<=50 for g in groups)
    assert len({f["path"] for g in groups for f in g})==74
    print("Pagination and bounded large groups OK")
    # Only Alice has a grant. Revocation must stop a multi-second shared read.
    put("long.txt",b"M"*(3*1024**2))
    put("local.txt",b"M"*(3*1024**2),alice)
    token=call("/api/grants?path=long.txt","POST",admin,{"user":"alice","rights":1})["id"]
    initial=checked()
    call(api,"POST",alice,expected=202)
    wait(lambda:checked()>initial)
    call(f"/api/grants?id={token}","DELETE",admin,expected=204)
    data=report(alice)
    assert data["incomplete"] and data["groups"]==[],data
    assert checked()-initial < 6*1024
    print("Revocation during a shared read stopped hashing before EOF")


with tempfile.TemporaryDirectory() as work:
    root=Path(work)/"data"
    env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_DATA=str(root),CLOUD_LISTEN="127.0.0.1:0",CLOUD_PASSWORD=password,
               CLOUD_INDEX_READ_KIB="1024",CLOUD_DEBOUNCE_SECONDS="60")
    proc=subprocess.Popen([auth.binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base="http://"+line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        run(root)
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=12)
