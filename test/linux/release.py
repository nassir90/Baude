"""Pack with a disposable key. Exercise feed races against an in-memory GitHub stand-in."""
import base64, json, os, pathlib, shutil, subprocess, sys, tarfile, tempfile
from unittest.mock import patch
from pathlib import Path
src = Path(__file__).resolve().parents[2]
sys.path.insert(0,str(src/'tools'))
import release

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    seed = os.urandom(32)
    (root/'key').write_bytes(seed)
    (root/'client').mkdir()
    (root/'client/update.blood').write_bytes(base64.b64encode(release.signed(seed,b'')[0]))
    app = root/'baude-blood-linux-x86_64'
    (app/'bin').mkdir(parents=True)
    (app/'bin/baude-blood').write_bytes(b'\x7fELF')
    (app/'release.json').write_text(json.dumps(dict(app='baude-blood',target='x86_64-unknown-linux-gnu',
        commit='abc',code=99,release='1.2.0',checkout='')))
    archive = root/'linux.tar.gz'
    with tarfile.open(archive,'w:gz') as t: t.add(app,app.name)
    stored = [dict(app='baude.blood',target='android-arm64',versionCode=8)]
    def gh(cmd,**kwargs):
        assert cmd[:2]==['gh','api']
        content = base64.b64encode(json.dumps(dict(apps=stored)).encode()).decode()
        return subprocess.CompletedProcess(cmd,0,json.dumps(dict(content=content,sha='abc')))
    def put(repo,body,old,name):
        if len(stored)==1:
            stored.append(dict(app='baude-blood',target='aarch64-apple-darwin',versionCode=42))
            raise subprocess.CalledProcessError(1,'gh',stderr='HTTP 409')
        stored[:] = json.loads(body)['apps']
    argv=['release','1.2.0','--linux',str(archive),'--key',str(root/'key'),'--commit','abc','--publish']
    with patch.object(release,'HERE',root), patch.object(sys,'argv',argv), patch.object(release,'run') as upload, \
         patch.object(release,'put',put), patch.object(release,'fetched',return_value=archive.read_bytes()), patch.object(subprocess,'run',gh):
        release.main()
        assert upload.call_count==1 and upload.call_args.args[2]=='upload'
    assert len(stored)==5 and stored[1]['versionCode']==42 and stored[0]['versionCode']==8
    assert len({x['sig'] for x in stored[2:]})==3
    assert all(x['app']!='emission-blood' for x in stored)
    print('ok: Linux signatures and concurrent feed change preserved')
