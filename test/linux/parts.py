#!/usr/bin/env python3
"""The Linux shell's sockets, Record's notebooks, sound, speech and updates, each by itself with no window: what test/linux/shell.py doesn't have.

    python3 -I test/linux/parts.py [clip clip_wayland web saved links notes sound speech update fell]          (on Linux; needs clang; SANITIZE=address,undefined)

Everything's in a folder of its own. No sound is heard and no microphone opened (test/linux/pulse.c stands in for the server's library), baude-speech is
test/speech.py, and updates come from a server on 127.0.0.1."""
import base64, hashlib, http.server, io, json, math, os, pathlib, shutil, signal, socket, stat, struct, subprocess, sys, tarfile, tempfile, threading, time, wave
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from shell import Shell, built, png, NOTES, PASTE, COPY, READ, RUN, UPDATE
MIC, PLAY, CLIP, SPEECH, SAVED = 13, 14, 18, 22, 24

done = 0
def ok(what, yes, seen=""):
    global done
    if not yes: raise AssertionError(f"{what}: {str(seen)[:700]}")
    done += 1
    print("ok ", what, flush=True)
def soon(f, s=4):
    end = time.time() + s
    while time.time() < end:
        if f(): return True
        time.sleep(0.02)
    return False

class Place:
    def __init__(self, tmp, exe, name):
        self.exe, self.at, self.shells = exe, tmp / name, []
        self.at.mkdir()
        (self.at / "home").mkdir()
    def env(self, **more):
        return {"HOME": str(self.at / "home"), "PATH": "/usr/bin:/bin", "BAUDE_BLOOD_HOME": str(self.at / "app"), "DBUS_SESSION_BUS_ADDRESS": f"unix:path={self.at}/none", "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={self.at}/none",
                "LC_ALL": "C.UTF-8", "TMPDIR": str(self.at), "PULSE_SERVER": f"unix:{self.at}/none", "BAUDE_QUIET": "1", "GIO_USE_VFS": "local", **{k: v for k, v in os.environ.items() if k.endswith("SAN_OPTIONS")}, **{k: str(v) for k, v in more.items()}}
    def shell(self, exe=None, **more):
        s = Shell(exe or self.exe, self.env(**more))
        self.shells.append(s)
        return s
    def ends(self, s):
        s.p.send_signal(signal.SIGTERM)
        ok("it ends well", s.p.wait(6) == 0, s.p.returncode)
    def end(self):
        for s in self.shells:
            if s.p.poll() is None: s.p.kill(); s.p.wait()

def dial(path, line=None, wait=True):
    c = socket.socket(socket.AF_UNIX)
    c.settimeout(5)
    c.connect(str(path))
    if line is not None: c.sendall(line.encode() + b"\n")
    return (c.makefile().readline().strip() if wait else c)

# ---- Multiplex's tabs from elsewhere, and quitting

def links(p):
    run = p.at / "run"
    run.mkdir()
    # (stand-ins for the present apps', which would take anything: never reached)
    present = []
    for name in ("emission/window-1.sock", "multiplex/2.sock"):
        (run / name).parent.mkdir(mode=0o700)
        present.append(socket.socket(socket.AF_UNIX)); present[-1].bind(str(run / name)); present[-1].listen(8); present[-1].setblocking(False)
    a = p.shell(BAUDE_RUNTIME_DIR=run)
    a.tell("listens", "-", str(run))
    at = run / "multiplex-blood" / f"{a.p.pid}.sock"
    ok("its socket is this person's alone", soon(at.exists) and soon(lambda: stat.S_IMODE(at.stat().st_mode) == 0o600) and stat.S_IMODE(at.parent.stat().st_mode) == 0o700)
    c = dial(at, '{"op":"list \\u00e9"}', False)
    q = a.news("link")
    ok("a line asked of it goes to the app", json.loads(q["line"]) == {"op": "list \u00e9"}, q)
    d = dial(at, '{"op":"second"}', False)
    r = a.news("link")
    a.tell("says", str(r["n"]), '{"second":true}')
    a.tell("says", str(q["n"]), '{"tabs":[]}')
    ok("each has its own answer", d.makefile().readline() == '{"second":true}\n' and c.makefile().readline() == '{"tabs":[]}\n')
    dead = at.parent / "1.sock"
    s = socket.socket(socket.AF_UNIX); s.bind(str(dead)); s.close()
    def hand(line, answers):
        b = subprocess.Popen([p.exe, str(run), line], env=p.env(BAUDE_RUNTIME_DIR=run), stdout=subprocess.PIPE, text=True)
        asked = []
        for x in answers: m = a.news("link"); asked.append(json.loads(m["line"])); a.tell("says", str(m["n"]), x)
        return b.communicate(timeout=8)[0].strip(), asked
    ok("a second start is a tab of the first's", hand('{"op":"open","cwd":"/x"}', ['{"opens":true}', '{"id":1}']) == ("1", [{"op": "info"}, {"op": "open", "cwd": "/x"}]) and not dead.exists())
    ok("one that isn't ours, or doesn't take it, isn't handed anything", hand('{"op":"open"}', ['{"pid":1}']) == ("0", [{"op": "info"}]) and hand('{"op":"open"}', ['{"opens":true}', '{"error":"no"}'])[0] == "0")
    b = subprocess.run([p.exe, str(run), "{}"], env=p.env(), capture_output=True, text=True)
    ok("a test that names no folder reaches nobody", b.stdout == "0\n")

    e = p.shell(BAUDE_RUNTIME_DIR=run)
    e.tell("quits", "-", str(run))
    mine = run / "emission-blood" / f"window-{e.p.pid}.sock"
    ok("a window can be told to go", soon(mine.exists))
    home = hashlib.sha1(f"{p.at}/home/.local/share/baude/emission-blood\0home".encode()).hexdigest()[:20] + ".sock"
    own = socket.socket(socket.AF_UNIX); own.bind(str(mine.parent / home)); own.listen(2)
    bot = socket.socket(socket.AF_UNIX); bot.bind(str(mine.parent / "bot.sock")); bot.listen(2)
    a.tell("quit", "-", str(run))
    ok("Quit ends it", e.p.wait(4) == 0 and soon(lambda: not mine.exists()), e.p.returncode)
    c, _ = bot.accept()
    ok("and a Bot's browser", json.loads(c.recv(100)) == {"op": "quit"})
    own.settimeout(0.3)
    try: own.accept(); told = True
    except TimeoutError: told = False
    ok("but not Baude's own pages'", not told)
    p.ends(a)
    ok("its socket goes with it", not at.exists())
    def reached(s):
        try: s.accept(); return True
        except BlockingIOError: return False
    ok("the present apps' sockets were never reached", not any([reached(s) for s in present]))

# ---- Record's notebooks

def notes(p):
    theirs, ours = p.at / "theirs", p.at / "ours"
    theirs.mkdir()
    (theirs / "records.json").write_text('{"books":["caf\u00e9"]}')
    env = dict(RECORD_DATA=theirs, RECORD_BLOOD_DATA=ours, BAUDE_APP="record")
    a = p.shell(**env)
    r = a.ask(NOTES, {"do": "open"})
    ok("begun as a copy of the other's, which is said", r["text"] == '{"books":["caf\u00e9"]}' and r["copy"] == str(theirs) and not r["broken"] and r["folder"] == str(ours) and json.loads(r["ask"]) == {}, r)
    b = p.shell(**env, BAUDE_RECORD_ASK='{"notebook":"Boats"}')
    ok("a second Record shows its page in the first, and goes", b.ask(NOTES, {"do": "open"}) == {"running": a.p.pid} and a.news("asked") == {"notebook": "Boats"} and b.p.wait(4) == 0)
    pages = [["Boats/One.md", "one"], ["Boats/Two.md", "two"], ["../out.md", "no"], ["/tmp/out.md", "no"]]
    a.ask(NOTES, {"do": "save", "text": '{"n":1}', "pages": pages})
    one = ours / "pages/Boats/One.md"
    ok("saved, with what was kept beside it", (ours / "records.json").read_text() == '{"n":1}' and [x.read_text() for x in (ours / "backups").iterdir()] == ['{"books":["caf\u00e9"]}'] and (theirs / "records.json").read_text() == '{"books":["caf\u00e9"]}')
    ok("each page is a file to read, and none outside", one.read_text() == "one" and stat.S_IMODE(one.stat().st_mode) == 0o444 and not (ours / "out.md").exists() and not pathlib.Path("/tmp/out.md").exists())
    (ours / "pages/mine.txt").write_text("mine")
    a.ask(NOTES, {"do": "save", "text": '{"n":2}', "pages": []})
    ok("one that's gone goes, with its folder, and nothing else", not one.parent.exists() and (ours / "pages/mine.txt").exists() and len(list((ours / "backups").iterdir())) == 1)
    c = dial(ours / "record.sock", '{"notes":[{"x":1}]}', False)
    m = a.news("notes")
    a.ask(NOTES, {"do": "took", "n": m["n"], "yes": True})
    ok("another host's changes are taken in, once they are", m["changes"] == [{"x": 1}] and c.makefile().readline() == "notes\n")
    a.ask(NOTES, {"do": "zip", "data": base64.b64encode(b"PK").decode()})
    moved = a.ask(NOTES, {"do": "aside"})["path"]
    ok("put aside, it's kept under another name", pathlib.Path(moved).read_text() == '{"n":2}' and not (ours / "records.json").exists() and (ours / "notebooks-backup.zip").read_bytes() == b"PK")
    (ours / "records.json").write_bytes(b"\xff\xfe")
    r = a.ask(NOTES, {"do": "open"})
    ok("what isn't text is said to be broken", r["broken"] and r["text"] == "" and r["ask"] == "", r)

    w = p.at / "started"
    app = p.at / "record-app"
    app.write_text(f'#!/bin/sh\nprintf "%s %s" "$BAUDE_RECORD_ASK" "$BAUDE_APP" > {w}.new; mv {w}.new {w}\n'); app.chmod(0o755)
    f = p.shell(**{**env, "BAUDE_APP": "baude"}, BAUDE_RECORD_APP=app)
    f.ask(NOTES, {"do": "show", "notebook": "Lamps", "host": "far", "other": "x"})
    ok("Baude hands over to the Record that runs", a.news("asked") == {"host": "far", "notebook": "Lamps"} and not w.exists())
    p.ends(a)
    f.ask(NOTES, {"do": "show", "chat": "c1"})
    ok("with none, it's started with what it's to show", soon(w.exists) and w.read_text() == '{"chat":"c1"} ', w.exists() and w.read_text())
    ok("in one's folder of the other's it isn't opened", "the other Record's" in p.shell(**{**env, "RECORD_BLOOD_DATA": theirs / "in"}).ask(NOTES, {"do": "open"}, wrong=True))

# ---- Sound

def tone(rate, s, hz, channels=1): return b"".join(struct.pack("<h", int(9000 * math.sin(2 * math.pi * hz * i / rate))) * channels for i in range(int(rate * s)))
def crossings(b):
    x = struct.unpack(f"<{len(b) // 2}h", b)
    return sum(1 for i in range(1, len(x)) if x[i - 1] < 0 <= x[i])

def sound(p):
    out = p.at / "pulse"
    out.mkdir()
    lib = p.at / "lib"
    lib.mkdir()
    subprocess.run(["clang", "-shared", "-fPIC", "-o", lib / "libpulse-simple.so.0", HERE / "pulse.c"], check=True)
    env = dict(LD_LIBRARY_PATH=lib, FAKE_PULSE=out, BAUDE_SOUND=1)
    a = p.shell(**env)
    played = lambda: (out / "played").read_bytes() if (out / "played").exists() else b""
    def fresh(): (out / "played").unlink(missing_ok=True); (out / "log").unlink(missing_ok=True)
    x, y = tone(24000, 0.2, 440), tone(24000, 0.2, 660)
    b64 = lambda b: base64.b64encode(b).decode()
    a.ask(PLAY, {"id": "v", "rate": 24000, "pcm": b64(x)})
    a.ask(PLAY, {"id": "v", "rate": 24000, "pcm": b64(y), "end": True})
    ok("pieces are heard whole and in their order, then it's over", a.news("played") == {"id": "v"} and played() == x + y and "out 24000 1" in (out / "log").read_text(), len(played()))
    ok("with nothing to play the way out is shut", soon(lambda: "closed" in (out / "log").read_text()))
    fresh()
    a.ask(PLAY, {"id": 7, "rate": 24000, "pcm": b64(tone(24000, 5, 440))})
    soon(lambda: len(played()) > 9600)
    a.ask(PLAY, {"id": 7, "stop": True})
    ok("stopped, it is at once", a.news("played", 1) == {"id": "7"} and soon(lambda: "closed" in (out / "log").read_text()) and len(played()) < 48000, len(played()))

    fresh()
    f = p.at / "two.wav"
    with wave.open(str(f), "wb") as w: w.setnchannels(2); w.setsampwidth(2); w.setframerate(16000); w.writeframes(tone(16000, 2, 400, 2))
    r = a.ask(PLAY, {"id": "f", "file": str(f)})
    s = a.news("playing")
    ok("a file's length is known, and where it is", r == {"length": 2.0} and s["length"] == 2.0 and s["on"] and s["at"] == 0, (r, s))
    ok("it goes on", soon(lambda: a.news("playing")["at"] > 0.2))
    a.ask(PLAY, {"id": "f", "pause": True})
    time.sleep(0.15)
    n = len(played())
    time.sleep(0.25)
    ok("held, nothing's heard", len(played()) == n)
    a.said.clear()
    a.ask(PLAY, {"id": "f", "at": 1.5})
    ok("from another place it's only the rest", a.news("playing")["at"] == 1.5 and a.news("played") == {"id": "f"} and abs(len(played()) - n - 0.5 * 64000) < 64000 * 0.1, len(played()) - n)
    fresh()
    a.ask(PLAY, {"id": "f", "sound": b64(f.read_bytes()), "speed": 2})
    t = time.time()
    a.news("played")
    took, all = time.time() - t, played()
    hz = crossings(b"".join(all[i:i + 2] for i in range(0, len(all), 4))) / (len(all) / 64000)
    ok("twice as fast takes half as long, at the same pitch", 0.8 < took < 1.5 and abs(len(all) / 64000 - 1) < 0.06 and abs(hz - 400) < 12, (took, len(all), hz))
    ok("what isn't sound is said not to be", a.ask(PLAY, {"id": "g", "sound": b64(b"words")}, wrong=True) != "" and a.ask(PLAY, {"id": "g", "file": "/no/such"}, wrong=True) != "")

    a.said.clear()
    a.ask(MIC, {"on": True, "rate": 16000})
    m = [a.news("sound") for _ in range(3)]
    ok("the microphone's sound comes 40 ms at a time", all_same(len(base64.b64decode(x["pcm"])) for x in m) == 1280 and m[0]["rate"] == 16000 and struct.unpack("<3h", base64.b64decode(m[1]["pcm"])[:6]) == (6400, 6410, 6420))
    a.ask(MIC, {"on": False})
    a.said.clear()
    time.sleep(0.2)
    ok("off, nothing more does", not a.said and soon(lambda: (out / "log").read_text().endswith("closed 16000 1\n")))
    (out / "refuses").touch()
    ok("a server that refuses is said to", a.ask(MIC, {"on": True, "rate": 16000}, wrong=True) != "")
    p.ends(a)
    fresh()
    b = p.shell(**{**env, "BAUDE_SOUND": ""} | {}) if False else p.shell(LD_LIBRARY_PATH=lib, FAKE_PULSE=out)
    b.ask(PLAY, {"id": "q", "rate": 24000, "pcm": b64(x), "end": True})
    b.news("played")
    b.ask(MIC, {"on": True, "rate": 16000})
    b.news("sound")
    ok("in a test no server's asked", not (out / "log").exists())
    p.ends(b)

def all_same(x): x = set(x); return x.pop() if len(x) == 1 else None

# ---- Speech

def speech(p):
    at = p.at / "speech"
    at.mkdir()
    own = p.at / "baude-speech"
    own.write_text(f'#!/bin/sh\nexec python3 -I {HERE.parent}/speech.py\n'); own.chmod(0o755)
    env = dict(BAUDE_SPEECH=own, BAUDE_SPEECH_AT=at)
    a = p.shell(**env)
    says = lambda **d: open(at / "says", "a").write(json.dumps(d) + "\n")
    got = lambda: [json.loads(x) for x in (at / "got").read_text().splitlines()] if (at / "got").exists() else []
    def next(what, s=5):
        end = time.time() + s
        while time.time() < end:
            d = a.news("speech", s)
            if d["what"] == what: return d
        raise AssertionError(f"no {what}")
    a.ask(SPEECH, {"do": "check", "input": ""})
    ok("what it needs is asked of it", next("checked")["text"] == "")
    a.ask(SPEECH, {"do": "dictate", "to": 3, "input": "streaming"})
    ok("the microphone's its own once its models are there", next("receiving")["on"] is True)
    says(say="turn the lamp on")
    ok("words come back to where they're meant", next("onset")["to"] == 3 and next("said") == {"to": 3, "what": "said", "text": "turn the lamp on"})
    a.ask(SPEECH, {"do": "stop"})
    next("done")
    heard = got()[-1]["sound"]
    ok("stopped after what was heard", got()[-1]["do"] == "stop" and heard > 16000 * 2 * 0.5 and heard % 1280 == 0, got()[-1])

    a.ask(SPEECH, {"do": "call", "to": 4, "input": "", "voice": "alba"})
    next("receiving")
    says(spoken=0.4)
    time.sleep(0.1)
    a.ask(SPEECH, {"do": "say", "turn": 0, "text": "one"})
    ok("in a call what's to be said is heard", next("speaking")["on"] is True)
    t = time.time()
    ok("and it's said when that's over", next("speaking")["on"] is False and 0.2 < time.time() - t < 0.9, time.time() - t)
    says(spoken=20)
    time.sleep(0.1)
    a.ask(SPEECH, {"do": "say", "turn": 0, "text": "long"})
    next("speaking")
    says(say="wait")
    t = time.time()
    ok("spoken over, it's quiet at once", next("speaking", 2)["on"] is False and time.time() - t < 1 and soon(lambda: any(x["do"] == "hush" and x["turn"] == 1 for x in got())))
    next("said")
    says(die="the model fell over")
    ok("why it ended is what it said last", next("gone")["text"] == "the model fell over")

    a.ask(SPEECH, {"do": "codex"})
    packets = [next("opus")["text"] for _ in range(8)]
    ok("a call of Codex's gives Opus, 20 ms at a time", all(0 < len(base64.b64decode(x)) < 1275 for x in packets))
    a.ask(SPEECH, {"do": "chime"})
    for x in loud(): a.ask(SPEECH, {"do": "opus", "data": x})
    ok("its voice is heard, and that it speaks", next("speaking")["on"] is True and next("speaking")["on"] is False)
    a.ask(SPEECH, {"do": "stop"})
    a.said.clear()
    time.sleep(0.2)
    ok("over, nothing more comes", not [x for x in a.said if '"opus"' in x[2]], a.said[:2])
    p.ends(a)
    b = p.shell()
    ok("with no baude-speech there that's said", "isn't there" in b.ask(SPEECH, {"do": "dictate", "to": 1}, wrong=True))
    p.ends(b)

def loud():
    "A low note as Opus, by the same library's own encoder."
    import ctypes
    o = ctypes.CDLL("libopus.so.0")
    o.opus_encoder_create.restype = ctypes.c_void_p
    bad = ctypes.c_int()
    e = ctypes.c_void_p(o.opus_encoder_create(48000, 1, 2048, ctypes.byref(bad)))
    pcm, out = tone(48000, 0.4, 220), ctypes.create_string_buffer(1275)
    return [base64.b64encode(out.raw[:o.opus_encode(e, pcm[i:i + 1920], 960, out, 1275)]).decode() for i in range(0, len(pcm), 1920)]

# ---- Updates

def update(p):
    served, asked = {}, []
    class Feed(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            asked.append((self.path, self.headers["User-Agent"]))
            x = served.get(self.path)
            self.send_response(302 if isinstance(x, str) else 200 if x is not None else 404)
            if isinstance(x, str): self.send_header("Location", x); x = b""
            self.send_header("Content-Length", str(len(x or b"")))
            self.end_headers()
            self.wfile.write(x or b"")
        def log_message(self, *_): pass
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Feed)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    web = f"http://127.0.0.1:{server.server_port}"

    def package(root, code, app="baude-blood", program=None):
        for x in ("bin", "share/baude-blood"): (root / x).mkdir(parents=True)
        if program: shutil.copy2(program, root / "bin/baude-blood")
        else: (root / "bin/baude-blood").write_text(f"#!/bin/sh\necho {code}\n"); (root / "bin/baude-blood").chmod(0o755)
        (root / "release.json").write_text(json.dumps({"app": app, "target": "x86_64-unknown-linux-gnu", "code": code, "release": f"1.{code}", "commit": "abc", "made": 5, "checkout": ""}))
        return root
    def packed(root):
        b = io.BytesIO()
        with tarfile.open(fileobj=b, mode="w:gz") as t: t.add(root, "baude-blood")
        return b.getvalue()
    home = package(p.at / "opt/baude-blood", 100, program=p.exe)
    (home / "bin/multiplex-blood").symlink_to("baude-blood")
    m = p.shell(home / "bin/multiplex-blood")
    ok("a link by another app's name is that app, and starts again as it", m.ask(RUN, {"argv": ["sh", "-c", "echo $BAUDE_PROGRAM"]})["out"].strip() == str(home / "bin/multiplex-blood"))
    p.ends(m)
    a = p.shell(home / "bin/baude-blood", BAUDE_APPS_DIR=p.at / "apps", BAUDE_IDLE_S=3)
    m = a.ask(UPDATE, {"do": "mine"})
    ok("it knows which it is", m["given"] and (m["code"], m["name"], m["release"], m["bundled"], m["app"], m["target"], m["idle"], m["made"]) == (100, "1.100", True, True, "baude-blood", "x86_64-unknown-linux-gnu", 3000, 5) and "went" not in m, m)
    served["/apps.json"] = b'{"apps":[]}'
    served["/moved"] = "/apps.json"
    served["/away"] = "http://example.invalid/apps.json"
    ok("a feed is read, also where it's sent on to", a.ask(UPDATE, {"do": "feed", "url": web + "/moved"}) == {"text": '{"apps":[]}'} and asked == [("/moved", "baude-app"), ("/apps.json", "baude-app")], asked)
    ok("not off to anywhere without https", "302" in a.ask(UPDATE, {"do": "feed", "url": web + "/away"}, wrong=True))
    ok("nor from there", all(a.ask(UPDATE, {"do": "feed", "url": x}, wrong=True) == "not an address" for x in ("http://example.invalid/", "file:///etc/hostname", "http://localhost:1@example.invalid/", "http://127.0.0.1.example.invalid/")))
    ok("a feed that isn't there says so", a.ask(UPDATE, {"do": "feed", "url": web + "/no"}, wrong=True) == "127.0.0.1: 404")
    new = packed(package(p.at / "new", 101))
    served["/new.zip"], sum = new, hashlib.sha256(new).hexdigest()
    ok("one larger than was said isn't taken", "larger" in a.ask(UPDATE, {"do": "get", "url": web + "/new.zip", "code": 101, "size": len(new) - 1}, wrong=True) and not list((p.at / "apps").rglob("*.zip")))
    get = lambda code=101: a.ask(UPDATE, {"do": "get", "url": web + "/new.zip", "code": code, "size": len(new)})
    ok("it's fetched, and its sum told", get() == {"size": len(new), "sha256": sum})
    ok("one that isn't what was signed isn't opened", a.ask(UPDATE, {"do": "unpack", "code": 101, "sha256": "0" * 64}, wrong=True) == "unreadable")
    get(102)
    ok("nor another's, or another version", a.ask(UPDATE, {"do": "unpack", "code": 102, "sha256": sum}, wrong=True) == "other app" and [x.name for x in (p.at / "apps/baude-blood").iterdir()] == [])
    ok("nothing's put in place that isn't there", "whole" in a.ask(UPDATE, {"do": "place", "code": 101, "to": "x"}, wrong=True))
    get()
    a.ask(UPDATE, {"do": "unpack", "code": 101, "sha256": sum})
    was = a.ask(UPDATE, {"do": "stamp"})["stamp"]
    a.ask(UPDATE, {"do": "place", "code": 101, "to": "1.101"})
    ok("the new one's in its place, and the old one kept", json.loads((home / "release.json").read_text())["code"] == 101 and json.loads(next((p.at / "apps/baude-blood/before").glob("*/release.json")).read_text())["code"] == 100)
    ok("the program there is another now", a.ask(UPDATE, {"do": "stamp"})["stamp"] not in ("", was))
    went = json.loads((p.at / "apps/baude-blood/pending.json").read_text())
    ok("the next start is told what it was for", went["code"] == 101 and went["to"] == "1.101")
    p.ends(a)
    # poured in among a person's own files
    local = package(p.at / "home/.local", 100, program=p.exe)
    (local / "share/other").mkdir()
    b = p.shell(local / "bin/baude-blood", BAUDE_APPS_DIR=p.at / "apps")
    m = b.ask(UPDATE, {"do": "mine"})
    ok("among others' files it's no package, and is never swapped", not m["bundled"] and m["went"]["code"] == 101 and "package" in b.ask(UPDATE, {"do": "place", "code": 101, "to": ""}, wrong=True), m)
    p.ends(b)
    server.shutdown()

def fell(p):
    a = p.shell(BAUDE_KEEP_SAID="1")
    a.ask(RUN, {"argv": ["true"]})
    own = pathlib.Path(p.env()["BAUDE_BLOOD_HOME"])
    a.p.send_signal(signal.SIGSEGV)
    ok("one that fell ends by what felled it", a.p.wait(20) in (-signal.SIGSEGV, 1), a.p.returncode)
    first, *frames = (own / "fault.txt").read_text().splitlines()
    ok("and it's kept what that was, when, and where", first.split()[0] == "11" and abs(int(first.split()[1]) - time.time()) < 30 and len(frames) > 2, (first, frames))
    b = p.shell()
    b.ask(RUN, {"argv": ["true"]})
    ok("what it said is there for the next one", "ended " in (own / "said-before.txt").read_text() and (own / "said.txt").exists())
    p.ends(b)

# ---- The clipboard, with another program on a screen nobody sees

def x_screen(p):
    r, w = os.pipe()
    x = subprocess.Popen(["Xvfb", "-displayfd", str(w), "-screen", "0", "640x480x24", "-nolisten", "tcp"], pass_fds=[w], stderr=subprocess.DEVNULL)
    os.close(w)
    return x, {"DISPLAY": ":" + os.fdopen(r).readline().strip()}
def wayland(p):
    """KDE's compositor drawing to nowhere, with a folder and settings of its own: nothing of the person's session is asked or told."""
    at = p.at / "wl"
    at.mkdir(mode=0o700)
    env = {"HOME": str(p.at / "home"), "PATH": "/usr/bin:/bin", "XDG_RUNTIME_DIR": str(at), "DBUS_SESSION_BUS_ADDRESS": f"unix:path={p.at}/none", "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={p.at}/none", "LC_ALL": "C.UTF-8", "KWIN_WAYLAND_NO_PERMISSION_CHECKS": "1", **({} if os.environ.get("BAUDE_GPU") else {"KWIN_COMPOSE": "Q"})}   # (BAUDE_GPU: on the machine's own, which draws to nowhere all the same)
    x = subprocess.Popen(["kwin_wayland", "--virtual", "--width", "1400", "--height", "900", "--socket", "bb", "--no-lockscreen", "--no-global-shortcuts", "--no-kactivities"], env=env, stdout=subprocess.DEVNULL, stderr=open(p.at / "kwin.log", "wb"))
    if not soon((at / "bb").exists, 10): x.kill(); raise AssertionError("no compositor: " + (p.at / "kwin.log").read_text()[-300:])
    return x, {"WAYLAND_DISPLAY": "bb", "XDG_RUNTIME_DIR": str(at)}
def clip_wayland(p): clip(p, wayland)
def clip(p, begins=x_screen):
    x, screen = begins(p)
    def theirs(kind, give=None):
        c = ["xclip", "-selection", "clipboard", "-t", kind, "-o" if give is None else "-i"] if "DISPLAY" in screen else ["wl-paste", "-n", "-t", kind] if give is None else ["wl-copy", "-t", kind]
        env = {"PATH": "/usr/bin:/bin", "HOME": str(p.at / "home"), **screen}
        if give is None: return subprocess.run(c, env=env, capture_output=True, timeout=8).stdout
        subprocess.run(c, env=env, input=give, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=8)
    try:
        a = p.shell(BAUDE_QUIET="", **screen)
        a.ask(COPY, "two  words")
        ok("words copied are there for another program", theirs("UTF8_STRING") == b"two  words" and theirs("text/plain;charset=utf-8") == b"two  words")
        ok("and for itself", a.ask(PASTE, "-") == {"text": "two  words", "files": []})
        # (noise, so it's large however well it's packed: more than goes at once)
        side = 1100
        import random, zlib
        big = png(1, 1, (1, 2, 3, 255))
        def part(k, d): return struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
        noise = random.Random(4).randbytes(side * side * 3)
        big = b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(b"".join(b"\0" + noise[i * side * 3:(i + 1) * side * 3] for i in range(side)), 1)) + part(b"IEND", b"")
        (p.at / "a b\u00e9.png").write_bytes(big)
        a.ask(CLIP, {"png": str(p.at / "a b\u00e9.png"), "text": "a picture", "html": "<b>a picture</b>"})
        ok("a picture of 3 MB is, whole, with its words and HTML beside it", theirs("image/png") == big and theirs("UTF8_STRING") == b"a picture" and theirs("text/html") == b"<b>a picture</b>", len(big))
        a.ask(CLIP, {"files": [str(p.at / "a b\u00e9.png")]})
        uri = "file://" + str(p.at).replace("~", "%7E") + "/a%20b%C3%A9.png"
        ok("a file is, as a file manager takes it", theirs("text/uri-list").decode() == uri + "\r\n" and theirs("x-special/gnome-copied-files").decode() == "copy\n" + uri, theirs("text/uri-list"))
        ok("and comes back as its path", a.ask(PASTE, "-")["files"] == [str(p.at / "a b\u00e9.png")])
        theirs("text/uri-list", (uri + "\r\n").encode())
        got = a.ask(PASTE, "-")
        ok("another program's file does too", got["files"] == [str(p.at / "a b\u00e9.png")], got)
        theirs("image/png", big)
        got = a.ask(PASTE, "-")
        ok("another program's picture is taken, one too large to be sent made smaller", got["media"] == "image/jpeg" and base64.b64decode(got["picture"])[:3] == b"\xff\xd8\xff" and (got["w"], got["h"]) == (side, side), {k: str(v)[:40] for k, v in got.items()})
        theirs("text/html", "<i>Zo\u00eb</i>".encode())
        ok("HTML is", a.ask(PASTE, "-").get("html") == "<i>Zo\u00eb</i>")
        p.ends(a)
    finally: x.terminate(); x.wait()

# ---- Pictures from the web (none is asked for here), and the notes saved beside the app

def web(p):
    a = p.shell(BAUDE_QUIET="")
    for u in ("ftp://a.example/x.png", "https://127.0.0.1/x.png", "http://127.1/x", "http://2130706433/x", "http://0x7f.0.0.1/x", "https://[::1]/x", "https://[::ffff:10.0.0.1]/x", "https://192.168.1.4/x", "https://169.254.169.254/x",
              "https://a@b.example/x", "https://printer/x.png", "https://nas.local/x", "https://NAS.Local./x", "https://x.home.arpa/", "http://localhost/x", "http:///x"):
        ok(f"not asked: {u}", a.ask(READ, {"url": u}, wrong=True) == "not an address on the web")
    r = a.ask(READ, {"url": "http://localhost.localdomain:9/x.png"}, wrong=True)
    ok("nor what a name leads home to", r == "not an address on the web", r)
    p.ends(a)
    (p.at / "web").mkdir()
    (p.at / "web/hen.png").write_bytes(b"hen")
    b = p.shell(BAUDE_TEST_WEB=str(p.at / "web"))
    ok("a test's are its own files", b.ask(READ, {"url": "https://a.example/pics/hen.png?w=3"}) == {"data": "aGVu", "size": 3} and b.ask(READ, {"url": "https://a.example/cock.png"}, wrong=True) == "nothing's fetched in a test")
    p.ends(b)

def saved(p):
    a = p.shell()
    ok("a test's app looks at no notes of the person's", a.ask(SAVED, {"on": True}) == {"notes": []} and not (p.at / "home/.local").exists())
    p.ends(a)
    at = p.at / "data/baude/feedback"
    a = p.shell(XDG_DATA_HOME=str(p.at / "data"))
    ok("none yet", a.ask(SAVED, {"on": True}) == {"notes": []})
    ok("its folder's made", soon(at.is_dir))
    time.sleep(0.2)
    for name in ("20261201-100000", "20261202-100000"):
        (at / name).mkdir()
        (at / name / "feedback.md").write_text(f"# {name}\n\nTh\u00e9 chime")
    for n in (10, 2): (at / "20261201-100000" / f"capture-{n}.png").write_bytes(b"x")
    a.news("saved")
    time.sleep(0.3)
    (at / "20261201-100000/resolution.md").write_text("Quieter.")
    (at / "20261201-100000/issue.json").write_text('{"number": 11}')
    a.news("saved")
    got = a.ask(SAVED, {"on": True})["notes"]
    ok("they're followed, the newest first", [pathlib.Path(n["folder"]).name for n in got] == ["20261202-100000", "20261201-100000"], got)
    n = got[1]
    ok("each with its pictures in order, its issue and what came of it", [pathlib.Path(c).name for c in n["captures"]] == ["capture-2.png", "capture-10.png"] and n["issue"] == {"number": 11} and n["resolution"] == "Quieter." and abs(n["resolved"] - time.time()) < 20 and "Th\u00e9" in n["text"], n)
    a.ask(SAVED, {"on": False})
    time.sleep(0.2); a.said.clear()
    shutil.rmtree(at / "20261202-100000"); time.sleep(0.4)
    ok("and not any more once nobody looks", not a.said, a.said)
    p.ends(a)

PARTS = {"clip": clip, "clip_wayland": clip_wayland, "web": web, "saved": saved, "fell": fell, "links": links, "notes": notes, "sound": sound, "speech": speech, "update": update}
def main():
    names = sys.argv[1:] or list(PARTS)
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="bb-parts-"))
    p, bad = None, 0
    try:
        exe = built(tmp)
        for n in names:
            p = Place(tmp, exe, n)
            try: PARTS[n](p)
            except (AssertionError, OSError, subprocess.TimeoutExpired, KeyError, StopIteration) as e: bad += 1; print(f"WRONG {n}: {type(e).__name__} {e}")
            finally: p.end()
        print(f"{done} ok" + (f", {bad} parts not" if bad else ""))
    finally: shutil.rmtree(tmp, ignore_errors=True)
    return 1 if bad else 0

if __name__ == "__main__": sys.exit(main())
