#!/usr/bin/env python3
"""Emission, never seen, on pages from a server of this file's own at 127.0.0.1: the one a host starts for Claude's browser tools (out/emission), and a
person's own, which is desktop/baude with BAUDE_APP=emission.

    python3 -I test/emission.py [agent|person|quick|lists|signs|exits|away|before]…      all without a word; the person's leaves pictures in .tmp/shots/emission-*.png

It has a home, sockets and stores of its own under /tmp, may open nothing of the person's (rig.sandbox), is never seen, and is ended also when this fails.
"""
import base64, concurrent.futures, contextlib, hashlib, http.server, json, os, pathlib, re, shutil, signal, socket, sqlite3, ssl, struct, subprocess, sys, tempfile, threading, time, traceback, uuid
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import day, rig
AGENT = (HERE.parent / "out" / ("emission-blood-agent" if sys.platform == "linux" else "emission")).resolve()

HARBOUR = """<!doctype html><title>Harbour</title><body style="margin:0;height:3200px;font:16px sans-serif">
<button id=b style="position:absolute;left:40px;top:40px;width:120px;height:40px" onclick="document.getElementById('o').textContent = 'lit ' + event.isTrusted">Light the lamp</button>
<p id=o style="position:absolute;left:200px;top:40px">dark</p>
<input id=f aria-label="Keeper" style="position:absolute;left:40px;top:120px" onkeydown="if (event.key === 'Enter') document.title = 'Keeper ' + this.value">
<a href="/lamps" style="position:absolute;left:40px;top:180px">All the lamps</a>
<button style="position:absolute;left:40px;top:220px" onclick="this.textContent = confirm('Put it out?') ? 'out' : 'kept'">Put out</button>
<iframe title=Tides src="/tides" style="position:absolute;left:40px;top:300px;width:300px;height:100px"></iframe>
<div style="position:absolute;top:3000px">The far end</div><script>console.log('harbour is open')</script>"""
ASKS = """<!doctype html><title>Asks</title><p id=o>none</p>
<script>const say = x => document.getElementById('o').textContent = document.title = String(x)</script>"""
PDF = [b""]          # (one the app saved itself)
BEATS = []           # (when a page that's open asked for something: each does, twice a second)
PAGES = {"/asks": ASKS, "/beats": "<!doctype html><title>Beats</title><script>setInterval(() => fetch('/beat?' + Math.random()), 500)</script>", "/far": "<!doctype html><title>Far shore</title><p>nothing but sand</p>", "/start": "<!doctype html><title>Start</title><p>a new tab</p>", "/harbour": HARBOUR, "/lamps": "<!doctype html><title>Lamps</title><h1>Four lamps</h1>", "/files": "<!doctype html><title>Files</title><input id=f type=file style='position:absolute;left:0;top:0;width:900px;height:900px;background:#ccc'>", "/": "<!doctype html><title>The site</title><p>its first page</p>", "/keys": "<!doctype html><title>Lamp room</title><p>the keys hang here</p>", "/login": "<!doctype html><title>Log in</title><form action=/far><input name=who><input name=word type=password><button>Go</button></form>", "/tides": "<!doctype html><button onclick=\"this.textContent='high'\">Low tide</button>"}


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/keys" and self.headers.get("authorization") != "Basic " + base64.b64encode(b"otter:lamp oil").decode():
            self.send_response(401)
            self.send_header("www-authenticate", 'Basic realm="Lamp room"')
            self.end_headers()
            return
        if self.path.startswith("/beat?"):
            BEATS.append(time.time())
        if self.path == "/slow":
            self.send_response(200)
            self.send_header("content-type", "text/html; charset=utf-8")
            self.end_headers()
            with contextlib.suppress(OSError):
                self.wfile.write(b"<!doctype html><title>Slow boat</title><p>coming" + b" " * 2000)
                self.wfile.flush()
                time.sleep(20)
            return
        if self.path == "/book.pdf":
            self.send_response(200)
            self.send_header("content-type", "application/pdf")
            self.end_headers()
            self.wfile.write(PDF[0])
            return
        if self.path == "/kept":          # (a site shown inside another's page: what cookie it got, and one to keep)
            self.send_response(200)
            self.send_header("content-type", "text/html; charset=utf-8")
            self.send_header("set-cookie", "berth=nine; Path=/; Max-Age=9999")
            self.end_headers()
            self.wfile.write(f"<!doctype html><p>berth</p><script>parent.postMessage({json.dumps(self.headers.get('cookie') or 'none')}, '*')</script>".encode())
            return
        if self.path == "/nest":
            self.send_response(200)
            self.send_header("content-type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(f"<!doctype html><title>Nest</title><script>onmessage = e => window.got = e.data</script><iframe src='http://localhost:{self.server.server_port}/kept'></iframe>".encode())
            return
        if self.path == "/broke":
            self.send_response(500)
            self.send_header("content-type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(b"<!doctype html><title>Broken lamp</title><p>it went out")
            return
        if self.path == "/ropes.bin":          # (long in coming)
            self.send_response(200)
            self.send_header("content-disposition", 'attachment; filename="ropes.bin"')
            self.send_header("content-length", str(40 * 50000))
            self.end_headers()
            with contextlib.suppress(OSError):
                for _ in range(40):
                    self.wfile.write(b"r" * 50000)
                    self.wfile.flush()
                    time.sleep(0.15)
            return
        if self.path == "/log.txt":
            self.send_response(200)
            self.send_header("content-disposition", 'attachment; filename="log.txt"')
            self.end_headers()
            self.wfile.write(b"calm all night")
            return
        body = PAGES.get(self.path)
        self.send_response(200 if body else 404)
        self.send_header("content-type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write((body or "none").encode())

    def log_message(self, *_):
        pass


class Browser:
    def __init__(self, app, root, bot="chats", **more):
        self.root = root
        env = {"HOME": str(root / "home"), "XDG_DATA_HOME": str(root / "data"), "BAUDE_RUNTIME_DIR": str(root / "run"), "BAUDE_QUIET": "1", "BAUDE_SAVE": str(root / "saved"), "TMPDIR": "/tmp", "PATH": "/usr/bin:/bin", **more}
        if sys.platform == "linux" and "BAUDE_CHROMIUM" in os.environ:
            env.setdefault("BAUDE_CHROMIUM", os.environ["BAUDE_CHROMIUM"])
        for d in ("home", "data", "run", "saved"):
            (root / d).mkdir(exist_ok=True)
        rig.sandbox(root)
        self.log = open(root / "log", "wb")
        # (WebKit asks the system's name service even for 127.0.0.1; addresses of other computers stay refused)
        self.p = subprocess.Popen(rig.boxed(root, [app, "--agent", "--bot", bot, "--name", bot.title()], "dial.sb"), env=env, cwd=root, stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log, start_new_session=True)
        # What the host works out for itself: the profile's id, and the socket from where its data is.
        pid = uuid.uuid5(uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11"), "bot:" + bot)
        self.at = root / "run/emission-blood" / (hashlib.sha1(f"{root}/data/baude/emission-blood\0{pid}".encode()).hexdigest()[:20] + ".sock")
        end = time.time() + 60
        while not self.at.exists():
            assert self.p.poll() is None and time.time() < end, "it didn't start: " + (root / "log").read_text(errors="replace")[-600:]
            time.sleep(0.05)

    def dial(self):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(60)
        s.connect(str(self.at))
        return s

    def ask(self, op, **k):
        with contextlib.closing(self.dial()) as s:
            s.sendall(json.dumps({"op": op, **k}).encode() + b"\n")
            line = s.makefile("rb").readline()
        assert line, f"no answer to {op}"
        return json.loads(line)

    def ok(self, op, **k):
        r = self.ask(op, **k)
        assert "error" not in r, f"{op} {k}: {r['error']}"
        return r

    def end(self):
        if self.p.poll() is None:
            os.killpg(self.p.pid, signal.SIGTERM)
            with contextlib.suppress(subprocess.TimeoutExpired):
                self.p.wait(5)
        with contextlib.suppress(ProcessLookupError):
            os.killpg(self.p.pid, signal.SIGKILL)
        self.p.wait()


def ref_of(text, name):
    line = next((l for l in text.splitlines() if name in l and "ref_" in l), None)
    assert line, f"{name!r} isn't in the page as read:\n{text}"
    at = line.index("ref_")
    return line[at:].split()[0].strip("[](),:\"")


def checks(b, site):
    """What Claude does with a page, in the order it does it; what each has to show for it."""
    r = b.ok("navigate", url=site + "/harbour")
    assert r["title"] == "Harbour" and not r["loading"], b.ok("get_text")["text"]
    yield "opens a page"
    shot = b.ok("screenshot")
    pic = base64.b64decode(shot["image"])
    assert pic[:2] == b"\xff\xd8" and max(shot["width"], shot["height"]) <= 768, (shot["width"], shot["height"])
    (HERE.parent / ".tmp/shots").mkdir(parents=True, exist_ok=True)
    (HERE.parent / ".tmp/shots/emission.jpg").write_bytes(pic)
    yield "sees it"
    page = b.ok("read_page")["page"]
    lit = b.ok("click", ref=ref_of(page, "Light the lamp"))
    assert "lit true" in b.ok("get_text")["text"], "a press isn't the page's own"
    assert "lit" in lit.get("changed", ""), lit
    yield "reads it, and presses a button by its ref"
    k = shot["width"] / b.ok("javascript", code="return innerWidth")["result"]
    b.ok("click", x=60 * k, y=130 * k)
    b.ok("type", text="Otter é", anywhere=True)
    b.ok("key", keys="Enter")
    assert b.ok("tabs")["tabs"][0]["title"] == "Keeper Otter é", b.ok("tabs")
    yield "types where it pressed, and Enter's the page's"
    asked = b.ok("click", ref=ref_of(page, "Put out"))
    p = (asked.get("prompts") or b.ok("prompts")["prompts"])[0]
    b.ok("answer_prompt", id=p["id"], accept=True)
    assert "out" in b.ok("find", query="out")["found"].__repr__()
    yield "is asked by the page, and answers"
    inside = b.ok("read_page", frame=ref_of(page, "Tides"))["page"]
    b.ok("click", ref=ref_of(inside, "Low tide"))
    assert "high" in b.ok("read_page", frame=ref_of(page, "Tides"))["page"]
    yield "works in a frame"
    assert b.ok("scroll", dy=800)["scrolled"]["y"] > 700
    assert any("harbour is open" in c["text"] for c in b.ok("console")["console"])
    assert b.ok("javascript", text="const a = [1, 2]\na.length")["result"] == 2
    assert "error" in b.ask("javascript", text="throw new Error('no oil')")
    yield "scrolls, reads the console and runs script"
    b.ok("new_tab", url=site + "/lamps")
    tabs = b.ok("tabs")["tabs"]
    assert [t["title"] for t in tabs][1:] == ["Lamps"], tabs
    assert b.ok("save_pdf")["path"].endswith("Lamps.pdf") and (b.root / "saved/Lamps.pdf").read_bytes()[:4] == b"%PDF"
    b.ok("close_tab", tab=tabs[1]["tab"])
    yield "has tabs, and saves a PDF"
    # (a page let go of runs no more; one that's kept somewhere would go on asking)
    for _ in range(3):
        b.ok("new_tab", url=site + "/beats")
    began = time.time()
    while len(BEATS) < 9 and time.time() < began + 30:
        time.sleep(0.1)
    assert len(BEATS) >= 9, f"its pages asked {len(BEATS)} times"
    for t in b.ok("tabs")["tabs"][1:]:
        b.ok("close_tab", tab=t["tab"])
    time.sleep(2)
    was = len(BEATS)
    time.sleep(4)
    assert len(BEATS) == was and len(b.ok("tabs")["tabs"]) == 1, f"a closed tab's page still runs: asked {len(BEATS) - was} times in 4 s"
    yield "lets a closed tab's page go"
    s = b.dial()
    f = s.makefile("rb")
    s.sendall(json.dumps({"op": "watch", "max_w": 600, "max_h": 400}).encode() + b"\n")
    seen, end = {}, time.time() + 30
    while not {"state", "frame"} <= seen.keys() and time.time() < end:
        d = json.loads(f.readline())
        seen.update({k: d for k in ("state", "frame") if k in d})
        if "frame" in d:
            s.sendall(json.dumps({"ack": d["frame"]}).encode() + b"\n")
    assert seen["frame"]["w"] <= 600 and base64.b64decode(seen["frame"]["jpeg"])[:2] == b"\xff\xd8" and seen["state"]["state"]["tabs"], seen.keys()
    s.close()
    yield "is watched, as Baude's panel does"
    # (a page that's long in coming holds nobody else up)
    coming = threading.Thread(target=lambda: b.ask("new_tab", url=site + "/slow"))
    coming.start()
    time.sleep(0.7)
    began = time.time()
    tabs = b.ok("tabs")["tabs"]
    assert len(tabs) == 2 and tabs[1]["loading"], tabs
    b.ok("select_tab", tab=tabs[0]["tab"])
    b.ok("scroll", tab=tabs[0]["tab"], dy=100)
    assert time.time() - began < 3 and coming.is_alive(), f"it waited {time.time() - began:.1f} s for a page still loading"
    b.ok("close_tab", tab=tabs[1]["tab"])
    coming.join(60)
    yield "picks another tab while one's still loading"
    # (input still waiting its turn isn't done once whoever asked has hung up; what's asked after it is)
    b.ok("navigate", url=site + "/harbour")
    b.ok("click", ref=ref_of(b.ok("read_page")["page"], "Keeper"))
    slow = threading.Thread(target=lambda: b.ok("type", text="a" * 60, anywhere=True))
    slow.start()
    time.sleep(0.2)
    with contextlib.closing(b.dial()) as s:
        s.sendall(json.dumps({"op": "type", "text": "NEVER", "anywhere": True}).encode() + b"\n")
        time.sleep(0.1)
    b.ok("type", text="z", anywhere=True)
    slow.join(30)
    keeper = "return document.getElementById('f').value"
    assert b.ok("javascript", code=keeper)["result"] == "a" * 60 + "z", b.ok("javascript", code=keeper)
    yield "does what's asked once, in turn, and not what nobody waits for"
    b.ok("key", keys="cmd+a")
    assert b.ok("copy", cut=True)["text"] == "a" * 60 + "z" and b.ok("javascript", code=keeper)["result"] == "", b.ok("javascript", code=keeper)
    b.ok("paste", text="Moor")
    b.ok("type", text="hen", anywhere=True)
    assert b.ok("javascript", code=keeper)["result"] == "Moorhen"
    b.ok("key", keys="cmd+z")
    was = b.ok("javascript", code=keeper)["result"]
    b.ok("key", keys="shift+cmd+z")
    assert was != "Moorhen" and b.ok("javascript", code=keeper)["result"] == "Moorhen", (was, b.ok("javascript", code=keeper))
    yield "picks all, cuts, pastes, undoes and does again"
    b.ask("navigate", url="http://127.0.0.1:1/")
    assert "Couldn't" in b.ok("tabs")["tabs"][0]["title"], b.ok("tabs")
    yield "says a page couldn't be opened"
    b.ask("quit")
    b.p.wait(15)
    assert not b.at.exists()
    yield "goes when it's told to"


def web(do, n, **k):
    return "call Web " + json.dumps({"do": do, "id": n, **k})


def script(n, code, said):
    """Run in page `n`, whose answer has `said` in it."""
    return [web("eval", n, code=code, world="page"), "answered " + said]


def pick(button, letter):
    """What a menu has under that letter: the driver finds no row by its name."""
    return ["press " + button, "rest 300", "type " + letter]


def shot(name):
    path = HERE.parent / f".tmp/shots/emission-{name}.png"
    path.unlink(missing_ok=True)
    return ["rest 500", "call Shot " + json.dumps({"path": str(path)}), "answered " + path.name]


def pixels(name):
    """A picture of `shot`'s: (x, y) in points to its red, green and blue; its width and height in points."""
    at = HERE.parent / f".tmp/shots/emission-{name}.png"
    subprocess.run(["/usr/bin/sips", "-s", "format", "bmp", str(at), "--out", str(at.with_suffix(".bmp"))], check=True, capture_output=True)
    d = at.with_suffix(".bmp").read_bytes()
    at.with_suffix(".bmp").unlink()
    start, wide, tall, bits = struct.unpack("<I", d[10:14])[0], *struct.unpack("<ii", d[18:26]), struct.unpack("<H", d[28:30])[0]
    step = bits // 8
    line = (wide * step + 3) // 4 * 4

    def get(x, y):
        row = int(y * 2) if tall < 0 else tall - 1 - int(y * 2)
        i = start + row * line + int(x * 2) * step
        return d[i + 2], d[i + 1], d[i]
    return get, wide / 2, abs(tall) / 2


def framed(name, dark):
    """Its window's in Baude's frame: the header and the ground in the colours Baude's stylesheet has for them (look/tokens.blood), the page inside them,
    behind a line."""
    text = (HERE.parent / "look/tokens.blood").read_text()
    # (baude.frame round it all, baude.inside for the page, and libadwaita's borders over that for its line)
    frame, paper = ([tuple(int(n) for n in m) for m in re.findall(rf"^\s+{c}: ui\.Color\.srgb\((\d+), (\d+), (\d+), 1\.0\)", text, re.M)][dark] for c in ("frame", "view_bg_color"))
    *ink, a = [tuple(float(n) for n in m) for m in re.findall(r"^\s+borders: ui\.Color\.srgb\((\d+), (\d+), (\d+), ([\d.]+)\)", text, re.M)][dark]
    edge = tuple(p + (i - p) * a for p, i in zip(paper, ink))
    get, w, h = pixels(name)
    near = lambda a, b: all(abs(x - y) <= 3 for x, y in zip(a, b))
    assert near(get(8, 8), frame) and near(get(w - 8, 8), frame), f"{name}: its header is {get(8, 8)}, Baude's {frame}"
    for x, y in ((2, h / 2), (w - 2, h / 2), (w / 2, h - 2)):
        assert near(get(x, y), frame), f"{name}: at {x},{y} it's {get(x, y)}, Baude's frame {frame}"
    across = [get(x / 2, h / 2) for x in range(4, 40)]
    line = next((i for i, c in enumerate(across) if not near(c, frame)), None)
    assert line is not None and 4 <= line / 2 + 2 <= 10 and near(across[line], edge), f"{name}: no line of {edge} about the page: {across}"


def app(root, site, **more):
    """A person's own Emission with a folder, downloads and clipboard of this check's: `run(what, lines)` works it once, from its start to its end."""
    (HERE.parent / ".tmp/shots").mkdir(parents=True, exist_ok=True)
    for d in ("home", "own", "saved", "run", "data"):
        (root / d).mkdir()
    (root / "logbook.txt").write_text("calm")
    rig.sandbox(root)

    def run(what, lines, look="dark", s=150, ids=()):
        """`ids`: the rules all of which it shows."""
        ok = False
        try:
            out = ran(what, lines, look, s)
            ok = True
            return out
        finally:
            day.record([{"check": "emission: " + what, "ids": list(ids), "way": "app", "result": "passed" if ok else "failed", "why": ""}])

    def ran(what, lines, look, s):
        env = {"HOME": str(root / "home"), "BAUDE_APP": "emission", "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(root / "own"), "BAUDE_SAVE": str(root / "saved"), "BAUDE_PICK": str(root / "logbook.txt"), "BAUDE_NEW_TAB": site + "/start", "BAUDE_WIRE_LOG": str(root / "wire"),
               "BAUDE_LOOK": look, "BAUDE_DRIVE": "\n".join(["patience 15000", *lines]), "BAUDE_RUNTIME_DIR": str(root / "run"), "XDG_DATA_HOME": str(root / "data"), "TMPDIR": "/tmp", "PATH": "/usr/bin:/bin", **more}
        p = subprocess.Popen(rig.boxed(root, [HERE.parent / "desktop/baude"], "dial.sb"), env=env, cwd=root, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            out = p.communicate(timeout=s)[0].decode(errors="replace")
        except subprocess.TimeoutExpired:
            out = f"FAILED: still running after {s} s"
        finally:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(p.pid, signal.SIGKILL)
            p.wait()
        assert "FAILED" not in out and not p.returncode, f"{what}:\n{out[-3000:]}"
        print("passed   ", what, flush=True)
        return out

    return run


def person(root, site):
    """Worked as they would."""
    top = HERE.parent
    assert len({(top / x).read_bytes() for x in ("desktop/icon.png", "apps/emission/icon.png", "apps/multiplex/icon.png")}) == 3, "Emission has another app's logo"
    assert len({(top / f"desktop/logos/{x}.svg").read_bytes() for x in ("baude", "emission", "multiplex", "record")}) == 4, "Emission has another app's logo"
    run = app(root, site)
    at = site.split("://")[1]
    go = lambda path: ["key cmd+l", "rest 200", "type " + at + path, "rest 200", "key enter"]
    run("a page's opened, typed for, gone back from, and found in", [
        "show " + at + "/start", *script(101, "return document.title", "Start"),
        *go("/harbour"), "rest 1500", *script(101, "return document.title", "Harbour"), "show " + at + "/harbour",
        *go("/lamps"), "rest 1500", *script(101, "return document.title", "Lamps"),
        "press Back", "rest 1500", *script(101, "return document.title", "Harbour"),
        "press Forward", "rest 1500", *script(101, "return document.title", "Lamps"),
        "key cmd+f", "rest 300", "type zebra", "key enter", "show No matches", "key cmd+a", "type lamps", "key enter", "lack No matches", *shot("find-dark"), "key esc", "lack No matches",
        "key cmd+l", "rest 200", "type two lamps", "key enter", "show a test opens nothing on the internet", "show duckduckgo.com/?q=two+lamps", *go("/lamps"), "rest 1000", "show " + at + "/lamps",
        *go("/broke"), "rest 1000", *script(101, "return document.title", "Broken lamp"), *go("/lamps"), "rest 1000", *script(101, "return document.title", "Lamps"),
        *script(101, "document.title = 'Dark'; return document.title", "Dark"), "key cmd+r", "rest 1000", *script(101, "return document.title", "Lamps")], ids=("6-260",))
    run("where it's been is offered, and picked with the arrows", [
        "show " + at, "key cmd+l", "rest 200", "type harb", "show Harbour", *shot("offers-dark"), "key down", "key enter", "rest 1500", *script(101, "return document.title", "Harbour"), "gone Harbour",
        # (the best match is finished in the box, picked, so what's typed next goes over it)
        *go("/lamps"), "rest 1200", "key cmd+l", "rest 200", "type " + at[:7], "rest 300", "key enter", "rest 1200", "show " + at, *script(101, "return location.pathname", "/"),
        "key cmd+l", "rest 200", "type " + at + "/har", "rest 300", "key enter", "rest 1500", *script(101, "return document.title", "Harbour")], ids=("5-87",))
    run("a site shown inside another keeps its sign-in, until tracking's prevented", [
        "show " + at, *go("/nest"), "rest 1500", *script(101, "return location.pathname + window.got", "/nestnone"),
        # (WebKit keeps one for a site that's been opened itself, as one signed in at has)
        "key cmd+l", "rest 200", "type http://localhost:" + at.split(":")[1] + "/kept", "key enter", "rest 1500", *go("/nest"), "rest 1500", *script(101, "return window.got", "berth=nine"), "key cmd+r", "rest 1500", *script(101, "return window.got", "berth=nine"),
        *pick("Default", "t"), "rest 500", "key cmd+r", "rest 1500", *script(101, "return window.got", "none"),
        *pick("Default", "t"), "rest 500", "key cmd+r", "rest 1500", "key cmd+r", "rest 1500", *script(101, "return window.got", "berth=nine"), *go("/harbour"), "rest 1000"], ids=("3-89",))
    widths = (600, 900, 1200, 1600)
    out = run("the address fills the bar, in its middle; one that's offered opens with a click", [
        "show " + at, *[x for w in widths for x in (f"resize {w},700", "rest 400", f"say wide {w}", "list")], "resize 1100,700", *go("/lamps"), "rest 1000",
        "key cmd+l", "rest 200", "type harb", "show Harbour", "press Harbour", "rest 1500", *script(101, "return document.title", "Harbour")])
    for w, part in zip(widths, out.split("say wide ")[1:] if "say wide " in out else out.split("wide ")[1:]):
        x, wide = next((float(m[1]), float(m[2])) for m in re.finditer(r"  ([\d.-]+),[\d.-]+ ([\d.]+)x[\d.]+ (.*)", part) if "ddress" in m[3])
        assert abs(x + wide / 2 - w / 2) <= 1 and wide >= w * 0.3, f"in a window of {w} the address is at {x}, {wide} wide"
    run("a page of this Mac's by name, with no warning", [
        "show " + at, "key cmd+l", "rest 200", "type http://app.localhost:" + at.split(":")[1] + "/lamps", "key enter", "rest 1500", *script(101, "return location.hostname + ' ' + document.title", "app.localhost Lamps"),
        *go("/harbour"), "rest 1200", *script(101, "return document.title", "Harbour")], ids=("6-263",))
    run("tabs: opened, picked, carried, closed, and there again after", [
        "show " + at, "key cmd+t", "see Start", "see Harbour", "rest 1200", *go("/far"), "see Far shore", *shot("tabs-dark"),
        "key cmd+1", "show /harbour", "key ctrl+tab", "show /far", "drag Far shore by -900,0", "rest 300", "key cmd+1", "show /far", "key cmd+2", "show /harbour",
        "key cmd+t", "see Start", "key cmd+w", "gone Start", "windows 1"], ids=("6-260",))
    run("the same tabs, light, and the page light with it", ["see Far shore", "see Harbour", "rest 1500", *script(102, "return 'dark ' + matchMedia('(prefers-color-scheme: dark)').matches", "dark false"), *shot("tabs-light")], "light")
    framed("find-dark", 1)
    framed("tabs-light", 0)
    print("passed    its window's in Baude's frame, and its logo's its own", flush=True)
    run("what a page asks", [
        "see Harbour", "press Harbour", *go("/asks"), "rest 1500",
        web("eval", 102, code="setTimeout(() => say(confirm('Put it out?')), 50)", world="page"), "show says", "show Put it out?", *shot("confirm-dark"), "key enter", "rest 500", *script(102, "return document.title", "true"),
        web("eval", 102, code="setTimeout(() => say(prompt('Who keeps it?', 'nobody')), 50)", world="page"), "show Who keeps it?", "rest 300", "type Otter", "key enter", "rest 500", *script(102, "return document.title", "Otter"),
        web("eval", 102, code="setTimeout(() => say('left ' + prompt('And now?')), 50)", world="page"), "show And now?", "key esc", "rest 500", *script(102, "return document.title", "left null"),
        web("eval", 102, code="setTimeout(() => say(confirm('Still there?')), 50)", world="page"), "show Still there?", web("load", 102, url=site + "/lamps"), "gone Still there?", "rest 1000", "lack Still there?",
        *go("/files"), "rest 1000", web("eval", 102, code="document.getElementById('f').click()", world="page"), "rest 1500", *script(102, "return document.getElementById('f').files.length + ' ' + (document.getElementById('f').files[0] || {}).name", "1 logbook.txt"),
        *go("/keys"), "show asks to sign in", "rest 300", "type otter", "press Password", "type lamp oil", *shot("sign-in-dark"), "key enter", "rest 1500", *script(102, "return document.title", "Lamp room"), *go("/harbour"), "see Harbour", "rest 1000"], ids=("6-264",))
    run("a download's kept, and shown in its folder", [
        "see Harbour", *go("/log.txt"), "show Saved log.txt to Downloads", *shot("saved-dark"), "press Show", "rest 300"], ids=("6-266",))
    assert (root / "saved/log.txt").read_text() == "calm all night" and "! reveal " in (root / "wire").read_text()
    run("a slow page is stopped; a page is saved as a PDF", [
        "see Harbour", *go("/slow"), "see Stop", *shot("loading-dark"), "press Stop", "see Reload", "gone Stop",
        *go("/lamps"), "rest 1000", *pick("Menu", "s"), "show Saved Lamps.pdf", *shot("pdf-saved-dark")], ids=("4-105", "6-262"))
    PDF[0] = (root / "saved/Lamps.pdf").read_bytes()
    assert PDF[0].startswith(b"%PDF") and b"/Font" in PDF[0], PDF[0][:40]
    run("a PDF opens in the tab, and Back goes back", [
        "see Lamps", *go("/book.pdf"), "rest 2000", "show " + at + "/book.pdf", "lack Saved", *shot("pdf-dark"), "key cmd+f", "rest 300", "type zebra", "key enter", "show No matches", "key cmd+a", "type lamps", "key enter", "lack No matches", "rest 500", *shot("pdf-found-dark"), "key esc", "press Back", "rest 1500", *script(102, "return document.title", "Lamps"), *go("/harbour"), "see Harbour", "rest 1000"], ids=("6-266",))
    run("a page stays as it is, what's typed in it too, while its window's made larger and smaller", [
        "see Harbour", "rest 1500", *script(102, "document.getElementById('f').value = 'Otter'; window.kept = 1; return innerWidth > 0", "true"),
        *[x for w, h in ((700, 500), (1300, 800), (900, 640)) for x in (f"resize {w},{h}", "rest 700", *script(102, f"return [document.getElementById('f').value, window.kept, innerWidth > {w - 60} && innerWidth <= {w}].join()", "Otter,1,true"))], *shot("resized-dark"),
        # (carried about, made as large as the screen and back, and carried once more)
        *[x for _ in range(6) for x in ('shell event {"kind":"move","dx":24,"dy":-12}', "rest 60")], *script(102, "return [document.getElementById('f').value, window.kept, document.visibilityState].join()", "Otter,1,visible"),
        'shell event {"kind":"zoom"}', "rest 900", *script(102, "return [document.getElementById('f').value, window.kept, innerWidth > 1000, document.visibilityState].join()", "Otter,1,true,visible"), *shot("zoomed-dark"),
        'shell event {"kind":"zoom"}', "rest 900", 'shell event {"kind":"move","dx":-60,"dy":30}', "rest 300", *script(102, "return [document.getElementById('f').value, window.kept, innerWidth <= 900].join()", "Otter,1,true"), *shot("unzoomed-dark")], ids=("2-90",))
    run("profiles: a new one has a window and tabs of its own, a new name, and goes", [
        *pick("Default", "n"), "show A profile keeps its own cookies", "rest 300", "type Work", *shot("new-profile-dark"), "key enter", "windows 2", "window 1", "see Work", "show " + at + "/start",
        "key cmd+l", "rest 200", "type harb", "rest 600", "gone Harbour", "key esc",
        *pick("Work", "r"), "rest 300", "key cmd+a", "type Office", "press Rename", "see Office",
        "press Office", *shot("profiles-dark"), "type p", "show Remove “Office”?", "press Remove", "windows 1", "window 0", "press Default", "gone Office"])
    run("its history's cleared", [
        *pick("Menu", "l"), "show Clear history for Default?", *shot("clear-dark"), "press Clear history", "show Browsing history cleared", "key cmd+l", "type harb", "rest 500", "gone Harbour — "])
    kept = json.loads((root / "own/emission-been-d2fc1f17-830c-5be0-87f4-f503058a443b.json").read_text())
    assert not kept["pages"], kept
    run("three tabs, the second in front", ["see Far shore", "key cmd+t", "see Start", "rest 1000", *go("/lamps"), "see Lamps", "key cmd+2", "show /harbour", "rest 1500"], ids=("6-265",))
    run("the same three after a restart", ["see Far shore", "see Harbour", "see Lamps", "show /harbour", "lack about:blank", *shot("three-dark"), "key cmd+l", "rest 200", "type lam", "rest 500", *shot("offers-again-dark"), "key down", "key enter", "rest 1200", *script(102, "return document.title", "Lamps"), "press Back", "rest 1200", "show /harbour", "key cmd+3", "show /lamps", "key cmd+w", "gone Lamps", "rest 1000"], ids=("2-89", "5-88", "6-265"))
    out = run("an address opened from outside has a tab; the last tab closed ends it", [
        "see Far shore", 'shell opened ' + json.dumps({"url": site + "/lamps"}), "see Lamps", "show /lamps", "key cmd+w", "gone Lamps", "key cmd+w", "rest 300", "key cmd+w", "rest 3000", "say still here"])
    assert "still here" not in out


def fingers(root, site):
    """A trackpad's two fingers on a page of theirs."""
    run = app(root, site)
    at = site.split("://")[1]
    go = lambda path: ["key cmd+l", "rest 200", "type " + at + path, "rest 200", "key enter"]
    # (a trackpad's own events: two fingers apart, and both carried to the right)
    pinch = [x for i in range(1, 9) for x in ("shell event " + json.dumps({"kind": "pinch", "x": 400, "y": 400, "phase": 1 if i == 1 else 4 if i == 8 else 2, "by": 0.12}), "rest 30")]
    swipe = [x for i in range(1, 22) for x in ("shell event " + json.dumps({"kind": "scroll", "x": 400, "y": 400, "dx": 0 if i == 21 else 30, "dy": 0, "phase": 1 if i == 1 else 4 if i == 21 else 2}), "rest 16")]
    count = script(101, "window.turns = 0; addEventListener('wheel', () => turns++); return 'counts'", "counts")
    run("two fingers make a page larger, on the first and on one gone to from it", [
        "show /start", "rest 1000", *pinch, "rest 800", *script(101, "return 'grew ' + visualViewport.scale", "grew 2"),
        *go("/lamps"), "show /lamps", "rest 1000", *script(101, "return 'as made ' + visualViewport.scale", "as made 1"), *pinch, "rest 800", *script(101, "return 'grew ' + visualViewport.scale", "grew 2")])
    # (the Mac takes a swipe for its own once there's a page to go back to, and the page hears no more of it; where it ends only a hand can say)
    run("a swipe back is the browser's where there's a page to go back to, and the page's where there's none", [
        web("load", 101, url=site + "/start"), "rest 1000", *count, *swipe, "rest 500", *script(101, "return 'heard all ' + (turns > 15)", "heard all true"),
        *go("/far"), "show /far", "rest 1000", *count, *swipe, "rest 500", *script(101, "return 'heard all ' + (turns > 5)", "heard all false")])


def edits(root, site):
    """The keys of an Edit menu, in a page: they're the page's own, whoever else could have them."""
    run = app(root, site)
    at = site.split("://")[1]
    go = lambda path: ["key cmd+l", "rest 200", "type " + at + path, "rest 200", "key enter"]
    keys = {"a": 0, "z": 6, "x": 7, "c": 8, "v": 9}
    key = lambda c, *mods: ["shell event " + json.dumps({"kind": "key", "chars": c.upper() if "shift" in mods else c, "code": keys[c], "mods": 1 + 2 * ("shift" in mods)}), "rest 250"]
    # two boxes, one over the other, and a press in either
    boxes = lambda n, more="": script(n, "document.body.innerHTML = '<textarea id=a style=position:fixed;left:0;top:0;width:300px;height:100px></textarea><textarea id=b style=position:fixed;left:0;top:120px;width:300px;height:100px></textarea>';"
                                      "window.a = document.getElementById('a'); window.b = document.getElementById('b'); a.value = 'lamp oil';" + more + " return 'boxed'", "boxed")
    press = lambda y: [*["shell event " + json.dumps({"kind": k, "x": 120, "y": 60 + y}) for k in ("move", "down", "up")], "rest 300"]
    both = lambda n, a, b: script(n, "return '[' + a.value + '][' + b.value + ']'", f"[{a}][{b}]")
    run("⌘A, ⌘C, ⌘V, ⌘X, ⌘Z and ⇧⌘Z do in a page what a menu's would, after an address was typed too", [
        *go("/lamps"), "show /lamps", "rest 1000", *boxes(101), *press(40), *key("a"), *key("c"), *press(160), *key("v"), *both(101, "lamp oil", "lamp oil"),
        *key("a"), *key("x"), *both(101, "lamp oil", ""), *key("z"), *both(101, "lamp oil", "lamp oil"), *key("z", "shift"), *both(101, "lamp oil", ""),
        *go("/far"), "show /far", "rest 1000", *boxes(101), *press(160), *key("v"), *both(101, "lamp oil", "lamp oil")])
    run("a page that uses one of these itself keeps it", [
        *go("/lamps"), "show /lamps", "rest 1000", *boxes(101, "window.own = 0; addEventListener('keydown', e => { if (e.metaKey && e.key == 'z') { own++; e.preventDefault() } });"),
        *press(40), *key("a"), *key("x"), *key("z"), *script(101, "return 'its own ' + own + ' [' + a.value + ']'", "its own 1 []")])
    run("⌘Z takes back what was done in its own tab, never in another", [
        *go("/lamps"), "show /lamps", "rest 1000", *boxes(101), *press(40), *key("a"), *key("x"), *both(101, "", ""),
        "key cmd+t", "rest 700", "type " + at + "/far", "key enter", "show /far", "rest 1000", *boxes(102), *press(40), *key("z"), *both(102, "lamp oil", ""), *both(101, "", ""), *shot("undo-tab")])


def quick(root, site):
    """What a hurried person does: types before a page is there, closes a tab whose file's still coming, and has little room."""
    run = app(root, site)
    at = site.split("://")[1]
    title = lambda n, said: script(n, "return document.title", said)
    fresh = lambda path: ["key cmd+t", "rest 700", "type " + at + path, "key enter"]
    run("an address typed in a new tab goes over the one that's there, once its first page has come", [
        "show " + at, "key cmd+l", "rest 200", "type " + at + "/harbour", "key enter", "rest 1200", *title(101, "Harbour"),
        *fresh("/lamps"), "rest 1200", *title(102, "Lamps"), *fresh("/far"), "rest 1200", *title(103, "Far shore"), "key cmd+w", "key cmd+w", "gone Lamps"])
    run("a file goes on coming when its tab's closed, and can be stopped", [
        "show " + at, *fresh("/ropes.bin"), "rest 700", "key cmd+w", "key cmd+opt+l", "show ropes.bin", "see Cancel", "show Saved ropes.bin to Downloads", "gone Cancel", "see Show",
        *fresh("/ropes.bin"), "rest 700", "key cmd+w", "rest 300", "key cmd+opt+l", "show ropes (2).bin", "press Cancel", "gone Cancel", "key cmd+w", "gone Downloads", "rest 300"])
    assert (root / "saved/ropes.bin").stat().st_size == 40 * 50000 and not (root / "saved/ropes (2).bin").exists(), [f.name for f in (root / "saved").iterdir()]
    out = run("what's half typed for one tab isn't said to be another's address", [
        "show " + at, *fresh("/far"), "see Far shore", "rest 500", "key cmd+1", "rest 300", "key cmd+2", "rest 300", "key cmd+l", "rest 200", "type zeb", "show zeb", "key cmd+1", "rest 500", "say then", "words", "say end", "key cmd+2", "key cmd+w", "gone Far shore", "rest 500"])
    then = out.split("\nthen")[-1].split("say end")[0]
    assert at in then and "zeb" not in then, then
    out = run("the page come to by closing another has the keys", [
        "show " + at, "key cmd+l", "rest 200", "type " + at + "/harbour", "key enter", "rest 1200", *title(101, "Harbour"), *fresh("/far"), "rest 1200", *title(102, "Far shore"), "say shut", "key cmd+w", "gone Far shore", "rest 500"])
    assert '"id":101,"what":"focus","on":true' in out.split("say shut")[-1], out.split("say shut")[-1]
    # (a caret blinks: with the page in hand, and nothing on it that moves, a picture is as the one before it)
    run("the address has no caret, nor anything picked, while the page has the keys", [
        "show " + at, "key cmd+t", "rest 700", "type " + at + "/lamps", "key enter", "rest 1200", *title(102, "Lamps"), *[x for i in range(4) for x in shot(f"still-{i}")],
        "press Menu", "show New Private Window", "key esc", "lack New Private Window", *shot("still-4"), "key cmd+w"])
    seen = [(HERE.parent / f".tmp/shots/emission-still-{i}.png").read_bytes() for i in range(4)]
    assert len(set(seen)) == 1, "something blinks while the page has the keys"
    widths = (360, 420, 519, 521, 640)
    out = run("the bar's parts are beside each other in the narrowest window", ["show " + at, *[x for w in widths for x in (f"resize {w},500", "rest 500", f"say wide {w}", "list")]])
    for w, part in zip(widths, out.split("say wide ")[1:]):
        bar = sorted({(float(m[1]), float(m[1]) + float(m[3]), m[5]) for m in re.finditer(r"  ([\d.-]+),([\d.-]+) ([\d.]+)x([\d.]+) (.*)", part) if float(m[2]) < 30 and 20 < float(m[3]) < w - 20 and 20 < float(m[4]) < 40})
        assert len(bar) >= 5 and any("ddress" in x[2] for x in bar), f"in a window of {w} the bar is {bar}"
        assert all(a[1] <= b[0] + 0.5 for a, b in zip(bar, bar[1:])) and bar[-1][1] <= w, f"in a window of {w} one stands over another: {bar}"


def lists(root, site):
    """Its windows, private ones, and the lists of its own."""
    run = app(root, site)
    at = site.split("://")[1]
    go = lambda path: ["key cmd+l", "rest 200", "type " + at + path, "rest 200", "key enter"]
    title = lambda n, said: script(n, "return document.title", said)
    been = root / "own/emission-been-d2fc1f17-830c-5be0-87f4-f503058a443b.json"
    run("a tab closed comes back, and history has what's been opened", [
        "show " + at, *go("/harbour"), "rest 1500", *title(101, "Harbour"), "key cmd+t", "rest 800", *go("/far"), "see Far shore", "key cmd+w", "gone Far shore", "key cmd+shift+t", "see Far shore", "show /far",
        "key cmd+y", "show " + at + "/harbour", "see Far shore", *shot("history-dark"), "type harb", "lack " + at + "/start", "rest 300", "press Harbour", "rest 1200", "show /harbour"])
    run("a bookmark's kept", [
        "see Harbour", "key cmd+t", "rest 800", *go("/lamps"), "see Lamps", "key cmd+d", "rest 300", "key cmd+opt+b", "show " + at + "/lamps", *shot("bookmarks-dark")])
    assert [b["title"] for b in json.loads((root / "own/emission-bookmarks.json").read_text())["bookmarks"]] == ["Lamps"]
    run("downloads are listed, with where they are", ["see Lamps", *go("/log.txt"), "show Saved log.txt to Downloads", "key cmd+opt+l", "show log.txt", *shot("downloads-dark"), "key cmd+opt+b", "show " + at + "/lamps", *shot("bookmarks-light")], look="light")
    assert [f["name"] for f in json.loads((root / "own/emission-downloads.json").read_text())["files"]] == ["log.txt"]
    run("and taken away again", ["see Lamps", "press Lamps", "show /lamps", "rest 800", "key cmd+d", "rest 500"])
    assert not json.loads((root / "own/emission-bookmarks.json").read_text())["bookmarks"]
    # (asked in the shell's name: a page that really asked could have the Mac ask the person)
    run("a page that wants the camera is asked about, and Return alone doesn't allow it", [
        "see Lamps", 'shell web ' + json.dumps({"id": 104, "window": 1, "what": "ask", "ask": 9001, "kind": "capture", "host": "127.0.0.1", "message": "camera"}),
        "show Allow “127.0.0.1” to use your camera?", "see Allow", "rest 300", *shot("camera-dark"), "press Don't Allow", "rest 300", "lack to use your camera?"])
    was = been.read_text()
    run("a private window has none of the profile's cookies, keeps nothing, and isn't there after", [
        "see Harbour", *go("/harbour"), "rest 1200", *script(104, "document.cookie = 'berth=brass'; return document.cookie", "berth=brass"), "windows 1", "key cmd+shift+n", "windows 2", "window 1", "see Private", "show /start", *go("/far"), "rest 1500", *script(108, "return document.title + ' ' + document.cookie", "Far shore "), *script(108, "document.cookie = 'secret=1'; return document.cookie.includes('berth')", "false"), *go("/tides"), "show /tides", *shot("private-dark"),
        "key cmd+l", "rest 200", "type harb", "rest 500", "gone Harbour", "key esc", "key cmd+w", "windows 1", "window 0", *script(104, "return document.cookie", "berth=brass")])
    assert "/tides" not in been.read_text() and "/harbour" in was, been.read_text()
    run("another window of the same profile, with where it's been, and both after a restart", [
        "see Harbour", "key cmd+n", "windows 2", "window 1", "show /start", *go("/tides"), "rest 1500", "show /tides", "key cmd+l", "rest 200", "type harb", "see Harbour", "key esc", "rest 2500"])
    run("both are there", ["windows 2", "window 1", "show /tides"])
    run("a page is printed", ["windows 2", "key cmd+t", "rest 800", *go("/lamps"), "see Lamps", "rest 500", "key cmd+p", "rest 6000"])
    assert (root / "saved/printed.pdf").read_bytes().startswith(b"%PDF")


def locked(text, key):
    """As Chrome locks it on a Mac."""
    k = hashlib.pbkdf2_hmac("sha1", key, b"saltysalt", 1003, 16)
    return b"v10" + subprocess.run(["/usr/bin/openssl", "enc", "-aes-128-cbc", "-K", k.hex(), "-iv", (b" " * 16).hex()], input=text, capture_output=True, check=True).stdout


def chrome(home, secure):
    """A made-up Chrome's profile, with a cookie, one kept apart, and a password for `secure`."""
    at = home / "Library/Application Support/Google/Chrome/Default"
    at.mkdir(parents=True)
    (at.parent / "Local State").write_text(json.dumps({"profile": {"info_cache": {"Default": {"name": "Otter"}}}}))
    with contextlib.closing(sqlite3.connect(at / "Cookies")) as db:
        db.executescript("CREATE TABLE meta(key, value); INSERT INTO meta VALUES('version', '24'); CREATE TABLE cookies(name, value, host_key, path, expires_utc, is_secure, is_httponly, samesite, encrypted_value, top_frame_site_key, has_expires)")
        host = "127.0.0.1"
        shut = locked(hashlib.sha256(host.encode()).digest() + b"brass", b"made up")
        end = int((time.time() + 86400 + 11644473600) * 1000000)
        db.execute("INSERT INTO cookies VALUES('berth', '', ?, '/', ?, 0, 0, 1, ?, '', 1)", (host, end, shut))
        db.execute("INSERT INTO cookies VALUES('apart', 'x', ?, '/', ?, 0, 0, 1, x'', 'https://other.test', 1)", (host, end))
        db.commit()
    with contextlib.closing(sqlite3.connect(at / "Login Data")) as db:
        db.execute("CREATE TABLE logins(origin_url, username_value, password_value, blacklisted_by_user)")
        db.execute("INSERT INTO logins VALUES(?, 'moorhen', ?, 0)", (secure + "/login", locked(b"reeds", b"made up")))
        db.commit()


def signs(root, site):
    """Passwords from a file, sign-ins from another browser, and those copied to a Bot. The other browser's made up, and in this check's own home."""
    subprocess.run(["/usr/bin/openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=127.0.0.1", "-keyout", str(root / "key.pem"), "-out", str(root / "cert.pem")], check=True, capture_output=True)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
    c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    c.load_cert_chain(root / "cert.pem", root / "key.pem")
    server.socket = c.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    secure = f"https://127.0.0.1:{server.server_port}"
    csv = root / "words.csv"
    csv.write_text(f'url,username,password\n{secure}/login,otter,"lamp, oil"\nhttp://harbour.test/,otter,plain\n')
    bot = str(uuid.uuid5(uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11"), "bot:chats"))
    run = app(root, site, BAUDE_PICK=str(csv), BAUDE_CHROME_KEY="made up", BAUDE_EMISSION_BLOOD_AGENT_BIN=str(AGENT))
    at = root / "data/baude/emission-blood"
    at.mkdir(parents=True)
    (at / "profiles.json").write_text(json.dumps({"profiles": [{"id": bot, "name": "Chats", "bot": "chats"}]}))
    go = lambda to: ["key cmd+l", "rest 200", "type " + to, "rest 200", "key enter"]
    fields = "return [...document.querySelectorAll('input')].map(x => x.value).join()"
    try:
        run("passwords come from a file, and are filled in where they belong", [
            "show /start", *pick("Menu", "f"), "show Open an HTTPS login page first", *go(secure + "/login"), "rest 1500", *script(101, "return document.title", "Log in"), *pick("Menu", "f"), "show No imported passwords in this profile",
            *pick("Menu", "c"), "show Imported 1 passwords · 1 skipped. Delete the plaintext CSV when done.", *pick("Menu", "f"), "show Fill on " + secure + "?", *shot("fill-dark"), "press Fill otter", "rest 800",
            *script(101, fields, "otter,lamp, oil"), *go(secure + "/far"), "rest 1500", *script(101, "return document.title", "Far shore"), *pick("Menu", "f"), "rest 500", "press Fill otter", "show No matching login form"])
        kept = b"".join(f.read_bytes() for f in (root / "own/passwords").iterdir())
        assert kept and b"lamp" not in kept and b"otter" not in kept, "a password's readable where it's kept"
        chrome(root / "home", secure)
        run("another browser's sign-ins come, and its passwords only when they're asked for", [
            "rest 1500", *script(101, "return document.title", "Far shore"), *pick("Menu", "i"), "show Choose a browser profile on this device.", "see Chrome Otter", *shot("import-dark"), "press Chrome Otter", "show Saved passwords stay in your browser.", "press Import",
            "show Imported 1 sign-in cookies. Passwords were not imported.", "press Done", *go(site + "/far"), "rest 1200", *script(101, "return document.cookie", "berth=brass"),
            *pick("Menu", "i"), "press Chrome Otter", "press Include passwords", "show Your system may ask to unlock saved passwords.", "press Import", "show Imported 1 passwords.", *shot("imported-dark"), "press Done",
            *go(secure + "/login"), "rest 1500", *script(101, "return document.title", "Log in"), *pick("Menu", "f"), "see Fill otter", "press Fill moorhen", "rest 800", *script(101, fields, "moorhen,reeds")])
        run("chosen sites' sign-ins are copied to a Bot, whose browser starts for it", [
            "rest 1500", *script(101, "return document.title", "Log in"), *go(site + "/far"), "rest 1200", *script(101, "document.cookie = 'who=otter; max-age=9999'; return document.cookie", "who=otter"), *pick("Default", "c"),
            "show Copy your sign-ins for the chosen sites from “Default” to the Bot.", "rest 300", *shot("copy-dark"), "press 127.0.0.1", "press Copy", "show “Chats” is now signed in to 127.0.0.1.", "rest 500", *shot("copied-dark"), "press OK"])
        b = Browser.__new__(Browser)
        b.at = root / "run/emission-blood" / (hashlib.sha1(f"{at}\0{bot}".encode()).hexdigest()[:20] + ".sock")
        b.ok("navigate", url=site + "/far")
        assert "who=otter" in b.ok("javascript", code="return document.cookie")["result"]
        b.ask("quit")
        end = time.time() + 15
        while b.at.exists() and time.time() < end:
            time.sleep(0.1)
        assert not b.at.exists(), "the Bot's browser is still there"
        print("passed    the Bot's own pages have them")
    finally:
        server.shutdown()


SSH = """#!/usr/bin/python3 -I
# An ssh that's no such thing: what `-D` asks for, on this computer, everything asked of it had from one server.
import os, socket, sys, threading
port = int(sys.argv[sys.argv.index("-D") + 1].split(":")[1])
s = socket.create_server(("127.0.0.1", port))
def carry(a, b):
    try:
        while d := a.recv(65536): b.sendall(d)
    except OSError: pass
    for x in (a, b):
        try: x.shutdown(2)
        except OSError: pass
def one(c):
    f = c.makefile("rb", buffering=0)
    f.read(f.read(2)[1]); c.sendall(b"\\5\\0")
    kind = f.read(4)[3]
    host = f.read(4) if kind == 1 else f.read(16) if kind == 4 else f.read(f.read(1)[0])
    to = int.from_bytes(f.read(2), "big")
    open(os.environ["SEEN"], "a").write(f"{to}\\n")
    b = socket.create_connection(("127.0.0.1", int(os.environ["SITE"])))
    c.sendall(b"\\5\\0\\0\\1\\0\\0\\0\\0\\0\\0")
    threading.Thread(target=carry, args=(c, b), daemon=True).start(); carry(b, c)
def serve():
    while True: threading.Thread(target=one, args=(s.accept()[0],), daemon=True).start()
threading.Thread(target=serve, daemon=True).start()
sys.stdout.write("R"); sys.stdout.flush()
if os.path.exists(os.environ["SEEN"] + ".once"): threading.Timer(4, lambda: os._exit(1)).start()
sys.stdin.read(); os._exit(0)
""".replace("\\\\", "\\")


def exits(root, site):
    """A profile's pages by another host's network: its ssh is a stand-in that has everything from this check's server."""
    seen = root / "seen"
    (root / "ssh").write_text(SSH)
    (root / "ssh").chmod(0o755)
    run = app(root, site, BAUDE_SSH=str(root / "ssh"), SEEN=str(seen), BAUDE_HOSTS_HOME=str(root), SITE=site.rsplit(":", 1)[1])
    (root / "hosts.json").write_text(json.dumps({"hosts": [{"name": "workshop", "alias": "Workshop", "where": {"via": "ssh", "dest": "workshop"}}]}))
    with contextlib.closing(socket.create_server(("127.0.0.1", 0))) as s:
        far = s.getsockname()[1]
    go = lambda to: ["key cmd+l", "rest 200", "type " + to, "rest 200", "key enter"]
    run("a page only another host has is opened by its network", [
        "show /start", *go(f"http://127.0.0.1:{far}/far"), "rest 1200", "show Could not connect", *pick("Exit Node", "w"), "show Exit Node · Workshop", *go(f"http://127.0.0.1:{far}/far"), "rest 1500", *script(101, "return document.title", "Far shore"), *shot("exit-dark")])
    assert str(far) in seen.read_text().split(), "it didn't go by the host"
    pathlib.Path(str(seen) + ".once").touch()
    seen.write_text("")
    run("it's the network after a restart too, and a page goes nowhere once it's lost", [
        "show Exit Node · Workshop", "rest 1500", *script(101, "return document.title", "Far shore"), "rest 1000", "show Exit Node · Workshop offline", *go(f"http://127.0.0.1:{far}/lamps"), "show SSH route disconnected. Choose a network to reconnect.", *shot("offline-dark"),
        *pick("Exit Node", "t"), "lack Exit Node · Workshop offline", "show Exit Node"])
    assert str(far) in seen.read_text().split(), "the page that was there went by this device"
    (root / "ssh").write_text("#!/bin/sh\nexit 1\n")
    kept = json.loads((root / "own/emission-profiles.json").read_text())
    kept["profiles"][0]["exit"] = "workshop"
    (root / "own/emission-profiles.json").write_text(json.dumps(kept))
    run("a host that can't be reached as it starts holds its pages, not sends them by this device", ["show Exit Node · Workshop offline", "show SSH route disconnected. Choose a network to reconnect."])


def before(root, site):
    """What the Emission before this one kept, in the first run of this one: only read."""
    old, work, default = root / "before", "0f1e2d3c-4b5a-4978-8695-a4b3c2d1e0f9", "d2fc1f17-830c-5be0-87f4-f503058a443b"
    (old / "profiles").mkdir(parents=True)
    (old / "profiles.json").write_text(json.dumps({"profiles": [{"name": "Boathouse", "id": work}, {"name": "Juniper", "id": str(uuid.uuid4()), "bot": "b1"}, {"name": "Broken", "id": "x"}]}))
    (old / "tracking.json").write_text(json.dumps({"blocked": [work]}))
    (old / f"profiles/{default}.open").write_text(json.dumps({"urls": [site + "/harbour", site + "/far"], "selected": 0, "why": None}))
    (old / f"profiles/{work}.open").write_text(json.dumps([site + "/tides"]))
    # (its last pages still in the file beside the database, as when it's running)
    db = sqlite3.connect(old / f"profiles/{default}.history.sqlite")
    db.execute("PRAGMA journal_mode=wal")
    db.execute("CREATE TABLE pages (url TEXT PRIMARY KEY, title TEXT, visits INTEGER, last REAL)")
    db.execute("INSERT INTO pages VALUES (?, 'Lamps of old', 7, ?)", (site + "/lamps", time.time() - 90000.5))
    db.commit()
    said = lambda: {str(f.relative_to(old)): f.read_bytes() for f in old.rglob("*") if f.is_file() and not f.name.endswith("-shm")}
    was = said()
    run = app(root, site, BAUDE_BEFORE_EMISSION=str(old))
    kept = lambda: {p["name"]: p for p in json.loads((root / "own/emission-profiles.json").read_text())["profiles"]}
    run("the tabs, profiles and history of the Emission before this one are there in its first run", [
        "see Harbour", "show /harbour", *shot("before-dark"), "key cmd+2", "see Far shore", "show /far", "key cmd+l", "rest 200", "type lamps of", "see Lamps of old", "key esc", "rest 2500"])
    assert list(kept()) == ["Default", "Boathouse"] and kept()["Boathouse"]["id"] == work and kept()["Boathouse"]["blocks"] and not kept()["Default"]["blocks"], kept()
    run("and once: the next has its own tabs", ["see Harbour", "see Far shore", "rest 2500"])
    assert kept()["Boathouse"]["was"] and not kept()["Default"]["was"], kept()
    assert said() == was, "the files of the Emission before this one were changed"
    db.close()


def isolated(root, site):
    """Two Bot profiles in one data directory. No browser profile or port is shared."""
    data = root / "data/baude/emission-blood/chromium"
    for bot, value in (("chats", ""), ("rook", ""), ("chats", "chats")):
        b = Browser(AGENT, root, bot=bot)
        try:
            b.ok("navigate", url=site + "/lamps")
            assert b.ok("javascript", code="return localStorage.lamp || ''")["result"] == value
            assert b.ok("javascript", code="return document.cookie")["result"] == ("lamp=chats" if value else "")
            b.ok("javascript", code=f"localStorage.lamp='{bot}';document.cookie='lamp={bot}; Max-Age=300'")
            ident = uuid.uuid5(uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11"), "bot:" + bot)
            folder = data / str(ident)
            assert folder.stat().st_mode & 0o077 == 0
            assert (folder / "user-data/Default").is_dir()
            assert not (folder / "user-data/DevToolsActivePort").exists()
            assert "error" in b.ask("navigate", url=(root / "log").as_uri())
            if bot == "rook":
                b.ok("navigate", url=site + "/keys")
                prompt = b.ok("prompts")["prompts"][0]
                assert prompt["kind"] == "sign_in", prompt
                b.ok("answer_prompt", id=prompt["id"], accept=True, user="otter", password="lamp oil")
                assert "the keys hang here" in b.ok("get_text")["text"]
                b.ok("navigate", url=site + "/files")
                b.ok("click", x=50, y=50, css=True)
                prompt = b.ok("prompts")["prompts"][0]
                assert prompt["kind"] == "files"
                paper = root / "paper.txt"
                paper.write_text("paper")
                b.ok("answer_prompt", id=prompt["id"], accept=True, files=[str(paper)])
                assert b.ok("javascript", code="return document.querySelector('input').files[0].name")["result"] == paper.name
                b.ok("navigate", url=site + "/log.txt")
                downloads = b.ok("tabs")["downloads"]
                assert downloads and pathlib.Path(downloads[-1]["path"]).read_text() == "calm all night", downloads
            b.ask("quit")
            b.p.wait(15)
        finally:
            b.end()
    print("passed    Bot profiles stay separate and private across restarts, prompts and downloads work")


def missing(root, site):
    """The host gets an actionable error over the regular socket."""
    b = Browser(AGENT, root, BAUDE_CHROMIUM="/nonexistent/chromium")
    try:
        for op in ("tabs", "navigate"):
            r = b.ask(op, url=site + "/lamps")
            assert r.get("error") == "Install Chromium or Google Chrome to use Emission on Linux.", r
        b.ask("quit")
        b.p.wait(15)
        print("passed    a missing browser says what to install")
    finally:
        b.end()


def agent(root, site):
    """The one for Claude's tools."""
    b = None
    try:
        b = Browser(AGENT, root)
        for what in checks(b, site):
            print("passed   ", what, flush=True)
    except BaseException:
        print((root / "log").read_text(errors="replace")[-1500:] if (root / "log").exists() else "")
        raise
    finally:
        if b:
            b.end()


def away(root, site):
    """A Bot's browser by another host's network, as its person picks in Baude's window of it."""
    seen = root / "seen"
    (root / "ssh").write_text(SSH)
    (root / "ssh").chmod(0o755)
    (root / "hosts.json").write_text(json.dumps({"hosts": [{"name": "workshop", "alias": "Workshop", "where": {"via": "ssh", "dest": "workshop"}}]}))
    with contextlib.closing(socket.create_server(("127.0.0.1", 0))) as s:
        far = s.getsockname()[1]
    b = None
    try:
        b = Browser(AGENT, root, BAUDE_SSH=str(root / "ssh"), SEEN=str(seen), BAUDE_HOSTS_HOME=str(root), SITE=site.rsplit(":", 1)[1])
        assert "the person's to choose" in b.ask("exit_nodes").get("error", ""), "a Bot's tool can see the Exit Nodes"
        here = b.ok("exit_nodes", from_pane=True)
        assert [x[1] for x in here["exit_nodes"]][1:] == ["Workshop"], here
        r = b.ask("navigate", url=f"http://127.0.0.1:{far}/far")
        assert "nothing but sand" not in str(b.ask("get_text")), f"a page nobody here has was opened: {r}"
        r = b.ok("exit_node", from_pane=True, node=here["exit_nodes"][1][0])
        assert r["exit_node"] == here["exit_nodes"][1][0], r
        b.ok("navigate", url=f"http://127.0.0.1:{far}/far")
        assert "nothing but sand" in str(b.ok("get_text")) and str(far) in seen.read_text().split()
        print("passed    a Bot's pages go by the host its person picked", flush=True)
        r = b.ok("exit_node", from_pane=True, node=here["exit_nodes"][0][0])
        assert r["exit_node"] == here["exit_nodes"][0][0], r
        seen.write_text("")
        b.ok("navigate", url=site + "/lamps")
        assert not seen.read_text(), "it still goes by the host"
        print("passed    and by this device again", flush=True)
    except BaseException:
        print((root / "log").read_text(errors="replace")[-1500:] if (root / "log").exists() else "")
        raise
    finally:
        if b:
            b.end()


def main(argv):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    if not argv and sys.platform == "linux":
        argv = ["agent", "away", "isolated", "missing"]
    parts = [{"isolated": isolated, "missing": missing, "agent": agent, "person": person, "quick": quick, "fingers": fingers, "edits": edits, "lists": lists, "signs": signs, "exits": exits, "away": away, "before": before}[a] for a in argv] or [person, quick, fingers, edits, lists, signs, exits, away, before, agent]

    def one(part):
        root = pathlib.Path(tempfile.mkdtemp(prefix="bb-", dir="/private/tmp" if sys.platform == "darwin" else "/tmp"))
        try:
            part(root, f"http://127.0.0.1:{server.server_port}")
        except (AssertionError, OSError, KeyError, IndexError, subprocess.SubprocessError):
            traceback.print_exc()
            return 1
        finally:
            shutil.rmtree(root, ignore_errors=True)
        return 0

    # (each has a folder, sockets and stores of its own)
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        bad = max(pool.map(one, parts))
    server.shutdown()
    return bad


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
