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
    delegated=call("/api/shares",headers=a)["items"][0]
    assert delegated["path"]=="" and delegated["grant"]==g and len(delegated["entries"])==1
    assert delegated["entries"][0]["user"]=="bob" and "team/" not in str(delegated)
    assert not call("/api/shares",headers=b)["items"]
    assert len(call("/api/shares?kind=user&q=BOB",headers=owner)["items"][0]["entries"])==2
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
    permanent=call("/api/share?path=team/note.txt","POST",owner,{"seconds":0})
    assert permanent["expires"] is None
    assert call(permanent["url"])==b"modified"
    assert any(item["path"]=="team/note.txt" for item in call("/api/files?view=shared",headers=owner)["items"])
    call("/api/share?path=team/note.txt","DELETE",owner)
    call(permanent["url"],expected=404)
    default=call("/api/share?path=team/note.txt","POST",owner,{})
    assert abs(default["expires"]-time.time()-86400)<10
    print("Permanent link, listing, manual revocation and default TTL OK")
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
    assert "sharing" not in call(folder,headers=owner)["items"][0]
    print("password, rotation, preview-only, expiration OK")
    req=call("/api/share?path=team","POST",owner,{"request":True,"seconds":0,"max_bytes":10,"types":["txt"],"password":password})["url"]
    assert b'note.txt' not in call(req)
    status=next(i for i in call("/api/files",headers=owner)["items"] if i["name"]=="team")["sharing"]
    assert status["request"] and status["link"] and status["group"] and status["remaining"] is None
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

    call(folder+"/nested","POST",owner,expected=201)
    call(folder+"/nested/a%26b.txt","PUT",owner,b"nested",201)
    public = call("/api/share?path=team","POST",owner,{"password":password,"seconds":0})["url"]
    guest = basic("guest")
    call(public,expected=401)
    call(public+"?path=nested/a%26b.txt",expected=401)
    page=call(public,headers=guest)
    assert b'nested' in page and b'outside' not in page and b'team/nested' not in page
    assert b'a&amp;b.txt' in call(public+"?path=nested",headers=guest)
    assert call(public+"?path=nested/a%26b.txt",headers=guest)==b"nested"
    call(public+"?path=../outside.txt",headers=guest,expected=400)
    call(public+"?path=note.txt","PUT",guest,b"bad",403)
    assert b'outside' not in call(public+"?view=all",headers=guest)
    call("/api/share?path=team","DELETE",owner)
    call(public+"?path=nested/a%26b.txt",headers=guest,expected=404)
    print("Folder link, nested downloads, password, escaping, scope and revocation OK")
    archive="/api/files?path=archive"
    call(archive,"POST",owner,expected=201)
    call(archive+"/sample.txt","PUT",owner,b"archive-data",201)
    Path(work,"data",".archive-ro").touch()
    for rights in (3,5,7):
        call("/api/grants?path=archive","POST",owner,{"user":"alice","rights":rights},403)
    call("/api/share?path=archive","POST",owner,{"request":True},403)
    url=call("/api/share?path=archive","POST",owner,{})["url"]
    assert call(url+"?path=sample.txt")==b"archive-data"
    assert call("/api/share?path=archive",headers=owner)["url"]==url
    call("/api/share?path=archive",headers=a,expected=404)
    overview=call("/api/shares?limit=1",headers=owner)
    assert overview["more"] and len(overview["items"])==1
    assert call("/api/shares?offset=1&limit=1",headers=owner)["items"]!=overview["items"]
    assert call("/api/shares?kind=link",headers=owner)["total"]==1
    assert call("/api/shares?kind=group",headers=owner)["total"]==1
    assert url.split("/")[-1] not in str(overview)
    call("/api/shares?path=team&id="+str(overview["items"][0]["id"]),"DELETE",owner,expected=403)
    for target,receiver in [({"user":"alice"},a),({"group":"team"},b)]:
        key=call("/api/grants?path=archive","POST",owner,dict(target,rights=1))["id"]
        assert any(item["grant"]==key for item in call("/api/received",headers=receiver))
        query="?grant="+str(key)+"&path=sample.txt"
        assert call("/api/content"+query,headers=receiver)==b"archive-data"
        call("/api/files"+query,"PUT",receiver,b"bad",403)
        call("/api/grants?id="+str(key),"DELETE",owner,expected=204)
        call("/api/content"+query,headers=receiver,expected=403)
    print("Archive explicit links and grants read-only OK")
    temp=call("/api/share?path=outside.txt","POST",owner,{"seconds":0})["url"]
    key=call("/api/grants?path=outside.txt","POST",owner,{"user":"alice","rights":1})["id"]
    resource=call("/api/shares?q=outside.txt",headers=owner)["items"][0]
    clear="/api/shares?path=outside.txt&id="+str(resource["id"])
    call(clear,"DELETE",a,expected=404)
    call(clear,"DELETE",{**owner,"X-CSRF-Token":"wrong"},expected=403)
    call(clear,"DELETE",owner,expected=204)
    call(temp,expected=404)
    call("/api/content?grant="+str(key),headers=a,expected=403)
    assert call("/api/content?path=outside.txt",headers=owner)==b"private"
    assert call(url+"?path=sample.txt")==b"archive-data"
    print("Sharing overview, filters, ownership, delegation, copy and revoke all OK")
    for path in ("hidden.scope","hidden.scope/visible","hidden.scope/visible/nested"):
        call("/api/files?path="+path,"POST",owner,expected=201)
    file="/api/files?path=hidden.scope/visible/nested/leaf.txt"
    call(file,"PUT",owner,b"fixture",201)
    call(file,"PATCH",owner,{"tags":["owner-label"]},204)
    grant=call("/api/grants?path=hidden.scope/visible","POST",owner,{"user":"alice","rights":1})["id"]
    listing=f"/api/files?grant={grant}&path=nested"
    for query in ("q=hidden.scope","kind=scope%25","q=hidden.scope&offset=2"):
        assert call(listing+"&"+query,headers=a)["total"]==0
    for tag in ("owner-label","unknown"):
        call(listing+"&tag="+tag,headers=a,expected=403)
    assert call(listing+"&q=leaf&kind=txt",headers=a)["total"]==1
    assert call("/api/files?path=hidden.scope/visible/nested&tag=owner-label",headers=owner)["total"]==1
    call("/api/grants?id="+str(grant),"DELETE",owner,expected=204)
    call("/api/files?path=hidden.scope","DELETE",owner,expected=204)
    print("Shared filters exclude private ancestors and owner tags OK")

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
        if os.getenv("SHARING_UI"):
            subprocess.run(["node","tests/sharing.mjs",auth.base],check=True)
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
