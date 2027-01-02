"""Two independent client trees, only synthetic local files and loopback."""
import tempfile
from pathlib import Path
import sys
from urllib.error import HTTPError
from urllib.parse import urlsplit

import auth
from changes import serve
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"client"))
from folder_sync import Client, reconcile


def expect_stale(action):
    try:
        action()
    except HTTPError as error:
        assert error.code==412, error
    else:
        raise AssertionError("stale revision accepted")


with tempfile.TemporaryDirectory() as work:
    home=Path(work)
    a,b=home/"a",home/"b"
    a.mkdir()
    b.mkdir()
    with serve(home/"data") as admin:
        auth.call("/api/files?path=sync","POST",admin,expected=201)
        one,two=[Client(auth.base,"admin",auth.password) for _ in range(2)]
        def sync(root,policy="trash"):
            reconcile(one if root==a else two,root,"sync",home/("state-"+root.name),policy)
        (a/"nested").mkdir()
        (a/"nested/test").write_bytes(b"initial")
        (a/"gone").write_bytes(b"deleted")
        (a/"rename").write_bytes(b"original")
        (a/"mixed").write_bytes(b"initial")
        sync(a)
        sync(b)
        stale=one.revision("sync/nested/test")
        for root,edit in [(a,b"first"),(b,b"second")]:
            (root/"nested/test").write_bytes(edit)
            (root/"gone").unlink()
            (root/"rename").rename(root/("renamed-"+root.name))
            (root/("renamed-"+root.name)).write_bytes(edit)
        (a/"mixed").unlink()
        (b/"mixed").write_bytes(b"surviving")
        sync(a)
        expect_stale(lambda:two.call("sync/file","DELETE",headers={"X-Cloud-Revision":stale},path="sync/nested/test"))
        expect_stale(lambda:two.call("uploads","POST",dict(size=0,sha256="0"*64,revision=stale),path="sync/nested/test"))
        sync(b)
        sync(a)
        sync(b)
        def content(root):
            return {p.relative_to(root):p.read_bytes() for p in root.rglob("*") if p.is_file()}
        agreed=content(a)
        assert agreed==content(b)==content(home/"data/files/1/sync")
        assert sorted(agreed.values())==[b"first",b"first",b"second",b"second",b"surviving"]
        assert not (a/"gone").exists()
        versions=one.call("versions",path="sync/nested/test")
        assert len(versions)==1
        for root in [a,b,a,b]:
            sync(root)
            assert content(root)==agreed
        assert one.call("versions",path="sync/nested/test")==versions
        (a/"mixed").unlink()
        sync(a,"keep")
        assert (a/"mixed").read_bytes()==b"surviving"
        outside=home/"outside"
        outside.mkdir()
        (outside/"private").write_bytes(b"secret fixture")
        (a/"link").symlink_to(outside,target_is_directory=True)
        (a/"mixed").unlink()
        (a/"mixed").symlink_to(outside/"private")
        sync(a)
        assert content(home/"data/files/1/sync")==agreed
        assert (outside/"private").read_bytes()==b"secret fixture"
        (b/"renamed-a").unlink()
        sync(b)
        sync(a)
        assert not (a/"renamed-a").exists()
        assert any(p.read_bytes()==b"first" for p in (home/"state-a").glob("saved-*"))
        print("Two offline clients, conflicts, conditional writes, deletes, symlinks and convergence OK")
        # Lose the client process after the remote commit, before saving baseline.
        (b/"mixed").write_bytes(b"interrupted")
        def stop_after_commit(*args):
            raise InterruptedError()
        two.revision=stop_after_commit
        try:
            sync(b)
        except InterruptedError:
            pass
        else:
            raise AssertionError("fault not reached")
        history=one.call("versions",path="sync/mixed")
        assert len(history)==1
        port=urlsplit(auth.base).port
    with serve(home/"data",port=port) as admin:
        one,two=[Client(auth.base,"admin",auth.password) for _ in range(2)]
        sync(b)
        assert two.call("versions",path="sync/mixed")==history
        assert (b/"mixed").read_bytes()==b"interrupted"
        # Baseline must never bind to a different root with the same name.
        one.call("files/move","POST",path="sync",to="moved")
        one.call("files","POST",path="sync")
        try:
            sync(b)
        except RuntimeError as error:
            assert "папка" in str(error)
        else:
            raise AssertionError("root substitution accepted")
        print("Lost completion, client/server restart and root replacement OK")
