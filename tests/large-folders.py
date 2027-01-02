"""100k synthetic metadata entries, temporary server only."""
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import tempfile
import time

import auth


def exercise(work):
    user = auth.login("admin")
    folder = "/api/files?path=large"
    for _ in range(100):
        if any(f["name"] == "large" for f in auth.call("/api/files", headers=user)["items"]):
            break
        time.sleep(.1)
    else:
        raise AssertionError("folder missing")
    with sqlite3.connect(work / "data/meta.db") as db:
        db.executemany("""INSERT INTO files(owner,parent,path,size,mtime)
            VALUES(1,'large',?,?,?)""",
            ((f"large/{i:05}.txt", i % 17, i % 13 * 1000000000) for i in range(100000)))
        db.execute("DELETE FROM media_pending WHERE file IN (SELECT id FROM files WHERE parent='large')")
        db.commit()
        template = Path("server/src/folder.sql").read_text()
        predicate = Path("server/src/folder-filter.sql").read_text()
        for sort, key in [("name", "f.path COLLATE NOCASE"), ("size", "size"), ("date", "mtime")]:
            sql = template.format(folder=predicate, directories="DESC", order=key,
                                  direction="ASC", ties="ASC", total=100000)
            plan = [r[3] for r in db.execute("EXPLAIN QUERY PLAN "+sql, ["large",1,100,0])]
            assert any("children" in line for line in plan), plan
            print(sort, *plan, sep=" | ")
            for desc in ("true", "false"):
                order = "DESC" if desc == "true" else "ASC"
                expected = [r[0] for r in db.execute(f"""SELECT path FROM files f
                    WHERE parent='large' ORDER BY {key} {order},id""")]
                times = []
                for offset in (0,100,49900,50000,99900,99966,100000):
                    start = time.monotonic()
                    page = auth.call(f"{folder}&sort={sort}&desc={desc}&offset={offset}&limit=100", headers=user)
                    times.append(round(1000*(time.monotonic()-start)))
                    assert page["total"] == 100000
                    assert [f["path"] for f in page["items"]] == expected[offset:offset+100], (sort, order, offset)
                print(sort, order, "ms", times, flush=True)
        # Force the reversed tail to cross the directory boundary, with NOCASE ties.
        db.executemany("INSERT INTO files(owner,parent,path,dir) VALUES(1,'mixed',?,?)",
                       (("mixed/" + n, int(i < 7)) for i,n in enumerate(
                           ["G","F","E","D","C","B","A","b","a","A.txt","a.TXT"])))
        db.execute("DELETE FROM media_pending WHERE file IN (SELECT id FROM files WHERE parent='mixed')")
        db.commit()
        for direction in ("ASC","DESC"):
            expected = [r[0] for r in db.execute(f"""SELECT path FROM files WHERE parent='mixed'
                ORDER BY dir DESC,path COLLATE NOCASE {direction},id""")]
            result = auth.call("/api/files?path=mixed&offset=6&limit=5&desc="+str(direction=="DESC").lower(),
                               headers=user)
            assert [f["path"] for f in result["items"]] == expected[6:]
    subprocess.run(["node","tests/large-folders.mjs",auth.base,auth.password],check=True,timeout=90)


with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    (root / "data/files/1/large").mkdir(parents=True)
    (root / "data/files/1/mixed").mkdir()
    env = dict(os.environ, CLOUD_DATA=str(root/"data"), CLOUD_LISTEN="127.0.0.1:0",
               CLOUD_PASSWORD=auth.password)
    proc = subprocess.Popen([auth.binary], cwd=temp, env=env, stderr=subprocess.PIPE, text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                auth.base = "http://" + line.strip().split("address=")[-1]
                break
        else:
            raise RuntimeError("no listener")
        exercise(root)
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
