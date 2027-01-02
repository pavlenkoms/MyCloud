"""Simulate an unwritable index cursor in a disposable store."""
from pathlib import Path
import tempfile
import os
import signal
import subprocess
import auth
from auth import call, login, password

with tempfile.TemporaryDirectory() as work:
    data = Path(work)/"data"
    blocker = data/".index-next"
    blocker.mkdir(parents=True)
    env = dict(os.environ,CLOUD_DATA=str(data),CLOUD_LISTEN="127.0.0.1:0",CLOUD_PASSWORD=password)
    proc = subprocess.Popen([auth.binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        owner = login("admin")
        result = call("/api/operations",headers=owner)
        assert result["index"]["phase"] == "failed", result
        run = result["index"]["runs"]
        call("/api/index-retry","POST",{**owner,"X-CSRF-Token":"wrong"},dict(run=run),403)
        for _ in range(13):
            call("/api/users", headers=owner)
        page = call("/api/audit?limit=2",headers=owner)
        older = call("/api/audit?limit=2&since="+str(page["next"]),headers=owner)
        assert all(set(r)=={"created","id","event","actor"} for r in page["items"])
        assert older["items"][0]["id"] < page["next"]
        assert len(call("/api/operations",headers=owner)["samples"])<=120
        blocker.rmdir()
        subprocess.run(["node","tests/operations.mjs",auth.base],check=True)
        assert call("/api/operations",headers=owner)["index"]["phase"] == "idle"
        call("/api/users","POST",owner,dict(name="alice",password=password),201)
        user = login("alice")
        for path in ("operations","audit","backup-status"):
            call("/api/"+path, expected=401)
            call("/api/"+path,headers=user,expected=403)
        call("/api/index-retry","POST",user,dict(run=run),403)
        assert (data/"audit.jsonl").read_text().count("index:retry:queued")==1
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
