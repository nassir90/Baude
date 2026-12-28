"""Check an agent's offer and opt-in install on a throwaway host."""
import base64, contextlib, hashlib, http.server, json, os, plistlib, subprocess, sys, tempfile, threading
from functools import partial
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
import rig
from signing import signed

mac = sys.platform == 'darwin'
target = 'aarch64-apple-darwin' if mac else 'x86_64-unknown-linux-gnu'
with tempfile.TemporaryDirectory() as d:
    feed = Path(d)
    folder = feed/('Multiplex Blood.app' if mac else 'baude-blood-linux-x86_64')
    exe = folder/('Contents/MacOS/Multiplex Blood' if mac else 'bin/multiplex-blood')
    exe.parent.mkdir(parents=True)
    exe.write_text('#!/bin/sh\necho "$1" > "$HOME/started"\nexit 1\n')
    exe.chmod(0o755)
    archive = feed/'archive'
    if mac:
        (folder/'Contents/Info.plist').write_bytes(plistlib.dumps(dict(BaudeRelease='1.0',CFBundleExecutable=exe.name,CFBundlePackageType="APPL",CFBundleShortVersionString='1.0',CFBundleIdentifier='dev.baude.Multiplex.Blood')))
        subprocess.run(['/usr/bin/codesign','--force','--sign','-', folder], check=True)
        subprocess.run(['ditto','-c','-k','--keepParent',folder,archive],check=True)
    else:
        (folder/'release.json').write_text(json.dumps(dict(release='1.0')))
        subprocess.run(['tar','-czf',archive,'-C',feed,folder.name],check=True)
    data = archive.read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    message = f'baude app 1\nmultiplex-blood\n{target}\n1\n1.0\narchive\n{len(data)}\n{sha}\n\n\n\n'
    key, sig = signed(os.urandom(32),message.encode())
    row = dict(app='multiplex-blood',target=target,versionCode=1,versionName='1.0',file='archive',
               size=len(data),sha256=sha,sig=base64.b64encode(sig).decode())
    (feed/'apps.json').write_text(json.dumps(dict(apps=[row])))
    server = http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=str(feed)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    rig.DEAD.update(BAUDE_SUITE_TEST='1',BAUDE_SUITE_KEY=base64.b64encode(key).decode(),
                    BAUDE_SUITE_FEED=f'http://127.0.0.1:{server.server_port}/apps.json')
    r=rig.Rig(f'suiteagent{os.getpid()}')
    try:
        r.up(small=True,owner=os.getpid())
        with contextlib.closing(r.host()) as h:
            home = r.root/'home'
            def opening():
                try: h.ask('multiplex',bot=dict(id='test-bot'),call=dict(op='open'))
                except RuntimeError as err: return str(err)
                raise AssertionError('stand-in should exit on launch')
            assert 'baude install multiplex' in opening()
            assert not (home/'started').exists()
            assert h.ask('suite',action='automatic',automatic=True)['automatic']
            said=opening()
            assert (home/'started').is_file(), said
            assert (home/'started').read_text().strip()=='--empty'
            print('automatic suite install passed')
    finally:
        r.down()
        server.shutdown()
