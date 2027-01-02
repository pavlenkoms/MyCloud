"""Loopback playback with synthetic media and injectable device failures."""
import os
import signal
import socket
import subprocess
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlsplit

import auth
from auth import call, login, password


def wait(check):
    for _ in range(250):
        if check():
            return
        time.sleep(.025)
    raise AssertionError("timeout waiting for playback")


def gone(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    return False


def usage(pid):
    return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)]))


def run(work, mode):
    root = work / "data"
    wrapper = work / "wrapper"
    wrapper.write_text("""#!/usr/bin/env python3
import os, sys
from pathlib import Path
args = sys.argv[1:]
if "-hwaccel" in args:
    if "-abort_on" in args:
        sys.exit(0 if os.environ["MODE"]=="loss" else 1)
    sys.stdin.buffer.read(64)
    sys.exit(1)
if "mov" in args:
    Path("worker").write_text(str(os.getpid()))
    if Path("slow").exists():
        args[args.index("-i"):args.index("-i")] = ["-readrate", "0.01"]
        args[args.index("-map"):args.index("-map")] = ["-ss", "2"]
os.execvp("ffmpeg", ["ffmpeg", *args])
""")
    wrapper.chmod(0o700)
    env = {k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(root), CLOUD_PASSWORD=password,
               CLOUD_FFMPEG=str(wrapper), MODE=mode)
    proc = subprocess.Popen([auth.binary], cwd=work, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        admin = login("admin")
        def metrics():
            return call("/api/metrics", headers=admin)["playback"]
        wait(lambda: metrics()["vaapi_h264"] is not None)
        assert metrics()["vaapi_h264"] == (mode == "loss")
        clip = work / "fixture.mp4"
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=s=320x180:r=24",
                        "-t","3","-c:v","libx264","-threads","1",str(clip)],check=True)
        data = clip.read_bytes()
        call("/api/files?path=archive","POST",admin,expected=201)
        for name in ("archive/movie.mp4","movie.mp4","broken.mp4"):
            call("/api/files?path="+name,"PUT",admin,data.replace(b"avc1",b"zzzz") if name=="broken.mp4" else data,201)
        (root/".archive-ro").touch()
        wait(lambda: len(call("/api/photos",headers=admin)["items"]) == 3)
        ranged = {**admin,"Range":"bytes=99-299"}
        original = "/api/content?path=archive/movie.mp4"
        convert = "/api/transcode?path=archive/movie.mp4"
        poster = "/api/thumb?path=movie.mp4"
        assert call(original,headers=ranged,expected=206)==data[99:300]
        assert call(convert,headers={**admin,"Range":"bytes=0-31"},expected=206)[4:8]==b"ftyp"
        assert metrics()["fallbacks"] == int(mode=="loss")
        assert metrics()["software_attempts"] == 1
        if mode=="loss":
            print("Simulated device loss, rewind, software retry and MP4 Range OK")
            return
        call("/api/transcode?path=broken.mp4",headers=admin,expected=415)
        call(convert,expected=401)
        call("/api/users","POST",admin,{"name":"alice","password":password},201)
        alice = login("alice")
        grant = call("/api/grants?path=movie.mp4","POST",admin,{"user":"alice","rights":1})["id"]
        shared = "/api/transcode?grant="+str(grant)
        slow = work/"slow"
        slow.touch()
        worker = work/"worker"
        with ThreadPoolExecutor(1) as pool:
            worker.unlink(missing_ok=True)
            future = pool.submit(call,shared,headers=alice,expected=403)
            wait(worker.exists)
            call("/api/grants?id="+str(grant),"DELETE",admin,expected=204)
            future.result()
            wait(lambda: gone(int(worker.read_text())))
        call(shared,headers=alice,expected=403)
        member = {"group":"team","user":"alice"}
        call("/api/groups","POST",admin,member,204)
        group = call("/api/grants?path=archive","POST",admin,{"group":"team","rights":1})["id"]
        group_video = "/api/transcode?path=movie.mp4&grant="+str(group)
        slow.unlink()
        assert call(group_video,headers=alice)[4:8]==b"ftyp"
        call("/api/groups","DELETE",admin,member,204)
        call(group_video,headers=alice,expected=403)
        preview = call("/api/share?path=movie.mp4","POST",admin,{"no_download":True})["url"]
        assert b"ftyp" not in call(preview,headers={"Range":"bytes=0-31"})
        call(preview+"?download=true",expected=403)
        print("Read-only group conversion, membership removal and preview-only denial OK")
        slow.touch()
        url = urlsplit(auth.base)
        rss = []
        for path in [poster,convert]*4:
            worker.unlink(missing_ok=True)
            with socket.create_connection((url.hostname,url.port)) as sock:
                sock.sendall((f"GET {path} HTTP/1.1\r\nHost: {url.netloc}\r\nCookie: {admin['Cookie']}\r\n\r\n").encode())
                wait(worker.exists)
                time.sleep(.16)
                assert metrics()["active"]==1, (path,metrics())
                call(convert,headers=admin,expected=503)
                assert call(original,headers=ranged,expected=206)==data[99:300]
            wait(lambda: gone(int(worker.read_text())) and metrics()["active"]==0)
            rss.append(usage(proc.pid))
        assert metrics()["cancelled"]>=8 and metrics()["rejected"]>=8
        assert max(rss)-min(rss)<16384, rss
        print("Revocation, poster/transcode disconnects, child exit, limit and RSS KiB",rss)
        slow.unlink()
        start = time.monotonic()
        assert call(poster,headers=admin).startswith(b"\xff\xd8")
        print("Cold poster ms",round(1000*(time.monotonic()-start)))
        stat = Path(f"/proc/{proc.pid}/stat")
        def cpu():
            return sum(map(int,stat.read_text().split()[15:17])) / os.sysconf("SC_CLK_TCK")
        before = cpu() if stat.exists() else 0
        start = time.monotonic()
        assert call(convert,headers=admin)[4:8]==b"ftyp"
        elapsed = time.monotonic()-start
        print("MP4 ready ms",round(1000*elapsed),"child CPU % of one core",
              round(100*(cpu()-before)/elapsed,1) if stat.exists() else "Linux only")
        assert call(original,headers=admin)==data
        if not os.getenv("SKIP_UI"):
            subprocess.run(["node","tests/playback.mjs",auth.base,password,str(slow)],check=True,timeout=60)
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)


for mode in ("loss","failed"):
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp),mode)
