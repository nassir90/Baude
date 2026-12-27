"""A signed localhost update of an unpacked Linux desktop, in a disposable rig."""
import base64, hashlib, http.server, io, json, os, pathlib, shutil, sys, tarfile, threading, time
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parent))
import window as w
from signing import signed

def test(rig,screen):
    root = rig.root/'apps'/'feed'
    data = root/'app'
    data.mkdir(parents=True)
    package = root/'version'
    shutil.copytree(w.APP.parent.parent,package,symlinks=True)
    release = package/'release.json'
    info = json.loads(release.read_text())
    info.update(code=102,release='1.2.0',commit='b'*40)
    release.write_text(json.dumps(info))
    b = io.BytesIO()
    with tarfile.open(fileobj=b,mode='w:gz') as t: t.add(package,'release')
    raw = b.getvalue()
    (package/'.suite-owned').touch()
    info.update(code=101,release='1.1.0',commit='a'*40)
    release.write_text(json.dumps(info))
    # No settings. Observe the actual URL without going out onto the network.
    w.APP = package/'bin/baude-blood'
    p = w.Windowed(screen,rig,name='default-feed',env={'https_proxy':'http://127.0.0.1:9','no_proxy':'localhost,127.0.0.1'})
    try:
        log = rig.root/'apps/default-feed/wire'
        url = b'! fetch https://raw.githubusercontent.com/nassir90/Baude/blood-feed/apps.json'
        p.see('Water the seedlings',s=20)
        for _ in range(250):
            if log.exists() and url in log.read_bytes(): break
            time.sleep(.1)
        else: raise AssertionError((p.last_words(),[x[:210] for x in log.read_text().splitlines() if 'update' in x.lower() or 'fetch' in x][-8:]))
        print('Linux release requests default feed automatically')
    finally:
        p.quit()
    item = dict(app='baude-blood',target=info['target'],versionCode=102,versionName='1.2.0',file='new.tar.gz',
                size=len(raw),sha256=hashlib.sha256(raw).hexdigest(),commit='b'*40,publishedAt='2026-12-25T09:00:00Z',releaseUrl='',notes='Clocks strike on the hour.')
    public,sig = signed(os.urandom(32), ('baude app 1'+''.join(chr(10)+str(v) for v in item.values())).encode())
    item['sig'] = base64.b64encode(sig).decode()
    files = {'/apps.json':json.dumps({'apps':[item]}).encode(),'/new.tar.gz':raw}
    calls = []
    class Server(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            calls.append(self.path)
            content = files[self.path]
            self.send_response(200)
            self.send_header('Content-Length',str(len(content)))
            self.end_headers()
            self.wfile.write(content)
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Server) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        feed = dict(url=f'http://127.0.0.1:{server.server_port}/apps.json',key=base64.b64encode(public).decode())
        (data/'settings.json').write_text(json.dumps(dict(update_feed=feed)))
        w.APP = package/'bin/baude-blood'
        p = w.Windowed(screen,rig,name='feed',env={'BAUDE_QUIET':'1','BAUDE_APPS_DIR':str(root/'updates')})
        try:
            p.see('Water the seedlings',s=25)
            p.press(p.see('=Update',s=30))
            p.press(p.see('=Restart & Update',s=10))
            for _ in range(150):
                if json.loads(release.read_text())['code']==102: break
                time.sleep(.1)
            assert json.loads(release.read_text())['code']==102, calls
            assert (package/'.suite-owned').is_file()
            before = next((root/'updates/baude-blood/before').glob('*/release.json'))
            assert json.loads(before.read_text())['code']==101
            print('signed Linux update 101 -> 102, prior package retained',calls)
        finally:
            server.shutdown()
            if not p.over(): p.quit()

if __name__=='__main__':
    screen=w.Screen()
    try: test(w.rigs.running(),screen)
    finally: screen.end()
