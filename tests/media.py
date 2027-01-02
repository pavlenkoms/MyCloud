"""Synthetic EXIF, media ACL, cache, FFmpeg and browser checks."""
import os, tempfile, subprocess, signal, time, struct
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import Request, urlopen
import sqlite3
import auth
from auth import call, login, password

def gps(jpeg):
    pack=struct.pack
    def tag(key,kind,n,val):
        return pack("<HHII",key,kind,n,val)
    def table(*entries):
        return pack("<H",len(entries))+b"".join(entries)+bytes(4)
    tiff=b"II*\0"+pack("<I",8)
    tiff+=table(tag(0x8769,4,1,38),tag(0x8825,4,1,56))
    tiff+=table(tag(0x9003,2,20,110))
    tiff+=table(tag(1,2,2,78),tag(2,5,3,130),tag(3,2,2,69),tag(4,5,3,154))
    tiff+=b"2025:04:17 12:45:00\0"
    tiff+=b"".join(pack("<II",n,1) for n in (48,51,0,2,21,0))
    data=b"Exif\0\0"+tiff
    return jpeg[:2]+b"\xff\xe1"+pack(">H",len(data)+2)+data+jpeg[2:]

def run():
    owner=login("admin")
    call("/api/users","POST",owner,{"name":"alice","password":password},201)
    alice=login("alice")
    def photos(params="",who=owner):
        return call("/api/photos?"+params,headers=who)["items"]
    for name in ["pic.jpg","clip.mp4"]:
        target=Path(work)/name
        opts=["-frames:v","1"] if name.endswith("jpg") else ["-t","2","-pix_fmt","yuv420p","-c:v","libx264"]
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","color=c=red:s=64x48",*opts,str(target)],check=True)
        data=target.read_bytes()
        call("/api/files?path="+name,"PUT",owner,gps(data) if name.endswith("jpg") else data,201)
    for _ in range(100):
        if len(photos())==2: break
        time.sleep(.1)
    assert len(photos())==2,photos()
    assert len(photos("limit=1&offset=1"))==1
    assert len(photos("date=2025-04-17&q=paris&gps=true"))==1,photos()
    assert not photos("date=2025-04-18")
    capture="/api/capture?path=pic.jpg"
    expected_time={"captured_at":"2025-04-17T12:45:00"}
    assert call(capture,headers=owner)==expected_time
    thumb="/api/thumb?path=pic.jpg"
    for state in ("miss","hit"):
        with urlopen(Request(auth.base+thumb,headers=owner)) as r:
            assert r.headers["x-thumbnail-cache"]==state and r.read().startswith(b"\xff\xd8")
    assert not photos("",alice)
    grant=call("/api/grants?path=pic.jpg","POST",owner,{"user":"alice","rights":1})["id"]
    shared="/api/thumb?grant="+str(grant)
    shared_capture="/api/capture?grant="+str(grant)
    assert call(shared_capture,headers=alice)==expected_time
    assert photos("",alice)[0]["grant"]==grant
    assert "sharing" not in photos("",alice)[0]
    assert next(item for item in photos("",owner) if item["name"]=="pic.jpg")["sharing"]=={"user":True}
    assert call(shared,headers=alice).startswith(b"\xff\xd8")
    call("/api/grants?id="+str(grant),"DELETE",owner,expected=204)
    assert not photos("",alice)
    call(shared,headers=alice,expected=403)
    call(shared_capture,headers=alice,expected=403)
    print("EXIF, search, pagination, thumbnail cache, grant and revocation OK")
    # A cold poster and a warm image in one response. A competing writer
    # must not delay either frame, and the warm frame must arrive first.
    import json
    def read_frame(r):
        index,status,length=struct.unpack(">BHI",r.read(7))
        data=r.read(length)
        assert len(data)==length
        return index,status,data
    with sqlite3.connect(Path(work)/"data/meta.db",timeout=10) as db:
        def wait_for_flush():
            for _ in range(350):
                if call("/api/metrics",headers=owner)["thumb_queue"]==0:
                    return
                time.sleep(.02)
            raise AssertionError("cache queue did not drain")
        for order in (["clip.mp4","pic.jpg"],["pic.jpg","clip.mp4"]):
            # An unrelated index write can block the writer. Drain outside
            # the lock and start each order with an independently cold poster.
            wait_for_flush()
            db.execute("UPDATE media SET thumb=NULL WHERE mime='video/mp4'")
            db.commit()
            db.execute("BEGIN IMMEDIATE")
            start=time.monotonic()
            payload=json.dumps([{"path":path} for path in order]).encode()
            with urlopen(Request(auth.base+"/api/thumbs",data=payload,headers={**owner,"X-Cloud":"1"}),timeout=4) as r:
                first_frame=read_frame(r)[:2]
                assert first_frame==(order.index("pic.jpg"),200),(order,first_frame,call("/api/metrics",headers=owner)["thumb_queue"])
                first=time.monotonic()-start
                index,status,poster=read_frame(r)
                assert (index,status)==(order.index("clip.mp4"),200) and poster.startswith(b"\xff\xd8")
                assert time.monotonic()-start>first+.3
            # Check delivery while the SQLite writer is still excluded.
            assert db.execute("SELECT thumb IS NULL FROM media WHERE mime='video/mp4'").fetchone()==(1,)
            # Give the background writer time to attempt flushing the first miss.
            time.sleep(.1)
            assert call("/api/thumb?path=clip.mp4",headers=owner)==poster
            db.rollback()
    call("/api/thumbs","POST",owner,5*[{"path":"pic.jpg"}],400)
    denied=call("/api/thumbs","POST",alice,[{"path":"","grant":grant}])
    assert struct.unpack(">BHI",denied)==(0,403,0)
    print("Streamed preview before video and before SQLite unlock, bounded batch, revoked access OK")
    assert call("/api/thumb?path=clip.mp4",headers=owner).startswith(b"\xff\xd8")
    convert="/api/transcode?path=clip.mp4"
    free=lambda:call("/api/metrics",headers=owner)["free_video"]
    with ThreadPoolExecutor(1) as pool:
        future=pool.submit(call,convert,headers=owner)
        for _ in range(80):
            if free()==0: break
            time.sleep(.01)
        assert free()==0
        call(convert,headers=owner,expected=503)
        assert future.result()[4:8]==b"ftyp" and free()==1
    print("FFmpeg poster, MP4 and worker limit OK")
    if not os.getenv("SKIP_UI"):
        folder=Path(work)/"data/files/1/pages"
        folder.mkdir()
        for i in range(905):
            (folder/f"doc{i:04}.txt").touch()
        for _ in range(150):
            page=call("/api/files?path=pages&limit=1",headers=owner)
            if page["total"]==905:break
            time.sleep(.1)
        assert page["total"]==905
        assert call("/api/files?path=pages&offset=1000",headers=owner)["total"]==905
        assert call("/api/photos?offset=100",headers=owner)["total"]==2
        assert call("/api/photos?limit=1",headers=owner)["total"]==2
        subprocess.run(["node","tests/media.mjs",auth.base,password],check=True)
    call("/api/files?path=pic.jpg","PUT",owner,(Path(work)/"pic.jpg").read_bytes(),204)
    for _ in range(100):
        if len(photos())==2 and not photos("gps=true"): break
        time.sleep(.1)
    assert len(photos())==2 and not photos("q=Paris")
    with urlopen(Request(auth.base+thumb,headers=owner)) as r:
        assert r.headers["x-thumbnail-cache"]=="miss"
    assert call(capture,headers=owner)=={"captured_at":None}
    print("Original capture time, grants, revocation and replacement without EXIF OK")
    call("/api/files?path=pic.jpg","DELETE",owner,expected=204)
    assert len(photos())==1
    print("incremental deletion OK")
    if not os.getenv("SKIP_UI"):
        folder=Path(work)/"data/files/1/previews"
        folder.mkdir()
        for i in range(101):
            (folder/f"p{i:03}.jpg").write_bytes((Path(work)/"pic.jpg").read_bytes())
        for _ in range(250):
            if len(photos("limit=200&q=.jpg"))==101:break
            time.sleep(.1)
        else: raise AssertionError("index timeout")
        with sqlite3.connect(Path(work)/"data/meta.db",timeout=10) as db:
            db.execute("BEGIN IMMEDIATE")
            def cached():
                return db.execute("SELECT count(*) FROM files JOIN media ON file=id WHERE parent='previews' AND thumb IS NOT NULL").fetchone()[0]
            assert cached()==0
            subprocess.run(["node","tests/preview-order.mjs",auth.base,password],check=True,timeout=60)
            assert cached()==0
            db.rollback()
        for i in range(101,201):
            (folder/f"p{i:03}.jpg").write_bytes((Path(work)/"pic.jpg").read_bytes())
        call("/api/files?path=new.mp4","PUT",owner,(Path(work)/"clip.mp4").read_bytes(),201)
        for _ in range(250):
            if call("/api/photos?limit=1",headers=owner)["total"] == 203: break
            time.sleep(.1)
        else: raise AssertionError("gallery index timeout")
        subprocess.run(["node","tests/window-media.mjs",auth.base,password],check=True,timeout=45)

with tempfile.TemporaryDirectory() as work:
    env=dict(os.environ,CLOUD_DATA=work+"/data",CLOUD_LISTEN="127.0.0.1:0",CLOUD_PASSWORD=password)
    wrapper=Path(work)/"video.sh"
    wrapper.write_text("#!/bin/sh\nsleep 0.6\nexec ffmpeg \"$@\"\n")
    wrapper.chmod(0o700)
    env["CLOUD_FFMPEG"]=str(wrapper)
    proc=subprocess.Popen([auth.binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base="http://"+line.strip().split("address=")[-1]
                break
        else: raise RuntimeError("no listener")
        run()
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
