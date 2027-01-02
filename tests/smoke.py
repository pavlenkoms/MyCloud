"""Run against isolated data using only Python's standard library and curl."""
import json, os, pathlib, signal, sqlite3, subprocess, tempfile, time, sys, zipfile
from xml.etree import ElementTree
from concurrent.futures import ThreadPoolExecutor
import base64
from urllib.request import Request, urlopen
from urllib.error import HTTPError

binary = pathlib.Path('target/debug/cloud-server').absolute()
password = 'test-fixture-only'
def start(data):
    global base, process, cookie, env, csrf
    env = dict(os.environ, CLOUD_DATA=str(data), CLOUD_LISTEN='127.0.0.1:0', CLOUD_PASSWORD=password, CLOUD_DEBOUNCE_SECONDS='1')
    process = subprocess.Popen([binary], env=env, stderr=subprocess.PIPE, text=True)
    for line in process.stderr:
        if 'address=' in line:
            base = 'http://' + line.strip().split('address=')[-1]
            break
        print(line)
    else:
        raise RuntimeError('startup failed')
    auth = base64.b64encode(('admin:'+password).encode()).decode()
    cookie = ''
    with urlopen(Request(base+'/api/login',method='POST',headers={'X-Cloud':'1','Authorization':'Basic '+auth})) as r:
        cookie = r.headers['Set-Cookie'].split(';')[0]
        csrf = json.load(r)['csrf']
def stop():
    process.send_signal(signal.SIGINT)
    process.wait(timeout=10)
    assert process.returncode == 0, process.stderr.read()
def api(path='',method='GET',body=None,status=200,**headers):
    if not path.startswith('/'): path='/api/files'+path
    req=Request(base+path,data=body,method=method,headers={'Cookie':cookie,'X-Cloud':'1','X-CSRF-Token':csrf,**headers})
    try: r=urlopen(req,timeout=15)
    except HTTPError as e: r=e
    with r:
        data=r.read()
        assert r.status==status,(r.status,path,data[:200])
        return data
def items(query=''):
    return json.loads(api(query))['items']
def curl(*args):
    subprocess.run(['curl','-fsS','-H','Cookie: '+cookie,'-H','X-Cloud: 1','-H','X-CSRF-Token: '+csrf,*args],check=True,timeout=180)
def run(d):
    assert items()==[]
    api('?path=no','POST',status=403,**{'X-Cloud':''})
    api('?path=no','POST',status=403,Origin='https://other.invalid')
    api('',status=401,Cookie='')
    api('/remote.php/dav/files/admin/','PROPFIND',status=207,Cookie='',Authorization='Basic '+base64.b64encode(('admin:'+password).encode()).decode())
    api('/remote.php/dav/files/admin/','PROPFIND',status=401,Cookie='')
    api('?path=..','POST',status=400)
    api('?path=docs','POST',status=201)
    path='?path=docs/a.txt'
    api(path,'PUT',b'one',201)
    api(path,'PUT',b'two',204)
    content='/api/content'+path
    assert api(content)==b'two'
    v=json.loads(api('/api/versions'+path))[0]
    api('/api/versions'+path+'&id='+str(v['id']),'POST',status=201)
    assert api(content)==b'one'
    api(path,'PATCH',b'{"favorite":true,"tags":["abc"]}',204)
    assert items('?view=favorites&tag=abc')[0]['name']=='a.txt'
    assert not items('?view=favorites&tag=other')
    api('/api/files/copy'+path+'&to=docs/b.txt','POST',status=201)
    api('/api/files/move?path=docs/b.txt&to=docs/c.txt','POST',status=201)
    assert items('?path=docs&limit=1&offset=1&desc=true')[0]['name']=='a.txt'
    api('?path=docs','DELETE',status=204)
    assert not items()
    key=items('?view=trash')[0]['trash']
    api('/api/restore?id='+str(key),'POST',status=201)
    archive=d/'a.zip'
    archive.write_bytes(api('/api/content?path=docs&zip=true'))
    with zipfile.ZipFile(archive) as z:
        assert z.read('docs/c.txt')==b'one'
    curl('-F','file=@'+str(archive),base+'/api/files')
    assert api('/api/content?path=a.zip')==archive.read_bytes()
    dav='/remote.php/dav/files/admin/'
    for method in ['REPORT','PROPFIND']:
        xml=ElementTree.fromstring(api(dav,method,status=207))
        assert xml.tag=='{DAV:}multistatus'
        if method=='REPORT':assert xml.find('.//{DAV:}href').text==dav+'docs/a.txt'
    curl('-X','MKCOL',base+dav+'new')
    curl('-T',str(archive),base+dav+'new/x')
    for method,src,dst in [('COPY','x','y'),('MOVE','y','z')]:
        curl('-X',method,'-H','Destination: '+base+dav+'new/'+dst,base+dav+'new/'+src)
    assert api(dav+'new/z')==archive.read_bytes()
    curl('-X','DELETE',base+dav+'new')
    print('REST, versions, tags, trash, ZIP, multipart, DAV passed',flush=True)
    ext=d/'data/files/1/external'
    for exists in [True,False]:
        if exists: ext.write_text('external')
        else: ext.unlink()
        for i in range(100):
            if bool(items('?q=external'))==exists:break
            time.sleep(.1)
        else:raise AssertionError('watcher')
    assert any(json.loads(line)['event']=='sync:missing' for line in (d/'data/audit.jsonl').read_text().splitlines())
    with sqlite3.connect(d/'data/meta.db') as db:
        records=db.execute("select event,path from audit_log order by id").fetchall()
    mirror=[(e["event"],e["path"]) for e in map(json.loads,(d/"data/audit.jsonl").read_text().splitlines())]
    assert records==mirror
    for event,name in [("created","docs"),("created","docs/a.txt"),("updated","docs/a.txt"),
                       ("created","docs/b.txt"),("moved","docs/c.txt"),("deleted","docs"),
                       ("restored","docs"),("created","a.zip"),("created","new"),("created","new/x"),
                       ("created","new/y"),("moved","new/z"),("deleted","new")]:
        assert ("files:node:"+event,name) in records,(event,name)
    assert ("move:source","docs/b.txt") in records and ("copy:source","new/x") in records
    assert ("sync:upsert","external") in records and ("sync:missing","external") in records
    assert all(name!="no" for _,name in records)
    for _ in range(50):
        stats=json.loads(api("/api/metrics"))["plugins"]["file_stats"]
        if stats["processed"]==sum(e.startswith("files:node:") for e,_ in records):break
        time.sleep(.02)
    else: raise AssertionError(stats)
    assert not stats["failed"] and not stats["missed"]
    for op in ["created","updated","moved","deleted","restored"]:
        assert stats[op]==sum(e=="files:node:"+op for e,_ in records)
    print("REST, DAV, sync audit SQLite/JSONL and file_stats plugin OK",flush=True)
    print('external add and delete passed',flush=True)
    if '--load' in sys.argv:
        start_time=time.monotonic()
        tree=d/'data/files/1/load'
        tree.mkdir()
        for i in range(100):
            sub=tree/str(i)
            sub.mkdir()
            for j in range(1000): (sub/str(j)).touch()
        samples=[]
        db=sqlite3.connect(d/'data/meta.db')
        while True:
            t=time.monotonic()
            assert items('?path=docs')[0]['name']=='a.txt'
            samples.append((time.monotonic()-t)*1000)
            if len(samples)%10==0:
                n=db.execute("select count(*) from files where path like 'load/%' and dir=0").fetchone()[0]
                if n==100000: break
            assert time.monotonic()-start_time<300
            time.sleep(.05)
        p95=sorted(samples)[int(len(samples)*.95)]
        print(f'{n} files in {time.monotonic()-start_time:.1f}s, {len(samples)} listings p95 {p95:.1f} ms',flush=True)
        assert p95<500
        db.close()
    if '--large' in sys.argv:
        big=d/'big'
        with big.open('wb') as f:f.truncate(2**30+123); f.seek(-4,2); f.write(b'test')
        def upload(name):curl('-T',str(big),base+'/api/files?path='+name)
        def download():curl('-o',str(d/'out'),base+'/api/content?path=big')
        upload('big')
        with ThreadPoolExecutor(2) as pool:
            jobs=[pool.submit(upload,'second'),pool.submit(download)]
            for j in jobs:j.result()
        subprocess.run(['cmp',big,d/'out'],check=True)
        for name in ['big','second']:(d/'data/files/1'/name).unlink()
        print('concurrent 1 GiB + 123 B transfer passed',flush=True)
    if '--ui' in sys.argv:subprocess.run(['node','tests/ui.mjs',base],check=True)
    api('/api/logout','POST',status=204)
    api('',status=401)
with tempfile.TemporaryDirectory() as tmp:
    d=pathlib.Path(tmp)
    if '--defaults' in sys.argv:
        clean_env={k:v for k,v in os.environ.items() if not k.startswith('CLOUD_')}
        defaults=d/'defaults'
        defaults.mkdir()
        process=subprocess.Popen([binary],cwd=defaults,env=clean_env,stderr=subprocess.PIPE,text=True)
        for line in process.stderr:
            if 'address=127.0.0.1:8080' in line:break
        else:raise RuntimeError('default startup failed')
        try:
            secret=defaults/'data/initial-password'
            assert secret.stat().st_mode & 0o777==0o600
            auth=base64.b64encode(('admin:'+secret.read_text().strip()).encode()).decode()
            with urlopen(Request('http://127.0.0.1:8080/api/files',headers={'Authorization':'Basic '+auth})) as r:
                assert json.load(r)['items']==[]
            print('default config passed',flush=True)
        finally:stop()
    start(d/'data')
    try:run(d)
    finally:stop()
    if '--load' in sys.argv:sys.exit(0)
    subprocess.run([binary,'backup',d/'snapshot'],env=env,check=True)
    subprocess.run([binary,'verify-backup',d/'snapshot'],env=env,check=True)
    import shutil
    shutil.copytree(d/'snapshot',d/'restore')
    start(d/'restore')
    try:
        assert api('/api/content?path=docs/a.txt')==b'one'
        assert items('?view=favorites&tag=abc')
        print('restored files and metadata passed')
    finally:stop()
