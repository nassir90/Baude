#!/usr/bin/env python3
"""The mesh between real host processes, ours and the Rust one, each with a folder, socket and keys of its own, linked by an
ssh that goes through this test, which slows the way, stalls it, cuts it or refuses it (as baude-daemon/tests/mesh.rs does).

    python3 -I test/mesh.py [--ours a,b] [--connect ours] [scenario…]

--ours: which hosts of a scenario are ours, the others the Rust one's ("all", "none"); by default each scenario's run twice:
all ours, then only "a" and "hub". Never the owner's: it runs only on Linux, where there's no network but its own 127.0.0.1 and
none of the owner's folders (rig.alone), and every host has the rig's environment: a HOME made for it, and dead answers for
whatever it asks by itself. The made-up machines reach one another through this test alone.
"""
import argparse, base64, http.server, json, os, pathlib, shutil, signal, socket, subprocess, sys, tempfile, threading, time, traceback, urllib.error, urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rig

APP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OURS = os.environ.get('BAUDE_OURS') or os.path.join(APP, '.tmp/baude-daemon')
RUST = os.environ.get('BAUDE_RUST') or os.path.join(APP, '.tmp/reference-bins/baude-daemon')
HELLO = {'op': 'hello', 'client': 'tool', 'version': 57, 'req': 1}


class Way:
    """One host's way to another: bytes a second each way (0: all it can), stalled, its connections, the file that says it's down."""
    def __init__(self, at, target):
        self.rate, self.stalled, self.stranded, self.made = 0, False, 0, 0
        self.heard, self.says = None, None
        self.open, self.lanes = [], [threading.Lock(), threading.Lock()]
        self.at, self.down = at, os.path.join(at, 'down')
        s = socket.socket(socket.AF_UNIX)
        s.bind(os.path.join(at, 'host.sock')); s.listen(64)
        threading.Thread(target=self.serve, args=(s, target), daemon=True).start()

    def serve(self, s, target):
        while True:
            near, _ = s.accept()
            far = socket.socket(socket.AF_UNIX)
            try: far.connect(target)
            except OSError: near.close(); continue
            made, self.made = self.made, self.made + 1
            self.open += [near, far]
            for lane, (a, b) in enumerate([(near, far), (far, near)]):
                threading.Thread(target=self.carry, args=(made, lane, a, b), daemon=True).start()

    def carry(self, made, lane, a, b):
        try:
            while True:
                got = a.recv(4096)
                if not got: break
                while self.stalled or made < self.stranded: time.sleep(0.05)
                if self.heard is not None: self.heard.append(got)
                if self.says: got = self.says(got)
                if self.rate:
                    with self.lanes[lane]: time.sleep(len(got) / self.rate)
                b.sendall(got)
        except OSError: pass
        for s in (a, b):
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass

    def cut(self):
        gone, self.open = self.open, []
        for s in gone:
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass

    def gone(self, gone):
        if gone: open(self.down, 'w').close(); self.cut()
        else: os.remove(self.down)


class Failed(Exception): pass


class Lab:
    def __init__(self, ours, connect):
        self.dir = tempfile.mkdtemp(prefix='bm', dir='/tmp')
        self.ours, self.connect, self.hosts, self.ways, self.more = ours, connect, {}, {}, {}
        self.hears = False

    def __enter__(self): return self
    def __exit__(self, *_):
        for p in self.hosts.values(): p.kill(); p.wait()
        self.end_all()
        shutil.rmtree(self.dir, ignore_errors=True)

    def running(self, name=''):
        """What runs of this lab's, or of one of its hosts': started with its folder in the environment or the command."""
        mine, out = os.path.join(self.dir, name).encode(), {}
        for p in filter(str.isdigit, os.listdir('/proc')):
            if int(p) == os.getpid(): continue
            try:
                with open(f'/proc/{p}/environ', 'rb') as f, open(f'/proc/{p}/cmdline', 'rb') as g:
                    said, line = f.read(), g.read()
            except OSError: continue
            if line and mine in said + line: out[int(p)] = line.replace(b'\0', b' ').decode(errors='replace')[:200]
        return out

    def end_all(self):
        """A host that's killed can't end its agents, and some heed no SIGTERM: none may outlive the lab."""
        by = time.time() + 10
        while left := self.running():
            if time.time() > by: raise Failed(f'still running: {left}')
            for pid in left:
                try: os.kill(pid, signal.SIGKILL)
                except ProcessLookupError: pass
            time.sleep(0.1)

    def home(self, name): return os.path.join(self.dir, name)
    def socket(self, name): return os.path.join(self.home(name), 'run/host.sock')
    def is_ours(self, name): return self.ours == 'all' or name in self.ours.split(',')

    def host(self, name, direct=False):
        home = self.home(name)
        for d in ('run', 'ways', 'home', 'data', 'config', 'cache', 'tmp'): os.makedirs(os.path.join(home, d), 0o700, exist_ok=True)
        self.write(name, 'network', '192.0.2.1\n')
        ssh = os.path.join(home, 'ssh')
        with open(ssh, 'w') as f: f.write(f'''#!/bin/sh
while [ "$1" != -- ]; do shift; done
way='{home}/ways'/"$2"
echo "$2" >> '{home}/dialled'
[ -e '{home}/unresolved' ] && case "$2" in *.local) echo "ssh: Could not resolve hostname $2: Name or service not known" >&2; exit 255;; esac
[ -e "$way/down" ] && {{ echo "ssh: connect to host $2 port 22: Network is unreachable" >&2; exit 255; }}
[ -e "$way/slow" ] && sleep $(cat "$way/slow")
[ -S "$way/host.sock" ] || {{ echo "ssh: connect to host $2 port 22: Connection refused" >&2; exit 255; }}
BAUDE_RUNTIME_DIR="$way" exec '{OURS if self.connect == 'ours' else RUST}' connect
''')
        os.chmod(ssh, 0o700)
        env = {**rig.env_of(pathlib.Path(home)), **self.more.get(name, {}), 'BAUDE_SSH': ssh, 'BAUDE_NETWORK_FILE': home + '/network', 'BAUDE_MESH_ADDRESS': '127.0.0.1' if direct else 'off'}
        log = open(os.path.join(home, 'log'), 'a')
        p = subprocess.Popen(rig.boxed(home, [OURS if self.is_ours(name) else RUST, 'serve', '--mesh', '--name', name, '--group', 'test', '--state', home + '/state', '--socket', self.socket(name)]),
                             env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        self.hosts[name] = p
        self.until(20, f'{name} started', lambda: self.up(name))

    def up(self, name):
        try: return self.ask(name, None, HELLO, 2)['op'] == 'hello'
        except (Failed, OSError): return False

    def write(self, name, file, text):
        with open(os.path.join(self.home(name), file), 'w') as f: f.write(text)

    def log(self, name):
        with open(os.path.join(self.home(name), 'log')) as f: return f.read()

    def kill(self, name, whole=False):
        """`whole`: with the agents and tools it ran, as when its machine goes down."""
        p = self.hosts.pop(name)
        under = self.under(p.pid) if whole else []
        p.kill(); p.wait()
        for pid in under:
            try: os.kill(pid, signal.SIGKILL)
            except ProcessLookupError: pass
        if os.path.exists(self.socket(name)): os.remove(self.socket(name))

    def under(self, pid):
        """The processes a host of ours started, and theirs."""
        rows = [x.split() for x in subprocess.run(['ps', '-A', '-o', 'pid=,ppid='], capture_output=True, text=True).stdout.splitlines()]
        found, look = [], [pid]
        while look:
            at = look.pop()
            for child in [int(c) for c, parent in rows if int(parent) == at]: found.append(child); look.append(child)
        return found

    def link(self, a, b):
        at = os.path.join(self.home(a), 'ways', b)
        os.mkdir(at, 0o700)
        way = self.ways[a, b] = Way(at, self.socket(b))
        if self.hears: way.heard = []
        got = self.ask(a, None, {'op': 'link', 'where': {'via': 'ssh', 'dest': b}, 'req': 1})
        assert got['op'] == 'linking', got
        self.until(20, f'{a} linked to {b}', lambda: self.hops(a, b) == 1)
        return way

    def server(self, name): return self.ask(name, None, HELLO)['server']
    def id(self, name): return self.server(name)['id']
    def hops(self, a, b):
        for m in self.server(a)['mesh']['members']:
            if m['name'] == b: return m['hops']

    def ask(self, name, member, msg, limit=60, chat=None):
        """The answer to a request of a host, or of a member through it (from `chat`'s tools)."""
        s = socket.socket(socket.AF_UNIX)
        try:
            s.connect(self.socket(name))
            s.settimeout(limit)
            f = s.makefile('r', encoding='utf-8')
            lock, done, began, there = threading.Lock(), threading.Event(), time.time(), []
            def say(m):
                with lock: s.sendall((json.dumps(m) + '\n').encode())
            def answer():
                while True:
                    line = f.readline()
                    if not line: raise Failed(f'the connection closed {time.time() - began:.1f} s after it was asked{", relayed" if there else ""}: {msg["op"]}')
                    got = json.loads(line)
                    if got.get('op') != 'ping': return got
            if member:
                say({'op': 'relay', 'to': member, 'req': 0, **({'as': chat} if chat else {})})
                got = answer()
                if got['op'] != 'relayed': raise Failed(str(got.get('error')))
                there.append(time.time() - began)
            def pings():
                while not done.wait(5):
                    try: say({'op': 'ping'})
                    except OSError: return
            threading.Thread(target=pings, daemon=True).start()
            say(msg)
            return answer()
        except TimeoutError: raise Failed('no answer in time')
        except OSError as e: raise Failed(str(e))
        finally:
            if 'done' in locals(): done.set()
            s.close()

    def hello(self, name, member):
        began = time.time()
        got = self.ask(name, member, HELLO)
        if got.get('server', {}).get('id') != member: raise Failed(str(got)[:300])
        return time.time() - began

    def reaches(self, name, member):
        try: self.hello(name, member); return True
        except Failed: return False

    def until(self, seconds, what, done):
        began = time.time()
        while not done():
            if time.time() - began > seconds: raise Failed(f'not {what} in {seconds} s\n{self.logs()}')
            time.sleep(0.1)
        return time.time() - began

    def logs(self):
        out = ''
        for name in self.hosts:
            out += f'--- {name} ({"ours" if self.is_ours(name) else "rust"})\n{self.log(name)[-3000:]}'
            try: m = self.ask(name, None, HELLO, 2)['server']['mesh']; out += json.dumps({k: m[k] for k in ('links', 'found')}) + '\n'
            except Exception as e: out += f'{e}\n'
        return out

    def burst(self, a, member, at_once, each):
        failed, slowest = [], [0.0]
        def go():
            for _ in range(each):
                try: slowest[0] = max(slowest[0], self.hello(a, member))
                except Failed as e: failed.append(str(e))
        all = [threading.Thread(target=go) for _ in range(at_once)]
        for t in all: t.start()
        for t in all: t.join()
        assert not failed, f'{len(failed)} failed: {failed[0]}'
        return slowest[0]


# Stands in for mlx_vlm.server: the model it's asked for said back, a word at a time.
MLX = """#!/usr/bin/env python3
import http.server, json, os, sys, time
open(os.environ['HOME'] + '/mlx-starts', 'a').write('started' + chr(10))
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *_): pass
    def said(self, body, kind='application/json'):
        self.send_response(200); self.send_header('Content-Type', kind); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self): self.said(b'{"object":"list","data":[]}')
    def do_POST(self):
        m = json.loads(self.rfile.read(int(self.headers.get('Content-Length') or 0)) or b'{}')
        self.said(('data: ' + json.dumps({'model': m.get('model'), 'heard': m.get('messages')}) + chr(10) * 2).encode(), 'text/event-stream')
port = int(sys.argv[sys.argv.index('--port') + 1])
http.server.ThreadingHTTPServer(('127.0.0.1', port), H).serve_forever()
"""


def has_mlx(lab, weights=b'x' * 2000):
    """An MLX model on b, with what runs one (its server's stand-in, and a pi that's never run): its files, by their names."""
    files = {'config.json': json.dumps({'model_type': 'qwen3', 'quantization': {'bits': 4}}).encode(), 'model.safetensors': weights, 'chat_template.jinja': b'{}', 'part/tokenizer.json': b'{}'}
    at = os.path.join(lab.home('b'), 'cache/huggingface/hub/models--org--Tiny-4bit')
    for f, b in {**{f'{at}/snapshots/abc123/{f}': b for f, b in files.items()}, at + '/refs/main': b'abc123', lab.home('b') + '/home/.local/bin/mlx_vlm.server': MLX.encode(), lab.home('b') + '/bin/pi': b'#!/bin/sh\n'}.items():
        os.makedirs(os.path.dirname(f), exist_ok=True)
        with open(f, 'wb') as out: out.write(b)
        os.chmod(f, 0o700)
    lab.more['b'] = {'BAUDE_PI': lab.home('b') + '/bin/pi'}
    return files


def mlx(lab):
    """An MLX model of b's asked from a, through a's own proxy: b's one server started for it, and used again for the next."""
    if not lab.is_ours('b'): return
    has_mlx(lab)
    with socket.socket() as free: free.bind(('127.0.0.1', 0)); port = free.getsockname()[1]
    lab.more['b']['BAUDE_MLX_PORT'] = str(port)
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    def told():
        try:
            with open(lab.home('a') + '/run/mesh-endpoints.json') as f: return [e for e in json.load(f)['endpoints'] if e['provider'] == 'mlx']
        except OSError: return []
    try: lab.until(40, "b's MLX models told of on a", told)
    except Failed: print('   told:', open(lab.home('a') + '/run/mesh-endpoints.json').read()[:1500]); raise
    at = told()[0]
    print('   offered as:', json.dumps(at['models'])[:300])
    model = at['models'][0].get('id') or at['models'][0]['value']
    def ask(model):
        r = urllib.request.Request(at['url'] + '/chat/completions', json.dumps({'model': model, 'messages': [{'role': 'user', 'content': 'hello'}]}).encode(), {'Authorization': f'Bearer {at["key"]}', 'Content-Type': 'application/json'})
        began = time.time()
        try: res = urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r, timeout=60)
        except urllib.error.HTTPError as e: res = e
        return res.status, res.read().decode(), time.time() - began
    first, again, wrong = ask(model), ask(model), ask('org/None')
    print(f'   its server started for it: {first[2]:.1f} s; the next: {again[2]:.1f} s; a model it has not: {wrong[:2]}')
    assert first[0] == 200 and 'hello' in first[1] and again[:2] == first[:2] and wrong[0] >= 400, (first, again, wrong)
    with open(lab.home('b') + '/home/mlx-starts') as f: assert len(f.readlines()) == 1


def copied(lab):
    """An MLX model of b's looked at from a, and copied to a (model_setup): asked first, followed to its end, the same files, and none asked for again."""
    files = has_mlx(lab, os.urandom(20_000_000))
    lab.host('a'); lab.host('b')
    def snap(name): return os.path.join(lab.home(name), 'cache/huggingface/hub/models--org--Tiny-4bit')
    lab.link('a', 'b')
    def ask(what, **m):
        return lab.ask('a', None, {'op': 'model_setup', 'what': what, 'req': 9, **m})
    # (b's models are in its hello once it has looked for them)
    try: lab.until(20, "b's model seen from a", lambda: 'org/Tiny-4bit' in ask('where', models=['org/Tiny-4bit'], host='b', kind='mlx').get('said', ''))
    except Failed: print('   told:', ask('where', models=['org/Tiny-4bit'], host='b', kind='mlx'), json.dumps(lab.server('a')['mesh']['members'])[:1500]); raise
    first = ask('copy', models=['org/Tiny-4bit'], host='b', kind='mlx')
    assert first.get('token') and 'org/Tiny-4bit' in first.get('ask', ''), first
    assert not os.path.exists(snap('a')), 'copied before it was agreed'
    begun = ask('copy', models=['org/Tiny-4bit'], host='b', kind='mlx', agreed=first['token'])
    assert begun.get('id'), begun
    last = {}
    def over():
        last.update(ask('job', id=begun['id']))
        return last.get('running') is False
    took = lab.until(60, 'copied', over)
    print(f"   20 MB in {took:.1f} s: {last['said'].replace(lab.dir, 'DIR')}")
    for f, b in files.items():
        with open(os.path.join(snap('a'), 'snapshots/abc123', f), 'rb') as got: assert got.read() == b, f
    with open(os.path.join(snap('a'), 'refs/main')) as got: assert got.read().strip() == 'abc123'


def linked(lab):
    """Two hosts link, each way round; what one's asked of the other is answered; a chat listing comes through."""
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    a, b = lab.id('a'), lab.id('b')
    lab.until(5, 'b linked to a', lambda: lab.hops('b', 'a') == 1)
    assert lab.hello('a', b) < 5 and lab.hello('b', a) < 5
    got = lab.ask('a', b, {'op': 'subscribe', 'req': 3})
    assert got['op'] == 'sessions' and got['req'] == 3 and got['server']['id'] == b, str(got)[:300]
    got = lab.ask('a', b, {'op': 'nonesuch', 'req': 4})
    assert got['op'] == 'error' and got['req'] == 4, got
    # (nobody's passed on by a member)
    got = lab.ask('a', b, {'op': 'relay', 'to': a, 'req': 5})
    print('   relay through a member:', str(got)[:160])
    # (and off, and on again)
    assert lab.ask('a', None, {'op': 'deactivate', 'id': b, 'req': 6}) == {'op': 'deactivated', 'req': 6, 'any': True}
    lab.until(5, 'not linked', lambda: lab.hops('a', 'b') is None and lab.hops('b', 'a') is None)
    assert lab.ask('a', None, {'op': 'activate', 'id': b, 'req': 7})['any'] is True
    lab.until(30, 'linked again', lambda: lab.hops('a', 'b') == 1)


def held(lab):
    """A chat that may do less than its machine does no more elsewhere: a host that goes by that holds it to it, and nothing's
    opened to one that doesn't. The machine unlinked, what its id was given there goes."""
    chats = {'11111111-1111-4111-8111-111111111111': 'baude_read', '22222222-2222-4222-8222-222222222222': 'none', '33333333-3333-4333-8333-333333333333': None}
    if not lab.is_ours('a'): return print('   (only a host of ours has such chats)')
    os.makedirs(lab.home('a') + '/state/sessions', 0o700)
    for id, level in chats.items():
        kept = {'id': id, 'cwd': lab.dir, 'created': 1.0, 'options': {}, 'profiles': {}}
        if level: kept['policy'] = {'sandbox': 'workspace', 'level': level}
        lab.write('a', f'state/sessions/{id}.json', json.dumps(kept))
    # (chats of other operators: one who may do nothing on b, one who may read there, one who may do it all)
    people = {n: (f'{n}5555555-5555-4555-8555-555555555555', f'{n}a000000-0000-8000-8000-000000000001', level) for n, level in ((5, None), (6, 'host_read'), (7, 'host_write'))}
    for id, operator, _ in people.values():
        lab.write('a', f'state/sessions/{id}.json', json.dumps({'id': id, 'cwd': lab.dir, 'created': 1.0, 'options': {}, 'profiles': {}, 'operator': operator}))
    if lab.is_ours('b'):
        os.makedirs(lab.home('b') + '/state', 0o700)
        # (on their own machine they may do it all: what holds them is what b gives them)
        lab.write('a', 'state/access.json', json.dumps({'grants': [{'who': f'operator:{o}', 'level': 'host_write', 'by': None, 'at': 1.0} for _, o, _ in people.values()]}))
        lab.write('b', 'state/access.json', json.dumps({'grants': [{'who': f'operator:{o}', 'level': l, 'by': None, 'at': 1.0} for _, o, l in people.values() if l]}))
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    a, b = lab.id('a'), lab.id('b')
    lab.until(5, 'b linked to a', lambda: lab.hops('b', 'a') == 1)
    says = [m.get('acts') for m in lab.server('a')['mesh']['members']]
    # (asks for Host Write, and changes nothing)
    ask = {'op': 'unlink', 'id': '99999999-9999-4999-8999-999999999999', 'req': 1}
    full, limited, nothing = '33333333-3333-4333-8333-333333333333', '11111111-1111-4111-8111-111111111111', '22222222-2222-4222-8222-222222222222'
    def said(chat, msg=ask):
        try: got = lab.ask('a', b, msg, chat=chat)
        except Failed as e: return str(e)
        return str(got.get('code') or got.get('error') or got['op'])
    got = {k: said(c) for k, c in {'the machine': None, 'full': full, 'limited': limited, 'nothing': nothing, 'not here': '44444444-4444-4444-8444-444444444444'}.items()}
    read = {'op': 'subscribe', 'req': 2}
    acting = [said(people[n][0]) for n in (5, 6, 7)]
    # (a chat listing with nothing in it, or what may be read)
    print(f'   for others: Host Write asked for one with nothing, Host Read, Host Write: {acting}')
    print(f'   says acts: {says}; Host Write asked by {got}; the chats asked for: limited {said(limited, read)}, nothing {said(nothing, read)}')
    if not lab.is_ours('b'):
        # (a host of before operators lets nobody elsewhere unlink: what matters is that it was asked)
        assert got['the machine'] == got['full'] == 'access_denied', got
        assert all('older code' in x for x in acting + [got[k] for k in ('limited', 'nothing', 'not here')]), (acting, got)
        return
    assert acting == ['access_denied', 'access_denied', 'unlinked'], acting
    assert says == [True] and got['the machine'] == got['full'] == 'unlinked', (says, got)
    assert all(got[k] == 'access_denied' for k in ('limited', 'nothing', 'not here')), got
    assert said(limited, read) == 'sessions', said(limited, read)
    def grants():
        with open(lab.home('b') + '/state/access.json') as f: return {g['who']: g['level'] for g in json.load(f)['grants']}
    assert grants().get(f'machine:{a}') == 'host_write', grants()
    assert lab.ask('b', None, {'op': 'unlink', 'id': a, 'req': 1})['any'] is True
    lab.until(5, 'its level gone', lambda: f'machine:{a}' not in grants())


def models(lab):
    """A model server of b's (a stand-in, on this machine) asked from a, through a's own proxy: its answer as it comes."""
    asked = []
    class Lab(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'
        def log_message(self, *_): pass
        def do_GET(self):
            out = json.dumps({'object': 'list', 'data': [{'id': 'tiny', 'object': 'model'}]}).encode()
            self.send_response(200); self.send_header('Content-Type', 'application/json'); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
        def do_POST(self):
            body = self.rfile.read(int(self.headers['Content-Length']))
            asked.append((self.path, dict(self.headers), body))
            wait, code = (17, 200) if b'slow' in body[:100] else (0, 418 if b'odd' in body[:100] else 200)
            time.sleep(wait)
            self.send_response(code); self.send_header('Content-Type', 'text/event-stream'); self.send_header('X-Own', '1'); self.send_header('Transfer-Encoding', 'chunked'); self.end_headers()
            for part in (b'one ', b'two ', b'x' * 300_000):
                self.wfile.write(b'%x\r\n%s\r\n' % (len(part), part)); self.wfile.flush(); time.sleep(0.5)
            self.wfile.write(b'0\r\n\r\n')
    served = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Lab)
    threading.Thread(target=served.serve_forever, daemon=True).start()
    try:
        os.makedirs(lab.home('b') + '/config/baude')
        lab.write('b', 'config/baude/settings.json', json.dumps({'endpoints': [{'id': 'lab', 'url': f'http://127.0.0.1:{served.server_port}/v1', 'name': 'Lab', 'key': 'labs-own'}]}))
        lab.host('a'); lab.host('b')
        lab.link('a', 'b')
        def told():
            try:
                with open(lab.home('a') + '/run/mesh-endpoints.json') as f: return [e for e in json.load(f)['endpoints'] if e['provider'] == 'openai/lab']
            except OSError: return []
        lab.until(30, "b's models told of on a", told)
        at = told()[0]
        def ask(path, body=None, key=at['key'], **headers):
            r = urllib.request.Request(at['url'] + path, body, {'Authorization': f'Bearer {key}', 'Content-Type': 'application/json', **headers})
            began, first, got = time.time(), None, b''
            try: res = urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r, timeout=60)
            except urllib.error.HTTPError as e: res = e
            while part := res.read1(65536):
                first = first or time.time() - began
                got += part
            return res.status, dict(res.headers), got, first, time.time() - began
        status, headers, got, first, took = ask('/chat', b'{"model":"tiny"}')
        assert status == 200 and got == b'one two ' + b'x' * 300_000, (status, len(got), got[:50])
        headers = {k.title(): v for k, v in headers.items()}      # (the Rust host's are in small letters)
        assert headers.get('Content-Type') == 'text/event-stream' and 'X-Own' not in headers, headers
        assert took - first > 0.8, f'not as it comes: {first:.2f} of {took:.2f} s'
        assert asked[0][0].endswith('/chat') and asked[0][2] == b'{"model":"tiny"}' and {k.lower(): v for k, v in asked[0][1].items()}.get('authorization') == 'Bearer labs-own', asked[0][:2]
        big = b'{"t":"' + b'y' * 3_000_000 + b'"}'
        assert ask('/chat', big)[0] == 200 and asked[1][2] == big
        assert ask('/chat', b'odd')[0] == 418
        assert ask('/models')[0] == 200
        refused = ask('/chat', b'{}', key='wrong')
        assert refused[0] == 401 and len(asked) == 3, refused[:3]
        slow = ask('/chat', b'slow')
        print(f'   first words after {first:.2f} s of {took:.2f}; a model silent for 17 s: {slow[0]} after {slow[4]:.1f} s')
        assert slow[0] == 200 or not lab.is_ours('a'), slow[:3]      # (the Rust host's gives up at 16 s)
        lab.kill('b')
        gone = ask('/chat', b'{}')
        print(f'   its host gone: {gone[0]} {gone[2][:120]} after {gone[4]:.1f} s')
        assert gone[0] in (404, 502)
    finally: served.shutdown()


# Stands in for pi-claude: its tools asked for at once, then what it's told answered.
PI = """#!/usr/bin/python3 -IS
import json, os, signal, subprocess, sys
signal.signal(signal.SIGTERM, signal.SIG_IGN)
def say(m): print(json.dumps(m), flush=True)
args = sys.argv[1:]
servers = json.loads(args[args.index('--mcp-config') + 1])['mcpServers']
kept = os.environ.get('BAUDE_PI_SESSIONS')
files = {os.path.relpath(os.path.join(at, f), kept): open(os.path.join(at, f)).read() for at, _, fs in os.walk(kept) for f in fs} if kept else {}
say({'type': 'began', 'args': args, 'cwd': os.getcwd(), 'files': files, 'env': {k: v for k, v in os.environ.items() if 'BAUDE_' in k}, 'mode': oct(os.stat('.').st_mode)[-3:]})
print('a word on stderr', file=sys.stderr, flush=True)
tools = {n: subprocess.Popen([s['command'], *s['args']], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) for n, s in servers.items()}
for line in sys.stdin:
    m = json.loads(line)
    if m['type'] == 'call':
        t = tools[m['tool']]
        t.stdin.write(json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': 'tools/call', 'text': 'q' * m['size']}) + chr(10)); t.stdin.flush()
        got = t.stdout.readline()
        say({'type': 'called', 'size': len(json.loads(got)['result']) if got else -1})
    if m['type'] == 'gone': say({'type': 'gone', 'code': tools[m['tool']].wait(10)})
    if m['type'] == 'die': sys.exit(7)
    if m['type'] == 'control_request': say({'type': 'control_response', 'response': {'subtype': 'success', 'request_id': m['request_id'], 'response': {}}})
    if m['type'] == 'user':
        what, sid = m['message']['content'], args[args.index('--resume') + 1]
        if what == 'WAIT': signal.pause()
        def rpc(id, method, params):
            t = tools['host']
            t.stdin.write(json.dumps({'jsonrpc': '2.0', 'id': id, 'method': method, 'params': params}) + chr(10)); t.stdin.flush()
            return json.loads(t.stdout.readline() or '{}')
        said = ' '.join(files)
        if what.startswith('READ '):
            call = {'file_path': what[5:]}
            rpc(1, 'initialize', {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': 'pi', 'version': '1'}})
            say({'type': 'assistant', 'message': {'role': 'assistant', 'content': [{'type': 'tool_use', 'id': 't1', 'name': 'mcp__host__Read', 'input': call}]}})
            said = json.dumps(rpc(2, 'tools/call', {'name': 'Read', 'arguments': call}))
        say({'type': 'stream_event', 'event': {'type': 'content_block_delta', 'index': 0, 'delta': {'type': 'text_delta', 'text': said}}})
        say({'type': 'assistant', 'message': {'role': 'assistant', 'content': [{'type': 'text', 'text': said}]}})
        head = {'type': 'session', 'id': sid, 'timestamp': '2030-01-02T03:04:05.678Z', 'cwd': os.getcwd()}
        was = sum(len(x.splitlines()) - 1 for x in files.values())
        turns = globals().get('turns', 0)
        say({'type': 'system', 'subtype': 'baude_pi_session', 'header': head, 'from': was + turns, 'entries': [{'type': 'message', 'said': what}]})
        turns += 1
        say({'type': 'result', 'subtype': 'success', 'is_error': False, 'session_id': sid, 'result': said, 'num_turns': 1, 'duration_ms': 1, 'duration_api_ms': 1})
while 'ollama/deaf' in args: signal.pause()
say({'type': 'over'})
"""


class Asker:
    """A caller's connection to a member through a host: what it's said kept, by what it is."""
    def __init__(self, lab, name, member):
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(lab.socket(name)); self.s.settimeout(30)
        self.f, self.errs = self.s.makefile('r', encoding='utf-8'), []
        self.say({'op': 'relay', 'to': member, 'req': 0}); self.hear('relayed')

    def say(self, m): self.s.sendall((json.dumps(m) + '\n').encode())
    def hear(self, *ops):
        while line := self.f.readline():
            got = json.loads(line)
            if got['op'] in ops: return got
            if got['op'] == 'error': raise Failed(str(got))
            # (a run that's over: its tools' ends may come after its own)
            if got['op'] == 'err': self.errs.append(got['line'])
            elif got['op'] not in ('ping', 'mcp_close'): raise Failed(f'{ops} awaited, not {line[:300]}; on its stderr: {self.errs[-20:]}')
        raise Failed(f'closed, {ops} awaited')
    def out(self): return json.loads(self.hear('out')['line'])
    def close(self): self.f.close(); self.s.close()


def stopped(lab):
    """A host told to stop ends the agents it runs for others, also one that heeds no SIGTERM."""
    has_pi(lab, 'b')
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    c = Asker(lab, 'a', lab.id('b'))
    c.say({'op': 'agent', 'req': 5, 'model': 'ollama/deaf', 'mode': 'default', 'servers': ['notes'], 'cwd': '/their/folder', 'sessions': {}})
    c.hear('agent_started'); c.out()
    agents = lambda: [x for x in lab.running('b/').values() if 'pi-claude' in x]
    assert agents(), lab.running()
    p = lab.hosts.pop('b'); began = time.time()
    p.terminate()
    try: p.wait(30)
    finally: p.kill(); p.wait()
    took = time.time() - began
    try: lab.until(10, 'its agent gone', lambda: not agents())
    except Failed:
        if lab.is_ours('b'): raise
        return print('   the Rust host leaves it running')
    print(f'   the host gone in {took:.1f} s, its agent in {time.time() - began:.1f} s')


def has_pi(lab, name):
    at = lab.home(name) + '/bin'
    os.makedirs(at)
    lab.write(name, 'bin/pi-claude', PI); os.chmod(at + '/pi-claude', 0o700)
    lab.more[name] = {'BAUDE_PI': at + '/pi-claude', 'BAUDE_PI_CLAUDE': at + '/pi-claude', 'TMPDIR': lab.home(name) + '/tmp'}


class Window:
    """An app's connection to a chat of a host."""
    def __init__(self, lab, name, chat):
        self.lab, self.name, self.chat, self.n = lab, name, chat, 0
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(lab.socket(name)); self.s.settimeout(30)
        self.f = self.s.makefile('r', encoding='utf-8')
        self.say({'op': 'hello', 'client': 'gpui', 'version': 57}); self.say({'op': 'attach', 'session': chat, 'live': True})

    def say(self, m): self.n += 1; self.s.sendall((json.dumps({'req': self.n, **m}) + '\n').encode())
    def send(self, text): self.say({'op': 'input', 'session': self.chat, 'msg': {'type': 'user', 'message': {'role': 'user', 'content': text}}})
    def till(self, last, seconds=40):
        """What the chat's told till `last` says so of a line: its agent's messages, then that line."""
        out, by = [], time.time() + seconds
        while time.time() < by:
            self.s.settimeout(max(by - time.time(), 0.1))
            try: line = self.f.readline()
            except OSError: break
            if not line: break
            got = json.loads(line)
            if got['op'] == 'error': raise Failed(f'{got}; before it: {out[-6:]}')
            if got['op'] in ('claude', 'exited'): out.append(got.get('msg') or got)
            if last(got): return out
        raise Failed(f'never heard; the last of it: {json.dumps(out[-12:])[:2500]}\n{self.lab.logs()}')
    def turn(self, text):
        self.send(text)
        return self.till(lambda m: m.get('msg', {}).get('type') == 'result')


def elsewhere(lab):
    """A chat on a whose model b runs: its tools act on a, pi's session is kept on a, and it goes on in the next run."""
    chat = '77777777-7777-4777-8777-777777777777'
    has_pi(lab, 'b')
    lab.host('b')
    b, work = lab.id('b'), lab.home('a') + '/work'
    for d in (work, lab.home('a') + '/state/sessions'): os.makedirs(d, 0o700)
    lab.write('a', 'work/notes.txt', 'only on this machine\n')
    lab.write('a', f'state/sessions/{chat}.json', json.dumps({'id': chat, 'cwd': work, 'created': 1.0, 'options': {}, 'profiles': {}, 'model': f'agent/{b}/ollama/tiny'}))
    lab.host('a')
    lab.link('a', 'b')
    lab.until(5, 'b linked to a', lambda: lab.hops('b', 'a') == 1)
    w = Window(lab, 'a', chat)
    began = time.time()
    got = w.turn(f'READ {work}/notes.txt')
    kinds = [m.get('type') for m in got]
    uses = [c for m in got if m.get('type') == 'assistant' for c in m['message']['content'] if c['type'] == 'tool_use']
    print(f'   answered in {time.time() - began:.1f} s: {kinds}', [m['text'] for m in got if m.get('type') == '_stderr'])
    assert uses and uses[0]['name'] == 'Read', got
    assert 'only on this machine' in got[-1]['result'] and 'missing' not in json.dumps(got), got[-1]
    at = lab.home('a') + '/data/baude/pi/sessions'
    kept = lambda: [open(os.path.join(at, f)).read().splitlines() for f in (os.listdir(at) if os.path.isdir(at) else []) if f.endswith('.jsonl')]
    lab.until(5, "pi's session kept", lambda: kept() and len(kept()[0]) == 2)
    head = json.loads(kept()[0][0])
    assert head['id'] == chat and head['cwd'] == work, head
    assert w.turn('AGAIN')[-1]['result'] == ''
    lab.until(5, "pi's session gone on", lambda: len(kept()[0]) == 3)
    # stopped, and taken up by the next run, which has what the last one said
    w.say({'op': 'stop', 'session': chat}); w.till(lambda m: m['op'] == 'exited')
    left = lambda: [f for f in os.listdir(lab.home('b') + '/tmp') if f.startswith('baude-agent-')]
    lab.until(10, 'nothing left of it on b', lambda: not left())
    again = w.turn('MORE')[-1]['result']
    assert again.endswith(f'_{chat}.jsonl') and len(again.split()) == 1, again
    lab.until(5, "pi's session gone on in the same file", lambda: len(kept()) == 1 and len(kept()[0]) == 4)
    # started on it by an app, and one on a member that isn't there refused
    if lab.is_ours('a') or lab.is_ours('b'):
        got = lab.ask('a', None, {'op': 'start', 'cwd': work, 'prompt': f'READ {work}/notes.txt', 'model': f'agent/{b}/ollama/tiny', 'req': 8})
        assert got['op'] == 'started' and got['session']['model'] == f'agent/{b}/ollama/tiny', got
        more = Window(lab, 'a', got['session']['id']).turn(f'READ {work}/notes.txt')
        assert 'only on this machine' in more[-1]['result'], more
        no = lab.ask('a', None, {'op': 'start', 'cwd': work, 'prompt': 'Hello', 'model': 'agent/0a0a0a0a-0000-4000-8000-000000000000/ollama/tiny', 'req': 10})
        assert no['op'] == 'error', no
        print('   one that is not there:', no['error'])
    # its host gone in the middle
    w.send('WAIT'); time.sleep(1); lab.kill('b')
    began = time.time()
    said = w.till(lambda m: m['op'] == 'exited')
    print(f'   its host gone: told in {time.time() - began:.1f} s: {[m["text"] for m in said if m.get("type") == "_stderr"]}')
    assert any('is gone' in m.get('text', '') for m in said), said
    w.send('ANYBODY?')
    said = w.till(lambda m: m['op'] == 'exited')
    print(f'   and then: {[m["text"] for m in said if m.get("type") == "_stderr"]}')
    assert any("couldn't reach" in m.get('text', '') for m in said), said


def agents(lab):
    """A model of b's run there as an agent for a caller on a, its tools carried back to the caller."""
    has_pi(lab, 'b')
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    b = lab.id('b')
    left = lambda: [f for f in os.listdir(lab.home('b') + '/tmp') if f.startswith('baude-agent-')]
    refused = lab.ask('a', b, {'op': 'agent', 'model': 'opus', 'req': 1})
    assert refused['op'] == 'error' and 'not a model run as an agent' in refused['error'], refused
    session = '{"type":"session","cwd":"/elsewhere"}\n{"type":"message"}\n'
    ask = {'op': 'agent', 'req': 5, 'model': 'ollama/tiny', 'mode': 'default', 'effort': 'high', 'resume': 'chat-1', 'servers': ['notes', 'host', '../no'], 'cwd': '/their/folder', 'append_system_prompt': 'You are Sam.',
           'sessions': {'2026_chat-1.jsonl': base64.b64encode(session.encode()).decode(), '../chat-1': 'eA==', 'other.jsonl': 'eA=='}}
    c = Asker(lab, 'a', b)
    c.say(ask)
    started = c.hear('agent_started')
    assert started['req'] == 5 and started['run'], started
    began = c.out()
    args = began['args']
    assert args[args.index('--model') + 1] == 'ollama/tiny' and args[args.index('--effort') + 1] == 'high' and args[args.index('--resume') + 1] == 'chat-1' and args[args.index('--append-system-prompt') + 1] == 'You are Sam.', args
    assert list(began['files']) == ['2026_chat-1.jsonl'] and json.loads(began['files']['2026_chat-1.jsonl'].splitlines()[0])['cwd'] == began['cwd'], began
    assert began['mode'] == '700' and began['env']['BAUDE_TOOLS_CWD'] == '/their/folder' and began['env']['BAUDE_PI_RELAY'] == '1', began
    opened = {}
    for _ in range(2):
        got = c.hear('mcp_open')
        opened[got['name']] = got['conn']
    assert sorted(opened) == ['host', 'notes'], opened
    # (a long call and a long answer)
    for size in (10, 1_000_000):
        c.say({'op': 'in', 'line': json.dumps({'type': 'call', 'tool': 'notes', 'size': size})})
        call = c.hear('mcp')
        said = json.loads(call['line'])
        assert call['conn'] == opened['notes'] and said['method'] == 'tools/call' and len(said['text']) == size, (call['conn'], opened)
        c.say({'op': 'mcp', 'conn': call['conn'], 'line': json.dumps({'jsonrpc': '2.0', 'id': 1, 'result': 'r' * size})})
        assert c.out() == {'type': 'called', 'size': size}
    def waited():
        got = lab.ask('b', None, {'op': 'restart_status', 'req': 1})
        return [x for x in got['blockers'] if x['kind'] == 'agent']
    blockers = waited()
    assert len(blockers) == 1 and blockers[0]['name'] == 'ollama/tiny' and blockers[0]['session'] == 'chat-1' and blockers[0]['host'] == lab.id('a'), blockers
    c.say({'op': 'mcp_close', 'conn': opened['host']})
    if lab.is_ours('b'):
        # (the Rust one's relay stays till it's next written to)
        c.say({'op': 'in', 'line': json.dumps({'type': 'gone', 'tool': 'host'})})
        assert c.out() == {'type': 'gone', 'code': 0}
    c.say({'op': 'in', 'line': json.dumps({'type': 'die'})})
    # (its tools' relays end with it, in any order)
    got = c.hear('exit', 'mcp_close')
    while got['op'] != 'exit': got = c.hear('exit', 'mcp_close')
    assert got['code'] == 7, got
    lab.until(5, 'its folder gone', lambda: not left())
    # another on the same connection; its input closed
    c.say({**ask, 'servers': [], 'persist': False}); c.hear('agent_started')
    assert c.out()['files'] == {}
    c.say({'op': 'close'})
    assert c.out() == {'type': 'over'} and c.hear('exit')['code'] == 0
    # one that heeds no ending is made to
    c.say({**ask, 'servers': [], 'model': 'ollama/deaf'}); c.hear('agent_started'); c.out()
    twice = time.time()
    c.say({'op': 'kill'})
    while (got := c.hear('exit', 'out'))['op'] != 'exit': pass
    print(f'   killed after {time.time() - twice:.1f} s: {got["code"]}')
    assert got['code'] == -9 and 4 < time.time() - twice < 8
    # its caller gone, it goes
    c.say({**ask, 'servers': ['notes']}); c.hear('agent_started'); c.out()
    assert left()
    c.close()
    took = lab.until(20, 'the agent gone with its caller', lambda: not left())
    lab.until(10, 'nothing it waits for', lambda: not waited())
    print(f'   gone with its caller after {took:.1f} s')


def begins(lab):
    """`connect` where there's no host: it starts one, which stays when it's gone and is found by the next; it's told to update itself if asked."""
    for ours, flags in ((OURS, []), (OURS, ['--auto-update'])):
        name = 'z' + str(len(flags)); home = lab.home(name)
        for d in ('run', 'home', 'data', 'config', 'cache', 'state'): os.makedirs(os.path.join(home, d), 0o700)
        env = rig.env_of(pathlib.Path(home))
        started = lambda: list(lab.running(name + '/'))
        def once():
            p = subprocess.Popen(rig.boxed(home, [ours, *flags, 'connect']), env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            late = threading.Timer(40, p.kill); late.start()
            try:
                p.stdin.write(json.dumps(HELLO) + '\n'); p.stdin.flush()
                line = p.stdout.readline()
                if not line: raise Failed(p.stderr.read())
                p.stdin.close()
                assert p.wait() == 0, p.stderr.read()
                return json.loads(line)['server']['id']
            finally: late.cancel(); p.kill(); p.wait()
        try:
            began = time.time(); first = once(); took = time.time() - began
            pids = started()
            assert len(pids) == 1, pids
            with open(f'/proc/{pids[0]}/cmdline') as f: args = f.read().split('\0')
            began = time.time()
            assert once() == first
            print(f'   {" ".join(args[1:]).strip()}: answered in {took:.2f} s, and the next in {time.time() - began:.2f} s')
            assert args[1] == 'serve' and ('--auto-update' in args) == bool(flags), args
        finally:
            for pid in started(): os.kill(pid, signal.SIGKILL)


# Stands in for pi-claude as a chat has it: it reads a file by the tool of the chat's own host, and tells what it kept.
PI_CHAT = """#!/usr/bin/python3 -IS
import json, os, signal, subprocess, sys
def say(m): print(json.dumps(m), flush=True)
args = sys.argv[1:]
of = lambda flag: args[args.index(flag) + 1] if flag in args else ''
sid, model = of('--resume') or of('--session-id'), of('--model')
servers = json.loads(of('--mcp-config') or '{"mcpServers":{}}')['mcpServers']
s = servers['host']
host = subprocess.Popen([s['command'], *s['args']], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
def call(id, method, params):
    host.stdin.write(json.dumps({'jsonrpc': '2.0', 'id': id, 'method': method, 'params': params}) + chr(10)); host.stdin.flush()
    while True:
        got = json.loads(host.stdout.readline())
        if got.get('id') == id: return got
call(1, 'initialize', {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': 'pi', 'version': '1'}})
turn = 0
for line in sys.stdin:
    m = json.loads(line)
    if m['type'] == 'control_request':
        say({'type': 'control_response', 'response': {'subtype': 'success', 'request_id': m['request_id'], 'response': {'commands': [], 'models': []}}})
    if m['type'] == 'user':
        turn += 1
        say({'type': 'system', 'subtype': 'init', 'session_id': sid, 'model': model, 'cwd': os.getcwd(), 'tools': []})
        text = m['message']['content']
        if not isinstance(text, str): text = ' '.join(x.get('text', '') for x in text)
        file = text.split()[-1]
        got = call(turn + 1, 'tools/call', {'name': 'Read', 'arguments': {'file_path': file}})
        read = ' '.join(x.get('text', '') for x in got.get('result', {}).get('content', [])) or json.dumps(got)
        say({'type': 'assistant', 'message': {'id': f'm{turn}', 'role': 'assistant', 'content': [{'type': 'tool_use', 'id': f't{turn}', 'name': 'mcp__host__Read', 'input': {'file_path': file}}]}})
        say({'type': 'assistant', 'message': {'id': f'n{turn}', 'role': 'assistant', 'content': [{'type': 'text', 'text': f'{model} turn {turn} read: {read}'}]}})
        say({'type': 'system', 'subtype': 'baude_pi_session', 'header': {'type': 'session', 'id': sid, 'timestamp': 't', 'cwd': os.getcwd()}, 'from': turn - 1, 'entries': [{'type': 'message', 'turn': turn}]})
        say({'type': 'result', 'subtype': 'success', 'is_error': False, 'result': read, 'session_id': sid})
"""


def hosted(lab):
    """A chat on a run by a model of b's: its tools here, its conversation kept here, another model picked, b gone."""
    os.makedirs(lab.home('b') + '/bin')
    lab.write('b', 'bin/pi-claude', PI_CHAT); os.chmod(lab.home('b') + '/bin/pi-claude', 0o700)
    lab.more['b'] = {'BAUDE_PI': lab.home('b') + '/bin/pi-claude', 'BAUDE_PI_CLAUDE': lab.home('b') + '/bin/pi-claude', 'TMPDIR': lab.home('b') + '/tmp'}
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    b, folder = lab.id('b'), lab.home('a') + '/home'
    lab.write('a', 'home/note.txt', 'plums and pears')
    refused = lab.ask('a', None, {'op': 'start', 'cwd': folder, 'model': 'agent/99999999-1111-4111-8111-111111111111/ollama/tiny', 'req': 1})
    print('   of a host that is not reached:', str(refused)[:200])
    assert refused['op'] == 'error', refused
    got = lab.ask('a', None, {'op': 'start', 'cwd': folder, 'model': f'agent/{b}/ollama/tiny', 'req': 1})
    assert 'session' in got, got
    s = got['session']['id']
    heard, line = [], socket.socket(socket.AF_UNIX)
    line.connect(lab.socket('a'))
    def listen():
        for x in line.makefile('r', encoding='utf-8'): heard.append(json.loads(x))
    threading.Thread(target=listen, daemon=True).start()
    def tell(m): line.sendall((json.dumps(m) + '\n').encode())
    tell({'op': 'attach', 'session': s, 'live': True, 'req': 2})
    msgs = lambda: [x['msg'] for x in list(heard) if x.get('op') == 'claude']
    results = lambda: [m for m in msgs() if m['type'] == 'result']
    def message(n, text): tell({'op': 'input', 'session': s, 'msg': {'type': 'user', 'uuid': f'66666666-1111-4111-8111-11111111111{n}', 'message': {'role': 'user', 'content': text}}, 'req': 10 + n})
    def said(): return [c for m in msgs() if m['type'] == 'assistant' for c in m['message']['content']]
    def turn(n, text):
        message(n, text)
        try: lab.until(20, f'turn {n} over', lambda: len(results()) >= n)
        except Failed:
            print('   heard:', json.dumps(heard)[-3000:]); raise
    try:
        turn(1, f'read {folder}/note.txt')
        words = [c for c in said() if c['type'] == 'text'][-1]['text']
        assert words.startswith('ollama/tiny turn 1') and 'plums and pears' in words, words
        assert [c['name'] for c in said() if c['type'] == 'tool_use'] == ['Read'], said()
        turn(2, f'read {folder}/note.txt')
        assert 'turn 2' in [c for c in said() if c['type'] == 'text'][-1]['text'], said()[-1]
        def kept(): return [json.loads(l) for d, _, fs in os.walk(lab.home('a')) for f in fs if f.endswith('.jsonl') and d.endswith('pi/sessions') for l in open(os.path.join(d, f))]
        lab.until(5, "pi's session kept on a", lambda: [x.get('turn') for x in kept() if x['type'] == 'message'] == [1, 2])
        tell({'op': 'input', 'session': s, 'msg': {'type': 'control_request', 'request_id': 'r1', 'request': {'subtype': 'set_model', 'model': f'agent/{b}/ollama/other'}}, 'req': 20})
        turn(3, f'read {folder}/note.txt')
        words = [c for c in said() if c['type'] == 'text'][-1]['text']
        assert words.startswith('ollama/other turn 1'), words
        lab.kill('b')
        took = lab.until(40, 'the chat told b is gone', lambda: any(m['type'] == '_stderr' for m in msgs()))
        print(f'   b gone, said after {took:.1f} s:', [m['text'] for m in msgs() if m['type'] == '_stderr'])
        lab.until(10, 'its agent gone', lambda: any(x.get('op') == 'exited' for x in list(heard)))
    finally: line.close()


# Stands in for node running pi: what it's told is asked of the model its models.json names, and the answer said as pi says one.
NODE = """#!/usr/bin/python3 -IS
import json, os, sys, urllib.request
def say(**m): print(json.dumps(m), flush=True)
provider = list(json.load(open(os.environ['PI_CODING_AGENT_DIR'] + '/models.json'))['providers'].values())[0]
for line in sys.stdin:
    m = json.loads(line)
    if m['type'] == 'get_session_stats': say(type='response', id=m.get('id'), command=m['type'], success=True, data={'contextUsage': {'tokens': 7, 'contextWindow': 32768}})
    if m['type'] != 'prompt': continue
    say(type='response', id=m.get('id'), success=True)
    say(type='message_start', message={'role': 'assistant'})
    r = urllib.request.Request(provider['baseUrl'] + '/chat/completions', json.dumps({'model': provider['models'][0]['id'], 'said': m['message']}).encode(), {'Authorization': 'Bearer ' + provider['apiKey'], 'Content-Type': 'application/json'})
    try: got = urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r, timeout=60).read().decode()
    except Exception as e: got = repr(e)
    say(type='message_end', message={'role': 'assistant', 'content': [{'type': 'text', 'text': got}], 'usage': {'input': 5, 'output': 2, 'totalTokens': 7}, 'stopReason': 'stop'})
    say(type='agent_settled')
"""


def by_proxy(lab):
    """A chat on a run by pi there, on a model an HTTP server of b's has: asked through a's proxy and the mesh."""
    if not lab.is_ours('a'): return
    asked = []
    class Served(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_): pass
        def said(self, m):
            out = json.dumps(m).encode()
            self.send_response(200); self.send_header('Content-Type', 'application/json'); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
        def do_GET(self): self.said({'object': 'list', 'data': [{'id': 'tiny', 'object': 'model'}]})
        def do_POST(self):
            m = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            asked.append((self.headers['Authorization'], m)); self.said({'answered': m['said']})
    served = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Served)
    threading.Thread(target=served.serve_forever, daemon=True).start()
    try:
        for d in ('a/bin', 'b/config/baude'): os.makedirs(lab.home(d))
        lab.write('b', 'config/baude/settings.json', json.dumps({'endpoints': [{'id': 'lab', 'url': f'http://127.0.0.1:{served.server_port}/v1', 'name': 'Lab', 'key': 'labs-own'}]}))
        for f, text in (('node', NODE), ('pi', '#!/bin/sh\n')): lab.write('a', 'bin/' + f, text); os.chmod(lab.home('a') + '/bin/' + f, 0o700)
        lab.more['a'] = {'BAUDE_PI': lab.home('a') + '/bin/pi', 'PATH': lab.home('a') + '/bin:/usr/bin:/bin'}
        lab.host('a'); lab.host('b')
        lab.link('a', 'b')
        def offered():
            try:
                with open(lab.home('a') + '/run/mesh-endpoints.json') as f: return [e for e in json.load(f)['endpoints'] if e['provider'] == 'openai/lab']
            except OSError: return []
        lab.until(30, "b's models told of on a", offered)
        model = f"openai/{offered()[0]['id']}/tiny"
        began = lab.ask('a', None, {'op': 'start', 'cwd': lab.home('a') + '/home', 'model': model, 'prompt': 'Hello there', 'req': 1})
        assert 'session' in began, began
        s = began['session']['id']
        def lines(): return [json.loads(l) for d, _, fs in os.walk(lab.home('a')) for f in fs if f == s + '.jsonl' for l in open(os.path.join(d, f))]
        try: lab.until(20, 'answered', lambda: any(x.get('type') == 'assistant' for x in lines()))
        except Failed: print('   kept:', json.dumps(lines())[:1500], '; asked:', asked); raise
        answer = [x for x in lines() if x.get('type') == 'assistant'][-1]
        print('   on', model, 'it said', json.dumps(answer['message']['content'])[:200])
        def full(): return (lab.ask('a', None, {'op': 'attach', 'session': s, 'req': 2})['session'].get('context') or {}).get('totalTokens')
        lab.until(6, 'how full its context is, known', lambda: full() == 7)
        assert 'Hello there' in json.dumps(answer) and asked[0][0] == 'Bearer labs-own' and asked[0][1]['model'] == 'tiny', (answer, asked)
    finally: served.shutdown()


def chats(lab):
    """A chat started and written to from another machine, by its person and by a chat there: taken once, said to be whose it is, and answered."""
    full, limited = '33333333-3333-4333-8333-333333333333', '11111111-1111-4111-8111-111111111111'
    os.makedirs(lab.home('a') + '/state/sessions', 0o700)
    for id, policy in ((full, None), (limited, {'sandbox': 'workspace', 'level': 'baude_read'})):
        lab.write('a', f'state/sessions/{id}.json', json.dumps({'id': id, 'cwd': lab.dir, 'created': 1.0, 'title': 'The asker', 'options': {}, 'profiles': {}, **({'policy': policy} if policy else {})}))
    os.makedirs(lab.home('b') + '/bin')
    lab.write('b', 'bin/claude', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_claude.py' \"$@\" --settings-of '{lab.home('b')}/'\n"); os.chmod(lab.home('b') + '/bin/claude', 0o700)
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    a, b = lab.id('a'), lab.id('b')
    lab.until(5, 'b linked to a', lambda: lab.hops('b', 'a') == 1)
    home = lab.home('b') + '/home'
    got = lab.ask('a', b, {'op': 'start', 'cwd': home, 'prompt': 'What time is it?', 'start_key': '55555555-1111-4111-8111-111111111111', 'req': 1})
    if got['op'] == 'error':
        assert not lab.is_ours('b'), got
        return print('   (a host of before operators refuses it:', str(got)[:200] + ')')
    s = got['session']['id']
    again = lab.ask('a', b, {'op': 'start', 'cwd': home, 'prompt': 'What time is it?', 'start_key': '55555555-1111-4111-8111-111111111111', 'req': 1})
    assert again['session']['id'] == s, (s, again)
    def lines():
        page = lab.ask('b', None, {'op': 'transcript', 'session': s, 'offset': 0, 'limit': 1_000_000, 'req': 2})
        return [json.loads(x) for x in base64.b64decode(page.get('data', '')).decode().splitlines()]
    def said():
        text = lambda c: c if isinstance(c, str) else ' '.join(x.get('text', '') for x in c if isinstance(x, dict))
        return [text(x['message']['content']) for x in lines() if x.get('type') == 'user']
    rest = lambda: lab.ask('b', None, {'op': 'attach', 'session': s, 'req': 3})['session']['state'] == 'idle'
    lab.until(30, 'its first turn over', lambda: said() and any(x.get('type') == 'assistant' for x in lines()) and rest())
    def message(id, text): return {'op': 'input', 'session': s, 'msg': {'type': 'user', 'uuid': id, 'message': {'role': 'user', 'content': text}}, 'req': 4}
    mine, its = '66666666-1111-4111-8111-111111111111', '77777777-1111-4111-8111-111111111111'
    for _ in range(2):
        got = lab.ask('a', b, message(mine, 'From its person'))
        assert got['op'] == 'accepted', got
    lab.until(30, 'its second turn over', lambda: len(said()) == 2 and rest())
    for _ in range(2):
        got = lab.ask('a', b, message(its, 'From a chat'), chat=full)
        assert got['op'] == 'accepted', got
    lab.until(30, 'its third turn over', lambda: len(said()) == 3 and rest())
    try: got = lab.ask('a', b, message('88888888-1111-4111-8111-111111111111', 'From one that may only read'), chat=limited)
    except Failed as e: got = {'op': 'error', 'error': str(e)}
    # (what a chat may do is its own host's to say, and one of before operators has no such limit)
    limits = lab.is_ours('a')
    assert got['op'] == ('error' if limits else 'accepted'), got
    if not limits: lab.until(30, 'its fourth turn over', lambda: len(said()) == 4 and rest())
    time.sleep(1)
    heard = said()
    print('   heard:', heard)
    assert len(heard) == (3 if limits else 4) and heard[0].endswith('What time is it?') and heard[1].endswith('From its person') and heard[2].endswith('From a chat'), heard
    assert 'not from your user' in heard[2], heard[2]
    kept = lab.ask('b', None, {'op': 'senders', 'session': s, 'req': 5})['senders']
    print('   its senders:', kept)
    assert kept[its]['session'] == full and kept[its]['host'] == a, kept
    if lab.is_ours('b'):
        with open(lab.home('b') + f'/state/sessions/{s}.json') as f: by = json.load(f).get('started_by')
        print('   started by:', by)


def forwarded(lab):
    """An ask on a sent on to a Bot on b: a gives its person's app the words for it, the Bot's told them and answers through the mesh, and the asker hears whose answer it is."""
    asker, bot = '33333333-3333-4333-8333-333333333333', '22222222-2222-4222-8222-222222222222'
    for host, id, more in (('a', asker, {'title': 'The asker'}), ('b', bot, {'title': 'Fern', 'bot': {'name': 'Fern'}})):
        os.makedirs(lab.home(host) + '/state/sessions', 0o700); os.makedirs(lab.home(host) + '/bin')
        lab.write(host, f'state/sessions/{id}.json', json.dumps({'id': id, 'cwd': lab.home(host) + '/home', 'created': 1.0, 'options': {}, 'profiles': {}, **more}))
        lab.write(host, 'bin/claude', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_claude.py' \"$@\" --settings-of '{lab.home(host)}/'\n"); os.chmod(lab.home(host) + '/bin/claude', 0o700)
    lab.host('a'); lab.host('b')
    # (each linked to the other, as one person's machines are: a link lets in the machine that made it, no other)
    lab.link('a', 'b'); lab.link('b', 'a')
    a, b = lab.id('a'), lab.id('b')
    lab.until(5, 'b linked to a', lambda: lab.hops('b', 'a') == 1)
    # (its own tools' connection)
    s = socket.socket(socket.AF_UNIX); s.connect(lab.socket('a')); s.settimeout(30)
    f = s.makefile('r', encoding='utf-8')
    for m in ({**HELLO, 'client': 'mcp', 'as': asker}, {'op': 'inbox_raise', 'session': asker, 'title': 'Oil the lamp?', 'body': "It's dry.", 'buttons': [{'label': 'Oil it'}, {'label': 'Leave it'}], 'req': 7}):
        s.sendall((json.dumps(m) + '\n').encode())
        while (ask := json.loads(f.readline())).get('req') != m['req']: pass
    assert ask.get('ask'), ask
    sent = lab.ask('a', None, {'op': 'inbox_route', 'ask': ask['ask'], 'bot': bot, 'bot_host': b, 'bot_name': 'Fern', 'note': 'You know the lamps.', 'req': 2})
    words = sent.get('deliver') or ''
    assert ask['ask'] in words and a in words and 'You know the lamps.' in words, sent
    got = lab.ask('a', b, {'op': 'input', 'session': bot, 'msg': {'type': 'user', 'uuid': '66666666-1111-4111-8111-111111111111', 'message': {'role': 'user', 'content': words}}, 'req': 3})
    if got['op'] == 'error':
        assert not lab.is_ours('b'), got
        return print('   (a host of before operators refuses it:', str(got)[:200] + ')')
    def heard(host, id):
        page = lab.ask(host, None, {'op': 'transcript', 'session': id, 'offset': 0, 'limit': 1_000_000, 'req': 4})
        return base64.b64decode(page.get('data', '')).decode()
    lab.until(30, 'the Bot told of it', lambda: 'You know the lamps.' in heard('b', bot) and ask['ask'] in heard('b', bot))
    now = lambda: next(x for x in lab.ask('a', None, {'op': 'inbox', 'req': 5})['asks'] if x['id'] == ask['ask'])
    assert now()['status'] == 'waiting' and now()['sent_to'] == bot, now()
    got = lab.ask('b', a, {'op': 'inbox_press', 'ask': ask['ask'], 'button': 0, 'as': bot, 'req': 6}, chat=bot)
    print('   the Bot\'s answer:', str(got)[:300])
    assert got['op'] != 'error', got
    over = now()
    print('   the ask after:', over['status'], over.get('answer'))
    assert over['status'] != 'waiting' and over['answer']['button'] == 0 and over['answer']['by'] == 'Fern', over
    f.close(); s.close()
    lab.until(30, 'its asker told', lambda: 'Oil it' in heard('a', asker))


def children(lab):
    """A Bot on a starts a session on b by its tool and waits for its answer: the session's told the Bot's memory from its first word, reads and writes the
    Bot's docs and lists its tasks through the mesh; written to and not waited for, its answer comes to the Bot. One started under it by an app has the same."""
    bot = '22222222-2222-4222-8222-222222222222'
    for host in 'ab':
        os.makedirs(lab.home(host) + '/state/sessions', 0o700); os.makedirs(lab.home(host) + '/bin')
        lab.write(host, 'bin/claude', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_claude.py' \"$@\" --settings-of '{lab.home(host)}/'\n"); os.chmod(lab.home(host) + '/bin/claude', 0o700)
    lab.write('a', f'state/sessions/{bot}.json', json.dumps({'id': bot, 'cwd': lab.home('a') + '/home', 'created': 1.0, 'title': 'Fern', 'options': {}, 'profiles': {}, 'bot': {'name': 'Fern'}}))
    lab.host('a'); lab.host('b')
    # (each linked to the other, as one person's machines are: a link lets in the machine that made it, no other)
    lab.link('a', 'b'); lab.link('b', 'a')
    a, b = lab.id('a'), lab.id('b')
    lab.until(5, 'b linked to a', lambda: lab.hops('b', 'a') == 1)
    home = lab.home('b') + '/home'
    got = lab.ask('a', None, {'op': 'bot_docs', 'session': bot, 'action': 'write', 'path': 'Home.md', 'text': 'The lamps are in the north barn.', 'req': 1})
    assert got['op'] == 'bot_docs', got
    def tool(server, name, **given): return f'TOOL {server} {name} {json.dumps(given)}'
    def gave(told):
        return [x.get('text', '') for m in told if m.get('type') == 'user' and isinstance(m['message']['content'], list) for r in m['message']['content'] if r.get('type') == 'tool_result' for x in (r['content'] if isinstance(r['content'], list) else [{'text': r['content']}])]
    def starts(): return [x for x in open(lab.home('b') + '/fake-claude.log').read().splitlines() if x.startswith('START ')] if os.path.exists(lab.home('b') + '/fake-claude.log') else []
    w = Window(lab, 'a', bot)
    said = gave(w.turn(tool('mesh', 'start_session', prompt='Say hello', title='Its helper', host=b, cwd=home, asked=True)))
    print('   started, and answered:', said)
    if not lab.is_ours('b') and 'session' not in ''.join(said): return print('   (a host of before operators refuses it)')
    kid = json.loads(said[0])['session']
    assert starts() and 'The lamps are in the north barn.' in starts()[-1], starts()
    k = Window(lab, 'b', kid)
    said = gave(k.turn('\n'.join([tool('mesh', 'bot_docs', action='read', path='Home.md'), tool('mesh', 'bot_docs', action='write', path='Helper.md', text='Found it.'), tool('mesh', 'tasks'), tool('mesh', 'hosts')])))
    print('   what it does through the mesh:', [x[:120] for x in said])
    assert 'north barn' in said[0] and 'error' not in said[1].lower() and lab.home('a') and a in said[3], said
    got = lab.ask('a', None, {'op': 'bot_docs', 'session': bot, 'action': 'read', 'path': 'Helper.md', 'req': 2})
    assert got.get('text') == 'Found it.', got
    w.turn(tool('mesh', 'message_chat', session=kid, host=b, text='And now?', wait=False))
    told = w.till(lambda m: m.get('msg', {}).get('type') == 'result')
    heard = lab.ask('a', None, {'op': 'transcript', 'session': bot, 'offset': 0, 'limit': 1_000_000, 'req': 3})
    lines = [json.loads(x) for x in base64.b64decode(heard['data']).decode().splitlines()]
    last = [json.dumps(x['message']['content']) for x in lines if x.get('type') == 'user'][-1]
    print('   told as its turn ended:', last[:300])
    assert kid in last or 'Its helper' in last, last
    listed = next(x for x in lab.ask('b', None, {'op': 'subscribe', 'req': 4})['sessions'] if x['id'] == kid)
    assert listed['bot_of']['id'] == bot and listed['bot_of']['host'] == a, listed
    # (New session under a Bot elsewhere, from its right-click menu)
    n = len(starts())
    got = lab.ask('a', b, {'op': 'start', 'cwd': home, 'prompt': 'Hello', 'bot_of': {'id': bot, 'name': 'Fern', 'host': a}, 'req': 5})
    assert got['op'] == 'started', got
    lab.until(20, 'its agent started', lambda: len(starts()) > n)
    assert 'The lamps are in the north barn.' in starts()[-1], starts()[-1][:3000]
    # (its host gone: started all the same, saying no more than it knows)
    lab.kill('a')
    began = time.time()
    got = lab.ask('b', None, {'op': 'start', 'cwd': home, 'prompt': 'Hello', 'bot_of': {'id': bot, 'name': 'Fern', 'host': a}, 'req': 6})
    print(f'   its Bot\'s host gone: {got["op"]} after {time.time() - began:.1f} s')
    assert got['op'] == 'started', got


def scripted(lab):
    """A Bot's script on a at b's containers: its way there made while nothing comes through for longer than a ping, and a command that runs past one."""
    bot = '22222222-2222-4222-8222-222222222222'
    for host in 'ab':
        os.makedirs(lab.home(host) + '/state/sessions', 0o700); os.makedirs(lab.home(host) + '/bin')
    lab.write('a', 'bin/claude', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_claude.py' \"$@\" --settings-of '{lab.home('a')}/'\n"); os.chmod(lab.home('a') + '/bin/claude', 0o700)
    lab.write('b', 'bin/docker', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_docker.py' \"$@\" --at '{lab.home('b')}'\n"); os.chmod(lab.home('b') + '/bin/docker', 0o700)
    lab.write('a', f'state/sessions/{bot}.json', json.dumps({'id': bot, 'cwd': lab.home('a') + '/home', 'created': 1.0, 'title': 'Fern', 'options': {}, 'profiles': {}, 'bot': {'name': 'Fern'}}))
    lab.host('a'); lab.host('b')
    if not lab.is_ours('a'): return print('   (the Rust host finds the SDK in a checkout only)')
    lab.link('a', 'b')
    script = """import baudetask, time
from baudetask import docker
baudetask.say("ready")
time.sleep(1)
d = docker.ps(host="b")[0]
for n in (1, 20):
    got = docker.exec(d, ["sleep", str(n)], timeout=60)
    baudetask.say(n, got.status, repr(got.text))
"""
    w = Window(lab, 'a', bot)
    began = time.time()
    w.send('TOOL mesh inline_task ' + json.dumps({'script': script, 'runtime': 'python', 'wait': True}))
    time.sleep(1.5)
    way = lab.ways['a', 'b']
    way.stalled = True; time.sleep(8); way.stalled = False
    told = w.till(lambda m: m.get('msg', {}).get('type') == 'result', 90)
    said = json.dumps(told)
    print(f'   {time.time() - began:.0f} s:', [x for x in ("1 0 ''", "20 0 ''") if x in said])
    assert "1 0 ''" in said and "20 0 ''" in said, said[-3000:]


def tools(lab):
    """A Bot's tools across machines: it starts a chat on another, which has its tools, memory and docs there; its answer waited for, or
    sent once it's there, the Bot's host started again meanwhile; another Bot's docs read by its name."""
    bot, other = '33333333-3333-4333-8333-333333333333', '44444444-4444-4444-8444-444444444444'
    for name, id, called in (('a', bot, 'Ada'), ('b', other, 'Fern')):
        os.makedirs(lab.home(name) + '/state/sessions', 0o700)
        lab.write(name, f'state/sessions/{id}.json', json.dumps({'id': id, 'cwd': lab.dir, 'created': 1.0, 'title': called, 'options': {}, 'profiles': {}, 'bot': {'name': called, 'since': 1.0}}))
        os.makedirs(lab.home(name) + '/bin')
        lab.write(name, 'bin/claude', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_claude.py' \"$@\" --settings-of '{lab.home(name)}/'\n"); os.chmod(lab.home(name) + '/bin/claude', 0o700)
        lab.more[name] = {'FAKE_CLAUDE_LOG': lab.home(name) + '/agents.log'}
    lab.host('a'); lab.host('b')
    # (each linked to the other, as one person's machines are: a link by ssh lets in the machine that made it, no other)
    lab.link('a', 'b'); lab.link('b', 'a')
    a, b = lab.id('a'), lab.id('b')
    def lines(name, s):
        page = lab.ask(name, None, {'op': 'transcript', 'session': s, 'offset': 0, 'limit': 4_000_000, 'req': 2})
        return [json.loads(x) for x in base64.b64decode(page.get('data', '')).decode().splitlines()]
    def gave(name, s):
        """What its tools gave, in order."""
        out = []
        for x in lines(name, s):
            c = x.get('message', {}).get('content') if x.get('type') == 'user' else None
            for r in c if isinstance(c, list) else []:
                if r.get('type') != 'tool_result': continue
                text = r['content'] if isinstance(r['content'], str) else r['content'][0]['text']
                try: out.append(json.loads(text))
                except ValueError: out.append(text)
        return out
    def heard(name, s): return [x['message']['content'] for x in lines(name, s) if x.get('type') == 'user' and isinstance(x['message']['content'], str)]
    rests = lambda: lab.ask('a', None, {'op': 'attach', 'session': bot, 'req': 5})['session']['state'] != 'working'
    def tool(tool, given, seconds=60):
        lab.until(30, 'its Bot at rest', rests)
        had = len(gave('a', bot)) if heard('a', bot) else 0
        got = lab.ask('a', None, {'op': 'input', 'session': bot, 'req': 3, 'msg': {'type': 'user', 'message': {'role': 'user', 'content': f'TOOL mesh {tool} ' + json.dumps(given)}}})
        assert got['op'] == 'accepted', got
        lab.until(seconds, f'{tool} answered', lambda: len(gave('a', bot)) > had)
        return gave('a', bot)[had]
    got = lab.ask('a', None, {'op': 'bot_docs', 'session': bot, 'action': 'write', 'path': 'Home.md', 'text': 'The lamps are Ada\'s.', 'req': 1})
    assert got['op'] != 'error', got
    got = lab.ask('b', None, {'op': 'bot_docs', 'session': other, 'action': 'write', 'path': 'Ferns.md', 'text': 'They like shade.', 'req': 1})
    assert got['op'] != 'error', got
    assert sorted(h['name'] for h in tool('hosts', {})) == ['a', 'b']
    assert sorted(h['host_name'] for h in tool('subscriptions', {})) == ['a', 'b']
    got = tool('bot_docs', {'action': 'read', 'session': 'Fern', 'host': 'b', 'path': 'Ferns.md'})
    assert 'They like shade.' in json.dumps(got), got
    got = tool('bot_docs', {'action': 'write', 'session': 'Fern', 'host': 'b', 'path': 'Water.md', 'text': 'Twice a week.'})
    assert 'Twice a week.' in json.dumps(tool('bot_docs', {'action': 'read', 'session': 'Fern', 'host': 'b', 'path': 'Water.md'})), got
    set_there = tool('set_task', {'session': 'Fern', 'host': 'b', 'name': 'Water them', 'script': 'print(1)\n'})
    assert 'Water them' in json.dumps(tool('tasks', {'session': 'Fern', 'host': 'b'})), set_there
    set_here = tool('set_task', {'name': 'Light them', 'script': 'print(2)\n'})
    # (the chat there uses its Bot's tools itself: the docs are on the first machine)
    got = tool('start_session', {'host': 'b', 'prompt': 'Look at the lamps', 'title': 'Lamps', 'cwd': lab.home('b') + '/home', 'timeout_s': 40})
    assert isinstance(got, dict) and got.get('session') and got['answer'] and not got['error'], got
    s = got['session']
    # (what its person says there: the made-up Claude does as a person says, not as a Bot does)
    def person(text):
        got = lab.ask('b', None, {'op': 'input', 'session': s, 'req': 3, 'msg': {'type': 'user', 'message': {'role': 'user', 'content': text}}})
        assert got['op'] == 'accepted', got
    person('TOOL mesh bot_docs {"action": "read", "path": "Home.md"}')
    lab.until(30, 'its docs read there', lambda: gave('b', s))
    assert "The lamps are Ada's." in json.dumps(gave('b', s)), gave('b', s)
    print('   its docs, read by its chat there:', json.dumps(gave('b', s))[:200])
    with open(lab.home('b') + '/agents.log') as f: started = [x for x in f if x.startswith('START ')][-1]
    assert 'mesh-tools' in started and 'emission-tools' in started and "The lamps are Ada's." in started, started[:3000]
    kept = [x for x in lab.ask('b', None, {'op': 'subscribe', 'req': 4})['sessions'] if x['id'] == s][0]
    assert kept['bot_of']['id'] == bot and kept['spawned_by'] == bot, kept
    got = tool('message_chat', {'host': 'b', 'session': s, 'text': 'Which lamp?', 'timeout_s': 40})
    assert isinstance(got, dict) and got['answer'] and not got['error'], got
    # (its Bot's tasks, and an ask of its own, there)
    def there(line):
        had = len(gave('b', s))
        lab.until(30, 'its chat at rest', lambda: lab.ask('b', None, {'op': 'attach', 'session': s, 'req': 5})['session']['state'] != 'working')
        person(line)
        lab.until(30, line[:24], lambda: len(gave('b', s)) > had)
        return gave('b', s)[had]
    assert 'Light them' in json.dumps(there('TOOL mesh tasks {}')), set_here
    ask = there('TOOL chat ask_user {"title": "Which lamp?", "body": "One of them", "buttons": ["Red"]}')
    assert ask['status'] == 'waiting' and ask['ask'] in json.dumps(lab.ask('b', None, {'op': 'inbox', 'req': 6})), ask
    got = json.dumps(tool('search_chats', {'query': 'lamp'}))
    assert s in got and bot in got, got[:2000]
    # (its host killed at the turn waited for: said to be cut short; one it hadn't come to is sent again)
    def killed(tool, given):
        lab.until(30, 'its Bot at rest', rests)
        had = len(gave('a', bot))
        got = lab.ask('a', None, {'op': 'input', 'session': bot, 'req': 3, 'msg': {'type': 'user', 'message': {'role': 'user', 'content': f'TOOL mesh {tool} ' + json.dumps(given)}}})
        time.sleep(4); lab.kill('b'); lab.host('b')
        lab.until(60, 'the waiter told', lambda: len(gave('a', bot)) > had)
        return gave('a', bot)[had]
    got = killed('start_session', {'host': 'b', 'prompt': 'please work 20', 'cwd': lab.home('b') + '/home', 'timeout_s': 60})
    print('   its host killed at it:', json.dumps(got)[:300])
    # (the Rust host's answer can be empty, or not come at all in the second)
    if lab.is_ours('a') and lab.is_ours('b'): assert got.get('interrupted') and got.get('said_so_far'), got
    person('WORK 12')
    got = killed('message_chat', {'host': 'b', 'session': s, 'text': 'Still there?', 'timeout_s': 60})
    print('   and before it:', json.dumps(got)[:300])
    if lab.is_ours('a') and lab.is_ours('b'): assert got.get('answer') and not got['error'], got
    # (left to it, its Bot's host killed before it's done)
    lab.until(30, 'its chat at rest', lambda: lab.ask('b', None, {'op': 'attach', 'session': s, 'req': 5})['session']['state'] != 'working')
    had = len(heard('a', bot))
    got = tool('message_chat', {'host': 'b', 'session': s, 'text': 'And then? please work 3', 'wait': False, 'notify': True})
    lab.kill('a')
    with open(lab.home('a') + f'/state/sessions/{bot}.json') as f: left = json.load(f)
    assert left.get('waits_on') and not left.get('reports'), left
    lab.host('a')
    took = lab.until(60, 'the answer sent to its Bot', lambda: any('Lamps' in x and 'not from your user' in x for x in heard('a', bot)[had:]))
    print(f'   sent it {took:.1f} s after its host was back:', [x for x in heard('a', bot)[had:] if 'not from your user' in x][-1][:260])
    # (the answer it was waiting at as its host was killed: held for its person, to send or drop)
    lab.until(30, 'its Bot at rest', rests)
    lab.ask('a', None, {'op': 'input', 'session': bot, 'req': 3, 'msg': {'type': 'user', 'message': {'role': 'user', 'content': 'TOOL mesh message_chat ' + json.dumps({'host': 'b', 'session': s, 'text': 'Once more? please work 6', 'timeout_s': 60})}}})
    def waits():
        with open(lab.home('a') + f'/state/sessions/{bot}.json') as f: return 'Once more?' in json.dumps(json.load(f).get('waits_on') or '')
    lab.until(30, 'it waiting', waits)
    lab.until(10, 'its message there', lambda: any('Once more?' in json.dumps(x) for x in lines('b', s)))
    # (its agent with it: one that lives on gets the answer in its own call)
    lab.kill('a', whole=True); lab.host('a')
    held = lambda: lab.ask('a', None, {'op': 'attach', 'session': bot, 'req': 5})['session'].get('held') or []
    took = lab.until(60, 'the answer held for its person', held)
    print(f'   held {took:.1f} s after its host was back:', json.dumps(held())[:200])
    assert len(held()) == 1 and held()[0]['sender']['session'] == s and held()[0]['shown'], held()


def restarted(lab):
    """A host started again on what it kept: the same key, the same links."""
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    b = lab.id('b')
    for name in ('a', 'b'):
        lab.kill(name); lab.host(name)
        took = lab.until(30, f'linked again after {name} restarted', lambda: lab.hops('a', 'b') == 1 and lab.reaches('a', b))
        print(f'   {name} back in {took:.1f} s')


def collected(lab):
    """A host that starts again in its place collects what its earlier image had started: none stays in the process table."""
    lab.host('a'); lab.host('b')
    lab.link('a', 'b')
    b, pid = lab.id('b'), lab.hosts['a'].pid
    def ended():
        mine = {pid, *lab.under(pid)}
        out = []
        for p in filter(str.isdigit, os.listdir('/proc')):
            try:
                with open(f'/proc/{p}/stat') as f: name, rest = f.read().rsplit(')', 1)
            except OSError: continue
            state, parent = rest.split()[:2]
            if state == 'Z' and int(parent) in mine: out.append(name)
        return out
    for n in range(3):
        lab.until(30, 'linked', lambda: lab.up('a') and lab.hops('a', 'b') == 1 and lab.reaches('a', b))
        lab.ask('a', None, {'op': 'quit', 'restart': True, 'req': 9})
        time.sleep(1.5)
    lab.until(30, 'linked after the last', lambda: lab.up('a') and lab.hops('a', 'b') == 1 and lab.reaches('a', b))
    try: took = lab.until(10, 'all collected', lambda: not ended())
    except Failed: raise Failed(f'left in the process table: {ended()}')
    print(f'   none left {took:.1f} s after the third start in its place')


def crossing(lab):
    """Two hosts each send the other megabytes at once over a slow way: the link stays, short requests get through."""
    lab.host('a'); lab.host('b')
    way = lab.link('a', 'b')
    a, b = lab.id('a'), lab.id('b')
    way.rate, made = 100_000, way.made
    long, got = {'op': 'nonesuch', 'req': 1, 'text': 'x' * 2_500_000}, {}
    def ask(name, to):
        try: got[name] = lab.ask(name, to, long)['op']
        except Failed as e: got[name] = str(e)
    both = [threading.Thread(target=ask, args=x) for x in (('a', b), ('b', a))]
    for t in both: t.start()
    time.sleep(2)
    slowest = max(lab.hello('a', b) for _ in range(5))
    for t in both: t.join()
    assert got == {'a': 'error', 'b': 'error'}, got
    assert way.made == made, 'the link was made again'
    print(f'   slowest short request, meanwhile: {slowest:.1f} s')
    assert slowest < 10


def straight(lab):
    """Two hosts known to each other through a third are linked straight, and still so once it's gone, and after a restart."""
    for n in ('a', 'hub', 'b'): lab.host(n, True)
    lab.link('a', 'hub'); lab.link('b', 'hub')
    a, b = lab.id('a'), lab.id('b')
    took = lab.until(20, 'a and b linked straight', lambda: lab.hops('a', 'b') == 1 and lab.hops('b', 'a') == 1)
    print(f'   linked straight in {took:.1f} s')
    lab.kill('hub')
    print(f'   50 requests with the host between them gone, the slowest {lab.burst("a", b, 10, 5):.2f} s')
    lab.kill('a'); lab.host('a', True)
    lab.until(20, 'linked straight again after a restart', lambda: lab.reaches('b', a) and lab.reaches('a', b))


def unlinked(lab):
    """A host unlinked isn't linked to straight by the back door."""
    for n in ('a', 'hub', 'b'): lab.host(n, True)
    lab.link('a', 'hub'); lab.link('b', 'hub')
    b = lab.id('b')
    lab.until(20, 'a and b linked straight', lambda: lab.hops('a', 'b') == 1)
    lab.ask('a', None, {'op': 'unlink', 'id': b, 'req': 1})
    lab.until(5, 'through the hub again', lambda: lab.hops('a', 'b') == 2)
    time.sleep(8)
    assert lab.hops('a', 'b') == 2


def operators(lab):
    """Who the machines are for: said to each other as they link and as it changes, what each may do by it, an invitation used once, a machine claimed, and one unlinked forgotten."""
    if lab.ours != 'all': return print('   (the Rust host here has no operators)')
    for n in ('a', 'b', 'c'): lab.host(n, True)
    a, b, c = (lab.id(n) for n in 'abc')
    def person(name, called, **more):
        got = lab.ask(name, None, {'op': 'operator_set', 'req': 1, 'name': called, **more})
        assert got['op'] == 'operator' and got['operator']['name'] == called, got
        return got['operator']['id']
    ada = person('a', 'Ada Vale', color='#3366cc')
    def heard(name): return {o['id']: (o['name'], sorted(o['machines'])) for o in lab.server(name)['mesh'].get('operators', [])}
    def grants(name): return {g['who']: g['level'] for g in lab.ask(name, None, {'op': 'access', 'req': 2})['state']['grants']}
    def level(frm, to):
        got = lab.ask(frm, to, {'op': 'access', 'req': 3})
        return got['state']['level'] if got['op'] == 'access' else got.get('error')
    lab.link('a', 'b')
    lab.until(5, 'b has heard of Ada', lambda: heard('b').get(ada) == ('Ada Vale', [a]))
    # one who's somebody only later, and one who changes their name
    sam = person('b', 'Sam Reed')
    lab.until(5, 'a has heard of Sam', lambda: heard('a').get(sam) == ('Sam Reed', [b]))
    person('a', 'Ada V')
    lab.until(5, "Ada's new name heard", lambda: heard('b').get(ada) == ('Ada V', [a]))
    # what Sam's machine may do on a goes by Sam's level there, at once
    # (come by ssh: a's user has a shell on b, by that machine and no other of theirs)
    assert grants('a') == {} and grants('b') == {f'machine:{a}': 'host_write'}, (grants('a'), grants('b'))
    assert level('a', b) == 'host_write' and level('b', a) == 'access denied', (level('a', b), level('b', a))
    give = lambda who, lv: lab.ask('a', None, {'op': 'access_set', 'req': 4, 'who': who, 'level': lv})
    for lv in ('baude_read', 'host_read', 'none', 'host_write'):
        got = give(f'operator:{sam}', lv)
        assert got['op'] == 'access_set', got
        said = lab.ask('b', a, {'op': 'access_set', 'req': 5, 'who': 'operators', 'level': 'baude_read'})
        print(f'   Sam at {lv}: level {str(level("b", a))[:90]!r}; giving others a level: {said.get("error", said["op"])[:90]!r}')
        assert (said['op'] == 'access_set') == (lv == 'host_write'), said
    # an invitation: used once, by a machine that's somebody's
    join = lambda name, text: lab.ask(name, None, {'op': 'operator_join', 'req': 7, 'code': text})
    print('   not one:', join('c', 'nonsense')['error'])
    # (a host that's just come up may be a moment from listening where others can reach it)
    lab.until(15, 'a listening', lambda: lab.ask('a', None, {'op': 'operator_invite', 'req': 6, 'level': 'baude_write'})['op'] == 'operator_invite')
    code = lab.ask('a', None, {'op': 'operator_invite', 'req': 6, 'level': 'baude_write'})
    assert code['op'] == 'operator_invite', code
    print("   nobody's yet:", join('c', code['code'])['error'])
    cy = person('c', 'Cy Marsh')
    got = join('c', code['code'])
    assert got['op'] == 'operator' and got['operator']['id'] == ada, got
    lab.until(10, 'c linked to a', lambda: lab.hops('c', 'a') == 1 and lab.hops('a', 'c') == 1)
    lab.until(5, 'Cy is known on a', lambda: heard('a').get(cy) == ('Cy Marsh', [c]))
    assert grants('a').get(f'operator:{cy}') == 'baude_write', grants('a')
    got = join('b', code['code'])
    assert got['op'] == 'error', got
    print('   a second time:', got['error'])
    assert lab.ask('c', a, {'op': 'access_set', 'req': 9, 'who': 'operators', 'level': 'none'})['op'] == 'error'
    assert lab.ask('a', None, {'op': 'operator_claim', 'req': 10, 'member': c})['op'] == 'error', "Cy's machine was made Ada's"
    # a machine that's nobody's made Ada's: signed where her key is, taken by its own user
    lab.host('d'); d = lab.id('d'); lab.link('a', 'd')
    print("   by ssh, nobody's:", grants('a').get(f'machine:{d}'), '| d on a:', level('d', a))
    give(f'machine:{d}', 'baude_read')
    assert grants('a').get(f'machine:{d}') == 'baude_read', grants('a')
    card = lab.ask('a', None, {'op': 'operator_claim', 'req': 10, 'member': d})
    assert card['op'] == 'operator' and card['card']['cert'], card
    got = lab.ask('b', None, {'op': 'operator_claim', 'req': 11, 'card': card['card']})
    assert got['op'] == 'error', f'a card for another machine was taken: {got}'
    got = lab.ask('d', None, {'op': 'operator_claim', 'req': 12, 'card': card['card']})
    assert got['op'] == 'operator', got
    lab.until(5, "d heard to be Ada's", lambda: heard('a').get(ada) == ('Ada V', sorted([a, d])))
    lab.until(5, "Ada's machine may do all there is", lambda: level('d', a) == 'host_write')
    assert level('d', b) == 'access denied', f"another machine of Ada's has a's level on b: {level('d', b)}"
    # unlinked: forgotten, and what it was given by its id too
    # (gone first: b, linked with both, would say who they are for as long as they're there)
    lab.kill('c'); lab.kill('d')
    lab.until(20, 'c and d gone', lambda: lab.hops('a', 'c') is None and lab.hops('a', 'd') is None)
    for x in (c, d): assert lab.ask('a', None, {'op': 'unlink', 'id': x, 'req': 13})['any'] is True
    lab.until(5, 'c and d forgotten', lambda: heard('a').get(ada) == ('Ada V', [a]) and heard('a').get(cy, ('', []))[1] == [] and f'machine:{d}' not in grants('a'))
    # and it's all there after a restart (b, which tells of whom it's lost for an hour, may name c and d again: that gives them nothing)
    before = grants('a')
    lab.kill('a'); lab.host('a', True)
    assert heard('a')[ada][0] == 'Ada V' and a in heard('a')[ada][1] and heard('a')[sam] == ('Sam Reed', [b]), heard('a')
    assert grants('a') == before, (grants('a'), before)


def address(lab):
    """What's at a host's own address links only with the member that has the key."""
    for n in ('a', 'hub', 'b'): lab.host(n, True)
    lab.link('a', 'hub'); lab.link('b', 'hub')
    a, b = lab.id('a'), lab.id('b')
    lab.until(20, 'a and b linked straight', lambda: lab.hops('a', 'b') == 1)
    with open(lab.home('b') + '/state/links.json') as f: at = [x for x in json.load(f)['found'] if x['id'] == a][0]['addresses'][0]
    def say(*lines):
        s = socket.create_connection((at.split(':')[0], int(at.split(':')[1])), timeout=15)
        f, last = s.makefile('r'), {}
        for line in lines:
            line = line(last) if callable(line) else line
            try:
                s.sendall(((line if isinstance(line, str) else json.dumps(line)) + '\n').encode())
                last = json.loads(f.readline() or '{}')
            except OSError: last = {}
        s.close()
        return last
    nonce = '0123456789abcdef0123456789abcdef'
    assert 'not known' in say({'meet': '99999999-9999-4999-8999-999999999999', 'nonce': nonce})['error']
    meet = {'meet': b, 'nonce': nonce}
    assert "isn't the member" in say(meet, {'sig': 'A' * 88})['error']
    assert "isn't the member" in say(meet, lambda got: {'sig': got['sig']})['error']
    head = say(HELLO)
    assert isinstance(head['error'], str) and 'server' not in head, head
    assert say('x' * 100_000).get('host') is None
    if lab.is_ours('a'):
        # (a line with no end isn't kept)
        s = socket.create_connection((at.split(':')[0], int(at.split(':')[1])), timeout=5)
        began = time.time()
        try:
            while True: s.sendall(b'x' * 65536)
        except TimeoutError: raise Failed('a line with no end is still being taken')
        except OSError: print(f'   a line with no end is cut after {time.time() - began:.1f} s')
    assert lab.hops('a', 'b') == 1


def dropped(lab):
    """The way drops just as something's asked: it's asked once the link's back, not refused."""
    lab.host('a'); lab.host('b')
    way, b = lab.link('a', 'b'), lab.id('b')
    for _ in range(3):
        way.cut(); time.sleep(0.2)
        print(f'   answered {lab.burst("a", b, 5, 1):.2f} s after the drop')


def gone_round(lab):
    """Two hosts between two others: with one's way stalled, then cut, what's asked goes by the other."""
    for n in ('a', 'h1', 'h2', 'b'): lab.host(n)
    ways = [lab.link('a', 'h1'), lab.link('a', 'h2')]
    lab.link('b', 'h1'); lab.link('b', 'h2')
    b = lab.id('b')
    lab.until(10, 'a reaches b', lambda: lab.reaches('a', b))
    for way in ways:
        way.stalled = True
        print(f'   one of two relays stalled: the slowest {lab.burst("a", b, 10, 1):.2f} s')
        way.cut(); way.stalled = False
        print(f'   one of two relays cut: the slowest {lab.burst("a", b, 10, 2):.2f} s')
        lab.until(30, 'both relays back', lambda: lab.hops('a', 'h1') == 1 and lab.hops('a', 'h2') == 1)


def many(lab):
    """Many at once through a relay, for a while."""
    for n in ('a', 'hub', 'b'): lab.host(n)
    lab.link('a', 'hub'); lab.link('b', 'hub')
    b = lab.id('b')
    lab.until(10, 'a reaches b', lambda: lab.reaches('a', b))
    print(f'   1000 requests, 40 at once: the slowest {lab.burst("a", b, 40, 25):.2f} s')


def back_after(lab, outage, both, then):
    for n in ('a', 'hub', 'b'): lab.host(n)
    ways = [lab.link('a', 'hub')]
    other = lab.link('b', 'hub')
    if both: ways.append(other)
    a, b = lab.id('a'), lab.id('b')
    lab.until(10, 'a reaches b', lambda: lab.hops('a', 'b') == 2 and lab.hops('b', 'a') == 2)
    for w in ways: w.gone(True)
    time.sleep(outage)
    assert lab.hops('a', 'b') is None and lab.hops('b', 'a') is None
    network, said = {'': ('192.0.2.1\n', ''), 'moves': ('192.0.2.77\n', 'mesh: the network changed: '), 'wakes': ('192.0.2.1\nslept 600\n', 'mesh: woke: ')}[then]
    lab.write('a', 'network', network)
    if said: lab.until(10, said, lambda: said in lab.log('a'))
    for w in ways: w.gone(False)
    took = lab.until(400, 'each reached again', lambda: lab.hops('a', 'b') == 2 and lab.hops('b', 'a') == 2)
    assert lab.reaches('a', b) and lab.reaches('b', a)
    print(f'   gone {outage} s, {"both ways" if both else "one way"}: back in {took:.1f} s')
    return took

def short_outage(lab):
    """The way gone 8 s."""
    # (4-80: within two seconds of its being there, and what it takes to connect)
    assert back_after(lab, 8, False, '') < (3.5 if lab.is_ours('a') else 25)
def longer_outage(lab):
    """Both ways gone 75 s: the waits don't grow with it."""
    # (each end dials for itself: Rust's takes its time)
    assert back_after(lab, 75, True, '') < (3.5 if lab.is_ours('a') and lab.is_ours('b') else 25)
def moved(lab):
    """Another address: tried at once, not at the next retry."""
    assert back_after(lab, 45, False, 'moves') < 8
def woke(lab):
    """Woken from sleep: the same."""
    assert back_after(lab, 45, False, 'wakes') < 8


def looks_alive(lab):
    """A link that only looks alive is made again once its machine's on another network; one that's there is kept."""
    for n in ('a', 'hub', 'b'): lab.host(n)
    dead, fine = lab.link('a', 'hub'), lab.link('a', 'b')
    made, kept = dead.made, fine.made
    dead.stranded = dead.made
    began = time.time()
    lab.write('a', 'network', '192.0.2.77\n')
    lab.until(30, 'a new connection to hub', lambda: dead.made > made)
    hub = lab.id('hub')
    lab.until(10, 'a reaches hub', lambda: lab.reaches('a', hub))
    took = time.time() - began
    print(f'   made again in {took:.1f} s')
    assert took < 10 and fine.made == kept


def slow_link(lab):
    """A link that takes longer to make than what's asked waits between looks: it's made, however often it's asked for."""
    lab.host('a'); lab.host('b')
    way, b = lab.link('a', 'b'), lab.id('b')
    way.gone(True)
    with open(os.path.join(way.at, 'slow'), 'w') as f: f.write('4')
    time.sleep(12)
    way.gone(False)
    done = threading.Event()
    def go():
        while not done.wait(0.3): lab.reaches('a', b)
    for _ in range(3): threading.Thread(target=go, daemon=True).start()
    took = lab.until(40, 'linked', lambda: lab.hops('a', 'b') == 1)
    done.set()
    print(f'   a link 4 s in the making, asked for all the while: {took:.1f} s')
    assert took < 25


def far_chat(lab):
    """A chat opened on another host over a slow way, its list of many chats on its way: its end is there before that list is."""
    b_home, chat, n = lab.home('b'), '5e000000-0000-4000-8000-000000000001', 1500
    os.makedirs(b_home + '/claude/projects/-w'); os.makedirs(b_home + '/state/sessions')
    lines = [json.dumps({'type': 'user', 'uuid': f'u{i}', 'timestamp': '2026-01-01T00:00:00.000Z', 'message': {'role': 'user', 'content': f'Bed {i} ' + 'x' * 900}}) for i in range(4000)]
    lab.write('b', f'claude/projects/-w/{chat}.jsonl', '\n'.join(lines) + '\n')
    for i in range(n):
        id = chat if i == 0 else f'5e000000-0000-4000-8000-{i + 1:012d}'
        lab.write('b', f'state/sessions/{id}.json', json.dumps({'id': id, 'cwd': '/w', 'created': 1.0 + i, 'title': f'Bed {i} is planted', 'options': {}, 'profiles': {}}))
    lab.host('a'); lab.host('b')
    way, b = lab.link('a', 'b'), lab.id('b')
    lab.until(20, 'linked', lambda: lab.reaches('a', b))

    def opened(parts):
        """When the chat's end is here, and when all the list is."""
        s = socket.socket(socket.AF_UNIX); s.connect(lab.socket('a')); s.settimeout(60)
        f, say = s.makefile('r', encoding='utf-8'), lambda m: s.sendall((json.dumps(m) + '\n').encode())
        say({'op': 'relay', 'to': b, 'req': 0})
        while json.loads(f.readline())['op'] != 'relayed': pass
        way.rate, began, text, listed, got = 150_000, time.time(), None, None, []
        try:
            say({'op': 'subscribe', 'req': 1, 'archived': True, 'changes': True, **({'parts': True} if parts else {})})
            asked = False
            while text is None or listed is None:
                m = json.loads(f.readline())
                if m['op'] == 'error': raise Failed(str(m))
                if m['op'] == 'sessions':
                    got += [x['id'] for x in m.get('sessions') or m.get('changed') or []]
                    if not m.get('more'): listed = time.time() - began
                    if not asked: asked = True; say({'op': 'transcript', 'req': 2, 'session': chat, 'offset': -49152, 'limit': 1048576})
                if m['op'] == 'transcript':
                    text = time.time() - began
                    assert base64.b64decode(m['data']).endswith((lines[-1] + '\n').encode()) and m['offset'] == m['size'] - 49152, (m['offset'], m['size'])
        finally: way.rate = 0; s.close()
        assert len(set(got)) == n and chat in got, len(set(got))
        return text, listed

    (whole, all_whole), (parts, all_parts) = opened(False), opened(True)
    print(f'   over 150 kB/s, {n} chats: its text in {parts:.1f} s and the list in {all_parts:.1f} s; the list whole, {whole:.1f} s and {all_whole:.1f} s')
    # (what's on the wire already as the text is asked for comes first: about a second at this rate)
    assert parts < 3 and parts < whole / 4, (parts, whole)


def _seen(lab, name, member):
    """How a host lists another of the mesh."""
    return next((m for m in lab.server(name)['mesh']['members'] if m['name'] == member), None)


def from_afar(lab):
    """A chat of another machine's: its subagents read, its name changed, and what @ offers for its folder, all by that machine; the names there at once as they're found."""
    os.makedirs(lab.home('b') + '/bin')
    lab.write('b', 'bin/claude', f"#!/bin/sh\nexec '{sys.executable}' -I -S '{APP}/test/fake_claude.py' \"$@\" --settings-of '{lab.home('b')}/'\n"); os.chmod(lab.home('b') + '/bin/claude', 0o700)
    # (GitHub's, slow to say)
    rows = json.dumps([{'number': 12, 'title': 'Oil the lamp', 'state': 'open', 'html_url': 'https://github.com/acme/lantern/pull/12', 'pull_request': {'merged_at': None}, 'draft': False, 'user': {'login': 'ada'}, 'updated_at': '2026-12-01T10:00:00Z'}])
    lab.write('b', 'bin/gh', f"#!/bin/sh\nsleep 3\nprintf 'HTTP/2.0 200 OK\\r\\n\\r\\n%s' '{rows}'\n"); os.chmod(lab.home('b') + '/bin/gh', 0o700)
    lab.more['b'] = {'BAUDE_GH': lab.home('b') + '/bin/gh'}
    lab.host('a'); lab.host('b')
    lab.link('a', 'b'); lab.link('b', 'a')
    b, home = lab.id('b'), lab.home('b') + '/home'
    for x in (['init', '-q', '-b', 'main'], ['-c', 'user.name=Ada', '-c', 'user.email=ada@example.com', 'commit', '-q', '--allow-empty', '-m', 'One'], ['branch', 'fix/oil'], ['remote', 'add', 'origin', 'https://github.com/acme/lantern.git']):
        subprocess.run(['git', '-C', home, *x], check=True, env={'PATH': os.environ['PATH'], 'HOME': home})
    lab.write('b', 'home/lantern.txt', 'oil\n')
    got = lab.ask('a', b, {'op': 'start', 'cwd': home, 'prompt': 'AGENTS 2', 'req': 1})
    s = got['session']['id']
    lab.until(60, 'its turn over', lambda: lab.ask('b', None, {'op': 'attach', 'session': s, 'req': 3})['session']['state'] == 'idle')
    far, near = (lab.ask(*at, {'op': 'subagents', 'session': s, 'req': 4}) for at in (('a', b), ('b', None)))
    assert len(far['files']) >= 2 and [(f['name'], f['data']) for f in far['files']] == [(f['name'], f['data']) for f in near['files']], [f['name'] for f in far['files']]
    assert lab.ask('a', b, {'op': 'rename', 'session': s, 'title': 'Named from a', 'req': 5})['op'] != 'error'
    assert lab.ask('b', None, {'op': 'attach', 'session': s, 'req': 6})['session']['title'] == 'Named from a'
    began, seen = time.time(), []
    def offered():
        got = lab.ask('a', b, {'op': 'catalogue', 'cwd': home, 'req': 7})
        seen.append((round(time.time() - began, 2), len(got.get('items', [])), got.get('busy')))
        return {(i['kind'], i['surface']) for i in got.get('items', [])}
    # (the first to ask waits for all of it, on Rust's too: another who asks meanwhile has what there is)
    threading.Thread(target=lab.ask, args=('b', None, {'op': 'catalogue', 'cwd': home, 'req': 8}), daemon=True).start()
    time.sleep(1)
    now = offered()
    assert {('file', 'lantern.txt'), ('branch', 'fix/oil')} <= now and seen[0][2] and seen[0][0] < 2.5, (now, seen)
    lab.until(30, 'its pull request offered, and all of it in', lambda: any(k == 'pr' for k, _ in offered()) and not seen[-1][2])
    print(f'   offered, by when: {seen[0]}, then {seen[-1]}')


def says_why(lab):
    """Two known to each other by a third alone, with no way between: each try says why in the words that say most, names that don't resolve aren't tried again till the network changes, and what's told of it has no chats in it."""
    os.makedirs(lab.home('a')); lab.write('a', 'unresolved', '')
    for n in ('a', 'hub', 'b'): lab.host(n)
    lab.link('a', 'hub'); lab.link('b', 'hub')
    lab.until(10, 'a reaches b', lambda: lab.hops('a', 'b') == 2)
    dialled = lambda: [x for x in open(lab.home('a') + '/dialled').read().split() if x != 'hub']
    lab.until(60, 'five tries', lambda: dialled().count('b') >= 5)
    print('   dialled:', dialled())
    # (a name that doesn't resolve may be tried again while the member's other names come in: the Rust host's does, up to three times)
    assert 1 <= dialled().count('b.local') <= (1 if lab.is_ours('a') else 3), dialled()
    was = dialled().count('b.local')
    lab.write('a', 'network', '192.0.2.77\n')
    lab.until(15, 'the name tried again on another network', lambda: dialled().count('b.local') > was)
    s = socket.socket(socket.AF_UNIX); s.connect(lab.socket('a')); f = s.makefile('r')
    s.sendall(b'{"op":"hello","client":"tool","version":57,"req":1}\n{"op":"subscribe","req":2}\n')
    told = []
    threading.Thread(target=lambda: told.extend(json.loads(x) for x in f), daemon=True).start()
    time.sleep(3); told.clear()
    lab.kill('hub'); time.sleep(8)
    news = [m for m in told if m['op'] == 'sessions']
    print(f'   told {len(news)} times of the hub gone')
    assert news and not any('sessions' in m for m in news) and all(m.get('server') for m in news) and len(news) < 12, [list(m) for m in news]
    said = [x['error'] for x in lab.server('a')['mesh']['found'] if x['name'] == 'b']
    print('   said of the link to b:', said)
    s.close()
    # (the Rust host's sometimes looks before ssh has said its word)
    assert said and ('ssh was refused' in said[0] or not lab.is_ours('a') and "didn't answer" in said[0]), said


def thinks(lab):
    """A model of b's Ollama that thinks is told of on a as one that does, and one that doesn't isn't: pi asks for its answer apart from its thinking."""
    class Served(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_): pass
        def said(self, m):
            out = json.dumps(m).encode()
            self.send_response(200); self.send_header('Content-Type', 'application/json'); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
        def do_GET(self): self.said({'version': '0.9.1'} if self.path == '/api/version' else {'models': [{'name': n, 'digest': 'd-' + n, 'size': 1000} for n in ('ponders', 'plain')] if self.path == '/api/tags' else []})
        def do_POST(self):
            m = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            self.said({'capabilities': ['completion', 'tools', *(['thinking'] if m.get('model') == 'ponders' else [])], 'parameters': 'num_ctx 6000', 'model_info': {'general.architecture': 'llama', 'llama.context_length': 5000}})
    served = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Served)
    threading.Thread(target=served.serve_forever, daemon=True).start()
    try:
        os.makedirs(lab.home('b/config/baude'))
        lab.write('b', 'config/baude/settings.json', json.dumps({'ollama_url': f'http://127.0.0.1:{served.server_port}'}))
        lab.host('a'); lab.host('b')
        lab.link('a', 'b')
        def told():
            try:
                with open(lab.home('a') + '/run/mesh-endpoints.json') as f: return {m.get('id') or m['value']: bool(m.get('thinking')) for e in json.load(f)['endpoints'] if e['provider'] == 'ollama' for m in e['models']}
            except OSError: return {}
        lab.until(30, "b's models told of on a", lambda: len(told()) == 2)
        print('   told:', told())
        assert {k.removeprefix('ollama/'): v for k, v in told().items()} == {'ponders': True, 'plain': False}, told()
    finally: served.shutdown()


def asked_once(lab):
    """The Shared docs looked for on a host from before there were any, over 80 s: its error is an answer, so it's asked once, by one connection, not over and over."""
    def older(got):
        out = []
        for line in got.split(b'\n'):
            try: m = json.loads(line)
            except ValueError: m = {}
            said = m.get('msg') if isinstance(m, dict) else None
            if isinstance(said, dict) and said.get('op') == 'bot_docs' and 'action' not in said:
                line = json.dumps({**m, 'msg': {'req': said.get('req'), 'op': 'error', 'error': 'no session shared'}}).encode()
            out.append(line)
        return b'\n'.join(out)
    # (looked for again after 20 s, then 40, where nobody could be asked)
    lab.hears = True
    lab.host('a'); lab.host('b')
    ways = lab.link('a', 'b'), lab.link('b', 'a')
    lab.kill('a')
    for w in ways: w.says = older
    lab.host('a')
    time.sleep(80)
    heard = b''.join(x for w in ways for x in list(w.heard))
    asks, hellos, made = sum(b'"bot_docs"' in x and b'"action"' in x for x in heard.split(b'\n')), heard.count(b'"op":"hello"'), sum(w.made for w in ways)
    print(f'   in 80 s, both ways: {asks} bot_docs asked, {hellos} hellos, {made} connections made')
    assert 0 < asks <= 2 and hellos <= 10 and made <= 4


ALL = [linked, held, chats, forwarded, children, scripted, tools, models, copied, mlx, agents, stopped, elsewhere, hosted, by_proxy, begins, restarted, collected, crossing, straight, unlinked, operators, address, dropped, gone_round, many, short_outage, moved, woke, looks_alive, slow_link, far_chat, longer_outage, from_afar, says_why, thinks, asked_once]

if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('--ours'); p.add_argument('--connect', default='rust'); p.add_argument('names', nargs='*')
    o = p.parse_args()
    if unknown := set(o.names) - {f.__name__ for f in ALL}: sys.exit(f'no such scenario: {", ".join(sorted(unknown))}')
    if rig.MAC: sys.exit('run it on Linux: python3 -I test/mesh.py')
    rig.alone()
    sys.stdout.reconfigure(line_buffering=True)
    bad = 0
    for f in [f for f in ALL if not o.names or f.__name__ in o.names]:
        for ours in ([o.ours] if o.ours else ['all', 'a,hub,h1', 'b,h2']):
            began = time.time()
            try:
                with Lab(ours, o.connect) as lab:
                    try: f(lab)
                    except (Failed, AssertionError, OSError, KeyError) as e:
                        gone = {n: p.poll() for n, p in lab.hosts.items() if p.poll() is not None}
                        at = [x.lineno for x in traceback.extract_tb(e.__traceback__) if x.name == f.__name__]
                        raise Failed(f'line {at[-1:]}: {type(e).__name__} {str(e)[:4000]}\nended by themselves: {gone}\n{lab.logs()}')
                print(f'ok   {f.__name__} (ours: {ours}) {time.time() - began:.0f} s')
            except (Failed, AssertionError, OSError, KeyError) as e:
                bad += 1
                print(f'BAD  {f.__name__} (ours: {ours}): {type(e).__name__} {str(e)[:6000]}')
    sys.exit(1 if bad else 0)
