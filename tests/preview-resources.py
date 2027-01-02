"""Private thumbnail cache, restart, backpressure and recovery fixtures."""
from contextlib import contextmanager, ExitStack
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time

import auth
from auth import call, login, password


@contextmanager
def serve(profile, mb):
    env = dict(os.environ, CLOUD_LISTEN="127.0.0.1:0", CLOUD_DATA=str(data),
               CLOUD_PASSWORD=password, CLOUD_PREVIEW_PROFILE=profile,
               CLOUD_THUMBNAIL_CACHE_MB=str(mb), CLOUD_IO="4", CLOUD_CPU="4")
    proc = subprocess.Popen([auth.binary], cwd=work, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no test listener")
        yield login("admin")
    finally:
        proc.terminate()
        assert proc.wait(timeout=10) == 0


def stats():
    return call("/api/metrics", headers=owner)


def wait(condition):
    for _ in range(160):
        if condition():
            return
        time.sleep(.1)
    raise AssertionError(stats())


def count():
    with sqlite3.connect(data/"meta.db") as db:
        return db.execute("SELECT COUNT(*),coalesce(sum(length(thumb)),0) FROM media").fetchone()


def fetch(i):
    return call(f"/api/thumb?path={i}.jpg", headers=owner)


with tempfile.TemporaryDirectory() as work:
    data = Path(work)/"data"
    home = data/"files/1"
    home.mkdir(parents=True)
    jpg = subprocess.check_output(["ffmpeg","-v","error","-f","lavfi","-i",
        "testsrc2=size=480x480,noise=alls=60:allf=u:all_seed=19","-frames:v","1",
        "-q:v","3","-f","mjpeg","-"])
    for i in range(40):
        (home/f"{i}.jpg").write_bytes(jpg)
    with serve("ssd",8) as owner:
        wait(lambda: count()[0]==40)
        assert stats()["preview"]["profile"]=="ssd"
        with ThreadPoolExecutor(4) as pool:
            frames=list(pool.map(fetch,range(40)))
        assert all(frame.startswith(b"\xff\xd8") for frame in frames)
        wait(lambda: stats()["thumb_queue"]==0)
        size=count()[1]
        assert 1024**2 < size <= 8*1024**2, size
        assert stats()["thumbnail_cache"]["stored_at_flush"]==size
        print("SSD profile initial bytes",size)
    with serve("hdd",1) as owner:
        wait(lambda: count()[1] <= 1024**2)
        assert stats()["thumbnail_cache"]["evicted"]>0
        with ThreadPoolExecutor(4) as pool:
            assert list(pool.map(fetch,range(40)))==frames
        wait(lambda: stats()["thumb_queue"]==0)
        cache=stats()["thumbnail_cache"]
        assert cache["stored_at_flush"]==count()[1]<=1024**2
        assert cache["peak_pending_bytes"]<=8*1024**2 and count()[0]==40
        assert all((home/f"{i}.jpg").read_bytes()==jpg for i in range(40))
        print("HDD profile, cache trim and regeneration",cache)
        before=stats()["preview"]
        with ExitStack() as stack:
            for i in range(4):
                sock=stack.enter_context(socket.create_connection(("127.0.0.1",int(auth.base.split(":")[-1]))))
                headers="".join(f"{k}: {v}\r\n" for k,v in owner.items())
                sock.sendall((f"PUT /api/files?path=hold{i} HTTP/1.1\r\nHost: localhost\r\n"
                              f"{headers}X-Cloud: 1\r\nContent-Length: 8192\r\n\r\nx").encode())
            wait(lambda: stats()["preview"]["pressure"]=="queue")
            low=stats()["preview"]
            assert low["buffers"]<before["max_buffers"]
            assert low["workers"]<before["max_workers"] or before["max_workers"]==1
        wait(lambda: stats()["free_io"]==4)
        wait(lambda: stats()["preview"]["buffers"]==before["max_buffers"])
        assert stats()["preview"]["workers"]==before["max_workers"]
        print("Pressure and recovery",before["max_workers"],low["workers"],stats()["preview"]["workers"])
        assert not list(home.glob("hold*"))
