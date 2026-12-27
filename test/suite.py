"""python3 -I test/suite.py .tmp/baude-daemon. No installed apps or real feed."""
import base64, hashlib, http.server, json, os, pathlib, plistlib, subprocess, sys, tempfile, threading
from functools import partial
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from signing import signed

mac = sys.platform == 'darwin'
target = 'aarch64-apple-darwin' if mac else 'x86_64-unknown-linux-gnu'
seed = os.urandom(32)
encode = lambda data: base64.b64encode(data).decode()
daemon = Path(sys.argv[1]).resolve()

def publish(version, bad=''):
    app = folder / ('Record Blood.app' if mac else 'baude-blood-linux-x86_64')
    exe = app / ('Contents/MacOS/Record Blood' if mac else 'bin/record-blood')
    exe.parent.mkdir(parents=True, exist_ok=True)
    exe.write_text('#!/bin/sh\necho '+version+'\n')
    exe.chmod(0o755)
    if mac:
        (app/'Contents/Info.plist').write_bytes(plistlib.dumps(dict(CFBundleShortVersionString=version)))
    else:
        (app/'release.json').write_text(json.dumps(dict(release=version)))
    archive = folder/'archive'
    if archive.exists(): archive.unlink()
    subprocess.run(['ditto','-c','-k','--keepParent',app,archive] if mac else
                   ['tar','-czf',archive,'-C',folder,app.name],check=True)
    data = archive.read_bytes()
    size = len(data)+(bad=='size')
    sha = '0'*64 if bad=='sha' else hashlib.sha256(data).hexdigest()
    message = f'baude app 1\nrecord-blood\n{target}\n1\n{version}\narchive\n{size}\n{sha}\n\n\n\n'
    key, sig = signed(seed, message.encode())
    env['BAUDE_SUITE_KEY'] = encode(key)
    row = dict(app='record-blood',target=target,versionCode=1,versionName=version,file='archive',
               size=size,sha256=sha,sig=encode(sig),notes='changed' if bad=='sig' else '')
    (folder/'apps.json').write_text(json.dumps(dict(apps=[row])))

def suite(*args, fail=False):
    p = subprocess.run([daemon,'suite',*args],env=env,cwd=home,capture_output=True,text=True)
    assert bool(p.returncode)==fail, (args,p.stdout,p.stderr)
    return p.stdout

with tempfile.TemporaryDirectory() as d:
    folder = Path(d)/'feed'
    folder.mkdir()
    home = Path(d)/"test user's home"
    cmd = home/'.local/bin/record-blood'
    cmd.parent.mkdir(parents=True)
    cmd.write_text('keep')
    server = http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=str(folder)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    env = dict(HOME=str(home),PATH='/usr/bin:/bin',BAUDE_SUITE_TEST='1',
               BAUDE_SUITE_FEED=f'http://127.0.0.1:{server.server_port}/apps.json')
    publish('1.0')
    suite('install','record')
    assert Path(str(cmd)+'.before-baude').read_text()=='keep'
    for bad in ['sig','size','sha']:
        publish('1.1',bad)
        suite('update','record',fail=True)
        assert subprocess.check_output([cmd],env=env).strip()==b'1.0'
    publish('1.1')
    suite('update','record-blood')
    cmd.unlink()
    assert 'record-blood 1.1' in suite('list')
    assert subprocess.check_output([cmd],env=env).strip()==b'1.1'
    desktop = home/'.local/share/applications/dev.baude.Record.desktop'
    if not mac: assert 'X-Baude-Version=1.1' in desktop.read_text()
    suite('remove','host',fail=True)
    suite('remove','record')
    assert not cmd.exists() and not desktop.exists()
    assert 'record-blood absent' in suite('list')
    server.shutdown()
    print('suite passed')
