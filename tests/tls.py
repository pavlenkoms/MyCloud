"""Standalone rustls on loopback. Private test keys live only in a temporary directory."""
import os, signal, socket, subprocess, tempfile
from pathlib import Path

binary=Path("target/debug/cloud-server").absolute()
with tempfile.TemporaryDirectory() as work:
    env={k:v for k,v in os.environ.items() if not k.startswith("CLOUD_")}
    env.update(CLOUD_LISTEN="127.0.0.1:0",CLOUD_PASSWORD="fake-test-password",CLOUD_TLS_CERT="cert.pem")
    subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-nodes","-subj","/CN=localhost",
                    "-addext","subjectAltName=DNS:localhost","-days","1","-keyout","key.pem","-out","cert.pem"],
                   check=True,stderr=subprocess.PIPE,cwd=work)
    for extra in ({},{"CLOUD_TLS_KEY":"cert.pem"}):
        bad=subprocess.run([binary],cwd=work,env={**env,**extra},capture_output=True,timeout=5)
        assert bad.returncode!=0 and b"address=" not in bad.stderr
    env["CLOUD_TLS_KEY"]="key.pem"
    proc=subprocess.Popen([binary],cwd=work,env=env,stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if "address=" in line:
                port=int(line.strip().rsplit(":",1)[1])
                break
        else: raise RuntimeError("no TLS listener")
        def curl(path,*args):
            return subprocess.check_output(["curl","-4","--noproxy","*","-fsS","--max-time","5",
                "--cacert","cert.pem",*args,f"https://localhost:{port}"+path],cwd=work)
        with socket.create_connection(("127.0.0.1",port)):
            assert b"MyCloud" in curl("/")
            result=curl("/api/login","-u","admin:"+env["CLOUD_PASSWORD"],"-X","POST","-H","X-Cloud: 1","-i","-c","cookie")
            assert b"; secure" in result.lower()
            assert b'"user":"admin"' in curl("/api/session","-b","cookie")
            assert b"multistatus" in curl("/remote.php/dav/files/admin/","-b","cookie","-X","PROPFIND")
        print("rustls HTTPS, validation, secure cookie, concurrent handshakes and DAV OK")
    finally:
        proc.send_signal(signal.SIGINT)
        assert proc.wait(timeout=10)==0
