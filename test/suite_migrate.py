"""Install and roll back a feed host while an isolated source host is busy."""
import signal, base64, contextlib, hashlib, http.server, json, os, shutil, subprocess, sys, tarfile, tempfile, threading, time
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
    requests=[]
    class Feed(http.server.SimpleHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            super().do_GET()
    server = http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(Feed,directory=str(feed)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    rig.DEAD.update(BAUDE_UPDATE='off',BAUDE_DAEMON_LOOK_S='1',BAUDE_SUITE_TEST='1',BAUDE_SUITE_KEY=base64.b64encode(key).decode(),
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
            count = len(requests)
            time.sleep(3)
            assert len(requests)==count, 'BAUDE_UPDATE=off fetched a feed'
            for sibling in ['emission-blood-agent','chromium.py']:
                assert (home/'.local/share/baude-blood/host-blood/current/bin'/sibling).read_text()=='kept'
            assert chat in h.chats()
            send(h,chat,'SAY continued on the release')
            until(lambda:'continued on the release' in kept(r,k),'followup',30)
            until(lambda:h.chats()[chat]['state']!='working','idle')
            assert h.ask('quit',if_idle=True)['op']=='quitting'
        r.stop('workshop')
        root=home/'.local/share/baude-blood/host-blood'
        def publish(n, fault=''):
            v=f'2.{n}'
            program=folder/'bin/baude-daemon'
            program.unlink()
            if fault:
                action={'hang':'exec sleep 90', 'refuse':'exit 11',
                        'die':'if [ "$2" = --state ]; then exec "'+str(source)+'" "$@"; fi; sleep 1; exit 17'}[fault]
                program.write_text(f'#!/bin/sh\nif [ "$1" = --version ]; then echo "baude-daemon {v} (fixture)"; exit 0; fi\n{action}\n')
                program.chmod(0o755)
            else:
                shutil.copy2(source,program)
            (folder/'release.json').write_text(json.dumps(dict(app='host-blood',target=target,code=20+n,
                release=v,commit=commit,made=1600000000,checkout='')))
            blob=feed/f'host-{n}.tar.gz'
            with tarfile.open(blob,'w:gz',compresslevel=1) as t: t.add(folder,folder.name)
            size=blob.stat().st_size
            sha=hashlib.sha256(blob.read_bytes()).hexdigest()
            _,signature=signed(seed,f'baude app 1\nhost-blood\n{target}\n{20+n}\n{v}\n{blob.name}\n{size}\n{sha}\n\n\n\n'.encode())
            entry=dict(row,versionCode=20+n,versionName=v,file=blob.name,size=size,sha256=sha,sig=base64.b64encode(signature).decode())
            (feed/'next').write_text(json.dumps(dict(apps=[entry])))
            (feed/'next').replace(feed/'apps.json')

        def running(v):
            try:
                with contextlib.closing(r.host()) as live:
                    info=live.ask('hello',client='test',version=1)['server']
                    return info['id']==before['id'] and info.get('host_release')==v
            except (OSError,ConnectionError):
                return False

        # The two-second automatic feed check can overlap a manual change.
        def manual(*args):
            def attempt():
                result=subprocess.run([bins/'baude',*args],cwd=home,env=env,capture_output=True,text=True)
                if result.returncode and 'another change is in progress' in result.stderr: return False
                assert result.returncode==0,result.stderr
                return result
            return until(attempt,'installer free',5).stdout

        def upgrade(h,n):
            send(h,chat,'SILENT 18')
            until(lambda:h.chats()[chat]['state']=='working','active turn')
            publish(n)
            v=f'2.{n}'
            until(lambda:os.readlink(root/'current')==v,'staged '+v,35)
            assert h.chats()[chat]['state']=='working'
            label=f'host-blood {v} (running 2.{n-1})'
            assert label in command(env,bins/'baude','list')
            assert label in h.ask('suite',action='list')['parts']
            until(lambda:running(v),'automatic restart '+v,45)
            until(lambda:not (root/'current/.pending').exists(),'confirmed '+v,20)
            assert (root/'current/bin/chromium.py').read_text()=='kept'
            assert (root/'current/bin/emission-blood-agent').read_text()=='kept'
            assert f'already the newest known ({v})' in manual('update','host')
            print('automatic update passed', v,flush=True)

        publish(1)
        rig.DEAD.update(BAUDE_UPDATE='',BAUDE_DAEMON_LOOK_S='2',BAUDE_DAEMON_CONFIRM_S='3')
        with reconnect() as h:
            upgrade(h,2)
        with contextlib.closing(r.host()) as h:
            assert h.ask('quit',if_idle=True)['op']=='quitting'
        r.stop('workshop')
        detached=rig.env_of(r.root)
        def connect():
            subprocess.run(rig.boxed(r.root,[headless,'connect']),stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,
                           env=detached,cwd=home,timeout=30,check=True)
        connect()
        until(lambda:running('2.2'),'connect host')
        with contextlib.closing(r.host()) as h:
            upgrade(h,3)
        def pending_host(v):
            until(lambda:running(v),'new host serving '+v,30)
            with contextlib.closing(r.host()) as live:
                own=live.ask('hello',client='test',version=1)['server']
                assert own['id']==before['id'] and Path(own['home']).resolve()==home.resolve()
                assert own['host_release']==v and own['pid']>1 and (root/'current/.pending').exists()
                return own['pid']

        def watcher(host):
            claim=root/'current/.watching.owner'
            def identity():
                fields=claim.read_text().split() if claim.exists() else []
                if len(fields)!=2: return False
                pid,started=map(int,fields)
                assert pid>1 and abs(time.time()-started)<30
                args=subprocess.check_output(['/bin/ps','-ww','-p',str(pid),'-o','command='],text=True)
                assert str(root) in args and str(host) in args and '.pending' in args
                return pid
            return until(identity,'watcher claim',2)

        for n,fault in [(4,'refuse'),(5,'hang'),(6,'die'),(7,'crash after hello'),(8,'lost watcher')]:
            publish(n,'' if n>=7 else fault)
            if n==7:
                os.kill(pending_host('2.7'),signal.SIGKILL)
            if n==8:
                host=pending_host('2.8')
                first=watcher(host)
                os.kill(first,signal.SIGKILL)
                os.kill(host,signal.SIGKILL)
                until(lambda:not rig.born(first) and not rig.born(host),'both stopped')
                assert (root/'current/.pending').exists()
                connect()
                restarted=pending_host('2.8')
                assert restarted!=host and watcher(restarted)!=first
                os.kill(restarted,signal.SIGKILL)
            until(lambda:(root/f'failed-2.{n}').exists(),fault,45)
            until(lambda:running('2.3') and os.readlink(root/'current')=='2.3','recovered '+fault,25)
            time.sleep(3)
            assert requests.count(f'/host-{n}.tar.gz')==1,(fault,requests[-15:])
            print('rejected',fault,flush=True)
        with contextlib.closing(r.host()) as h:
            assert h.ask('quit',if_idle=True)['op']=='quitting'
        until(lambda:not running('2.3'),'stopped')
        rig.DEAD['BAUDE_UPDATE']='off'
        manual('remove','host','--stop-chats')
        assert headless.read_bytes()==original
        with reconnect() as h:
            restored=h.ask('hello',client='test',version=1)['server']
            assert restored['id']==before['id'] and restored['commit']==old and not restored.get('host_release')
            assert chat in h.chats() and old in command(env,headless,'--version')
            assert 'continued on the release' in kept(r,k)
        print('source to feed and back passed')
    finally:
        if r.d:
            for logfile in (r.root/'workshop.log',r.root/'home/.local/share/baude-blood/host-blood/watch.log',r.root/'data/baude/daemon/blood/host.log'):
                if sys.exc_info()[0] and logfile.is_file(): print(logfile.name,logfile.read_text(errors='replace')[-600:])
            with contextlib.suppress(Exception):
                with contextlib.closing(r.host()) as h: h.ask('quit')
        r.down()
        server.shutdown()
