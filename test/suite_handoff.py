"""No remote restart command. A source host moves itself only after its turn."""
import base64, contextlib, hashlib, http.server, json, os, shutil, subprocess, sys
import tarfile, tempfile, threading, time
from functools import partial
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
import rig
from harness_test import send, until, kept
from signing import signed

source=rig.DAEMON
target='aarch64-apple-darwin' if rig.MAC else 'x86_64-unknown-linux-gnu'
seed=os.urandom(32)
key,_=signed(seed,b'')
with tempfile.TemporaryDirectory() as d:
    feed=Path(d)
    folder=feed/'host-blood'
    (folder/'bin').mkdir(parents=True)
    server=http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(http.server.SimpleHTTPRequestHandler,directory=d))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    rig.DEAD.update(BAUDE_UPDATE='',BAUDE_BUILD='false',BAUDE_DAEMON_LOOK_S='2',
                    BAUDE_DAEMON_CONFIRM_S='4',BAUDE_UPDATE_WAIT_S='1',BAUDE_SUITE_TEST='1',
                    BAUDE_SUITE_KEY=base64.b64encode(key).decode(),
                    BAUDE_SUITE_FEED=f'http://127.0.0.1:{server.server_port}/apps.json')
    r=rig.Rig(f'handoff{os.getpid()}')
    try:
        r.up(small=True,server=False,owner=os.getpid())
        r.stop('workshop')
        env=rig.env_of(r.root)
        home=Path(env['HOME'])
        root=home/'.local/share/baude-blood/host-blood'
        bins=Path(env['BAUDE_BINS'])
        headless=bins/'baude-headless'
        def run(*args,check=True):
            result=subprocess.run(args,cwd=home,env=env,capture_output=True,text=True)
            if check: assert result.returncode==0,result.stderr
            return result
        run('git','init','-q')
        def commit():
            run('git','-c','user.name=Test','-c','user.email=test@example.invalid','commit','--allow-empty','-qm','Source')
            return run('git','rev-parse','HEAD').stdout.strip()
        older=commit()
        current=commit()
        def publish(n,rev,die=False):
            v=f'3.{n}'
            program=folder/'bin/baude-daemon'
            program.unlink(missing_ok=True)
            if die:
                program.write_text(f'''#!/bin/sh
if [ "$1" = --version ]; then echo "baude-daemon {v} (fixture)"; exit 0; fi
if [ "$2" = --state ]; then exec "{source}" "$@"; fi
echo died >> "$HOME/crashes"
exit 19
''')
                program.chmod(0o755)
            else: shutil.copy2(source,program)
            (folder/'release.json').write_text(json.dumps(dict(app='host-blood',target=target,code=30+n,
                release=v,commit=rev,made=1600000000,checkout='')))
            blob=feed/f'host-{n}.tar.gz'
            with tarfile.open(blob,'w:gz',compresslevel=1) as t: t.add(folder,folder.name)
            size=blob.stat().st_size
            sha=hashlib.sha256(blob.read_bytes()).hexdigest()
            _,sig=signed(seed,f'baude app 1\nhost-blood\n{target}\n{30+n}\n{v}\n{blob.name}\n{size}\n{sha}\n{rev}\n\n\n'.encode())
            row=dict(app='host-blood',target=target,versionCode=30+n,versionName=v,file=blob.name,size=size,
                     sha256=sha,commit=rev,sig=base64.b64encode(sig).decode())
            (feed/'next').write_text(json.dumps(dict(apps=[row])))
            (feed/'next').replace(feed/'apps.json')
        run(source,'install')
        original=headless.read_bytes()
        wrapper=home/'start-source'
        wrapper.write_text(f'#!/bin/sh\nexec "{headless}" "$@" --auto-update\n')
        wrapper.chmod(0o755)
        rig.DAEMON=wrapper
        process=r.start('workshop')
        def info():
            try:
                with contextlib.closing(r.host()) as h:
                    return h.ask('hello',client='test',version=1)['server']
            except (OSError,ConnectionError): return {}
        first=until(info,'source')
        assert first['commit']==current and not first.get('host_release')
        publish(0,older)
        run(source,'suite','_continue','install','host')
        time.sleep(4)
        assert info()['pid']==first['pid'] and not (root/'current/.pending').exists()
        script=headless.read_bytes()
        headless.write_bytes(script+b'# changed\n')
        publish(1,current,die=True)
        time.sleep(4)
        assert os.readlink(root/'current')=='3.0' and info()['pid']==first['pid']
        valid=(feed/'apps.json').read_text()
        (feed/'apps.json').write_text(valid.replace('"sig": "', '"sig": "bad'))
        headless.write_bytes(script)
        time.sleep(4)
        assert info()['pid']==first['pid'] and os.readlink(root/'current')=='3.0'
        (feed/'apps.json').write_text(valid)
        def rolled_back():
            process.poll()  # Reap the failed child even where the sandbox denies ps.
            return (root/'failed-3.1').exists()
        until(rolled_back,'failed handoff',40)
        until(lambda:info().get('commit')==current,'source resumed')
        assert headless.read_bytes()==original and info()['id']==first['id']
        assert not (root/'current').exists()
        assert run(source,'suite','_continue','install','host',check=False).returncode
        assert (home/'crashes').read_text()=='died\n'
        print('older release, changed launcher, invalid signature, crash, source restore and quarantine passed',flush=True)
        publish(2,current)
        k='plain-0'
        chat=r.ids[k]
        with contextlib.closing(r.host()) as h:
            send(h,chat,'SILENT 20')
            until(lambda:h.chats()[chat]['state']=='working','active turn')
            reply=h.ask('suite',action='install',part='host-blood')
            assert 'host-blood 3.2' in reply['parts'],reply
            until(lambda:h.ask('restart_status').get('to')=='3.2','queued move',14)
            time.sleep(3)
            assert h.chats()[chat]['state']=='working' and not (root/'current/.pending').exists()
            pid=info()['pid']
        until(lambda:info().get('host_release')=='3.2','idle handoff',40)
        after=info()
        assert after['pid']==pid and after['id']==first['id'] and after['home']==first['home']
        assert (root/'current/.pending').exists()
        until(lambda:not (root/'current/.pending').exists(),'confirmed')
        assert 'SILENT 20' in kept(r,k)
        with contextlib.closing(r.host()) as h:
            send(h,chat,'SAY continued after automatic handoff')
            until(lambda:'continued after automatic handoff' in kept(r,k),'followup',30)
        print('Settings install during busy turn, idle exec, confirmation and followup passed')
    finally:
        if r.d:
            if sys.exc_info()[0]:
                for f in (r.root/'workshop.log',r.root/'home/.local/share/baude-blood/host-blood/watch.log'):
                    if f.exists(): print(f.name,f.read_text(errors='replace')[-1000:])
            with contextlib.suppress(Exception):
                with contextlib.closing(r.host()) as h: h.ask('quit')
        r.down()
        server.shutdown()
