"""The Mac app as it really runs, but never seen: its windows are clear, under the desktop, take no clicks and never the keys; it has a clipboard and a
folder of its own, opens nothing of the person's and posts nothing. For what has no picture: the loop asleep, web pages, windows' places, starting.

  python3 -I test/mac.py [PART]…      the parts below, one after another; needs test/rig.py up
"""
import base64, contextlib, json, os, pathlib, re, shutil, socket, struct, subprocess, sys, tempfile, threading, time, wave, zlib
HERE = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE / "test"))
import day, fake_claude, reference, rig
from signing import signed


def run(lines, home=None, s=60, app=HERE / "desktop/baude", **more):
    r = rig.Rig()
    if not r.d:
        raise SystemExit("no rig up here: python3 -I test/rig.py up")
    home = home or tempfile.mkdtemp(prefix="bb-mac-", dir="/tmp")
    env = {**r.env(), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_DRIVE": "\n".join(lines), **more}
    p = subprocess.Popen(rig.boxed(r.root, [app]), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try:
        out = p.communicate(timeout=s)[0].decode(errors="replace")
    except subprocess.TimeoutExpired:
        p.kill()
        out = p.communicate()[0].decode(errors="replace") + f"\nFAILED: still running after {s} s"
    return "FAILED" not in out and not p.returncode, out


def go(chat):
    """To a chat wherever it is in the list: searched for, then pressed."""
    return ["see Search sessions", "press Search sessions", "type " + chat[:-3], "see " + chat, "press " + chat]


def at_rest(chat):
    """Till no turn of that chat's goes on: another part may have left one."""
    h = rig.Rig().host()
    end = time.time() + 60
    while time.time() < end and any(c["title"] == chat and c["state"] in ("working", "waiting") for c in h.chats().values()):
        time.sleep(0.3)
    h.close()


def idle(home):
    """Behind another app with nothing going on it sleeps: a turn or two for each piece of news in 8 s, and none of its own."""
    ok, out = run(["see Search sessions", 'call looked {"on":false}', "rest 4000", "turns", "rest 8000", "turns"], home)
    n = [int(x) for x in re.findall(r"turns (\d+)", out)]
    return ok and len(n) == 2 and n[1] - n[0] < 50, f"{out}\n{n}"


def front(home):
    """Behind another app nothing has the keys and no caret blinks; in front again they're back where they were, unless something else was pressed."""
    ok, out = run(["see Search sessions", "rest 3500", "type one", 'call looked {"on":false}', "rest 300", "type zzz", 'call looked {"on":true}', "rest 300", "type two", "rest 200", "show onetwo",
                   "press Search sessions", 'call looked {"on":false}', "rest 100", "press @600,703", 'call looked {"on":true}', "rest 200", "type three", "rest 200", "show onetwothree"], home)
    return ok, out[-500:]


def quits(home):
    """Each way of ending it ends it, soon, with what was typed kept and nothing it started left: Cmd+Q, the menu, the Dock's Quit (and logging out: the same
    event), and a signal; with the loop asleep, and while the menu's Quit comes in the middle of a turn that streams."""
    ask = asker()
    key = 'shell event {"kind":"key","chars":"q","code":12,"mods":1}'
    ways = {"keys": [key], "menu": ['shell choose {"title":"Quit Baude"}'], "dock": [], "signal": []}
    out, good = [], True
    for n, (way, last) in enumerate(ways.items()):
        words = f"kept over {way}"
        r = rig.Rig()
        log = home / f"{way}.log"
        lines = [*go("Repaint the hands"), "rest 400", "press @600,703", "key cmd+a", "key backspace", "type " + words, "show " + words, "say typed", *last, "rest 30000"]
        env = {**r.env(), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_DRIVE": "\n".join(lines), "BAUDE_WIRE_LOG": str(log)}
        p = subprocess.Popen(rig.boxed(r.root, [HERE / "desktop/baude"]), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
        said = []
        for line in p.stdout:
            said.append(line)
            if line.startswith("ok say") or "FAILED" in line:
                break
        t = time.monotonic()
        if way == "dock":
            subprocess.run([str(ask), str(p.pid)], check=True)
        elif way == "signal":
            p.terminate()
        try:
            p.communicate(timeout=20)
        except subprocess.TimeoutExpired:
            p.kill()
        took = time.monotonic() - t
        left = [x for x in subprocess.run(["/bin/ps", "-Axo", "pgid,pid,command"], capture_output=True, text=True).stdout.splitlines() if x.split()[0] == str(p.pid)]
        kept = (home / "drafts.json").read_text() if (home / "drafts.json").exists() else ""
        # (its host has it, for the person's other machines)
        host = any('"draft_save"' in l and words in l for l in log.read_text(errors="replace").splitlines())
        ok = p.returncode == 0 and took < 3 and not left and words in kept and host
        good = good and ok
        out.append(f"{way}: {took:.1f} s, code {p.returncode}, written down {words in kept}, sent to its host {host}, left {left}" + ("" if ok else "\n" + "".join(said[-12:])))
    print("      ", "\n       ".join(out))
    return good, ""


def asker():
    """What the Dock says to an app, to one of ours by its process id: quit; with a word after it, that its icon was pressed."""
    ask = HERE / ".tmp/dock-event"
    if not ask.exists():
        ask.parent.mkdir(exist_ok=True)
        subprocess.run(["clang", "-fobjc-arc", "-x", "objective-c", "-", "-framework", "Foundation", "-framework", "CoreServices", "-o", str(ask)], input=DOCK_EVENT, text=True, check=True)
    return ask


DOCK_EVENT = """#import <Foundation/Foundation.h>
#import <CoreServices/CoreServices.h>
int main(int n, char **v) { @autoreleasepool {
    NSAppleEventDescriptor *to = [NSAppleEventDescriptor descriptorWithProcessIdentifier:atoi(v[1])];
    NSAppleEventDescriptor *e = [NSAppleEventDescriptor appleEventWithEventClass:'aevt' eventID:(n > 2 ? 'rapp' : 'quit') targetDescriptor:to returnID:kAutoGenerateReturnID transactionID:kAnyTransactionID];
    NSError *x = nil;
    [e sendEventWithOptions:NSAppleEventSendNoReply timeout:5 error:&x];
    if (x) NSLog(@"%@", x);
    return x != nil;
} }"""


def windows(home):
    """Two windows, each where it was left, are there again; one off every screen is brought back on."""
    at = lambda: {w["n"]: [w[k] for k in "xywh"] for w in json.loads((home / "windows.json").read_text())["windows"]}
    a = run(["rest 500", "opened 1", "windows 2", "rest 900"], home)
    first = at()
    put = {"windows": [{"n": 1, "x": 90, "y": 130, "w": 800, "h": 560}, {"n": 2, "x": 140, "y": 160, "w": 700, "h": 500}, {"n": 3, "x": 90000, "y": 0, "w": 600, "h": 400}]}
    (home / "windows.json").write_text(json.dumps(put))
    b = run(["windows 3", "rest 900"], home)
    then = at()
    good = len(first) == 2 and first[1][2:] == first[2][2:] == [1100, 760] and first[1][:2] != first[2][:2]
    good = good and then[1] == [90, 130, 800, 560] and then[2] == [140, 160, 700, 500] and then[3][2:] == [600, 400] and then[3][0] < 20000
    return a[0] and b[0] and good, a[1] + b[1] + f"\n{first}\n{then}"


def closes(home):
    """The red button, pressed as AppKit has it: one of two windows goes and the other goes on, its answer too; the last goes out of sight and the app stays."""
    log = home / "wire.log"
    red = ['shell event {"kind":"light","x":26,"y":23}']
    ok, out = run(["see Search sessions", "rest 500", "opened 1", "windows 2", "rest 900", "window 1", "see Search sessions", *red, "rest 300", "window 0", "windows 1", *go("Repaint the hands"), "rest 400",
                   "press @600,703", "type goes on", "show goes on", "key cmd+a", "key backspace", "rest 100", *red, "rest 600", 'shell event {"kind":"showing"}', "rest 200", "say still here"], home, BAUDE_WIRE_LOG=str(log))
    left = len(json.loads((home / "windows.json").read_text())["windows"])
    return ok and "ok say still here" in out and left == 1 and "! showing 1 no" in log.read_text(errors="replace"), out[-1500:] + f"\n{left} kept"


def resize(home):
    """An edge of the window dragged, by AppKit's own loop: each size has a frame of its own, soon enough on the heaviest chats, what's read stays where
    it was, and an answer goes on meanwhile; as it does while a menu's open."""
    ev = lambda kind, x: 'shell event {"kind":"%s","x":%s,"y":400}' % (kind, x)
    out, good = [], True
    for chat in ("Ten thousand turns", "Forty columns, three hundred rows", "Messages taller than the window"):
        steps = [y for i in range(1, 41) for y in (ev("drag", 1511 - 9 * (i if i <= 20 else 40 - i)), "rest 16")]
        # (each from a home of its own: the last one's window is kept where it was)
        shutil.rmtree(home, ignore_errors=True)
        home.mkdir()
        ok, said = run(["resize 1512,900", "rest 300", *go(chat), "rest 1500", "wheel 3000", "rest 800", "say before", "rest 1", "sizes", ev("down", 1511.5), "rest 50", *steps, ev("up", 1511), "rest 400", "resize 1512,900", "rest 300",
                        "say after", "rest 1", "sizes"], home)
        n = [int(x) for x in re.findall(r"\d+", [x for x in said.splitlines() if x.startswith("sizes")][-1])] if ok else [0] * 5
        # (where it is from the end, as it was at the same width)
        place = [float(said.split("ok say " + w)[1].split("below ")[1].split()[0]) for w in ("before", "after")] if ok and "ok say after" in said else [0, 999]
        fine = ok and n[0] >= 35 and n[1] == 0 and n[2] / n[0] < 8000 and abs(place[0] - place[1]) <= 1
        good = good and fine
        out.append(f"{chat}: {n[0]} sizes, {n[1]} without a frame, {n[2] / max(n[0], 1) / 1000:.1f} ms of work each, {n[3] / 1000:.1f} the longest, {n[4] / 1000:.1f} the shortest, from the end {place}" + ("" if fine else "\n" + said[-400:]))
    # An answer that streams (12 words a second), while the edge is held and doesn't move, and while a loop like a menu's runs: as much of it comes on
    # screen as did before. (Each in a chat of its own: the first one's answer has the same words, and would be taken for the second's.)
    # (Its own words are counted: another part's draft in the box, or a turn still going on, would have something else follow what's sent.)
    answer = " ".join(fake_claude.words(100))
    for what, chat, first, last in (("edge held", "Nothing said yet", [ev("down", 1099.5), "rest 50", ev("drag", 1090)], [ev("up", 1090)]), ("menu open", "Repaint the hands", ['shell event {"kind":"loop","ms":3000}'], [])):
        shutil.rmtree(home, ignore_errors=True)
        home.mkdir()
        see = lambda n: ["drawn", f"say {n}<", "words", f"say >{n}"]
        at_rest(chat)
        ok, said = run([*go(chat), "rest 600", "press @600,703", "key cmd+a", "key backspace", "type SLOW 100", "key cmd+enter", "patience 10000", "show clock keeps", "patience 4000", *see(1), "rest 1500", *see(2), *first, "rest 100", *see(3), "rest 1500", *see(4), *last, "rest 1600"], home, BAUDE_WIRE_LOG=str(home / "log"))
        n = [int(x) for x in re.findall(r"^drawn (\d+)", said, re.M)]
        long = [len(os.path.commonprefix([x.rpartition("SLOW 100")[2], answer])) for x in re.findall(r"^ok say \d<\n(.*?)^>\d$", said, re.M | re.S)]
        over = what != "menu open" or "! loop over" in (home / "log").read_text(errors="replace")
        fine = ok and len(n) == len(long) == 4 and long[1] - long[0] > 40 and long[3] - long[2] >= (long[1] - long[0]) * 0.6 and n[3] - n[2] >= 8 and over
        good = good and fine
        out.append(f"{what}: letters of the answer {long}, frames {n}: before, 1.5 s on, in the loop, 1.5 s on" + ("" if fine else "\n" + said[-300:]))
    print("      ", "\n       ".join(out))
    return good, ""


def reopen(home):
    """The last window closed is only out of sight; its icon in the Dock pressed, it's back with what was typed, as is one that was minimised."""
    log, showing = home / "log", 'shell event {"kind":"showing"}'
    lines = [*go("Repaint the hands"), "rest 400", "press @600,703", "key cmd+a", "key backspace", "type still here", "show still here", showing, "close", "rest 600", showing, "say closed", "rest 3000", showing,
             "show still here", 'shell event {"kind":"minimised"}', "say small", "rest 3000"]
    r = rig.Rig()
    env = {**r.env(), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_DRIVE": "\n".join(lines), "BAUDE_WIRE_LOG": str(log)}
    p = subprocess.Popen(rig.boxed(r.root, [HERE / "desktop/baude"]), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    late = threading.Timer(60, p.kill)
    late.start()
    said = []
    for line in p.stdout:
        said.append(line)
        if line.startswith(("ok say closed", "ok say small")):
            subprocess.run([str(asker()), str(p.pid), "again"], check=True)
    p.wait()
    late.cancel()
    notes = log.read_text(errors="replace")
    seen = re.findall(r"! showing (.*)", notes)
    return p.returncode == 0 and "FAILED" not in "".join(said) and seen == ["1 yes", "1 no", "1 yes"] and "! back from the Dock" in notes, f"code {p.returncode}, {seen}\n" + "".join(said)[-1200:]


def zoomed(home):
    """A window zoomed and the app ended: started again it's zoomed, and zoomed once more it's as large as it was before."""
    kept = lambda: json.loads((home / "windows.json").read_text())["windows"][0]
    size = lambda w: (w["x"], w["y"], w["w"], w["h"])
    see, out, good = ["see Search sessions", "rest 700"], [], True
    zoom = ['shell event {"kind":"zoom"}', "rest 1500"]
    seen = []
    for name, lines in (("as it was", []), ("zoomed", zoom), ("started again", ["rest 1500"]), ("zoomed back", zoom)):
        ok, said = run([*see, *lines, f"shot {home}/{len(seen)}.png", "rest 700"], home)
        w = kept()
        wide = struct.unpack(">I", (home / f"{len(seen)}.png").read_bytes()[16:20])[0]
        seen.append((size(w), w["zoomed"], wide))
        good = good and ok
        out.append(f"{name}: kept {size(w)}, zoomed {w['zoomed']}, drawn {wide} wide" + ("" if ok else "\n" + said[-600:]))
    a, b, c, d = seen
    good = good and [x[1] for x in seen] == [False, True, True, False] and a[0] == b[0] == c[0] == d[0] and b[2] == c[2] > a[2] == d[2]
    print("      ", "\n       ".join(out))
    return good, ""


def screen(home):
    """Carried to a screen of half the scale and back, the window's as large as it was, drawn anew for that screen's pixels."""
    a, b, c = (home / f"{x}.png" for x in "abc")
    at = lambda n: 'shell event {"kind":"screen","scale":%s}' % n
    ok, out = run([*go("Repaint the hands"), "rest 800", at(2), "rest 500", f"shot {a}", at(1), "rest 500", "show Repaint the hands", f"shot {b}", at(2), "rest 500", f"shot {c}"], home)
    size = [struct.unpack(">II", x.read_bytes()[16:24]) if x.exists() else None for x in (a, b, c)]
    print("       pixels:", *size)
    return ok and size == [(2200, 1520), (1100, 760), (2200, 1520)], out[-1200:] + f"\n{size}"


class Between:
    """Between the app and the rig's host, to say or lose what a test wants."""

    def __init__(self, to):
        self.dir = tempfile.mkdtemp(prefix="bb-mac-", dir="/tmp")
        self.to, self.now, self.came = to, None, 0
        self.s = socket.socket(socket.AF_UNIX)
        self.s.bind(self.dir + "/host.sock")
        self.s.listen(8)
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                a = self.s.accept()[0]
            except OSError:
                return
            b = socket.socket(socket.AF_UNIX)
            try:
                b.connect(self.to)
            except OSError:                     # (nobody there: hung up on)
                a.close()
                continue
            self.came += 1
            self.now = (a, b, threading.Lock())
            threading.Thread(target=self.pass_on, args=(a, b, None), daemon=True).start()
            threading.Thread(target=self.pass_on, args=(b, a, self.now[2]), daemon=True).start()

    def pass_on(self, a, b, lock):
        try:
            for line in a.makefile("rb"):
                with lock or contextlib.nullcontext():
                    b.sendall(line)
        except OSError:
            pass
        for x in (a, b):
            with contextlib.suppress(OSError):
                x.shutdown(socket.SHUT_RDWR)

    def say(self, line):
        with self.now[2]:
            self.now[0].sendall(line + b"\n")

    def cut(self):
        for x in self.now[:2]:
            with contextlib.suppress(OSError):
                x.shutdown(socket.SHUT_RDWR)

    def close(self):
        self.s.close()
        shutil.rmtree(self.dir, ignore_errors=True)


def wire(home):
    """A message of 50 MB holds up nobody typing; a cut connection is made again at once when the Mac wakes; everything said is in the log."""
    b = Between(rig.Rig().d["sockets"]["workshop"])
    log = home / "wire.log"
    big = json.dumps({"op": "something", "session": "x", "body": {"text": "é\n" * 100, "data": "A" * 50_000_000}}).encode()
    threading.Timer(3.0, lambda: b.say(big)).start()
    threading.Timer(8.0, b.cut).start()
    ok, out = run(["rest 2000", "longest", "rest 4500", "longest", "rest 3000", "shell woke", "rest 1000"], home, BAUDE_RUNTIME_DIR=b.dir, BAUDE_WIRE_LOG=str(log))
    b.close()
    n = [int(x) for x in re.findall(r", (\d+) us of work", out)]
    said = log.read_text() if log.exists() else ""
    return ok and len(n) == 2 and n[1] < 40000 and b.came >= 2 and "bytes)" in said, f"{out}\n{n} us, joined {b.came} times\n{said[-300:]}"


def png(path, w, h, noise=False):
    row = lambda: b"\0" + (os.urandom(w * 3) if noise else b"\x20\x80\xc0" * w)
    part = lambda kind, d: struct.pack(">I", len(d)) + kind + d + struct.pack(">I", zlib.crc32(kind + d))
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(b"".join(row() for _ in range(h)), 1)) + part(b"IEND", b""))
    return path


def editor(home):
    """A file opens at its line in the editor Settings names, else $VISUAL's or $EDITOR's if it's one with a window, else VS Code; with none, in what opens such files."""
    at, file = home / "bin", home / "a b.py"
    at.mkdir()
    file.write_text("one\ntwo\n")
    for name in ("code", "zed", "kate", "mine"):
        (at / name).write_text(f'#!/bin/sh\necho "{name}" "$@" > "{home}/$BAUDE_SAID"\n')
        (at / name).chmod(0o755)
    (home / "none").mkdir()
    ok, out = True, []
    for n, (argv, line, path, more, want) in enumerate((
            ([str(at / "mine"), "--at", "2", str(file)], 2, "none", {}, f"mine --at 2 {file}"), ([], 2, "bin", {"VISUAL": "zed", "EDITOR": "kate"}, f"zed {file}:2"),
            ([], 2, "bin", {"VISUAL": "vim", "EDITOR": "kate -n"}, f"kate -n +2 {file}"), ([], 2, "bin", {"EDITOR": "vim"}, f"code -g {file}:2"),
            ([], 0, "bin", {}, f"code {file}"), ([], 2, "none", {}, None), (["gone"], 2, "bin", {}, None))):
        env = {"VISUAL": "", "EDITOR": "", "PATH": f"{home / path}:/usr/bin:/bin", "BAUDE_SAID": f"said-{n}", "BAUDE_WIRE_LOG": str(home / f"wire-{n}"), **more}
        did, words = run(["rest 200", "call Run " + json.dumps({"argv": argv, "file": str(file), "line": line}), "answered " + ('"code":0' if want else ""), "rest 200"], home / f"h{n}", **env)
        said = home / f"said-{n}"
        got = said.read_text().strip() if said.exists() else None
        good = did and got == want and (want is not None or "! url file://" in (home / f"wire-{n}").read_text())
        ok = ok and good
        out.append(f"{'ok ' if good else 'BAD'} {n}: {got} (wanted {want})" + ("" if good else "\n" + words[-600:]))
    return ok, "\n".join(out)


def attach(home):
    """What goes with a message: small pictures as they are, big ones scaled, kinds Claude doesn't take made PNG, noise JPEG, a PDF kept, the rest a path."""
    files = home / "files"
    files.mkdir()
    small, big, noise = png(files / "small.png", 40, 20), png(files / "big.png", 3000, 1500), png(files / "noise.png", 1800, 1700, True)
    for kind in ("heic", "tiff"):
        subprocess.run(["sips", "-s", "format", kind, str(small), "--out", str(files / f"small.{kind}")], check=True, capture_output=True)
    turned = files / "turned.jpg"
    subprocess.run(["sips", "-s", "format", "jpeg", str(small), "--out", str(turned)], check=True, capture_output=True)
    j = turned.read_bytes()
    exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0"
    turned.write_bytes(j[:2] + b"\xff\xe1" + struct.pack(">H", len(exif) + 2) + exif + j[2:])
    (files / "a.pdf").write_bytes(b"%PDF-1.4\n%%EOF")
    (files / "a.txt").write_text("words")
    b64 = lambda p: base64.b64encode(p.read_bytes()).decode()
    lines = ["rest 200"]
    def want(call, *all):
        lines.append(call)
        lines.extend("answered " + x for x in all)
    read = lambda p: "call Read " + json.dumps({"path": str(files / p), "attach": True})
    want(read("small.png"), '"media":"image/png"', b64(small), '"w":40', '"small"', '"name":"small.png"')
    want(read("big.png"), '"media":"image/png"', '"w":1568', '"h":784')
    want(read("noise.png"), '"media":"image/jpeg"', '"w":1568', '"h":1481')
    want(read("small.heic"), '"media":"image/png"', '"w":40')
    want(read("small.tiff"), '"media":"image/png"', '"w":40')
    want(read("turned.jpg"), '"media":"image/jpeg"', '"w":20', '"h":40')
    want(read("a.pdf"), '"media":"application/pdf"', b64(files / "a.pdf"))
    want(read("a.txt"), '"media":""')
    want(read(""), '"media":""')
    want(read("none"), "refused")
    want("call Clip " + json.dumps({"png": str(big)}), "{}")
    want("call Paste", '"picture"', '"w":1568', '"media":"image/png"')
    want("call Clip " + json.dumps({"png": str(small), "text": "said"}), "{}")
    want("call Paste", '"text":"said"')
    ok, out = run(lines, home)
    return ok and '"picture"' not in out.split("said")[-1], out


def ime(home):
    """What an input method, the accents under a held key and dictation do, through the Mac's own text input: composed, given up, put in another's place."""
    log = pathlib.Path(home) / "ime.log"
    do = lambda **d: ["shell ime " + json.dumps(d, ensure_ascii=False), "rest 80", "shell ime {}"]
    ok, out = run([*go("Repaint the hands"), "rest 700", "press @600,703", "key cmd+a", "key backspace", "type one", "key space", "rest 80",
                   *do(mark="ni"), *do(mark="你好"), *do(insert="你好"), "type e", "rest 80", *do(insert="é", instead=[1, 1]), *do(mark="ko"), *do(end=True),
                   "key cmd+z", "key cmd+z", "rest 80", *do(insert="long " * 500), "key cmd+a", "key backspace", "rest 600"], home, BAUDE_WIRE_LOG=str(log))
    said = re.findall(r"ime: picked \{(\d+), 0\} marked \{(\d+), (\d+)\} round \[(.*?)\] at (\d+)", log.read_text())
    rows = [(int(p), int(n), t) for p, _, n, t, _ in said][1::2]
    want = [(6, 2, "one ni"), (6, 2, "one 你好"), (6, 0, "one 你好"), (7, 0, "one 你好é"), (9, 2, "one 你好éko"), (9, 0, "one 你好éko")]
    long = rows[-1] if rows else (0, 0, "")
    good = rows[:len(want)] == want and long[2].endswith("long " * 200)
    # (the candidates are put at the caret, which moves on with what's composed)
    good = good and int(said[3][4]) > int(said[2][4])
    return ok and good, "" if good else f"{rows[:len(want)]}\n{long[:2]} {len(long[2])}\n{out[-600:]}"


def insert(home):
    """Shift+Insert (the key a Mac calls Help) puts what's copied in the box, as the key itself comes from the Mac; without Shift it does nothing."""
    key = lambda mods: ['shell event ' + json.dumps({"kind": "key", "chars": "\uf746", "code": 114, "mods": mods}), "rest 500"]
    return run([*go("Repaint the hands"), "rest 700", "press @600,703", "key cmd+a", "key backspace", "call Clip " + json.dumps({"text": "a tin lantern"}), "answered {}", *key(0),
                "gone a tin lantern", *key(2), "see a tin lantern", "key cmd+a", "key backspace", "rest 600"], home)


PAGE = """<!doctype html><title>One page</title><link rel=icon href="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'/>">
<body style="background:#0a5;color:#fff;font:30px sans-serif;margin:0"><p>hello page</p><button onclick="alert('hi there')">b</button>
<a id=d download="f.txt" href="data:text/plain,abc">dl</a></body>"""


def web(home):
    """A page over a part of the window: loads, says what changes, runs script, is pictured alone and with the window, found in, zoomed, resized with
    the drawing, its dialogs answered, its downloads saved, printed to PDF, a failed load told."""
    page, out_dir = home / "page.html", home / "saved"
    page.write_text(PAGE)
    out_dir.mkdir()
    js = lambda do, **k: "call Web " + json.dumps({"do": do, "id": 1, **k})
    script = lambda code: js("eval", code=code)
    ok, out = run([
        "rest 300", js("open", url=str(page), profile="none"), "answered {}", "page 300,100,500,400", "rest 1200",
        script("return [document.title, innerWidth, innerHeight, await new Promise(r => setTimeout(() => r(5), 20))]"), "answered 500",
        js("shot", path=str(home / "page.png")), "answered page.png",
        "call Shot " + json.dumps({"path": str(home / "both.png")}), "answered both.png",
        "page 200,60,700,500", "rest 200", script("return innerWidth"), "answered 700",
        js("find", text="hello"), "answered true", js("find", text="nope"), "answered false",
        js("zoom", level=2), "answered {}", script("return innerWidth"), "answered 350",
        script("setTimeout(() => document.querySelector('button').click(), 10); return 1"), "answered 1", "rest 300",
        js("reply", ask=1, ok=True), "answered {}", script("document.getElementById('d').click(); return 2"), "answered 2", "rest 500",
        script("throw new Error('bad thing')"), "answered bad thing",
        js("pdf", path=str(home / "p.pdf")), "answered p.pdf",
        js("load", url="https://127.0.0.1:1/"), "rest 600", js("close"), "answered {}"], home, BAUDE_SAVE=str(out_dir))
    told = all(x in out for x in ("One page", "hi there"))
    saved = [f.read_text() for f in out_dir.iterdir()] == ["abc"]
    return ok and told and saved and (home / "p.pdf").read_bytes()[:4] == b"%PDF", out


def panel(home):
    """The Browser page beside a chat whose Claude is at it: the page's own picture is there, drawn by the system, under the Bot's glow and pointer.
    Its pictures, dark then light, are .tmp/shots/panel-*.png."""
    shots, title = HERE / ".tmp/shots", reference.titles(rig.Rig())["rest-1"]
    shots.mkdir(parents=True, exist_ok=True)
    good, said = True, ""
    for look in ("dark", "light"):
        path = shots / f"panel-{look}.png"
        path.unlink(missing_ok=True)
        (home / look).mkdir()
        ok, out = run([*go(title), "rest 600", "key ctrl+opt+b", "rest 800", "press Browser", "see Reload", "press Message", "type BROWSE 5", "key cmd+enter", "rest 5000",
                       "call Shot " + json.dumps({"path": str(path)}), f"answered {path.name}", "rest 5000"], home / look, BAUDE_LOOK=look, s=90)
        good, said = good and ok and path.exists(), said + out[-900:]
    return good, said


def services(home):
    """Everything asked of the Mac by its name, none of it the person's: their clipboard, apps, Dock and notifications aren't touched."""
    pick = home / "picked.txt"
    pick.write_text("x")
    call = lambda what, *answers, **d: [f"call {what} {json.dumps(d)}"] + [f"answered {a}" for a in answers]
    ok, out = run([
        "rest 200", *call("Clip", "{}", text="plain", html="<b>rich</b>"), "call Paste", "answered <b>rich</b>", "call Copy only text", "copied only text",
        *call("Keep", "{}", name="a/b.json", text='kept "this"'), *call("Kept", "kept", "this", name="a/b.json"), *call("Kept", "refused", name="../x"),
        *call("Read", '"size"', path="/etc/shells", most=10), *call("Read", '"there":false', path="/nowhere", look=True), *call("Read", '"folder":true', path="/etc", look=True),
        *call("Run", '"code":3', argv=["sh", "-c", "cat; echo err >&2; pwd; exit 3"], cwd="/tmp", stdin="in\n"), *call("Run", "refused", argv=["nosuchthing"]),
        *call("Pick", "picked.txt", many=True), *call("Save", "x.txt", name="x.txt", text="saved"),
        "call Url https://example.com/a b", "answered {}", "call Url javascript:1", "answered refused", "call Reveal /etc/hosts", "answered {}",
        *call("Look", "{}", dark=False, scale=1.0), *call("Font", "{}", family="Fira Code"), "rest 300", *call("Play", "{}", id="p", stop=True),
    ], home, BAUDE_PICK=str(pick), BAUDE_SAVE=str(home))
    return ok and (home / "x.txt").read_text() == "saved" and (home / "a/b.json").stat().st_mode & 0o777 == 0o600, out


def starts(home):
    """Its window's first frame, of the app as it's given out where it's been bundled, within 300 ms of it being opened: the best of several."""
    app = HERE / "out/Baude Blood.app/Contents/MacOS/Baude Blood"
    app = app if app.exists() else HERE / "desktop/baude"
    env = {**rig.Rig().env(), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_DRIVE": "first\nsee New"}
    took = []
    for _ in range(8):
        t = time.monotonic()
        p = subprocess.Popen([str(app)], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        n = []
        for line in p.stdout:
            if line.startswith("ok "):
                n.append(round((time.monotonic() - t) * 1000))
        p.wait()
        took.append(n)
    print("      ", app.name, "first frame, then its list:", took)
    return all(len(n) == 2 for n in took) and min(n[0] for n in took) < 300, str(took)


def events(home):
    """What a hand does, as the Mac tells the app itself of it: a mouse's back button, two fingers sideways, the strip at the top dragged and pressed twice,
    a chord, a press on a row, the same with the window drawn larger."""
    log = home / "wire.log"
    e = lambda **k: "shell event " + json.dumps(k)
    drag = [e(kind="down", x=400, y=20), "rest 120", e(kind="drag", x=430, y=40), "rest 60", e(kind="up", x=430, y=40), "rest 60"]
    ok, out = run([
        "see Juniper", "rest 700", e(kind="down", button=3, x=600, y=300), e(kind="up", button=3, x=600, y=300), "rest 100", "say == swipe",
        e(kind="scroll", x=600, y=300, phase=1)] + [e(kind="scroll", x=600, y=300, phase=2, dx=20)] * 8 + [e(kind="scroll", x=600, y=300, phase=4), "rest 100", *drag,
        "say == files", e(kind="files", x=600, y=300, paths=["/etc/hosts", "/etc"]), "rest 100",
        e(kind="down", x=400, y=20), e(kind="up", x=400, y=20), "rest 60", e(kind="down", x=400, y=20, clicks=2), e(kind="up", x=400, y=20, clicks=2),
        e(kind="key", chars="b", code=11, mods=1), "gone Juniper", e(kind="key", chars="b", code=11, mods=1), "see Juniper", "rest 700",
        'call Look {"scale":1.25}', "rest 400", "say == larger", e(kind="down", button=4, x=500, y=200), e(kind="up", button=4, x=500, y=200),
        e(kind="scroll", x=500, y=200, phase=1)] + [e(kind="scroll", x=500, y=200, phase=2, dx=20)] * 8 + [e(kind="scroll", x=500, y=200, phase=4), "rest 100"], home, BAUDE_WIRE_LOG=str(log))
    said = log.read_text()
    rest = out.split("== swipe")[-1].split("== larger")[0]
    larger = out.split("== larger")[-1]
    told = lambda s, **k: any(all(json.loads(x)[a] == b for a, b in k.items()) for x in re.findall(r"^  go (.*)", s, re.M))
    good = "! button back" in said and "! button forward" in said and told(rest, way="back", by="swipe", x=600, y=300) and told(larger, way="back", x=500, y=200)
    files = [json.loads(x) for x in re.findall(r"^  files (.*)", out, re.M)]
    good = good and [f["do"] for f in files] == ["over", "over", "drop"] and [x["folder"] for x in files[-1]["files"]] == [False, True] and files[-1]["x"] == 600
    return ok and good and "! window dragged" in said and "! title pressed twice" in said, out[-2500:]


def sound(home):
    """Played with no volume, and a made-up note for a microphone: a file, a piece at a time, stopped, and what's heard."""
    raw = b"\0\0" * 4800
    f = home / "quiet.wav"
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1), w.setsampwidth(2), w.setframerate(16000), w.writeframes(raw * 2)
    play = lambda **d: "call Play " + json.dumps(d)
    pcm = base64.b64encode(raw).decode()
    ok, out = run(["rest 200", play(id="whole", file=str(f)), 'answered "length":0.5', "rest 1500", play(id="live", rate=24000, pcm=pcm), "answered {}", play(id="live", rate=24000, pcm=pcm, end=True),
                   "answered {}", "rest 1200", play(id="cut", file=str(f)), "rest 100", play(id="cut", stop=True), "rest 200", play(id="none", file="/nowhere.wav"), "answered refused",
                   'call Mic {"on":true,"rate":16000}', "answered {}", "rest 400", 'call Mic {"on":false}', "answered {}"], home)
    over = [json.loads(x)["id"] for x in re.findall(r"^  played (.*)", out, re.M)]
    return ok and over == ["whole", "live", "cut"] and len(re.findall(r"^  sound ", out, re.M)) == 25 and '  playing {' in out, f"{out[-2500:]}\n{over}"


def notified(home):
    """A notification pressed shows its chat, with the keys in its message box."""
    h = rig.Rig().host()
    chat = next(c for c in h.chats().values() if c["title"] == "Repaint the hands")
    h.close()
    ok, out = run(["see Juniper", "rest 300", "shell opened " + json.dumps({"host": "here", "id": chat["id"]}), "rest 600", "type written at once", "rest 300", "list"], home)
    return ok and "text field, written at once" in out, out[-2500:]


def told(home):
    """A chat whose turn ends while another app's in front is told, once; looked at, nothing is, and what was told goes."""
    log = home / "told.log"
    h = rig.Rig().host()
    chat = next(c for c in h.chats().values() if c["title"] == "Repaint the hands")
    seen = lambda: [l.split("! notify ", 1)[1] for l in log.read_text(errors="replace").splitlines() if "! notify " in l] if log.exists() else []
    ask = lambda text: ["key cmd+a", "key backspace", "type " + text, "key cmd+enter", "rest 300"]
    ok, out = run([*go("Repaint the hands"), "rest 700", "press @600,703", *ask("SLOW 10"), "rest 2500", "say seen", *ask("SLOW 40"),
                   'call looked {"on":false}', "rest 9000", 'call looked {"on":true}', "rest 500"], home, BAUDE_WIRE_LOG=str(log))
    h.close()
    n = seen()
    lines = log.read_text(errors="replace").splitlines()
    at = [i for i, l in enumerate(lines) if "! notify " in l] or [0]
    # (its end is seen when it's looked at again, not before; then what was told is taken back)
    after = [l for l in lines[at[0]:] if '"op":"seen"' in l and chat["id"] in l]
    back = [l for l in lines[at[0]:] if "! unnotify " in l]
    away = float(after[0].split()[0]) - float(lines[at[0]].split()[0]) if after else 0
    return ok and len(n) == 1 and n[0].startswith("Repaint the hands | ") and len(after) == len(back) == 1 and away > 1, f"{n} {after} {back}\n{out[-1500:]}"


def menu(home):
    """The item in the menu bar, as our own host says it, drawn to a picture and never shown: its sessions; one picked comes up in the app; and Quit, with
    what's left counted, ends the host and the item's program."""
    import host
    made = rig.template(True)
    info = json.loads((made / "template.json").read_text())
    ours = pathlib.Path(os.environ.get("BAUDE_DAEMON") or HERE / ".tmp/baude-daemon")
    side = host.Side("ours", ours, made, info, BAUDE_MENU_PICTURE="ROOT/menu.png")
    says = lambda: (side.root / "menu.png.txt").read_text() if (side.root / "menu.png.txt").exists() else ""
    def pick(what):
        (side.root / "pick").write_text(what)
        (side.root / "pick").rename(side.root / "menu.png.pick")
    until = lambda there, what: rig.wait(there, what, 15)
    out = []
    try:
        until(lambda: ", none running" in says(), "the item, idle")
        for chat in ("plain-0", "plain-1"):
            side.first.ask({"op": "input", "session": info["ids"][chat], "msg": {"type": "user", "message": {"role": "user", "content": "SILENT 60"}}})
        until(lambda: "Baude · 2 working" in says(), "two at work")
        out.append(says())
        keep = HERE / "out/menu.png"
        keep.parent.mkdir(exist_ok=True)
        shutil.copy(side.root / "menu.png", keep)
        row = [l.strip() for l in says().splitlines() if l.startswith("  ")][-1]
        log = home / "wire.log"
        env = {**side.env, "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_WIRE_LOG": str(log), "BAUDE_DRIVE": "\n".join(["see Search sessions", "rest 500", "say up", "rest 3000", "words"])}
        p = subprocess.Popen(rig.boxed(side.root, [HERE / "desktop/baude"]), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        try:
            for line in p.stdout:
                out.append(line)
                if "ok say up" in line:
                    pick(row)
            p.wait(20)
        finally:
            if p.poll() is None:
                p.kill()
        said = log.read_text(errors="replace")
        asked = re.search(r'"op":"show_chat","session":"([^"]+)"', said)
        came = bool(asked) and f'"op":"attach"' in said and said.rindex(f'"session":"{asked[1]}"') > asked.start()
        pick("Quit Baude's Host Process")
        told = side.first.told(5)
        left = [(m["left"], m["procs"]) for m in told if m.get("op") == "stopping"]
        code = side.p.wait(8 * rig.longer())      # (its agents are gone at once: it doesn't wait for whatever else it was at)
        gone = not subprocess.run(["/usr/bin/pgrep", "-f", str(side.root) + "/menu.png"], capture_output=True).stdout
        out.append(f"\npicked {row!r}: asked {bool(asked)}, came {came}; left {left}, ended {code}, its item's program gone {gone}\n{says()}")
        good = came and left and left[0] == (2, 2) and left[-1] == (0, 2) and code == 0 and gone and says().startswith("Baude · stopping")
    finally:
        side.end()
        shutil.rmtree(side.root, ignore_errors=True)
    return good and not p.returncode, "".join(out)


def bundle(at, version, commit, said, release="", ident="dev.baude.Made", folder="/made/up", program=None):
    """A made-up app: this program (or `program`) in a bundle of that version, sealed by nobody."""
    import plistlib
    app = at / "Made Up.app"
    (app / "Contents/MacOS").mkdir(parents=True)
    shutil.copy(program or HERE / "desktop/baude", app / "Contents/MacOS/Made Up")
    (app / "Contents/Resources").mkdir()
    (app / "Contents/Resources/said.txt").write_text(said)
    shutil.copy(HERE / "look/icons.ttf", app / "Contents/Resources/icons.ttf")
    shutil.copytree(HERE / "desktop/logos", app / "Contents/Resources/logos")
    icons = at / "icon.iconset"
    icons.mkdir()
    shutil.copy(HERE / "desktop/icon.png", icons / "icon_512x512@2x.png")
    subprocess.run(["/usr/bin/iconutil", "-c", "icns", icons, "-o", app / "Contents/Resources/icon.icns"], check=True, capture_output=True)
    shutil.rmtree(icons)
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps({"CFBundleExecutable": "Made Up", "CFBundleIdentifier": ident, "CFBundleName": "Made Up", "CFBundlePackageType": "APPL", "CFBundleVersion": version,
                                                             "BaudeCommit": commit, "BaudeRelease": release, "BaudeCheckout": "" if release else str(folder), "NSAppTransportSecurity": {"NSAllowsLocalNetworking": True}}))
    subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", "--identifier", ident, app], check=True, capture_output=True)
    return app


def was_opened(home):
    """What was opened as the app went: by a script that waits for it to be gone first."""
    until = time.time() + 5
    while time.time() < until and not (home / "opened").exists():
        time.sleep(0.05)
    return (home / "opened").read_text() if (home / "opened").exists() else ""


# Settings' General, at the rows of the build that runs.
BUILD = ["key cmd+,", "see General", "press General", "see Wrap long lines", "scroll Wrap long lines 0,-260", "rest 300"]


def stand_in(r, home):
    """An `open` of this part's own, found before any other: it only writes down what it was asked to open."""
    at = home / "bin/open"
    at.parent.mkdir()
    at.write_text(f"#!/bin/sh\necho \"$@\" >> {home}/opened\n")
    at.chmod(0o755)
    return {**r.env(), "PATH": f"{at.parent}:{r.env()['PATH']}"}


def updates(home):
    """The app put in its own place by a newer one, from a feed made up on 127.0.0.1 and in a made-up folder. Nothing's asked for with no feed set. One signed by another,
    changed on its way, or another app altogether is refused and said, and the app's as it was; the right one waits for Restart & Update, takes its place, and says so as it starts."""
    import hashlib, http.server
    log, asked, served = home / "log", [], {}

    class Feed(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            asked.append(self.path)
            body = served.get(self.path)
            self.send_response(200 if body is not None else 404)
            self.send_header("Content-Length", str(len(body or b"")))
            self.end_headers()
            self.wfile.write(body or b"")

        def log_message(self, *_): pass

    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Feed)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    feed = f"http://127.0.0.1:{web.server_address[1]}/apps.json"
    seed, other, tick = b"made up for tests, never a key.."[:32], b"somebody else's, made up too...."[:32], "aarch64-apple-darwin" if os.uname().machine == "arm64" else "x86_64-apple-darwin"
    key = base64.b64encode(signed(seed, b"")[0]).decode()
    r = rig.Rig()
    apps = home / "apps"
    here = bundle(home / "place", "20260101.0900", "a" * 40, "old")
    base_env = stand_in(r, home)

    def package(version, by=seed, **more):
        which = more.pop("which", "baude-blood")
        if which == "baude-blood": served.clear()
        at = home / ("new-0" if which == "baude-blood" else which)
        shutil.rmtree(at, ignore_errors=True)
        app = bundle(at, version, more.pop("commit", "b" * 40), "new", "1.2.0", more.pop("ident", "dev.baude.Made"))
        if more.get("broken"): (app / "Contents/Resources/said.txt").write_text("changed after sealing")
        subprocess.run(["/usr/bin/ditto", "-c", "-k", "--keepParent", app, at / "app.zip"], check=True)
        raw = (at / "app.zip").read_bytes()
        p = {"app": which, "target": tick, "versionCode": int(version.replace(".", "")), "versionName": "1.2.0", "file": f"{at.name}.zip", "size": len(raw), "sha256": hashlib.sha256(raw).hexdigest(),
             "commit": "b" * 40, "publishedAt": "2026-12-25T09:00:00Z", "releaseUrl": "", "notes": "Clocks strike on the hour."}
        text = "\n".join(["baude app 1", *(str(p[k]) for k in ("app", "target", "versionCode", "versionName", "file", "size", "sha256", "commit", "publishedAt", "releaseUrl", "notes"))])
        p["sig"] = base64.b64encode(signed(by, text.encode())[1]).decode()
        served["/" + p["file"]] = more.get("sent", lambda b: b)(raw)
        previous = json.loads(served.get("/apps.json", b'{"apps":[]}'))["apps"]
        served["/apps.json"] = json.dumps({"apps": previous + [p]}).encode()

    def companion(name, by=seed, **more):
        ident = f"dev.baude.{name}.Blood"
        path = here.parent / f"{name} Blood.app"
        if not path.exists():
            bundle(home / ("old-" + name), "20260101.0900", "a" * 40, "old", ident=ident, program="/bin/sleep").rename(path)
        package("20261225.0900", by, which=name.lower() + "-blood", ident=ident, **more)
        return path

    def go(lines, app=here):
        env = {**base_env, "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_APPS_DIR": str(apps), "BAUDE_FONTS": str(HERE / "desktop/fonts"), "BAUDE_WIRE_LOG": str(log), "BAUDE_DRIVE": "\n".join(["patience 25000", "see Search sessions", *lines])}
        p = subprocess.Popen(rig.boxed(r.root, [app / "Contents/MacOS/Made Up"]), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        try:
            out = p.communicate(timeout=60)[0]
        except subprocess.TimeoutExpired:
            p.kill()
            out = p.communicate()[0] + "\nFAILED: still running"
        return "FAILED" not in out and p.returncode == 0, out

    said = lambda app: (app / "Contents/Resources/said.txt").read_text()
    good, out = True, []

    def check(name, ok, more=""):
        nonlocal good
        good = good and bool(ok)
        out.append(f"{name}: {'ok' if ok else 'FAILED ' + str(more)[-1800:]}")

    try:
        package("20261225.0900")
        ok, x = go(["rest 1500"])
        check("no feed set, nothing asked", ok and not asked, (asked, x))
        (home / "settings.json").write_text(json.dumps({"update_feed": {"url": feed, "key": key}}))
        for name, words, more in (("signed by another", "signed with another key", {"by": other}), ("changed on its way", "didn't download whole", {"sent": lambda b: b[:-9] + b"madeup..."}),
                                  ("another app's", "isn't a build of this app", {"ident": "dev.baude.Else"})):
            package("20261225.0900", **more)
            asked.clear()
            # (changed on its way, it's tried again quietly unless a person asked)
            ok, x = go([*BUILD, "see Check for Updates", "lack Checking", "press Check for Updates", f"show {words}", "lack Checking", "key escape", "rest 500", "show Retry", "lack Update to 1.2.0", "words"])
            check(name + ", why said and Retry with it", ok and words in x and said(here) == "old" and not (home / "opened").exists(), (asked, x))
            check(name + ", its package fetched only if the feed's signed", ("/new-0.zip" in asked) == ("by" not in more), asked)
        package("20261225.0900")
        record = companion("Record")
        emission = companion("Emission", other)
        shots = HERE / "out"
        shots.mkdir(exist_ok=True)
        ok, x = go(["see Update", f"shot {shots}/update-bar.png", "press Update", "see Restart & Update", "rest 400", f"shot {shots}/update-ask.png", f"show {'a' * 7}", "show 1.2.0", f"show {'b' * 7}", "show Clocks strike on the hour.", "see Later", "press Later", "rest 300", "say later",
                    *BUILD, "see Update to 1.2.0", "rest 300", f"shot {shots}/update-general.png", "key escape", "rest 300"])
        check("offered, and Later leaves it", ok and said(here) == "old" and not (home / "opened").exists(), x)
        ok, x = go(["see Update", "press Update", "see Restart & Update", "press Restart & Update", "rest 25000"])
        check("Record replaced before restart, bad signature left alone", said(record) == "new" and said(apps / "baude-blood/Record/before/Made Up.app") == "old" and said(emission) == "old" and "/emission-blood.zip" not in asked, (asked, x))
        package("20261225.0900")
        companion("Emission")
        begun = was_opened(home)
        whole = not subprocess.run(["/usr/bin/codesign", "--verify", "--strict", here], capture_output=True).returncode
        check("in its place, whole, the old one kept, opened again", said(here) == "new" and whole and said(apps / "baude-blood/before/Made Up.app") == "old" and begun.strip().endswith("/place/Made Up.app"), (begun, os.listdir(apps / "baude-blood"), x))
        ok, x = go(["show Updated Baude to 1.2.0", *BUILD, "show Up to date", "rest 1800", "words"])
        check("says so as it starts, and is up to date", ok, x)
        check("next start catches up Emission", said(emission) == "new", asked)
        package("20261225.0900", which="multiplex-blood", ident="dev.baude.Multiplex.Blood")
        ok, x = go(["rest 1200"])
        check("absent companion never fetched or added", ok and "/multiplex-blood.zip" not in asked and not (here.parent / "Multiplex Blood.app").exists(), (asked, x))
        package("20261225.0900")
        multiplex = companion("Multiplex", broken=True)
        ok, x = go(["rest 2400"])
        check("signed archive with broken seal refused", ok and said(multiplex) == "old" and "/multiplex-blood.zip" in asked, (asked, x))
        package("20261225.0900")
        companion("Multiplex")
        blocked = apps / "baude-blood/Multiplex"
        base_env["BAUDE_TEST_FULL"] = "1"
        ok, x = go(["rest 1200", "words"])
        check("no space, old copy intact", ok and "Couldn't update" in x and said(multiplex) == "old", x)
        del base_env["BAUDE_TEST_FULL"]
        with subprocess.Popen([multiplex / "Contents/MacOS/Made Up", "7"]) as live:
            ok, x = go(["rest 2000"])
            check("live program left in place", ok and live.poll() is None and said(multiplex) == "old" and (blocked / "pending.zip").exists(), (asked, x))
            count = asked.count("/multiplex-blood.zip")
            ok, x = go(["rest 12500"])
            check("after quit, staged package used once", ok and said(multiplex) == "new" and asked.count("/multiplex-blood.zip") == count, (asked, x))
        # (made after what's offered, or from the same commit: it has it already)
        for name, code, commit in (("a build made after it is offered nothing", "20270101.0900", "c" * 40), ("nor one of its own commit", "20260101.0900", "b" * 40)):
            later = bundle(home / name.split()[1], code, commit, "old")
            ok, x = go(["see Search sessions", *BUILD, "press Check for Updates", "show Up to date", "key escape", "rest 300", "lack Update to 1.2.0"], app=later)
            check(name, ok, x)
    finally:
        web.shutdown()
    print("      ", "\n       ".join(out))
    return good, ""


def rebuilt(home):
    """Restart on binary change: the program's file written anew, the app starts again by itself once nobody has touched it a while, and not before. And Show in Applications
    puts a small app that opens it in a made-up Applications, and takes it away; one that isn't ours is left."""
    r = rig.Rig()
    here = bundle(home / "place", "20260101.0900", "a" * 40, "old")
    apps = home / "Applications"
    (home / "settings.json").write_text(json.dumps({"restart_on_rebuild": True}))
    env = {**stand_in(r, home), "BAUDE_LAUNCHERS": str(apps), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home), "BAUDE_FONTS": str(HERE / "desktop/fonts"), "BAUDE_IDLE_S": "3"}
    good, out = True, []

    def go(lines, meanwhile=None):
        p = subprocess.Popen(rig.boxed(r.root, [here / "Contents/MacOS/Made Up"]), env={**env, "BAUDE_DRIVE": "\n".join(["patience 15000", "see Search sessions", *lines])}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        try:
            if meanwhile:
                meanwhile(p)
            return p.communicate(timeout=110)[0], p.returncode
        except subprocess.TimeoutExpired:
            p.kill()
            return p.communicate()[0] + "\nFAILED: still running", -9

    def again(p):
        time.sleep(14)
        new = home / "new"
        shutil.copy(here / "Contents/MacOS/Made Up", new)
        out.append(f"before it's rebuilt: opened {(home / 'opened').exists()}, running {p.poll() is None}")
        os.replace(new, here / "Contents/MacOS/Made Up")
    x, code = go(["rest 90000"], again)
    begun = was_opened(home).strip()
    ok = "opened False, running True" in out[0] and begun.endswith("/place/Made Up.app") and code == 0
    good = good and ok
    out.append(f"rebuilt: started again {begun.endswith('/place/Made Up.app')}, code {code}" + ("" if ok else "\n" + x[-1500:]))
    (home / "settings.json").write_text("{}")
    shutil.rmtree(apps / "Made Up.app", ignore_errors=True)
    x, code = go(["key cmd+,", "see General", "press General", "see Show in Applications", "rest 300", f"shot {HERE}/out/general.png", "press Show in Applications", "rest 1500", "show installed "])
    made = apps / "Made Up.app/Contents/MacOS/open"
    ok = "FAILED" not in x and made.exists() and str(here.resolve()) in made.read_text().replace("/private/tmp", "/tmp").replace(str(here), str(here.resolve()))
    good = good and ok
    out.append(f"put in Applications: {ok}" + ("" if ok else f"\n{made.exists()} {x[-1500:]}"))

    def tile():
        """The launcher's logo at its tile's upper middle: (r, g, b)."""
        bmp = home / "tile.bmp"
        subprocess.run(["/usr/bin/sips", "-s", "format", "bmp", str(apps / "Made Up.app/Contents/Resources/icon.icns"), "--out", str(bmp)], capture_output=True, check=True)
        b = bmp.read_bytes()
        at, w, h, deep = (int.from_bytes(b[i:i + n], "little", signed=True) for i, n in ((10, 4), (18, 4), (22, 4), (28, 2)))
        y = int(abs(h) * 0.2)
        i = at + (y if h < 0 else h - 1 - y) * ((w * deep // 8 + 3) // 4 * 4) + w // 2 * deep // 8
        return b[i + 2], b[i + 1], b[i]
    was = (made.parents[1] / "Resources/icon.icns").read_bytes()

    def saved(what):
        """As the apps write it: another file in its place."""
        (home / "settings.new").write_text(json.dumps(what))
        os.replace(home / "settings.new", home / "settings.json")
    saved({"accent": "green"})
    x, code = go(["rest 7000"], lambda p: (time.sleep(4), saved({"accent": "red"})))
    red = tile()
    subprocess.run(["/usr/bin/sips", "-s", "format", "png", "-Z", "256", str(home / "tile.bmp"), "--out", str(HERE / "out/logo.png")], capture_output=True)
    saved({})
    y, code = go(["rest 2500"])
    ok = "FAILED" not in x + y and red[0] > 180 and red[1] < 80 and red[2] < 90 and (made.parents[1] / "Resources/icon.icns").read_bytes() == was
    good = good and ok
    out.append(f"its logo in the accent, and its own again without one: {ok}" + ("" if ok else f"\n{red} {x[-700:]} {y[-700:]}"))
    x, code = go(["key cmd+,", "see General", "press General", "see Show in Applications", "rest 300", "press Show in Applications", "rest 1500", "show removed "])
    ok = "FAILED" not in x and not (apps / "Made Up.app").exists()
    good = good and ok
    out.append(f"and taken away: {ok}" + ("" if ok else "\n" + x[-1500:]))
    (apps / "Made Up.app").mkdir(parents=True)
    (apps / "Made Up.app/theirs").write_text("theirs")
    x, code = go(["key cmd+,", "see General", "press General", "see Show in Applications", "rest 300", "press Show in Applications", "rest 1500", "show is another app"])
    ok = "FAILED" not in x and (apps / "Made Up.app/theirs").exists()
    good = good and ok
    out.append(f"another's left: {ok}" + ("" if ok else "\n" + x[-1500:]))
    shutil.rmtree(apps / "Made Up.app")
    print("      ", "\n       ".join(out))
    return good, ""


def record_again(home):
    """Record's ☰ → Restart Record: what was just typed is in its file, this one goes, and the same app is opened once it's gone. The new one has the page as it was."""
    r = rig.Rig()
    here = bundle(home / "place", "20260101.0900", "a" * 40, "old")
    notes = home / "notes"
    notes.mkdir()
    (notes / "records.json").write_text(json.dumps({"records": [{"id": "aaaaaaaaaaaa", "name": "Quay", "page": "Home", "open": ["Home"], "pages": {"Home": "The lamp."}, "messages": []}], "open": "aaaaaaaaaaaa", "notes": "markdown", "meta": {"messages": []}}))
    env = {**stand_in(r, home), "BAUDE_APP": "record", "RECORD_BLOOD_DATA": str(notes), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home / "own"), "BAUDE_FONTS": str(HERE / "desktop/fonts")}
    out, good = [], True

    def go(lines):
        p = subprocess.run(rig.boxed(r.root, [here / "Contents/MacOS/Made Up"]), env={**env, "BAUDE_DRIVE": "\n".join(["patience 15000", *lines])}, capture_output=True, text=True, timeout=90)
        return p.returncode, p.stdout + p.stderr
    code, x = go(["see The lamp.", "press The lamp.", "key cmd+down", "type  Lit at dusk.", "press Main menu", "rest 500", f"shot {HERE}/out/record-menu.png", "show Restart Record", "scroll @1070,400 0,-900", "rest 500", f"shot {HERE}/out/record-menu.png", "press @1070,808", "rest 20000"])
    begun, kept = was_opened(home).strip(), "Lit at dusk." in (notes / "records.json").read_text()
    good = code == 0 and begun.endswith("/place/Made Up.app") and kept
    out.append(f"restarted: opened {begun!r}, code {code}, what was typed kept {kept}" + ("" if good else "\n" + x[-1500:]))
    code, x = go(["show Lit at dusk."])
    good = good and code == 0 and "FAILED" not in x
    out.append(f"as it was: code {code}" + ("" if code == 0 else "\n" + x[-1500:]))
    print("      ", "\n       ".join(out))
    return good, ""


def apart(home):
    """The app and this computer's host on different code, from made-up checkouts: another folder's is said over the box at once and put away by its button; a host on older
    code is said once that has lasted a minute and a half, and Restart Daemon has it on the new code, with nothing said any more."""
    r = rig.Rig()
    code = r.root / "code"
    if not code.exists():
        r.code()
    env = {"PATH": "/usr/bin:/bin", "HOME": str(r.root / "home"), "GIT_CONFIG_NOSYSTEM": "1"}
    subprocess.run(["git", "-C", code, "-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "-q", "--allow-empty", "-m", "Wind it once more"], check=True, env=env)
    newest = subprocess.run(["git", "-C", code, "rev-parse", "HEAD"], check=True, env=env, capture_output=True, text=True).stdout.strip()

    def one(name, folder, lines, s):
        at = home / name
        at.mkdir()
        app = bundle(at / "place", "20260101.0900", newest, name, folder=folder)
        p = subprocess.Popen(rig.boxed(r.root, [app / "Contents/MacOS/Made Up"]), env={**stand_in(r, at), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(at), "BAUDE_FONTS": str(HERE / "desktop/fonts"),
                             "BAUDE_WIRE_LOG": str(at / "log"), "BAUDE_DRIVE": "\n".join([*go("Repaint the hands"), *lines])}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        return name, p, s
    # (sent before and after: the words of both replies are there, not only the dots)
    ping = lambda words, answer: ["press @600,703", "type " + words, "key cmd+enter", "patience 20000", f"show {answer}", "rest 500"]
    runs = [one("another folder's", r.root / "attic/code", ["patience 15000", "show Daemon runs the code in", f"shot {HERE}/out/apart-elsewhere.png", "press Dismiss", "lack Daemon runs the code in"], 60),
            one("an older host", code, [*ping("ping", "The short answer is"), "patience 120000", "show Daemon is older than Baude", f"shot {HERE}/out/apart-older.png", "press Restart Daemon", "show Nothing running", "rest 2000", f"shot {HERE}/out/apart-asked.png", "press @724,429", "lack Nothing running", "rest 6000", "lack Daemon is older than Baude", *ping("TOOLS 1", "All done.")], 190)]
    good, out = True, []
    for name, p, s in runs:
        try:
            x = p.communicate(timeout=s)[0]
        except subprocess.TimeoutExpired:
            p.kill()
            x = p.communicate()[0] + "\nFAILED: still running"
        ok = "FAILED" not in x and not p.returncode
        if name == "an older host":
            said = [m for l in (home / name / "log").read_text(errors="replace").splitlines() if " < here " in l and '"checkout"' in l for m in re.findall(r'"commit":"([0-9a-f]{40})"', l)[:1]]
            ok = ok and said[0] != newest and said[-1] == newest
            x += f"\nits commit, first and last: {said[:1]} {said[-1:]}, the app's {newest}"
        good = good and ok
        out.append(f"{name}: {ok}" + ("" if ok else "\n" + x[-1500:]))
    print("      ", "\n       ".join(out))
    return good, ""



def installs(home):
    """--install puts the app and one beside it in a made-up Applications with their commands, each path said; the commands start them; another's command is left; --uninstall takes
    the apps out and says so, or that there were none. Record's Settings have the switch too."""
    r = rig.Rig()
    here = bundle(home / "place", "20260101.0900", "a" * 40, "old")
    beside = home / "place/Made Beside.app"
    shutil.copytree(here, beside, symlinks=True)
    apps, bins = home / "Applications", home / "bin"
    env = {**r.env(), "BAUDE_LAUNCHERS": str(apps), "BAUDE_BINS": str(bins), "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(home / "own"), "BAUDE_FONTS": str(HERE / "desktop/fonts")}
    good, out = True, []

    def run(*args, app=here, **more):
        p = subprocess.run(rig.boxed(r.root, [app / "Contents/MacOS/Made Up", *args]), env={**env, **more}, capture_output=True, text=True, timeout=60)
        return p.returncode, (p.stdout + p.stderr).replace("/private/tmp", "/tmp")

    def check(name, ok, more=""):
        nonlocal good
        good = good and bool(ok)
        out.append(f"{name}: {'ok' if ok else 'FAILED ' + str(more)[-1200:]}")
    code, x = run("--uninstall")
    check("none there, said", code == 0 and "were not installed" in x, (code, x))
    bins.mkdir()
    (bins / "made-beside").write_text("#!/bin/sh\necho somebody else's\n")
    code, x = run("--install")
    check("another's command is left, and nothing's written", code == 1 and "made-beside is not a Baude command" in x and not apps.exists() and not (bins / "made-up").exists(), (code, x))
    (bins / "made-beside").unlink()
    code, x = run("--install")
    want = {f"installed {p}" for p in (bins / "made-up", bins / "made-beside", apps / "Made Up.app", apps / "Made Beside.app")}
    check("both put in with their commands, each said", code == 0 and set(x.split("\n")) >= want and all((a / "Contents/MacOS/open").exists() for a in (apps / "Made Up.app", apps / "Made Beside.app")), (code, x))
    p = subprocess.run(rig.boxed(r.root, [bins / "made-up", "--install", "--uninstall"]), env=env, capture_output=True, text=True, timeout=60)
    check("the command starts the app with what's typed", p.returncode == 1 and "not both" in p.stdout + p.stderr, (p.returncode, p.stdout, p.stderr))
    code, x = run("--uninstall", app=beside)
    check("taken out from either, the commands staying", code == 0 and x.count("removed ") == 2 and not list(apps.glob("*.app")) and (bins / "made-up").exists(), (code, x))
    lines = ["patience 15000", "key cmd+,", "see General", "press General", "see Show in Applications", "rest 300", "press Show in Applications", "rest 1500", "show installed "]
    code, x = run(BAUDE_APP="record", RECORD_BLOOD_DATA=str(home / "notes"), BAUDE_DRIVE="\n".join(lines))
    check("Record's Settings put them all in", code == 0 and "FAILED" not in x and len(list(apps.glob("*.app"))) == 2, (code, x))
    print("      ", "\n       ".join(out))
    return good, ""


PARTS = {"installs": installs, "apart": apart, "told": told, "panel": panel, "notified": notified, "sound": sound, "events": events, "starts": starts, "ime": ime, "services": services, "web": web, "wire": wire, "attach": attach, "editor": editor, "insert": insert, "idle": idle, "front": front, "quits": quits, "windows": windows, "closes": closes, "resize": resize, "reopen": reopen, "zoomed": zoomed, "screen": screen, "menu": menu, "updates": updates, "rebuilt": rebuilt, "record_again": record_again}


# (the rules each proves)
MUSTS = {"menu": ["6-300"], "apart": ["1-103", "2-56"], "rebuilt": ["2-59"]}


# (the rules each proves)
MUSTS = {"menu": ["6-300"], "apart": ["1-103", "2-56"], "updates": ["6-294", "6-295"], "rebuilt": ["2-59"]}


def main(argv):
    bad = 0
    (HERE / "out").mkdir(exist_ok=True)
    for name in argv or PARTS:
        home = pathlib.Path(tempfile.mkdtemp(prefix="bb-mac-", dir="/tmp"))
        ok, out = PARTS[name](home)
        shutil.rmtree(home, ignore_errors=True)
        bad += not ok
        day.record([{"check": "mac: " + name, "ids": MUSTS.get(name, []), "way": "app", "result": "passed" if ok else "failed", "why": "" if ok else out[-400:]}])
        print("ok    " if ok else "FAILED", name, "" if ok else "\n" + out[-3000:])
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
