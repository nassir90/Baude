"""A stand-in for Emission in a rig: `bin/emission` or `bin/emission-blood-agent`, which a rig's host starts for a Bot's browser as it would the real one.

It takes the same requests on the same socket (one JSON line each) and says what it drew the same way, but it has no engine and opens nothing: a page
is squares of colour made from its address, and what's done on it leaves marks there. What it was asked is in data/baude/<folder>/calls.jsonl, the folder `emission` for the Rust host's and
`emission-blood` for ours.

An address with /ask in it asks yes or no, /prompt for some words, /sign-in for a name and password; /slow takes a second to come.

It ends by itself when the rig's host does: nothing of a test's outlives it.
"""
import base64, hashlib, json, os, pathlib, select, socket, struct, sys, time, uuid

SPACE = uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11")
VIEW = (1000, 720)
LONGEST_S = 1200


def jpeg(w, h, at):
    """A picture of squares 8 by 8, each one colour: at(column, row) is its red, green and blue."""
    dc = [(0, 2), (2, 3), (3, 3), (4, 3), (5, 3), (6, 3), (14, 4), (30, 5), (62, 6), (126, 7), (254, 8), (510, 9)]
    bits, n, out, last = 0, 0, bytearray(), [0, 0, 0]
    for y in range((h + 7) // 8):
        for x in range((w + 7) // 8):
            r, g, b = at(x, y)
            for i, v in enumerate((0.299 * r + 0.587 * g + 0.114 * b - 128, -0.1687 * r - 0.3313 * g + 0.5 * b, 0.5 * r - 0.4187 * g - 0.0813 * b)):
                v = round(v)
                d, last[i] = v - last[i], v
                size = abs(d).bit_length()
                code, k = dc[size]
                bits = (((bits << k) | code) << size | (d if d >= 0 else d + (1 << size) - 1)) << 1       # (and "the rest is nothing")
                n += k + size + 1
                while n >= 8:
                    n -= 8
                    byte = bits >> n & 255
                    out.append(byte)
                    if byte == 255:
                        out.append(0)
                bits &= (1 << n) - 1
    if n:
        out.append((bits << (8 - n) | (1 << (8 - n)) - 1) & 255)
    part = lambda mark, body: b"\xff" + bytes([mark]) + struct.pack(">H", len(body) + 2) + body
    return (b"\xff\xd8" + part(0xDB, b"\0" + bytes([8] * 64)) + part(0xC0, struct.pack(">BHHB", 8, h, w, 3) + b"".join(bytes([i, 0x11, 0]) for i in (1, 2, 3)))
            + part(0xC4, b"\0" + bytes([0, 1, 5, 1, 1, 1, 1, 1, 1] + [0] * 7) + bytes(range(12))) + part(0xC4, b"\x10" + bytes([1] + [0] * 15) + b"\0")
            + part(0xDA, b"\x03" + b"".join(bytes([i, 0]) for i in (1, 2, 3)) + b"\0\x3f\0") + bytes(out) + b"\xff\xd9")


class Tab:
    def __init__(self, n, url):
        self.id, self.was, self.at, self.marks, self.scrolled, self.ready, self.typed, self.acted = f"t{n}", [], -1, [], 0, 0, "", False
        self.go(url)

    def go(self, url):
        self.was = self.was[:self.at + 1] + [url]
        self.at += 1
        self.came()

    def came(self):
        self.marks, self.scrolled, self.ready = [], 0, time.time() + (1 if "/slow" in self.url else 0)

    url = property(lambda t: t.was[t.at])
    loading = property(lambda t: time.time() < t.ready)
    title = property(lambda t: "New tab" if t.url == "about:blank" else (t.url.rstrip("/").rsplit("/", 1)[-1].split("?")[0] or "page").replace("-", " ").capitalize())

    def said(self, front):
        return {"tab": self.id, "title": self.title, "url": self.url, "loading": self.loading, "selected": front, **({"acted": True} if self.acted else {})}

    def paint(self, w, h, view):
        """The page as it is now, w by h."""
        ink = hashlib.sha256(self.url.encode()).digest()
        k, down, blank = view[0] / w * 8, self.scrolled, self.url == "about:blank"

        def at(x, y):
            px, py = x * k, y * k + down
            for mx, my, colour in self.marks:
                if abs(px - mx) < 14 and abs(py - my) < 14:
                    return colour
            if blank:
                return 255, 255, 255
            if py < 72:
                return ink[0] // 2, ink[1] // 2, 60 + ink[2] // 2
            # (lines of words, a picture and a button, the same for the same address)
            row, col = int(py // 40), px / view[0]
            if 0.62 < col < 0.94 and 104 < py < 330:
                return 150 + ink[3] // 3, 150 + ink[4] // 3, 120 + ink[5] // 4
            if 48 < px < 208 and 360 < py < 408:
                return 38, 120, 210
            if 48 < px < view[0] * (0.35 + ink[6 + row % 20] / 900) and 12 < py % 40 < 26 and not 340 < py < 430:
                return 92, 92, 98
            return 250, 250, 248

        return jpeg(w, h, at)


class Watcher:
    def __init__(self, sock, ask):
        self.sock, self.room, self.acked, self.sent, self.state, self.frame = sock, (ask.get("max_w") or 1280, ask.get("max_h") or 900), True, 0, None, None

    def say(self, d):
        try:
            self.sock.setblocking(True)
            self.sock.sendall(json.dumps(d).encode() + b"\n")
            return True
        except OSError:
            return False


class Emission:
    def __init__(self, args):
        at = lambda flag: args[args.index(flag) + 1] if flag in args else None
        self.bot, self.home, self.run = at("--bot"), pathlib.Path(os.environ["XDG_DATA_HOME"]) / "baude" / at("--folder"), pathlib.Path(os.path.realpath(os.environ["BAUDE_RUNTIME_DIR"]))
        self.name = at("--name") or "Default"
        pid = uuid.uuid5(SPACE, f"bot:{self.bot}" if self.bot else "Default")
        name = hashlib.sha1(f"{self.home}\0{pid}".encode()).hexdigest()[:20] + ".sock"
        self.path = self.run / at("--folder") / name
        # (longer, and it would be where the person's own is)
        assert len(str(self.path)) <= 100, self.path
        self.path.parent.mkdir(mode=0o700, exist_ok=True)
        self.home.mkdir(parents=True, exist_ok=True)
        self.tabs, self.front, self.n, self.view, self.prompts, self.pointer, self.seq, self.copied = [], None, 0, VIEW, [], [], 0, ""
        self.watchers, self.exit = [], "This device"
        self.open("about:blank")

    def open(self, url):
        self.n += 1
        self.tabs.append(Tab(self.n, url))
        self.front = self.tabs[-1]
        self.asks(self.front)
        return self.front

    def asks(self, tab):
        self.prompts = [p for p in self.prompts if p["tab"] != tab.id]
        for part, p in (("/ask", {"kind": "confirm", "message": "Leave the lamps lit?"}), ("/prompt", {"kind": "prompt", "message": "Which lamp?", "default": "north"}), ("/sign-in", {"kind": "sign_in", "host": "127.0.0.1", "realm": "The store"})):
            if part in tab.url:
                self.n += 1
                self.prompts.append({"id": f"p{self.n}", "tab": tab.id, **p})

    def acted(self, kind, call, x=None, y=None, **more):
        """Its own doing, not a person's in the panel, is what the panel shows a pointer for."""
        if call.get("from_pane"):
            return
        self.seq += 1
        self.pointer = [*self.pointer[-15:], {"seq": self.seq, "kind": kind, "x": x if x is not None else self.view[0] / 2, "y": y if y is not None else self.view[1] / 2, **more}]
        for t in self.tabs:
            t.acted = t is self.front

    def do(self, c):
        op = c.get("op")
        tab = next((t for t in self.tabs if t.id == c.get("tab")), None if c.get("tab") else self.front)
        if op == "info":
            return {"hosted": False, "agent": bool(self.bot)}
        if tab is None and op not in ("tabs", "new_tab", "answer_prompt", "prompts", "phone_note"):
            return {"error": f"no tab {c.get('tab')}"}
        x, y = c.get("x"), c.get("y")
        if op == "navigate":
            url = c.get("url") or ""
            if url in ("back", "forward"):
                to = tab.at + (1 if url == "forward" else -1)
                if not 0 <= to < len(tab.was):
                    return {"error": f"there's nothing to go {url} to"}
                tab.at = to
                tab.came()
            elif url == "reload":
                tab.came()
            else:
                tab.go(url if ":" in url else "http://" + url)
            self.asks(tab)
        elif op == "new_tab":
            tab = self.open(c.get("url") or "about:blank")
        elif op == "select_tab":
            self.front = tab
        elif op == "close_tab":
            i = self.tabs.index(tab)
            self.tabs.remove(tab)
            self.prompts = [p for p in self.prompts if p["tab"] != tab.id]
            if self.front is tab:
                self.front = self.tabs[min(i, len(self.tabs) - 1)] if self.tabs else None
            return {"closed": tab.id, "tabs": [t.said(t is self.front) for t in self.tabs]}
        elif op == "click":
            self.acted("click", c, x, y, count=c.get("count") or 1)
            tab.marks.append((x, y + tab.scrolled, (210, 40, 40) if c.get("from_pane") else (240, 150, 20)))
        elif op == "hover":
            self.acted("move", c, x, y)
        elif op == "resize":
            self.view = (int(c.get("width") or VIEW[0]), int(c.get("height") or VIEW[1]))
        elif op == "scroll":
            self.acted("scroll", c, x, y, dx=c.get("dx") or 0, dy=c.get("dy") or 0)
            tab.scrolled = max(0, tab.scrolled + (c.get("dy") or 0))
        elif op == "drag":
            path = c.get("path") or []
            for px, py in path:
                tab.marks.append((px, py + tab.scrolled, (40, 160, 70)))
            if path:
                self.acted("drag", c, *path[0], path=path)
        elif op in ("type", "paste"):
            tab.typed += c.get("text") or ""
        elif op == "key":
            self.acted("key", c)
        elif op == "copy":
            return {**tab.said(tab is self.front), "text": tab.typed or tab.title}
        elif op == "save_pdf":
            return {**tab.said(tab is self.front), "name": f"{tab.title}.pdf", "data": base64.b64encode(b"%PDF-1.4\n%%EOF\n").decode()}
        elif op in ("exit_nodes", "exit_node"):
            self.exit = c.get("node") or self.exit
            return {"exit_node": self.exit, "exit_nodes": [["This device", "This device"], ["lighthouse", "Lighthouse"]]}
        elif op == "answer_prompt":
            had = [p for p in self.prompts if not c.get("id") or p["id"] == c["id"]]
            if not had:
                return {"error": "it isn't asking that any more"}
            self.prompts.remove(had[0])
            return {"answered": had[0]["id"]}
        elif op == "tabs":
            return {"tabs": [t.said(t is self.front) for t in self.tabs]}
        elif op not in ("phone_note", "prompts", "wait"):
            return {"error": f"the stand-in has no {op}"}
        return tab.said(tab is self.front) if tab else {}

    def state(self):
        t = self.front
        return {"profile": self.name, "agent": bool(self.bot), "view": list(self.view), "selected": t.id if t else None, "tabs": [x.said(x is t) for x in self.tabs], "prompts": list(self.prompts), "downloads": [],
                "now": {"title": t.title, "url": t.url, "loading": t.loading, "back": t.at > 0, "forward": t.at < len(t.was) - 1, "progress": 0.4 if t.loading else 1.0} if t else None, "pointer": self.pointer}

    def show(self):
        for w in list(self.watchers):
            now, ok = self.state(), True
            if now != w.state:
                w.state, ok = now, w.say({"state": now})
            t = self.front
            if ok and t and w.acked:
                k = min(w.room[0] / self.view[0], w.room[1] / self.view[1], 2.0)
                size = (round(self.view[0] * k), round(self.view[1] * k))
                key = (t.id, t.url, tuple(t.marks), t.scrolled, size)
                if key != w.frame:
                    w.sent += 1
                    w.frame, w.acked = key, False
                    ok = w.say({"frame": w.sent, "w": size[0], "h": size[1], "jpeg": base64.b64encode(t.paint(*size, self.view)).decode(), "view": list(self.view)})
            if not ok:
                self.drop(w)

    def tell_watched(self):
        """How many it's streaming its page to, for a check to read."""
        (self.home / "watched").write_text(str(len(self.watchers)))

    def drop(self, w):
        self.watchers.remove(w)
        w.sock.close()
        self.tell_watched()

    def alone(self):
        """The host it was started by is gone."""
        try:
            with socket.socket(socket.AF_UNIX) as s:
                s.connect(str(self.run / "host.sock"))
            return False
        except OSError:
            return True

    def serve(self):
        first = socket.socket(socket.AF_UNIX)
        try:
            first.connect(str(self.path))
            return      # (another has this profile)
        except OSError:
            self.path.unlink(missing_ok=True)
        s = socket.socket(socket.AF_UNIX)
        s.bind(str(self.path))
        s.listen(16)
        parts, began, looked, gone = {}, time.time(), time.time(), 0
        while time.time() - began < LONGEST_S:
            ready, _, _ = select.select([s, *parts, *(w.sock for w in self.watchers)], [], [], 0.1)
            for r in ready:
                if r is s:
                    parts[s.accept()[0]] = b""
                    continue
                try:
                    got = r.recv(65536)
                except OSError:
                    got = b""
                w = next((w for w in self.watchers if w.sock is r), None)
                if not got:
                    if w:
                        self.drop(w)
                    else:
                        parts.pop(r)
                        r.close()
                    continue
                if w:
                    for line in got.splitlines():
                        said = json.loads(line)
                        w.acked = w.acked or said.get("ack") == w.sent
                        if said.get("max_w"):
                            w.room, w.frame = (said["max_w"], said.get("max_h") or w.room[1]), None
                    continue
                parts[r] += got
                if b"\n" not in parts[r]:
                    continue
                ask = json.loads(parts.pop(r))
                if ask.get("op") == "watch":
                    self.watchers.append(Watcher(r, ask))
                    self.tell_watched()
                    continue
                if ask.get("op") != "info":
                    with open(self.home / "calls.jsonl", "a") as f:
                        f.write(json.dumps({"bot": self.bot, **ask}) + "\n")
                try:
                    r.sendall(json.dumps(self.do(ask)).encode() + b"\n")
                except OSError:
                    pass
                r.close()
            self.show()
            if time.time() - looked > 1:
                looked = time.time()
                gone = gone + 1 if self.alone() else 0
                if gone > 4:
                    break
        self.path.unlink(missing_ok=True)


if __name__ == "__main__":
    # (it has no pages to have in Baude's own window: Baude's told so, and its host starts one of these)
    if "--pages" in sys.argv:
        os.write(0, b'{"no":"a stand-in has no pages"}\n')
        sys.exit(0)
    Emission(sys.argv[1:]).serve()
