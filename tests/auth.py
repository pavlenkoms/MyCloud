"""Isolated test users. No live accounts or secrets."""
import base64
import hashlib
import hmac
import json
import os
from pathlib import Path
import signal
import sqlite3
import struct
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen
from urllib.error import HTTPError

binary = Path("target/debug/cloud-server").absolute()
password = "fake-test-password"


def otp(secret, offset=0):
    key = base64.b32decode(secret)
    counter = struct.pack(">Q", int(time.time()) // 30 + offset)
    digest = hmac.new(key, counter, hashlib.sha1).digest()
    n = digest[-1] & 15
    value = int.from_bytes(digest[n:n+4], 'big') & 0x7fffffff
    return f"{value % 1000000:06d}"


def basic(user, pwd=password):
    return {"Authorization": "Basic " + base64.b64encode(f"{user}:{pwd}".encode()).decode()}


def call(path, method="GET", headers=None, data=None, expected=200):
    args = {"X-Cloud":"1", **(headers or {})}
    if data is not None and not isinstance(data, bytes):
        data = json.dumps(data).encode()
    req = Request(base + path, method=method, headers=args, data=data)
    try:
        r = urlopen(req, timeout=15)
    except HTTPError as err:
        r = err
    with r:
        result = r.read()
        assert r.status == expected, (method, path, r.status, expected, result[:120])
        if r.status == 429:
            assert int(r.headers["Retry-After"]) > 0
        if r.headers.get_content_type() == "application/json":
            result = json.loads(result)
        if path == "/api/login" and expected == 200:
            return {"Cookie": r.headers["Set-Cookie"].split(";")[0], "X-CSRF-Token": result["csrf"]}
        return result


def login(name, code="", expected=200):
    return call("/api/login","POST",{**basic(name), "X-TOTP":code},expected=expected)


def run():
    admin = login("admin")
    dav = "/remote.php/dav/files/admin/"
    call("/api/files?path=private", "PUT", admin, b"admin-only", 201)
    call("/api/files?path=private", "DELETE", {**admin, "X-CSRF-Token":"wrong"}, expected=403)
    token = call("/api/tokens","POST",admin,{"label":"phone","days":1})
    dav_key = basic("admin",token["token"])
    assert b"private" in call(dav,"PROPFIND",dav_key,expected=207)
    assert call(dav+"private",headers=dav_key) == b"admin-only"
    call("/api/login","POST",dav_key,expected=401)
    listing = call("/api/tokens",headers=admin)
    assert len(listing)==1 and "token" not in listing[0]
    call("/api/tokens?id="+str(token["id"]),"DELETE",admin,expected=204)
    call(dav,"PROPFIND",dav_key,expected=401)
    print("WebDAV JWT issuance, scope and revocation OK")
    call("/api/users","POST",admin,{"name":"alice","password":password},201)
    alice = login("alice")
    call("/api/users","POST",alice,{"name":"forbidden","password":password},403)
    call("/api/metrics",headers=alice,expected=403)
    call(dav,"PROPFIND",alice,expected=403)
    assert not call("/api/files",headers=alice)["items"]
    call("/api/files?path=private","PUT",alice,b"alice-only",201)
    assert call("/api/content?path=private",headers=alice)==b"alice-only"
    assert call("/api/content?path=private",headers=admin)==b"admin-only"
    url = call("/api/share?path=private","POST",alice)["url"]
    assert call(url)==b"alice-only"
    for method, count in (("POST",1),("DELETE",0)):
        call("/api/groups",method,admin,{"group":"staff","user":"alice"},204)
        with sqlite3.connect(Path(data)/"meta.db") as db:
            assert db.execute("SELECT COUNT(*) FROM members").fetchone()[0]==count
    print("Roles, file isolation, group membership and CSRF OK")
    enrollment = call("/api/totp/setup","POST",alice)
    secret = enrollment["secret"]
    call("/api/totp/confirm","POST",alice,{"code":"invalid"},403)
    call("/api/totp/confirm","POST",alice,{"code":otp(secret,-1)},204)
    call("/api/session",headers=alice,expected=401)
    login("alice","invalid",401)
    login("alice","",401)
    fresh = login("alice",otp(secret))
    assert call("/api/session",headers=fresh)["totp"]
    call("/api/totp","DELETE",fresh,{"code":otp(secret,1)},204)
    assert login("alice")
    print("TOTP setup, rejected code, login and disable OK")
    for _ in range(10):
        try:
            urlopen(Request(base+"/api/login",headers={"X-Cloud":"1", **basic("unknown")},method="POST"))
        except HTTPError as e:
            if e.code==429:
                assert int(e.headers['Retry-After'])>0
                break
            assert e.code==401
    else:
        raise AssertionError("Expected rate limiting")
    print("Rate limit OK")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as work:
        data = os.path.join(work,"data")
        for ttl in (300,1):
            env = dict(os.environ,CLOUD_DATA=data,CLOUD_LISTEN="127.0.0.1:0",
                       CLOUD_PASSWORD=password,CLOUD_SESSION_SECONDS=str(ttl))
            proc = subprocess.Popen([binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
            try:
                for line in proc.stderr:
                    if "address=" in line:
                        base="http://"+line.strip().split("address=")[-1]
                        break
                else:
                    raise RuntimeError("no listener")
                if ttl==300:
                    run()
                else:
                    headers=login("admin")
                    time.sleep(1.2)
                    call("/api/session",headers=headers,expected=401)
                    print("Session expiry OK")
            finally:
                proc.send_signal(signal.SIGINT)
                proc.wait(timeout=10)
