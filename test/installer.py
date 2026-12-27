"""Run install.sh against a freshly signed host under an empty HOME."""
import base64, hashlib, http.server, json, os, shutil, subprocess, sys, tarfile, tempfile, threading
from functools import partial
from pathlib import Path
src = Path(__file__).resolve().parents[1]
sys.path.insert(0,str(src/'test'))
from signing import signed

target = 'aarch64-apple-darwin' if sys.platform == 'darwin' else 'x86_64-unknown-linux-gnu'
with tempfile.TemporaryDirectory() as d:
    home = Path(d)/'empty home'
    home.mkdir()
    folder = Path(d)/'feed'
    host = folder/'host-blood'
    (host/'bin').mkdir(parents=True)
    shutil.copy(sys.argv[1],host/'bin/baude-daemon')
    (host/'release.json').write_text(json.dumps(dict(release='2.3.4',app='host-blood',target=target,code=99)))
    archive = folder/'host.tar.gz'
    with tarfile.open(archive, 'w:gz') as t: t.add(host,host.name)
    server = http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=str(folder)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    url = f'http://127.0.0.1:{server.server_port}/'
    data = archive.read_bytes()
    size = len(data)
    sha = hashlib.sha256(data).hexdigest()
    message = f'baude app 1\nhost-blood\n{target}\n99\n2.3.4\n{url}host.tar.gz\n{size}\n{sha}\n\n\n\n'
    seed = os.urandom(32)
    key, sig = signed(seed,message.encode())
    env = dict(HOME=str(home),PATH='/usr/bin:/bin',SHELL='/bin/sh',BAUDE_SUITE_TEST='1',BAUDE_SUITE_FEED=url+'apps.json',
               BAUDE_SUITE_KEY=base64.b64encode(key).decode())
    row = dict(app='host-blood',target=target,versionCode=99,versionName='2.3.4',file=url+'host.tar.gz',
               size=size,sha256=sha,sig=base64.b64encode(sig).decode())
    (folder/'apps.json').write_text(json.dumps(dict(apps=[row])))
    script = src/'install.sh'
    # Leave TMPDIR nonexistent: a failed inspection must precede even mktemp.
    paths = ['.local/bin', '.local/share/baude-blood/record-blood/current']
    paths += ['Applications', 'System/Applications'] if sys.platform == 'darwin' else ['.local/share/applications']
    for path in paths:
        with tempfile.TemporaryDirectory() as isolated:
            blocked = Path(isolated)/path
            blocked.mkdir(parents=True)
            blocked.chmod(0)
            try:
                denied = dict(env,HOME=isolated,TMPDIR=str(Path(isolated)/'missing'))
                p = subprocess.run(['sh',script],env=denied,cwd=isolated,capture_output=True)
                assert p.returncode and ('Cannot inspect '+str(blocked)).encode() in p.stderr, (path,p.stderr)
                assert not (Path(isolated)/'.profile').exists()
            finally:
                blocked.chmod(0o700)
    opts = ['--parts','host'] if sys.platform == 'darwin' else []
    subprocess.run(['sh',script,*opts],env=env,cwd=home,check=True)
    live = home/'.local/share/baude-blood/host-blood/current/bin/baude-daemon'
    assert live.is_file()
    before = live.stat().st_ino
    again = subprocess.check_output(['sh','-s','--',*opts],input=script.read_bytes(),env=env,cwd=home)
    assert b'host-blood already the newest known (2.3.4)' in again, again
    archive.write_bytes(b'!'+data[1:])
    p = subprocess.run(['sh','-s','--',*opts],input=script.read_bytes(),env=env,cwd=home,capture_output=True)
    assert p.returncode and b'checksum failed' in p.stderr, p
    assert live.stat().st_ino==before
    assert (home/'.profile').read_text().count('# Baude commands') == 1
    if sys.platform != 'darwin':
        p = subprocess.run(['sh',script,'--parts','emission'],env=env,cwd=home,capture_output=True)
        assert p.returncode and b'needs macOS' in p.stderr
    archive.write_bytes(data)
    with tempfile.TemporaryDirectory() as occupied:
        cmd=Path(occupied)/'.local/bin/baude'
        cmd.parent.mkdir(parents=True)
        cmd.write_text('keep this command')
        subprocess.run(['sh',script,'--parts','host'],env=dict(env,HOME=occupied),cwd=occupied,check=True)
        assert Path(str(cmd)+'.before-baude').read_text() == 'keep this command'
    if sys.platform == 'darwin':
        import plistlib
        app = folder/'Record Blood.app'
        exe = app/'Contents/MacOS/Record Blood'
        exe.parent.mkdir(parents=True)
        exe.write_text('#!/bin/sh\nexit 0\n')
        exe.chmod(0o755)
        (app/'Contents/Info.plist').write_bytes(plistlib.dumps(dict(
            CFBundleShortVersionString='2.3.4', CFBundleIdentifier='dev.baude.Record.Blood')))
        record = folder/'record.zip'
        subprocess.run(['ditto','-c','-k','--keepParent',app,record],check=True)
        sha = hashlib.sha256(record.read_bytes()).hexdigest()
        size = record.stat().st_size
        message = f'baude app 1\nrecord-blood\n{target}\n99\n2.3.4\nrecord.zip\n{size}\n{sha}\n\n\n\n'
        _, sig = signed(seed,message.encode())
        part = dict(row,app='record-blood',file='record.zip',size=size,sha256=sha,sig=base64.b64encode(sig).decode())
        (folder/'apps.json').write_text(json.dumps(dict(apps=[row,part])))
        other = home/'Applications/Record Blood.app'
        other.mkdir(parents=True)
        (other/'keep').write_text('previous app')
        subprocess.run(['sh',script,'--parts','record'],env=env,cwd=home,check=True)
        assert (Path(str(other)+'.before-baude')/'keep').read_text() == 'previous app'
        with tempfile.TemporaryDirectory() as only:
            app_env = dict(env,HOME=only)
            subprocess.run(['sh',script,'--parts','record'],env=app_env,cwd=only,check=True)
            bins = Path(only)/'.local/bin'
            assert not (bins/'baude-headless').exists()
            assert not (Path(only)/'.local/share/baude-blood/host-blood/current').exists()
            assert b'record-blood 2.3.4' in subprocess.check_output([bins/'baude','list'],env=app_env)
        # Old zip installs have no suite receipt. Try both a known release
        # and a signed checkout whose display version isn't a release.
        with tempfile.TemporaryDirectory() as old:
            old_home = Path(old)
            app_env = dict(env,HOME=old)
            apps = old_home/'System/Applications'
            apps.mkdir(parents=True)
            legacy = apps/'Record Blood.app'
            def upgrade():
                subprocess.run(['sh',script,'--parts','record'],env=app_env,cwd=old,check=True)
                assert plistlib.loads((legacy/'Contents/Info.plist').read_bytes())['CFBundleShortVersionString']=='2.3.4'
                previous = old_home/'.local/share/baude-blood/record-blood/previous.bundle'
                subprocess.run(['codesign','--verify','--strict',previous],check=True)
                return previous
            if len(sys.argv)>2:
                for name in ['Record Blood.app','Baude Blood.app']:
                    subprocess.run(['ditto',Path(sys.argv[2])/name,apps/name],check=True)
                result = subprocess.check_output([sys.argv[1] if Path(sys.argv[1]).is_absolute() else str(Path(sys.argv[1]).resolve()),'suite','list'],env=app_env,cwd=old)
                assert b'baude-blood 1.0.25' in result and b'record-blood 1.0.25' in result, result
                prior = upgrade()
                assert plistlib.loads((prior/'Contents/Info.plist').read_bytes())['BaudeRelease']=='1.0.25'
                shutil.rmtree(legacy)
            binary = legacy/'Contents/MacOS/Record Blood'
            binary.parent.mkdir(parents=True)
            plist = legacy/'Contents/Info.plist'
            plist.write_bytes(plistlib.dumps(dict(CFBundleShortVersionString='0.1',BaudeRelease='',
                CFBundleIdentifier='dev.baude.Record.Blood',CFBundleExecutable='Record Blood',CFBundlePackageType='APPL')))
            broken = subprocess.run(['sh',script,'--parts','host,record'],env=app_env,cwd=old,capture_output=True)
            assert broken.returncode and b'Nothing was changed' in broken.stderr, broken
            assert not (old_home/'.local/bin/baude-headless').exists()
            shutil.copyfile('/usr/bin/true',binary); binary.chmod(0o755)
            subprocess.run(['codesign','--force','--sign','-',legacy],check=True)
            previous = upgrade()
            assert plistlib.loads((previous/'Contents/Info.plist').read_bytes())['BaudeRelease']==''
    server.shutdown()
    print('passed',target)
