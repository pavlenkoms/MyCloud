"""Isolated TLS reverse proxy, no changes to system nginx configuration."""
import os
from pathlib import Path
import signal
import socket
import subprocess as sp
import tempfile
import time

config = Path('docs/nginx.conf.example').read_text()
binary = Path('target/debug/cloud-server').absolute()
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    env = dict(os.environ, CLOUD_DATA=str(root / 'data'), CLOUD_LISTEN='127.0.0.1:0',
               CLOUD_PASSWORD='test-fixture-only', CLOUD_X_ACCEL='true')
    sp.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes',
            '-subj', '/CN=localhost', '-addext', 'subjectAltName=DNS:localhost',
            '-days', '1', '-keyout', 'key.pem', '-out', 'cert.pem'],
           cwd=root, check=True, stderr=sp.PIPE)
    server = sp.Popen([binary], env=env, cwd=root, stderr=sp.PIPE, text=True)
    nginx = None
    try:
        for line in server.stderr:
            if 'address=' in line:
                backend = line.strip().split('address=')[-1]
                break
        else:
            raise RuntimeError('server failed')
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        config = (config.replace('listen 443', f'listen 127.0.0.1:{port}')
                  .replace('cloud.example.org', 'localhost')
                  .replace('/etc/ssl/cloud/fullchain.pem', 'cert.pem')
                  .replace('/etc/ssl/cloud/privkey.pem', 'key.pem')
                  .replace('/srv/mycloud', str(root))
                  .replace('127.0.0.1:8080', backend))
        (root/'nginx.conf').write_text('''daemon off;
master_process off;
pid nginx.pid;
error_log stderr;
events {}
http {
access_log off;
client_body_temp_path body;
proxy_temp_path proxy;
fastcgi_temp_path fastcgi;
uwsgi_temp_path uwsgi;
scgi_temp_path scgi;
''' + config + '}')
        nginx = sp.Popen(['nginx', '-p', tmp+'/', '-c', 'nginx.conf', '-e', 'stderr'], cwd=root)
        for _ in range(50):
            with socket.socket() as sock:
                if sock.connect_ex(('127.0.0.1', port)) == 0:
                    break
            time.sleep(.1)
        def request(path, *args):
            return sp.check_output(['curl', '-4', '-sS', '--max-time', '10',
                                    '--cacert', str(root/'cert.pem'), *args,
                                    f'https://localhost:{port}'+path])
        auth = ['-u', 'admin:'+env['CLOUD_PASSWORD']]
        request('/api/files?path=hello.txt', '-f', *auth, '-H', 'X-Cloud: 1',
                '-X', 'PUT', '--data-binary', 'Hello MyCloud')
        assert request('/api/content?path=hello.txt', '-f', *auth) == b'Hello MyCloud'
        assert request('/api/content?path=hello.txt', '-f', *auth, '--range', '1-3') == b'ell'
        assert request('/_cloud/hello.txt', '-o', '/dev/null', '-w', '%{http_code}') == b'404'
        assert request('/api/content?path=hello.txt', '-o', '/dev/null', '-w', '%{http_code}') == b'401'
        print('TLS, X-Accel, Range, internal path and auth passed')
    finally:
        if nginx and nginx.poll() is None:
            nginx.terminate()
            nginx.wait(timeout=10)
        if server.poll() is None:
            server.send_signal(signal.SIGINT)
            server.wait(timeout=10)
