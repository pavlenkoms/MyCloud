import os, tempfile, subprocess, signal, time
from pathlib import Path
import auth
from auth import call, login, password, basic

def run():
    owner=login("admin")
    for user in ["alice","bob"]:
        call("/api/users","POST",owner,{"name":user,"password":password},201)
    a,b=login("alice"),login("bob")
    folder="/api/files?path=team"
    call(folder,"POST",owner,expected=201)
    call(folder+"/note.txt","PUT",owner,b"original",201)
    call("/api/files?path=outside.txt","PUT",owner,b"private",201)
    assert not call("/api/received",headers=a)
    g=call("/api/grants?path=team/note.txt","POST",owner,{"user":"alice","rights":5})["id"]
    url="/api/content?grant="+str(g)
    assert call(url,headers=a)==b"original"
    call(url,headers=b,expected=403)
    call("/api/files?grant="+str(g),"PUT",a,b"bad",403)
    call("/api/grants?grant="+str(g),"POST",a,{"user":"bob","rights":3},403)
    child=call("/api/grants?grant="+str(g),"POST",a,{"user":"bob","rights":1})["id"]
    assert call("/api/content?grant="+str(child),headers=b)==b"original"
    call("/api/grants?id="+str(g),"DELETE",owner,expected=204)
    call(url,headers=a,expected=403)
    call("/api/content?grant="+str(child),headers=b,expected=403)
    print("read, denied write, delegation, cascade revocation OK")
    member={"group":"team","user":"alice"}
    call("/api/groups","POST",owner,member,204)
    def grant(rights):
        return str(call("/api/grants?path=team","POST",owner,{"group":"team","rights":rights})["id"])
    key=grant(3)
    assert call("/api/received",headers=a)[0]["grant"]==int(key)
    assert call("/api/files?grant="+key,headers=a)["items"][0]["path"]=="note.txt"
    call("/api/files?grant="+key+"&path=note.txt","PUT",a,b"modified",204)
    assert call("/api/content?path=team/note.txt",headers=owner)==b"modified"
    for path in ["files?view=all","share?path=note.txt","versions?path=note.txt","content?path=note.txt&zip=true","zip?x=1"]:
        call("/api/"+path+"&grant="+key,headers=a,expected=403)
    call("/api/content?path=../outside.txt&grant="+key,headers=a,expected=400)
    call("/api/content?path=note.txt&grant="+key,headers=b,expected=403)
    other={"group":"team","user":"bob"}
    call("/api/groups","POST",owner,other,204)
    assert call("/api/received",headers=b)[0]["rights"]==3
    assert call("/api/content?path=note.txt&grant="+key,headers=b)==b"modified"
    old=key
    key=grant(1)
    call("/api/files?grant="+old,headers=a,expected=403)
    call("/api/files?grant="+key+"&path=note.txt","PUT",a,b"bad",403)
    for subject in [a,b]:
        received=call("/api/received",headers=subject)
        assert received[0]["rights"]==1 and received[0]["grant"]==int(key)
        call("/api/files?grant="+key+"&path=note.txt","PUT",subject,b"bad",403)
    call("/api/groups","DELETE",owner,member,204)
    assert call("/api/content?path=note.txt&grant="+key,headers=b)==b"modified"
    call("/api/files?grant="+key,headers=a,expected=403)
    assert not call("/api/received",headers=a)
    print("group folder permissions, scope and membership OK")
    def link(options):
        return call("/api/share?path=team/note.txt","POST",owner,options)["url"]
    url=link({"password":password})
    call(url,expected=401)
    call(url,headers=basic("guest","bad"),expected=401)
    assert call(url,headers=basic("guest"))==b"modified"
    limited=link({"no_download":True})
    call(url,expected=404)
    assert b"modified" not in call(limited)
    call(limited+"?download=true",expected=403)
    short=link({"seconds":1})
    time.sleep(1.2)
    call(short,expected=404)
    print("password, rotation, preview-only, expiration OK")
    req=call("/api/share?path=team","POST",owner,{"request":True,"max_bytes":10,"types":["txt"],"password":password})["url"]
    assert b'note.txt' not in call(req)
    endpoint=req.replace("/request/","/s/")
    guest=basic("guest")
    call(endpoint,headers=guest,expected=403)
    for name,payload,status in [('a.png',b'wrong',415),('a.txt',b'x'*11,413),('a.txt',b'\0',415),('sub/x.txt',b'x',400),('note.txt',b'new',201)]:
        call(endpoint+"?path="+name,"PUT",guest,payload,status)
    assert call("/api/content?path=team/note.txt",headers=owner)==b"modified"
    files=call(folder,headers=owner)["items"]
    assert len(files)==2
    new=next(f["path"] for f in files if f["name"].endswith("-note.txt"))
    assert call("/api/content?path="+new,headers=owner)==b"new"
    call("/api/share?path=team","DELETE",owner)
    call(endpoint+"?path=x.txt","PUT",guest,b"abc",404)
    print("upload only, limits, collision, anonymous isolation, revoke OK")

with tempfile.TemporaryDirectory() as work:
    env=dict(os.environ,CLOUD_DATA=work+"/data",CLOUD_LISTEN="127.0.0.1:0",CLOUD_PASSWORD=password)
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
