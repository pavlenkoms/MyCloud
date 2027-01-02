"""Camera-specific owner, revocation and mobile browser fixtures. Loopback only."""
import hashlib
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

import auth
from auth import call, login, password
from changes import serve


def finish(user, key, status=200):
    return call("/api/uploads/complete", "POST", {**user, "Upload-Id":key}, expected=status)


with tempfile.TemporaryDirectory() as work:
    root = Path(work) / "data"
    root.mkdir()
    (root/".archive-ro").touch()
    with serve(root) as admin:
        uid = call("/api/session", headers=admin)["camera_uid"]
        assert uid == "1"
        call("/api/users", "POST", admin, dict(name="alice", password=password), 201)
        alice = login("alice")
        spec = dict(camera_uid=uid, revision="absent", size=3, sha256=hashlib.sha256(b"abc").hexdigest())
        url = "/api/uploads?path=probe.jpg"
        token = call("/api/tokens", "POST", admin, dict(label="camera-test"))
        dav = auth.basic("admin", token["token"])
        call(url, "POST", dav, spec, 401)
        call("/api/tokens?id="+str(token["id"]), "DELETE", admin, expected=204)
        call(url, "POST", dav, spec, 401)
        call(url, "POST", auth.basic("admin"), spec, 403)
        call(url, "POST", alice, spec, 403)
        call(url, "POST", admin, dict(spec, revision=None), 403)
        call(url+"&grant=1", "POST", admin, spec, 403)
        call("/api/uploads?path=archive/probe.jpg", "POST", admin, spec, 403)
        key = call(url, "POST", admin, spec)["upload"]
        call("/api/uploads", "PATCH", {**admin, "Upload-Id":key, "Upload-Offset":"0"}, b"abc")
        call("/api/logout", "POST", admin, expected=204)
        finish(admin, key, 401)
        finish(alice, key, 403)
        admin = login("admin")
        call("/api/quota", "PUT", admin, dict(id=1, bytes=2), 204)
        finish(admin, key, 507)
        call("/api/quota", "PUT", admin, dict(id=1, bytes=None), 204)
        assert finish(admin, key)["complete"]
        call(url, "POST", admin, spec, 412)
        content = "/api/content?path=probe.jpg"
        call(content, headers={**alice, "X-Camera-Uid":uid}, expected=403)
        call(content, headers={**admin, "X-Camera-Uid":uid, "X-CSRF-Token":"wrong"}, expected=403)
        assert call(content, headers={**admin, "X-Camera-Uid":uid}) == b"abc"
        print("Camera session, DAV scope, revocation, owner, archive, quota retry and create-only OK")
        if not os.getenv("SKIP_UI"):
            from metadata import photo
            call("/api/files?path=DCIM", "POST", admin, expected=201)
            originals = [photo()+bytes(1100000), photo("2021:05:06 11:22:33")]
            for i, data in enumerate(originals):
                dest = Path(work)/str(i)/"IMG.jpg"
                dest.parent.mkdir()
                dest.write_bytes(data)
            subprocess.run(["node", "tests/camera-upload.mjs", auth.base, work],
                           input=password, text=True, check=True, timeout=100)
            assert len(list((root/"files/1/DCIM").iterdir())) == 2
            for i, data in enumerate(originals):
                assert (Path(work)/str(i)/"IMG.jpg").read_bytes() == data
                path = "DCIM/"+hashlib.sha256(data).hexdigest()+".jpg"
                assert call("/api/content?path="+path, headers=admin) == data
                info = call("/api/metadata?path="+path, headers=admin)
                assert info["captured_at"] == ["2024-02-29T00:01:02","2021-05-06T11:22:33"][i]
                assert info["offset"] == "+05:45"
            with sqlite3.connect(root/"meta.db") as db:
                assert db.execute("SELECT count(*) FROM file_versions").fetchone() == (0,)
            print("Originals, SHA-256, EXIF dates, UTC offsets and zero versions OK")
