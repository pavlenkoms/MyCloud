"""Loopback OAuth authorization-code flow and LDAPv3 simple-bind test doubles."""
import base64, hashlib, http.cookiejar, json, os, signal, socketserver, subprocess, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.request import build_opener, HTTPCookieProcessor, Request
from urllib.parse import urlparse, parse_qs
from urllib.error import HTTPError

class OAuth(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def output(self, obj):
        self.send_response(200)
        self.send_header('Content-Type','application/json')
        self.end_headers()
        self.wfile.write(json.dumps(obj).encode())
    def do_GET(self):
        if self.path.startswith('/auth?'):
            q=parse_qs(urlparse(self.path).query)
            assert q['client_id']==['test'] and q['code_challenge_method']==['S256']
            self.server.challenge=q['code_challenge'][0]
            self.server.callback=q['redirect_uri'][0]+'?code=example&state='+q['state'][0]
            self.send_response(302)
            self.send_header('Location',self.server.callback)
            self.end_headers()
        else:
            assert self.path=='/me' and self.headers['Authorization']=='Bearer fixture'
            self.output({'sub': self.server.subject})
    def do_POST(self):
        assert self.path=='/token' and self.headers['Authorization']=='Basic '+base64.b64encode(b'test:secret').decode()
        q=parse_qs(self.rfile.read(int(self.headers['content-length'])).decode())
        assert q['code']==['example'] and q['grant_type']==['authorization_code']
        digest=hashlib.sha256(q['code_verifier'][0].encode()).digest()
        assert base64.urlsafe_b64encode(digest).decode().rstrip('=')==self.server.challenge
        self.output({'access_token':'fixture'})

class LDAP(socketserver.StreamRequestHandler):
    def handle(self):
        header=self.rfile.read(2)
        if not header: return
        msg=self.rfile.read(header[1])
        assert msg[0:2]==b'\x02\x01' and msg[3]==0x60
        valid=b'CN=Test,DC=local' in msg and msg.endswith(b'\x80\x06abcdef')
        self.wfile.write(b'\x30\x0c'+msg[:3]+b'\x61\x07\x0a\x01'+bytes([0 if valid else 49])+b'\x04\x00\x04\x00')

def call(client,path,credentials=None,expected=200,payload=None,headers=None):
    req=Request(base+path,headers={'X-Cloud':'1',**(headers or {})})
    if credentials:
        req.add_header('Authorization','Basic '+base64.b64encode(credentials.encode()).decode())
    if credentials or payload: req.data=json.dumps(payload).encode()
    try: resp=client.open(req,timeout=12)
    except HTTPError as exc: resp=exc
    with resp:
        assert resp.status==expected,(path,resp.status,resp.read()[:180])
        if resp.headers.get_content_type()=='application/json': return json.load(resp)

def client():
    return build_opener(HTTPCookieProcessor(http.cookiejar.CookieJar()))

with tempfile.TemporaryDirectory() as work, ThreadingHTTPServer(('127.0.0.1',0),OAuth) as oauth, socketserver.ThreadingTCPServer(('127.0.0.1',0),LDAP) as ldap:
    import socket
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0))
        listen='127.0.0.1:'+str(sock.getsockname()[1])
    base='http://'+listen
    provider='http://127.0.0.1:'+str(oauth.server_port)
    conf=Path(work)/'providers.json'
    conf.write_text(json.dumps(dict(oauth=dict(authorize=provider+'/auth',token=provider+'/token',userinfo=provider+'/me',callback=base+'/api/oauth/callback',client_id='test',client_secret='secret',scope='profile',subjects={'42':'alice','43':'admin'}),ldap=dict(url='ldap://127.0.0.1:'+str(ldap.server_address[1]),identities={'alice':'CN=Test,DC=local'}))))
    for service in [oauth,ldap]:threading.Thread(target=service.serve_forever,daemon=True).start()
    proc=subprocess.Popen([Path('target/debug/cloud-server').absolute()],cwd=work,env=dict(os.environ,CLOUD_DATA=work+'/data',CLOUD_LISTEN=listen,CLOUD_PASSWORD='fixture-only-admin',CLOUD_PROVIDERS=str(conf)),stderr=subprocess.PIPE,text=True)
    try:
        for line in proc.stderr:
            if 'address=' in line:break
        else: raise RuntimeError('No listener')
        admin=client()
        csrf=call(admin,'/api/login','admin:fixture-only-admin')['csrf']
        call(admin,'/api/users',payload={'name':'alice','password':'test-user-only'},expected=201,headers={'X-CSRF-Token':csrf})
        oauth.subject='42'
        c=client()
        call(c,'/api/oauth/start')
        assert call(c,'/api/session')['user']=='alice'
        call(c,oauth.callback[len(base):],expected=401)
        oauth.subject='43'
        call(client(),'/api/oauth/start',expected=401)
        call(client(),'/api/oauth/callback?state=bad&code=x',expected=401)
        print('OAuth callback, PKCE, replay, state and admin exclusion OK')
        directory=client()
        assert call(directory,'/api/ldap','alice:abcdef')['user']=='alice'
        call(client(),'/api/ldap','alice:incorrect',401)
        call(client(),'/api/ldap','alice:',401)
        print('LDAP bind, invalid and empty passwords OK')
        promote=Request(base+'/api/users', method='PATCH', headers={'X-Cloud':'1','X-CSRF-Token':csrf},
                        data=json.dumps(dict(id=2,admin=True)).encode())
        with admin.open(promote,timeout=10) as response:
            assert response.status==204
        for prior in (directory,c):
            assert not call(prior,'/api/session')['admin']
            call(prior,'/api/users',expected=403)
        call(client(),'/api/ldap','alice:abcdef',401)
        oauth.subject='42'
        call(client(),'/api/oauth/start',expected=401)
        assert call(client(),'/api/login','alice:test-user-only')['admin']
        print('Existing provider sessions stayed unprivileged after promotion. Local login gained admin.')
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
        for service in [oauth,ldap]: service.shutdown()
