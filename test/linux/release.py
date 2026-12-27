"""A complete suite and an interrupted upload, with a disposable key and local feed."""
import base64, json, os, subprocess, sys, tarfile, tempfile
from unittest.mock import patch
from pathlib import Path
src = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(src/'tools'))
import release


def package(folder, host, target):
    app = 'host-blood' if host else 'baude-blood'
    name = app if host else 'baude-blood-linux-x86_64'
    root = folder/name
    (root/'bin').mkdir(parents=True)
    exe = root/'bin'/('baude-daemon' if host else app)
    exe.write_bytes(b'\x7fELF\x02\x01' + bytes(12) + b'\x3e\x00')
    exe.chmod(0o755)
    if not host:
        for part in release.LINUX_APPS[1:]:
            (root/'bin'/part).symlink_to(app)
        (root/'share/baude-blood').mkdir(parents=True)
        (root/'share/baude-blood/icon.png').touch()
    (root/'release.json').write_text(json.dumps(dict(app=app, target=target, commit='abc',
                                                    code=99, release='1.2.0', checkout='')))
    with tarfile.open(folder/(name+'.tar.gz'), 'w:gz') as t:
        t.add(root, name)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    seed = os.urandom(32)
    (root/'key').write_bytes(seed)
    (root/'client').mkdir()
    (root/'client/update.blood').write_bytes(base64.b64encode(release.signed(seed,b'')[0]))
    mac, linux = root/'mac', root/'linux'
    package(mac, True, release.MAC)
    package(linux, True, release.LINUX)
    package(linux, False, release.LINUX)
    apk = root/'phone.apk'
    apk.write_bytes(b'phone')
    argv = ['release','1.2.0','--linux',str(linux),'--mac',str(mac),'--key',str(root/'key'),
            '--commit','abc','--apk',str(apk),'--publish']
    entries = []
    calls = []
    def gh(cmd, **kwargs):
        assert cmd[:2] == ['gh','api']
        content = base64.b64encode(json.dumps(dict(apps=entries)).encode()).decode()
        return subprocess.CompletedProcess(cmd,0,json.dumps(dict(content=content,sha='abc')))
    def local(*args):
        if args[0] == 'lipo': return 'arm64'
        if args[0] == 'ditto': args[-1].write_bytes(b'app')
        if args[0] == 'gh':
            assert args[1:3] == ('release','create')
            calls.append(args)
            assert len([a for a in args if isinstance(a,Path) and a.suffix=='.gz']) == 3
    def put(repo,body,old,name):
        if not entries:
            entries.append(dict(app='other',target='other',versionCode=42))
            raise subprocess.CalledProcessError(1,'gh',stderr='HTTP 409')
        entries[:] = json.loads(body)['apps']
    apps = {app:(mac,99) for app in release.APPS.values()}
    with patch.object(release,'HERE',root), patch.object(sys,'argv',argv), patch.object(release,'run',local), \
         patch.object(release,'mac',return_value=apps), patch.object(release,'phone',return_value=99), \
         patch.object(release,'put',put), patch.object(subprocess,'run',gh):
        with patch.object(release,'fetched',return_value=b'wrong'):
            try: release.main()
            except SystemExit as e: assert 'nothing' in str(e)
            else: raise AssertionError('bad download accepted')
            assert not entries
        out = root/'complete'
        argv.extend(['--out',str(out)])
        with patch.object(release,'fetched',lambda url:(out/url.split('/')[-1]).read_bytes()):
            release.main()
        assert len(entries)==11 and entries[0]['versionCode']==42
        assert len({x['sig'] for x in entries[1:]})==10
        assert not any(e["app"] == "emission-blood" and e["target"] == release.LINUX for e in entries)
        (linux/'host-blood.tar.gz').unlink()
        argv[-1] = str(root/'partial')
        try: release.main()
        except FileNotFoundError: pass
        else: raise AssertionError('missing host accepted')
        assert len(calls)==2
