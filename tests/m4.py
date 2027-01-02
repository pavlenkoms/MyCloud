"""Linux release acceptance. Run inside the Gen2 directory, never against live data."""
import base64, json, os, sqlite3, sys, tempfile, subprocess, time, socket
from pathlib import Path
from urllib.request import Request, build_opener, ProxyHandler
from urllib.error import HTTPError
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from time import monotonic as clock

base=Path.cwd()
binary=(base/sys.argv[1]/"cloud-server").resolve(strict=True)
cores=len(os.sched_getaffinity(0))
hz=os.sysconf("SC_CLK_TCK")
client=build_opener(ProxyHandler({}))
def request(route,method="GET",data=None,headers=None):
    req=Request(url+"/api/"+route,method=method,data=data,headers=headers or session)
    return client.open(req,timeout=20)
def get(route):
    with request(route) as r:return json.load(r)
def stats():return get("metrics")
def cpu():
    t=Path(f"/proc/{proc.pid}/stat").read_text().split()
    return (int(t[13])+int(t[14]))/hz
def rss():
    return int(Path(f"/proc/{proc.pid}/status").read_text().split("VmRSS:")[1].split()[0])/1024
def wait(check,timeout=30):
    end=clock()+timeout
    while clock()<end:
        if check():return
        time.sleep(.1)
    raise AssertionError(stats())
def p95(samples):
    assert samples
    return round(sorted(samples)[int(len(samples)*.95)],2)
@contextmanager
def serve(folder,**settings):
    global url,session,proc
    password="gen2-fixture-only"
    env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_PASSWORD=password,CLOUD_LISTEN="127.0.0.1:0",CLOUD_DATA=str(folder/"data"),
        TOKIO_WORKER_THREADS="2",RAYON_NUM_THREADS=str(cores),CLOUD_DEBOUNCE_SECONDS="1",
        CLOUD_IO="16",CLOUD_SLOW_MS="20")
    env.update({"CLOUD_"+k.upper():str(v) for k,v in settings.items()})
    with open(folder/"server.log","w+") as log:
        proc=subprocess.Popen([binary],cwd=folder,env=env,stderr=log)
        try:
            for _ in range(600):
                text=(folder/"server.log").read_text()
                if "address=" in text:break
                assert proc.poll() is None,text[-500:]
                time.sleep(.05)
            url="http://"+text.split("address=")[1].split()[0]
            hdr={"Authorization":"Basic "+base64.b64encode(("admin:"+password).encode()).decode(),"X-Cloud":"1"}
            with request("login","POST",headers=hdr) as r:
                session={"Cookie":r.headers["Set-Cookie"].split(";")[0],"X-CSRF-Token":json.load(r)["csrf"],"X-Cloud":"1"}
            m=stats()
            assert m["cores"]==cores and m["workers"]==2 and m["cpu_limit"]==cores,m
            yield
        finally:
            if proc.poll() is None:
                proc.terminate()
                assert proc.wait(25)==0
def ui(samples):
    t=clock()
    get("files?path=light")
    samples.append((clock()-t)*1000)
def index(root):
    data=root/"data"
    home=data/"files/1"
    (home/"light").mkdir(parents=True)
    (home/"light/note.txt").write_text("unchanged")
    tree=home/"tree"
    tree.mkdir()
    for i in range(100):
        d=tree/str(i)
        d.mkdir()
        for j in range(1000):(d/str(j)).touch()
    (tree/"cycle").symlink_to(tree)
    print("100000 fixture files ready")
    cfg=dict(batch=250,entries_per_second=6000,index_cpu_percent=25,index_memory_mb=128,index_read_kib=4096,scan_seconds=5)
    def verify():
        with sqlite3.connect(data/"meta.db") as db:
            assert db.execute("pragma integrity_check").fetchone()==("ok",)
            assert db.execute("select count(*),count(distinct path) from files where dir=0 and path like 'tree/%'").fetchone()==(100000,100000)
            assert not db.execute("select count(*) from files where path like '%cycle%'").fetchone()[0]
        assert (home/"light/note.txt").read_text()=="unchanged"
    for phase in ["walk","verify"]:
        with serve(root,**cfg):
            def reached():
                m=stats()["index"]
                return m["phase"]==phase and (m["examined"] if phase=="walk" else m["cursor"])>=2500
            wait(reached,300)
            print("SIGKILL",phase,stats()["index"])
            proc.kill()
            proc.wait()
            assert (data/".index-cursor").is_file()
    with serve(root,**cfg):
        wait(lambda:stats()["index"]["phase"]=="idle",300)
        assert stats()["index"]["recovered"]
        verify()
        print("Restart, integrity and unique paths OK")
        wait(lambda:stats()["index"]["trigger"]=="schedule",30)
        t0=clock()
        c0=cpu()
        peak=rss()
        samples=[]
        while True:
            ui(samples)
            peak=max(peak,rss())
            m=stats()["index"]
            if m["phase"]=="idle":break
            assert m["phase"]!="failed" and clock()-t0<300,m
            time.sleep(.08)
        elapsed=clock()-t0
        pct=100*(cpu()-c0)/elapsed/cores
        rate=m["examined"]/elapsed
        print("Scheduled",m,"elapsed",round(elapsed,2),"entries/s",round(rate,1),"process CPU %",round(pct,2),"peak RSS MiB",round(peak,1),"listings",len(samples),"p95 ms",p95(samples))
        assert m["examined"]>=200000 and m["errors"]==0 and m["trigger"]=="schedule"
        assert pct<=cfg["index_cpu_percent"] and rate<=cfg["entries_per_second"] and peak<=cfg["index_memory_mb"] and p95(samples)<500
        verify()
        probe=home/"light/probe.txt"
        for create in (True,False):
            t=clock()
            if create:probe.write_text("external")
            else:probe.unlink()
            wait(lambda:bool(get("files?path=light&q=probe")["items"])==create,300)
            print("external",create,round(clock()-t,2),"s",stats()["index"]["trigger"])
        assert stats()["index"]["trigger"]=="event"

def window(root):
    hour=time.gmtime().tm_hour
    with serve(root,scan_start_hour=(hour+2)%24,scan_end_hour=(hour+3)%24,scan_seconds=1):
        time.sleep(2)
        assert stats()["index"]["runs"]==0
        (root/"data/files/1/watch.txt").write_text("event")
        wait(lambda:get("files?path=")["total"]==1)
        assert stats()["index"]["trigger"]=="event"
        print("UTC window and notify outside window OK")

def bulk_fixture(root):
    import struct
    ff=base/"current/ffmpeg.sh"
    sample=root/"fixture.jpg"
    subprocess.run([ff,"-loglevel","error","-f","lavfi","-i","testsrc2=size=2400x1600","-frames:v","1","-q:v","3",str(sample)],check=True)
    raw=sample.read_bytes()
    # EXIF orientation 6, clockwise.
    tag=b"Exif\0\0II*\0"+struct.pack("<IHHHIH",8,1,274,3,1,6)+bytes(6)
    jpg=raw[:2]+b"\xff\xe1"+struct.pack(">H",len(tag)+2)+tag+raw[2:]
    return jpg

def bench(root, regression=False):
    jpg=bulk_fixture(root)
    print("JPEG bytes",len(jpg),"cores",cores)
    if regression:
        import hashlib
        print("Fixture SHA256",hashlib.sha256(jpg).hexdigest())
        assert cores==4
    with serve(root,index_read_kib=131072,entries_per_second=10000,debounce_seconds=60):
        with request("files?path=light","POST"):pass
        with request("files?path=light/photo.jpg","PUT",jpg):pass
        def put(i):
            with request("files?path=f%d.jpg"%i,"PUT",jpg) as r:assert r.status==201
        n=1000
        t=clock()
        samples=[]
        with ThreadPoolExecutor(cores) as pool:
            jobs=[pool.submit(put,i) for i in range(n)]
            while not all(job.done() for job in jobs):
                ui(samples)
                time.sleep(.025)
            for job in jobs:job.result()
        print("PUT",n,stats().get("uploads"),round(clock()-t,2),"s listings",len(samples),"p95 ms",p95(samples))
        assert p95(samples)<500
        if regression: print("PUT listing ms",json.dumps([round(v,3) for v in samples]))
        wait(lambda:get("photos?limit=1")["total"]==n+1,120)
        with request("thumb?path=light/photo.jpg") as r:
            image=r.read()
            i=image.index(b"\xff\xc0")
            assert struct.unpack_from(">HH",image,i+5)==(480,320)
            assert b"Exif\0\0" not in image
        print("EXIF 6 rotated to 320x480, metadata stripped")
        def thumb(i):
            with request("thumb?path=f%d.jpg"%i) as r:
                assert r.headers["x-thumbnail-cache"]=="miss" and r.read()[:2]==b"\xff\xd8"
        samples=[]
        viewer=[]
        t0=clock()
        c0=cpu()
        next_sample=t0
        with ThreadPoolExecutor(cores*2) as pool:
            jobs=[pool.submit(thumb,i) for i in range(n)]
            while not all(job.done() for job in jobs):
                ui(samples)
                start=clock()
                with request("content?path=light/photo.jpg",headers={**session,"Range":"bytes=0-4095"}) as r:
                    assert r.status==206
                    assert len(r.read())==4096
                viewer.append((clock()-start)*1000)
                if clock()>=next_sample:
                    m=stats()
                    print("bulk sample",round(clock()-t0,2),"decodes",m["thumbnail_work"]["decoded"],
                          "queue",m["thumb_queue"],"cpu",m["capacity_percent"],"rss",round(rss(),2),m.get("preview"))
                    next_sample=clock()+1
                time.sleep(.025)
            for job in jobs:job.result()
        wait(lambda:not stats().get("thumb_queue"),15)
        elapsed=clock()-t0
        pct=100*(cpu()-c0)/elapsed/cores
        with sqlite3.connect(root/"data/meta.db") as db:
            persisted=db.execute("select count(*) from media where thumb is not null").fetchone()[0]
            print("Thumbnails cached",persisted)
            # Thumbnail storage is best effort. Requests must succeed even if a cache write is skipped.
            assert 0<persisted<=n+1
        peak=int(Path(f"/proc/{proc.pid}/status").read_text().split("VmHWM:")[1].split()[0])/1024
        print("Bulk counters",binary.parent.name,stats().get("thumbnail_cache"),stats().get("plugins",{}).get("file_stats"))
        print("Cold JPEG",n,"seconds",round(elapsed,2),"CPU %",round(pct,2),"peak MiB",round(peak,1),"UI samples",len(samples),"list p95 ms",p95(samples),"viewer p95 ms",p95(viewer))
        assert p95(samples)<500 and p95(viewer)<500
        assert stats()["slow_requests"]>0 and "slow request" in (root/"server.log").read_text()
        if regression:
            print("Bulk listing ms",json.dumps([round(v,3) for v in samples]))
            print("Range ms",json.dumps([round(v,3) for v in viewer]))
            print("Bulk end RSS MiB",round(rss(),2))
            assert stats()["thumbnail_work"]["decoded"]==n+1
        if regression or "plugins" in stats():
            events=stats()["plugins"]["file_stats"]
            print("Node events",events)
            assert events["created"]==n+2 and events["missed"]==0 and not events["failed"]
        if not regression:
            assert pct>=80,pct
        return pct

def regression():
    # Keep one resolved executable across all trials, each with a fresh database.
    print("M8.4 release",binary.parent.name)
    results=[]
    for trial in range(1,4):
        print("Trial",trial)
        with tempfile.TemporaryDirectory(dir=base,prefix="m8-bulk-") as work:
            results.append(bench(Path(work),regression=True))
    print("Bulk CPU percentages",results)
    assert min(results)>=80, results

def rss_soak(root):
    # Reuse the same process, data and worker pool. A small cache forces
    # repeated decodes without altering SQLite or the host page cache.
    print("RSS soak release",binary.parent.name)
    jpg=bulk_fixture(root)
    home=root/"data/files/1"
    home.mkdir(parents=True)
    count=250
    for i in range(count):
        (home/f"f{i}.jpg").write_bytes(jpg)
    def fetch(i):
        with request(f"thumb?path=f{i}.jpg") as r:
            assert r.status==200 and r.read().startswith(b"\xff\xd8")
    memory=[]
    with serve(root,index_read_kib=131072,entries_per_second=10000,thumbnail_cache_mb=1):
        wait(lambda:get("photos?limit=1")["total"]==count,120)
        with ThreadPoolExecutor(cores*2) as pool:
            for iteration in range(10):
                before=stats()["thumbnail_work"]["decoded"]
                list(pool.map(fetch,range(count)))
                wait(lambda:stats()["thumb_queue"]==0)
                time.sleep(.25)
                m=stats()
                decoded=m["thumbnail_work"]["decoded"]-before
                memory.append(rss())
                print("Pass",iteration+1,"requests",count,"decodes",decoded,
                      "RSS MiB",round(memory[-1],3),"cache bytes",m["thumbnail_cache"]["stored_at_flush"])
                assert decoded>=count//2 and m["thumbnail_cache"]["stored_at_flush"]<=1024**2
    # Same 16 MiB spread guard as the M4 pressure scenario, after warm-up.
    assert max(memory[2:])-min(memory[2:])<16, memory

def pressure(root):
    with serve(root,io=4):
        sockets=[]
        try:
            for i in range(4):
                sock=socket.create_connection(("127.0.0.1",int(url.split(":")[-1])))
                sockets.append(sock)
                headers="".join(k+": "+v+"\r\n" for k,v in session.items())
                sock.sendall((f"PUT /api/files?path=hold{i} HTTP/1.1\r\nHost: localhost\r\n{headers}Content-Length: 8192\r\n\r\nx").encode())
            wait(lambda:stats()["free_io"]==0)
            memory=[]
            for _ in range(5):
                for _ in range(300):
                    try:
                        request("files")
                        raise AssertionError("overload not rejected")
                    except HTTPError as e:
                        assert e.code==503 and int(e.headers["Retry-After"])>0
                        e.close()
                memory.append(round(rss(),2))
            print("1500 overload responses, RSS MiB",memory)
            assert max(memory)-min(memory)<16 and stats()["overloaded"]>=1500
        finally:
            for s in sockets:s.close()
        wait(lambda:stats()["free_io"]==4)
        get("files")
        print("I/O slots recovered")
def bandwidth(root):
    home=root/"data/files/1"
    home.mkdir(parents=True)
    subprocess.run([base/"current/ffmpeg.sh","-loglevel","error","-f","lavfi","-i","testsrc2=size=1280x960","-frames:v","1",str(root/"image.jpg")],check=True)
    img=(root/"image.jpg").read_bytes().ljust(262144,b"\x00")
    for n in range(20):(home/f"{n}.jpg").write_bytes(img)
    start=clock()
    with serve(root,index_read_kib=1024,entries_per_second=100,index_memory_mb=32,batch=1000):
        wait(lambda:stats()["index"]["read_kib"]==5120,40)
        duration=clock()-start
        m=stats()["index"]
        print("EXIF reads",m["read_kib"],"KiB",round(duration,2),"s, max batch",m["batch_limit"])
        assert duration>=4 and m["batch_limit"]<=256
        assert get("photos")["total"]==20

def page(root, cold=False):
    import struct
    directory=root/"data/files/1"
    directory.mkdir(parents=True)
    seed=root/"source.jpg"
    subprocess.run([base/"current/ffmpeg.sh","-v","error","-f","lavfi","-i",
        "testsrc2=size=4000x3000,noise=alls=45:allf=u:all_seed=19","-frames:v","1","-q:v","3",str(seed)],check=True)
    jpg=seed.read_bytes()
    import hashlib
    print("Fixture size:",len(jpg),"sha256",hashlib.sha256(jpg).hexdigest(),"release",binary.parent.name)
    paths=[f"page-{i:03}.jpg" for i in range(100)]
    for p in paths:(directory/p).write_bytes(jpg)
    with serve(root,index_read_kib=131072,entries_per_second=10000):
        wait(lambda:get("photos?limit=1")["total"]==100,90)
        # Flush fixture writes before measuring either mode to avoid testing
        # background writeback instead of the thumbnail pipeline.
        for path in paths:
            with (directory/path).open("rb") as f:
                os.fsync(f.fileno())
                if cold:
                    os.posix_fadvise(f.fileno(),0,0,os.POSIX_FADV_DONTNEED)
                else:
                    f.read()
        streaming="thumbnail_work" in stats()
        busy=[]
        def render(names,attempt=0):
            if not streaming:
                try:
                    with request("thumb?path="+names[0]) as r:
                        assert r.headers["x-thumbnail-cache"]=="miss" and r.read()[:2]==bytes.fromhex("ffd8")
                except HTTPError as e:
                    if e.code!=503 or attempt>=3:raise
                    e.close()
                    busy.append(names[0])
                    time.sleep(1)
                    return render(names,attempt+1)
                return
            body=json.dumps([{"path":p} for p in names]).encode()
            with request("thumbs","POST",body) as r:
                done=set()
                retry=[]
                for _ in names:
                    idx,code,length=struct.unpack(">BHI",r.read(7))
                    assert idx<len(names)
                    done.add(idx)
                    if code==503 and attempt<3:
                        assert length==0
                        retry.append(names[idx])
                    else:
                        assert code==200 and r.read(length).startswith(bytes.fromhex("ffd8"))
                assert len(done)==len(names)
            if retry:
                busy.extend(retry)
                time.sleep(.35*(attempt+1))
                render(retry,attempt+1)
        t0=clock()
        c0=cpu()
        samples=[]
        step=4 if streaming else 1
        with ThreadPoolExecutor(3 if streaming else 6) as pool:
            for group in [paths[:12],paths[12:]]:
                jobs=[pool.submit(render,group[i:i+step]) for i in range(0,len(group),step)]
                while not all(job.done() for job in jobs):
                    ui(samples)
                    time.sleep(.025)
                for job in jobs:job.result()
                print(len(group),"frames complete at",round(clock()-t0,3),"s")
        elapsed=clock()-t0
        pct=100*(cpu()-c0)/elapsed/cores
        print("503 retries",len(busy),"Cold disk hint",cold,"Streaming",streaming,"seconds",round(elapsed,3),"CPU %",round(pct,2),
            "listing p95 ms",p95(samples),"RSS MiB",round(rss(),1),stats().get("thumbnail_work"))
        assert p95(samples)<500
        if streaming:assert stats()["thumbnail_work"]["decoded"]==100
        if "preview" in stats():
            wait(lambda:stats()["thumb_queue"]==0,15)
            m=stats()
            peak=int(Path(f"/proc/{proc.pid}/status").read_text().split("VmHWM:")[1].split()[0])/1024
            with sqlite3.connect(f"file:{root}/data/meta.db?mode=ro",uri=True) as db:
                cached,stored=db.execute("select count(thumb),coalesce(sum(length(thumb)),0) from media").fetchone()
            assert 0<cached<=100
            assert stored==m["thumbnail_cache"]["stored_at_flush"]<=m["thumbnail_cache"]["limit_bytes"]
            print("Preview sample",json.dumps(dict(cold=cold,release=binary.parent.name,peak_mib=peak,
                  frames_per_second=round(100/elapsed,2),cached=cached,sqlite_queue_peak=m["queue_high"],
                  preview=m["preview"],cache=m["thumbnail_cache"]),sort_keys=True))
            if cached==100:
                start=clock()
                with ThreadPoolExecutor(3) as pool:
                    list(pool.map(render,[paths[i:i+4] for i in range(0,100,4)]))
                print("SQLite hit pass seconds",round(clock()-start,3))
                assert stats()["thumbnail_work"]["decoded"]==100

if __name__=="__main__":
    for name in sys.argv[2:]:
        if name=="regression":
            regression()
            continue
        with tempfile.TemporaryDirectory(dir=base,prefix="m4-test-") as work:
            {"rss-soak":rss_soak,"page":page,"page-cold":lambda root:page(root,True),"window":window,"index":index,"bench":bench,"pressure":pressure,"bandwidth":bandwidth}[name](Path(work))
