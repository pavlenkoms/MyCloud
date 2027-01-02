"""Isolated browser/server restart test. --phone provides a manual USB-only fixture."""
import argparse
from getpass import getpass
import hashlib
import json
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile
from urllib.parse import urlsplit

import auth
from auth import call
from changes import serve
from metadata import photo


def prepare(owner, password, original):
    call("/api/users", "POST", owner, dict(name="mobile", password=password), 201)
    user = call("/api/login", "POST", auth.basic("mobile", password))
    call("/api/files?path=DCIM", "POST", user, expected=201)
    call("/api/files?path=fixture.jpg", "PUT", user, original, 201)
    call("/api/logout", "POST", user, expected=204)


def revoke(owner):
    session, = call("/api/sessions?id=2", headers=owner)["items"]
    call("/api/sessions", "DELETE", owner, dict(uid=2, session=session["id"]), 204)
    assert call("/api/sessions?id=2", headers=owner)["total"] == 0


def verify(root, password, original):
    user = call("/api/login", "POST", auth.basic("mobile", password))
    name = hashlib.sha256(original).hexdigest()+".jpg"
    folder = root/"files/2/DCIM"
    assert [p.name for p in folder.iterdir()] == [name]
    assert call("/api/content?path=DCIM/"+name, headers=user) == original
    info = call("/api/metadata?path=DCIM/"+name, headers=user)
    assert (info["captured_at"], info["offset"]) == ("2024-02-29T00:01:02", "+05:45")
    with sqlite3.connect(root/"meta.db") as db:
        assert db.execute("SELECT count(*) FROM file_versions").fetchone() == (0,)
        assert db.execute("SELECT count(*) FROM audit_log WHERE event='upload:complete'").fetchone() == (1,)
    print("One publication, zero versions, matching bytes, SHA-256 and capture date OK")


def automated(root, original):
    password = secrets.token_hex(16)
    source = root.parent/"fixture.jpg"
    source.write_bytes(original)
    port = 0
    for phase in ("chunk", "commit", "receipt"):
        with serve(root, crash=phase != "receipt", port=port) as server:
            if phase == "chunk":
                owner, _ = server
                prepare(owner, password, original)
                stale = call("/api/login", "POST", auth.basic("mobile", password))
                assert call("/api/content?path=fixture.jpg", headers=stale) == original
                revoke(owner)
                call("/api/session", headers=stale, expected=401)
                port = urlsplit(auth.base).port
            subprocess.run(["node", "tests/camera-restart.mjs", auth.base, root.parent, phase],
                           input=password, text=True, timeout=50, check=True)
            states = list((root/".resume-v1").glob("*/state"))
            assert len(states) == 1
            state = json.loads(states[0].read_text())
            assert state["done"] == (phase != "chunk")
            if phase == "chunk":
                assert state["offset"] == 1048576
                assert not list((root/"files/2/DCIM").iterdir())
            if phase == "receipt":
                verify(root, password, original)
    assert source.read_bytes() == original


def phone(root, original):
    # No ADB commands or access to the device from this process.
    password = getpass("Choose a disposable test password (16+ characters): ")
    if len(password) < 16:
        raise ValueError("Use a longer disposable password")
    with serve(root) as owner:
        prepare(owner, password, original)
        port = urlsplit(auth.base).port
        print(f"Test phone only: adb reverse --no-rebind tcp:{port} tcp:{port}")
        print(f"Chrome: {auth.base} · mobile · follow client/camera-device-test.md")
        input("Press Enter after queuing fixture.jpg with USB disconnected: ")
        assert not list((root/"files/2/DCIM").iterdir())
        revoke(owner)
        print("Phone session revoked. Reconnect USB and restore the reverse mapping.")
        input("Press Enter after rejection, reboot, sign-in, upload and duplicate import: ")
        verify(root, password, original)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--phone", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        (phone if args.phone else automated)(Path(work)/"data", photo()+bytes(1100000))
