"""Where a model runs: made-up models on made-up servers of 127.0.0.1, a host's own and another's of its mesh, picked and written to."""
import contextlib, http.server, threading

from checks import *


class _Server(http.server.BaseHTTPRequestHandler):
    """An Ollama (/api), and a server that speaks as OpenAI's does (/v1). `server.has`: the models' names."""
    def log_message(self, *_): pass

    def say(self, status, body):
        body = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/v1/models":
            self.server.keys.append(self.headers.get("Authorization"))
            return self.say(200, {"data": [{"id": n, "name": called, "context_length": 32000, "supported_parameters": ["tools"] if tools else ["seed"]} for n, called, tools in self.server.offers]})
        if self.path == "/api/version": return self.say(200, {"version": "0.9.1"})
        if self.path in ("/api/tags", "/api/ps"):
            return self.say(200, {"models": [{"name": n, "digest": "d-" + n.lower(), "size": 1000} for n in self.server.has] if self.path == "/api/tags" else []})
        self.say(404, {"error": "no such page"})

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path == "/api/show":
            return self.say(200, {"capabilities": ["completion", "tools"], "parameters": "num_ctx 32000", "model_info": {"general.architecture": "llama", "llama.context_length": 32000}})
        self.say(404, {"error": "no such page"})


@contextlib.contextmanager
def server(*has, offers=(), port=0):
    s = http.server.ThreadingHTTPServer(("127.0.0.1", port), _Server)
    s.daemon_threads, s.has, s.offers, s.keys = True, list(has), list(offers), []
    s.at = f"http://127.0.0.1:{s.server_port}"
    threading.Thread(target=s.serve_forever, daemon=True).start()
    try:
        yield s
    finally:
        s.shutdown()
        s.server_close()


def head(p):
    return Rect(p.edge, 0, 2000, 46)


def list_models(p, typed=""):
    """The model picker open, narrowed to what's typed: what it lists."""
    p.press(p.any("Opus", "Sonnet", "Haiku", "lantern", "beacon", inside=head(p), s=8))
    p.see("Search models", 3)
    if typed:
        p.type(typed)
        p.settle(0.2, 2)
    box = p.see("Search models").rect if p.now.find("Search models") else p.now.field.rect
    return Rect(box.x - 20, box.bottom, box.w + 40, 700)


def offered(p, name, s=25):
    """Waits for a host of the rig to list that model, its own or its mesh's."""
    with contextlib.closing(p.rig.host()) as h:
        p.until(lambda f: name.lower() in json.dumps(h.ask("hello")).lower(), f"{name} listed by the host", s)


@check("1-64", "5-95", "1-69", "1-70", own=True, s=150)
def model_elsewhere(p):
    "A model only another host has is in the picker once, with its maker's name and not its provider's; picked, the chat answers, runs a tool as a card, and says where it runs as host / provider"
    with server("lantern:4b") as there:
        p.rig.models("attic", there.at)
        offered(p, "lantern:4b")
        p.press(p.any("=New session", "New session"))
        p.rest(0.5)
        inside = list_models(p, "lantern")
        rows = [tidy(l.text) for l in p.now.lines if inside.meets(l.seen) and "lantern" in l.text.lower()]
        p.shot("model-elsewhere-list.png")
        expect(len(rows) == 1, f"the picker has it as {rows}")
        expect("Ollama" not in rows[0] and "(" not in rows[0], f"its row says {rows[0]!r}")
        p.press(p.see("lantern", inside=inside, kind="text"))
        # (only one host has it: said dimmed, with nothing to pick)
        p.see("=Attic / Ollama", 5, kind="text", inside=head(p))
        expect("Ollama" not in tidy(p.see("lantern", inside=head(p), kind="text").text), "the model's name says its provider too")
        p.shot("model-elsewhere.png")
        p.press(p.box)
        p.type("TOOLS 1")
        p.key("cmd+enter")
        p.show("All done", 25)
        p.done()
        with contextlib.closing(p.rig.host("attic")) as h:
            it = next(c for c in h.chats().values() if "lantern" in (c.get("model") or ""))
        expect("/attic/" in it["cwd"], f"it was started on Attic in {it['cwd']}, a folder of this computer's")
        expect(not any('{"' in l.text and "name" in l.text for l in p.read()), "a call of a tool is written out as words")
        expect(p.now.find("Output", inside=p.pane), "no card of its tool")
        p.shot("model-elsewhere-said.png")


@check("1-65", "1-68", own=True, s=150)
def one_model_two_hosts(p):
    "A model two hosts have, its name cased differently, is one row; where it runs lists both, and picking the other moves the chat there at once, with nothing said of the one before"
    with server("beacon:20B") as here, server("beacon:20b") as there:
        p.rig.models("workshop", here.at)
        p.rig.models("attic", there.at)
        offered(p, "beacon:20B")
        p.rest(2)
        p.press(p.any("=New session", "New session"))
        p.rest(0.5)
        inside = list_models(p, "beacon")
        rows = [tidy(l.text) for l in p.now.lines if inside.meets(l.seen) and "beacon" in l.text.lower()]
        expect(rows == [rows[0]] and "20B" in rows[0], f"the picker has it as {rows}")
        p.press(p.see("beacon", inside=inside, kind="text"))
        at = lambda f: tidy(f.words(f.find("Where the chat's model runs", inside=head(p)).rect)) if f.find("Where the chat's model runs", inside=head(p)) else ""
        p.until(lambda f: at(f) == "local / Ollama", "it run on this computer", 5)
        p.press("Where the chat's model runs")
        under = Rect(p.edge - 80, 47, 2000, 260)
        p.see("Attic", 3, inside=under)
        p.settle(0.2, 2)
        both = [tidy(l.text) for l in p.now.lines if under.meets(l.seen) and tidy(l.text) != ""]
        expect(both.count("Ollama") == 2 and "local" in both and "Attic" in both, f"where it can run: {both}")
        p.shot("model-two-hosts.png")
        p.press(max((t for t in p.now.texts if t.text == "Ollama" and under.meets(t.rect)), key=lambda t: t.rect.y).rect)
        p.until(lambda f: at(f) == "Attic / Ollama", "Attic in the header", 3)
        expect(p.now.find("beacon", inside=head(p)), "the header lost the model")
        p.press(p.box)
        p.type("Is the beacon lit?")
        p.key("cmd+enter")
        p.show("The short answer is", 25)
        p.done()
        expect(at(p.now) == "Attic / Ollama", f"sent, it runs on {at(p.now)!r}")
        expect(not [l.text for l in p.read() if "local" in l.text or "tarting" in l.text], "something's said of the one before")
        with contextlib.closing(p.rig.host()) as h:
            on = [c["model"] for w in ("workshop", "attic") for c in p.rig.host(w).chats().values() if "beacon" in (c.get("model") or "")]
        expect(on and all(m.startswith(("agent/", "openai/mesh-")) for m in on) or any("beacon" in (c.get("model") or "") for c in p.rig.host("attic").chats().values()), f"no chat runs on Attic: {on}")


@check("1-71", own=True, s=150)
def runner_missing(p):
    "With no local model's server there, Dependencies says which is missing and how to get it, with Copy; once it answers, its models are in the picker with nothing restarted"
    with socketless() as port:
        p.rig.models("workshop", f"http://127.0.0.1:{port}")
        p.press(p.any("open-menu", "=Menu"))
        p.press(p.any("Settings…", "Settings"))
        p.press(p.see("=Dependencies", 5, role="button"))
        p.show("Providers", 10)
        p.settle(0.4, 5)
        row = p.see("Ollama", 5, kind="text").rect
        beside = tidy(p.now.words(Rect(row.x, row.y - 2, 760, row.h + 4)))
        p.shot("runner-missing.png")
        expect(p.now.find("Copy", inside=Rect(row.x, row.y - 8, 800, row.h + 16)) or "Install Page" in beside or "brew" in beside or "curl" in beside, f"Ollama's row says {beside!r}")
        p.key("esc")
        with server("ember:3b", port=port):
            offered(p, "ember:3b", 40)
            p.press(p.any("=New session", "New session"))
            p.rest(0.5)
            inside = list_models(p, "ember")
            p.see("ember", 10, inside=inside, kind="text")


@contextlib.contextmanager
def socketless():
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    yield port


@check("7-89", own=True, s=150)
def openrouter(p):
    "OpenRouter is one form with a key, hidden as it's typed; its models that take tools are in the picker by their own names, and a chat on one answers"
    from checks.accounts import subscriptions
    with server(offers=[("harbour/sonata-large", "Sonata Large", True), ("harbour/plain-one", "Plain One", False)]) as there:
        p.rig.models("workshop", "http://127.0.0.1:9")
        p.rest(1)
        subscriptions(p)
        p.press("Add Subscription")
        p.see("Add a Subscription", 3)
        p.press(p.need("OpenRouter", 3, last=True))
        p.settle(0.3, 3)
        boxes = [c for c in p.now.controls if c.role == "field" and c.rect.w > 200 and c.rect.y > 200 and c.rect.x > 150 and c.id == p.now.focus]
        expect(len(boxes) == 1, "the key's box hasn't the keys")
        p.type("sk-or-made-up")
        p.shot("openrouter-form.png")
        expect("sk-or" not in p.now.words(), "the key can be read")
        p.press(p.see("Add OpenRouter", role="button", last=True))
        p.rest(1.5)
        # (the site itself is never asked: the rig's hosts reach nobody. The same endpoint, at a server of the test's own)
        with contextlib.closing(p.rig.host()) as h:
            got = h.ask("endpoint_add", id="openrouter", name="OpenRouter", url=there.at + "/v1", key="sk-or-made-up")
            expect(not got.get("error"), f"the host refused it: {got}")
        for _ in range(3): p.key("esc"); p.rest(0.3)
        offered(p, "sonata-large")
        expect(any("sk-or-made-up" in (k or "") for k in there.keys), "it was asked without its key")
        p.press(p.any("=New session", "New session"))
        p.rest(0.5)
        inside = list_models(p, "one")
        expect(not p.now.find("Plain One", inside=inside), "one that takes no tools is offered")
        p.key("esc")
        p.settle(0.3, 2)
        inside = list_models(p, "sonata")
        p.press(p.see("Sonata Large", 3, inside=inside, kind="text"))
        p.see("Sonata Large", 3, inside=head(p))
        p.press(p.box)
        p.type("Play it")
        p.key("cmd+enter")
        p.show("The short answer is", 25)


@check("1-67", ways=(DARK,), s=90)
def lists_one_height(p):
    "The rows of the model, subscription, effort and mode lists are one height, at the usual text size and at one and a half"
    p.go_to("Stopped by a limit")
    def heights():
        out = {}
        for name in ("Subscription this chat runs on", "Opus", "Thinking effort", "Permission mode"):
            at = p.any(name, inside=head(p), s=5).rect
            was = {(l.text, round(l.rect.y)) for l in p.now.lines}
            p.press((at.cx, at.cy))
            p.settle(0.3, 3)
            new = [l for l in p.now.lines if (l.text, round(l.rect.y)) not in was and at.bottom + 4 < l.rect.y < 420 and at.x - 200 < l.rect.x < at.right + 40 and l.seen.h > 8 and len(tidy(l.text)) > 1 and l.seen.w > 8]
            expect(new, f"{name}'s list has no rows")
            # (a row itself by its light under the pointer, not how far it is to the next: the header's lists stand a point closer than the models')
            tall = []
            for line in (l.seen for l in reversed(new) if l.seen.h > l.rect.h - 1):
                p.move((line.cx, line.cy))
                p.settle(0.2, 2)
                tall = [round(q.h, 1) for q in (Rect(*x[:4]) for x in p.now.raw["fill"]) if q.holds(line.cx, line.cy) and q.h < 80 and 100 < q.w < 400]      # (not a message under the list)
                if tall: break                  # (a heading among them has no light)
            expect(tall, f"no row of {name}'s list is lit under the pointer")
            out[name] = tall[-1]
            p.key("esc")
            p.settle(0.2, 2)
        return out
    for size in (1.0, 1.5):
        if size != 1.0:
            for _ in range(5): p.key("cmd+=")
            p.settle(0.5, 4)
        got = heights()
        expect(max(got.values()) - min(got.values()) < 1, f"the rows are {got} high {size}")
