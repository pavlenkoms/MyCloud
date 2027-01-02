"""Ephemeral CA and server certificates. Never change OS trust or DNS."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile

binary = Path("target/debug/cloud-server").absolute()
probe = Path("deploy/check-tls.py").absolute()
host = "mycloud.home.arpa"

with tempfile.TemporaryDirectory() as work:
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=work, capture_output=True, check=True)

    def issue(name, days):
        openssl("req","-new","-newkey","ec","-pkeyopt","ec_paramgen_curve:prime256v1",
                "-nodes","-subj","/CN="+host,"-keyout",name+".key","-out",name+".csr")
        validity = ["-days",str(days)] if days>0 else ["-not_before","20200101000000Z","-not_after","20210101000000Z"]
        openssl("x509","-req","-in",name+".csr","-CA","root.pem","-CAkey","root.key",
                "-CAcreateserial",*validity,"-extfile","leaf.cnf","-out",name+".pem")

    openssl("req","-x509","-newkey","rsa:2048","-nodes","-subj","/CN=Temporary MyCloud CA",
            "-days","180","-addext","basicConstraints=critical,CA:TRUE",
            "-addext","keyUsage=critical,keyCertSign,cRLSign","-keyout","root.key","-out","root.pem")
    Path(work,"leaf.cnf").write_text(f"subjectAltName=DNS:{host}\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n")
    issue("old", 10)
    issue("new", 90)
    issue("expired", -1)
    env = {k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_LISTEN="127.0.0.1:0", CLOUD_PASSWORD="synthetic-tls-password")
    for name in ("old", "new", "old", "expired"):
        env.update(CLOUD_TLS_CERT=name+".pem", CLOUD_TLS_KEY=name+".key")
        proc = subprocess.Popen([binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
        try:
            for line in proc.stderr:
                if "address=" in line:
                    port=line.strip().rsplit(":",1)[1]
                    break
            else:
                raise RuntimeError("no TLS listener")
            def verify(expected, *args):
                result=subprocess.run([sys.executable,probe,"--ca","root.pem","--address",
                                       "127.0.0.1","--port",port,*args],cwd=work,capture_output=True)
                assert result.returncode==expected,(result.stdout,result.stderr)
                return result.stderr.lower()
            if name=="expired":
                assert b"expired" in verify(2)
                continue
            assert b"mismatch" in verify(2,"--host","wrong.home.arpa")
            verify(1 if name=="old" else 0)
            verify(0,"--days","0")
            def curl(path,*args):
                return subprocess.check_output(["curl","--noproxy","*","-fsS","--max-time","6",
                    "--cacert","root.pem","--resolve",f"{host}:{port}:127.0.0.1",*args,
                    f"https://{host}:{port}"+path],cwd=work)
            assert b"MyCloud" in curl("/")
            result=curl("/api/login","-u","admin:"+env["CLOUD_PASSWORD"],"-X","POST","-H","X-Cloud: 1","-i","-c","cookie")
            assert b"; secure" in result.lower()
            assert b"multistatus" in curl("/remote.php/dav/files/admin/","-b","cookie","-X","PROPFIND")
        finally:
            proc.send_signal(signal.SIGINT)
            assert proc.wait(timeout=12)==0
    print("Private CA, renewal warning, replacement, rollback, expired and wrong hostname, secure cookies and DAV OK")
