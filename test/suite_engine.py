"""Private signed feed. Optional second argument is the official Mac 1.0.28 host tarball."""
import base64, hashlib, http.server, json, os, plistlib, shutil, subprocess, sys, tarfile, tempfile, threading
from functools import partial
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
from signing import signed

mac = sys.platform=='darwin'
target = 'aarch64-apple-darwin' if mac else 'x86_64-unknown-linux-gnu'
installer = Path(__file__).resolve().parents[1]/'install.sh'
seed=os.urandom(32)
encode=lambda b:base64.b64encode(b).decode()
with tempfile.TemporaryDirectory() as d:
    feed=Path(d)/'feed'
    home=Path(d)/'test home'
    home.mkdir()
    host=feed/'host-blood'
    (host/'bin').mkdir(parents=True)
    shutil.copy2(sys.argv[1],host/'bin/baude-daemon')
    server=http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=str(feed)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    url=f'http://127.0.0.1:{server.server_port}/'
    env=dict(HOME=str(home),PATH='/usr/bin:/bin',BAUDE_SUITE_TEST='1',BAUDE_SUITE_FEED=url+'apps.json')
    root=home/'.local/share/baude-blood'
    engine=root/'suite-engine'
    previous=root/'suite-engine.previous'
    cli=home/'.local/bin/baude'
    def run(*cmd,fail=False):
        p=subprocess.run(cmd,cwd=home,env=env,capture_output=True,text=True)
        assert p.returncode==int(fail),(p.returncode,p.stdout[-500:],p.stderr[-500:])
        return p.stderr if fail else p.stdout
    def package(app,path,version,issue=''):
        size=path.stat().st_size+(issue=='size')
        sha='0'*64 if issue=='sha' else hashlib.sha256(path.read_bytes()).hexdigest()
        file=url+path.name
        key,sig=signed(seed,f'baude app 1\n{app}\n{target}\n98\n{version}\n{file}\n{size}\n{sha}\n\n\n\n'.encode())
        env['BAUDE_SUITE_KEY']=encode(key)
        return dict(app=app,target=target,versionCode=98,versionName=version,file=file,size=size,sha256=sha,sig=encode(sig),notes='changed' if issue=='sig' else '')
    def publish(version,issue='',record='1.0'):
        (host/'release.json').write_text(json.dumps(dict(app='host-blood',release=version,code=98,target=target)))
        archive=feed/'host.tar.gz'
        with tarfile.open(archive,'w:gz',compresslevel=1) as t: t.add(host,host.name)
        app=feed/('Record Blood.app' if mac else 'linux')
        binary=app/('Contents/MacOS/Record Blood' if mac else 'bin/record-blood')
        binary.parent.mkdir(parents=True,exist_ok=True)
        binary.write_text('#!/bin/sh\necho '+record+'\n')
        binary.chmod(0o755)
        if mac:
            (app/'Contents/Info.plist').write_bytes(plistlib.dumps(dict(BaudeRelease=record,CFBundleExecutable=binary.name,CFBundlePackageType="APPL",CFBundleIdentifier='dev.baude.Record.Blood',CFBundleShortVersionString=record)))
            subprocess.run(['/usr/bin/codesign','--force','--sign','-', app], check=True)
        else:
            (app/'release.json').write_text(json.dumps(dict(release=record)))
        part=feed/'record'
        part.unlink(missing_ok=True)
        run(*(['ditto','-c','-k','--keepParent',app,part] if mac else ['tar','-czf',part,'-C',feed,app.name]))
        rows=[package('host-blood',archive,version,issue),package('record-blood',part,record)]
        (feed/'apps.json').write_text(json.dumps(dict(apps=rows)))
    publish('1.0.30')
    if len(sys.argv)>2:
        assert mac and hashlib.sha256(Path(sys.argv[2]).read_bytes()).hexdigest()=='228202bf90c369230214cec5d83848db078b96b7f13a63609d6a0d1cc3470bb7'
        root.mkdir(parents=True)
        with tarfile.open(sys.argv[2]) as t:
            engine.write_bytes(t.extractfile('host-blood/bin/baude-daemon').read())
        engine.chmod(0o755)
        run(engine,'suite','install','record')
        assert 'suite-engine' not in run(cli,'list')
        legacy=engine.read_bytes()
    run('sh',installer,'--parts','record')
    if len(sys.argv)>2: assert previous.read_bytes()==legacy
    assert 'suite-engine 1.0.30' in run(cli,'list')
    first=engine.resolve()
    publish('1.0.31',record='1.1')
    run(cli,'update','baude','record','multiplex')
    assert 'record-blood 1.1' in run(cli,'list')
    assert previous.resolve()==first and 'suite-engine 1.0.31' in run(cli,'list')
    second=engine.resolve()
    for n,issue in enumerate(('sig','size','sha'),2):
        publish('1.0.32',issue,'1.'+str(n))
        assert 'suite-engine' in run(cli,'update','record',fail=True)
        assert engine.resolve()==second and previous.resolve()==first
        assert 'record-blood 1.1' in run(cli,'list')
    publish('1.0.32',record='1.4')
    run(engine,'suite','_engine')
    assert previous.resolve()==second and 'suite-engine 1.0.32' in run(cli,'list')
    assert not (home/'.local/bin/baude-headless').exists()
    assert not first.exists()
    installed=engine.resolve()
    publish('1.0.31',record='1.4')
    run(cli,'install','record')
    assert engine.resolve()==installed
    server.shutdown()
    print('suite engine recovery, rotation, atomic failures and downgrade guard passed')
