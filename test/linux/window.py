#!/usr/bin/env python3
"""The Linux app in a window of its own, on a screen nobody sees, worked by that screen's own keys and pointer: what the checks that draw into a picture can't say.

    python3 -I test/rig.py up; python3 -I test/linux/window.py [CHECK]…          (on Linux; needs Xvfb, dbus-daemon, libXtst; the app packed by desktop/linux/bundle.sh)

BAUDE_DESKTOP is the program; BAUDE_SOFT a folder with a software Vulkan driver and its icd.json, where the machine's own isn't to be used."""
import contextlib, ctypes, ctypes.util, json, os, pathlib, shutil, socket, struct, subprocess, sys, tempfile, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]
import rig as rigs
from person import Desktop, Wrong
import checks
TOP = HERE.parent.parent
APP = pathlib.Path(os.environ.get("BAUDE_DESKTOP") or TOP / "out/linux/baude-blood-linux-x86_64/bin/baude-blood")

def drawing():
    """What it draws with."""
    soft = os.environ.get("BAUDE_SOFT")
    return {"LP_NUM_THREADS": "2", "VK_DRIVER_FILES": f"{soft}/icd.json", "LD_LIBRARY_PATH": soft} if soft else {"VK_DRIVER_FILES": "/usr/share/vulkan/icd.d/intel_icd.json"} if os.path.exists("/usr/share/vulkan/icd.d/intel_icd.json") else {}

class Screen:
    """A screen and a session bus of our own."""
    def __init__(self, w=1400, h=900):
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="bb-screen-"))
        # Always outside the desktop and shared emulator display range.
        for n in range(180, 240):
            socket_name = pathlib.Path(f"/tmp/.X11-unix/X{n}")
            if socket_name.exists() or pathlib.Path(f"/tmp/.X{n}-lock").exists(): continue
            self.name = f":{n}"
            self.x = subprocess.Popen(["Xvfb", self.name, "-screen", "0", f"{w}x{h}x24", "-nolisten", "tcp"], stderr=subprocess.DEVNULL)
            for _ in range(100):
                if self.x.poll() is not None or socket_name.exists(): break
                time.sleep(.02)
            time.sleep(.1)
            if self.x.poll() is None and socket_name.exists(): break
            if self.x.poll() is None: self.x.terminate(); self.x.wait()
        else: raise Wrong("no private X screen")
        (self.tmp / "bus.conf").write_text(f'''<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={self.tmp}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>''')
        self.bus = subprocess.Popen(["dbus-daemon", f"--config-file={self.tmp}/bus.conf", "--nofork", "--print-address=1"], stdout=subprocess.PIPE, text=True)
        self.address = self.bus.stdout.readline().strip()
        self.X, self.T = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
        X = self.X
        X.XOpenDisplay.restype = ctypes.c_void_p
        X.XDefaultRootWindow.restype = X.XStringToKeysym.restype = ctypes.c_ulong
        for f in (X.XDefaultRootWindow, X.XSync, X.XQueryTree, X.XFetchName, X.XSetInputFocus, X.XRaiseWindow, X.XKeysymToKeycode, X.XGetClassHint, X.XSendEvent, X.XInternAtom, X.XGetWindowProperty, X.XCloseDisplay): f.argtypes = None
        self.d = ctypes.c_void_p(X.XOpenDisplay(self.name.encode()))
        X.XInternAtom.restype = ctypes.c_ulong
        self.root = ctypes.c_ulong(X.XDefaultRootWindow(self.d))
        # (a window closed meanwhile is no error of ours)
        self._quiet = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda d, e: 0)
        X.XSetErrorHandler(self._quiet)
    def env(self):
        return {"https_proxy": "http://127.0.0.1:9", "DISPLAY": self.name, "DBUS_SESSION_BUS_ADDRESS": self.address, "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={self.tmp}/none", "GIO_USE_VFS": "local", "DISABLE_MANGOHUD": "1", "XDG_RUNTIME_DIR": str(self.tmp), **drawing()}
    def windows(self):
        """The windows there are: (id, title, class)."""
        r, p, kids, n = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
        self.X.XQueryTree(self.d, self.root, ctypes.byref(r), ctypes.byref(p), ctypes.byref(kids), ctypes.byref(n))
        out = []
        for i in range(n.value):
            out.append((kids[i], self.text(kids[i], b"_NET_WM_NAME") or self.text(kids[i], b"WM_NAME"), self.text(kids[i], b"WM_CLASS").replace("\0", " ").strip()))
        return out
    def text(self, w, name):
        t, f, n, left, p = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ubyte)()
        self.X.XGetWindowProperty(self.d, ctypes.c_ulong(w), ctypes.c_ulong(self.X.XInternAtom(self.d, name, 0)), ctypes.c_long(0), ctypes.c_long(1000), 0, ctypes.c_ulong(0), ctypes.byref(t), ctypes.byref(f), ctypes.byref(n), ctypes.byref(left), ctypes.byref(p))
        return bytes(p[i] for i in range(n.value)).decode(errors="replace") if p and f.value == 8 else ""
    def numbers(self, w, name):
        t, f, n, left, p = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)()
        self.X.XGetWindowProperty(self.d, ctypes.c_ulong(w), ctypes.c_ulong(self.X.XInternAtom(self.d, name, 0)), ctypes.c_long(0), ctypes.c_long(100000), 0, ctypes.c_ulong(0), ctypes.byref(t), ctypes.byref(f), ctypes.byref(n), ctypes.byref(left), ctypes.byref(p))
        return [p[i] & 0xffffffff for i in range(n.value)] if p and f.value == 32 else []
    def elsewhere(self):
        """The keys are in no window of ours."""
        self.X.XSetInputFocus(self.d, self.root, 1, ctypes.c_ulong(0)); self.X.XSync(self.d, 0)
    def focus(self, w):
        """(One not on the screen yet can't have the keys: till it has.)"""
        now, how, end = ctypes.c_ulong(), ctypes.c_int(), time.time() + 5
        while now.value != w and time.time() < end:
            self.X.XRaiseWindow(self.d, ctypes.c_ulong(w)); self.X.XSetInputFocus(self.d, ctypes.c_ulong(w), 1, ctypes.c_ulong(0)); self.X.XSync(self.d, 0)
            time.sleep(0.05)
            self.X.XGetInputFocus(self.d, ctypes.byref(now), ctypes.byref(how))
    def move(self, x, y): self.T.XTestFakeMotionEvent(self.d, 0, int(x), int(y), ctypes.c_ulong(0)); self.X.XSync(self.d, 0)
    def click(self, x, y, button=1):
        self.move(x, y); time.sleep(0.05)
        for down in (1, 0): self.T.XTestFakeButtonEvent(self.d, button, down, ctypes.c_ulong(0)); self.X.XSync(self.d, 0); time.sleep(0.03)
    def key(self, said):
        """"ctrl+shift+k", "Return", "a"."""
        names = {"ctrl": "Control_L", "shift": "Shift_L", "alt": "Alt_L", "super": "Super_L"}
        codes = [self.X.XKeysymToKeycode(self.d, ctypes.c_ulong(self.X.XStringToKeysym(names.get(k, k).encode()))) for k in said.split("+")]
        for c in codes: self.T.XTestFakeKeyEvent(self.d, c, 1, ctypes.c_ulong(0))
        for c in reversed(codes): self.T.XTestFakeKeyEvent(self.d, c, 0, ctypes.c_ulong(0))
        self.X.XSync(self.d, 0); time.sleep(0.03)
    def type(self, text):
        for c in text: self.key({" ": "space", ".": "period", ",": "comma", "$": "shift+dollar", "(": "shift+parenleft", ")": "shift+parenright"}.get(c) or ("shift+" + c.lower() if c.isupper() else c))
    def close(self, w):
        """The window's own close button, as a desktop's bar has it: WM_DELETE_WINDOW."""
        class Msg(ctypes.Structure): _fields_ = [("type", ctypes.c_int), ("serial", ctypes.c_ulong), ("sent", ctypes.c_int), ("display", ctypes.c_void_p), ("window", ctypes.c_ulong), ("of", ctypes.c_ulong), ("format", ctypes.c_int), ("data", ctypes.c_long * 5), ("pad", ctypes.c_long * 24)]
        m = Msg(type=33, window=w, of=self.X.XInternAtom(self.d, b"WM_PROTOCOLS", 0), format=32)
        m.data[0] = self.X.XInternAtom(self.d, b"WM_DELETE_WINDOW", 0)
        self.X.XSendEvent(self.d, ctypes.c_ulong(w), 0, ctypes.c_long(0), ctypes.byref(m)); self.X.XSync(self.d, 0)
    def board(self, text=None, kind="UTF8_STRING"):
        """The screen's clipboard, by another program."""
        env = {"DISPLAY": self.name, "PATH": "/usr/bin:/bin"}
        if text is None: return subprocess.run(["xclip", "-o", "-selection", "clipboard"], env=env, capture_output=True, timeout=4).stdout.decode()
        subprocess.run(["xclip", "-i", "-selection", "clipboard", "-t", kind], env=env, input=text if isinstance(text, bytes) else text.encode(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=4)
    def picture(self, path):
        subprocess.run(["import", "-display", self.name, "-window", "root", str(path)], check=True, env={"PATH": "/usr/bin:/bin", "HOME": str(self.tmp)})
        return path
    def end(self):
        self.X.XCloseDisplay(self.d)
        for p in (self.bus, self.x): p.terminate(); p.wait()
        shutil.rmtree(self.tmp, ignore_errors=True)

class Hand:
    """A pointer in KWin, by its protocol for tests (only one of our own allows it: KWIN_WAYLAND_NO_PERMISSION_CHECKS)."""
    BUTTON = {1: 0x110, 2: 0x112, 3: 0x111, 8: 0x113, 9: 0x114}
    def __init__(self, at):
        self.s = socket.socket(socket.AF_UNIX); self.s.settimeout(5); self.s.connect(at)
        self.said(1, 1, struct.pack("<I", 2)); self.said(1, 0, struct.pack("<I", 3))
        got, found = b"", None
        while found is None:
            got += self.s.recv(65536)
            while len(got) >= 8 and len(got) >= (n := struct.unpack("<I", got[4:8])[0] >> 16):
                of, op = struct.unpack("<II", got[:8]); body, got = got[8:n], got[n:]
                if of == 2 and op & 0xffff == 0:
                    name, k = struct.unpack("<II", body[:8])
                    if body[8:8 + k - 1] == b"org_kde_kwin_fake_input": found = (name, struct.unpack("<I", body[-4:])[0])
                elif of == 3 and not found: raise Wrong("this KWin takes no test's pointer")
        self.said(2, 0, struct.pack("<I", found[0]) + self.words("org_kde_kwin_fake_input") + struct.pack("<II", min(found[1], 4), 4))
        self.said(4, 0, self.words("a test") + self.words("a test"))
    def words(self, s): b = s.encode() + b"\0"; return struct.pack("<I", len(b)) + b + b"\0" * (-len(b) % 4)
    def said(self, of, op, body): self.s.sendall(struct.pack("<II", of, (8 + len(body)) << 16 | op) + body)
    def click(self, x, y, button=1):
        self.said(4, 9, struct.pack("<ii", int(x * 256), int(y * 256))); time.sleep(0.05)
        if button in (6, 7): self.said(4, 3, struct.pack("<Ii", 1, (10 if button == 7 else -10) * 256)); return
        for down in (1, 0): self.said(4, 2, struct.pack("<II", self.BUTTON[button], down)); time.sleep(0.03)

class Windowed(Desktop):
    """The app in a window. What's said of it (see, now, settle…) is Desktop's; what's done to it goes by the screen."""
    def __init__(self, screen, rig=None, name="window", **more):
        self.screen = screen
        super().__init__(rig, name=name, app=APP, env={**screen.env(), **more.pop("env", {})}, size=None, **more)
    def _how(self, own): return []
    def window(self, s=10):
        end = time.time() + s
        while time.time() < end:
            w = [w for w in self.screen.windows() if w[2]]
            if w: return w[0]
            if self.over(): break
            time.sleep(0.05)
        raise Wrong(f"no window: {self.last_words()}")
    def quit(self, *a, **k):
        # (what went wrong is seen as it was)
        if sys.exc_info()[0] and hasattr(self.screen, "picture"): self.screen.picture(TOP / ".tmp/shots/linux-wrong.png")
        return super().quit(*a, **k)

# (with the app's own places: its chats, its message box)
Windowed = checks.hand(Windowed)

done = 0
def ok(what, yes, seen=""):
    global done
    if not yes: raise Wrong(f"{what}: {str(seen)[:600]}")
    done += 1
    print("ok ", what, flush=True)

def dictionary(at):
    """A dictionary of a few words, for Enchant, and none of the person's."""
    words = "the an over went we bridge boats in water long word today".split()
    (at / "hunspell").mkdir(parents=True)
    (at / "hunspell/en_US.aff").write_text("SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\n")
    (at / "hunspell/en_US.dic").write_text(f"{len(words)}\n" + "\n".join(words) + "\n")
    return {"ENCHANT_CONFIG_DIR": str(at), "LANG": "en_US.UTF-8", "LC_ALL": ""}

def entry(p, name):
    """Which menu entry its window is of."""
    p.window()
    end = time.time() + 5
    while (w := p.window())[2].split()[0] != name and time.time() < end: time.sleep(0.05)
    ok(f"its window is of {name}'s own entry", w[2].split()[0] == name, w)
    return w

def first(screen, rig):
    p = Windowed(screen, rig)
    try:
        t = time.time()
        w = p.window()
        p.see("Water the seedlings", s=20)
        print(f"    its window after {time.time() - t:.1f} s: {w}")
        ok("a window with the chat list", True)
        ok("it's of its menu entry", w[2].split()[0] == "baude-blood", w)
        end = time.time() + 5
        while not (icon := screen.numbers(w[0], b"_NET_WM_ICON")) and time.time() < end: time.sleep(0.05)
        middle = icon[2 + 128 * 20 + 64] if icon else 0
        ok("with this app's logo, in the accent", icon[:2] == [128, 128] and len(icon) == 2 + 128 * 128 and icon[2] >> 24 == 0 and middle >> 24 == 255 and (middle >> 16 & 255) > (middle & 255) + 60, (len(icon), hex(middle)))
        time.sleep(1)
        (TOP / ".tmp/shots").mkdir(parents=True, exist_ok=True)
        here = TOP / ".tmp/shots/linux-first.png"
        print("   ", screen.picture(here))
        # (made for no pixels at all, it was one colour; it lies left of its name, 32 points across)
        r = p.see("Juniper", s=10).rect
        spread = float(subprocess.run(["magick", here, "-crop", f"16x20+{int(r.x) - 32}+{int(r.y + r.h / 2) - 10}", "+repage", "-format", "%[fx:standard_deviation]", "info:"], capture_output=True, text=True, check=True).stdout)
        ok("a Bot's own picture is drawn as it is", spread > 0.05, spread)
    finally: p.quit()

def at(p, name, **how):
    """Where it is on the screen: with no desktop to put it elsewhere the window's at its corner."""
    r = p.see(name, s=10, **how).rect
    return r.x + r.w / 2, r.y + r.h / 2

def keys(screen, rig):
    p = Windowed(screen, rig, name="keys")
    try:
        w = p.window()[0]
        p.see("Water the seedlings", s=20); screen.focus(w); time.sleep(1)
        screen.click(*at(p, "Water the seedlings"))
        p.until(lambda f: any("Water the seedlings" in t.text and t.rect.y < 45 for t in f.texts), "the chat it was pressed on, in front", 8)
        ok("the pointer opens a chat", True)
        screen.key("ctrl+b"); p.until(lambda f: not f.has("Search sessions"), "the left bar gone", 4)
        screen.key("ctrl+b"); p.see("Search sessions", s=4)
        ok("Ctrl+B folds the left bar and brings it back", True)
        screen.key("ctrl+k"); time.sleep(0.6); screen.type("moss"); p.show("moss", s=4)
        ok("Ctrl+K opens the palette, and it's typed in", True)
        screen.key("Escape"); time.sleep(0.5)
        screen.click(p.now.size[0] / 2 + 100, p.now.size[1] - 54); time.sleep(0.4)
        screen.type("Hello, Linux")
        p.until(lambda f: f.field and f.field.value == "Hello, Linux", "what was typed", 4)
        ok("typing, with capitals", True)
        screen.key("ctrl+Left"); screen.key("shift+End"); screen.key("ctrl+c"); time.sleep(0.4)
        ok("Ctrl+C gives the screen's clipboard what's picked", screen.board() == "Linux", screen.board())
        screen.board("Zo\u00eb \u65e5\u672c")
        screen.key("ctrl+a"); screen.key("ctrl+v")
        p.until(lambda f: f.field and f.field.value == "Zo\u00eb \u65e5\u672c", "what another program copied", 4)
        ok("Ctrl+A and Ctrl+V put another program's text in its place", True)
        screen.key("ctrl+z"); p.until(lambda f: f.field and f.field.value == "Hello, Linux", "what was there before", 4)
        ok("Ctrl+Z takes it back", True)
        screen.key("ctrl+a"); screen.key("BackSpace")
        screen.picture(TOP / ".tmp/shots/linux-keys.png")
        screen.close(w)
        ok("closing its last window ends the app, well", p.p.wait(8) == 0, p.last_words())
    finally:
        if not p.over(): p.quit()

def menus(screen, rig):
    """A menu where the pointer is, by the pointer and by the keys."""
    p = Windowed(screen, rig, name="menus")
    try:
        w = p.window()[0]
        p.see("Water the seedlings", s=20); screen.focus(w); time.sleep(1)
        there = at(p, "Water the seedlings")
        screen.click(*there, button=3); p.see("Rename", s=4)
        time.sleep(0.4); screen.picture(TOP / ".tmp/shots/linux-menu.png")
        ok("the right button opens a chat's menu", True)
        screen.key("Escape"); p.until(lambda f: not f.has("Rename"), "the menu gone", 4)
        ok("Escape closes it", True)
        screen.click(*there, button=3); p.see("Rename", s=4); time.sleep(0.3)
        screen.click(*at(p, "Rename")); time.sleep(0.6)
        p.until(lambda f: f.field and f.field.value == "Water the seedlings", "its name to be changed", 4)
        ok("what's pressed in it is done", True)
        screen.key("Escape")
    finally: p.quit()

def mouse(screen, rig, hand=None, p=None):
    """What a mouse has besides its first button. `hand` is what moves it, where that isn't X."""
    hand, mine = hand or screen, p is None
    p = p or Windowed(screen, rig, name="mouse")
    try:
        if mine: w = p.window()[0]; p.see("Water the seedlings", s=20); screen.focus(w)
        time.sleep(1)
        top = lambda name: lambda f: any(name in t.text and t.rect.y < 45 for t in f.texts)
        hand.click(*at(p, "Water the seedlings")); p.until(top("Water the seedlings"), "a chat in front", 8)
        hand.click(*at(p, "Sweep the attic stairs")); p.until(top("Sweep the attic stairs"), "another in front", 8)
        hand.click(700, 300, button=8); p.until(top("Water the seedlings"), "the one before", 6)
        hand.click(700, 300, button=9); p.until(top("Sweep the attic stairs"), "the one after", 6)
        ok("Back and Forward go back and forward", True)
        hand.click(*at(p, "Water the seedlings"), button=3); p.see("Rename", s=4); time.sleep(0.3)
        hand.click(700, 640); p.until(lambda f: not f.has("Rename"), "the menu gone", 4)
        ok("the right button opens a menu, a press elsewhere closes it", True)
        p.mine(); p.say("TABLE 40 6"); p.done(); time.sleep(1)
        # (a cell in the middle: where it is says how far the table's gone)
        one = p.see("r3c5", s=10)
        there = one.rect.x
        for _ in range(3): hand.click(there + 4, one.rect.y + 4, button=7); time.sleep(0.05)
        p.until(lambda f: not any(t.text == one.text and abs(t.rect.x - there) < 40 and abs(t.rect.y - one.rect.y) < 3 for t in f.texts), "the table gone sideways", 4)
        ok("a wheel to the side moves a wide table", True)
    finally:
        if mine: p.quit()

def tells(screen, rig):
    """Its notifications, to a stand-in for the desktop's (shell.py)."""
    from shell import Desktop as Stands
    desk = Stands(screen.address)
    p = Windowed(screen, rig, name="tells")
    try:
        w = p.window()[0]
        p.see("Water the seedlings", s=20); screen.focus(w); time.sleep(0.6)
        first = p.mine()
        p.say(p.fresh("looked at")); p.show("The short answer is", 20); p.done(); time.sleep(1.5)
        ok("nothing's posted of a chat in front of the person", not [c for c in desk.calls if c[0] == "Notify"], desk.calls)
        p.say("SLOW 40"); p.until(p.is_working, "working", 8)
        screen.elsewhere()
        n = desk.last("Notify", 25)
        ok("a chat that ends while they're elsewhere is told of, by name and with what it said", n[3] == first and n[4] == "done" and n[6]["desktop-entry"] == "baude-blood", n)
        screen.focus(w); time.sleep(0.5)
        second = p.mine()
        asked = p.rig.ids[p.key_of_chat]
        p.say("ASK"); screen.elsewhere()
        n = desk.last("Notify", 15)
        ok("one that asks is too", n[3] == second, n)
        # (one that's looked at takes its notification back: so the one pressed is of a chat that isn't in front)
        screen.focus(w); time.sleep(0.5)
        third = p.mine()
        asked = p.rig.ids[p.key_of_chat]
        p.say("SLOW 40"); p.until(p.is_working, "working", 8)
        p.go_to(first); screen.elsewhere()
        n = desk.last("Notify", 25)
        ok("and one behind another", n[3] == third, n)
        desk.signal("ActionInvoked", "us", desk.n, "default")
        p.until(lambda f: f.page == asked, "the chat it's about in front", 6)
        ok("pressed, the chat it's about is in front", True)
    finally: p.quit()

def pastes(screen, rig):
    """What's more than words, from another program."""
    p = Windowed(screen, rig, name="pastes")
    try:
        w = p.window()[0]
        p.see("Water the seedlings", s=20); screen.focus(w); time.sleep(0.6)
        p.mine()
        screen.click(p.now.size[0] / 2 + 100, p.now.size[1] - 54); time.sleep(0.4)
        screen.board(rigs.png(320, 200, (200, 80, 40)), "image/png")
        screen.key("ctrl+v"); time.sleep(1.5)
        screen.picture(TOP / ".tmp/shots/linux-pasted.png")
        p.need("Remove ", 5)
        ok("a picture another program copied is attached", True)
        screen.board("<p><b>Lamp</b> oil</p>", "text/html"); screen.key("ctrl+v")
        p.until(lambda f: f.field and "**Lamp** oil" in f.field.value, "a page's words with their marks", 4)
        ok("a page's words come with their marks", True)
    finally: p.quit()

def record(screen, rig):
    """Record in a window: a page's slips, as it's opened and as one types, and what's missing to find them with."""
    import checks.record as books
    from shell import HARPER
    notes = screen.tmp / "notes"; notes.mkdir()
    tools = screen.tmp / "tools"; tools.mkdir()
    b = books.books(); b["records"][0].update(open=["Boats"], page="Boats"); b["records"][0]["pages"]["Boats"] = "We went over the brigde today\n"
    (notes / "records.json").write_text(json.dumps(b))
    env = {"BAUDE_APP": "record", "RECORD_BLOOD_DATA": str(notes), **dictionary(screen.tmp / "terms")}
    def red(p, word):
        """Whether the word is marked: points redder than words are, under it."""
        l = p.until(lambda f: next((t.rect for t in f.texts if word in t.text), None), word, 8)
        at = screen.picture(screen.tmp / "red.png")
        r = subprocess.run(["magick", str(at), "-crop", f"{int(l.w) + 4}x{int(l.h / 2) + 10}+{int(l.x)}+{int(l.y + l.h / 2)}", "+repage", "rgb:-"], capture_output=True, env={"PATH": "/usr/bin:/bin", "HOME": str(screen.tmp)}).stdout
        return sum(r[i] > r[i + 2] + 90 and r[i] > r[i + 1] + 60 for i in range(0, len(r) - 2, 3)), sum(r[i + 2] > r[i] + 90 for i in range(0, len(r) - 2, 3))
    def until_red(p, word, blue=False, s=8):
        end = time.time() + s
        while time.time() < end:
            if red(p, word)[blue] > 6: return True
            time.sleep(0.2)
        return False
    def settings(p):
        screen.key("ctrl+comma")
        p.see("=General", 5); p.press("=General")
        books.down_to(p, "Check Spelling", p.see("Full-width text", 5).rect)
    p = Windowed(screen, rig, name="record", env=env)
    try:
        w = entry(p, "record-blood")
        ok("a page's misspelt word is marked as it's opened", until_red(p, "brigde"))
        screen.focus(w[0]); time.sleep(0.3)
        settings(p)
        p.show("Spelling uses Enchant. Grammar needs harper-ls.", 6)
        screen.picture(TOP / ".tmp/shots/linux-record-settings.png")
        ok("with no harper-ls, settings say what grammar needs", True)
    finally: p.quit()
    (tools / "harper-ls").write_text(HARPER); (tools / "harper-ls").chmod(0o755)
    p = Windowed(screen, rig, name="record", env={**env, "PATH": f"{tools}:{os.environ['PATH']}"})
    try:
        w = p.window()[0]
        ok("again as it's opened again", until_red(p, "brigde"))
        screen.focus(w)
        l = p.until(lambda f: next((t.rect for t in f.texts if "brigde" in t.text), None), "the line", 4)
        screen.click(l.x + l.w - 3, l.y + l.h / 2); screen.key("End"); screen.key("Return")
        screen.type("Boats in the the watter today ")
        ok("a word misspelt just now is marked, once the typing rests", until_red(p, "watter"))
        ok("and a doubled one, as grammar", until_red(p, "watter", True))
        screen.picture(TOP / ".tmp/shots/linux-record.png")
        settings(p); time.sleep(0.4)
        ok("with both there, settings say nothing's missing", not p.now.has("harper-ls") and not p.now.has("Enchant"))
    finally: p.quit()

def multiplex(screen, rig):
    """Multiplex in a window: a shell in it, typed in, with Ctrl as a terminal has it."""
    p = Windowed(screen, rig, name="multiplex", env={"BAUDE_APP": "multiplex"})
    try:
        w = entry(p, "multiplex-blood")
        screen.focus(w[0]); time.sleep(1.5)
        p.see("Multiplex", s=10)
        screen.picture(TOP / ".tmp/shots/linux-multiplex.png")
        screen.click(p.now.size[0] / 2, p.now.size[1] / 2); time.sleep(0.4)
        screen.type("echo said $((40"); screen.key("shift+equal"); screen.type("2))"); screen.key("Return")
        p.show("said 42", 8)
        ok("what's typed goes to its shell", True)
        screen.type("sleep 100"); screen.key("Return"); time.sleep(0.5); screen.key("ctrl+c"); screen.type("echo free"); screen.key("Return")
        p.until(lambda f: sum(t.text.strip().endswith("free") for t in f.texts) >= 1 and f.has("^C"), "its prompt back", 6)
        ok("Ctrl+C stops what runs", True)
        screen.board("echo from elsewhere"); screen.key("ctrl+shift+v"); time.sleep(0.4); screen.key("Return")
        p.show("from elsewhere", 6)
        ok("Ctrl+Shift+V pastes", True)
        screen.picture(TOP / ".tmp/shots/linux-multiplex-2.png")
    finally: p.quit()

def windows(screen, rig):
    """A second window: its own keys and pointer, whichever's in front; closed, the first goes on."""
    p = Windowed(screen, rig, name="windows")
    try:
        a = p.window()[0]
        p.see("Water the seedlings", s=20); screen.focus(a); time.sleep(0.5)
        screen.key("ctrl+shift+n")
        end = time.time() + 8
        while len(all := [w for w in screen.windows() if w[2]]) < 2 and time.time() < end: time.sleep(0.05)
        ok("a second window opens, of the same entry", len(all) == 2 and all[1][2] == all[0][2], all)
        b = next(w[0] for w in all if w[0] != a)
        def moved(w, what):
            """How much of the screen changes by it within half a second."""
            at = [screen.picture(screen.tmp / "a.png")]; what(); time.sleep(0.6); at.append(screen.picture(screen.tmp / "b.png"))
            r = subprocess.run(["magick", "compare", "-metric", "AE", str(screen.tmp / "a.png"), str(screen.tmp / "b.png"), "null:"], capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "HOME": str(screen.tmp)})
            return float(r.stderr.split()[0])
        screen.focus(b); time.sleep(1.5)
        screen.picture(TOP / ".tmp/shots/linux-second.png")
        n = moved(b, lambda: screen.key("ctrl+k"))
        ok("its keys are its own", n > 5000, n)
        screen.key("Escape"); time.sleep(0.5)
        screen.close(b); end = time.time() + 5
        while len([w for w in screen.windows() if w[2]]) > 1 and time.time() < end: time.sleep(0.05)
        ok("closed, the first goes on", not p.over() and len([w for w in screen.windows() if w[2]]) == 1)
        screen.focus(a); time.sleep(0.5)
        n = moved(a, lambda: screen.key("ctrl+k"))
        ok("and has its keys", n > 5000, n)
    finally: p.quit()

def wayland(screen, rig):
    """The same under Wayland: KDE's compositor drawing to nowhere. (Its keys aren't pressed: nobody but the compositor may there; the app's own are.)"""
    import types, parts
    at = types.SimpleNamespace(at=pathlib.Path(tempfile.mkdtemp(prefix="bb-wl-")))
    # (its window without a frame, at the corner: where a thing's drawn is where it's pressed)
    (at.at / "home/.config").mkdir(parents=True)
    (at.at / "home/.config/kwinrulesrc").write_text("[General]\ncount=1\nrules=1\n\n[1]\nDescription=all\nposition=0,0\npositionrule=2\nnoborder=true\nnoborderrule=2\n")
    x, more = parts.wayland(at)
    # (what the app is started in takes that folder's name from it: the whole path does without)
    env = {**screen.env(), "WAYLAND_DISPLAY": more["XDG_RUNTIME_DIR"] + "/bb"}
    env.pop("DISPLAY")
    p = None
    try:
        t = time.time()
        p = Windowed(types.SimpleNamespace(env=lambda: env), rig, name="wayland")
        p.see("Water the seedlings", s=25)
        print(f"    drawn after {time.time() - t:.1f} s, {p.now.size}")
        ok("a window with the chat list", True)
        mouse(None, rig, Hand(more["XDG_RUNTIME_DIR"] + "/bb"), p)
        p.mine()
        p.type("Under Wayland"); p.until(lambda f: p.box.value == "Under Wayland", "what's typed", 4)
        paste = lambda kind, what: (subprocess.run(["wl-copy", "-t", kind], input=what, env={"PATH": "/usr/bin:/bin", "HOME": str(at.at), **more}, timeout=6, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL), p.key("cmd+v"))
        paste("image/png", rigs.png(320, 200, (200, 80, 40))); p.need("Remove ", 5)
        ok("a picture another program copied is attached", True)
        p.key("cmd+a"); p.key("cmd+c"); time.sleep(0.5)
        got = subprocess.run(["wl-paste", "-n"], env={"PATH": "/usr/bin:/bin", "HOME": str(at.at), **more}, capture_output=True, timeout=6).stdout
        ok("what's copied is there for another program", got == b"Under Wayland", got)
    finally:
        try:
            if p: p.quit()
        finally: x.terminate(); x.wait(); shutil.rmtree(at.at, ignore_errors=True)

CHECKS = {"first": first, "keys": keys, "menus": menus, "mouse": mouse, "tells": tells, "pastes": pastes, "record": record, "multiplex": multiplex, "windows": windows, "wayland": wayland}
def main():
    screen, bad = Screen(), 0
    try:
        for name in sys.argv[1:] or CHECKS:
            print(name)
            try: CHECKS[name](screen, rigs.running())
            except Exception as e: bad += 1; print("WRONG", name, *(f"{type(x).__name__} {str(x)[:700]}" for x in (e.__context__, e) if x), sep="  ")
    finally: screen.end()
    print(f"{done} ok" + (f", {bad} not" if bad else ""))
    return bad

if __name__ == "__main__": sys.exit(main())
