"""Isolated admin boundary tests. Role changes only in a temporary SQLite fixture."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from urllib.error import HTTPError
from pathlib import Path
import signal
import sqlite3
import subprocess
import tempfile

import auth
from auth import call, login, password


def denied(headers, status):
    for route in ("users", "groups", "metrics", "backup-settings", "members?id=1", "sessions?id=1"):
        call("/api/" + route, headers=headers, expected=status)
    call("/api/users", "POST", headers, {"name": "blocked", "password": password}, status)
    call("/api/groups", "DELETE", headers, {"group": "staff", "user": "alice"}, status)
    call("/api/backup-settings", "PUT", headers, {}, status)
    call("/api/users", "PATCH", headers, dict(id=2, admin=True), status)
    call("/api/sessions", "DELETE", headers, {}, status)


def role(headers, uid, admin, expected=204):
    call("/api/users", "PATCH", headers, dict(id=uid, admin=admin), expected)


def test_sessions(owner):
    alice = login("alice")
    token = call("/api/tokens", "POST", alice, {"label": "tablet"})["token"]
    url = "/api/sessions?id=2"
    before = call(url, headers=owner)
    extra = login("alice")
    result = call(url, headers=owner)
    assert result["total"] == before["total"] + 1 and result["dav_tokens"] == 1
    assert all(set(s) == {"id", "created", "expires", "current"} for s in result["items"])
    assert call(url + "&limit=1", headers=owner)["next"] == 1
    session, = [s for s in result["items"] if s not in before["items"]]
    payload = dict(uid=2, session=session["id"])
    serialized = json.dumps(result)
    for secret in (token, extra["Cookie"].split("=")[1], extra["X-CSRF-Token"]):
        assert secret not in serialized
    call("/api/sessions", "DELETE", {**owner, "X-CSRF-Token":"wrong"}, payload, 403)
    call("/api/sessions", "DELETE", owner, dict(payload, uid=1), 404)
    call("/api/session", headers=extra)
    call("/api/sessions", "DELETE", owner, payload, 204)
    call("/api/sessions", "DELETE", owner, payload, 404)
    call("/api/session", headers=extra, expected=401)
    assert call("/api/session", headers=alice)["user"] == "alice"
    call("/remote.php/dav/files/alice/", "PROPFIND", auth.basic("alice", token), expected=207)
    assert call(url, headers=owner) == before
    other_admin = login("admin")
    own, = [s for s in call("/api/sessions?id=1", headers=other_admin)["items"] if s["current"]]
    call("/api/sessions", "DELETE", other_admin, dict(uid=1, session=own["id"]), 204)
    call("/api/session", headers=other_admin, expected=401)
    assert call("/api/session", headers=owner)["admin"]
    print("Single-session revoke, own logout, ownership, CSRF, other session and DAV credential OK")


def race(owner, db):
    role(owner, 3, True)
    manager = login("manager")
    def demote(args):
        uid, headers = args
        req = auth.Request(auth.base + "/api/users", method="PATCH", headers={"X-Cloud":"1", **headers},
                           data=json.dumps(dict(id=uid, admin=False)).encode())
        try:
            with auth.urlopen(req, timeout=10) as response:
                return response.status
        except HTTPError as e:
            return e.code
    with ThreadPoolExecutor(2) as pool:
        assert sorted(pool.map(demote, [(1, owner), (3, manager)])) == [204, 409]
    assert db.execute("SELECT COUNT(*) FROM users WHERE role='admin'").fetchone()[0] == 1
    print("Concurrent self-demotion kept one administrator")


with tempfile.TemporaryDirectory() as work:
    data = Path(work) / "data"
    env = dict(os.environ, CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(data), CLOUD_PASSWORD=password)
    proc = subprocess.Popen([auth.binary], cwd=work, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        admin = login("admin")
        for name in ("alice", "manager"):
            call("/api/users", "POST", admin, dict(name=name, password=password), 201)
        call("/api/groups", "POST", admin, dict(user="alice", group="staff"), 204)
        db = sqlite3.connect(data / "meta.db")
        role(admin, 1, False, 409)
        role({**admin, "X-CSRF-Token":"wrong"}, 3, True, 403)
        standard = login("manager")
        role(admin, 3, True)
        assert not call("/api/session", headers=standard)["admin"]
        call("/api/users", headers=standard, expected=403)
        with db:
            db.executemany("INSERT INTO users(name,hash) VALUES(?, 'fixture')",
                           [(f"person{i}",) for i in range(10)])
        manager = login("manager")
        assert call("/api/session", headers=manager)["admin"]
        first = call("/api/users?limit=2", headers=manager)
        assert [x["name"] for x in first["items"]] == ["admin", "alice"]
        assert all(set(x) == {"id", "name", "admin"} for x in first["items"])
        second = call("/api/users?since=" + str(first["next"]), headers=manager)
        assert second["next"] is None and len(second["items"]) == 11
        assert second["items"][0]["admin"]
        assert call("/api/groups", headers=admin)["items"] == [dict(id=1, name="staff")]
        membership = dict(user="manager", group="staff")
        call("/api/groups", "POST", admin, membership, 204)
        members = call("/api/members?id=1&limit=1", headers=admin)
        assert members["items"][0]["name"] == "alice" and members["next"] == 2
        more = call("/api/members?id=1&since=2", headers=admin)
        assert more["items"] == [dict(name="manager", id=3, admin=True)] and more["next"] is None
        call("/api/groups", "DELETE", admin, membership, 204)
        for query in ("limit=101", "since=-1"):
            call("/api/users?" + query, headers=admin, expected=400)
        call("/api/users", headers=auth.basic("admin"), expected=403)
        call("/api/groups", "DELETE", {**admin, "X-CSRF-Token": "bad"},
             dict(user="alice", group="staff"), 403)
        denied({}, 401)
        denied(login("alice"), 403)
        role(admin, 3, False)
        denied(manager, 403)
        assert not call("/api/session", headers=manager)["admin"]
        role(admin, 3, True)
        call("/api/users", headers=manager, expected=403)
        test_sessions(admin)
        subprocess.run(["node", "tests/admin.mjs", auth.base], check=True)
        race(admin, db)
        assert db.execute("SELECT count(*) FROM members").fetchone()[0] == 1
        assert db.execute("SELECT count(*) FROM users").fetchone()[0] == 13
        assert not (data / "files/14").exists()
        events = set(db.execute("SELECT actor,event FROM audit_log"))
        assert ("manager", "admin:users:create:denied") in events
        assert ("admin", "admin:groups:remove:denied") in events
        assert ("admin", "admin:users:list:failed") in events
        assert ("admin", "admin:groups:list:ok") in events
        for event in ("user:promoted", "user:demoted", "session:revoked"):
            assert ("admin", event) in events
        assert password not in (data / "audit.jsonl").read_text()
        db.close()
        print("HTTP roles, cursor bounds, CSRF, audit outcomes and unchanged account state OK")
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
