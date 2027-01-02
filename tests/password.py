"""Password rotation on an isolated instance with generated bootstrap credentials."""
import os
import time
from pathlib import Path
import subprocess
import tempfile
import auth
from auth import call, login, basic, password, otp


def run(data):
    initial = data / "initial-password"
    original = initial.read_text().strip()
    admin = call("/api/login", "POST", basic("admin", original))
    for name in ("alice", "bob"):
        call("/api/users", "POST", admin, dict(name=name, password=password), 201)
    alice = login("alice")
    secret = call("/api/totp/setup", "POST", alice)["secret"]
    call("/api/totp/confirm", "POST", alice, dict(code=otp(secret,-1)), 204)
    first, second = [login("alice", otp(secret,offset)) for offset in (0,1)]
    def next_code():
        with auth.sqlite3.connect(data/"meta.db") as db:
            last = db.execute("SELECT last_step FROM otp_steps").fetchone()[0]
        while int(time.time())//30 < last:
            time.sleep(.25)
        return otp(secret,1)
    token = call("/api/tokens", "POST", first, dict(label="test"))["token"]
    new = "updated-fixture-only"
    body = dict(current_password=password, new_password=new, code=next_code())
    endpoint = "/api/password"
    call(endpoint, "POST", {**first, "X-CSRF-Token":"bad"}, body, 403)
    for change, status in [
        (dict(code=""), 403), (dict(current_password="wrong"), 403),
        (dict(new_password="short"), 400), (dict(new_password=password), 400),
        (dict(uid=1), 400),
    ]:
        call(endpoint, "POST", first, {**body, **change}, status)
    call(endpoint, "POST", first, body, 204)
    for session in (first, second):
        call("/api/session", headers=session, expected=401)
    assert call("/api/session", headers=admin)["admin"]
    login("alice", otp(secret), 401)
    call("/api/login", "POST", {**basic("alice", new), "X-TOTP":next_code()})
    dav = "/remote.php/dav/files/alice/"
    call(dav, "PROPFIND", {**basic("alice"), "X-TOTP":otp(secret)}, expected=401)
    call(dav, "PROPFIND", basic("alice", token), expected=207)
    assert initial.exists()
    call(endpoint, "POST", admin, dict(current_password=original, new_password=new), 204)
    assert not initial.exists()
    call("/api/login", "POST", basic("admin", new))
    audit = (data / "audit.jsonl").read_text()
    assert audit.count("account:password_changed") == 2
    assert all(value not in audit for value in (original, new, password, secret))
    print("Password, CSRF, TOTP, sessions, DAV, bootstrap and audit OK")
    if not os.getenv("SKIP_UI"):
        subprocess.run(["node", "tests/password.mjs", auth.base], check=True)


with tempfile.TemporaryDirectory() as work:
    data = Path(work) / "data"
    env = dict(os.environ, CLOUD_DATA=str(data), CLOUD_LISTEN="127.0.0.1:0")
    env.pop("CLOUD_PASSWORD", None)
    proc = subprocess.Popen([auth.binary], cwd=work, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        run(data)
    finally:
        proc.terminate()
        proc.wait(timeout=10)
