#!/usr/bin/env python3
"""The tools a chat's agent has, the Rust host's and ours, said the same lines before the same made-up host: every answer
and every request they make of it compared, word for word.

    python3 -I test/tools.py [PART]…      (on Linux; ours: .tmp/baude-daemon, or BAUDE_DAEMON)

Nothing of the owner's is touched: a HOME, a socket and a PATH made under .tmp, and a host that's a table of answers here."""
import base64, concurrent.futures as futures, json, os, pathlib, re, shutil, socket, stat, subprocess, sys, tempfile, threading, time

HERE = pathlib.Path(__file__).resolve().parent.parent
OURS = pathlib.Path(os.environ.get('BAUDE_DAEMON', HERE / '.tmp/baude-daemon')).resolve()
RUST = pathlib.Path(os.environ.get('RUST_DAEMON', HERE / '.tmp/reference-bins/baude-daemon')).resolve()

ME, OTHER, BOT, FAR = '11111111-1111-4111-8111-111111111111', '22222222-2222-4222-8222-222222222222', '33333333-3333-4333-8333-333333333333', '44444444-4444-4444-8444-444444444444'
HERE_ID, FAR_ID, GONE_ID, OFF_ID = 'host-here', 'host-far', 'host-gone', 'host-off'

SESSIONS = {
    HERE_ID: [
        {'id': OTHER, 'title': 'Other “chat”', 'state': 'idle', 'cwd': '/work/other', 'model': 'opus', 'odd': {'kept': 1}},
        {'id': ME, 'title': 'Mine', 'state': 'working', 'cwd': '{DIR}/cwd', 'model': None},
        {'id': BOT, 'title': 'x', 'state': 'waiting', 'cwd': '/work/bot', 'bot': {'name': 'Mina', 'color': 'teal'}, 'archived': True},
        {'id': 'aaaa', 'title': 'Draft', 'draft': True, 'state': 'idle'}],
    FAR_ID: [{'id': FAR, 'title': 'Far chat', 'state': 'idle', 'cwd': '/far'}, {'id': 'far-bot', 'title': 'y', 'state': 'idle', 'bot': {'name': 'mina'}}],
}

def said(who, content, **more): return {'type': who, 'message': {'role': who, 'content': content}, **more}
def t(x): return {'type': 'text', 'text': x}
NOTE = '[Image: original 1900x2269, displayed at 1758x2100. Multiply coordinates by 1.08 to map to original image.]'
TRANSCRIPT = [said('user', 'First'), said('assistant', [t('One'), {'type': 'tool_use', 'id': 'a', 'name': 'Bash', 'input': {}}]),
    said('user', [{'type': 'tool_result', 'tool_use_id': 'a', 'content': 'ok'}, t(NOTE)]), said('assistant', [t('Two'), t('Three\n')]),
    said('user', 'hidden', isMeta=True), said('user', '<baude-sender kind="chat" name="A b">x</baude-sender>\n\nSecond é'), {'type': 'system', 'message': {'content': 'no'}},
    said('assistant', [t('x' * 20005)]), said('user', NOTE)]

MODELS = [{'value': 'opus', 'label': 'Opus'}, {'value': 'codex/gpt', 'label': 'G'}, {'value': 'antigravity/one', 'label': 'A'}, {'value': 'prov/x', 'label': 'X'}, {'value': 'agent/y', 'label': 'Y'}]
def info(host):
    i = {'id': host, 'name': {'host-here': 'Desk', 'host-far': 'Büro'}[host], 'version': 57, 'models': MODELS, 'providers': [{'id': 'prov', 'name': 'Prov', 'models': [{'value': 'prov/x', 'label': 'X'}]}]}
    if host == HERE_ID:
        i['mesh'] = {'members': [{'id': FAR_ID, 'name': 'Büro'}, {'id': 'host-broken', 'name': 'Broken'}], 'gone': [{'id': GONE_ID, 'name': 'Gone'}], 'links': [{'id': OFF_ID, 'name': 'Off'}], 'inactive': [OFF_ID]}
    return i

TASK = {'id': 'task-1', 'name': 'Morning', 'script': 'print(1)', 'runtime': 'python', 'form': [], 'triggers': [], 'variables': {'b': 1, 'a': 2.50}, 'paused': False, 'timeout_s': 60, 'color': 'x'}
RUN = {'id': 'run-1', 'task': 'task-1', 'status': 'finished', 'started': 1700000000.5, 'inputs': {'z': 1, 'a': [1, 2.0]}, 'odd': 1}
ASK = {'ask': 'ask-1', 'version': 3}

class Host:
    """The made-up host: a socket whose requests are answered from here, each kept."""
    def __init__(self, folder):
        self.folder, self.path, self.got, self.lock, self.ways = folder, folder / 'run/host.sock', [], threading.Lock(), {}
        self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        self.path.unlink(missing_ok=True)
        self.sock = socket.socket(socket.AF_UNIX); self.sock.bind(str(self.path)); self.sock.listen(64)
        self.runs, self.over = 0, False
        threading.Thread(target=self.serve, daemon=True).start()
    def serve(self):
        while not self.over:
            try: c, _ = self.sock.accept()
            except OSError: return
            threading.Thread(target=self.one, args=(c,), daemon=True).start()
    def close(self): self.over = True; self.sock.close()
    def one(self, c):
        host = HERE_ID; f = c.makefile('rb')
        def send(m):
            try: c.sendall((json.dumps(m, ensure_ascii=False) + '\n').encode())
            except OSError: pass
        try:
            for line in f:
                m = json.loads(line); op = m.get('op')
                with self.lock: self.got.append((host, m))
                if op == 'ping': continue
                if op == 'relay':
                    if m['to'] != FAR_ID: send({'op': 'error', 'req': m['req'], 'error': 'no such host', 'detail': f"{m['to']} isn't reachable"}); continue
                    host = m['to']; send({'op': 'relayed', 'req': m['req']}); continue
                if op == 'hello': send({'op': 'hello', 'version': 57, 'server': info(host)}); continue
                for r in self.answer(host, m, c) or []:
                    if isinstance(r, (int, float)): time.sleep(r)
                    elif r == 'close': c.shutdown(socket.SHUT_RDWR); return
                    else: send({**r, **({'req': m['req']} if 'req' in m and 'req' not in r and r['op'] not in ('claude', 'exited') else {})})
        except (OSError, ValueError): pass
        finally:
            f.close(); c.close()
    def answer(self, host, m, c):
        op, way = m['op'], self.ways
        if op in way:
            w = way[op]; return w(m) if callable(w) else w
        if op == 'subscribe': return [{'op': 'sessions', 'sessions': json.loads(json.dumps(SESSIONS[host]).replace('{DIR}', str(self.folder)))}]
        if op == 'transcript':
            if not any(s['id'] == m.get('session') for s in SESSIONS[host]): return [{'op': 'error', 'error': f"no session {m.get('session')}"}]
            data = ''.join(json.dumps(x, ensure_ascii=False) + '\n' for x in TRANSCRIPT).encode(); at = m.get('offset') or 0
            if at < 0: at = max(len(data) + at, 0)
            piece = data[at:at + min(m.get('limit') or 1 << 20, 9000)]
            piece = piece[:piece.rfind(b'\n') + 1] or data[at:data.find(b'\n', at) + 1]       # (whole lines, or the one that's longer than that)
            if m.get('exact'): piece = data[at:at + m['limit']]
            return [{'op': 'transcript', 'session': m.get('session'), 'offset': at, 'data': base64.b64encode(piece).decode(), 'size': len(data), 'next': at + len(piece)}]
        if op == 'attach': return [{'op': 'attached', 'session': next(s for s in SESSIONS[host] if s['id'] == m['session']), 'asks': []}]
        if op == 'input':
            words = m['msg']['message']['content'][0]['text']
            back = [{'op': 'claude', 'session': m['session'], 'msg': x} for x in ANSWERS.get(words, [said('assistant', [t('Hm.')]), {'type': 'result', 'result': 'Heard: ' + words, 'is_error': False}])]
            if words == 'refuse': return [{'op': 'error', 'error': 'busy', 'detail': 'try later'}]
            if words == 'exit': return [{'op': 'ok'}, {'op': 'exited', 'session': m['session'], 'code': 3}]
            return [{'op': 'ok'}] + back
        if op == 'start': return [{'op': 'started', 'session': {'id': OTHER, 'title': m.get('title')}}, {'op': 'claude', 'session': OTHER, 'msg': {'type': 'result', 'result': 'Made: ' + m['prompt'], 'is_error': True}}]
        if op == 'waits_on': return [{'op': 'waits_on'}]
        if op == 'accounts': return [{'op': 'accounts', 'accounts': [{'id': 'acc-1', 'name': 'Work', 'provider': 'claude', 'kind': 'oauth'}, {'id': 'acc-2', 'name': 'Key', 'provider': 'codex', 'kind': 'api_key'}],
            'defaults': {'claude': 'acc-1', 'codex': '', 'antigravity': ''}, 'disabled': ['acc-2', 'codex'], 'missing': {'antigravity': 'no'}, 'claude_cli': True, 'antigravity_cli': True,
            'last_usage': {'acc-1': {'read': 1700000000.25, 'usage': [{'key': 'five_hour', 'name': '5 h', 'percent': 12.0, 'resets': 1700003600}, {'name': 'Week', 'percent': 3}]}, '': {'read': 5, 'usage': []}}}]
        if op == 'bot_docs':
            a = m['action']
            if m['session'] == 'shared' and host == HERE_ID: return [{'op': 'bot_docs', 'entries': [{'path': 'Home.md', 'directory': False}], 'text': '  '}]
            return [{'op': 'bot_docs', **({'entries': [{'path': 'Home.md', 'directory': False}, {'path': 'A', 'directory': True}, {'path': 'A/b.md', 'directory': False, 'size': 3}, {'path': 'c.txt', 'directory': False}]} if a == 'list' else {'path': m['path']}), **({'text': 'The page'} if a == 'read' else {})}]
        if op == 'bot': return [{'op': 'bot', 'session': m['session']}]
        if op == 'tasks': return [{'op': 'tasks', 'tasks': [TASK] + ([{**TASK, **m['set'], 'id': m['set'].get('id') or 'new-task'}] if m.get('set') else []), 'saved': (m.get('set') or {}).get('id') or 'new-task'}]
        if op == 'task': return [{'op': 'task', 'task': TASK, 'runs': [RUN]}] if m['id'] == 'task-1' else [{'op': 'error', 'error': 'no task ' + m['id']}]
        if op == 'run_task': return [{'op': 'task_started', 'run': {**RUN, 'status': 'running'}}]
        if op == 'task_run': return [{'op': 'task_run', 'run': RUN, 'log': [{'at': 1.5, 'text': 'hé'}], 'pictures': [{'name': 'a.png', 'data': 'AAAA', 'mime': 'image/png'}, {'name': 'b', 'data': 'BBBB'}] if m.get('pictures') else []}]
        if op == 'answer_task': return [{'op': 'task_answered', 'task': 'task-1', 'run': m['run'], 'values': {'b': 1, 'a': True}, 'text': m.get('text')}]
        if op in ('inbox_press', 'inbox_withdraw', 'inbox_thread_reply'): return [{'op': 'inbox_done', 'ask': m['ask']}]
        if op == 'inbox_raise': return [{'op': 'inbox_raised', **ASK}]
        if op == 'inbox_revise': return [{'op': 'inbox_raised', **ASK, 'answered': {'button': 1, 'label': 'Yes', 'values': {'b': 2, 'a': 1}, 'at': 5.5}}]
        if op == 'inbox_wait': return [{'op': 'inbox_answered', 'ask': m['ask'], 'version': 4, 'status': 'answered', 'answer': {'button': 0, 'label': 'No', 'at': 2}}]
        if op == 'autofix': return [{'op': 'autofix', 'session': m['session'], 'autofix': {'number': 4, 'repo': 'made/up', 'on': m.get('on', False)}}]
        if op == 'search_chats': return [{'op': 'search_chats', 'hits': [{'session': 'a', 'title': 'T', 'who': 'user', 'text': 'x', 'offset': 1, 'at': '2026-01-0%dT00:00:00.5Z' % (1 if host == HERE_ID else 2)}, {'session': 'b', 'title': None, 'who': 'assistant', 'text': 'y', 'offset': 2, **({} if host == HERE_ID else {'at': '2025-12-31T00:00:00Z'})}]}]  # one undated: Rust orders ties by whichever thread ends first
        if op == 'emission': return [{'op': 'emission', 'result': self.browser(m['call'])}]
        if op == 'multiplex':
            k = m['call']['op']
            return [{'op': 'multiplex', 'result': {'z': 1, 'a': {'q': 1, 'b': 2}, **({'screen': 'line\n' * 3} if k == 'read' else {'screen': None} if k == 'type' else {}), **({'error': 'no terminal'} if k == 'close' else {})}}]
        if op == 'notes': return [{'op': 'notes', 'notebooks': [{'id': 'n1', 'name': ' Field  notes ', 'pages': {'Work:Plans': 'plan é', 'Home': 'hi', 'ideas': ''}}, {'id': 'n2', 'name': '', 'pages': {}}]}]
        if op == 'edits': return [{'op': 'edits', 'edits': [{'id': 'e1', 'notebook': 'n1', 'page': 'Home', 'old': 'hi', 'new': 'ho', 'by': 'Ada', 'status': 'pending', 'gone': True, 'at': 1}], 'decided': [{'id': 'e0', 'notebook': 'n1', 'page': 'Home', 'old': 'a', 'new': 'b', 'by': 'Sam', 'status': 'accepted', 'at': 1}]}]
        if op in ('edit_propose', 'edit_revise', 'edit_withdraw'): return [{'op': 'edit', 'edit': {'id': 'e2', 'notebook': 'n1', 'page': 'Home', 'old': 'hi', 'new': 'ho', 'by': 'x', 'at': 1, 'status': 'withdrawn' if op == 'edit_withdraw' else 'pending'}, 'took_in': ['e1', 'e3'] if op == 'edit_propose' else []}]
        if op == 'machine': return [{'op': 'machine', 'zeta': 1, 'alpha': [1.0, 1e3, 12345678901234567890], 'text': 'ø\u2028'}]
        return [{'op': 'error', 'error': 'unknown op', 'detail': op}]
    def browser(self, call):
        k, tab = call['op'], call.get('tab')
        base = {'tab': tab or 'tab-1', 'title': 'Page', 'url': 'https://example.invalid/', 'loading': False}
        if tab == 'gone': return {'error': 'no tab gone'}
        return {**base, **{'tabs': {'tabs': [{'tab': 'tab-1', 'prompts': [{'tab': 'tab-1', 'kind': 'alert'}]}, 'odd'], 'downloads': []}, 'sites': {'sites': ['a.invalid']},
            'screenshot': {'image': 'AAAA', 'width': 800, 'height': 600}, 'zoom': {'image': 'BBBB', 'mime': 'image/png', 'width': 4000, 'height': 9000}, 'read_page': {'page': 'P' * min(call.get('max_chars') or 70000, 70000)},
            'get_text': {'text': 'words', 'page': ''}, 'scroll': {'in_view': None}, 'click': {'changed': 'a\nb', 'acted': True}, 'key': {'error': 'no such key', 'changed': {'a': 1.0}}}.get(k, {'did': call})}

ANSWERS = {
    'long': [said('assistant', [t('a'), t(''), {'type': 'tool_use'}]), said('assistant', [t('b')]), {'type': 'result'}],
    'fails': [{'type': 'result', 'result': 'boom', 'is_error': True}],
    'big': [{'type': 'result', 'result': 'é' * 20010}],
    'Second é': [],
}

class Server:
    def __init__(self, binary, args, folder, env):
        e = {'HOME': str(folder / 'home'), 'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', 'BAUDE_RUNTIME_DIR': str(folder / 'run'), **env}
        self.p = subprocess.Popen([str(binary), *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=e, cwd=folder)
        self.lines, self.more = {}, threading.Condition()
        threading.Thread(target=self.read, daemon=True).start()
    def read(self):
        for line in self.p.stdout:
            with self.more:
                try: k = json.dumps(json.loads(line).get('id'))
                except ValueError: k = 'odd'
                self.lines[k] = line.decode(errors='replace'); self.more.notify_all()
    def say(self, line):
        try: self.p.stdin.write((line + '\n').encode()); self.p.stdin.flush()
        except OSError: pass
    def wait(self, id, s=25):
        with self.more:
            return self.lines.get(json.dumps(id)) if self.more.wait_for(lambda: json.dumps(id) in self.lines or self.p.poll() is not None, s) else f'(nothing in {s} s)'
    def call(self, id, tool, args, s=25):
        self.say(json.dumps({'jsonrpc': '2.0', 'id': id, 'method': 'tools/call', 'params': {'name': tool, 'arguments': args}}, ensure_ascii=False)); return self.wait(id, s)
    def end(self):
        try: self.p.stdin.close(); self.p.wait(5)
        except (subprocess.TimeoutExpired, OSError): self.p.kill(); self.p.wait()
        return self.p.returncode

UUID = re.compile(r'[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}')
def alike(m):
    """A request with what differs at each run made the same."""
    m = json.loads(json.dumps(m))
    if m.get('op') == 'hello': m['version'] = 0
    if 'since' in m: m['since'] = round(m['since'] / 1e4)
    if m.get('start_key'): m['start_key'] = 'key'
    on = m.get('on')
    if isinstance(on, dict) and 'until' in on:
        on['until'] = round((on['until'] - time.time()) / 60)
        if on.get('key'): on['key'] = 'key'
    return m

def calls():
    """(part, args of the program, its environment, [(tool, arguments)])"""
    chat, bot = {'BAUDE_SESSION': ME}, {'BAUDE_SESSION': ME, 'BAUDE_BOT_OF': json.dumps({'id': BOT, 'name': 'Mina', 'host': None})}
    yield 'mesh', ['mesh-tools'], chat, [
        ('hosts', {}), ('subscriptions', {}), ('subscriptions', {'host': 'Büro'}), ('subscriptions', {'host': 'nope'}), ('subscriptions', {'host': 'Off'}), ('chats', {}), ('chats', {'bots': True}), ('chats', {'host': 'Büro', 'bots': 1}), ('chats', {'host': GONE_ID}),
        ('read_chat', {'session': OTHER}), ('read_chat', {'session': OTHER, 'last': 1}), ('read_chat', {'session': FAR, 'last': '2', 'offset': 0}), ('read_chat', {'session': OTHER, 'offset': 200, 'last': 9}), ('read_chat', {'session': 'nope'}), ('read_chat', {}),
        ('read_chat', {'session': OTHER, 'last': 'x'}), ('read_chat', {'session': OTHER, 'last': [1]}), ('read_chat', {'session': 'nope', 'host': 'Büro'}),
        ('search_chats', {'query': 'x'}), ('search_chats', {'query': 'x', 'days': 2, 'limit': 1, 'regex': True, 'bots': 'yes'}), ('search_chats', {'query': ' '}), ('search_chats', {'query': 'x', 'host': 'Desk', 'limit': 0}),
        ('message_chat', {'session': OTHER, 'text': 'hello'}), ('message_chat', {'session': OTHER, 'text': 'long'}), ('message_chat', {'session': OTHER, 'text': 'fails'}), ('message_chat', {'session': OTHER, 'text': 'big'}), ('message_chat', {'session': OTHER, 'text': 'refuse'}),
        ('message_chat', {'session': OTHER, 'text': 'exit'}), ('message_chat', {'session': FAR, 'text': 'hello', 'wait': False}), ('message_chat', {'session': FAR, 'text': 'hello', 'wait': 0, 'notify': False}), ('message_chat', {'session': ME, 'text': 'hello'}), ('message_chat', {'session': OTHER}),
        ('message_chat', {'text': 'x'}), ('message_chat', {'session': 'Mina', 'text': 'hello'}), ('message_chat', {'session': 'mina', 'host': 'Büro', 'text': 'hello'}), ('message_chat', {'sessions': [OTHER, 'nope', 3, OTHER, ME], 'session': FAR, 'text': 'hi all'}), ('message_chat', {'sessions': [OTHER]}),
        ('message_chat', {'session': OTHER, 'text': 'hello', 'timeout_s': 'soon'}), ('message_chat', {'session': 12, 'text': 7}),
        ('start_session', {'prompt': 'Do  this\nnow'}), ('start_session', {'prompt': 'x' * 80, 'host': 'Büro', 'model': 'opus', 'cwd': '/w', 'mode': 'plan', 'account': 'acc-1', 'browser_profile': 'p', 'wait': False}), ('start_session', {'prompt': 'p', 'title': '', 'notify': None, 'timeout_s': '90'}), ('start_session', {}), ('start_session', {'prompt': None, 'account': 5}), ('start_session', {'prompt': 'p', 'host': 'Broken?'}),
        ('bot_docs', {'action': 'list'}), ('bot_docs', {'action': 'read', 'path': 'Home.md', 'session': 'Mina', 'host': 'Desk'}), ('bot_docs', {'action': 'burn'}), ('bot_docs', {}), ('bot_docs', {'action': 'write', 'path': 'a.md', 'text': 5}), ('promote', {'name': ' New '}), ('promote', {'name': 'X', 'session': OTHER}), ('promote', {}), ('promote', {'name': '  '}),
        ('tasks', {}), ('tasks', {'session': 'nobody'}), ('task', {'id': 'task-1'}), ('task', {'id': 'other'}), ('task', {}), ('set_task', {'name': 'N', 'script': 's', 'variables': {'b': 1, 'a': None}}), ('set_task', {'id': 'task-1', 'paused': True}), ('set_task', {'id': 'task-1', 'delete': True}), ('set_task', {'delete': 1}),
        ('run_task', {'id': 'task-1'}), ('run_task', {'id': 'task-1', 'wait': True, 'inputs': {'z': 1, 'a': 2}, 'stop_on': 'failure'}), ('run_task', {}), ('run_task', {'id': 'task-1', 'inputs': [1]}), ('run_task', {'id': 'task-1', 'session': BOT, 'host': 'Desk'}), ('inline_task', {'script': 'x', 'runtime': 'python', 'name': 'n', 'timeout_s': 5, 'description': 'd'}), ('inline_task', {'script': 'x', 'runtime': 'cobol'}), ('inline_task', {'script': 1}), ('inline_task', {'timeout_s': 'x'}),
        ('task_sdk', {}), ('task_sdk', {'topic': 'ask'}), ('task_sdk', {'topic': 'zzzz'}), ('task_run', {'run': 'run-1'}), ('task_run', {}), ('answer_task', {'run': 'run-1', 'answer': {'b': 1, 'a': 2}, 'text': 't'}), ('answer_task', {'answer': 3}), ('answer_task', {}),
        ('answer_ask', {'ask': 'ask-1', 'button': 1, 'values': {'b': 1, 'a': 2}}), ('answer_ask', {'ask': 'ask-1'}), ('answer_ask', {'button': 1}), ('answer_ask', {'ask': 'ask-1', 'button': 'x'}), ('answer_ask', {'ask': 'ask-1', 'button': 1.5}), ('revise_ask', {'ask': 'ask-1', 'title': None, 'body': 'B'}), ('revise_ask', {'ask': 'ask-1', 'buttons': [{'label': 'A', 'x': 1}], 'form': []}), ('revise_ask', {'ask': 'ask-1', 'buttons': ['A']}), ('revise_ask', {'ask': 'ask-1', 'buttons': 'A'}), ('revise_ask', {}),
        ('call_op', {'op': 'machine', 'args': {'req': 9, 'as': 'x', 'q': {'b': 1}}}), ('call_op', {'op': 'nothing_known'}), ('call_op', {'op': 'machine', 'host': 'Büro', 'timeout_s': 900}), ('call_op', {}), ('call_op', {'op': 'machine', 'args': 5}), ('call_op', {'op': 'read_file', 'args': {'path': 5}}), ('call_op', {'op': 'transcript', 'args': {'session': None}}), ('nope', {}), ('hosts', 7)]
    yield 'bot', ['mesh-tools', '--only', 'tasks,bot_docs,run_task,hosts'], bot, [('tasks', {}), ('bot_docs', {'action': 'list'}), ('run_task', {'id': 'task-1'}), ('run_task', {'id': 'task-1', 'session': OTHER}), ('chats', {})]
    yield 'meta', ['mesh-tools', '--as-meta', '--socket={DIR}/run/host.sock'], {}, [('message_chat', {'session': FAR, 'text': 'hello'}), ('start_session', {'prompt': 'x', 'wait': False}), ('tasks', {}), ('promote', {'name': 'x'}), ('message_chat', {'session': OTHER, 'text': 'hello', 'wait': False})]
    yield 'task', ['mesh-tools'], {'BAUDE_TASK_RUN': 'run-9', 'BAUDE_TASK_TOKEN': 'tok', 'BAUDE_SPAWNED_BY': BOT, 'BAUDE_SOCKET': '{DIR}/run/host.sock', 'BAUDE_RUNTIME_DIR': '/nowhere'}, [('start_session', {'prompt': 'x', 'wait': False}), ('start_session', {'prompt': 'x', 'wait': False, 'host': 'Büro'})]
    yield 'nohost', ['mesh-tools', '--socket', '{DIR}/none/host.sock'], chat, [('hosts', {}), ('task_sdk', {'topic': 'form'})]
    yield 'openfolder', ['mesh-tools', '--socket', '{DIR}/open/host.sock'], chat, [('hosts', {})]
    pic = base64.b64encode(b'\x89PNG...').decode()
    yield 'chat', ['chat-tools'], chat, [
        ('autofix', {}), ('autofix', {'on': True}), ('autofix', {'on': 'x'}), ('shared_docs', {'action': 'list'}), ('shared_docs', {'action': 'read', 'path': 'A/b.md'}), ('shared_docs', {'action': 'read'}), ('shared_docs', {'action': 'write', 'path': 'x.md', 'text': 'w'}), ('shared_docs', {'action': 'x'}), ('shared_docs', {}),
        ('ask_user', {'title': 'T', 'body': 'B', 'buttons': ['Yes', {'label': 'No', 'style': 'x', 'odd': 1}]}), ('ask_user', {'body': 'B', 'buttons': ['Yes'], 'wait_s': 5}), ('ask_user', {'body': 'B'}), ('ask_user', {'buttons': []}), ('ask_user', {'body': 'B', 'buttons': [5]}), ('ask_user', {'body': 'B', 'buttons': 5}),
        ('ask_user', {'body': 'B', 'buttons': ['Y'], 'form': [{'name': 'a', 'kind': 'text', 'odd': 1}]}), ('ask_user', {'body': 'B', 'buttons': ['Y'], 'form': [{'name': 5}]}),
        ('ask_user', {'body': 'B', 'buttons': ['Y'], 'pictures': ['p.png', {'path': '~/h.png'}, {'name': 'n', 'data': 'data:image/png;base64,AA AA\n'}, {'path': '{DIR}/cwd/p.png', 'name': 'q'}]}),
        *[('ask_user', {'body': 'B', 'buttons': ['Y'], 'pictures': p}) for p in ([{'path': 'none.png'}], [{}], [{'name': 'z'}], 5, [5], ['/dev/null'], ['{DIR}/cwd'], [['a']], [{'path': '{DIR}/cwd/shut.png'}])],
        ('revise_ask', {'ask': 'ask-1', 'body': 'x'}), ('revise_ask', {'body': 'x'}), ('reply_ask', {'ask': 'ask-1', 'text': 'x'}), ('reply_ask', {'ask': 'ask-1', 'text': 'x', 'buttons': ['More']}), ('reply_ask', {}), ('withdraw_ask', {'ask': 'ask-1'}), ('withdraw_ask', {}), ('read_ask', {'ask': 'ask-1', 'wait_s': '3'}), ('read_ask', {'ask': 'ask-1', 'wait_s': -4}), ('read_ask', {}), ('zip', {})]
    yield 'chatless', ['chat-tools'], {}, [('autofix', {}), ('ask_user', {'body': 'b', 'buttons': []}), ('read_ask', {'ask': 'a'}), ('withdraw_ask', {})]
    yield 'browser', ['emission-tools'], chat, [
        ('tabs_context', {}), ('tabs_context', {'sites': True}), ('navigate', {'url': 'https://example.invalid/', 'junk': 1}), ('navigate', {'url': 'https://example.invalid/', 'tabId': 'tab-7', 'host': 'Büro'}), ('screenshot', {}), ('zoom', {'region': [1, 2, 3, 4]}), ('read_page', {}), ('get_page_text', {}), ('scroll', {}), ('click', {'ref': 'r1'}), ('click', {'ref_id': 'r1'}), ('key', {'text': 'Enter'}),
        ('javascript_tool', {'action': 'x', 'text': '1'}), ('javascript_tool', {'action': 'javascript_exec', 'text': '1'}), ('find', {'query': 'q'}), ('wait', {}), ('prompts', {}), ('tabs_close', {'tabId': 'tab-1'}), ('tabs_create', {}), ('save_pdf', {}), ('save_pdf', {'path': '~/x/', 'tabId': 'tab-1', 'host': 'Büro'}), ('save_pdf', {'path': 5}), ('navigate', {'tabId': 'gone', 'url': 'x'}), ('nope', {}),
        ('browser_batch', {}), ('browser_batch', {'actions': []}), ('browser_batch', {'actions': [{'name': 'javascript_tool'}]}), ('browser_batch', {'actions': [{'name': 'zip'}]}), ('browser_batch', {'actions': [{'name': 5}]}), ('browser_batch', {'actions': [{}, 4]}), ('browser_batch', {'actions': [{'name': True}]}), ('browser_batch', {'actions': [{'name': 'click', 'input': 4}]}), ('browser_batch', {'actions': [{'name': 'wait'}] * 26}),
        ('browser_batch', {'actions': [{'name': 'mcp__emission__click', 'input': {'ref': 'a'}}, {'name': 'screenshot'}, {'name': 'get_page_text', 'input': {}}, {'name': 'key', 'input': {'text': 'x'}}]}), ('browser_batch', {'actions': [{'name': 'click'}, {'name': 'zoom', 'input': {}}, {'name': 'read_page'}, {'name': 'read_page', 'input': {'max_chars': 40000}}, {'name': 'read_page'}, {'name': 'screenshot'}, {'name': 'find'}]}),
        ('browser_batch', {'actions': [{'name': 'click'}, {'name': 'navigate', 'input': {'host': 'nope'}}, {'name': 'click'}, {'name': 'find'}]})]
    yield 'profile', ['emission-tools'], {'BAUDE_BROWSER_AS': '{"id":"prof","name":""}'}, [('find', {'query': 'q'})]
    yield 'browserless', ['emission-tools'], {}, [('find', {'query': 'q'})]
    yield 'terminals', ['multiplex-tools'], chat, [('list_terminals', {}), ('read_terminal', {'terminal': 'a', 'junk': 1}), ('send_text', {'terminal': 'a', 'text': 'x', 'host': 'Büro'}), ('close_terminal', {'terminal': 'a'}), ('open_terminal', {'host': 'nope'}), ('zip', {})]
    yield 'terminalless', ['multiplex-tools'], {}, [('list_terminals', {})]
    yield 'mcp', ['mcp', '--name', 'Some agent'], {}, [('hosts', {}), ('message_chat', {'session': OTHER, 'text': 'hello', 'wait': False}), ('list_notebooks', {}), ('list_notebooks', {'host': 'Büro'}), ('list_pages', {'notebook': 'field NOTES'}), ('list_pages', {'notebook': 'n2'}), ('list_pages', {'notebook': 'z"'}), ('list_pages', {}), ('read_page', {'notebook': 'n1', 'page': 'plans'}), ('read_page', {'notebook': 'n1', 'page': 'nope'}), ('read_page', {'notebook': 'n1'}),
        ('propose_edit', {'notebook': 'n1', 'page': 'Home', 'old_text': 'hi', 'new_text': 'ho'}), ('propose_edit', {'notebook': 'n1'}), ('propose_edit', {}), ('revise_edit', {'notebook': 'n1', 'id': 'e1', 'new_text': 'x'}), ('revise_edit', {'notebook': 'n1'}), ('withdraw_edit', {'notebook': 'n1', 'id': 'e1'}), ('withdraw_edit', {'notebook': 'n1', 'id': 4}), ('list_edits', {}), ('list_edits', {'all': True, 'notebook': 'n1'}), ('list_edits', {'all': 'x'}), ('zip', {})]
    F = '{DIR}/files'
    yield 'here', ['tools', '--cwd', F], {}, [
        ('Read', {'file_path': 'a.txt'}), ('Read', {'file_path': F + '/a.txt', 'offset': 2, 'limit': 1}), ('Read', {'file_path': 'a.txt', 'offset': 99}), ('Read', {'file_path': 'none'}), ('Read', {}), ('Read', {'file_path': 'sub'}), ('Read', {'file_path': '../files/./sub/../crlf.txt', 'offset': '1'}), ('Read', {'file_path': 'bad.bin'}), ('Read', {'file_path': 'empty'}), ('Read', {'file_path': 'a.txt', 'offset': 'x'}), ('Read', {'file_path': '~/h.png'}), ('Read', {'file_path': 'many.txt'}), ('Read', {'file_path': 'many.txt', 'offset': 1999, 'limit': 9000}),
        ('Write', {'file_path': 'new/deep/x.txt', 'content': 'hé\n'}), ('Write', {'file_path': 'sub', 'content': 'x'}), ('Write', {'file_path': 'a.txt/x', 'content': 'x'}), ('Write', {'file_path': 'num', 'content': 5}), ('Write', {'file_path': 'run.sh', 'content': 'echo 2\n'}), ('Write', {'file_path': 'link.txt', 'content': 'through\n'}), ('Write', {}),
        ('Edit', {'file_path': 'e.txt', 'old_string': 'one', 'new_string': '1'}), ('Edit', {'file_path': 'e.txt', 'old_string': 'two', 'new_string': '2'}), ('Edit', {'file_path': 'e.txt', 'old_string': 'two', 'new_string': '2', 'replace_all': True}), ('Edit', {'file_path': 'e.txt', 'old_string': '', 'new_string': '2'}), ('Edit', {'file_path': 'bad.bin', 'old_string': 'a', 'new_string': '2'}), ('Edit', {'file_path': 'cut.bin', 'old_string': 'a', 'new_string': '2'}), ('Edit', {'file_path': 'none', 'old_string': 'a'}),
        ('Bash', {'command': 'echo out; echo err >&2; exit 3'}), ('Bash', {'command': 'pwd; printf "a\\r\\nb"'}), ('Bash', {'command': 'echo e >&2'}), ('Bash', {'command': 'kill -9 $$'}), ('Bash', {'command': 'echo gone; sleep 9', 'timeout': 1}), ('Bash', {'command': 'head -c 40000 /dev/zero | tr "\\0" x'}), ('Bash', {'command': 'head -c 200000 /dev/zero | tr "\\0" x >&2; echo done'}), ('Bash', {}), ('Bash', {'command': 'cat; true'}),
        ('Grep', {'pattern': 'o[nN]e'}), ('Grep', {'pattern': 'one', 'path': 'a.txt'}), ('Grep', {'pattern': 'one', 'glob': '*.md'}), ('Grep', {'pattern': 'zzz'}), ('Grep', {'pattern': '^t.o$', 'path': 'a.txt'}),
        ('Glob', {'pattern': '**/*.md'}), ('Glob', {'pattern': '*.txt'}), ('Glob', {'pattern': 's?b/*'}), ('Glob', {'pattern': '[a-c].txt'}), ('Glob', {'pattern': '[!a-c]*.txt'}), ('Glob', {'pattern': '[a'}), ('Glob', {'pattern': 'zzz'}), ('Glob', {'pattern': '*', 'path': 'sub'}), ('Glob', {'pattern': '*', 'path': 'a.txt'}), ('Zip', {})]
    yield 'hereonly', ['tools', '--cwd', F, '--only', 'LS,Read, Exec'], {}, [('Read', {'file_path': 'a.txt'}), ('Write', {'file_path': 'x'}), ('Bash', {'command': 'true'})]

def furnish(d):
    shutil.rmtree(d, ignore_errors=True)
    for x in ('home', 'cwd', 'files/sub/.hidden', 'files/node_modules', 'open'): (d / x).mkdir(parents=True)
    os.chmod(d / 'open', 0o777)
    (d / 'home/h.png').write_bytes(b'home\n'); (d / 'cwd/p.png').write_bytes(b'\x89PNG\r\n'); (d / 'cwd/shut.png').write_bytes(b'x'); os.chmod(d / 'cwd/shut.png', 0)
    f = d / 'files'
    for i, (n, b) in enumerate({'sub/one.md': b'one\n', 'a.txt': 'one\ntwo\n é three\ntoo'.encode(), 'crlf.txt': b'a\r\nb\rc\r\n', 'bad.bin': b'ab\xffcd', 'cut.bin': b'ab\xe2\x82', 'empty': b'', 'e.txt': b'one two\r\ntwo\n', 'many.txt': b''.join(b'%d\n' % i for i in range(2500)),
            'top.md': b'One one\n', 'node_modules/n.md': b'one\n', 'sub/.hidden/h.md': b'one\n', 'run.sh': b'echo 1\n', 'real.txt': b'real\n', 'c.txt': b'c\n'}.items()):
        (f / n).write_bytes(b); os.utime(f / n, (1700000000 + i, 1700000000 + i))
    os.chmod(f / 'run.sh', 0o755); (f / 'link.txt').symlink_to('real.txt'); (f / 'sub/loop').symlink_to('..')

def tree(d):
    return {str(p.relative_to(d)): (oct(p.lstat().st_mode), os.readlink(p) if p.is_symlink() else p.read_bytes() if p.is_file() else None) for p in sorted((d / 'files').rglob('*'))}

def run_part(part, args, env, todo, which, ways=None):
    d = pathlib.Path(tempfile.gettempdir()) / f'bt-{os.getpid()}-{part}-{which}'
    furnish(d)
    fill = lambda x: json.loads(json.dumps(x).replace('{DIR}', str(d)))
    host = Host(d); host.ways = ways or {}
    if part == 'openfolder': s = socket.socket(socket.AF_UNIX); s.bind(str(d / 'open/host.sock'))
    bare = lambda s: s and s.replace(str(d), '{DIR}')
    s = Server(OURS if which == 'ours' else RUST, fill(args), d, fill(env)); out = []
    try:
        s.say(json.dumps({'jsonrpc': '2.0', 'id': 'i', 'method': 'initialize', 'params': {'protocolVersion': '2024-11-05'}})); out.append(('initialize', s.wait('i'), []))
        s.say('{"jsonrpc":"2.0","method":"notifications/initialized"}'); s.say('not json'); s.say('[1]')
        s.say('{"jsonrpc":"2.0","id":2.5,"method":"tools/list"}'); out.append(('tools/list', s.wait(2.5), []))
        s.say('{"jsonrpc":"2.0","id":"x","method":"ping"}'); out.append(('ping', s.wait('x'), []))
        for i, (tool, a) in enumerate(todo):
            with host.lock: host.got.clear()
            said = bare(s.call(i, tool, fill(a)))
            time.sleep(0.02)
            with host.lock: got = sorted(json.dumps([h, alike(m)], sort_keys=True, ensure_ascii=False) for h, m in host.got if m['op'] != 'ping')
            out.append((f'{tool} {json.dumps(a, ensure_ascii=False)[:160]}', said, [bare(g) for g in got]))
    finally:
        code = s.end(); host.close()
    out.append(('exit', str(code), []))
    if part == 'here': out.append(('files', bare(repr(tree(d))), []))
    for p in (d / 'cwd/shut.png',): os.chmod(p, 0o600)
    shutil.rmtree(d, ignore_errors=True)
    return out

def same_lines(what, line):
    """Grep and Glob: the Rust host gives files as the disk has them, ours by name; so their lines in any order."""
    if not what.startswith(('Grep', 'Glob')) or not line: return line
    try: m = json.loads(line); c = m['result']['content'][0]; c['text'] = '\n'.join(sorted(c['text'].split('\n'))); return json.dumps(m, ensure_ascii=False)
    except (ValueError, KeyError): return line

# What we do otherwise, on purpose: Rust's Grep without rg matches a line with its line end, so `$` never does but at a file's last; rg, and ours, do.
OTHERWISE = {'Grep {"pattern": "^t.o$", "path": "a.txt"}'}

# (and read_chat asks for a little of a chat's end, and more as it's needed, of its host alone: what it answers is the same)

def without_access(line):
    """tools/list, but for `access` and `archive_chats`, which the Rust list hasn't, `chats`, which gives more here (test/chats_under.py), and what it says of call_op and Bash, which ours lets."""
    line = line.replace(': never through Bash', '') if isinstance(line, str) else line
    try: m = json.loads(line)
    except (ValueError, TypeError): return line
    if 'tools' in (m.get('result') or {}): m['result']['tools'] = [x for x in m['result']['tools'] if x['name'] not in ('access', 'chats', 'archive_chats')]; return json.dumps(m, ensure_ascii=False)
    return line

def first_difference(a, b):
    a, b = a or '', b or ''
    i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    return f'at {i}:\n      rust …{a[max(0, i - 60):i + 160]!r}\n      ours …{b[max(0, i - 60):i + 160]!r}'

def arguments():
    """What each says of arguments it can't take."""
    bad = 0
    for args in (['tools'], ['tools', '--x'], ['tools', '--cwd'], ['mcp', '--x'], ['mesh-tools', '--x=1'], ['chat-tools', 'y']):
        got = [subprocess.run([str(b), *args], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=20, env={'HOME': '/nowhere', 'PATH': '/usr/bin:/bin'}) for b in (RUST, OURS)]
        got = [(g.returncode, g.stdout, g.stderr) for g in got]
        if got[0] != got[1]: bad += 1; print('  DIFFERS', args, *got, sep='\n    ')
    return bad

def main():
    only, bad, n = sys.argv[1:], 0, 0
    if not only or 'arguments' in only: bad += arguments()
    for part, args, env, todo in calls():
        if only and part not in only: continue
        with futures.ThreadPoolExecutor(2) as pool: rust, ours = [f.result() for f in [pool.submit(run_part, part, args, env, todo, w) for w in ('rust', 'ours')]]
        here = quiet = 0
        for (what, a, asked_a), (_, b, asked_b) in zip(rust, ours):
            n += 1
            if what == 'tools/list': a, b = without_access(a), without_access(b)
            a, b = same_lines(what, a), same_lines(what, b)
            quiet += (b or '(nothing').startswith('(nothing')
            if a != b and what not in OTHERWISE and not what.startswith('chats '): here += 1; print(f'  {part}: {what}\n    answers differ {first_difference(a, b)}')
            if asked_a != asked_b and not what.startswith(('chats ', 'read_chat ')): here += 1; print(f'  {part}: {what}\n    asks differ\n' + '\n'.join(f'      {"rust" if g in asked_a else "ours"} {g[:600]}' for g in sorted(set(asked_a) ^ set(asked_b)) or [f'{len(asked_a)} by rust, {len(asked_b)} by ours']))
        print(f'{part}: {"the same" if not here else f"{here} differences"} ({len(rust)} answers{f', {quiet} of them none' if quiet else ''})'); bad += here
    print(f'{n} answers, {bad} differences'); sys.exit(bool(bad))

if __name__ == '__main__': main()
