"""Meta (musts of area meta): its page by its key, asked and answering, and what its tools do in the app."""
import re

from checks import *
from checks.settings import another_writes


def open_meta(p):
    p.key("ctrl+m")
    p.need("=Rotate")
    p.until(lambda f: f.field, "its box has the keys", 3)


def ask(p, words):
    """Typed in its box, which has the keys as it opens, and sent."""
    p.type(words)
    p.until(lambda f: f.field and words.split("\n")[-1] in f.field.value, "it's typed in Meta's box")
    p.key("cmd+enter")


@check("meta", ways=BOTH, web=True)
def notice_over_metas_box(p):
    "A notice shown while Meta's page is open stands over its message box, not on it"
    open_meta(p)
    box = p.until(lambda f: f.find("Ask Meta", kind="text"), "Meta's box", 6)
    p.key("cmd+plus")
    said = p.see("zoom", 3, kind="text")
    p.settle(0.3, 3)
    said = p.see("zoom", 3, kind="text")
    p.shot(f"notice-over-metas-box-{'light' if p.light else 'dark'}.png")
    p.key("cmd+0")
    expect(said.rect.bottom < box.rect.y - 4, f"it's at {said.rect}, the box at {box.rect}")


@check("6-242", "6-244", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_answers(p):
    "Ctrl+M opens Meta with the keys in its box; Return sends, it shows at once, and its answer streams in at its end"
    open_meta(p)
    w = p.watch()
    ask(p, "SLOW 40")
    p.until(lambda f: f.find("SLOW 40", kind="text"), "what was said", 1.5)
    p.see("the clock keeps", 12)
    # (the dots under the box, while it answers)
    dots = lambda f: any(x.text in ("•", "••", "•••") and x.rect.y > f.size[1] - 60 for x in f.texts)
    p.until(dots, "the working dots", 2)
    p.shot(f"meta-streaming-{getattr(p, 'tag', 'app')}.png")
    p.see("The tower says", 12)
    w.stop().always("SLOW 40", after="SLOW 40")
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    p.until(lambda f: not dots(f), "the dots gone with the turn", 3)
    ask(p, "What does the clock read?")
    p.see("The short answer is", 12)
    expect("app_index" not in p.now.all, "what the app tells Meta shows")
    p.shot(f"meta-answered-{getattr(p, 'tag', 'app')}.png")


@check("6-248", "P845-1", s=120, web=True)
def meta_toggles(p):
    "Ctrl+M again goes back to what was there, and Meta's conversation is as it was left"
    chat = p.mine()
    open_meta(p)
    over = Rect(90, 0, 2000, 46)        # (in a narrow window the title is over the list)
    p.see("=Meta", 2, kind="text", inside=over)
    p.lack(chat, 0.2, inside=over)
    words = p.fresh("where is the oil")
    ask(p, words)
    p.see("The short answer is", 12)
    p.key("ctrl+m")
    p.gone("=Rotate")
    p.see(chat)
    p.key("ctrl+m")
    p.see(words, kind="text")


@check("1-48", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_find(p):
    "⌘F in Meta finds in what's been said there, counts, steps, and Escape gives its box the keys back"
    from checks.palette import find, count
    open_meta(p)
    words = p.fresh("where is the oil")
    ask(p, words)
    p.see("The short answer is", 12)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    find(p, "short answer")
    p.settle(0.4, 6)
    at, of = count(p)
    expect(of >= 1, f"{of} found")
    p.key("enter")
    count(p, at % of + 1)
    p.key("esc")
    p.until(lambda f: not f.find("Find in chat"), "the bar gone", 4)
    p.type("and on")
    p.until(lambda f: f.field and "and on" in f.field.value, "the keys back in Meta's box", 4)


def does(p, tool, **given):
    """Meta's asked to call that tool of the app's, and has."""
    import json
    ask(p, f"APP {tool} {json.dumps(given)}")
    said = tool.replace("_", " ").capitalize()
    p.see(said, 20)
    p.until(lambda f: f.field and f.field.value == "" and not p.is_working(f), f"{said}, done", 20)
    p.settle(0.3, 6)


@check("1-75", "6-245", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_moves(p):
    "A chat Meta puts in a group is there at once; a bar says so over its box, and its Undo puts the chat back"
    chat, tag = p.spare(), getattr(p, "tag", "app")
    open_meta(p)
    group = p.fresh("Lamps")
    does(p, "move_chats", chats=[p.rig.ids[p.key_of_chat]], group=group)
    p.see("1 change in the left bar")
    p.shot(f"meta-moved-{tag}.png")
    p.press(p.need("Undo"))
    p.gone("1 change in the left bar")
    does(p, "app_index", section="chats", filter=p.rig.ids[p.key_of_chat][:8])
    expect(f"group {group}" not in p.now.all.split("APP app_index")[-1], "it's still in the group")
    does(p, "move_chats", chats=[p.rig.ids[p.key_of_chat]], group=group)
    p.see("1 change in the left bar")
    p.press(p.need("=Keep"))
    p.gone("1 change in the left bar")


@check("6-245", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_sets(p):
    "A setting Meta changes is changed in the app at once, and its card's Undo puts it back, and Redo again"
    open_meta(p)
    does(p, "set_setting", name="group_by", value="created")
    p.shot(f"meta-set-{getattr(p, 'tag', 'app')}.png")
    p.press(p.need("Undo"))
    p.need("Redo")
    does(p, "app_index", section="settings", filter="group_by")
    p.see("group_by = folder", 8)
    p.press(p.need("Redo"))
    p.need("Undo")
    does(p, "app_index", section="settings", filter="left bar's")
    p.see("group_by = created", 8)


@check("6-249", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_shows(p):
    "Chats Meta shows are rows under its answer, and pressing one opens it"
    p.spare()
    chat = p.rig.ids[p.key_of_chat]
    open_meta(p)
    does(p, "show", what="chats", items=[chat])
    p.shot(f"meta-shows-{getattr(p, 'tag', 'app')}.png")
    p.press(p.need("›", kind="text"))
    p.gone("=Rotate")
    p.until(lambda f: f.lines and p.box, "the chat")


@check("1-78", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_asks(p):
    "What Meta asks to run is a card at its answer's end; Allow lets it"
    open_meta(p)
    ask(p, "ASK")
    p.see("ls -la", 12)
    p.shot(f"meta-asks-{getattr(p, 'tag', 'app')}.png")
    p.press(p.need("Allow", kind="control"))
    p.until(lambda f: not p.is_working(f) and not f.find("=Allow"), "the turn's end", 12)


def shell(p):
    p.key("ctrl+/")
    p.until(lambda f: f.field and f.field.rect.y > f.size[1] * 0.6 and "Meta" in f.field.name, "Meta's shell, with the keys", 4)


@check("6-242", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def shell_answers(p):
    "Ctrl+/ opens Meta's shell under the chat; what's asked stays there in grey while Meta's at it, then its answer is over the box; Escape puts it away"
    chat, tag = p.go_to("Water the seedlings"), getattr(p, "tag", "app")
    shell(p)
    p.shot(f"shell-{tag}.png")
    ask(p, "SLOW 40")
    p.see("SLOW 40", 6)
    p.need("Stop", s=8)
    p.shot(f"shell-working-{tag}.png")
    p.see("The tower says", 20)
    p.until(lambda f: f.field, "the box again", 6)
    p.shot(f"shell-answered-{tag}.png")
    p.key("esc")
    p.gone("The tower says")
    p.see(chat)


@check("6-242", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def shell_acts(p):
    "Asked for something from the shell, Meta does it and the shell goes"
    p.go_to("Water the seedlings")
    shell(p)
    p.type('APP set_setting {"name": "group_by", "value": "created"}')
    p.key("cmd+enter")
    p.need("Stop", s=8)
    p.until(lambda f: not f.find("Ask Meta") and not f.find("set_setting"), "the shell's gone", 20)
    # (by its words: a narrow header cuts its name, and the list, now by day, may have it out of sight)
    p.see("Stayed wall boats the")
    p.key("ctrl+m")
    p.see("folder → created")


@check(ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_reverts(p):
    "What was said to Meta is taken back as in a chat: hidden with its answer and in the box, Escape puts it back, sending takes it back for good; how full it is stands in its bar"
    open_meta(p)
    one, two = p.fresh("the first of them"), p.fresh("the second of them")
    for words in (one, two):
        ask(p, words)
        p.until(lambda f: p.bubble(words, f), words)
        p.until(lambda f: not p.is_working(f), "the turn's end", 15)
        p.settle(0.5, 12)
    field = lambda f=None: ((f or p.now).field.value if (f or p.now).field else "")
    def back(words):
        b = p.bubble(words)
        p.hover(b)
        p.press(p.any("Revert", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80)))
        p.until(lambda f: field(f) == words, "its words in the box", 5)
        expect(not p.bubble(words), "it's still there")
    back(two)
    expect(p.bubble(one), "the one before it is gone too")
    p.key("esc")
    p.until(lambda f: p.bubble(two, f) and field(f) == "", "all of it as it was", 3)
    back(two)
    p.key("cmd+a")
    other = p.fresh("another way")
    ask(p, other)
    p.until(lambda f: p.bubble(other, f), other)
    p.until(lambda f: not p.is_working(f), "the turn's end", 15)
    p.settle(0.5, 12)
    expect(p.bubble(one) and not p.bubble(two), "what was taken back is there")
    p.shot(f"meta-reverts-{getattr(p, 'tag', 'app')}.png")
    said = p.need("k / ", kind="text")
    expect(any(abs(Rect(*x[:4]).cy - said.rect.cy) < 3 and 100 < x[2] < 120 for x in p.now.raw["fill"]), "the count isn't in its bar")


@check("6-242", "6-246", s=120, web=True)
def shell_form(p):
    "A form asked for from the shell is over its line, changed by asking again, and only the person's press submits it"
    tag = getattr(p, "tag", "app")
    p.go_to("Water the seedlings")
    shell(p)
    ask(p, 'APP open_form {"form": "new_group"}')
    p.need("Stop", s=8)
    p.shot(f"shell-at-it-{tag}.png")
    p.see("=Create", 20, kind="control")
    form = p.until(lambda f: re.search(r"Form (f\d+)\b", f.all), "the form's id, as Meta was told it", 8)
    p.until(lambda f: f.field, "the box again", 12)
    name = p.fresh("Wicks")
    p.press("Ask Meta")
    ask(p, "APP fill_form " + json.dumps({"id": form[1], "values": {"name": name}}))
    p.until(lambda f: any(c.role == "field" and c.value == name for c in f.controls), "Meta's name in the field", 12)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    p.shot(f"shell-form-{tag}.png")
    p.press(p.need("=Create", kind="control"))
    p.until(lambda f: not f.find("=Create", kind="control"), "the form is gone", 6)


@check("P165-1", own=True, s=120, web=True)
def meta_models(p):
    "Meta says what runs models here; a model server that's sent a key is added only once the person has pressed Add over its box, and Deny adds none"
    import http.server, threading
    class Lantern(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            said = json.dumps({"object": "list", "data": [{"id": "wick-7b", "object": "model"}]}).encode()
            self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(said))); self.end_headers()
            self.wfile.write(said)
        def log_message(self, *a): pass
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Lantern)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        open_meta(p)
        ask(p, "APP local_models {}")
        p.until(lambda f: f.has("Ollama") or f.has("unsupported operation"), "what runs models here", 30)
        if p.now.has("unsupported operation"): raise NotBuilt("model setup on this host (a newer one, or ours: BAUDE_DAEMON)")
        p.see("Ollama", 10, kind="text")
        call = "APP add_endpoint " + json.dumps({"name": "Lantern", "url": f"http://127.0.0.1:{server.server_port}/v1", "key_env": "HOME"})
        for yes in (False, True):
            ask(p, call)
            p.see("Meta would like to add Lantern", 20, kind="text")
            p.settle(0.3, 4)
            p.shot(f"meta-asks-{getattr(p, 'tag', 'app')}.png")
            p.press(p.need("=Add" if yes else "=Deny", kind="control"))
            p.until(lambda f: not f.find("=Deny", kind="control"), "the card is gone", 6)
            p.until(lambda f: not p.is_working(f), "the turn's end", 30)
            h = p.rig.host()
            has = lambda: "wick-7b" in json.dumps(h.ask("hello", client="test")["server"])
            if yes: p.until(lambda f: has(), "its model among this machine's", 15)
            else: expect(not has(), "it was added all the same")
            h.close()
        p.see("Lantern", 6, kind="text")
    finally: server.shutdown()


@check("6-242", "1-78", s=120, web=True)
def shell_asks(p):
    "What Meta asks to run from the shell is over its line, and can be allowed there"
    p.go_to("Water the seedlings")
    shell(p)
    ask(p, "ASK")
    p.see("ls -la", 12)
    p.shot(f"shell-asks-{getattr(p, 'tag', 'app')}.png")
    p.press(p.need("Allow", kind="control"))
    p.until(lambda f: not f.find("=Allow") and f.field, "the box again", 12)


@check("6-247", s=120, web=True)
def meta_rotates(p):
    "Rotate and /clear start Meta afresh, and send nothing"
    open_meta(p)
    words = p.fresh("how is the wick")
    ask(p, words)
    p.see("The short answer is", 15)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    p.press(p.need("=Rotate"))
    p.gone(words)
    again = p.fresh("and the oil")
    ask(p, again)
    p.see("The short answer is", 15)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    ask(p, "/clear")
    p.gone(again)
    expect("/clear" not in p.now.all, "/clear was said to it")


@check("6-242", "3-26", own=True, ways=(DARK,))
def meta_queue(p):
    "What's said to Meta while it works stays in sight from the queue into its conversation"
    open_meta(p)
    p.rig.link("near", "late", '"_said"')
    ask(p, "WORK 4")
    p.until(p.is_working, "working", 8)
    w = p.watch()
    said = [p.fresh("and then"), p.fresh("and last")]
    for words in said:
        ask(p, words)
        p.until(lambda f: f.find(words, kind="text"), words)
    # (what Meta's told while it works goes into its turn, which then ends by saying so; else it's answered after)
    p.until(lambda f: f.has("taken in") or f.has("The short answer is"), "its answer", 25)
    p.rest(1.5)
    w.stop()
    for words in said:
        w.always(words, after=lambda f: f.find(words, kind="text")).never_twice(words)


@check("1-73", "6-246", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_form(p):
    "A form Meta brings up is over its box, its button off till it's right; Meta fills it, only the person's press submits it"
    tag = getattr(p, "tag", "app")
    open_meta(p)
    ask(p, 'APP open_form {"form": "new_group"}')
    p.see("New group", 20)
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    p.shot(f"meta-form-{tag}.png")
    name = p.fresh("Oil")
    # (the last of an answer is still being written once its turn's over)
    form = p.until(lambda f: "Still wrong" in f.all and re.search(r"Form (f\d+)\b", f.all), "the form's id, as Meta was told it", 5)
    does(p, "fill_form", id=form[1], values={"name": name})
    p.until(lambda f: any(c.role == "field" and c.value == name for c in f.controls), "Meta's name in the field", 6)
    p.shot(f"meta-form-filled-{tag}.png")
    p.press(p.need("=Create", kind="control"))
    p.see(f"Done: {name}", 6)
    p.shot(f"meta-form-done-{tag}.png")
    does(p, "app_index", section="groups")
    p.see(name)


@check("1-73", s=120, web=True)
def meta_form_cancelled(p):
    "Add a host by a form: what's wrong with it is said, Cancel puts it away and says so where it was brought up"
    open_meta(p)
    ask(p, 'APP open_form {"form": "add_host", "values": {"destination": "not a host"}}')
    p.see("Where ssh goes", 20)
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    p.shot(f"meta-form-host-{getattr(p, 'tag', 'app')}.png")
    p.press(p.need("=Cancel", kind="control"))
    p.until(lambda f: not f.find("=Cancel", kind="control"), "the form is gone", 6)
    p.see("Cancelled")


@check("1-76", "3-119", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_row(p):
    "A setting Meta changes has its own row from Settings under the answer, which can be changed there; the header says Meta"
    tag = getattr(p, "tag", "app")
    open_meta(p)
    p.until(lambda f: any(l.rect.bottom <= 48 and l.text.strip() == "Meta" for l in f.lines), "Meta in the header", 4)
    if p.now.size[0] >= 1000:
        p.see("Low effort", 4)                 # (there's room: none of the pickers' words are cut)
    does(p, "set_setting", name="text_scale", value=1.1)
    p.see("110%", 8)
    p.shot(f"meta-row-{tag}.png")
    p.press(p.need("+", kind="text"))
    p.gone("110%", 6)
    p.shot(f"meta-row-more-{tag}.png")
    does(p, "set_setting", name="accent", value="orange")
    p.see("Accent", 6)
    p.shot(f"meta-row-accent-{tag}.png")


@check("6-249", s=120, web=True)
def meta_marks_and_trash(p):
    "Chats Meta points out have their names in the accent; one it proposes to delete has its button, which asks first"
    tag = getattr(p, "tag", "app")
    p.spare()
    chat = p.rig.ids[p.key_of_chat]
    open_meta(p)
    # (one that's in sight: its id is what the index says of it)
    does(p, "app_index", section="chats", filter="Water the seedlings")
    seen = re.search(r'([0-9a-f]{8}) "Water the seedlings"', p.now.all)
    expect(seen, "the index doesn't say the chat's id")
    does(p, "highlight_chats", chats=[seen[1]])
    p.shot(f"meta-marked-{tag}.png")
    does(p, "show", what="button:trash", items=[chat])
    p.shot(f"meta-trash-{tag}.png")
    p.press(p.need("Move “", role="button"))
    p.see("to the trash?", 6)
    p.shot(f"meta-trash-asked-{tag}.png")
    p.press(p.need("=Cancel", kind="control"))
    p.gone("to the trash?", 6)


@check("1-72", "5-81", "5-82", "6-243", ways=(DARK, LIGHT_NARROW), s=120, web=True)
def meta_lined_up(p):
    "Meta's box starts and ends on the lines a chat's does, marked by its wrench alone; its messages are inset as a chat's, from the top, and two of them are copied by a drag"
    tag = getattr(p, "tag", "app")
    def card(f):
        """The box about the field: the least that's painted behind all of it."""
        r = f.field.rect
        around = [Rect(*x[4:8]) for x in f.raw["fill"] if not x[9] and x[4] <= r.x and x[5] <= r.y and x[4] + x[6] >= r.right - 1 and x[5] + x[7] >= r.bottom - 1 and x[7] < r.h + 60]
        return min(around, key=lambda c: c.w * c.h)
    p.go_to(p.mine())
    p.press(p.box)
    p.settle(0.4, 4)
    chat = card(p.until(lambda f: f.field and f, "the chat's box has the keys", 4))
    said = min((l.rect.x for l in p.read()), default=None)
    open_meta(p)
    p.settle(0.4, 4)
    f = p.now
    meta = card(f)
    expect(all(abs(a - b) < 0.6 for a, b in zip((chat.x, chat.y, chat.right, chat.bottom), (meta.x, meta.y, meta.right, meta.bottom))), f"the chat's box is {chat}, Meta's {meta}")
    expect(not any(l.text.strip() == "Meta" and l.rect.y > meta.y - 4 and l.rect.x > p.edge for l in f.lines), "Meta is written by its box")
    thin = [x for x in f.raw["fill"] if not x[9] and x[6] <= 2 and x[7] > 200 and p.edge + 1.5 < x[4] < p.edge + 40]
    expect(not thin, f"a line down its left edge: {thin}")
    p.shot(f"meta-empty-{tag}.png")
    ask(p, "What does the clock read?")
    p.see("The short answer is", 12)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    p.settle(0.4, 4)
    a = p.see("What does the clock read?", kind="text", inside=p.pane).rect
    b = p.see("The short answer is", kind="text", inside=p.pane).rect
    expect(a.y - 48 < 40, f"the first message is at {a.y}")
    expect(said is None or abs(b.x - said) < 1, f"its words start at {b.x}, a chat's at {said}")
    p.drag((a.x + 1, a.cy), to=(b.x + 90, b.cy))
    p.settle(0.2, 2)
    p.shot(f"meta-selected-{tag}.png")
    p.key("cmd+c")
    got = p.copied()
    expect("What does the clock read?" in got and "You asked" in got, f"what's copied is {got!r}")


@check(own=True, s=90, web=True)
def meta_model_gone(p):
    "Its model gone from every host is said over its box, and nothing's sent till another's picked"
    open_meta(p)
    another_writes(p, {"meta_model": "ollama/none-such"})
    p.see("This model is unavailable", 5)
    p.type("Wind it")
    p.key("cmd+enter")
    p.settle(0.5, 3)
    p.see("This model is unavailable", 1)
    expect("Wind it" in (p.now.field and p.now.field.value or ""), "what was typed isn't in the box any more")
    p.shot(f"meta-gone-{getattr(p, 'tag', 'app')}.png")
    another_writes(p, {"meta_model": "haiku"})
    p.gone("This model is unavailable", 5)
    p.key("cmd+enter")
    p.until(lambda f: f.field and not f.field.value, "it's sent", 5)


def lagoon():
    """A theme's tokens.json: its grounds a deep green, in light and dark alike."""
    green = {"$value": {"colorSpace": "srgb", "components": [0.05, 0.3, 0.3], "alpha": 1, "hex": "#0d4d4d"}}
    return {"sets": {"own": {"sources": [{"libadwaita": {"$type": "color", **{n: green for n in ("window_bg_color", "view_bg_color", "sidebar_bg_color")}}}]}}, "modifiers": {}}


@check("1-79", s=120, web=True)
def meta_themes(p):
    "Meta makes a theme on this computer, draws it for a look with the Theme setting left as it is and its row under the reply, and both are taken back undone"
    open_meta(p)
    p.settle(0.4, 5)
    def green():
        c = p.pixels()(p.now.size[0] * 0.6, p.now.size[1] * 0.3)
        return c[1] > c[0] + 30 and c[2] > c[0] + 30
    expect(not green(), "it's green before")
    ask(p, "APP create_theme " + json.dumps({"name": "Lagoon", "css": "", "tokens": lagoon()}))
    p.until(lambda f: not p.is_working(f), "the turn's end", 30)
    p.see("Theme: saved Lagoon", 10, kind="text")
    expect(not green(), "made, it's drawn already")
    ask(p, "APP preview_theme " + json.dumps({"name": "Lagoon"}))
    p.until(lambda f: not p.is_working(f), "the turn's end", 30)
    p.until(lambda f: green(), "the theme on the window", 15)
    p.settle(0.4, 5)
    p.shot(f"meta-theme-{getattr(p, 'tag', 'app')}.png")
    ask(p, "APP undo {}")
    p.until(lambda f: not green(), "the look over", 15)
    ask(p, "APP preview_theme " + json.dumps({"name": "Nowhere"}))
    p.see("theme takes", 15, kind="text")


@check("P239-1")
def meta_context(p):
    "How full Meta's context is stands inside its bar, as a chat's does, with the percentage in its tip"
    open_meta(p)
    ask(p, p.fresh("how is the wick"))
    p.see("The short answer is", 15)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    said = p.until(lambda f: next((t for t in f.texts if re.fullmatch(r"[\d.]+k? / [\d.]+[kM]", t.text) and t.rect.x > p.edge), None), "its count", 6)
    p.shot(f"meta-context-{p.name}.png")
    p.hover(said)
    p.see("%", 4)


@check(ways=BOTH, web=True)
def meta_rotate_tip(p):
    "Rotate explains that the old conversation is kept before starting another"
    open_meta(p)
    p.settle(0.3, 5)
    p.shot(f"rotate-before-{p.light}.png")
    p.hover(p.see("=Rotate", kind="text"))
    p.cursor("hand", 3)
    p.rest(1.5)
    p.shot(f"rotate-over-{p.light}.png")
    p.see("A new conversation with Meta", 3, kind="text")
    p.see("this one's kept", 3, kind="text")
    y = p.see("=Rotate", kind="text").rect.cy
    expect(any(t.icon == "models-baude-model-claude" and abs(t.rect.cy - y) < 3 for t in p.now.texts), "no family icon beside Meta's model")


@check("6-248", own=True, ways=BOTH)
def meta_back_to_ask(p):
    "Ctrl+M from a filtered Inbox returns to the same ask even with a slow second host"
    from checks.inbox import inbox, raise_, right
    title, _, _ = raise_(p)
    inbox(p, title)
    p.see("First", inside=right(p))
    p.rig.link("far", "slow")
    try:
        open_meta(p)
        p.type("check the clock")
        p.until(lambda f: f.field and f.field.value == "check the clock", "the keys in Meta")
        p.key("ctrl+m")
        p.gone("=Rotate")
        p.see(title, inside=right(p), kind="text")
        p.see("First", inside=right(p))
    finally:
        p.rig.link("far", "ok")


def tell(p, tool, said=None, **given):
    """Meta's agent calls an app tool; what it did is said under its answer (unless what's on screen is another by then)."""
    import json
    ask(p, f"APP {tool} {json.dumps(given)}")
    if said:
        p.see(said, 20)
    else:
        p.until(lambda f: not f.find("=Rotate"), f"{tool}: Meta's page gone", 30)
    p.until(lambda f: not p.is_working(f), f"{tool}, done", 20)


@check("12-1", ways=(DARK,), s=150)
def brought_up_as_heard(p):
    "Asked for a chat by its name as speech hears it, Meta brings it up at once; two that sound alike, it's told both; Undo puts back the chat that was there"
    first = p.mine()
    open_meta(p)
    tell(p, "go_to", "Ask the user which", to="spare wicks part")
    p.shot("meta-two-alike.png")
    tell(p, "go_to", to="fix the slow clok")
    p.chat_shown("Fix the slow clock", 6)
    p.shot("meta-brought-up.png")
    open_meta(p)
    p.press(p.need("Undo"))
    p.chat_shown(first, 6)


@check("12-2", ways=(DARK,), s=150)
def pages_by_meta(p):
    "Meta brings up the Inbox and the scratch pad, takes what's in front off the screen, and goes back"
    first = p.mine()
    open_meta(p)
    tell(p, "go_to", to="the inbox")
    p.see("Search the Inbox", 6)
    open_meta(p)
    tell(p, "take_off")
    p.chat_shown(first, 6)
    open_meta(p)
    # (each by its own action's id: the first's words are on the page already as the second's sent)
    tell(p, "scratch_pad", "a3: Added to Scratch pad under Groceries", action="add", section="groceries", text="oat milk and a loaf")
    tell(p, "scratch_pad", "a4: Added to Scratch pad under Groceries", action="add", section="grocery", text="eggs")
    tell(p, "scratch_pad", action="open")
    p.see("oat milk and a loaf", 8)
    p.see("Groceries", 2)
    p.shot("meta-scratch-pad.png")
    open_meta(p)
    tell(p, "go_back")
    p.chat_shown(first, 6)


@check("12-3", ways=(DARK,), s=150)
def chat_started_by_meta(p):
    "Meta starts a chat with a task on the host named as it was heard and brings it up; Undo archives it"
    p.mine()
    task = p.fresh("Wind the tower clock")
    open_meta(p)
    tell(p, "new_chat", task=task, host="workshop")
    p.chat_shown(task, 12)
    p.see("The short answer", 20)
    p.shot("meta-started.png")
