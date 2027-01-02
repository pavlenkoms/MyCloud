"""Synthetic EXIF, isolated accounts and no external geocoding."""
import os
from pathlib import Path
import signal
import sqlite3
import struct
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen

import auth
from auth import call, login, password

jpeg = subprocess.check_output(["ffmpeg","-v","error","-f","lavfi","-i",
    "testsrc2=size=1280x720","-frames:v","1","-f","mjpeg","-"])


def photo(stamp="2024:02:29 00:01:02", offset="+05:45", minute=30, denom=1, ref="W"):
    # IFD0, Exif and GPS directories precede variable length values.
    def ascii_tag(tag, value):
        data = value.encode() + b"\0"
        return tag, 2, len(data), data

    def angle(tag, d, m, divisor):
        return tag, 5, 3, struct.pack("<IIIIII", d,1,m,divisor,0,1)

    exif = [ascii_tag(0x9003, stamp), ascii_tag(0x9010, "-07:00"),
            ascii_tag(0xa433, "  LensCo "), ascii_tag(0xa434, "  35mm   F2 ")]
    if offset is not None:
        exif.insert(2, ascii_tag(0x9011, offset))
    gps = [ascii_tag(1, "S"), angle(2, 12, minute, denom),
           ascii_tag(3, ref), angle(4, 45, 15, 1)]
    exif_at = 8 + 6 + 12*5
    gps_at = exif_at + 6 + 12*len(exif)
    main = [ascii_tag(0x10f," ACME "), ascii_tag(0x110,"Acme  One"),
            ascii_tag(0x132,"2026:03:02 11:22:33"),
            (0x8769,4,1,struct.pack("<I",exif_at)),(0x8825,4,1,struct.pack("<I",gps_at))]
    extra_at = gps_at + 6 + 12*len(gps)
    tiff = bytearray(b"II*\0\x08\0\0\0")
    extra = bytearray()
    for fields in (main,exif,gps):
        tiff.extend(struct.pack("<H",len(fields)))
        for tag,kind,count,data in fields:
            tiff.extend(struct.pack("<HHI",tag,kind,count))
            if len(data)>4:
                tiff.extend(struct.pack("<I",extra_at+len(extra)))
                extra.extend(data)
            else:
                tiff.extend(data.ljust(4,b"\0"))
        tiff.extend(bytes(4))
    assert len(tiff)==extra_at
    chunk = b"Exif\0\0"+tiff+extra
    return jpeg[:2]+b"\xff\xe1"+struct.pack(">H",len(chunk)+2)+chunk+jpeg[2:]


def run():
    owner=login("admin")
    for name in ("alice","bob"):
        call("/api/users","POST",owner,{"name":name,"password":password},201)
    alice,bob=login("alice"),login("bob")
    expected={"camera":"Acme One","lens":"LensCo 35mm F2","captured_at":"2024-02-29T00:01:02",
              "offset":"+05:45","gps":{"lat":-12.5,"lon":-45.25,"place":"Баррейрас · Barreiras"}}
    empty=dict.fromkeys(expected)
    def upload(path,data):
        call("/api/files?path="+path,"PUT",owner,data,201)

    fixtures=[
        ("a.jpg",photo(),expected),
        ("b.jpg",photo(offset=None,ref="X"),dict(expected,offset=None,gps=None)),
        ("c.jpg",photo("2023:02:29 00:01:02",minute=60),dict(expected,captured_at=None,offset=None,gps=None)),
        ("d.jpg",photo(offset="+00:99",denom=0),dict(expected,offset=None,gps=None)),
        ("e.jpg",jpeg,empty),
        ("f.jpg",photo()[:31],empty),
        ("g.jpg",photo(offset="-03:30"),dict(expected,offset="-03:30")),
    ]
    for path,data,details in fixtures:
        upload(path,data)
        result=call("/api/metadata?path="+path,headers=owner)
        assert result==details, (path,result)
        assert call("/api/capture?path="+path,headers=owner)=={"captured_at":details["captured_at"]}
    endpoint="/api/metadata?path=a.jpg"
    call(endpoint,expected=401)
    call(endpoint,headers=alice,expected=404)
    upload("note.txt",b"unrelated")
    call("/api/metadata?path=note.txt",headers=owner,expected=415)
    with urlopen(Request(auth.base+endpoint,headers=owner)) as r:
        assert "no-store" in r.headers["Cache-Control"]
    for _ in range(120):
        if call("/api/photos",headers=owner)["total"]==len(fixtures):
            break
        time.sleep(.1)
    photos=call("/api/photos?gps=true&date=2024-02-29",headers=owner)
    assert sorted(f["name"] for f in photos["items"])==["a.jpg","g.jpg"]
    assert call("/api/photos?gps=true",headers=alice)["total"]==0
    grant=call("/api/grants?path=a.jpg","POST",owner,{"user":"alice","rights":5})["id"]
    child=call("/api/grants?grant="+str(grant),"POST",alice,{"user":"bob","rights":1})["id"]
    for key,user in [(grant,alice),(child,bob)]:
        assert call("/api/metadata?grant="+str(key),headers=user)==expected
        assert call("/api/photos?gps=true",headers=user)["total"]==1
    call("/api/metadata?grant="+str(grant),headers=bob,expected=403)
    call("/api/metadata?path=b.jpg&grant="+str(grant),headers=alice,expected=403)
    link=call("/api/share?path=a.jpg","POST",owner,{"no_download":True})["url"]
    for data in (call(link),call("/api/thumb?grant="+str(child),headers=bob)):
        assert data.startswith(b"\xff\xd8") and b"Exif\0\0" not in data and b"Acme" not in data
    call(link+"?download=true",expected=403)
    call("/api/grants?id="+str(grant),"DELETE",owner,expected=204)
    for key,user in [(grant,alice),(child,bob)]:
        for route in ["metadata","capture","thumb","transcode"]:
            call(f"/api/{route}?grant={key}",headers=user,expected=403)
        frame=call("/api/thumbs","POST",user,[{"path":"","grant":key}])
        assert struct.unpack(">BHI",frame)==(0,403,0)
        assert call("/api/photos?gps=true",headers=user)["total"]==0
    call("/api/files?path=folder","POST",owner,expected=201)
    upload("folder/nested.jpg",photo())
    member={"group":"team","user":"alice"}
    call("/api/groups","POST",owner,member,204)
    group=call("/api/grants?path=folder","POST",owner,{"group":"team","rights":1})["id"]
    route=f"/api/metadata?path=nested.jpg&grant={group}"
    assert call(route,headers=alice)==expected
    call("/api/groups","DELETE",owner,member,204)
    call(route,headers=alice,expected=403)
    # Simulate the precise expiry boundary without advancing the machine clock.
    call("/api/groups","POST",owner,member,204)
    parent=call("/api/grants?path=b.jpg","POST",owner,{"group":"team","rights":5})["id"]
    delegated=call("/api/grants?grant="+str(parent),"POST",alice,{"user":"bob","rights":1})["id"]
    for key,user in [(parent,alice),(delegated,bob)]:
        assert call(f"/api/content?grant={key}",headers=user)==fixtures[1][1]
        assert call(f"/api/metadata?grant={key}",headers=user)==fixtures[1][2]
        call("/remote.php/dav/files/admin/b.jpg",headers=user,expected=403)
        call("/remote.php/dav/files/admin/","PROPFIND",user,expected=403)
    with sqlite3.connect(Path(work)/"data/meta.db") as db:
        db.execute("UPDATE shares SET expires=unixepoch() WHERE id=?",(parent,))
    for key,user in [(parent,alice),(delegated,bob)]:
        for resource in ("content","metadata","capture","thumb","transcode"):
            call(f"/api/{resource}?grant={key}",headers=user,expected=403)
        assert not call("/api/photos?q=b.jpg",headers=user)["items"]
        assert key not in [f["grant"] for f in call("/api/received",headers=user)]
    assert call("/api/content?path=b.jpg",headers=owner)==fixtures[1][1]
    print("Expired group parent, delegated REST and media, DAV owner isolation OK")
    print("Capture, offsets, malformed EXIF, GPS, public JPEG, direct, delegated and group checks OK")
    if not os.getenv("SKIP_UI"):
        subprocess.run(["node","tests/metadata.mjs",auth.base,password],check=True,timeout=60)
    call("/api/files?path=a.jpg","PUT",owner,jpeg,204)
    assert call(endpoint,headers=owner)==empty


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
        env.update(CLOUD_DATA=str(Path(work)/"data"),CLOUD_LISTEN="127.0.0.1:0",CLOUD_PASSWORD=password)
        proc=subprocess.Popen([auth.binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
        try:
            for line in proc.stderr:
                if "address=" in line:
                    auth.base="http://"+line.strip().split("address=")[-1]
                    break
            else:
                raise RuntimeError("no listener")
            run()
        finally:
            proc.send_signal(signal.SIGINT)
            proc.wait(timeout=12)
