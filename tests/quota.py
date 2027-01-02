"""Private temporary accounts. No production credentials or mounts."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import os
from pathlib import Path
import signal
import socket
import sqlite3
import subprocess
import tempfile
from urllib.error import HTTPError
import auth
from auth import call, login, password


@contextmanager
def server(data, interrupt=False):
    env = dict(os.environ, CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(data), CLOUD_PASSWORD=password)
    proc = subprocess.Popen([auth.binary], cwd=data.parent, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        yield login("admin")
    finally:
        if interrupt:
            proc.kill()
            assert proc.wait(timeout=10) == -signal.SIGKILL
        else:
            proc.send_signal(signal.SIGINT)
            assert proc.wait(timeout=10) == 0


def usage(headers):
    return call("/api/quota", headers=headers)


def limit(n, headers=None, status=204):
    call("/api/quota", "PUT", admin if headers is None else headers, dict(id=1, bytes=n), status)


def race(name):
    req = auth.Request(auth.base + files + name, method="PUT",
                       headers={"X-Cloud":"1", **admin}, data=b"12345")
    try:
        with auth.urlopen(req) as r:
            return r.status
    except HTTPError as e:
        return e.code


files = "/api/files?path="
with tempfile.TemporaryDirectory() as work:
    data = Path(work) / "data"
    with server(data, interrupt=True) as admin:
        call("/api/users", "POST", admin, dict(name="alice", password=password), 201)
        alice = login("alice")
        limit(0, {}, 401)
        limit(0, alice, 403)
        limit(0, {**admin, "X-CSRF-Token":"wrong"}, 403)
        limit(-1, admin, 400)
        call("/api/quota?id=1", headers=alice, expected=403)
        assert usage(admin)["limit"] is None
        call(files+"archive", "POST", admin, expected=201)
        call(files+"archive/original", "PUT", admin, b"outside", 201)
        (data/".archive-ro").touch()
        assert usage(admin)["live"] == 0
        limit(5)
        with socket.create_connection(("127.0.0.1", int(auth.base.split(":")[-1]))) as sock:
            headers = "".join(f"{k}: {v}\r\n" for k,v in admin.items())
            sock.sendall(f"PUT {files}abort HTTP/1.1\r\nHost: localhost\r\n{headers}X-Cloud: 1\r\nContent-Length: 5\r\n\r\nxx".encode())
        with ThreadPoolExecutor(2) as pool:
            codes = list(pool.map(race, ["a", "b"]))
        assert sorted(codes) == [201,507], codes
        name = "ab"[codes.index(201)]
        home = data/"files/1"
        assert sorted(p.name for p in home.iterdir()) == sorted(["archive", name])
        target = files+name
        call(target, "PUT", admin, b"123456", 507)
        assert (home/name).read_bytes() == b"12345"
        call(target, "PUT", admin, b"1", 204)
        call(target, "PUT", admin, b"12", 204)
        assert usage(admin) == dict(live=2,trash=0,versions=6,limit=5)
        copy = "/api/files/copy?path="+name+"&to=copy"
        call(copy, "POST", admin, expected=201)
        call(copy+"2", "POST", admin, expected=507)
        version = call("/api/versions?path="+name,headers=admin)[-1]["id"]
        call(f"/api/versions?path={name}&id={version}", "POST", admin, expected=507)
        call(files+"copy", "DELETE", admin, expected=204)
        key = call("/api/files?view=trash", headers=admin)["items"][0]["trash"]
        assert usage(admin)["trash"] == 2
        dav = "/remote.php/dav/files/admin/dav"
        call(dav,"PUT",auth.basic("admin"),b"1234",507)
        call(dav,"PUT",auth.basic("admin"),b"123",201)
        restore = "/api/restore?id="+str(key)
        call(restore,"POST",admin,expected=507)
        call(dav,"PUT",auth.basic("admin"),b"1",204)
        call(restore,"POST",admin,expected=201)
        call(files+"team","POST",admin,expected=201)
        grant = call("/api/grants?path=team","POST",admin,dict(user="alice",rights=3))["id"]
        shared = f"/api/files?grant={grant}&path=test"
        call(shared,"PUT",alice,b"x",507)
        multipart = b'--abc\r\nContent-Disposition: form-data; name="file"; filename="m"\r\n\r\nx\r\n--abc--\r\n'
        headers = {**admin, "Content-Type":"multipart/form-data; boundary=abc"}
        call("/api/files","POST",headers,multipart,507)
        limit(7)
        call(shared,"PUT",alice,b"x",204)
        call("/api/files","POST",headers,multipart,201)
        assert usage(alice)["live"] == 0
        assert usage(admin) == dict(live=7,trash=0,versions=9,limit=7)
        request = call("/api/share?path=team","POST",admin,dict(request=True,seconds=0,max_bytes=10,types=["txt"]))["url"]
        endpoint = request.replace("/request/","/s/")+"?path=public.txt"
        call(endpoint,"PUT",{},b"new",507)
        call("/api/files/copy?path=team&to=denied","POST",admin,expected=507)
        assert not (home/"denied").exists()
        assert not list((data/"tmp").iterdir())
    snap = Path(work)/"snapshot"
    for action in ("backup","verify-backup"):
        subprocess.run([auth.binary,action,snap],env=dict(os.environ,CLOUD_DATA=str(data)),cwd=work,check=True)
    assert (snap/"quota-1.json").read_text()=="7"
    assert not (snap/"files/1/archive").exists()
    with server(data) as admin:
        assert usage(admin) == dict(live=7,trash=0,versions=9,limit=7)
        call(files+"new","PUT",admin,b"1",507)
        limit(0)
        call(target,"PUT",admin,b"1",204)
        call(target,"PUT",admin,b"12",507)
        limit(None)
        call(files+"new","PUT",admin,b"1",201)
        assert usage(admin)["live"] == 7
        call(endpoint,"PUT",{},b"new",201)
        assert usage(admin)["live"] == 10
        call("/api/files/copy?path=team&to=allowed","POST",admin,expected=201)
        assert usage(admin)["live"] == 14
        call(files+"allowed","DELETE",admin,expected=204)
        assert usage(admin)["trash"] == 4 and usage(admin)["live"] == 10
        with sqlite3.connect(data/"meta.db") as db:
            assert db.execute("SELECT COUNT(*) FROM audit_log WHERE event='quota:changed' AND actor='admin'").fetchone()[0] == 4
    print("Quota race, abort, boundary, versions, DAV, multipart, sharing, trash, archive, restart and audit OK")
