"""Checks, each done as a person does it in the running app: `test/day.py` runs them side by side.

    @check("D-26", "D-53", ways=(DARK, LIGHT_NARROW))
    def menus(p):
        "A menu's button closes it, and it stays closed."      # said when it fails
        p.press("open-menu") ...

`p` is a person (person.py) at an app of the check's own, its list of chats in sight. What a check needs first and isn't there raises NotBuilt
(`p.need`), anything else that isn't as it should be raises Wrong (`expect`; `quick` for a limit of time or frames, which isn't measured while the Mac saves
power). A chat to send in: p.mine(), an idle one nobody else uses.
The numbers are of a list that is not kept here.
"""
import collections, fcntl, functools, json, pathlib, re, subprocess, time
from person import *

WIDE, NARROW = (1100, 760), (800, 600)
Way = collections.namedtuple("Way", "light size touch", defaults=(False,))      # touch: a finger's, in the page
DARK, LIGHT, DARK_NARROW, LIGHT_NARROW = Way(False, WIDE), Way(True, WIDE), Way(False, NARROW), Way(True, NARROW)
BOTH = (DARK, LIGHT_NARROW)
ALL = []


class NotBuilt(Exception):
    """There's no such thing in the app yet."""


class Check:
    def __init__(self, f, ids, ways, near, own, seconds, web, record, settings, app):
        self.f, self.ids, self.ways, self.near, self.own, self.seconds, self.web, self.record, self.settings, self.app = f, ids, ways, near, own, seconds, web, record, settings or {}, app
        self.name, self.what = f.__name__, (f.__doc__ or f.__name__).strip().splitlines()[0]


def check(*ids, ways=BOTH, near=False, own=False, s=45, web=False, record=None, settings=None, app=None):
    """near: the app goes by the link that can be cut; own: a rig of its own, for what would disturb the others; web: in the page too, or "only" there; record: in the Record app, on the notebooks
    it gives (a function); settings: what the app's settings.json has as it starts; app: another of the suite's ("multiplex"), as its BAUDE_APP."""
    def put(f):
        ALL.append(Check(f, ids, ways, near or own, own, s, web, record, settings, app))
        return f
    return put


class Hand:
    """What a check has besides person.py's: the app's own places."""

    @property
    def pane(self):
        """Where the chat is read: right of the list, over the box, left of a side panel."""
        f, x = self.now, self.edge
        box = self.box
        return Rect(x, 48, box.rect.right - x + 12, box.rect.y - 48)

    @property
    def edge(self):
        try:
            return self.side.right
        except Wrong:
            return 0

    def read(self, f=None, inside=None):
        """The lines of the chat itself, in its place: not a notice's or a tip's lying over it, which are drawn after the window's head."""
        f, pane, x = f or self.now, inside or self.pane, self.edge
        n = next((i for i, l in enumerate(f.lines) if l.rect.bottom < 46 and l.rect.x > x), len(f.lines))
        return [l for l in f.lines[:n] if l.seen.meets(pane)]

    def need(self, name, s=2.5, **how):
        try:
            return self.see(name, s, **how)
        except Wrong:
            raise NotBuilt(name)

    def any(self, *names, s=2.5, **how):
        """The first of several names a thing may go by."""
        try:
            return self.until(lambda f: next((h for h in (f.find(n, **how) for n in names) if h), None), " or ".join(names), s)
        except Wrong:
            raise NotBuilt(" or ".join(names))

    @property
    def box(self):
        """The chat's message box: the lowest box there is right of the list."""
        def at(f):
            boxes = [c for c in f.controls if c.role == "field" and (c.rect.x >= 100 or f.size[0] < 500) and c.rect.y > f.size[1] * 0.3]
            return max(boxes, key=lambda c: c.rect.bottom) if boxes else None
        try:
            return self.until(at, "the message box", 3)
        except Wrong:
            raise NotBuilt("the message box")

    def mine(self):
        """Opens an idle chat no other check uses; its title."""
        title = self.go_to(self.spare())
        if self.box.value:                      # (in a long run they come round again, with what another check left in the box)
            self.press(self.box)
            self.key("cmd+a")
            self.key("backspace")
            self.until(lambda f: not self.box.value, "an empty box", 3)
        return title

    def on_model(self, name):
        """The open chat on this model, picked in its header if it's on another (in a long run a spare chat may have been left on one with no effort)."""
        head = Rect(self.edge, 0, 2000, 44)
        said = lambda f: f.find(name, inside=head) or f.find(name.split()[0] + "…", inside=head)      # (cut short in a narrow window)
        if not said(self.now):
            self.press(self.any("Opus", "Sonnet", "Haiku", "Fable", "Default", inside=head))
            self.rest(0.3)
            self.type(name)                     # (a long list: the search over it has the keys)
            self.settle(0.3, 3)                 # (the rows move up as others go)
            self.press(self.need(name, kind="text", inside=Rect(0, 90, 2000, 2000)))      # (under the search box)
            self.until(said, name + " in the header", 6)
            self.rest(0.3)

    def spare(self):
        """The title of an idle chat no other check uses."""
        at = self.rig.root / "taken"
        chats = {c["id"]: c for h in ("workshop", "attic") for c in self.rig.host(h).chats().values()}
        free = [k for k in self.rig.ids if re.fullmatch(r"rest-\d+|group-\d-\d+", k)]
        for _ in free:
            with open(at, "a+") as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                f.seek(0)
                n = len(f.read())
                f.write(".")
            self.key_of_chat = free[n % len(free)]
            c = chats.get(self.rig.ids[self.key_of_chat]) or {}
            if not c.get("bot") and not c.get("archived") and c.get("title"):    # (in a long run they come round again, some made a Bot by then)
                break
        return c["title"]

    def go_to(self, title):
        for left in (2, 1, 0):
            self.go(title)
            self.until(lambda f: f.lines and self.box, "the chat")
            try:                                # (the list may have moved between a look at it and the press: another chat was opened)
                row = self._row[0]
                self.chat_shown(tidy(getattr(row, "text", "") or getattr(row, "name", "")) or tidy(title), 2)
                break
            except Wrong:
                if not left:
                    raise
        try:
            self.until(lambda f: f.words(self.pane), "its text", 3)
        except Wrong:
            pass                                # (a chat may have nothing in it)
        self.settle(0.25, 6)
        return title

    def chat_shown(self, title, s=4, what=""):
        """That chat is the one shown: by its name at the top, as much of it as there's room for."""
        same = lambda t: t == title or (t.endswith("…") and len(t) > 4 and title.startswith(t[:-1].rstrip()))
        few = lambda t: len(title[:3].rstrip()) < len(t) <= 4 and t.endswith("…") and title.startswith(t[:-1].rstrip())
        # (with large text it has none for the name: its lists are cut short too)
        none = lambda f: f.size[0] < 1000 and sum(tidy(l.text).endswith("…") for l in f.lines if l.rect.bottom <= 48) > 1
        top = self.until(lambda f: next((t for l in f.lines if l.rect.bottom <= 48 for t in [tidy(l.text)] if same(t) or few(t)), "…" if none(f) else None), f"{what or title!r} at the top", s)
        if top == "…" or few(top):                            # (a narrow window's header may have room for three letters, or with large text for none: then its row in the list is the one that's lit)
            # (one opened from the palette, or gone back to, may have its row out of sight)
            if not any(self.side.meets(l.seen) and tidy(l.text) == title for l in self.now.lines):
                self.row(title)
            self.move((self.pane.cx, self.pane.cy))
            self.until(lambda f: self.lit(title, f), f"{what or title!r} lit in the list", s)

    def lit(self, named, f=None):
        """Whether that row of the list is the one that's open. (The pointer over it lights it too: move it away first.)"""
        f = f or self.now
        rows = [l for l in f.lines if self.side.meets(l.seen) and tidy(l.text) == named]
        return any(f.fill(l.rect.x + 2, l.rect.cy) != f.fill(self.side.x + 2, l.rect.cy) for l in rows)

    def say(self, text, clear=False):
        """Types it in the chat's box and sends it."""
        self.press(self.box)
        self.type(text)
        self.key("cmd+enter")

    def fresh(self, stem="note"):
        """Words nobody else says."""
        self.n = getattr(self, "n", 0) + 1
        return f"{stem} {int(time.time() * 1000) % 1000000}-{self.n}"

    def is_working(self, f=None):
        f = f or self.now
        return any(f.find(n, kind="control") for n in ("=Stop", "Stop (Esc)", "media-playback-stop")) or bool(f.find("media-playback-stop"))

    def done(self, s=20):
        self.until(lambda f: not self.is_working(f), "the turn's end", s)

    def host_has(self, words, host="workshop", chat=None):
        """How many of the person's messages with these words the host's chat has."""
        n = 0
        for r in self.rig.said(chat or self.key_of_chat, host):
            if r.get("type") == "user":
                c = r["message"]["content"]
                n += words in (c if isinstance(c, str) else " ".join(x.get("text", "") for x in c if isinstance(x, dict)))
        return n

    def bubble(self, words, f=None):
        return (f or self.now).find(words, kind="text", inside=self.pane, last=True)

    def pixels(self, rect=None):
        """Pixels of what's drawn now: get(x, y) in points -> (r, g, b)."""
        import side as sides
        path = self.shot(f"pixels-{os.getpid()}-{id(self)}.png")      # (an `id` alone is the same in two checks begun from one process)
        w, h = sides.png_size(path)
        data = subprocess.run([sides.FFMPEG, "-v", "error", "-i", str(path), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout
        path.unlink()
        scale = w / self.now.size[0]

        def get(x, y):
            i = (min(h - 1, int(y * scale)) * w + min(w - 1, int(x * scale))) * 3
            return tuple(data[i:i + 3])
        return get


def coloured(get, r, far=60, step=0.5):
    """The strongest colour (not a grey) in a place, or None."""
    best, x = (0, None), r.x
    while x < r.right:
        y = r.y
        while y < r.bottom:
            c = get(x, y)
            if max(c) - min(c) > best[0]:
                best = (max(c) - min(c), c)
            y += step
        x += step
    return best[1] if best[0] >= far else None


def expect(ok, what):
    if not ok:
        raise Wrong(what)


def hand(cls):
    """A platform's person with the app's own places."""
    return type(cls.__name__, (Hand, cls), {})


def load():
    import importlib
    for f in sorted(pathlib.Path(__file__).parent.glob("*.py")):
        if f.stem[0] != "_" or (f.stem == "_left" and os.environ.get("BAUDE_HARNESS_TEST")):
            importlib.import_module(f"checks.{f.stem}")
    # (two of one name in two files: each goes by its file's too, or only the first would ever be run)
    seen = collections.Counter(c.f.__name__ for c in ALL)
    for c in ALL:
        if seen[c.f.__name__] > 1:
            c.name = c.f.__module__.split(".")[-1] + "_" + c.f.__name__
    return ALL
