"""python3 -I test/suite.py .tmp/baude-daemon. No installed apps or real feed."""
import shutil, base64, hashlib, http.server, json, os, pathlib, plistlib, subprocess, sys, tempfile, threading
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
        (app/'Contents/Info.plist').write_bytes(plistlib.dumps(dict(BaudeRelease=version,CFBundleExecutable=exe.name,CFBundlePackageType="APPL",CFBundleShortVersionString=version,CFBundleIdentifier="dev.baude.Record.Blood")))
        subprocess.run(['/usr/bin/codesign','--force','--sign','-', app], check=True)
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
    return p.stderr if fail else p.stdout

with tempfile.TemporaryDirectory() as d:
    folder = Path(d)/'feed'
    folder.mkdir()
    home = Path(d)/"test user's home"
    cmd = home/'.local/bin/record-blood'
    cmd.parent.mkdir(parents=True)
    cmd.write_text('keep')
    old = '#!/bin/sh\n# baude: baude\nexit 0\n'
    for name in ['record','baude']:
        (cmd.parent/name).write_text(old)
    desktop = home/'.local/share/applications/dev.baude.Record.desktop'
    if not mac:
        desktop.parent.mkdir(parents=True)
        desktop.write_text('[Desktop Entry]\nName=Old\nX-Baude-Version=old\n')
    server = http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=str(folder)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    env = dict(HOME=str(home),PATH='/usr/bin:/bin',BAUDE_SUITE_TEST='1',
               BAUDE_SUITE_FEED=f'http://127.0.0.1:{server.server_port}/apps.json')
    companion = cmd.parent/'multiplex-blood'
    companion.write_text('#!/bin/sh\nexit 0\n')
    companion.chmod(0o755)
    assert suite('which','multiplex').strip()==str(companion)
    companion.unlink()
    direct = home/'.local/share/baude-blood/multiplex-blood/current/bin/multiplex-blood'
    direct.parent.mkdir(parents=True)
    direct.touch(mode=0o755)
    assert suite('which','multiplex').strip()==str(direct)
    direct.unlink()
    if mac:
        system = home/'System/Applications'
        base = system/'Custom Baude.app/Contents'
        base.mkdir(parents=True)
        (base/'Info.plist').write_bytes(plistlib.dumps(dict(CFBundleIdentifier='dev.baude.Blood')))
    if not mac and Path('/dev/shm').is_dir() and os.stat('/dev/shm').st_dev != home.stat().st_dev:
        # Keep the executable on disk. Only HOME is on tmpfs, which can disallow execution.
        with tempfile.TemporaryDirectory(dir='/dev/shm') as other:
            linked = Path(other)
            (linked/'.local').mkdir()
            (linked/'.local/share').symlink_to(home/'.local/share')
            (linked/'.local/bin').symlink_to(home/'.local/bin')
            env['HOME'] = str(linked)
            publish('0.9')
            suite('install','record')
            assert (home/'.local/share/baude-blood/record-blood/current').is_symlink()
            suite('remove','record')
            env['HOME'] = str(home)
    publish('1.0')
    denied = [system, home/'Applications'] if mac else [home/'.local/share/applications',home/'.local/share/baude-blood']
    for place in denied:
        place.mkdir(parents=True,exist_ok=True)
        place.chmod(0)
        try:
            assert str(place) in suite('install','record',fail=True)
            assert not (home/'.local/share/baude-blood/record-blood/managed').exists()
        finally:
            place.chmod(0o755)
    if mac:
        foreign = system/'Record Blood.app/Contents'
        foreign.mkdir(parents=True)
        (foreign/'Info.plist').write_bytes(plistlib.dumps(dict(CFBundleIdentifier='dev.other.Record')))
    suite('install','record')
    if mac: assert (system/'Record Blood.app.before-baude/Contents/Info.plist').exists()
    assert Path(str(cmd)+'.before-baude').read_text()=='keep'
    if mac:
        import shutil
        existing = system/'Already Here.app'
        (system/'Record Blood.app').rename(existing)
        other = home/'Applications/Other.app'
        shutil.copytree(existing, other)
        result = suite('list','record')
        assert 'duplicate' in result and str(other) in result and str(existing) in result
        shutil.rmtree(other)
        (home/'.local/share/baude-blood/record-blood/managed').unlink()
        assert 'record-blood 1.0' in suite('list','record')
    for bad in ['sig','size','sha']:
        publish('1.1',bad)
        suite('update','record',fail=True)
        assert subprocess.check_output([cmd],env=env).strip()==b'1.0'
    publish('1.1')
    suite('update','record-blood')
    if mac:
        assert existing.exists() and not (home/'Applications/Record Blood.app').exists()
    publish('1.0')
    suite('update','record')
    assert subprocess.check_output([cmd],env=env).strip()==b'1.1'
    cmd.unlink()
    assert 'record-blood 1.1' in suite('list')
    assert subprocess.check_output([cmd],env=env).strip()==b'1.1'
    desktop = home/'.local/share/applications/dev.baude.Record.desktop'
    if not mac:
        for field in ['X-Baude-Version=1.1','StartupWMClass=Record-blood','Categories=Development;','StartupNotify=true']:
            assert field in desktop.read_text()
    cli = cmd.parent/'baude'
    for alias in ['baude','record']:
        assert (cmd.parent/(alias+'.before-baude')).read_text()==old
    assert b'record-blood 1.1' in subprocess.check_output([cli,'list'],env=env)
    if not mac:
        assert b'emission-blood not available on Linux' in subprocess.check_output([cli,'list'],env=env)
    app = cmd.parent/'baude-blood'
    app.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
    app.chmod(0o755)
    assert subprocess.check_output([cli,'--help'],env=env)==b'--help\n'
    assert subprocess.check_output([cli,'folder name'],env=env)==b'folder name\n'
    app.unlink()
    assert not (cmd.parent/'baude-headless').exists()
    suite('remove','host',fail=True)
    suite('remove','record')
    assert cmd.read_text()=='keep'
    assert cli.read_text()==old and (cmd.parent/'record').read_text()==old
    if not mac: assert 'Name=Old' in desktop.read_text()
    assert 'record-blood not installed' in suite('list')
    host = folder/'host-blood'
    program = host/'bin/baude-daemon'
    program.parent.mkdir(parents=True)
    shutil.copy2(daemon,program)
    program.chmod(0o755)
    (host/'release.json').write_text(json.dumps(dict(app='host-blood', release='2.0')))
    archive = folder/'host.tar.gz'
    subprocess.run(['tar','-czf',archive,'-C',folder,host.name],check=True)
    data = archive.read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    message = f'baude app 1\nhost-blood\n{target}\n2\n2.0\nhost.tar.gz\n{len(data)}\n{sha}\n\n\n\n'
    key, sig = signed(seed, message.encode())
    row = dict(app='host-blood',target=target,versionCode=2,versionName='2.0',file=archive.name,
               size=len(data),sha256=sha,sig=encode(sig))
    (folder/'apps.json').write_text(json.dumps(dict(apps=[row])))
    headless = cmd.parent/'baude-headless'
    headless.write_text(old)
    headless.chmod(0o755)
    suite('update','host')
    assert headless.read_text()==old
    suite('install','host')
    cli = cmd.parent/'baude'
    assert b'suite-engine 2.0' in subprocess.check_output([cli,'list'],env=env)
    suite('remove','host','--stop-chats')
    assert cli.read_text()==old
    assert headless.read_text()==old
    server.shutdown()
    print('suite passed')
