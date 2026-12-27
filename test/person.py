"""A person at the app: one vocabulary for the desktop app (with no window on the screen), the web page and Android.

    p = Desktop(rig.Rig())                      # or Web(rig.Rig()), or Phone(rig.Rig(), "emulator-5554")
    p.press("Repaint the hands")                # by what it says, is called, or its icon's name; moves there, presses, lets go
    w = p.watch()
    p.type("SLOW 40"); p.key("cmd+enter")
    p.see("SLOW 40", kind="text")               # waits; Wrong is raised when it doesn't come
    w.stop().always("SLOW 40", after="SLOW 40").still("Juniper")
    p.quit()

What's on screen and where is what the app itself says it drew (views/dump.blood), frame by frame: words, controls, marks, the pointer's shape.
Points, from the window's top left. `patience` is how long anything is waited for.
"""
import base64, shutil, collections, contextlib, functools, json, os, pathlib, re, select, signal, subprocess, sys, threading, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig as rigs

TOP = HERE.parent
CMD, SHIFT, OPT, CTRL = 1, 2, 4, 8
MODS = {"cmd": CMD, "shift": SHIFT, "opt": OPT, "ctrl": CTRL}
EV = dict(tick=1, resize=2, move=3, down=4, up=5, wheel=6, key=7, text=8, blur=12, focus=13, mods=14, key_up=18)
KEYS = {"enter": 13, "esc": 27, "tab": 9, "space": 32, "backspace": 127, "delete": 0xF728, "up": 0xF700, "down": 0xF701, "left": 0xF702, "right": 0xF703, "home": 0xF729, "end": 0xF72B,
        "pageup": 0xF72C, "pagedown": 0xF72D, **{f"f{i}": 0xF703 + i for i in range(1, 13)}}
ROLES = ["group", "grid", "scroll", "list", "item", "heading", "label", "button", "field", "switch", "dialog", "embed"]
CHECKED, EXPANDED, SELECTED, DISABLED, READ_ONLY = 1, 2, 4, 8, 32
PRECISE, BEGAN, CHANGED, ENDED = 0x400000, 2, 3, 5


class Wrong(AssertionError):
    """What a person expected to see and didn't."""


LATE = []                                       # what was too slow while the Mac saved power


def quick(ok, what):
    """A limit of time, of frames or of what one costs: past it is wrong, but not measured while the Mac saves power (day.py says so)."""
    if not ok:
        if not rigs.low_power():
            raise Wrong(what)
        LATE.append(what)


class Rect(collections.namedtuple("Rect", "x y w h")):
    __slots__ = ()
    right = property(lambda r: r.x + r.w)
    bottom = property(lambda r: r.y + r.h)
    cx = property(lambda r: r.x + r.w / 2)
    cy = property(lambda r: r.y + r.h / 2)

    def holds(r, x, y):
        return r.x <= x < r.right and r.y <= y < r.bottom

    def meets(r, o):
        return r.x < o.right and o.x < r.right and r.y < o.bottom and o.y < r.bottom

    def __str__(r):
        return "%g,%g %gx%g" % tuple(r)


@functools.lru_cache(None)
def icons():
    """Every icon's letter in the icon face, by its name: go-down for GoDown."""
    text = (TOP / "look/icons.blood").read_text()
    kebab = lambda s: re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "-", s).lower()
    whole = {chr(int(code, 16)): kebab(name) for name, code in re.findall(r'\.(\w+) => "\\u\{(\w+)\}"', text)}
    # (those with a part seen through are drawn as two)
    two = {chr(int(c, 16)): n for name, a, b in re.findall(r'\.(\w+) => \("\\u\{(\w+)\}", "\\u\{(\w+)\}"', text) for c, n in ((a, kebab(name)), (b, "faint"))}
    return whole | two


class Words(collections.namedtuple("Words", "rect seen size face ink text")):
    """A run of text as it was drawn; `seen` is the part of it in sight."""
    __slots__ = ()
    kind = "text"
    name = property(lambda t: icons().get(t.text, t.text))
    icon = property(lambda t: icons().get(t.text))


class Control(collections.namedtuple("Control", "rect seen id role name value flags")):
    """Something that takes a press."""
    __slots__ = ()
    kind = "control"
    on = property(lambda c: bool(c.flags & CHECKED))
    open = property(lambda c: bool(c.flags & EXPANDED))
    selected = property(lambda c: bool(c.flags & SELECTED))
    off = property(lambda c: bool(c.flags & DISABLED))


Line = collections.namedtuple("Line", "rect seen text words")
tidy = lambda s: re.sub(r"[\s\u2063\u2064]+", " ", s).strip()


def as_still(texts):
    """What's said of the words but how strong a state dot is: one at work pulses all the time."""
    return [t[:10] + t[11:] if icons().get(t[11]) == "dot" else t for t in texts]


class Frame:
    """One frame, as the app says it drew it."""

    def __init__(self, d, before=None):
        self.n, self.ms, self.us, self.size, self.cursor, self.focus, self.hover, self.window, self.page = d["n"], d["ms"], d["us"], d["size"], d["cursor"], d["focus"], d["hover"], d["window"], d.get("page", "")
        self.drew = d.get("drew")                 # (the Mac app's: desktop/dump.blood)
        self.at = time.time()
        # (parts that are as they were aren't said again)
        self.raw = {k: d[k] if k in d else before.raw[k] if before else [] for k in ("text", "fill", "pic", "ctl", "tree", "scroll")}
        self.same = before is not None and all(self.raw[k] is before.raw[k] for k in self.raw if k != "text") and (self.raw["text"] is before.raw["text"] or as_still(self.raw["text"]) == as_still(before.raw["text"]))
        # (a moving picture going on to its next, where it is, is no movement of what's drawn: it never stops)
        self.plays = not self.same and before is not None and all(self.raw[k] is before.raw[k] for k in self.raw if k != "pic") and [x[:8] for x in self.raw["pic"]] == [x[:8] for x in before.raw["pic"]]

    @functools.cached_property
    def texts(self):
        return [Words(Rect(*t[:4]), Rect(*t[4:8]), t[8], t[9], t[10], t[11]) for t in self.raw["text"]]

    @functools.cached_property
    def tree(self):
        """id: (parent, role, name, value, flags)."""
        return {t[0]: (t[1], ROLES[t[6]] if t[6] < len(ROLES) else "?", t[7], t[8], t[9]) for t in self.raw["tree"]}

    @functools.cached_property
    def controls(self):
        """Back to front."""
        out = []
        for c in self.raw["ctl"]:
            _, role, name, value, flags = self.tree.get(c[8], (0, "", "", "", 0))
            # (kit.unlit says it in words: the flag would drop the press)
            if value == "dimmed" or value.endswith(", dimmed"):
                value, flags = value[:-8], flags | DISABLED
            out.append(Control(Rect(*c[:4]), Rect(*c[4:8]), c[8], role, name, value, flags))
        return out

    @functools.cached_property
    def lines(self):
        """What reads as one line, joined: words beside each other at one height."""
        out, buttons = [], None
        for t in self.texts:
            if t.icon or not t.text.strip() or t.ink[6:] == "00":
                continue
            for l in reversed(out[-12:]):
                r = l[0]
                if abs(t.rect.cy - r.cy) < max(3, min(t.rect.h, r.h) * 0.35) and -2.6 <= t.rect.x - r.right <= max(8, t.size * 0.7):
                    # (what lies half under a button is of the page that the button's page covers)
                    buttons = [c.rect for c in self.controls if c.role == "button"] if buttons is None else buttons
                    a, b = l[3][-1].rect, next((b for b in buttons if b.holds(t.rect.cx, t.rect.cy)), None)
                    if b and a.x < b.x - 1 and a.right > b.x + 1:
                        continue
                    gap = " " if t.rect.x - r.right > min(1.5, t.size * 0.07) and not l[2].endswith(" ") and not t.text.startswith(" ") else ""
                    l[0] = Rect(r.x, min(r.y, t.rect.y), t.rect.right - r.x, max(r.bottom, t.rect.bottom) - min(r.y, t.rect.y))
                    s = l[1]
                    l[1] = Rect(s.x, min(s.y, t.seen.y), t.seen.right - s.x, max(s.bottom, t.seen.bottom) - min(s.y, t.seen.y))
                    l[2] += gap + t.text
                    l[3].append(t)
                    break
            else:
                out.append([t.rect, t.seen, t.text, [t]])
        return [Line(*l) for l in out]

    @functools.cached_property
    def all(self):
        """Everything on screen, in the order it's drawn."""
        return tidy(" ".join(l.text for l in self.lines))

    def words(self, inside=None):
        return tidy(" ".join(l.text for l in self.lines if not inside or l.seen.meets(inside)))

    def has(self, words, inside=None):
        words = tidy(words)
        there = self.words(inside) if inside else self.all
        return words in there or words.replace(" ", "") in there.replace(" ", "")

    def find(self, name, kind=None, role=None, inside=None, nth=1, last=False):
        """The best match: a control or line that's all of it, then one it's part of. `=NAME` wants all of it."""
        whole, name = name.startswith("="), tidy(name[1:] if name.startswith("=") else name)
        ctl = [c for c in self.controls if (not role or c.role == role) and (not inside or c.seen.meets(inside))] if kind in (None, "control") else []
        txt = [] if role or kind == "control" else [l for l in self.lines if not inside or l.seen.meets(inside)]
        ico = [] if role or kind == "text" else [t for t in self.texts if t.icon == name and (not inside or t.seen.meets(inside))]
        # (a control that's called nothing is what it shows)
        named = [(c, tidy(c.name or c.value) or self.words(c.seen)) for c in ctl]
        for hits in ([c for c, n in named if n == name], [l for l in txt if tidy(l.text) == name], ico, *([] if whole else [[c for c, n in named if name in n], [l for l in txt if name in tidy(l.text)]])):
            if len(hits) >= nth:
                return hits[-nth] if last else hits[nth - 1]
        return None

    def under(self, x, y):
        """The control a press there would reach."""
        for c in reversed(self.controls):
            if c.seen.holds(x, y) and c.role != "scroll":       # (what it's in; the page tells it after what's in it)
                return c

    def fill(self, x, y):
        """The colour of what's behind a point, as said: the last mark that covers it."""
        for f in reversed(self.raw["fill"]):
            if Rect(*f[4:8]).holds(x, y) and not f[9] and f[8][6:] == "ff":
                return f[8]

    @property
    def carets(self):
        return [(Rect(*f[:4]), f[8]) for f in self.raw["fill"] if f[9] or (f[2] == 1.5 and 9 < f[3] < 60)]

    @property
    def field(self):
        """The box that has the keyboard, or None."""
        return next((c for c in self.controls if c.id == self.focus and c.role == "field"), None)

    def scrolled(self, inside):
        """How far down the thing that scrolls there is, or None."""
        for s in reversed(self.raw["scroll"]):
            if Rect(*s[:4]).holds(inside.cx, inside.cy):
                return s[5]


class Watch:
    """The frames from one moment to another, and what has to hold over all of them."""

    def __init__(self, p):
        # (counted from the first there ever was: a long check drops its oldest)
        self.p, self.first, self.frames = p, p.dropped + len(p.frames), None
        p.keep += 1

    def stop(self):
        if self.frames is None:
            self.frames = self.p.frames[max(self.first - self.p.dropped - 1, 0):] if self.first else self.p.frames[:]
            self.p.keep -= 1
        return self

    __enter__ = lambda self: self

    def __exit__(self, *_):
        self.stop()

    def _from(self, after):
        fs = self.stop().frames
        if after is None:
            return fs
        for i, f in enumerate(fs):
            if after(f) if callable(after) else f.has(after):
                return fs[i:]
        raise Wrong(f"{after!r} never showed in {len(fs)} frames")

    def always(self, words, after=None, inside=None):
        """In every frame, from the first that `after` is in."""
        for f in self._from(after):
            if not f.has(words, inside):
                raise Wrong(f"{words!r} was gone in frame {f.n}, {f.ms - self.frames[0].ms} ms in")
        return self

    def never(self, words, after=None, inside=None):
        for f in self._from(after):
            if f.has(words, inside):
                raise Wrong(f"{words!r} showed in frame {f.n}, {f.ms - self.frames[0].ms} ms in")
        return self

    def never_twice(self, words, after=None, inside=None):
        for f in self._from(after):
            # (a reply that quotes it isn't it again)
            n = f.words(inside).count(tidy(words)) - f.words(inside).count("“" + tidy(words))
            if n > 1:
                at = [str(l.rect) for l in f.lines if tidy(words) in tidy(l.text)]
                raise Wrong(f"{words!r} was there {n} times in frame {f.n}, {f.ms - self.frames[0].ms} ms in, at {' and '.join(at)}")
        return self

    def path(self, name, after=None, **how):
        """Where it was in each frame it was in: (frame, rect)."""
        out = []
        for f in self._from(after):
            hit = f.find(name, **how)
            if hit:
                out.append((f, hit.rect))
        return out

    def still(self, name, by=0.51, after=None, **how):
        """It didn't move."""
        at = self.path(name, after, **how)
        if not at:
            raise Wrong(f"{name!r} was in none of {len(self.frames)} frames")
        first = at[0][1]
        for f, r in at:
            if abs(r.x - first.x) > by or abs(r.y - first.y) > by:
                raise Wrong(f"{name!r} moved from {first} to {r} in frame {f.n}")
        return self

    def one_way(self, name, after=None, axis="y", by=0.51, **how):
        """It went one way and never back: no jump on the way."""
        at = [getattr(r, axis) for _, r in self.path(name, after, **how)]
        steps = [b - a for a, b in zip(at, at[1:]) if abs(b - a) > by]
        if any(s > 0 for s in steps) and any(s < 0 for s in steps):
            raise Wrong(f"{name!r} went back and forth: {[round(a, 1) for a in at if a is not None][:40]}")
        return self

    def smooth(self, inside, way=0, by=1.6):
        """What's read there moves as one thing, and only the way it's scrolled: way 1 is up the screen, -1 down it, 0 either."""
        fs = [f for f in self.stop().frames if not f.same]
        for a, b in zip(fs, fs[1:]):
            at = lambda f: {t: r for t, r in collections.Counter(tidy(l.text) for l in f.lines if len(l.text) > 12 and l.seen.meets(inside)).items() if r == 1}
            ones = at(a).keys() & at(b).keys()
            y = lambda f: {tidy(l.text): l.rect.y for l in f.lines if l.seen.meets(inside)}
            ya, yb = y(a), y(b)
            # (gone further than the window's height, by the page's own word, nothing of what was there is left: words met again are said twice)
            sa, sb = a.scrolled(inside), b.scrolled(inside)
            if sa is not None and sb is not None:
                rows, by_itself = sb // 100000 - sa // 100000, sb % 100000 - sa % 100000
                if abs(rows) > 1 or rows == 0 and abs(by_itself) > inside.h:
                    if way and rows == 0 and way * by_itself < 0: raise Wrong(f"it jumped back by {abs(by_itself):.0f} pt in frame {b.n}, by its own word")
                    continue
            # (a page never changes the order of its lines: where it has, a throw went past what was there and the same words are said further on)
            both = sorted((t for t in ones if t in ya and t in yb), key=ya.get)
            if any(yb[m] > yb[n] + by for m, n in zip(both, both[1:]) if ya[n] > ya[m] + by):
                continue
            went = [yb[t] - ya[t] for t in both]
            if len(went) < 4:
                continue
            most = sorted(went)[len(went) // 2]
            apart = [w for w in went if abs(w - most) > by]
            if len(apart) * 5 > len(went) * 2:      # (a line may be said twice in a chat)
                raise Wrong(f"lines moved apart in frame {b.n}: by {min(went):.1f} and {max(went):.1f} pt")
            if way and way * most > by:
                raise Wrong(f"it jumped back by {abs(most):.0f} pt in frame {b.n}: {[(t[:24], round(ya[t]), round(yb[t])) for t in both[:6]]}, the page at {sa} and then {sb}")
        return self

    def never_blank(self, inside=None, least=1, after=None):
        """Some words in every frame; `inside` may be a function of the frame."""
        for f in self._from(after):
            at = inside(f) if callable(inside) else inside
            if len([l for l in f.lines if not at or l.seen.meets(at)]) < least:
                raise Wrong(f"nothing was drawn {'in ' + str(at) if at else ''} in frame {f.n}, {f.ms - self.frames[0].ms} ms in")
        return self

    def within(self, words, frames, since=None):
        """It's there no later than so many frames after the first event was taken (or after the moment `since`, in the app's ms)."""
        fs = self.stop().frames
        did = [d for d in self.p.did if d["n"] >= fs[0].n] if fs else []
        n = did[0]["n"] if did and since is None else next((f.n for f in fs if since and f.ms >= since), fs[0].n)
        for f in fs:
            if f.n > n and f.has(words):
                quick(f.n - n <= frames, f"{words!r} came {f.n - n} frames after, not {frames}: {f.ms - (did[0]['ms'] if did else fs[0].ms)} ms")
                return self
        raise Wrong(f"{words!r} never came")

    def cost(self):
        """Each frame's processor time in ms."""
        return [f.us / 1000 for f in self.stop().frames]


class Person:
    """What's the same on every platform. A platform gives _move, _button, _wheel, _key, _text, _resize, _shot."""
    patience = 4.0
    slow = 1.0  # times that, for what draws slowly
    mac = True

    def _begin(self):
        self.acted, self.frames, self.dropped, self.keep, self.did, self.said, self.news = 0, [], 0, 0, [], [], threading.Condition()
        self.mouse, self.mods, self.win, self.others = (0.0, 0.0), 0, 0, {}
        self._row = (None, "")
        self.beats = self.drawn = self.told = 0

    def _line(self, line):
        """Something the app said of a frame or of an event."""
        d = json.loads(line)
        with self.news:
            if "beats" in d:
                self.beats, self.drawn, self.told = d["beats"], d["n"], self.told + 1      # (what moves by itself went on, so often so far)
            elif "did" in d:
                self.did.append(d)
            elif d["window"] != self.win:
                self.others[d["window"]] = Frame(d, self.others.get(d["window"]))
            else:
                self.frames.append(Frame(d, self.frames[-1] if self.frames else self.others.get(self.win)))
                if not self.keep and len(self.frames) > 1200:
                    del self.frames[:600]
                    self.dropped += 600
            self.news.notify_all()

    # Looking

    @property
    def now(self):
        if not self.frames:
            self.until(lambda f: True, "the first frame", 20)
        return self.frames[-1]

    def watch(self):
        return Watch(self)

    def last(self, what):
        """The last "down", "up", "key" or "text" the app took: its `n` is the frame before it, `ms` when."""
        kinds = {"down": ("post 4", "mousePressed"), "up": ("post 5", "mouseReleased"), "key": ("post 7", "key"), "text": ("post 8", "text")}[what]
        hit = next((d for d in reversed(self.did) if d["did"] in kinds), None)
        if not hit:
            raise Wrong(f"the app says of no {what} that it took it: {[d['did'] for d in self.did[-8:]]}")
        return hit

    def until(self, ready, what, s=None):
        """The first frame from now on that `ready` is true of; what it gave."""
        end = time.time() + (s or self.patience) * rigs.longer()
        with self.news:
            while True:
                got = ready(self.frames[-1]) if self.frames else None
                if got:
                    return got
                if self.over():
                    raise Wrong(f"the app ended while waiting for {what}: {self.last_words()}")
                left = end - time.time()
                if left <= 0:
                    raise Wrong(f"never came: {what}. On screen: {self.frames[-1].all[:700] if self.frames else 'nothing'}")
                self.news.wait(min(left, 0.25))

    def see(self, name, s=None, **how):
        return self.until(lambda f: f.find(name, **how), name, s)

    def gone(self, name, s=None, **how):
        self.until(lambda f: not f.find(name, **how), f"{name} gone", s)

    def show(self, words, s=None, inside=None):
        """The words are on screen, over as many lines and looks as it takes."""
        self.until(lambda f: f.has(words, inside), words, s)

    def lack(self, words, s=None, inside=None):
        self.until(lambda f: not f.has(words, inside), f"{words} gone", s)

    def rest(self, s):
        time.sleep(s)

    def settle(self, quiet=0.15, s=None):
        """Until what's drawn has stopped changing, `quiet` after what was last done too: that may not have been drawn yet."""
        end = time.time() + (s or self.patience) * (1.5 if rigs.longer() > 1 else 1)      # (not three times: some looks never settle)
        while time.time() < end:
            f = next((f for f in reversed(self.frames) if not f.same and not f.plays), None)
            if f and time.time() - max(f.at, self.acted) > quiet:
                return self.now
            time.sleep(0.01)
        raise Wrong(f"still moving after {s or self.patience} s")

    def cursor(self, shape, s=1.0):
        """hand, text, sideways, upways or arrow."""
        self.until(lambda f: f.cursor == shape, f"the pointer as {shape} (it's {self.now.cursor})", s)

    # The pointer

    def _spot(self, at, **how):
        if isinstance(at, str):
            at = self.see(at, **how)
        if isinstance(at, Rect):
            return at.cx, at.cy
        if isinstance(at, tuple) and len(at) == 2:
            return at
        return at.seen.cx, at.seen.cy

    def move(self, at, steps=1, **how):
        """The pointer goes there, in one go or along the way."""
        x, y = self._spot(at, **how)
        x0, y0 = self.mouse
        for i in range(1, steps + 1):
            self._move(x0 + (x - x0) * i / steps, y0 + (y - y0) * i / steps)
            if steps > 1:
                time.sleep(0.008)
        self.mouse = (x, y)
        return x, y

    hover = move

    def press(self, at, times=1, button=0, mods="", **how):
        """Moves there, presses and lets go, where a press reaches what was meant."""
        for _ in range(4):
            row, n = at is self._row[0], len(self.did)
            hit = self._press(at, times, button, mods, **how)
            if not row or isinstance(self, Phone):
                return hit
            # (the list may have moved just then: other chats begin and end)
            named, (x, y) = tidy(getattr(self._row[0], "text", "") or getattr(self._row[0], "name", "") or self._row[1]), self.mouse
            with self.news:
                if not self.news.wait_for(lambda: any(d["did"] in ("post 5", "mouseReleased") for d in self.did[n:]), 2 * self.slow):
                    raise Wrong(f"the app hasn't taken the press on {named!r} after {2 * self.slow:.0f} s: {[d['did'] for d in self.did[n:]]}")
            down, up = self.last("down")["n"], self.did[-1]["n"]
            first = max((f.n for f in self.frames if f.n <= down), default=0)
            # (a right press's menu opens as the button goes down, and may be over the name before it's up)
            up = first if button == 1 else up
            if all(named in f.words(Rect(0, y - 1, x + 60, 2)) for f in list(self.frames) if first <= f.n <= up):
                return hit
            at = self.row(self._row[1])
        return hit

    def _press(self, at, times, button, mods, **how):
        hit = self.see(at, **how) if isinstance(at, str) else at
        x, y = self.move(hit)
        if (isinstance(hit, Control) or hit is self._row[0]) and not isinstance(self, Phone):
            # (a hand waits for what's still moving)
            for _ in range(20):
                time.sleep(0.04)
                if hit is self._row[0]:         # (a row's place in the list may be another chat's by now)
                    now = self.row(self._row[1])
                else:
                    now = next((c for c in self.now.controls if c.id == hit.id), None) or (self.see(at, **how) if isinstance(at, str) else hit)
                if now.rect == hit.rect:
                    break
                hit = now
                x, y = self.move(hit)
        if isinstance(hit, Control) and not isinstance(self, Phone):
            top = self.now.under(x, y)
            if top and top.id != hit.id and not hit.rect.holds(top.rect.cx, top.rect.cy):
                raise Wrong(f"{at if isinstance(at, str) else hit.name!r} is under {top.name or top.role!r} {top.rect}")
        time.sleep(0.02)
        with self.held(mods):
            for i in range(times):
                self._button(True, button, i + 1)
                time.sleep(0.03)
                self._button(False, button, i + 1)
                time.sleep(0.05 if i + 1 < times else 0.02)
        return hit

    def twice(self, at, **how):
        return self.press(at, 2, **how)

    def thrice(self, at, **how):
        return self.press(at, 3, **how)

    def right(self, at, **how):
        return self.press(at, 1, 1, **how)

    def middle(self, at, **how):
        return self.press(at, 1, 2, **how)

    def hold(self, at, s=0.7, **how):
        self.move(at, **how)
        self._button(True, 0, 1)
        time.sleep(s)
        self._button(False, 0, 1)

    def grab(self, at, **how):
        self.move(at, **how)
        time.sleep(0.02)
        self._button(True, 0, 1)

    def drop(self):
        self._button(False, 0, 1)

    def drag(self, at, to=None, by=None, steps=16, drop=True, **how):
        """From one place to another, as a hand does it; with drop=False it's still held."""
        self.grab(at, **how)
        x, y = self.mouse
        self.move((x + by[0], y + by[1]) if by else to, steps)
        time.sleep(0.03)
        if drop:
            self.drop()

    def scroll(self, at, dy, dx=0, **how):
        """One turn of a wheel; dy > 0 shows what's further down."""
        self.move(at, **how)
        self._wheel(-dx, -dy, 0)

    def fling(self, at, dy, **how):
        """A trackpad's: fingers, then what they set going, dying away. As many points in all as `dy`."""
        self.move(at, **how)
        n = len(self.did)
        for i in range(12):
            self._wheel(0, -dy * 0.4 / 12, PRECISE | (BEGAN if i == 0 else CHANGED) << 16)
            time.sleep(0.008)
        self._wheel(0, 0, PRECISE | ENDED << 16)
        left = dy * 0.6
        for i in range(90):
            step, left = left * 0.08, left * 0.92
            self._wheel(0, -step, PRECISE | (BEGAN if i == 0 else CHANGED) << 19)
            time.sleep(0.008)
        self._wheel(0, 0, PRECISE | ENDED << 19)
        # (a busy machine's app comes to them late: the throw is over once it has had them all, not once they're sent)
        had = lambda: sum(d["did"] == f"post {EV['wheel']}" for d in list(self.did)[n:]) >= 104 or getattr(self, "asked", 0) in getattr(self, "replies", ())
        with self.news:
            if not self.news.wait_for(had, 5 * self.slow * rigs.longer()): raise Wrong("the app hasn't taken the whole of a throw")
        self.acted = time.time()

    # Keys

    def held(self, mods):
        """`with p.held("cmd"):`"""
        p, bits = self, sum(MODS[m] for m in mods.split("+") if m)

        class Held:
            def __enter__(_):
                if bits:
                    p.mods |= bits
                    p._mods(p.mods)

            def __exit__(_, *a):
                if bits:
                    p.mods &= ~bits
                    p._mods(p.mods)
        return Held()

    def type(self, text, pause=0.004):
        for c in text:
            if c == "\n":
                self.key("enter")
            else:
                self._text(c)
                time.sleep(pause)

    def key(self, chord, times=1):
        """enter, cmd+k, shift+enter, cmd+plus …"""
        *mods, last = chord.replace("++", "+plus").split("+")
        # (⌘'s chords are Ctrl's in a page that isn't on a Mac)
        if isinstance(self, Web) and sys.platform != "darwin": mods = ["ctrl" if m == "cmd" else m for m in mods]
        # (and Blood's window there says Ctrl as ⌘, for its app to put right: desktop/linux/window.c)
        if isinstance(self, Desktop) and sys.platform != "darwin": mods = ["cmd" if m == "ctrl" else m for m in mods]
        bits = self.mods | sum(MODS[m] for m in mods)
        last = "+" if last == "plus" else last
        for _ in range(times):
            if last not in KEYS and not bits & ~SHIFT:
                self._text(last.upper() if bits else last)
            else:
                self._key(last, bits, True)
                time.sleep(0.02)
                self._key(last, bits, False)
            time.sleep(0.02)

    def keep_down(self, key, s):
        """A key held: it repeats as the system's does."""
        self._key(key, self.mods, True)
        end = time.time() + s
        time.sleep(0.35)
        while time.time() < end:
            self._key(key, self.mods, True, again=True)
            time.sleep(0.033)
        self._key(key, self.mods, False)

    def write(self, box, text):
        """Presses the box, clears it and types."""
        self.press(box, role="field")
        self.key("cmd+a")
        self.key("backspace")
        self.type(text)

    def value(self, box):
        return self.see(box, role="field").value

    # The app's own ways about

    @property
    def side(self):
        """Where the list of chats is: the first thing that scrolls at the left."""
        f = self.now
        at = [Rect(*s[:4]) for s in f.raw["scroll"] if s[0] < 60 and (s[2] < f.size[0] * 0.6 or f.size[0] < 600 and (f.find("New session") or f.find("=Baude", inside=Rect(0, 0, f.size[0], 54)))) and s[3] > 140]
        if not at:
            raise Wrong("no list of chats is in sight")
        return at[0]

    def row(self, title, s=20):
        """A chat's row in the list, scrolled to and unfolded as it takes, from the top."""
        self._row = self._find_row(title, s * self.slow), title
        return self._row[0]

    def _find_row(self, title, s):
        # (one of that very name, wherever in the list it is, before one whose name only has it in it)
        try:
            return self._find_named(lambda f, r: f.find("=" + title, kind="control", inside=r) or f.find("=" + title, kind="text", inside=r), title, s, once=True)
        except Wrong:
            return self._find_named(lambda f, r: f.find(title, kind="text", inside=r), title, s)

    def _find_named(self, whole, title, s, once=False):
        end = time.time() + s
        there = lambda c, r: c and c.seen.h >= c.rect.h - 1 and r.y <= c.rect.cy < r.bottom
        def listed(_):
            try: return self.side
            except Wrong: return None
        side = self.until(listed, "the list of chats", s)
        hit = whole(self.now, side)
        if there(hit, side):
            return hit
        while time.time() < end:
            while self._turned(side, -20000):
                pass
            while time.time() < end:
                f, side = self.now, self.side
                hit = whole(f, side)
                if there(hit, side):
                    return hit
                more = next((c for c in f.controls if c.seen.meets(side) and c.seen.h >= c.rect.h - 1 and re.fullmatch(r"(Show )?\d+ more|Show more", tidy(c.name))), None)
                if more:
                    # (the list may move as it's pressed: other chats begin and end; it's looked for again then)
                    try:
                        self.press(more)
                        self.until(lambda f: more.name not in f.words(more.rect), f"{more.name} unfolded", 0.8)
                    except Wrong:
                        pass
                elif not self._turned(side, side.h * 0.6):
                    break
            if once:
                break
        raise Wrong(f"no chat called {title!r} in the list")

    def _turned(self, at, dy):
        """Scrolls; False when it was at its end already."""
        was, n = self.now.scrolled(at), len(self.did)
        if dy < 0 and was == 0:
            return False
        self.scroll(at, dy)
        wheel = lambda: any(d["did"] == f"post {EV['wheel']}" for d in list(self.did)[n:]) or getattr(self, "asked", 0) in getattr(self, "replies", ())
        moved = lambda: self.frames[-1].scrolled(at) != was
        with self.news:
            self.news.wait_for(lambda: wheel() or moved(), 5)
            if not self.news.wait_for(moved, 0.4 * max(self.slow, rigs.longer())):       # (taken and nothing moved: it was at its end)
                return False
        # (a page eases a wheel's notch: what's pressed on the way isn't there any more)
        end = time.time() + 8
        while self.slow > 1 and time.time() < end:
            was = self.now.scrolled(at)
            # (frames of its own, not a time: a busy machine draws none in 0.1 s)
            self.js("new Promise(done => { let n = 4; const on = () => n-- ? requestAnimationFrame(on) : done(1); on() })")
            time.sleep(0.05)
            if self.now.scrolled(at) == was:
                break
        return True

    def go(self, title, **how):
        """Opens a chat from the list."""
        return self.press(self.row(title), **how)

    def resize(self, w, h):
        self._resize(w, h)
        self.until(lambda f: f.size == [w, h] or tuple(f.size) == (w, h), f"the window {w}x{h}")

    def shot(self, path):
        path = pathlib.Path(path)
        path = path if path.is_absolute() else TOP / ".tmp/shots" / path
        path.parent.mkdir(parents=True, exist_ok=True)
        self._shot(path)
        return path

    def pull_through(self, frames=1, s=1.0):
        """So many frames drawn after this moment."""
        n = self.frames[-1].n if self.frames else 0
        self.until(lambda f: f.n >= n + frames, f"{frames} more frames", s)

    __enter__ = lambda self: self

    def __exit__(self, *_):
        self.quit()


class Desktop(Person):
    """desktop/baude, headless. `name` keeps its own settings and drafts between runs; `near` goes by the host's slow or cut link.
    (BAUDE_DESKTOP is another build of it to try.)"""

    def __init__(self, rig=None, name="one", light=False, size=(1100, 760), near=False, host="workshop", app=None, env={}):
        self.rig, self.name, self.light, self.near, self.which, self.app, self.more = rig or rigs.running(), name, light, near, host, pathlib.Path(app or os.environ.get("BAUDE_DESKTOP") or TOP / "desktop/baude"), dict(env)
        if not self.rig.d:
            raise SystemExit("no rig up here: python3 -I test/rig.py up")
        self.p, self.began, self.args = None, {}, []          # (`args`: more on its command line from the next start on)
        self.unseen = False                                   # (from the next start on: in a window of the Mac's own that's never on the screen, for what's a view of the Mac's over the drawing: a web page)
        self.rules = "only-here.sb"                           # (or dial.sb, from the next start on, for a check whose app opens web pages itself: WebKit asks the name service even for this computer's own address)
        self.start(size)

    def start(self, size=None):
        self._begin()
        root = self.rig.root
        own = root / "apps" / self.name
        own.mkdir(parents=True, exist_ok=True)
        self.verbs, self.out = own / "verbs", own / "frames"
        for f in (self.verbs, self.out):
            if not f.exists():
                os.mkfifo(f)
        self.v, self.r = os.open(self.verbs, os.O_RDWR), os.open(self.out, os.O_RDWR)
        env = {**self.rig.env("near" if self.near else self.which), "HOME": str(own), **{f"XDG_{k}_HOME": str(own / k.lower()) for k in ("STATE", "CONFIG", "DATA", "CACHE")},
               "BAUDE_LOOK": "light" if self.light else "dark", "BAUDE_BLOOD_HOME": str(own / "app"), "BAUDE_DUMP": str(self.out), "BAUDE_VERBS": str(self.verbs), "BAUDE_WIRE_LOG": str(own / "wire"), "BAUDE_RIG_APP": str(own),
               "BAUDE_SPEECH": str(self._ears(own)), "BAUDE_SPEECH_AT": str(own / "speech"), "BAUDE_TEST_WEB": str(self.rig.root / "web"), **({"BAUDE_QUIET": "1"} if self.unseen else {}), **self.more}
        self.log = open(own / "log", "ab")
        rigs.end_app(own)                       # (one left by a script that was cut short)
        self.born = time.time()
        self.made = None                        # (when the next press was made, where it isn't now)
        self.p = subprocess.Popen(rigs.boxed(root, [self.app, *self._how(own), *self.args], self.rules),
                                  env=env, cwd=own, stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log)
        (own / "pid").write_text(str(self.p.pid))
        self.reader = threading.Thread(target=self._read, args=(self.r, self.p), daemon=True)
        self.reader.start()
        try:
            if size and tuple(self.now.size) != tuple(size):
                self.resize(*size)
        except BaseException:
            self.kill()
            raise

    def _how(self, own):
        """Where it draws: into a picture, with no window. (test/linux/window.py has it in a real one.)"""
        return [] if self.unseen else ["--headless-render", own / "last.png", "--frames", "100000"]

    def _ears(self, own):
        """What hears speech in a test: test/speech.py, never a microphone or a model."""
        shutil.rmtree(own / "speech", ignore_errors=True)
        (own / "speech").mkdir()
        at = own / "baude-speech"
        at.write_text(f"#!/bin/sh\nexec '{sys.executable}' -I '{HERE / 'speech.py'}'\n")
        at.chmod(0o755)
        return at

    def speak(self, words="", **more):
        """Says it aloud, for whatever box is listening. `more`: test/speech.py's other lines."""
        with open(self.rig.root / "apps" / self.name / "speech/says", "a") as f:
            f.write(json.dumps({**({"say": words} if words else {}), **more}) + "\n")

    def spoken(self):
        """What the app has asked of its recogniser, in order."""
        at = self.rig.root / "apps" / self.name / "speech/got"
        return [json.loads(l) for l in at.read_text().splitlines()] if at.exists() else []

    def _read(self, fd, p):
        half = b""
        while p.poll() is None:
            if not select.select([fd], [], [], 0.2)[0]:
                continue
            *lines, half = (half + os.read(fd, 1 << 20)).split(b"\n")
            for l in lines:
                if l:
                    self._line(l)
        with self.news:
            self.news.notify_all()

    def over(self):
        return self.p is None or self.p.poll() is not None

    def last_words(self):
        return f"{self.p and self.p.poll()}: " + (self.rig.root / "apps" / self.name / "log").read_text(errors="replace")[-600:]

    def verb(self, line):
        """A line for the app: one of desktop/dump.blood's, or a verb of desktop/drive.blood."""
        self.rig.used()
        os.write(self.v, (line + "\n").encode())

    def post(self, kind, mods=0, a=0, b=0):
        """(a button goes down with its own time, as the Mac says it, however late the app comes to it)"""
        self.acted = time.time()
        self.verb(f"post {EV[kind]} {mods} {int(a)} {int(b)}" + (f" {int((self.made or time.time()) * 1000)}" if kind == "down" else ""))

    @contextlib.contextmanager
    def stalled(self):
        """The app does nothing meanwhile, as on a machine that's far too busy: what's done and what its hosts say all wait for it."""
        os.kill(self.p.pid, signal.SIGSTOP)
        try:
            yield
        finally:
            os.kill(self.p.pid, signal.SIGCONT)

    def _move(self, x, y): self.post("move", self.mods, x * 16, y * 16)
    def _button(self, down, button, count): self.post("down" if down else "up", self.mods | button << 16, self.mouse[0] * 16, self.mouse[1] * 16)
    def _wheel(self, dx, dy, bits): self.post("wheel", self.mods | bits, dx * 16, dy * 16)
    def _mods(self, bits): self.post("mods", bits)
    def _text(self, c): self.post("text", 0, 0, ord(c))
    def _resize(self, w, h): self.post("resize", 0, w * 16, h * 16)

    def _key(self, key, bits, down, again=False):
        self.post("key" if down else "key_up", bits | (16 if again else 0), KEYS.get(key) or ord(key), 0)

    def _shot(self, path):
        path.unlink(missing_ok=True)
        n = len(self.did)
        # (a window of the Mac's: with the web pages over the drawing)
        self.verb("call Shot " + json.dumps({"path": str(path)}) if self.unseen else f"shot {path}")
        with self.news:
            self.news.wait_for(lambda: len(self.did) > n, 3 * rigs.longer())
        for _ in range(int((400 if self.unseen else 100) * rigs.longer())):
            if path.exists() and path.stat().st_size:
                return
            time.sleep(0.02)
        raise Wrong("no picture was made")

    def window(self, n):
        """What follows is about that window: 0 the first."""
        self.verb(f"window {n}")
        with self.news:
            if self.frames:
                self.others[self.win] = self.frames[-1]
            self.win = n
            self.dropped += len(self.frames)
            self.frames = [self.others[n]] if n in self.others else []

    @property
    def windows(self):
        """The windows that have drawn anything."""
        return sorted({self.win, *self.others})

    def drawn_so_far(self, mute=0):
        """How many frames it has drawn. `mute`: and says nothing of what's in them for so many seconds, which costs it more than drawing them."""
        n = self.told
        self.verb(f"mute {int(mute * 1000)}")
        with self.news:
            self.news.wait_for(lambda: self.told > n, 5)
        return self.drawn + self.beats

    def copied(self):
        """What's on the clipboard, a clipboard of the test's own. (Asked for in the turn the key comes in, it's still what it was: something new is waited for.)"""
        end, text = time.time() + 1.5, ""
        while True:
            n = len(self.did)
            self.verb("clip")
            with self.news:
                self.news.wait_for(lambda: any("text" in d for d in self.did[n:]), 3)
            text = next((d["text"] for d in self.did[n:] if "text" in d), "")
            if text != getattr(self, "clip", "") or time.time() > end:
                self.clip = text
                return text
            time.sleep(0.05)

    def clips(self, **what):
        """Puts this on that clipboard, as if copied elsewhere: `text`, `html`, `png` (a picture's path)."""
        self.verb("call Clip " + json.dumps(what))

    def misfits(self):
        """What doesn't fit where it's said in the frame that's drawn (views/fit.blood): [what's wrong, its words, its letters' rect, what they don't fit, the other words]."""
        n = len(self.did)
        self.verb("fit")
        with self.news:
            if not self.news.wait_for(lambda: any("wrong" in d for d in self.did[n:]), 5 * rigs.longer()):
                raise Wrong("the app didn't say what fits")
            return [(w[0], w[1], Rect(*w[2:6]), Rect(*w[6:10]), w[10]) for w in next(d["wrong"] for d in self.did[n:] if "wrong" in d)]

    def scene(self):
        """The theme's scene in this window: (what's said of it, where each present is by its chat)."""
        n = len(self.did)
        self.verb("scene")
        with self.news:
            if not self.news.wait_for(lambda: any("says" in d for d in self.did[n:]), 5 * rigs.longer()):
                raise Wrong("the app didn't say how its scene is")
            says, *presents = next(d["says"] for d in self.did[n:] if "says" in d).split("|")
        return says, {k: (int(x), int(y)) for k, x, y in (one.rsplit(" ", 2) for one in presents)}

    def opened(self):
        """The links it has asked the system to open (nothing is)."""
        return re.findall(r"! url (.+)$", (self.rig.root / "apps" / self.name / "wire").read_text(errors="replace"), re.M)

    def quit(self, s=5):
        """As ⌘Q or the window's button would, and waits."""
        if self.p and self.p.poll() is None:
            self.began.update(rigs.family(self.p.pid))
            self.verb("quit")
            try:
                self.p.wait(s)
            except subprocess.TimeoutExpired:
                self.p.kill()
                self.p.wait()
                self._shut()
                raise Wrong(f"it didn't quit in {s} s")
        self._shut()

    def kill(self):
        if self.p and self.p.poll() is None:
            self.began.update(rigs.family(self.p.pid))
            self.p.kill()
            self.p.wait()
        self._shut()

    def left(self):
        """Once it has ended: what it had started and left running, ended now: what each was."""
        return [what for _, _, what in self.rig.end_of(self.name, self.began)]

    def _shut(self):
        if self.p:
            self.reader.join(1)
            os.close(self.v), os.close(self.r), self.log.close()
            self.p = None

    def again(self):
        """Quit and started again, with its own settings kept."""
        self.quit()
        self.start()


class Web(Person):
    """The page the rig's server gives, in headless Chrome (test/page.mjs). `phone` is a touch screen's size."""

    slow = 3.0

    def __init__(self, rig=None, light=False, size=(1100, 760), sign_in=True, scale=None, touch=False, name="page", phone=False):
        # (where Chrome draws on the processor a picture of twice the size takes four times as long, and checks run out of time)
        scale = scale or (2 if sys.platform == "darwin" else 1)
        self.rig = rig or rigs.running(os.environ.get("RIG", ""))
        self._begin()
        self.light, self.replies, self.asked, self.name, self.began = light, {}, 0, name, {}
        (self.rig.root / "apps" / name).mkdir(parents=True, exist_ok=True)
        marks = {"BAUDE_LONGER": str(rigs.longer()), "BAUDE_RIG": str(self.rig.root), "BAUDE_RIG_APP": str(self.rig.root / "apps" / name)}
        self.p = subprocess.Popen([(shutil.which("node") or "/opt/homebrew/bin/node"), str(HERE / "page.mjs")], env={**os.environ, **marks}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1)
        (self.rig.root / "apps" / name / "pid").write_text(str(self.p.pid))
        threading.Thread(target=self._read, daemon=True).start()
        self.errors = []
        threading.Thread(target=lambda: self.errors.extend(self.p.stderr), daemon=True).start()
        self.born = time.time()
        # (New session is on Workshop, as in the desktop app's rig: a page has no host of its own computer, and would take the first by name)
        hosts = json.loads((self.rig.root / "server/server.json").read_text())["hosts"]
        chosen = {"full_width": True, "new_session_host": h["id"], "new_session_host_name": h["name"]} if (h := next((h for h in hosts if h["name"] == "Workshop"), None)) else {}
        self.call("open", url=self.rig.d["url"], width=size[0], height=size[1], dark=not light, scale=scale, touch=touch, phone=phone, settings=json.dumps(chosen))
        if sign_in:
            self.call("sign_in", name=self.rig.d["account"], password=self.rig.d["password"])
            self.now

    def _read(self):
        for line in self.p.stdout:
            if line.startswith("{\"n\"") or line.startswith("{\"did\""):
                self._line(line)
            else:
                d = json.loads(line)
                with self.news:
                    self.replies[d["id"]] = d
                    self.news.notify_all()

    def call(self, op, wait=True, **more):
        self.asked += 1
        mine = self.asked
        if op not in ("shot", "eval", "js"): self.acted = time.time()
        self.rig.used()
        self.p.stdin.write(json.dumps({"id": mine, "op": op, **more}) + "\n")
        self.p.stdin.flush()
        if not wait:
            return
        with self.news:
            if not self.news.wait_for(lambda: mine in self.replies or self.over(), 40 * rigs.longer()) or self.over():
                raise Wrong(f"the page didn't answer {op}: {''.join(self.errors)[-600:]}")
            d = self.replies.pop(mine)
        if d.get("error"):
            raise Wrong(f"{op}: {d['error']}")
        return d.get("value")

    def over(self): return self.p.poll() is not None
    def last_words(self): return "".join(self.errors)[-600:]
    def js(self, code): return self.call("js", code=code)
    def _move(self, x, y): self.call("mouse", type="mouseMoved", x=x, y=y, mods=self.mods)
    def _button(self, down, button, count): self.call("mouse", type="mousePressed" if down else "mouseReleased", x=self.mouse[0], y=self.mouse[1], button=button, count=count, mods=self.mods)
    def _wheel(self, dx, dy, bits): self.call("wheel", wait=False, x=self.mouse[0], y=self.mouse[1], dx=-dx, dy=-dy, mods=self.mods) if dx or dy else None
    def _taken(self):
        """The page has had the last turn of the wheel: a busy machine's comes to it late, and what's read before that is where it was."""
        n = self.asked
        with self.news:
            if not self.news.wait_for(lambda: n in self.replies or self.over(), 5 * self.slow * rigs.longer()): raise Wrong("the page hasn't taken a turn of the wheel")

    def scroll(self, at, dy, dx=0, **how):
        super().scroll(at, dy, dx, **how)
        if dx or dy: self._taken()

    def _mods(self, bits): pass
    def _text(self, c): self.call("text", text=c)
    def _key(self, key, bits, down, again=False): self.call("key", key=key, mods=bits, down=down, again=again)
    def _resize(self, w, h): self.call("resize", width=w, height=h)
    def _shot(self, path): self.call("shot", path=str(path))

    def copied(self): return self.js("navigator.clipboard.readText()")

    def clips(self, **what):
        kinds = {{"text": "text/plain", "html": "text/html", "png": "image/png"}[k]: base64.b64encode(pathlib.Path(v).read_bytes() if k == "png" else v.encode()).decode() for k, v in what.items()}
        self.js("navigator.clipboard.write([new ClipboardItem(Object.fromEntries(Object.entries(%s).map(([type, b]) => [type, new Blob([Uint8Array.from(atob(b), c => c.charCodeAt(0))], { type })])))]).then(() => 1)" % json.dumps(kinds))

    def opened(self):
        """The addresses it has asked for a tab for, since it was loaded (nothing is opened)."""
        return self.js("visited.slice()")

    def again(self):
        """The page loaded again."""
        self.call("again")

    def quit(self):
        if self.p.poll() is None:
            self.began.update(rigs.family(self.p.pid))
            self.p.stdin.close()
            try:
                self.p.wait(8)
            except subprocess.TimeoutExpired:
                self.p.terminate()

    kill = quit
    left = Desktop.left


class Phone(Person):
    """The Android app on an emulator, by what a screen reader gets: a look takes a second, so there's no checking of frames in between."""
    app = "baude.blood"
    env = None                                  # (phone.py's, where the emulator has an adb of its own)

    def __init__(self, rig=None, serial=None, sign_in=True):
        assert serial and serial.startswith("emulator-"), "only on an emulator"
        self._begin()
        self.rig, self.serial, self.patience, self.count = rig or rigs.running(), serial, 12.0, 0
        self.adb_at = pathlib.Path(os.environ.get("ANDROID_HOME", pathlib.Path.home() / "Library/Android/sdk")) / "platform-tools/adb"
        self.dp = int(re.findall(r"\d+", self.sh("wm density"))[-1]) / 160 * 1.2                         # (the app draws everything that much larger there: BloodView)
        self.wide = int(re.findall(r"(\d+)x\d+", self.sh("wm size"))[-1]) / self.dp
        if sign_in:
            self.sh(f"am force-stop {self.app}; pm clear {self.app}; am start -W -n {self.app}/.MainActivity")
            for box, text in (("Server address", f"http://10.0.2.2:{self.rig.d['port']}"), ("Name", self.rig.d["account"]), ("Password", self.rig.d["password"])):
                self.press(box)
                for _ in range(20 if box == "Server address" else 0):   # (on a slow start Android's own splash is over the page still, and has the first press)
                    if "mInputShown=true" in self.sh("dumpsys input_method | grep mInputShown"):
                        break
                    time.sleep(0.5)
                else:
                    if box == "Server address":
                        self.press(box)
                self.type(text)
            self.press("Sign in")
            # (a slow phone may not have all of the password as the button's pressed: typed once more, and said)
            if self.until(lambda f: "don't match" in f.all and "refused" or not f.find("Sign in") and "in", "an answer to signing in", 40) == "refused":
                print("          the password hadn't all come: typed again", flush=True)
                self.press("Password")
                self.sh("input keyevent 123" + " 67" * 40)
                self.type(self.rig.d["password"])
                time.sleep(2)
                self.press("Sign in")

    def adb(self, *a):
        s = 60 * rigs.longer()
        try:
            return subprocess.run([str(self.adb_at), "-s", self.serial, *a], env=self.env, capture_output=True, timeout=s).stdout
        except subprocess.TimeoutExpired:
            raise Wrong(f"the phone didn't answer in {s:.0f} s: {' '.join(a)[:80]}")

    def sh(self, cmd):
        self.rig.used()
        return self.adb("shell", cmd).decode(errors="replace")

    def _look(self):
        import xml.etree.ElementTree as ET
        # (it reads after half a second's quiet, and a slow emulator's app may not have said what's on it by then: none of its words is no answer)
        for _ in range(4):
            x = self.sh("rm -f /sdcard/w.xml; uiautomator dump /sdcard/w.xml >/dev/null 2>&1; cat /sdcard/w.xml")
            if re.search(r'(text|content-desc)="[^"]', x):
                break
        if "<hierarchy" not in x:
            return
        if "isn't responding" in x and (wait := re.search(r'text="Wait"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', x)):
            # (a busy machine's emulator, not the app)
            x0, y0, x1, y1 = map(int, wait.groups())
            self.sh(f"input tap {(x0 + x1) // 2} {(y0 + y1) // 2}")
            return
        self.count += 1
        text, ctl, tree = [], [], []
        for i, n in enumerate(ET.fromstring(x[x.index("<hierarchy"):].encode()).iter("node"), 1):
            # (a control's name is its description, what a reader says, and its text is its tip; a box's text is what's in it)
            field = "EditText" in n.get("class")
            name = (n.get("text") or n.get("content-desc") if field else n.get("content-desc") or n.get("text")) or n.get("hint") or ""
            x0, y0, x1, y1 = (int(v) / self.dp for v in re.findall(r"-?\d+", n.get("bounds")))
            r = [x0, y0, x1 - x0, y1 - y0]
            if name:
                text.append([*r, *r, 0, 0, "000000ff", name])
            role = 8 if "EditText" in n.get("class") else 7
            if n.get("clickable") == "true" or role == 8:
                ctl.append([*r, *r, i])
                tree.append([i, 0, *r, role, name, n.get("text") or "", (n.get("checked") == "true") * CHECKED | (n.get("selected") == "true") * SELECTED])
        self._line(json.dumps({"n": self.count, "ms": int(time.time() * 1000), "us": 0, "size": [0, 0], "cursor": "", "focus": 0, "hover": 0, "window": 0, "text": text, "ctl": ctl, "tree": tree, "fill": [], "pic": [], "scroll": []}))

    def until(self, ready, what, s=None):
        end = time.time() + (s or self.patience) * rigs.longer()
        while True:
            self._look()
            got = self.frames and ready(self.frames[-1])
            if got:
                return got
            if time.time() > end:
                raise Wrong(f"never came: {what}. On screen: {self.frames[-1].all[:700] if self.frames else 'nothing'}")

    def over(self): return False
    def last_words(self): return self.sh("logcat -d -t 600 | grep -E ' E AndroidRuntime| F DEBUG|FATAL|baude.blood.*(died|crash)' | tail -25")
    def px(self, x, y): return f"{x * self.dp:.0f} {y * self.dp:.0f}"
    def _move(self, x, y): pass
    def _shot(self, path): path.write_bytes(self.adb("exec-out", "screencap", "-p"))

    def press(self, at, times=1, button=0, mods="", **how):
        x, y = self.move(at, **how)
        for _ in range(times):
            self.sh(f"input tap {self.px(x, y)}")
        time.sleep(0.4)

    def hold(self, at, s=0.7, **how):
        x, y = self.move(at, **how)
        self.sh(f"input swipe {self.px(x, y)} {self.px(x, y)} {int(s * 1000)}")

    def drag(self, at, to=None, by=None, steps=16, drop=True, s=0.4, **how):
        x, y = self.move(at, **how)
        x1, y1 = (x + by[0], y + by[1]) if by else self._spot(to)
        self.sh(f"input draganddrop {self.px(x, y)} {self.px(x1, y1)} {int(s * 1000)}")

    def fling(self, at, dy, **how):
        x, y = self.move(at, **how)
        self.sh(f"input swipe {self.px(x, y)} {self.px(x, y - dy)} 120")

    scroll = fling

    def go(self, title, **how):
        """Opens a chat from the list: pressed if it's in sight, else looked for by its name in the list's search."""
        self.until(lambda f: f.find("Inbox") and f, "the list")
        self.until(lambda f: len(self.frames) > 1 and f.all == self.frames[-2].all, "the list as it stays")
        for i in range(8):
            f = self.until(lambda f: f.all and f, "anything on the screen")
            if not f.find("Inbox"):
                raise Wrong(f"looking for {title!r}, the list went away. On screen: {f.all[:300]}")
            box = next((c for c in f.controls if c.role == "field"), None)
            top = box.rect.bottom if box else 240
            hit = next((c for c in [*f.controls, *f.lines] if tidy(getattr(c, "name", None) or getattr(c, "text", None) or "") == title and top < c.rect.cy and c.rect.h > 14), None)
            if hit:
                self.press((hit.rect.cx, hit.rect.cy))
                f = self.until(lambda f: f.all and not f.find("Inbox") and f, f"{title!r}, pressed")
                if title[:14] in f.all:                     # (a long one is cut)
                    return f
                for _ in range(2):                          # (pressed as the list moved: a look's a second old)
                    if not self.until(lambda f: f.all and f, "anything on the screen").find("Inbox"):
                        self.key("back")
                continue
            if not box:
                raise Wrong(f"no search over the list to find {title!r} with")
            had = tidy(box.value or "")
            if had == title:                                # (found, and under the keyboard)
                time.sleep(1)
                continue
            self.press((box.rect.x + 60, box.rect.cy))
            if had and had != "Search sessions":
                time.sleep(0.5)
                self.sh("input keyevent 123" + " 67" * len(had))
            self.type(title)
            self.key("back")
            time.sleep(1)
        raise Wrong(f"no chat called {title!r} in the list. On screen: {f.all[-300:]}")

    @property
    def box(self):
        """The message box: the lowest there is."""
        return self.until(lambda f: max((c for c in f.controls if c.role == "field"), key=lambda c: c.rect.bottom, default=None), "the message box")

    def type(self, text, pause=0):
        # (the keyboard takes a moment, longest the first time)
        end = time.time() + 15 * rigs.longer()
        while "mInputShown=true" not in (shown := self.sh("dumpsys input_method | grep -E 'mInputShown|mCurMethodId|mServedView='")):
            if time.time() > end:
                raise Wrong(f"the keyboard never came: {tidy(shown)}; in front: {tidy(self.sh('dumpsys window | grep mCurrentFocus'))}")
        time.sleep(0.5)
        put = lambda t: self.sh("input text '" + t.replace("'", "'\\''").replace(" ", "%s") + "'")
        put(text)
        for n in range(8):
            # (a slow emulator drops what comes too fast, and tells what is in a box a while after)
            time.sleep(0.4 if n else 2)
            self._look()
            fields = [c.value or c.name for c in self.frames[-1].controls if c.role == "field"]
            if any(text in v for v in fields) or any(set(v) <= {"\u2022"} and len(v) >= len(text) for v in fields if v):
                return
            part = max((n for v in fields for n in range(1, len(text)) if v.endswith(text[:n])), default=0)
            if part:
                put(text[part:])

    def key(self, chord, times=1):
        codes = {"back": 4, "enter": 66, "esc": 111, "backspace": 67, "home": 3}
        for _ in range(times):
            self.sh(f"input keyevent {codes[chord]}")
        time.sleep(0.4)

    def again(self):
        self.sh(f"am force-stop {self.app}; am start -W -n {self.app}/.MainActivity")

    def quit(self):
        self.sh(f"am force-stop {self.app}")

    kill = quit


if __name__ == "__main__":
    # A look at the app: python3 -I test/person.py [desktop|web] [CHAT]
    kind = Web if "web" in sys.argv[1:] else Desktop
    chat = next((a for a in sys.argv[1:] if a not in ("web", "desktop")), None)
    with kind() as p:
        p.see("Juniper")
        if chat:
            p.press(chat)
            p.settle()
        for l in p.now.lines:
            print(f"{l.rect}  {l.text}")
        for c in p.now.controls:
            print(f"{c.rect}  [{c.role}] {c.name} {c.value[:60]}")
        print(p.shot("look.png"))
