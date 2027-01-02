"""Camera formats on an isolated server. No originals from the account."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import os
from pathlib import Path
import signal
import sqlite3
import struct
import subprocess
import tempfile
import time

import auth
from auth import call, login, password

heic = Path("server/src/testsrc.heic").read_bytes()
grid = Path("tests/grid.heic").read_bytes()
jpeg = subprocess.check_output(["ffmpeg","-v","error","-f","lavfi","-i",
    "testsrc2=size=640x360","-frames:v","1","-f","mjpeg","-"])


def raw(data):
    # TIFF IFD0 orientation 6, IFD1 embedded JPEG.
    def field(key, kind, value):
        return struct.pack("<HHII",key,kind,1,value)
    return (b"II*\0"+struct.pack("<IH",8,1)+field(274,3,6)+struct.pack("<IH",26,2)
            +field(513,4,56)+field(514,4,len(data))+bytes(4)+data)


def size(data):
    assert data.startswith(b"\xff\xd8") and b"Exif\0\0" not in data
    return struct.unpack_from(">HH",data,data.index(b"\xff\xc0")+5)[::-1]


@contextmanager
def serve(root, codec="ffmpeg"):
    env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_DATA=str(root/"data"),CLOUD_LISTEN="127.0.0.1:0",
               CLOUD_PASSWORD=password,CLOUD_FFMPEG=str(codec))
    proc=subprocess.Popen([auth.binary],cwd=root,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base="http://"+line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        user=login("admin")
        for _ in range(160):
            metrics=call("/api/metrics",headers=user)["camera"]
            if metrics["heic_hevc"] is not None:
                break
            time.sleep(.05)
        else:
            raise AssertionError("probe timeout")
        assert metrics["workers"]==1 and metrics["pixel_limit"]==32000000
        yield user, metrics["heic_hevc"]
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=12)


def wait_gallery(user,n):
    for _ in range(160):
        page=call("/api/photos",headers=user)
        if page["total"]==n:
            return
        time.sleep(.1)
    raise AssertionError(page)


def thumb(user,name,status=200):
    return call("/api/thumb?path="+name,headers=user,expected=status)


def run(root):
    bad=bytearray(jpeg)
    struct.pack_into(">HH",bad,bad.index(b"\xff\xc0")+5,7000,7000)
    huge=bytearray(heic)
    struct.pack_into(">II",huge,huge.index(b"ispe")+8,8000,8000)
    fixtures={"plain.HEIC":heic,"rotated.heif":heic.replace(b"irot\0",b"irot\3"),
              "grid.heic":grid,"photo.dng":raw(jpeg),"bad.nef":raw(b"garbage"),
              "huge.arw":raw(bad),"huge.heic":huge,"broken.heif":heic[:123],
              "unknown.cr3":b"unsupported","bad.raw":raw(jpeg)[:64]}
    # RAF has a fixed big-endian offset and length in its header.
    fixtures["photo.raf"]=b"FUJIFILMCCD-RAW "+bytes(68)+struct.pack(">II",92,len(jpeg))+jpeg
    oversized=root/"data/files/1/oversize.HEIC"
    oversized.parent.mkdir(parents=True)
    with oversized.open("wb") as file:
        file.truncate(256*1024**2+1)
    count=len(fixtures)+1
    with serve(root) as (user,supported):
        assert supported
        for name,data in fixtures.items():
            call("/api/files?path="+name,"PUT",user,bytes(data),201)
        wait_gallery(user,count)
        thumb(user,oversized.name,413)
        assert oversized.stat().st_size==256*1024**2+1
        assert size(thumb(user,"plain.HEIC"))==(480,270)
        assert size(thumb(user,"rotated.heif"))==(270,480)
        assert size(thumb(user,"photo.dng"))==(270,480)
        result=thumb(user,"grid.heic")
        assert size(result)==(480,320)
        pixels=subprocess.check_output(["ffmpeg","-v","error","-i","pipe:0","-pix_fmt","rgb24",
                    "-f","rawvideo","pipe:1"],input=result)
        assert pixels[0]>200 and pixels[2]<60 and pixels[-1]>200 and pixels[-3]<60
        assert size(thumb(user,"photo.raf"))==(480,270)
        for name in ["bad.nef","huge.arw","huge.heic","broken.heif","unknown.cr3","bad.raw"]:
            thumb(user,name,415)
        batch=call("/api/thumbs","POST",user,[{"path":"broken.heif"},{"path":oversized.name}])
        assert len(batch)==14 and set(struct.iter_unpack(">BHI",batch))=={(0,415,0),(1,413,0)}
        for name,data in fixtures.items():
            original=call("/api/content?download=true&path="+name,headers=user)
            assert hashlib.sha256(original).digest()==hashlib.sha256(data).digest()
        call("/api/users","POST",user,{"name":"alice","password":password},201)
        alice=login("alice")
        gid=call("/api/grants?path=photo.dng","POST",user,{"user":"alice","rights":1})["id"]
        assert size(call("/api/thumb?grant="+str(gid),headers=alice))==(270,480)
        call("/api/grants?id="+str(gid),"DELETE",user,expected=204)
        call("/api/thumb?grant="+str(gid),headers=alice,expected=403)
        link=call("/api/share?path=plain.HEIC","POST",user,{"no_download":True})["url"]
        assert size(call(link))==(480,270)
        call(link+"?download=true",expected=403)
        print("HEIC rotation, grid colors, rotated RAW, unsupported, corrupt, pixel limits, hashes and ACL OK")
        if not os.getenv("SKIP_UI"):
            subprocess.run(["node","tests/camera.mjs",auth.base,password],check=True,timeout=45)
    # Model an existing deployment whose index predates this format.
    with sqlite3.connect(root/"data/meta.db") as db:
        db.execute("DELETE FROM media WHERE file=(SELECT id FROM files WHERE path='plain.HEIC')")
    with serve(root,root/"absent") as (user,supported):
        assert not supported
        wait_gallery(user,count)
        thumb(user,"plain.HEIC",415)
        assert call("/api/content?download=true&path=plain.HEIC",headers=user)==heic
        call("/api/files?path=second.raw","PUT",user,raw(jpeg),201)
        wait_gallery(user,count+1)
        assert size(thumb(user,"second.raw"))==(270,480)
        print("Missing decoder, backfill, original fallback and independent RAW worker OK")
    delayed=root/"delayed.sh"
    delayed.write_text('#!/bin/sh\nif [ -e delay ]; then touch decoding; while [ -e delay ]; do sleep .02; done; fi\nexec ffmpeg "$@"\n')
    delayed.chmod(0o700)
    with serve(root,delayed) as (user,supported):
        assert supported
        alice=login("alice")
        for batch in (False,True):
            name=f"delayed{int(batch)}.heic"
            call("/api/files?path="+name,"PUT",user,heic,201)
            count+=1
            wait_gallery(user,count+1)
            grant=call("/api/grants?path="+name,"POST",user,{"user":"alice","rights":1})["id"]
            (root/"delay").touch()
            with ThreadPoolExecutor(1) as pool:
                if batch:
                    response=pool.submit(call,"/api/thumbs","POST",alice,[{"path":"","grant":grant}])
                else:
                    response=pool.submit(call,f"/api/thumb?grant={grant}",headers=alice,expected=403)
                try:
                    for _ in range(150):
                        if (root/"decoding").exists():break
                        time.sleep(.02)
                    assert (root/"decoding").exists()
                    call("/api/grants?id="+str(grant),"DELETE",user,expected=204)
                finally:
                    (root/"delay").unlink()
                result=response.result(timeout=7)
                if batch:assert struct.unpack(">BHI",result)==(0,403,0)
                (root/"decoding").unlink()
            assert size(thumb(user,name))==(480,270)
        print("Grant revoked during single and batch HEIC decoding OK")
    slow=root/"slow.sh"
    slow.write_text('#!/bin/sh\ncase " $* " in *" -hwaccel "*) exit 1;; esac\nif [ -e probe-ok ]; then touch running; exec sleep 30; fi\ntouch probe-ok\nexec ffmpeg "$@"\n')
    slow.chmod(0o700)
    with serve(root,slow) as (user,supported):
        assert supported
        start=time.monotonic()
        with ThreadPoolExecutor(1) as pool:
            running=pool.submit(thumb,user,"plain.HEIC",415)
            for _ in range(100):
                if (root/"running").exists():
                    break
                time.sleep(.01)
            assert (root/"running").exists()
            thumb(user,"bad.nef",503)
            assert not running.done()
            running.result(timeout=7)
        elapsed=time.monotonic()-start
        assert 4.5<=elapsed<8,elapsed
        call("/api/files?path=after.raw","PUT",user,raw(jpeg),201)
        wait_gallery(user,count+2)
        assert size(thumb(user,"after.raw"))==(270,480)
        print("Decoder timeout and slot recovery OK",round(elapsed,2))


with tempfile.TemporaryDirectory() as work:
    run(Path(work))
