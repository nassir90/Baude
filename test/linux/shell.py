"""The Linux shell's own part by itself (desktop/linux: files, programs, connections, notifications, choosing files, looks), with no window:

    python3 -I test/linux/shell.py          (on Linux; needs clang and dbus-daemon)

It has a session bus of its own, and on it stand-ins for the desktop's notifications, file chooser, settings and file manager: nothing's shown to anybody.
"""
import base64, json, os, pathlib, re, select, shutil, signal, socket, struct, subprocess, sys, tempfile, threading, time, zlib

TOP = pathlib.Path(__file__).resolve().parents[2]
C = TOP / "desktop/linux"

def png(w, h, rgba):
    def part(k, d): return struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + part(b"IDAT", zlib.compress((b"\0" + bytes(rgba) * w) * h)) + part(b"IEND", b"")

class Desktop(threading.Thread):
    """The stand-ins, in as much of D-Bus's own wire as they need."""
    ALIGN = {"y": 1, "b": 4, "u": 4, "i": 4, "s": 4, "o": 4, "g": 1, "a": 4, "(": 8, "{": 8, "v": 1, "x": 8, "t": 8, "d": 8}

    def __init__(self, address):
        super().__init__(daemon=True)
        self.calls, self.serial, self.n, self.lock = [], 0, 0, threading.Lock()
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(dict(x.split("=", 1) for x in address.split(":", 1)[1].split(","))["path"])
        self.s.sendall(b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\n")
        assert self.s.recv(4096).startswith(b"OK")
        self.s.sendall(b"BEGIN\r\n")
        bus = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus")
        self.send(1, bus, "Hello")
        for name in "org.freedesktop.Notifications", "org.freedesktop.portal.Desktop", "org.freedesktop.FileManager1": self.send(1, bus, "RequestName", "su", name, 4)
        self.start()

    # what's written
    def put(self, out, t, v):
        while len(out) % self.ALIGN[t[0]]: out.append(0)
        c = t[0]
        if c in "ub": out += struct.pack("<I", int(v))
        elif c in "so": b = v.encode(); out += struct.pack("<I", len(b)) + b + b"\0"
        elif c == "g": out += bytes([len(v)]) + v.encode() + b"\0"
        elif c == "v": self.put(out, "g", v[0]); self.put(out, v[0], v[1])
        elif c in "({":
            for k, x in zip(self.split(t[1:-1]), v): self.put(out, k, x)
        elif c == "a":
            at = len(out); out += b"\0\0\0\0"
            while len(out) % self.ALIGN[t[1]]: out.append(0)
            start = len(out)
            for x in v: self.put(out, t[1:], x)
            out[at:at + 4] = struct.pack("<I", len(out) - start)

    def split(self, sig):
        out, i = [], 0
        while i < len(sig):
            j = i
            while sig[j] == "a": j += 1
            if sig[j] in "({":
                deep = 0
                while True:
                    deep += (sig[j] in "({") - (sig[j] in ")}")
                    if not deep: break
                    j += 1
            out.append(sig[i:j + 1]); i = j + 1
        return out

    def send(self, kind, to, member="", sig="", *args, reply=None):
        with self.lock:
            self.serial += 1
            body = bytearray()
            for t, v in zip(self.split(sig), args): self.put(body, t, v)
            fields = []
            if to and len(to) == 3: fields += [(1, ("o", to[1])), (2, ("s", to[2]))]
            if kind == 3: fields.append((4, ("s", "org.freedesktop.portal.Error.NotFound")))
            if member: fields.append((3, ("s", member)))
            if to and to[0]: fields.append((6, ("s", to[0])))
            if reply: fields.append((5, ("u", reply)))
            if sig: fields.append((8, ("g", sig)))
            head = bytearray(struct.pack("<BBBBII", 108, kind, 0, 1, len(body), self.serial))
            self.put(head, "a(yv)", [])
            head = bytearray(head[:12])
            rest = bytearray(16)
            at = len(rest)
            for k, v in fields:
                while len(rest) % 8: rest.append(0)
                rest.append(k); self.put(rest, "v", v)
            size = len(rest) - at
            head += struct.pack("<I", size) + rest[at:]
            while len(head) % 8: head.append(0)
            self.s.sendall(bytes(head) + bytes(body))

    # what's read
    def get(self, b, at, t):
        while at % self.ALIGN[t[0]]: at += 1
        c = t[0]
        if c == "y": return b[at], at + 1
        if c in "ubi": return struct.unpack_from("<i" if c == "i" else "<I", b, at)[0], at + 4
        if c in "xt": return struct.unpack_from("<q", b, at)[0], at + 8
        if c in "so": n = struct.unpack_from("<I", b, at)[0]; return b[at + 4:at + 4 + n].decode(), at + 5 + n
        if c == "g": return b[at + 1:at + 1 + b[at]].decode(), at + 2 + b[at]
        if c == "v": s, at = self.get(b, at, "g"); return self.get(b, at, s)
        if c in "({":
            out = []
            for k in self.split(t[1:-1]): v, at = self.get(b, at, k); out.append(v)
            return tuple(out), at
        n = struct.unpack_from("<I", b, at)[0]; at += 4
        while at % self.ALIGN[t[1]]: at += 1
        end, out = at + n, []
        while at < end: v, at = self.get(b, at, t[1:]); out.append(v)
        return dict(out) if t[1] == "{" else out, at

    def read(self, n):
        b = b""
        while len(b) < n:
            x = self.s.recv(n - len(b))
            if not x: raise EOFError
            b += x
        return b

    def run(self):
        try:
            while True:
                h = self.read(16)
                body, serial, size = struct.unpack_from("<III", h, 4)
                rest = self.read((size + 7) // 8 * 8)
                f, at = {}, 0
                while at < size:
                    while at % 8: at += 1
                    k = rest[at]
                    f[k], at = self.get(rest, at + 1, "v")
                b, args, at = self.read(body), [], 0
                for t in self.split(f.get(8, "")): v, at = self.get(b, at, t); args.append(v)
                if h[1] == 1: self.called(f, serial, args)
                elif h[1] == 4: self.calls.append((f.get(3), args))
        except (EOFError, OSError): pass

    def called(self, f, serial, args):
        member, who = f[3], f[7]
        if member == "Read":
            said = {"color-scheme": ("v", ("u", 1)), "contrast": ("v", ("u", 0)), "font-name": ("v", ("s", "DejaVu Sans 11")), "enable-animations": ("v", ("b", 0))}.get(args[1])
            if said: return self.send(2, (who,), "", "v", said, reply=serial)
            return self.send(3, (who,), "", "s", "no such setting", reply=serial)
        self.calls.append((member, args))
        if member == "Notify":
            if not args[1]: self.n += 1
            self.send(2, (who,), "", "u", args[1] or self.n, reply=serial)
        elif member in ("OpenFile", "SaveFile"):
            at = "/org/freedesktop/portal/desktop/request/%s/%s" % (who[1:].replace(".", "_"), args[2]["handle_token"])
            self.send(4, (who, at, "org.freedesktop.portal.Request"), "Response", "ua{sv}", 0, [("uris", ("as", self.picks))])   # (before the call's own answer: that's allowed)
            self.send(2, (who,), "", "o", at, reply=serial)
        else: self.send(2, (who,), reply=serial)

    def signal(self, member, sig, *args): self.send(4, ("", "/org/freedesktop/Notifications", "org.freedesktop.Notifications"), member, sig, *args)
    def setting(self, *args): self.send(4, ("", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings"), "SettingChanged", "ssv", *args)
    def last(self, member, s=4):
        end = time.time() + s
        while time.time() < end:
            for m, a in self.calls:
                if m == member: self.calls.remove((m, a)); return a
            time.sleep(0.01)
        raise AssertionError(f"no {member}: {self.calls}")

class Shell:
    def __init__(self, exe, env):
        self.p, self.said, self.n = subprocess.Popen([exe], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE), [], 0
        threading.Thread(target=self.hear, daemon=True).start()
    def hear(self):
        for l in self.p.stdout: self.said.append(l.decode().rstrip("\n").split(" ", 2))
    def until(self, ready, what, s=6):
        end = time.time() + s
        while time.time() < end:
            for x in list(self.said):
                if ready(x): self.said.remove(x); return x[2]
            time.sleep(0.01)
        raise AssertionError(f"{what}: {self.said[-5:]}")
    def tell(self, what, key, data): self.p.stdin.write(f"{what} {key} {data}\n".encode()); self.p.stdin.flush()
    def ask(self, what, data, wrong=False):
        self.n += 1
        key = f"k{self.n}"
        self.tell(what, key, data if isinstance(data, str) else json.dumps(data))
        out = self.until(lambda x: x[0] in ("8", "9", "faces") and x[1] == key, f"no answer to {what} {data}")
        kind = "9" if wrong else "8"
        return out if wrong or what == "faces" else json.loads(out)
    def news(self, op, s=6): return json.loads(self.until(lambda x: x[0] == "10" and x[1] == op, f"no news of {op}", s))

URL, COPY, PASTE, PICK, SAVE, READ, KEEP, KEPT, NOTIFY, UNNOTIFY, RUN, REVEAL = range(12)
OPEN, CLOSE, SEND = 100, 101, 102
UPDATE = 25
NOTES = 21

# A stand-in for harper-ls: a word said twice, with the fix for it. It asks for its settings first, as the real one does.
HARPER = r'''#!/usr/bin/python3 -I
import json, re, sys
r, w = sys.stdin.buffer, sys.stdout.buffer
def say(**m):
    b = json.dumps({"jsonrpc": "2.0", **m}).encode()
    w.write(b"Content-Length: %d\r\n\r\n" % len(b) + b); w.flush()
def hear():
    n = 0
    while (l := r.readline().strip()): n = int(l.split(b":")[1]) if l.lower().startswith(b"content-length") else n
    if not n: sys.exit()
    return json.loads(r.read(n))
u = lambda s: len(s.encode("utf-16-le")) // 2
later = []
while True:
    m = later.pop(0) if later else hear()
    k, p = m.get("method"), m.get("params")
    if k == "initialize": say(id=m["id"], result={"capabilities": {}})
    elif k == "initialized":
        say(id="s", method="workspace/configuration", params={"items": [{}]})
        while (a := hear()).get("id") != "s": later.append(a)
        assert a["result"][0]["linters"]["SpellCheck"] is False
    elif k == "textDocument/didOpen":
        d = p["textDocument"]
        if "stop now" in d["text"]: sys.exit()
        at = lambda i: {"line": 0, "character": u(d["text"][:i])}
        say(method="textDocument/publishDiagnostics", params={"uri": d["uri"], "diagnostics": [{"range": {"start": at(x.start()), "end": at(x.end())}, "code": "RepeatedWords", "message": "twice", "data": {"one": x[1]}} for x in re.finditer(r"\b(\w+) \1\b", d["text"])]})
    elif k == "textDocument/codeAction":
        g = p["context"]["diagnostics"][0]
        say(id=m["id"], result=[{"title": "x", "edit": {"changes": {p["textDocument"]["uri"]: [{"range": g["range"], "newText": g["data"]["one"]}]}}}])
'''

def built(tmp):
    "The shell's own part as a program with no window (shell.c); with SANITIZE, one that looks at every read and write it does."
    flags = subprocess.run(["pkg-config", "--cflags", "--libs", "dbus-1", "fontconfig", "zlib", "xcb", "wayland-client"], capture_output=True, text=True, check=True).stdout.split()
    exe, more = tmp / "shell", ["-fsanitize=" + os.environ["SANITIZE"]] if os.environ.get("SANITIZE") else []
    subprocess.run(["clang", "-std=c23", "-D_DEFAULT_SOURCE", "-g", "-O1", "-Wall", "-Wextra", "-Wno-unused-result", *more, "-o", exe, TOP / "test/linux/shell.c", TOP / "desktop/native/relay.c", *sorted(C.glob("*.c")), *flags, "-lm", "-lpthread"], check=True)
    return exe

def main():
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="bb-shell-"))
    bus = shell = None
    try:
        # (what's asked of the Mac's shell is asked of this one: the build says it only at its very end)
        asked = {n for f in (TOP / "desktop").glob("*.blood") for n in re.findall(r'= "(native_[a-z_]+)"', f.read_text())}
        here = "".join(f.read_text() for f in C.glob("*.c"))
        gone = sorted(n for n in asked if not re.search(rf"\b{n}\(", here))
        assert not gone, f"desktop/linux/ lacks {gone}"
        exe = built(tmp)
        (tmp / "fonts").symlink_to(TOP / "desktop/fonts")
        (tmp / "logos").symlink_to(TOP / "desktop/logos")
        for x in ("baude-blood", "record-blood"): (tmp / x).symlink_to(exe)
        # (a dictionary of a few words, and no other)
        (tmp / "enchant/hunspell").mkdir(parents=True)
        (tmp / "enchant/hunspell/en_US.aff").write_text("SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\n")
        words = "we went over the bridge today don't and in with it is all fine two cafés a page".split()
        (tmp / "enchant/hunspell/en_US.dic").write_text(f"{len(words)}\n" + "\n".join(words) + "\n")
        (tmp / "tools").mkdir()
        (tmp / "tools/harper-ls").write_text(HARPER)
        (tmp / "tools/harper-ls").chmod(0o755)
        menu, bins = tmp / "menu", tmp / "bins"
        # (a bus of its own rules: the machine's would start the machine's own services for us)
        (tmp / "bus.conf").write_text(f'''<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={tmp}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>''')
        bus = subprocess.Popen(["dbus-daemon", f"--config-file={tmp}/bus.conf", "--nofork", "--print-address=1"], stdout=subprocess.PIPE, text=True)
        address = bus.stdout.readline().strip()
        desk = Desktop(address)
        home = tmp / "home"
        home.mkdir()
        folder = tmp / "app"
        env = {"HOME": str(home), "PATH": f"{tmp}/tools:/usr/bin:/bin", "ENCHANT_CONFIG_DIR": f"{tmp}/enchant", "BAUDE_BLOOD_HOME": str(folder), "DBUS_SESSION_BUS_ADDRESS": address, "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={tmp}/none", "TZ": "Europe/London", "LC_ALL": "C.UTF-8", "TMPDIR": str(tmp), "BAUDE_LAUNCHERS": str(menu), "BAUDE_BINS": str(bins), "GIO_USE_VFS": "local", **{k: v for k, v in os.environ.items() if k.endswith("SAN_OPTIONS")}}
        shell = Shell(exe, env)
        done = 0
        def ok(what, yes, seen=""):
            nonlocal done
            if not yes: raise AssertionError(f"{what}: {str(seen)[:600]}")
            done += 1
            print("ok ", what)

        z = shell.news("zone")
        ok("the clock's changes are said: two a year in London", 45 <= len(z["shifts"]) <= 55 and {x[1] for x in z["shifts"]} == {0, 3600} and z["h24"], z)
        a, b = shell.news("looks"), None
        while not (b and b["dark"] and b["still"]): b = shell.news("looks")
        ok("dark and Reduce Motion are the desktop's", b["dark"] and b["still"], b)
        desk.setting("org.freedesktop.appearance", "color-scheme", ("u", 2))
        ok("and change with it", shell.news("looks")["dark"] is False)
        shell.news("fonts")
        faces = json.loads(shell.ask("faces", "-")).split("\n")
        ok("its font too, as files", "DejaVuSans" in faces[0] and "Bold" in faces[3] and pathlib.Path(faces[0]).exists() and len(faces) >= 10, faces)
        code = json.loads(shell.ask("faces", "JetBrains Mono")).split("\n")
        ok("a code font's plain, bold and slanted", len(code) == 3 and "Bold" in code[1] and all("JetBrains" in x for x in code), code)
        ok("no such font is said to be none", json.loads(shell.ask("faces", "No Such Font At All")) == "")

        (tmp / "commits").write_text("Trim lamp 60")
        ok("Changelog reads the bundled history", shell.ask(KEPT, {"name": "+commits"})["text"] == "Trim lamp 60")
        shell.ask(KEEP, {"name": "drafts/one.json", "text": "a\"b\\ é 😀\n"})
        ok("what's kept is there again", shell.ask(KEPT, {"name": "drafts/one.json"})["text"] == "a\"b\\ é 😀\n")
        ok("it's the person's alone", (folder / "drafts/one.json").stat().st_mode & 0o777 == 0o600)
        ok("never outside its folder", shell.ask(KEEP, {"name": "../x", "text": ""}, wrong=True) == "no such name" and not (tmp / "x").exists())
        shell.ask(KEPT, {"name": "settings.json"})
        shell.ask(KEEP, {"name": "settings.json", "text": "{\"a\":1}"})
        time.sleep(0.2)
        ok("its own change of the settings isn't news", not [x for x in shell.said if x[1] == "kept"], shell.said)
        (folder / "s.new").write_text("{\"a\":2}")
        os.replace(folder / "s.new", folder / "settings.json")
        ok("another app's is", shell.news("kept")["text"] == "{\"a\":2}")

        r = shell.ask(RUN, {"argv": ["sh", "-c", "cat; echo wrong >&2; exit 3"], "stdin": "x" * 300000, "cwd": "/usr"})
        ok("a program is run, given and heard whole", r["code"] == 3 and len(r["out"]) == 300000 and r["err"] == "wrong\n", str(r)[:200])
        ok("in its folder, with nothing of ours open", shell.ask(RUN, {"argv": ["sh", "-c", "pwd; ls /proc/$$/fd | tr '\\n' ' '"], "cwd": "/usr"})["out"] == "/usr\n0 1 2 ")
        ok("one that isn't there is said not to be", "not found" in shell.ask(RUN, {"argv": ["no-such-program"]}, wrong=True))
        (tmp / "a.txt").write_text("hello")
        ok("a file is read", base64.b64decode(shell.ask(READ, {"path": str(tmp / "a.txt"), "most": 3})["data"]) == b"hel")
        ok("a folder isn't", shell.ask(READ, {"path": str(tmp)}, wrong=True) == "it's a folder")
        ok("what isn't there is said not to be", shell.ask(READ, {"path": "/no/such", "look": True})["there"] is False)
        (tmp / "big.png").write_bytes(png(3000, 1500, [200, 30, 30, 255]))
        p = shell.ask(READ, {"path": str(tmp / "big.png"), "attach": True})
        ok("a picture too wide is made to fit", p["media"] == "image/png" and (p["w"], p["h"]) == (1568, 784) and base64.b64decode(p["data"])[:4] == b"\x89PNG", str(p)[:200])
        ok("anything else goes as its path", shell.ask(READ, {"path": str(tmp / "a.txt"), "attach": True})["media"] == "")

        shell.ask(NOTIFY, {"id": "chat-1", "title": "Clock & co", "body": "5 < 6 & done", "open": {"host": "h", "id": "chat-1"}, "button": "Open", "picture": base64.b64encode(png(40, 20, [0, 200, 0, 255])).decode()})
        n = desk.last("Notify")
        ok("a notification says who and what, its marks as they are", n[0] == "Baude" and n[3] == "Clock & co" and n[4] == "5 &lt; 6 &amp; done", n)
        ok("it's of Baude's entry, with an Open", n[6]["desktop-entry"] == "baude-blood" and n[5] == ["default", "Open", "open", "Open"], n)
        ok("it has a round picture of who it's from", n[6]["image-path"] == n[2] and pathlib.Path(n[2]).read_bytes()[16:24] == struct.pack(">II", 192, 192), n)
        shell.ask(NOTIFY, {"id": "chat-1", "title": "Clock & co", "body": "again", "open": {"host": "h", "id": "chat-1"}})
        ok("a newer one of the chat's takes its place", desk.last("Notify")[1] == 1)
        shell.ask(NOTIFY, {"id": "chat-2", "title": "Two", "body": "", "open": {"host": "h", "id": "chat-2"}})
        n = desk.last("Notify")
        ok("one with no picture has the logo, as a file while it's in no menu", n[2].endswith(".svg") and pathlib.Path(n[2]).read_text().startswith("<svg"), n)
        desk.signal("ActionInvoked", "us", 1, "default")
        ok("pressed, its chat is opened", shell.news("opened")["id"] == "chat-1")
        shell.ask(UNNOTIFY, {"id": "chat-1"})
        ok("it's taken back", desk.last("CloseNotification") == [1])
        desk.signal("NotificationClosed", "uu", 2, 2)
        time.sleep(0.3)  # (the bus and the shell's own queue are two ways in: the signal first)
        shell.ask(UNNOTIFY, {"id": "chat-2"})
        time.sleep(0.2)
        ok("one that was closed isn't taken back again", not [x for x in desk.calls if x[0] == "CloseNotification"])

        ok("no app's in the menu", shell.ask(UPDATE, {"do": "launcher"}) == {"on": False, "fixed": False, "did": False, "path": str(menu / "applications/baude-blood.desktop")})
        r = shell.ask(UPDATE, {"do": "launcher", "on": True})
        entry = (menu / "applications/baude-blood.desktop").read_text() if r["on"] else ""
        ok("put there, each of the suite has its entry", r["on"] and r["did"] and f'\nExec="{tmp}/baude-blood"\nIcon=baude-blood\n' in entry and "\nStartupWMClass=baude-blood\n" in entry and sorted(x.name for x in (menu / "applications").iterdir()) == ["baude-blood.desktop", "record-blood.desktop"], (r, entry))
        c = bins / "record-blood"
        ok("and its command", c.read_text() == f"#!/bin/sh\n# baude: record-blood\nexec '{tmp}/record-blood' \"$@\"\n" and c.stat().st_mode & 0o777 == 0o755)
        logo = menu / "icons/hicolor/scalable/apps/baude-blood.svg"
        ok("its logo as it was drawn", logo.read_text() == (TOP / "desktop/logos/baude.svg").read_text())
        shell.tell("logo", "-", "#12ab9f")
        end = time.time() + 4
        while "#12ab9f" not in logo.read_text() and time.time() < end: time.sleep(0.02)
        ok("then in the accent, that alone changed", logo.read_text().count("#12ab9f") == 1 and len(logo.read_text()) == len((TOP / "desktop/logos/baude.svg").read_text()))
        shell.ask(NOTIFY, {"id": "chat-3", "title": "Three", "body": "", "open": {}})
        ok("a notification's logo is the menu's then", desk.last("Notify")[2] == "baude-blood")
        ok("taken away, only the commands stay", not shell.ask(UPDATE, {"do": "launcher", "on": False})["on"] and not [x for x in menu.rglob("*") if x.is_file()] and c.exists())
        other = menu / "applications/record-blood.desktop"
        other.write_text("[Desktop Entry]\nName=Another\n")
        r = shell.ask(UPDATE, {"do": "launcher", "on": True}, wrong=True)
        ok("another's entry is left, and nothing put beside it", "is another app" in str(r) and other.read_text().endswith("Another\n") and not (menu / "applications/baude-blood.desktop").exists(), r)
        c.write_text("#!/bin/sh\n# mine\n")
        other.unlink()
        r = shell.ask(UPDATE, {"do": "launcher", "on": True}, wrong=True)
        ok("nor another's command", "is not a Baude command" in str(r) and c.read_text().endswith("mine\n"), r)

        def slips(text):
            r = shell.ask(NOTES, {"do": "spell", "text": text})
            b = text.encode()
            return r["lacks"], [(b[int(f[0]):int(f[1])].decode(), f[2], f[3].split("|") if f[3] else []) for f in (x.split(",", 3) for x in r["text"].split(";")[1:])]
        r = slips("We went over the the brigde today.\n\n```\nbrigde\n```\n\U0001F600 cafés and and caf\u00e9z don\u2019t")
        ok("a misspelt word and one said twice, each with its fix, and not in code", r[0] == "" and [x[:2] for x in r[1]] == [("brigde", "0"), ("the the", "1"), ("caf\u00e9z", "0"), ("and and", "1")] and "bridge" in r[1][0][2] and r[1][1][2] == ["the"], r)
        r = slips("It is `brigde brigde` with [[Brigde]] in ~/brigde/x and snake_case brgCase h2o www.brigde.x me@brigde.uk @brigde BRIGDE a a_`b`_a [a page](brigde)")
        ok("nor in links, paths, addresses and names of things in code", r == ("", []), r)
        shell.ask(NOTES, {"do": "learn", "word": "brigde"})
        ok("a word that's learned isn't wrong", slips("the brigde") == ("", []) and "brigde" in "".join(x.read_text() for x in (tmp / "enchant").glob("*.dic")))
        for i, text in enumerate(["We cro", "We cross the", "We cross the the bridgge", "We cross the the bridgge now"]): shell.tell("typed", f"{i + 1},10,1", text)
        t = time.time()
        said = shell.news("spelt")
        said, slip = said["text"].strip("\U0010FFFD").split(";", 1)
        ok("what's typed is looked at once the typing rests, and only as it is then", said == "~4,38,10,38" and "19,26,1,the" in slip.split(";") and ";27,34,0,bridge" in slip and time.time() - t > 0.3, slip)
        shell.tell("typed", "5,0,3", "the the brigdde"); shell.tell("typed", "6,0,0", "the the brigdde"); time.sleep(0.7)
        ok("a password isn't, nor a box that asks for none", not [x for x in shell.said if x[1] == "spelt"], shell.said)
        r = slips("stop now all all")
        ok("harper-ls gone, spelling goes on and that's said", slips("the bridgge")[0] == "grammar" and [x[0] for x in slips("the bridgge")[1]] == ["bridgge"], r)

        desk.picks = ["file://" + str(tmp / "a.txt"), "file:///no%20such"]
        f = shell.ask(PICK, {"title": "Attach", "many": True, "types": ["png", "jpg"], "at": "~"})
        o = desk.last("OpenFile")
        ok("files are chosen with the desktop's own chooser", [x["path"] for x in f["files"]] == [str(tmp / "a.txt"), "/no such"] and f["files"][0]["size"] == 5, f)
        ok("asked as it was meant", o[1] == "Attach" and o[2]["multiple"] == 1 and bytes(o[2]["current_folder"]) == str(home).encode() + b"\0" and o[2]["filters"][0][0] == "*.png *.jpg", o)
        desk.picks = ["file://" + str(tmp / "out%201.txt")]
        ok("a file is saved where that says", shell.ask(SAVE, {"name": "x/out 1.txt", "text": "words"})["path"] == str(tmp / "out 1.txt") and (tmp / "out 1.txt").read_text() == "words" and desk.last("SaveFile")[2]["current_name"] == "out 1.txt")
        desk.picks = []
        ok("cancelled, nothing is", shell.ask(SAVE, {"name": "y", "text": "words"})["path"] == "")
        shell.ask(REVEAL, str(tmp / "out 1.txt"))
        ok("a file is shown in its folder", desk.last("ShowItems")[0] == ["file://" + str(tmp / "out%201.txt")])
        ok("what would run something isn't opened", shell.ask(URL, "javascript:alert(1)", wrong=True) == "not an address" and shell.ask(URL, "-x", wrong=True) == "not an address")

        server = socket.socket(socket.AF_UNIX)
        server.bind(str(tmp / "host.sock"))
        server.listen(2)
        shell.tell(OPEN, "home", str(tmp / "host.sock"))
        shell.tell(SEND, "home", '{"op":"hello"}')
        c, _ = server.accept()
        ok("what's sent before it's open goes once it is", c.recv(100) == b'{"op":"hello"}\n')
        shell.until(lambda x: x[0] == "0" and x[1] == "home", "it isn't open")
        c.sendall(b'{"a":1}\n\n{"b":' + b"1" * 3000000 + b"}\n{\"half")
        ok("lines come whole, however long", shell.until(lambda x: x[0] == "2", "no line") == '{"a":1}' and len(shell.until(lambda x: x[0] == "2", "no line")) == 3000006)
        c.close()
        ok("its end is said", "ended" in shell.until(lambda x: x[0] == "1", "no end"))
        shell.tell(OPEN, "none", str(tmp / "nobody.sock"))
        ok("a host that isn't there is said not to be", shell.until(lambda x: x[0] == "1", "no end") == "Baude isn't running on this computer")

        shell.p.send_signal(signal.SIGTERM)
        ok("told to end, it does, at once and well", shell.p.wait(3) == 0, shell.p.returncode)
        print(f"{done} ok")
        return 0
    except AssertionError as e:
        print("WRONG", e)
        return 1
    finally:
        for p in (shell and shell.p, bus):
            if p and p.poll() is None: p.kill(); p.wait()
        shutil.rmtree(tmp, ignore_errors=True)

if __name__ == "__main__": sys.exit(main())
