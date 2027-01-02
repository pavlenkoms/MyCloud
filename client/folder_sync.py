#!/usr/bin/env python3
"""One-shot owner-folder sync. Keep the private state directory outside the tree."""
import argparse
import base64
import fcntl
import getpass
import hashlib
import json
import os
from pathlib import Path
import tempfile
import shutil
from urllib.parse import urlencode, urlsplit
from urllib.request import build_opener, HTTPRedirectHandler, ProxyHandler, Request
from uuid import uuid4

BLOCK = 1024 * 1024


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def require(condition, reason="Файл изменился. Повторите синхронизацию"):
    if not condition:
        raise RuntimeError(reason)


def validate(name):
    require(all(p not in ("", ".", "..") and not p.endswith((".", " "))
                and not any(c in "\\:" or ord(c)<32 for c in p)
                for p in name.split("/")), "Недопустимый путь")
    return name


def digest(path):
    result = hashlib.sha256()
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW), "rb") as src:
        for chunk in iter(lambda: src.read(BLOCK), b""):
            result.update(chunk)
    return result.hexdigest()


class Client:
    def __init__(self, url, user, password, code=""):
        parts = urlsplit(url)
        require(parts.scheme == "https" or (parts.scheme == "http" and parts.hostname == "127.0.0.1"),
                "Для подключения требуется HTTPS")
        require(parts.hostname and not parts.username and not parts.query and not parts.fragment and parts.path in ("","/"))
        self.url = url.rstrip("/")
        self.user = user
        self.http = build_opener(ProxyHandler({}), NoRedirect())
        basic = base64.b64encode(f"{user}:{password}".encode()).decode()
        self.headers = {"Authorization":"Basic "+basic, "X-TOTP":code}
        with self.request("login","POST") as response:
            info = json.load(response)
            require(info["user"] == user)
            self.headers = {"Cookie":response.headers["Set-Cookie"].split(";")[0],
                            "X-CSRF-Token":info["csrf"]}

    def request(self, route, method="GET", body=None, headers=None, **query):
        if isinstance(body,dict):
            body=json.dumps(body).encode()
        url=self.url+"/api/"+route+"?"+urlencode(query)
        req=Request(url, method=method, data=body, headers={"X-Cloud":"1",**self.headers,**(headers or {})})
        return self.http.open(req, timeout=300)

    def call(self, *args, **kwargs):
        with self.request(*args, **kwargs) as response:
            return json.loads(response.read() or b"null")

    def snapshot(self, folder):
        items={}
        cursor=""
        while True:
            page=self.call("changes",cursor=cursor,limit=200)
            for item in page["items"]:
                items.pop(item["id"],None)
                if not item.get("deleted") and (item["path"]==folder or item["path"].startswith(folder+"/")):
                    items[item["id"]]=item
            cursor=page["cursor"]
            if not page["more"]:
                break
        root=next((v for v in items.values() if v["path"]==folder and v["dir"]),None)
        require(root,"Удалённая папка недоступна")
        return root["id"], {validate(v["path"][len(folder)+1:]):v for v in items.values() if v!=root}

    def upload(self, path, local, sha, revision):
        with os.fdopen(os.open(local,os.O_RDONLY | os.O_NOFOLLOW),"rb") as src:
            spec=dict(size=os.fstat(src.fileno()).st_size,sha256=sha,revision=revision)
            key=self.call("uploads","POST",spec,path=path)["upload"]
            headers={"Upload-Id":key}
            offset=0
            for block in iter(lambda:src.read(BLOCK),b""):
                offset=self.call("uploads","PATCH",block,{**headers,"Upload-Offset":str(offset)})["offset"]
            require(self.call("uploads/complete","POST",headers=headers)["complete"])

    def revision(self,path):
        return self.call("sync/file",path=path)["revision"]

    def download(self,path,revision,dest):
        require(self.revision(path)==revision)
        sha=hashlib.sha256()
        with self.request("content",path=path,download="true") as response:
            for block in iter(lambda:response.read(BLOCK),b""):
                dest.write(block)
                sha.update(block)
        dest.flush()
        os.fsync(dest.fileno())
        require(self.revision(path)==revision)
        return sha.hexdigest()


def scan(root):
    files={}
    blocked=set()
    def visit(folder):
        for entry in folder.iterdir():
            name=validate(entry.relative_to(root).as_posix())
            if entry.is_symlink():
                blocked.add(name)
            elif entry.is_dir():
                visit(entry)
            elif entry.is_file():
                files[name]=digest(entry)
            else:
                blocked.add(name)
    visit(root)
    return files,blocked


def reconcile(client, local, folder, state, policy):
    require(policy in ("keep","trash"))
    folder=validate(folder)
    require(folder.split("/")[0]!="archive","Архив доступен только для чтения")
    require(not local.is_symlink() and not state.is_symlink())
    local=local.resolve(strict=True)
    state=state.resolve()
    require(local!=state and local not in state.parents and state not in local.parents,
            "Храните состояние вне папки синхронизации")
    state.mkdir(mode=0o700,parents=True,exist_ok=True)
    require(state.stat().st_dev==local.stat().st_dev and state.stat().st_mode & 0o077 == 0,
            "Нужен закрытый каталог на том же диске")
    with (state/"lock").open("a") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        _sync(client,local,folder,state,policy)


def _sync(client,local,folder,state,policy):
    root_id,remote=client.snapshot(folder)
    scope=[client.url,client.user,folder,root_id,str(local),local.stat().st_ino]
    manifest=state/"baseline.json"
    previous={}
    if manifest.exists():
        saved=json.loads(manifest.read_text())
        require(saved["scope"]==scope,"Изменилась папка или учётная запись")
        previous=saved["files"]
    files,blocked=scan(local)
    baseline={}
    def safe(name):
        p=local
        for part in validate(name).split("/"):
            p=p/part
            require(not p.is_symlink(),"Символьная ссылка")
        return p

    def send(name,sha,expected):
        path=folder+"/"+name
        for parent in reversed(Path(name).parents):
            if parent==Path("."):
                continue
            key=parent.as_posix()
            if key not in remote:
                client.call("files","POST",path=folder+"/"+key)
                remote[key]={"dir":True}
            require(remote[key]["dir"])
        client.upload(path,safe(name),sha,expected)
        rev=client.revision(path)
        # A concurrent write may have landed after our completion response.
        with tempfile.TemporaryFile(dir=state) as copy:
            require(client.download(path,rev,copy)==sha)
        baseline[name]=[sha,rev]

    def retire(name,sha):
        path=safe(name)
        require(digest(path)==sha)
        # Save both the old bytes and their original relative name outside sync.
        target=state/("saved-"+uuid4().hex)
        with target.with_suffix(".json").open("x") as info:
            json.dump({"path":name,"sha256":sha},info)
            info.flush()
            os.fsync(info.fileno())
        os.rename(path,target)
        require(digest(target)==sha)

    for name in sorted(set(previous)|set(files)|set(remote)):
        if any(name==b or name.startswith(b+"/") for b in blocked):
            if name in previous:
                baseline[name]=previous[name]
            continue
        entry=remote.get(name)
        path=folder+"/"+name
        here=safe(name)
        if entry and entry["dir"]:
            here.mkdir(parents=True,exist_ok=True)
            continue
        require(not here.is_dir(),"Конфликт имён файла и папки")
        sha=files.get(name)
        rev=entry["revision"] if entry else None
        old,base=previous.get(name,[None,None])
        if sha is None and rev is None:
            continue
        if not rev:
            if old and sha==old and policy=="trash":
                require(client.revision(path)=="absent")
                retire(name,sha)
            else:
                send(name,sha,"absent")
        elif rev==base and sha==old:
            baseline[name]=[sha,rev]
        elif rev==base and sha:
            send(name,sha,rev)
        elif rev==base and policy=="trash":
            require(not here.exists())
            client.call("sync/file","DELETE",headers={"X-Cloud-Revision":rev},path=path)
        else:
            with tempfile.NamedTemporaryFile(dir=state) as tmp:
                incoming=client.download(path,rev,tmp)
                if incoming!=sha:
                    if sha and sha!=old:
                        other=(Path(name).parent/("conflict-"+sha)).as_posix()
                        require(other!=name)
                        conflict=safe(other)
                        if not conflict.exists():
                            with tempfile.NamedTemporaryFile(dir=state) as saved:
                                with os.fdopen(os.open(here,os.O_RDONLY|os.O_NOFOLLOW),"rb") as source:
                                    shutil.copyfileobj(source,saved,BLOCK)
                                saved.flush()
                                os.fsync(saved.fileno())
                                require(digest(Path(saved.name))==sha)
                                os.link(saved.name,conflict)
                        require(digest(conflict)==sha)
                        if other not in remote:
                            send(other,sha,"absent")
                        else:
                            with tempfile.TemporaryFile(dir=state) as check:
                                require(client.download(folder+"/"+other,remote[other]["revision"],check)==sha)
                    if sha:
                        retire(name,sha)
                    here.parent.mkdir(parents=True,exist_ok=True)
                    os.link(tmp.name,here)
                baseline[name]=[incoming,rev]
    with tempfile.NamedTemporaryFile(dir=state,mode="w",delete=False) as tmp:
        json.dump({"scope":scope,"files":baseline},tmp)
        tmp.flush()
        os.fsync(tmp.fileno())
    os.replace(tmp.name,manifest)
    directory=os.open(state,os.O_RDONLY|os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


if __name__=="__main__":
    parser=argparse.ArgumentParser(description="Синхронизация личной папки")
    parser.add_argument("local",type=Path)
    parser.add_argument("folder")
    parser.add_argument("--state",required=True,type=Path)
    parser.add_argument("--delete",required=True,choices=["keep","trash"])
    parser.add_argument("--user",required=True)
    parser.add_argument("--url",default="https://mycloud.home.arpa:8788")
    parser.add_argument("--totp",action="store_true")
    args=parser.parse_args()
    client=Client(args.url,args.user,getpass.getpass("Пароль: "),getpass.getpass("Код: ") if args.totp else "")
    try:
        reconcile(client,args.local,args.folder,args.state,args.delete)
    finally:
        client.call("logout","POST")
