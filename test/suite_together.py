"""Private feed and home. Supply a sandboxed daemon, optionally a desktop to exercise real restarts."""
import base64, contextlib, hashlib, http.server, json, os, plistlib, shutil, subprocess, sys, tempfile, threading, time
from functools import partial
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
from signing import signed

mac = sys.platform == 'darwin'
target = 'aarch64-apple-darwin' if mac else 'x86_64-unknown-linux-gnu'
names = ['Baude','Record','Multiplex'] + (['Emission'] if mac else [])
daemon = Path(sys.argv[1]).resolve()
desktop = Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
if desktop and not mac:
    import rig
    rig.alone()
shots=sys.argv[3:]==['--shots']
legacy=Path(sys.argv[3]).resolve() if len(sys.argv)>3 and not shots else None
seed = os.urandom(32)
encode = lambda data: base64.b64encode(data).decode()
def part(name): return name.lower()+'-blood'

class Feed(http.server.SimpleHTTPRequestHandler):
    def log_message(self,*args): pass
    def do_GET(self):
        if desktop: print('fetch',self.path,flush=True)
        if self.path=='/record-blood.pkg' and pause.is_set():
            entered.set()
            proceed.wait(20)
        super().do_GET()

def run(*cmd,fail=False):
    r=subprocess.run(cmd,cwd=home,env=env,capture_output=True,text=True,timeout=120)
    assert bool(r.returncode)==fail,(cmd,r.stdout,r.stderr)
    return r.stderr if fail else r.stdout

def publish(v,bad=''):
    rows=[]
    for name in [*names,'Host']:
        app=part(name)
        bundle=mac and name!='Host'
        root=feed/(name+' Blood.app' if bundle else app)
        exe=root/('Contents/MacOS/'+name+' Blood' if bundle else 'bin/'+('baude-daemon' if name=='Host' else app))
        exe.parent.mkdir(parents=True,exist_ok=True)
        if name=='Host': shutil.copy2(daemon,exe)
        elif desktop:
            shutil.copy2(legacy if legacy and v=="1.0.42" and name=="Baude" else desktop,exe)
            if not mac:
                share=root/'share/baude-blood'
                share.mkdir(parents=True,exist_ok=True)
                shutil.copy('look/icons.ttf',share)
                shutil.copytree('desktop/logos',share/'logos',dirs_exist_ok=True)
        else:
            exe.write_text('#!/bin/sh\necho '+v+'\nread done\n')
            exe.chmod(0o755)
        code=int(v.replace('.',''))
        if bundle:
            ident='dev.baude.'+('' if name=='Baude' else name+'.')+'Blood'
            (root/'Contents/Info.plist').write_bytes(plistlib.dumps(dict(CFBundleExecutable=exe.name,CFBundleIdentifier=ident,
                CFBundleName=exe.name,CFBundlePackageType='APPL',CFBundleVersion=str(code),CFBundleShortVersionString=v,
                BaudeRelease=v,BaudeCommit=str(code),NSAppTransportSecurity=dict(NSAllowsLocalNetworking=True))))
            if desktop:
                resources=root/'Contents/Resources'
                resources.mkdir(exist_ok=True)
                shutil.copy('look/icons.ttf',resources)
                shutil.copytree('desktop/logos',resources/'logos',dirs_exist_ok=True)
            run('/usr/bin/codesign','--force','--sign','-',root)
            if bad=='seal' and name=='Multiplex': exe.write_bytes(exe.read_bytes()+b'\n')
        else:
            (root/'release.json').write_text(json.dumps(dict(app=app,release=v,code=code,target=target,commit=str(code))))
        archive=feed/(app+'.pkg')
        archive.unlink(missing_ok=True)
        if bundle: run('ditto','-c','-k','--keepParent',root,archive)
        else: run('tar','-czf',archive,'-C',feed,root.name)
        data=archive.read_bytes()
        sha='0'*64 if bad=='sha' and name=='Multiplex' else hashlib.sha256(data).hexdigest()
        key,sig=signed(seed,f'baude app 1\n{app}\n{target}\n{code}\n{v}\n{archive.name}\n{len(data)}\n{sha}\n\n\n\n'.encode())
        env['BAUDE_SUITE_KEY']=encode(key)
        rows.append(dict(app=app,target=target,versionCode=code,versionName=v,file=archive.name,size=len(data),sha256=sha,sig=encode(sig)))
    (feed/'apps.json').write_text(json.dumps(dict(apps=rows)))

def check(v):
    assert (base/'suite-engine').resolve().parent.parent.joinpath('release.json').is_file()
    assert v in run(base/'suite-engine','--version')
    for name in [*names,'Host']:
        root=base/part(name)
        assert (root/'managed').read_text().strip()==v,name
        if mac and name!='Host':
            info=home/'Applications'/(name+' Blood.app')/'Contents/Info.plist'
            assert plistlib.loads(info.read_bytes())['BaudeRelease']==v,name
        else: assert os.readlink(root/'current')==v,name
        assert not (root/'.changing').exists()
    assert not (base/'.changing-engine').exists()

def cli_test():
    with contextlib.ExitStack() as stack:
        live=[stack.enter_context(subprocess.Popen([bins/part(n)],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)) for n in names]
        assert all(p.stdout.readline().strip()=='1.0.42' for p in live)
        for bad in (['sha','seal'] if mac else ['sha']):
            publish('1.0.43',bad)
            assert 'multiplex-blood' in run(cli,'update',fail=True)
            check('1.0.42')
        print('bad package left every part and engine unchanged',flush=True)
        publish('1.0.43')
        # A directory in place of a launcher makes the second commit fail.
        command=bins/'record'
        command.rename(bins/'saved')
        command.mkdir()
        assert 'record-blood' in run(cli,'update',fail=True)
        command.rmdir()
        (bins/'saved').rename(command)
        check('1.0.42')
        print('second switch refused, first rolled back',flush=True)
        # Automatic placement honours the peer's busy receipt even if the
        # requesting app has been idle for a long time.
        opened=base/'open'
        opened.mkdir()
        peer=opened/f'record-blood.{live[1].pid}'
        peer.write_text('busy 1.0.42\n')
        env.update(BAUDE_SUITE_MODE='auto',BAUDE_SUITE_RESTART='1.0.43')
        assert 'busy' in run(cli,'update',fail=True)
        check('1.0.42')
        peer.unlink()
        del env['BAUDE_SUITE_MODE'],env['BAUDE_SUITE_RESTART']
        print('automatic update deferred while a peer was busy',flush=True)
        pause.set()
        with subprocess.Popen([cli,'update'],env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as first:
            try:
                assert entered.wait(12)
                assert 'in progress' in run(cli,'update',fail=True)
                assert 'in progress' in run(daemon,'suite','_continue','update','host',fail=True)
            finally: proceed.set()
            out,err=first.communicate(timeout=90)
            assert not first.returncode,(out,err)
        check('1.0.43')
        assert all(p.poll() is None for p in live) and not (base/'restart').exists()
        print('one concurrent winner, CLI updated all open apps and host without restarting',flush=True)
        for p in live: p.communicate('done\n',timeout=5)

def started():
    """A host in its first minute is waited for, and is then the one to go back to; another update is waited for too."""
    import fcntl
    host=base/'host-blood'
    was=os.readlink(host/'current')
    publish('1.0.47')
    claim=(host/'current/.watching.owner').open('w')
    fcntl.flock(claim,fcntl.LOCK_EX)
    turn=os.open(base,os.O_RDONLY)
    fcntl.flock(turn,fcntl.LOCK_EX)
    with subprocess.Popen([cli,'update'],env=dict(env,BAUDE_SUITE_MODE='update',BAUDE_SUITE_RESTART='1.0.46'),cwd=home,
                          stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True) as p:
        time.sleep(3)
        assert p.poll() is None and not (base/'.changing-engine').exists()
        os.close(turn)
        until=time.monotonic()+40
        while not (base/'.changing-engine/want').is_file(): assert p.poll() is None and time.monotonic()<until; time.sleep(.05)
        assert int((base/'.changing-engine/want').read_text())==sum((feed/(part(n)+'.pkg')).stat().st_size for n in [*names,'Host'])
        said={l.split()[0]:l.split()[1:] for l in (base/'.changing-engine/wants').read_text().splitlines()}
        assert said=={part(n):['1.0.47',str((feed/(part(n)+'.pkg')).stat().st_size)] for n in [*names,'Host']},said
        time.sleep(4)
        assert p.poll() is None and os.readlink(host/'current')==was
        (host/'current/.pending').unlink()
        claim.close()
        out,err=p.communicate(timeout=90)
        assert not p.returncode,(out,err)
    check('1.0.47')
    assert (base/'restart').read_text().strip()=='1.0.47'
    assert (host/'current/.pending').read_text().split()==[was]==[(host/'previous').read_text().strip()]
    print('waited its turn, and for a host in its first minute; a newer one than was offered went in',flush=True)

def interrupted():
    import signal
    journal=base/'.changing-engine'
    for k,step in enumerate(['stage-baude-blood','switch-baude-blood','committed'],44):
        version=f'1.0.{k}'
        publish(version)
        with subprocess.Popen([cli,'update'],env=dict(env,BAUDE_SUITE_PAUSE=step),cwd=home,
                              start_new_session=True,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True) as proc:
            try:
                until=time.monotonic()+80
                while not (journal/'paused').is_file():
                    if proc.poll() is not None: raise AssertionError(proc.communicate())
                    assert time.monotonic()<until,step
                    time.sleep(.05)
                owner=(journal/'owner').read_text().split()
                pid=int(owner[0])
                assert len(owner)>=3 and int(owner[1])>0 and pid>1 and os.getsid(pid)==proc.pid
                assert (base/'baude-blood/.changing/owner').read_text().split()==owner
                assert (journal/'committed').exists()==(step=='committed')
                assert (base/'baude-blood/managed').read_text().strip()==(f'1.0.{k-1}' if step.startswith('stage') else version)
                assert (base/'record-blood/managed').read_text().strip()==(version if step=='committed' else f'1.0.{k-1}')
                assert 'in progress' in run(daemon,'suite','_recover',fail=True)
                assert (journal/'paused').read_text().strip()==step
                os.kill(pid,signal.SIGKILL)
                out,err=proc.communicate(timeout=10)
                assert journal.is_dir() and (journal/'paused').exists(),(step,proc.returncode,out,err)
                assert proc.returncode and err.strip(),(step,out,err)
            finally:
                (journal/'paused').unlink(missing_ok=True)
        # A reused numeric PID cannot block recovery.
        (journal/'owner').write_text(f'{os.getpid()} 1 stale-boot\n')
        if step=='switch-baude-blood':
            # Exercise the offline poll path with two simultaneous recoverers.
            with subprocess.Popen([daemon,'suite','_recover'],env=env,cwd=home,stderr=subprocess.PIPE,text=True) as other:
                result=subprocess.run([daemon,'suite','_recover'],env=env,cwd=home,capture_output=True,text=True)
                err=other.communicate(timeout=10)[1]
                assert (not result.returncode or not other.returncode),(result.stderr,err)
                if result.returncode or other.returncode: assert 'in progress' in result.stderr+err
            check(f'1.0.{k-1}')
        run(cli,'update')
        check(version)
        # No host here ever starts what's put in place: each gives way to the next, and what to go back to stays the one that ran.
        host=base/'host-blood'
        assert (host/'current/.pending').read_text().split()==['1.0.42'],(host/'current/.pending').read_text()
        assert (host/'previous').read_text().strip()=='1.0.42'
        assert sorted(p.name for p in host.iterdir() if p.name[0]=='1')==['1.0.42',version]
        for folder in [base,home/('Applications' if mac else '.local/share/applications'),*(base/part(n) for n in names+['Host'])]:
            assert not [p.name for p in folder.iterdir() if p.name.startswith(('.changing','.engine.','.suite.','.suite-finished'))],folder
        assert len(list(base.glob('engine-????????')))<=2
        print('recovered after SIGKILL',step,version,flush=True)
    stale=base/'record-blood/.changing'
    stale.mkdir()
    (stale/'owner').write_text(f'{os.getpid()} 1 stale-boot\n')
    run(daemon,'suite','_recover')
    assert not stale.exists()
    print('stale part lock recovered',flush=True)

def bridge():
    """Pass the pre-change Baude executable as the third argument on Mac."""
    import rig
    assert mac
    r=rig.Rig('suitebridge'+str(os.getpid()))
    try:
        publish('1.0.43')
        r.up(small=True,owner=os.getpid())
        path=home/'bridge'
        path.mkdir()
        (path/'settings.json').write_text(json.dumps(dict(auto_update=False,update_feed=dict(url=env['BAUDE_SUITE_FEED'],key=env['BAUDE_SUITE_KEY']))))
        op=bins/'open'
        op.write_text('#!/bin/sh\necho "$1" > "$HOME/opened"\n')
        op.chmod(0o755)
        script=path/'script'
        e={**r.env(),**env,'PATH':str(bins)+':/usr/bin:/bin','BAUDE_QUIET':'1','BAUDE_APP':'baude',
           'BAUDE_DRIVE_FILE':str(script),'BAUDE_BLOOD_HOME':str(path),'BAUDE_BINS':str(bins),
           'BAUDE_WIRE_LOG':str(path/'wire'),'BAUDE_FONTS':str(Path('desktop/fonts').resolve())}
        def drive(lines):
            script.write_text('\n'.join(['patience 24000','first',*lines,'see Restart & Update','press Restart & Update','rest 35000']))
            with subprocess.Popen(rig.boxed(r.root,[bins/'baude-blood']),env=e,cwd=path,stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True) as p:
                try: log=p.communicate(timeout=70)[0]
                except subprocess.TimeoutExpired:
                    p.terminate()
                    raise
                assert not p.returncode and 'FAILED' not in log,log[-1500:]
        # The quiet shell skips _engine and routes open to the stand-in.
        run(base/'suite-engine','suite','_engine')
        drive(['see Update','press Update'])
        info=home/'Applications/Baude Blood.app/Contents/Info.plist'
        assert plistlib.loads(info.read_bytes())['BaudeRelease']=='1.0.43'
        assert (base/'baude-blood/managed').read_text().strip()=='1.0.42'
        drive(['see Update','press Update'])
        script.write_text('first\nrest 750')
        check('1.0.43')
        time.sleep(2)
        print('legacy self-update and new mixed-suite catch-up passed')
    finally:
        r.down()

def pictures():
    import rig
    out=Path('.tmp/shots').resolve()
    out.mkdir(exist_ok=True,parents=True)
    r=rig.Rig('suiteshots'+str(os.getpid()))
    publish('1.0.43')
    rig.DEAD.update({k:v for k,v in env.items() if k.startswith('BAUDE_SUITE_')})
    try:
        r.up(small=True,owner=os.getpid())
        for src in [home/'Applications',base]:
            dst=r.root/'home'/src.relative_to(home)
            shutil.copytree(src,dst,symlinks=True,dirs_exist_ok=True)
        for theme in ['light','dark']:
            live={}
            try:
                for n in names:
                    path=home/(theme+n)
                    path.mkdir()
                    (path/'settings.json').write_text(json.dumps(dict(auto_update=False,update_feed=dict(url=env['BAUDE_SUITE_FEED'],key=env['BAUDE_SUITE_KEY']))))
                    lines=['patience 25000','first','call Update {"do":"mine"}','rest 3000','see Update']
                    if n=='Baude':
                        lines+=['rest 11500','press Update','see Restart & Update','show Record Blood','rest 400',f'shot {out}/{theme}-dialog.png','press Later','rest 500','key cmd+,','see General','press Suite','rest 2800','show local · 1.0.42','words',f'shot {out}/{theme}-settings.png','rest 500']
                    else:
                        lines+=[f'shot {out}/{theme}-{n}.png','rest 20000']
                    e={**r.env(),**env,'BAUDE_QUIET':'1','BAUDE_LOOK':theme,'BAUDE_APP':n.lower(),'BAUDE_DRIVE':'\n'.join(lines),
                       'BAUDE_BLOOD_HOME':str(path),'BAUDE_BINS':str(bins),'BAUDE_FONTS':str(Path('desktop/fonts').resolve()),
                       'BAUDE_WIRE_LOG':str(path/'wire'),'BAUDE_TEST_WEB':str(r.root/'web'),'BAUDE_RIG_APP':str(path),'BAUDE_NEW_TAB':'about:blank'}
                    with (out.parent/(theme+n+'.log')).open('wb') as log:
                        live[n]=subprocess.Popen(rig.boxed(r.root,[bins/part(n)]),cwd=path,env=e,stdin=subprocess.DEVNULL,stdout=log,stderr=log)
                for n,p in live.items(): assert p.wait(timeout=65)==0,n
            finally:
                for p in live.values():
                    if p.poll() is None: p.terminate(); p.wait(timeout=10)
    finally: r.down()

def windows():
    import rig
    r=rig.Rig('suiteopen'+str(os.getpid()))
    live={}
    paths={}
    def wait(cond,what,seconds=50):
        end=time.monotonic()+seconds
        while not cond():
            if time.monotonic()>end or any(p.poll() not in (0,None) for p in live.values()):
                print("open",[f.name for f in (base/'open').glob('*')])
                for n,path in paths.items():
                    wire=path/'wire'
                    if wire.exists():
                        print(n,live[n].pid,[l[:165] for l in wire.read_text(errors='replace').splitlines() if "!" in l and ("! fetch" in l or "! run" in l or "! placed" in l)][-10:])
                    print(n,'restored',(path/'back.png').exists(),live[n].poll(),(path/'log').read_text(errors='replace')[-600:],flush=True)
                raise AssertionError(what)
            time.sleep(.2)
    try:
        publish('1.0.43')
        pause.set()
        r.up(small=True,owner=os.getpid())
        for n in names:
            path=home/n
            paths[n]=path
            path.mkdir()
            (path/'settings.json').write_text(json.dumps(dict(auto_update=False,update_feed=dict(url=env['BAUDE_SUITE_FEED'],key=env['BAUDE_SUITE_KEY']))))
            script=path/'script'
            lines=['patience 35000','first','call Update {"do":"mine"}','rest 500']
            if n=='Baude':
                lines+=['see Search sessions','rest 900','type harbourdraft','show harbourdraft','opened 1','windows 2','window 0']
            if n=='Multiplex':
                lines+=['rest 2000','type lamp=olive; echo alive$((2+3))','enter','show alive5','key cmd+t' if mac else 'key ctrl+shift+t','rest 1200','type tide=low; echo second$((4+3))','enter','show second7']
            if n=='Record': lines+=['rest 2000','list','see Update','press Update','see Restart & Update','rest 22000','press Later']
            if n=='Multiplex': lines+=['rest 2000','list','see Update','rest 11500','press Update','see Restart & Update','show Record Blood','press Restart & Update','show Updating…','rest 2500','show %',
                    f'shot {path}/updating.png' if mac else 'call Run '+json.dumps(dict(argv=['/usr/bin/touch',str(path/'updating.png')]))]
            lines+=['rest 75000']
            script.write_text('\n'.join(lines))
            e={**r.env(),**env,'BAUDE_QUIET':'1','BAUDE_APP':n.lower(),'BAUDE_DRIVE_FILE':str(script),
               'BAUDE_BLOOD_HOME':str(path),'BAUDE_BINS':str(bins),'BAUDE_FONTS':str(Path('desktop/fonts').resolve()),
               'BAUDE_WIRE_LOG':str(path/'wire'),'BAUDE_TEST_WEB':str(r.root/'web'),'BAUDE_RIG_APP':str(path)}
            if not mac:
                e.update({k:os.environ[k] for k in ('DISPLAY','XAUTHORITY','VK_DRIVER_FILES','LD_LIBRARY_PATH') if k in os.environ})
                e.update(LP_NUM_THREADS='2',XDG_RUNTIME_DIR=str(path),DBUS_SESSION_BUS_ADDRESS=f'unix:path={path}/none')
            exe=bins/part(n)
            if n=='Multiplex':
                if mac:
                    outside=home/'outside.app'
                    shutil.copytree(home/'Applications'/'Multiplex Blood.app',outside)
                    exe=outside/'Contents/MacOS/Multiplex Blood'
                else:
                    outside=home/'outside'
                    shutil.copytree(base/part(n)/'current',outside,symlinks=True)
                    exe=outside/'bin'/part(n)
            with (path/'log').open('wb') as log:
                live[n]=subprocess.Popen(rig.boxed(r.root,[exe]),cwd=path,env=e,stdin=subprocess.DEVNULL,stdout=log,stderr=log)
        wait(lambda:all((base/'open'/f'{part(n)}.{p.pid}').exists() for n,p in live.items()),'all open',20)
        for n,path in paths.items():
            lines=['patience 16000','first']
            if n=='Baude': lines+=['windows 2','window 0','show harbourdraft']
            if n=='Multiplex':
                lines+=['show second7','type echo now$tide','enter','show nowlow','key ctrl+pageup','show alive5','type echo still$lamp','enter','show stillolive']
            # Xvfb's drive cannot capture a frame. Mark completion after the same assertions.
            last=f'shot {path}/back.png' if mac else 'call Run '+json.dumps(dict(argv=['/usr/bin/touch',str(path/'restored')]))
            lines+=['rest 500',last,'rest 4000']
            (path/'script').write_text('\n'.join(lines))
        # Held at a download, the app says it's updating; let go, it finishes.
        wait(lambda:entered.is_set() and (paths['Multiplex']/'updating.png').exists(),'Updating… while it downloads',60)
        assert not (base/'restart').exists()
        if mac:
            Path('.tmp/shots').mkdir(parents=True,exist_ok=True)
            shutil.copy(paths['Multiplex']/'updating.png','.tmp/shots/updating.png')
        proceed.set()
        wait(lambda:(base/'restart').exists() and not (base/'.changing-engine').exists(),'update request')
        assert live['Record'].poll() is None
        check('1.0.43')
        seen=set()
        def reaped():
            for n,p in live.items():
                p.poll()
                for f in (base/'open').glob(part(n)+'.*'):
                    # Other peers prune exited PIDs between glob and read.
                    with contextlib.suppress(FileNotFoundError):
                        if '1.0.43' in f.read_text(): seen.add(n)
            return all(p.returncode==0 for p in live.values())
        wait(reaped,'old processes exited')
        def restored(path):
            if mac: return (path/'back.png').exists()
            return (path/'restored').exists()
        wait(lambda:reaped() and seen==set(names) and all(restored(path) for path in paths.values()),'restored windows and shell',30)
        reaped()
        assert seen==set(names),seen
        print('one Update from outside Multiplex, deferred Record, restored windows, draft, tabs and both live shells',flush=True)
    finally:
        for p in live.values():
            if p.poll() is None:
                p.terminate()
                p.wait(timeout=10)
        # Relaunched children run a bounded drive script and exit on its final step.
        if (base/'restart').exists():
            time.sleep(2)
            for _ in range(120):
                if not any(subprocess.run(['ps','-p',f.suffix[1:],'-o','pid='],stdout=subprocess.DEVNULL).returncode==0 for f in (base/'open').glob('*-blood.*')): break
                time.sleep(.2)
        r.down()

pause,entered,proceed=threading.Event(),threading.Event(),threading.Event()
with tempfile.TemporaryDirectory() as d:
    feed=Path(d)/'feed'
    feed.mkdir()
    home=Path(d)/'test home'
    home.mkdir()
    bins=home/'.local/bin'
    cli=bins/'baude'
    base=home/'.local/share/baude-blood'
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),partial(Feed,directory=str(feed))) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        env=dict(PATH='/usr/bin:/bin',HOME=str(home),BAUDE_SUITE_TEST='1',BAUDE_SUITE_FEED=f'http://127.0.0.1:{server.server_port}/apps.json')
        try:
            publish('1.0.42')
            run(daemon,'suite','install')
            check('1.0.42')
            if shots: pictures()
            elif legacy: bridge()
            elif desktop: windows()
            else:
                cli_test()
                interrupted()
                started()
        finally: server.shutdown()
