"""M10 recovery and device tests. All accounts, certificates and DBs are temporary."""
import base64
import hashlib
import json
import os
from pathlib import Path
import signal
import sqlite3
import ssl
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from urllib.request import Request, urlopen
from urllib.error import HTTPError

import auth
from auth import basic, call, login, otp, password

@contextmanager
def serve(work, tls):
    env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_PASSWORD=password,CLOUD_LISTEN="127.0.0.1:0",CLOUD_DATA=str(work/"data"),CLOUD_CPU="4")
    if tls:
        env.update(CLOUD_TLS_CERT="cert.pem",CLOUD_TLS_KEY="key.pem")
    proc=subprocess.Popen([auth.binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base=("https://" if tls else "http://")+line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        yield
    finally:
        proc.send_signal(signal.SIGINT)
        assert proc.wait(timeout=12)==0

def raw(route, user, body, method="POST"):
    req=Request(auth.base+route,method=method,headers={"X-Cloud":"1",**user},data=json.dumps(body).encode())
    try:
        with auth.urlopen(req,timeout=15) as result:
            return result.status,result.headers
    except HTTPError as exc:
        return exc.code,exc.headers

def race(route,headers,body,expected):
    with ThreadPoolExecutor(2) as pool:
        statuses=list(pool.map(lambda _:raw(route,headers,body)[0],range(2)))
        assert sorted(statuses)==expected,statuses

def create(admin,user):
    call("/api/users","POST",admin,dict(name=user,password=password),201)
    return login(user)

def run(work):
    dbpath=work/"data/meta.db"
    proof=dict(current_password=password)
    new="changed-password-test"
    with serve(work,False):
        admin=login("admin")
        alice=create(admin,"alice")
        second=login("alice")
        create(admin,"browser")
        token=call("/api/tokens","POST",alice,dict(label="phone"))["token"]
        call("/api/recovery","POST",{**alice,"X-CSRF-Token":"wrong"},proof,403)
        call("/api/recovery","POST",alice,dict(current_password="wrong"),403)
        call("/api/devices","POST",alice,{**proof,"label":"phone"},403)
        def issue():
            return call("/api/recovery","POST",alice,proof)["codes"]
        stale=issue()
        codes=issue()
        assert len(set(codes))==10
        with sqlite3.connect(dbpath) as db:
            rows=db.execute("SELECT digest FROM recovery_codes").fetchall()
            assert {r[0] for r in rows}=={hashlib.sha256(c.encode()).digest() for c in codes}
            db.execute("UPDATE recovery_codes SET expires=0 WHERE digest=?",(hashlib.sha256(codes[0].encode()).digest(),))
        assert call("/api/recovery",headers=alice)["remaining"]==9
        reset=dict(user="alice",new_password=new,recovery=codes[1])
        generic=call("/api/reset","POST",{},dict(reset,user="absent"),403)
        for code in (stale[0],codes[0]):
            assert call("/api/reset","POST",{},dict(reset,recovery=code),403)==generic
        race("/api/reset",{},reset,[204,403])
        for h in (alice,second):
            call("/api/session",headers=h,expected=401)
        call("/remote.php/dav/files/alice/","PROPFIND",basic("alice",token),expected=401)
        fresh=call("/api/login","POST",basic("alice",new))
        assert call("/api/recovery",headers=fresh)["remaining"]==0
        assert all(v not in (work/"data/audit.jsonl").read_text() for v in codes+[token,password,new])
        print("Generic errors, CSRF, digest storage, expiry, regeneration, reset race, session and DAV revocation OK")
        if not os.getenv("SKIP_UI"):
            subprocess.run(["node","tests/security.mjs",auth.base],check=True,timeout=60)
        for _ in range(12):
            status,headers=raw("/api/reset",{},reset)
            if status==429:
                assert int(headers["Retry-After"])>0
                break
            assert status==403
        else:
            raise AssertionError("no throttling")
    subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-nodes","-subj","/CN=localhost",
                    "-addext","subjectAltName=IP:127.0.0.1","-days","1","-keyout","key.pem","-out","cert.pem"],
                   check=True,stderr=subprocess.PIPE,cwd=work)
    context=ssl.create_default_context(cafile=str(work/"cert.pem"))
    auth.urlopen=lambda req,**kw:urlopen(req,context=context,**kw)
    with serve(work,True):
        admin=login("admin")
        def enroll(name):
            h=create(admin,name)
            secret=call("/api/totp/setup","POST",h)["secret"]
            previous=otp(secret,-1)
            call("/api/totp/confirm","POST",h,dict(code=previous),204)
            return secret
        secret=enroll("replay")
        used=otp(secret)
        race("/api/login",{**basic("replay"),"X-TOTP":used},None,[200,401])
        secret=enroll("backup")
        h=login("backup",otp(secret))
        codes=call("/api/recovery","POST",h,dict(proof,code=otp(secret,1)))["codes"]
        race("/api/login",{**basic("backup"),"X-TOTP":codes[0]},None,[200,401])
        call("/api/reset","POST",{},dict(reset,user="backup",recovery=codes[1]),403)
        assert call("/api/recovery",headers=h)["remaining"]==9
        call("/api/totp","DELETE",h,dict(code=codes[2]),204)
        assert login("backup")
        print("Concurrent TOTP and recovery login, required reset factor, lost authenticator recovery OK")
    with serve(work,True):
        login("replay",used,401)
        admin=login("admin")
        for action in ("revoke","logout","expire","rotate","disable"):
            name="dev"+action
            secret=enroll(name)
            client=login(name,otp(secret))
            status,headers=raw("/api/devices",client,dict(proof,label="phone",code=otp(secret,1)))
            assert status==204,status
            cookie=headers["Set-Cookie"]
            assert all(x in cookie for x in ("Secure","HttpOnly","SameSite=Strict","Max-Age=2592000"))
            trust=cookie.split(";")[0]
            other=call("/api/login","POST",{**basic(name),"Cookie":trust})
            device,=call("/api/devices",headers=other)
            assert set(device)=={"label","id","expires"}
            assert not call("/api/devices",headers=admin)
            with sqlite3.connect(dbpath) as db:
                # Model the next valid time window without changing the host clock.
                db.execute("UPDATE otp_steps SET last_step=last_step-3 WHERE uid=(SELECT id FROM users WHERE name=?)",(name,))
                if action=="expire":
                    db.execute("UPDATE trusted_devices SET expires=0 WHERE id=?",(device["id"],))
            form=dict(proof,code=otp(secret))
            if action=="logout":
                call("/api/logout","POST",{**other,"Cookie":other["Cookie"]+"; "+trust},expected=204)
            elif action=="revoke":
                call("/api/devices?id="+str(device["id"]),"DELETE",client,form,204)
                call("/api/devices","POST",other,dict(proof,label="retry"),403)
            elif action=="rotate":
                call("/api/password","POST",client,dict(form,new_password=new),204)
            elif action=="disable":
                call("/api/totp","DELETE",client,dict(code=form["code"]),204)
            with sqlite3.connect(dbpath) as db:
                assert db.execute("SELECT count(*) FROM trusted_devices WHERE id=? AND expires>unixepoch()",(device["id"],)).fetchone()==(0,)
            if action!="disable":
                call("/api/login","POST",{**basic(name,new if action=="rotate" else password),"Cookie":trust},expected=401)
            assert trust.split("=")[1] not in (work/"data/audit.jsonl").read_text()
        print("Restart replay, trusted login, two clients, isolation, revocation, logout, expiry, password and 2FA changes OK")

with tempfile.TemporaryDirectory() as tmp:
    run(Path(tmp))
