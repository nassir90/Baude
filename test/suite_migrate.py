"""Install and roll back a feed host while an isolated source host is busy."""
import base64, contextlib, hashlib, http.server, json, os, shutil, subprocess, sys, tarfile, tempfile, threading, time
from functools import partial
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
import rig
from harness_test import send, until, kept
from signing import signed

target = 'aarch64-apple-darwin' if sys.platform == 'darwin' else 'x86_64-unknown-linux-gnu'
source = rig.DAEMON
def command(env,*args):
    return subprocess.check_output(args,cwd=env['HOME'],env=env,text=True)

with tempfile.TemporaryDirectory() as d:
    feed = Path(d)
    folder = feed/'host-blood'
    (folder/'bin').mkdir(parents=True)
    shutil.copy2(source,folder/'bin/baude-daemon')
    for sibling in ['emission-blood-agent','chromium.py']:
        (folder/'bin'/sibling).write_text('kept')
    commit = 'abcdef0123456789'*2+'abcd1234'
    (folder/'release.json').write_text(json.dumps(dict(app='host-blood',target=target,code=21,
         release='2.1',commit=commit,made=1600000000,checkout='')))
    archive = feed/'host.tar.gz'
    with tarfile.open(archive,'w:gz') as f: f.add(folder,folder.name)
    data = archive.read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    message = f'baude app 1\nhost-blood\n{target}\n21\n2.1\nhost.tar.gz\n{len(data)}\n{sha}\n\n\n\n'
    seed = os.urandom(32)
    key, sig = signed(seed,message.encode())
    row = dict(app='host-blood',target=target,versionCode=21,versionName='2.1',file=archive.name,
               size=len(data),sha256=sha,sig=base64.b64encode(sig).decode())
    (feed/'apps.json').write_text(json.dumps(dict(apps=[row])))
    server = http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=str(feed)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    rig.DEAD.update(BAUDE_SUITE_TEST='1',BAUDE_SUITE_KEY=base64.b64encode(key).decode(),
                    BAUDE_SUITE_FEED=f'http://127.0.0.1:{server.server_port}/apps.json')
    r=rig.Rig(f'migrate{os.getpid()}')
    try:
        r.up(small=True,server=False,owner=os.getpid())
        env = rig.env_of(r.root)
        home = Path(env['HOME'])
        bins = Path(env['BAUDE_BINS'])
        headless = bins/'baude-headless'
        command(env,source,'install')
        original = headless.read_bytes()
        def git(*args): return command(env,'git',*args).strip()
        git('init','-q')
        git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','--allow-empty','-qm','Source')
        old = git('rev-parse','HEAD')
        assert old in command(env,headless,'--version')
        def reconnect():
            rig.DAEMON=headless
            r.start('workshop')
            def joined():
                try: return r.host()
                except OSError: return None
            return contextlib.closing(until(joined,'new host'))
        k='plain-0'
        chat=r.ids[k]
        r.stop('workshop')
        with reconnect() as h:
            send(h,chat,'SILENT 30')
            until(lambda:h.chats()[chat]['state']=='working','active chat')
            command(env,source,'suite','update','host')
            assert commit in command(env,headless,'--version')
            before=h.ask('hello',client='test',version=1)['server']
            assert not before.get('host_release') and before['commit']==old
            assert h.ask('restart_status')['cuts']>0
            reply=h.ask('quit',if_idle=True)
            assert reply['op']=='busy' and chat in reply['sessions'], reply
            until(lambda:h.chats()[chat]['state']!='working','normal end',130)
            assert 'SILENT 30' in kept(r,k)
            assert h.ask('quit',if_idle=True)['op']=='quitting'
        r.stop('workshop')
        with reconnect() as h:
            info=h.ask('hello',client='test',version=1)['server']
            assert info['host_release']=='2.1' and info['commit']==commit and not info.get('checkout'), {key: info.get(key) for key in ('host_release','commit','checkout')}
            assert info['id']==before['id']
            def offered():
                return h.ask('suite',action='list')['parts'].splitlines()
            assert 'host-blood 2.1' in offered()
            # A larger version number alone must never expose an update action.
            row.update(versionCode=22,versionName='2.10')
            (feed/'apps.json').write_text(json.dumps(dict(apps=[row])))
            assert 'host-blood 2.1' in offered()
            _, sig = signed(seed,message.replace('\n21\n2.1\n','\n22\n2.10\n').encode())
            row.update(sig=base64.b64encode(sig).decode())
            (feed/'apps.json').write_text(json.dumps(dict(apps=[row])))
            assert 'host-blood 2.1 → 2.10' in offered()
            for sibling in ['emission-blood-agent','chromium.py']:
                assert (home/'.local/share/baude-blood/host-blood/current/bin'/sibling).read_text()=='kept'
            assert chat in h.chats()
            send(h,chat,'SAY continued on the release')
            until(lambda:'continued on the release' in kept(r,k),'followup',30)
            until(lambda:h.chats()[chat]['state']!='working','idle')
            assert h.ask('quit',if_idle=True)['op']=='quitting'
        r.stop('workshop')
        command(env,bins/'baude','remove','host','--stop-chats')
        assert headless.read_bytes()==original
        with reconnect() as h:
            restored=h.ask('hello',client='test',version=1)['server']
            assert restored['id']==before['id'] and restored['commit']==old and not restored.get('host_release')
            assert chat in h.chats() and old in command(env,headless,'--version')
            assert 'continued on the release' in kept(r,k)
        print('source to feed and back passed')
    finally:
        r.down()
        server.shutdown()
