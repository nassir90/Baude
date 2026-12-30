"""Settings' General and Telemetry: what's picked shows at once and is still picked after a restart. Pictures go to .tmp/shots."""
import json, pathlib, re, time
from checks import *
from checks.inbox import inbox, raise_
from checks.work import panel


def general(p):
    p.press(p.any("open-menu", "=Menu"))
    # (its rows, not its button's name: scrolled before it's there, Settings is pressed where it was and Mesh opens)
    p.until(lambda f: f.find("Settings") or f.find("Docker") or f.find("Changelog"), "the menu's rows", 8)
    p.settle(0.3, 3)
    if not p.now.find("Settings"):              # (with large text in a low window the menu is longer than the window)
        p.scroll((p.now.size[0] - 200, p.now.size[1] / 2), 2000)
        p.rest(0.3 * rigs.longer())
        p.settle(0.3, 3)
    p.press(p.any("Settings…", "Settings"))
    p.press(p.see("=General", 5))
    p.show("Accent Colour", 5)
    p.settle(0.3, 5)


def picture(p, step):
    p.settle(0.25, 4)
    p.shot(f"settings-{step}-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")


@check("1-98", web=True, s=90)
def looks_kept(p):
    "The accent, a size and a switch show at once and are still set after a restart"
    general(p)
    picture(p, "general")
    p.press("Accent Colour: System")
    p.see("=Orange", 3)
    picture(p, "accents")
    warm = lambda f: len({(t.rect.x, t.rect.y) for t in f.texts if (c := t.ink[:6]) and int(c[:2], 16) > int(c[4:], 16) + 80 and int(c[:2], 16) > int(c[2:4], 16) + 30}) + sum(1 for x in f.raw["fill"] if any(isinstance(c, str) and re.fullmatch(r"#?[0-9a-f]{6,8}", c) and (h := c.lstrip("#")) and int(h[:2], 16) > int(h[4:6], 16) + 80 and int(h[:2], 16) > int(h[2:4], 16) + 30 for c in x))
    cold = warm(p.now)
    p.press("=Orange")
    p.see("Accent Colour: Orange", 3)
    p.until(lambda f: warm(f) > cold, "links, icons and switches in orange", 3)
    before = p.see("=Accent Colour").rect.h
    p.scroll("=Accent Colour", 400)             # (in a small window it's further down)
    p.see("Text Scale +", 3)
    expect({"list-add", "list-remove"} <= {t.icon for t in p.now.texts} and not any(t.text.strip() in ("−", "+") for t in p.now.texts), "its + and − aren't icons of the app's")
    for _ in range(3):
        p.press("Text Scale +")
    p.show("130%", 3)
    p.scroll("Text Scale +", -4000)
    p.settle(0.2, 3)
    expect(p.see("=Accent Colour").rect.h > before, "the text didn't grow with Text Scale")
    p.press("Wrap long lines")
    picture(p, "picked")
    p.again()
    p.see("Juniper", 10)
    general(p)
    p.see("Accent Colour: Orange", 5)
    p.scroll("=Accent Colour", 400)
    p.show("130%", 3)
    picture(p, "after")


@check(web=True, s=90)
def telemetry_page(p):
    "Settings' Telemetry shows a host's groups"
    general(p)
    p.press("=Telemetry")
    p.settle(0.5, 8)
    picture(p, "telemetry")


def another_writes(p, change):
    """Another app or window of this computer's writes that in settings.json."""
    if isinstance(p, Web):
        p.js("""(async () => { const b = new BroadcastChannel('baude settings'); const r = indexedDB.open('baude', 1); await new Promise(ok => r.onsuccess = ok)
            const g = r.result.transaction('files').objectStore('files').get('settings.json'); await new Promise(ok => g.onsuccess = ok)
            b.postMessage(JSON.stringify({ ...JSON.parse(g.result || '{}'), ...%s })); b.close(); r.result.close(); return true })()""" % json.dumps(change))
        return
    at = p.rig.root / "apps" / p.name / "app/settings.json"
    aside = at.with_name("theirs")
    aside.write_text(json.dumps({**(json.loads(at.read_text()) if at.exists() else {}), **change}))
    aside.rename(at)


@check("1-99", web=True, s=60)
def settings_from_another(p):
    "What another app or window of this computer's writes in settings.json shows here at once, with Settings open, and what was set here stays"
    general(p)
    p.press("Wrap long lines")
    p.settle(0.4, 3)
    another_writes(p, {"accent": "orange"})
    p.see("Accent Colour: Orange", 2)
    picture(p, "from-another")
    another_writes(p, {"accent": "teal", "text_scale": 1.3})
    p.see("Accent Colour: Teal", 2)
    p.scroll("=Accent Colour", 400)
    p.show("130%", 3)
    p.settle(0.4, 4)                # (every row moves as the words grow)
    p.press("Text Scale −")
    p.show("120%", 3)
    p.scroll("Text Scale +", -4000)
    p.see("Accent Colour: Teal", 3)


@check("P177-1", "P143-1", "1-99", ways=(DARK,), s=90)
def baude_and_record(p):
    "Baude and Record open together: the accent, the sizes and a switch set in either show in the other at once, its Settings open or not, and one doesn't undo the other"
    shared = p.rig.root / "apps" / p.name / "app"
    notes = p.rig.root / "notes" / p.name
    notes.mkdir(parents=True, exist_ok=True)
    r = hand(Desktop)(p.rig, name=p.name + "-record", size=(1100, 760), env={"BAUDE_APP": "record", "BAUDE_BLOOD_HOME": str(shared), "RECORD_BLOOD_DATA": str(notes)})
    try:
        r.see("Make a Notebook", 15)
        for x in (p, r):
            x.key("cmd+,"); x.press(x.see("=General", 5)); x.see("Accent Colour", 5)
        def accent(who, was, to):
            who.press(who.see(f"Accent Colour: {was}", 3)); who.press(who.see(f"={to}", 3)); who.see(f"Accent Colour: {to}", 3)
        accent(p, "System", "Orange")
        r.see("Accent Colour: Orange", 3)
        before = r.see("=Accent Colour").rect.h
        for _ in range(3): p.scroll("=Accent Colour", 400) if not p.now.find("Text Scale +") else None; p.press("Text Scale +")
        p.show("130%", 3)
        r.until(lambda f: (w := f.find("=Accent Colour")) and w.rect.h > before, "Record's words as large", 3)
        # (the other way, and what the first set stays)
        r.settle(0.4, 4)
        accent(r, "Orange", "Teal")
        r.press("Wrap long lines")
        r.settle(0.4, 4)
        p.show("130%", 3)
        p.scroll("Text Scale +", -4000)
        p.see("Accent Colour: Teal", 3)
        kept = json.loads((shared / "settings.json").read_text())
        expect(kept.get("accent") == "teal" and abs(kept.get("text_scale", 1) - 1.3) < 0.01, f"kept as {kept}")
        # (with its Settings shut)
        r.key("esc"); r.until(lambda f: not f.find("=Accent Colour"), "Record's Settings shut", 4)
        accent(p, "Teal", "Red")
        r.rest(0.6)
        r.key("cmd+,"); r.press(r.see("=General", 5)); r.see("Accent Colour: Red", 5)
    finally:
        r.kill()


@check("2-80", "6-309", "5-93", "3-100", "7-90", "10-95", web=True, s=150)
def telemetry_whole(p):
    "Telemetry has a year of tokens by day, the models, the machine, each process sorted by CPU or by memory as is pressed, and the disk by part, largest first"
    h = p.rig.host()
    # (the host samples each minute: this app's process once it's been told of it)
    p.until(lambda f: str(p.p.pid) in json.dumps(h.ask("telemetry_read", what=["metrics"], **{"from": time.time() - 600}).get("metrics")) if isinstance(p, Desktop) else time.sleep(0.3) or h.ask("telemetry_read", what=["metrics"], **{"from": time.time() - 600}).get("metrics"), "a sample", 100)
    h.close()
    general(p)
    p.press("=Telemetry")
    p.see("Tokens by Day", 8)
    if not isinstance(p, Desktop):              # (the page opens at the host Meta's on: Workshop has the tokens)
        at = p.see("=Host", kind="text").rect
        beside = Rect(at.right, at.y - 12, p.now.size[0], at.h + 24)
        if p.now.find("=Attic", inside=beside):
            p.press(p.see("=Attic", inside=beside))
            p.press(p.see("=Workshop", 3, last=True))
            p.see("=Workshop", 5, inside=beside)
    p.settle(0.4, 5)
    p.shot(f"telemetry-cost-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
    mid = p.see("Tokens by Day").rect
    where = (mid.x + 40, p.now.size[1] * 0.6)
    seen, order, still = [], {}, 0
    size = lambda t: (m := re.match(r"^([\d.]+) (kB|MB|GB)$", t)) and float(m[1]) * {"kB": 1e3, "MB": 1e6, "GB": 1e9}[m[2]]
    def rows(f):
        """The processes: (their name, the size at their end), from the top."""
        head = f.find("Process", kind="text")
        # (down to their total: the next card has sizes too)
        total = next((l.rect.bottom for l in f.lines if head and l.text == "Total" and l.rect.y > head.rect.bottom), 1e9)
        return [(l.text, size(l.text)) for l in f.lines if head and head.rect.bottom < l.rect.y < total and size(l.text)]
    for _ in range(60):
        f = p.now
        new = [l.text for l in f.lines if l.text not in seen]
        seen += new
        still = 0 if new else still + 1
        if (b := f.find("Memory, Last 10 Minutes", kind="text")) and not order and b.rect.y < f.size[1] - 200:
            p.press(b)
            p.settle(0.3, 3)
            order["memory"] = rows(p.now)
            p.shot(f"telemetry-processes-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
            p.press(p.see("CPU, Last 10 Minutes", kind="text"))
            p.settle(0.3, 3)
        if still > 5: break
        p.scroll(where, 200)
        p.rest(0.3)
    said = " ".join(seen)
    for words in ("Most Used", "Cost at API Rates", "Models", "Machine", "Load", "Memory", "Disk", "Host Process", "Total"):
        expect(words in said, f"{words} isn't there: {said[said.find('Tokens by Day'):][:1500]}")
    expect(order.get("memory"), "there's no table of processes to sort")
    sizes = [x[1] for x in order["memory"]]
    expect(sizes[:-1] == sorted(sizes[:-1], reverse=True) or sizes[1:] == sorted(sizes[1:], reverse=True), f"by memory they're {order['memory']}")


@check(ways=(LIGHT, DARK_NARROW), web=True, s=90)
def theme_picked(p):
    "A theme's colours are on every part as it's picked, and Default takes them off"
    general(p)
    p.press(p.see("Theme: Default", 10))
    p.settle(0.3, 3)
    picture(p, "themes")
    p.key("down")
    p.key("down")
    p.key("enter")
    p.gone("Theme: Default", 5)
    picture(p, "theme-on")
    p.key("esc")
    p.settle(0.3, 3)
    picture(p, "theme-window")
    themed = p.now.find("=Inbox", kind="text").words[0].ink
    general(p)
    p.press(p.see("Theme: Claude", 5))
    p.press(p.see("=Default", 3, last=True))
    p.see("Theme: Default", 5)
    p.key("esc")
    p.until(lambda f: f.find("=Inbox", kind="text") and f.find("=Inbox", kind="text").words[0].ink != themed, "Default's own colours again", 5)
    picture(p, "theme-off")


@check(ways=(DARK,))
def meta_model_found(p):
    "The model Meta runs is searched for in Settings by its name, its family and what it's picked by, every word; Enter picks it"
    general(p)
    p.press("Model: Haiku")
    p.until(lambda f: f.field, "its search with the keys", 3)
    p.type("claude son"); p.settle(0.2, 4)
    rows = [t.text for t in p.now.texts if re.search("Sonnet|Opus|Haiku", t.text) and t.rect.y > p.now.field.rect.bottom and t.rect.x < p.now.field.rect.right]
    expect(rows and "Sonnet" in rows[0], f"found {rows}")
    p.key("enter")
    p.see("Model: Sonnet", 4)


def wearing(f):
    """What a theme leaves on the window: how wide its letters are, the pictures in its header, how light its page is, and how many names are cut."""
    page = f.fill(f.size[0] * 0.6, 60) or "#ffffffff"
    return f.find("=New session").rect.w, sum(p[1] < 40 for p in f.raw["pic"]), sum(int(page[n:n + 2], 16) for n in (1, 3, 5)) / 765, sum(t.text.endswith("…") for t in f.texts)


def wear(p, was, name):
    general(p)
    p.press(p.see(f"Theme: {was}", 10))
    p.press(p.see(f"={name}", 4, last=True))
    p.see(f"Theme: {name}", 8)
    p.key("esc")
    p.gone(f"Theme: {name}", 5)
    p.settle(0.4, 8)        # (less than the caret's half a second)
    return wearing(p.now)


@check(ways=(LIGHT, DARK), web=True, s=110)
def theme_worn(p):
    "A theme's letters, pictures and header are on the window, no word is cut by them, one that's only light stays light, and Default leaves nothing of it"
    p.see("=New session", 10)
    p.settle(0.4, 5)
    before = wearing(p.now)
    wear(p, "Default", "XP")
    # (its font's file comes after the rest of it)
    p.until(lambda f: abs(wearing(f)[0] - before[0]) > 1, "XP's own letters", 6)
    p.settle(0.4, 5)
    letters, pictures, light, cut = wearing(p.now)
    picture(p, "theme-xp")
    expect(abs(letters - before[0]) > 1, f"XP's letters are as wide as Baude's own: {letters}")
    expect(pictures > before[1] + 3, f"{pictures} pictures in XP's header, {before[1]} before")
    expect(light > 0.8, f"XP's page is dark: {light}")
    expect(cut <= before[3], f"{cut} names cut in XP's letters, {before[3]} before")
    letters, _, light, cut = wear(p, "XP", "IceWM")
    picture(p, "theme-icewm")
    expect((light > 0.5) == p.light, f"IceWM's page isn't as light as the system: {light}")
    expect(cut <= before[3] + 4, f"{cut} names cut in IceWM's letters, {before[3]} before")
    after = wear(p, "IceWM", "Default")
    expect(after == before, f"Default isn't as it was: {after}, {before} before")


@check("1-18", "P274-1", ways=(LIGHT, DARK), web=True, s=110)
def strip_under_the_bar(p):
    "Under a theme's coloured title bar a strip of the frame parts it from the white inside, a chat's and Files' tree beside it alike, and nothing white runs past the right or the bottom edge; Default has none"
    p.go_to("Files by their names")
    p.settle(0.4, 5)

    def down():
        """How tall what's between the bar and the inside is, and the colours of all three."""
        p.move((p.pane.cx, p.pane.cy))
        p.settle(0.4, 4)
        get, x = p.pixels(), p.pane.x + 14
        bar, last = get(x, 38), get(x, 44)
        inside = get(x, p.pane.y + 10)
        alike = lambda a, b: max(abs(m - n) for m, n in zip(a, b)) < 14
        rows = [get(x, y) for y in range(46, 64)]
        first = next((n for n, c in enumerate(rows) if alike(c, inside)), len(rows))
        return first, bar, rows[2], inside, last
    plain = down()[0]
    wear(p, "Default", "XP")
    for _ in range(6):      # (its bar's picture comes after its colours on a slow machine)
        tall, bar, strip, inside, _ = down()
        if bar[2] > bar[0] + 60:
            break
        p.rest(0.5)
    picture(p, "strip-xp")
    expect(bar[2] > bar[0] + 60, f"XP's bar isn't blue: {bar}")
    expect(min(inside) > 245, f"XP's inside isn't white: {inside}")
    expect(tall >= plain + 4 and max(abs(a - b) for a, b in zip(strip, inside)) > 12 and abs(strip[0] - strip[2]) < 40, f"{tall} between them, {strip}; {plain} in Default")
    w, h = (int(n) for n in p.now.size)
    get = p.pixels()
    expect(min(get(w - 3, h // 2)) < 245 and min(get(p.pane.cx, h - 3)) < 245, f"the inside runs past the edge: {get(w - 3, h // 2)} right, {get(p.pane.cx, h - 3)} below")
    side = panel(p, "Files")
    p.settle(0.4, 5)
    get = p.pixels()
    expect(min(get(side.right + 3, side.cy)) < 245 and min(get(side.cx, side.bottom + 4)) < 245, "Files runs past the edge")
    picture(p, "strip-xp-files")
    wear(p, "XP", "Default")
    expect(down()[0] == plain, "Default has a strip now")


def around(f):
    """The page's colour, how far under the header it begins, and what's at the window's right and foot beside it."""
    w, h = f.size
    x = w * 0.6
    page = f.fill(x, h * 0.3)
    head = next(y for y in range(int(f.find("=New session").rect.y), 0, -1) if f.fill(x, y) != page) if f.fill(x, f.find("=New session").rect.y) == page else -1
    return page, head, f.fill(w - 3, h * 0.3), f.fill(x, h - 3)


@check("1-18", ways=(LIGHT, DARK), s=110)
def theme_strip(p):
    "Under XP's coloured title bar a strip of the frame's colour parts it from the white page, which stops short of the window's right and foot, beside Files too; Default has no strip"
    p.see("=New session", 10)
    p.settle(0.4, 5)
    _, plain, *_ = around(p.now)
    wear(p, "Default", "XP")
    x = p.now.size[0] * 0.6
    p.until(lambda f: (f.fill(x, f.size[1] * 0.3) or "")[:6] == "ffffff" and around(f)[1] > plain + 4, "XP's white page, clear of its title bar", 8)
    page, head, right, foot = around(p.now)
    strip = p.now.fill(x, head - 2)
    picture(p, "strip")
    expect(head > plain + 4 and strip and strip != page, f"the page begins at {head} (Default's at {plain}), {strip} over it")
    expect(right != page and foot != page, f"the page's white is at the window's edge: {right} at the right, {foot} at the foot")
    p.key("ctrl+opt+b")
    p.see("=Files", 8, last=True)
    p.press(p.see("=Files", 5, last=True))
    p.settle(0.4, 8)
    picture(p, "strip-files")
    w, h = p.now.size
    over = [(f[4:8], f[8]) for f in p.now.raw["fill"] if f[8][:6] == "ffffff" and f[4] > w * 0.5 and (f[4] + f[6] > w + 0.5 or f[5] + f[7] > h + 0.5)]
    expect(not over, f"white past the window's edge beside Files: {over}")
    p.key("ctrl+opt+b")
    p.settle(0.4, 5)
    wear(p, "XP", "Default")
    p.until(lambda f: around(f)[1] == plain, "Default's page as it was, with no strip", 8)
    expect(around(p.now)[1] == plain, f"Default's page begins at {around(p.now)[1]}, {plain} before")


@check("B-33", ways=(DARK,), own=True, s=90)
def settings_of_before(p):
    "What was set in the Baude of before holds from the first start, that file left as it was; what's set here is this app's own from then on"
    p.see("New session")
    p.quit()
    own, before = p.rig.root / "apps" / p.name / "app/settings.json", p.rig.root / "before.json"
    own.unlink(missing_ok=True)
    was = json.dumps({"full_width": False, "zoom": 1.4, "of_another_version": [1, 2]})
    before.write_text(was)
    p.more["BAUDE_BEFORE"] = str(before)
    p.start()
    p.see("New session")
    p.go_to("Fix the slow clock")
    p.press(p.box)
    p.key("cmd+plus")
    now = p.until(lambda f: json.loads(own.read_text()) if own.exists() and "1.5" in own.read_text() else None, f"settings of its own: {own.exists() and own.read_text()[:300]}", 5)
    expect(now.get("zoom") == 1.5 and now.get("full_width") is False and now.get("of_another_version") == [1, 2], f"its own say {now}")
    expect(before.read_text() == was, "the file of before was written to")


@check("B-33", ways=(DARK,), own=True, s=90)
def hosts_of_before(p):
    "The hosts the Baude of before knew are known from the first start, by their names here, one turned off still off; that file's left as it was"
    p.see("New session")
    p.quit()
    own, before = p.rig.root / "apps" / p.name / "app/hosts.json", p.rig.root / "before-hosts.json"
    own.unlink(missing_ok=True)
    kept = lambda name, more: {"where": {"via": "ssh", "dest": f"sam@{name}"}, "info": {"id": f"{name}-1", "name": name}, "seen": time.time(), "by_hand": True, "found_by": "hand", "sessions": [], **more}
    # (its own host hasn't been told: what that says of a host goes first else)
    was = json.dumps({"servers": {"ssh:sam@shed": kept("shed", {"alias": "Potting shed", "deactivated": True, "untold": True})}, "removed": ["gone-1"]})
    before.write_text(was)
    p.more["BAUDE_BEFORE_HOSTS"] = str(before)
    p.start()
    p.see("New session")
    def shed(f):
        rows = json.loads(own.read_text()) if own.exists() else {"hosts": []}
        return next((h for h in rows["hosts"] if h["key"] == "ssh:sam@shed"), None)
    now = p.until(shed, "the shed among its own hosts", 8)
    expect(now["alias"] == "Potting shed" and now.get("off") and now.get("by_hand"), f"it's kept as {now}")
    expect("gone-1" in json.loads(own.read_text())["removed"], "a host removed isn't known as that")
    expect(before.read_text() == was, "the file of before was written to")


@check("6-290", "7-88", web=True, s=90)
def dependencies(p):
    "Dependencies says what each program's host has, and what installs what's missing; a decider is added and removed"
    general(p)
    p.press("=Dependencies")
    p.show("Providers", 10)
    p.show("Claude Code", 5)
    if p.now.find("=MLX") and not p.now.find("uv tool install mlx-vlm"):      # (a Mac's host only: what a local model lacks, with what installs it)
        beside = p.see("=MLX").rect
        expect(any(w.text != "MLX" and abs(w.rect.y - beside.y) < 20 and w.rect.x > beside.right for w in p.now.texts), "MLX's row says neither that it's there nor what installs it")
    picture(p, "deps")
    expect(not any(w.text.startswith(("window.", "deps.", "side_panel.", "mesh_versions.")) for w in p.now.texts), "a group is headed by its key")
    p.scroll(p.see("=Providers"), 3000)
    p.show("Deciders", 5)
    p.settle(0.3, 5)
    picture(p, "deciders")
    p.press(p.see("Name", 5, role="field", last=True))
    p.type("Oak")
    p.settle(0.2, 3)
    picture(p, "decider-typed")
    p.key("tab")
    p.type("1")
    p.until(lambda f: any("8000" in w.text and w.text != "http://127.0.0.1:8000" or "1http" in w.text for w in f.texts), "Tab goes on to the URL", 4)
    p.key("backspace")
    p.press("=Add Decider")
    p.show("Oak", 8)
    p.show("127.0.0.1:8000", 8)
    p.settle(0.3, 3)
    picture(p, "decider-added")
    p.press(p.see("Remove", 5, last=True))
    p.gone("=Oak", 8)


@check("10-22", own=True, s=90)
def installs_a_model(p):
    "A speech model that's missing is installed by its row's Install: how far it is, what went wrong with another try, and Installed once it's here"
    import hashlib, http.server, sys, threading
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    at = p.rig.root / "voice-files"
    at.mkdir(exist_ok=True)
    model, part = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8", b"made up " * 4096
    bad, slow = [True], threading.Event()

    class Files(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Length", str(len(part) * 2))
            self.end_headers()
            self.wfile.write(part)
            self.wfile.flush()
            if not bad[0]: slow.wait(20)
            self.wfile.write(b"x" * len(part) if bad[0] else part)

        def log_message(self, *a): pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Files)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    whole = hashlib.sha256(part * 2).hexdigest()
    files = [{"name": f"{model}/{n}", "hash": whole, "url": f"http://127.0.0.1:{server.server_port}/{n}"} for n in ("encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt")]
    (at / "list.json").write_text(json.dumps({"parakeet-v3": files}))
    p.more.update(BAUDE_VOICE_DIR=str(at / "models"), BAUDE_VOICE_LIST=str(at / "list.json"))
    p.again()
    general(p)
    p.press("=Dependencies")
    name = "=CPU / Parakeet TDT v3"
    head = p.see("=Providers", 10).rect
    for _ in range(20):
        p.settle(0.2, 3)
        if p.now.find(name) and p.now.find("=CPU / Pocket TTS"): break
        p.scroll((head.x + 40, head.y + 120), 200)
    def beside(f, what):
        """The one on that model's row."""
        at = f.find(name)
        return at and f.find(what, inside=Rect(0, at.rect.cy - 24, f.size[0], 48))
    picture(p, "voice-install")
    p.press(p.until(lambda f: beside(f, "=Install"), "Install beside the missing model", 5))
    p.until(lambda f: any("checksum" in w.text for w in f.lines), "why it stopped", 10)
    picture(p, "voice-install-failed")
    bad[0] = False
    p.press(p.until(lambda f: beside(f, "=Install"), "Install again", 5))
    p.until(lambda f: beside(f, "Installing "), "how far it is", 8)
    p.until(lambda f: beside(f, "Installing 49%"), "half of the largest file", 8)
    picture(p, "voice-installing")
    slow.set()
    p.until(lambda f: any(w.text.strip().endswith(model) for w in f.lines), "it's here, and where", 10)
    expect(not p.now.find("Installing "), "it still says it's installing")
    picture(p, "voice-installed")
    server.shutdown()


@check("5-93", ways=(DARK,), web=True, s=60)
def paths_picked_and_local(p):
    "A program's path in Dependencies is picked with the pointer and copied; the app's own machine is local in Telemetry as it is there"
    general(p)
    p.press("=Dependencies")
    path = p.until(lambda f: next((w for w in f.texts if w.text.endswith("/bin/claude")), None), "where Claude Code is", 10)
    p.settle(0.2, 3)
    path = p.see(path.text)
    y = path.seen.cy
    p.drag((path.seen.x + 1, y), (path.seen.x + 420, y))
    p.key("cmd+c")
    expect(p.copied() == path.text, f"copied {p.copied()!r}, not {path.text!r}")
    if not isinstance(p, Desktop): return       # (a page has no machine of its own)
    p.press("=Telemetry")
    p.until(lambda f: any(w.text == "local" and w.rect.x > p.edge for w in f.texts), "local on Telemetry", 8)
    expect(not any(w.text == "Workshop" for w in p.now.texts), "Telemetry calls this machine Workshop")


@check("3-106", web=True, s=90)
def dependencies_of_two(p):
    "Dependencies' Hosts filter: one host alone, a second with Shift under its own name, the list left open; the Deciders once, last; kept when Settings is opened again"
    general(p)
    p.press("=Dependencies")
    p.show("Claude Code", 10)
    here, other = "Workshop" if isinstance(p, Web) else "local", "Attic"    # (New session's: a page has no host of its own)
    p.see("Hosts: " + here, 3)
    dialog = p.see("=Providers", 5).rect
    inside = Rect(dialog.x - 20, dialog.y - 80, 780, 620)       # (the chat behind says its host too)
    expect(not p.now.find("=" + other, kind="text", inside=inside), "another host's name with one host picked")
    p.press("Hosts: " + here)
    box = p.see("Search hosts", 3).rect
    p.press(p.see("=" + other, 3, kind="text", inside=Rect(box.x - 40, box.bottom, 320, 240)), mods="shift")
    p.rest(0.4)
    expect(p.now.find("Search hosts") or p.now.field, "the list closed at a press with Shift")
    p.key("esc")
    p.see("Hosts: ", 3)
    p.see("=" + here, 5, kind="text")
    picture(p, "deps-two")
    at = p.see("=Providers").rect
    for _ in range(20):                  # (how far down depends on what this machine's host says it needs)
        if p.now.find("=" + other, kind="text", inside=inside): break
        p.scroll((at.x + 40, at.y + 60), 200)
        p.rest(0.4)
    p.see("=" + other, 5, kind="text", inside=inside)
    p.settle(0.3, 5)
    picture(p, "deps-second")
    p.scroll(p.see("=" + other, kind="text", inside=inside), 5000)
    p.show("Add Decider", 5)
    p.settle(0.3, 5)
    expect(len([w for w in p.now.texts if w.text == "Deciders"]) == 1, "Deciders isn't there once")
    picture(p, "deps-deciders")
    p.key("esc")
    p.settle(0.3, 3)
    general(p)
    p.press("=Dependencies")
    p.see("=" + here, 8, kind="text")
    p.press("Hosts: ")
    box = p.see("Search hosts", 3).rect
    p.press(p.see("=" + other, 3, kind="text", inside=Rect(box.x - 40, box.bottom, 320, 240)))
    p.see("Hosts: " + other, 3)
    p.show("Claude Code", 8)
    picture(p, "deps-other")


@check(ways=(DARK,), web=True, s=90)
def theme_keeps_mode(p):
    "A theme that's light in both is drawn light while the system's dark, and Default is dark again"
    def light(f):
        w = f.find("=Theme", kind="text")       # (not in every frame while the page comes: then neither light nor dark)
        return sum(int(w.words[0].ink[i:i + 2], 16) for i in (0, 2, 4)) if w else 500
    general(p)
    p.see("=Theme", 5, kind="text")
    dark = light(p.now)
    p.press(p.see("Theme: Default", 10))
    p.settle(0.3, 3)
    p.press(p.see("=XP", 3, last=True))
    p.see("Theme: XP", 5)
    p.until(lambda f: light(f) < dark / 2, "XP's own dark words, on its light window", 5)
    picture(p, "xp")
    p.key("esc")
    p.settle(0.3, 3)
    picture(p, "xp-window")
    general(p)
    p.press(p.see("Sidebar: Task pane", 5))
    p.press(p.see("=Folder list", 4, last=True))
    p.see("Sidebar: Folder list", 5)
    p.press("Sidebar: Folder list")
    p.press(p.see("=Task pane", 4, last=True))
    p.see("Sidebar: Task pane", 5)
    p.press(p.see("Theme: XP", 5))
    p.press(p.see("=Default", 3, last=True))
    p.until(lambda f: light(f) > dark * 0.9, "dark again", 5)


@check("2-81", "4-89", "P557-1", own=True, s=480, ways=(DARK,))
def telemetry_counts(p):
    "What's used is counted by its name and shown; with Collect Telemetry off it isn't, and the machine is sampled all the same till that's off too"
    h = p.rig.host()
    ask = lambda what, s=900: h.ask("telemetry_read", what=[what], **{"from": time.time() - s})
    def mesh(n):
        for _ in range(n):
            p.press(p.any("open-menu", "=Menu"))
            p.press("=Mesh")
            p.see("Update All", 8) if p.now.find("Update All") else p.rest(0.5)
            p.key("esc")
            p.rest(0.4)
    def counted():
        """How often ☰'s Mesh was picked, as the host has it."""
        return sum(c["count"] for r in ask("counters").get("counters") or [] for c in r["counts"] if c["name"] == "MainMenu.menu/Mesh")
    p.see("New session")
    p.rest(2)
    mesh(3)
    p.until(lambda f: time.sleep(1) or counted() == 3, "three of ☰'s Mesh with the host", 90)
    general(p)
    p.press("=Telemetry")
    p.see("Tokens by Day", 8)
    p.settle(0.4, 5)
    where = (p.see("Tokens by Day").rect.x + 40, p.now.size[1] * 0.6)
    row = lambda f: next((l for l in f.lines if (m := f.find("=Mesh", kind="text", inside=Rect(where[0] - 60, 0, 600, 5000))) and abs(l.rect.cy - m.rect.cy) < 6 and "3" in l.text), None)
    for _ in range(40):
        if row(p.now): break
        p.scroll(where, 200)
        p.rest(0.3)
    expect(row(p.now), "Most Used has no Mesh, three times")
    p.shot("telemetry-counts.png")
    p.scroll(where, -9000)
    p.settle(0.4, 5)
    sampled = lambda: max((r["at"] for r in ask("metrics").get("metrics") or [] if "at" in r), default=0)
    state = lambda: ask("metrics", 60)["state"]
    p.press(p.see("Collect Telemetry"))
    p.until(lambda f: not state()["on"], "it off with the host", 5)
    expect(state()["machine"], "the machine's sampling went off with it")
    was = sampled()
    p.key("esc")
    p.rest(0.5)
    mesh(2)
    p.until(lambda f: time.sleep(1) or sampled() > was + 50, "the machine sampled a minute on", 150)
    expect(counted() == 3, f"with Collect Telemetry off it's counted {counted()}")
    general(p)
    p.press("=Telemetry")
    p.press(p.see("Sample the Machine", 8))
    p.until(lambda f: not state()["machine"], "sampling off with the host", 5)
    was = sampled()
    p.rest(75)
    expect(sampled() == was, "it's sampled with both off")
    h.close()




def package(p, name, skin, files=(), css="", **more):
    """A made-up theme on the test's own hosts: a skin.json, no colours or sheet of its own."""
    import io, zipfile
    parts = {"manifest.json": {"format": 1, "name": name, "title": name, "version": "1", "tokens": "tokens.json", "colours": "colours.json", "skin": "skin.json", "credits": [], **more},
             "tokens.json": {"sets": {}, "modifiers": {"theme": {"contexts": {"light": [], "dark": []}}}}, "colours.json": {"light": {}, "dark": {}}, "skin.json": skin}
    if css:
        parts["theme.css"] = css
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        for k, v in parts.items():
            z.writestr(k, v if isinstance(v, str) else json.dumps(v))
        for k, v in files:
            z.writestr(k, v)
    for at in (p.rig.root / "data", p.rig.root / "attic/data"):
        to = at / "baude/themes" / name
        to.mkdir(parents=True, exist_ok=True)
        (to / "package.baudetheme").write_bytes(b.getvalue())
        if css:
            (to / "theme.css").write_text(css)


def grain():
    """A small picture to repeat over paper."""
    import struct, zlib
    chunk = lambda kind, d: struct.pack(">I", len(d)) + kind + d + struct.pack(">I", zlib.crc32(kind + d))
    row = lambda y: b"\0" + b"".join(bytes((255, 255, 255, 26 if (x // 8 + y // 8) % 2 else 0)) for x in range(32))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 32, 32, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(row(y) for y in range(32)))) + chunk(b"IEND", b"")


def lit(two):
    v = int(two, 16) / 255
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def written(v):
    return round(255 * (v * 12.92 if v <= 0.0031308 else 1.055 * v ** (1 / 2.4) - 0.055))


def light_of(hue):
    one = lambda v: v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4
    return sum(k * one(int(hue[i:i + 2], 16) / 255) for k, i in ((0.2126, 0), (0.7152, 2), (0.0722, 4)))


def apart(a, b):
    a, b = sorted((light_of(a.lstrip("#")), light_of(b.lstrip("#"))))
    return (b + 0.05) / (a + 0.05)


PAPERS = {"f6eedb", "c4a074", "1e4634", "8e1520"}



def on_paper(f, inside, papers):
    """Each run of letters there on one of those colours: (words, ink, the colour)."""
    out = []
    for t in f.texts:
        if re.match(r"\w.{2}", t.text) and inside.holds(t.rect.x, t.rect.cy) and t.seen.h > 6:
            at = (f.fill(t.rect.x + 1, t.rect.cy) or "")[:6]
            if at in papers:
                out.append((t.text, t.ink[:6], at))
    return out


def put_on(p, was, name):
    general(p)
    at = p.see(f"Theme: {was}", 10)
    # (another row may say the same word: the menu's own is one more)
    n = sum(t.text == name for t in p.now.texts)
    p.press(at)
    p.until(lambda f: sum(t.text == name for t in f.texts) > n, f"{name} in the menu", 4)
    p.press(p.see(f"={name}", 4, last=True))
    p.see(f"Theme: {name}", 8)
    p.key("esc")
    p.settle(0.4, 6)


# (wide: a narrow window is too low for its chats under the Bots)
@check(web=True, ways=(DARK, LIGHT), s=110)
def paper_worn(p):
    "On a theme's paper chats, Bots and asks each have a card, the same after a restart; its words and links are read there; the Inbox's row is in foil; Default takes it all off"
    package(p, "Parcels", {"cards": {}, "surfaces": {"inbox": "foil"}, "greeting": {"texture": "skin/grain.png"}}, [("skin/grain.png", grain())])
    p.see("=New session", 10)
    side = lambda f: {w: on for w, _, on in on_paper(f, p.side, PAPERS)}
    expect(not side(p.now), "there are cards before a theme has any")
    before = wearing(p.now)
    title, ask, whose = raise_(p, "Read [the rules](https://example.com/rules) first.\n\n| Lamp | Oil |\n|---|---|\n| North | 3 |\n")
    put_on(p, "Default", "Parcels")
    p.until(lambda f: len(set(side(f).values())) > 1, "chats on cards of more than one paper", 6)
    picture(p, "paper")
    was = side(p.now)
    for words, ink, on in on_paper(p.now, p.side, PAPERS):
        expect(apart(ink, on) >= 3, f"{words}: {ink} on {on}")
    row = p.now.find("=Inbox", kind="text")
    expect(p.now.fill(row.rect.x, row.rect.cy) != p.now.fill(row.rect.x, p.now.find("=Meta", kind="text").rect.cy) or row.words[0].ink[:6] == "f7dc8a", "the Inbox's row isn't in foil")
    p.press(p.see("=Inbox"))
    card = p.see(title, 10, kind="text")
    p.settle(0.4, 6)
    picture(p, "paper-inbox")
    f = p.now
    ground = (f.fill(card.rect.x + 1, card.rect.y - 4) or "")[:6]
    expect(ground in PAPERS, f"the ask isn't on a card: {ground}")
    for words in ("the rules", "Forward", title, "First", "Second", "Dismiss", "Lamp", "North"):
        w = f.find(words, kind="text")
        expect(w and apart(w.words[0].ink[:6], (f.fill(w.rect.x + 1, w.rect.cy) or ground)[:6]) >= 4.5, f"{words} can't be read on its card: {w and w.words[0].ink} on {f.fill(w.rect.x + 1, w.rect.cy)}")
    cell = (f.fill(f.find("North", kind="text").rect.x + 1, f.find("North", kind="text").rect.cy) or "")[:6]
    expect(cell != ground, "the table has no ground of its own on the card")
    if not isinstance(p, Web):
        p.again()
        p.until(lambda f: len(side(f)) > 2, "the cards again", 10)
        now = side(p.now)
        expect(all(now[k] == was[k] for k in now if k in was), f"other cards after a restart: {was}, then {now}")
    put_on(p, "Parcels", "Default")
    p.until(lambda f: not side(f), "the cards gone", 5)
    expect(wearing(p.now)[0] == before[0], "Default isn't as it was")


@check(web=True, s=90)
def drops_worn(p):
    "Under a theme of glass each chat is on a drop of it and so is the Inbox's row, and its words are read there"
    package(p, "Bubbles", {"cards": {k: "blob" for k in ("bot", "group", "big")} | {"leaf": ["blob"]}, "surfaces": {"inbox": "blob"}, "blob": {"tints": ["#3344aaff", "#33ffaa44"]}})
    p.see("=New session", 10)
    ink = p.now.find("=Inbox", kind="text").words[0].ink
    put_on(p, "Default", "Bubbles")
    p.until(lambda f: f.find("=Inbox", kind="text").words[0].ink != ink, "the Inbox's row in the drop's ink", 5)
    picture(p, "drops")
    names = [t for t in p.now.texts if re.match(r"\w.{2}", t.text) and p.side.holds(t.rect.x, t.rect.cy) and t.size > 11]
    expect(names and all(light_of(t.ink) < 0.25 for t in names), f"words on glass aren't in its ink: {[(t.text, t.ink) for t in names if light_of(t.ink) >= 0.25][:4]}")
    p.press(p.see("=Inbox"))
    p.settle(0.4, 6)
    picture(p, "drops-inbox")
    put_on(p, "Bubbles", "Default")
    p.until(lambda f: f.find("=Inbox", kind="text").words[0].ink == ink, "Default again", 5)


@check(web=True, s=110)
def old_bars(p):
    "A theme with old scrollbars has one on whatever can scroll, there all the time and moved by hand; its terminal is in the theme's colours; Default takes them off"
    package(p, "Girders", {"scrollbars": "classic", "avatars": {"colors": ["#224466"], "ink": "#ffe070"}}, css="@define-color terminal_bg_color #203a4e;\n@define-color terminal_fg_color #ffe9b0;\n")
    p.see("=New session", 10)
    # (an old bar's far edge is one black line, a point wide)
    edges = lambda f: [Rect(*q[:4]) for q in f.raw["fill"] if q[2] == 1.0 and q[3] >= 40 and q[8][:8] == "000000ff"]
    expect(not edges(p.now), "there are old bars before a theme has any")
    put_on(p, "Default", "Girders")
    p.until(edges, "an old bar", 5)
    p.settle(0.4, 6)
    p.rest(2.5)                 # (past when Baude's own goes)
    picture(p, "bars")
    bar = next((r for r in edges(p.now) if r.x < p.side.right + 2), None)
    expect(bar, f"the list of chats has none: {edges(p.now)}")
    letter = lambda f: next((t.ink[:6] for t in f.texts if t.text == "W" and p.side.holds(t.rect.x, t.rect.cy)), "ffe070")
    expect(letter(p.now) == "ffe070", f"the letters on faces aren't in the theme's ink: {letter(p.now)}")
    at = p.now.scrolled(p.side)
    p.drag((bar.x - 7, bar.y + 10), by=(0, 60))
    p.until(lambda f: f.scrolled(p.side) > at + 60, "the list moved by its bar", 3)
    # (what's beneath a menu keeps its bar, and a menu too long for the window has one like it)
    was = p.now.size
    p.resize(int(was[0]), 480)
    p.settle(0.4, 4)
    p.press(p.any("open-menu", "=Menu"))
    menu = p.see("=Terminal", 4).rect
    p.settle(0.3, 4)
    left = [r for r in edges(p.now) if r.x < p.side.right + 2]
    expect(left, "the list's bar went as a menu opened over the window")
    p.shot(f"old-bars-menu-{p.name}.png")
    beside = [r for r in edges(p.now) if r.x > p.side.right + 2]
    expect(beside, f"a menu longer than the window has no old bar: {edges(p.now)}")
    expect(menu.right <= beside[-1].x - 14, f"the bar at {beside[-1].x} lies over the menu's rows, which end at {menu.right}")
    p.key("esc")
    p.resize(int(was[0]), int(was[1]))
    p.settle(0.4, 4)
    if not isinstance(p, Web):
        p.press(p.any("open-menu", "=Menu"))
        p.press(p.see("=Terminal", 4))
        p.until(lambda f: any(q[8][:6] == "203a4e" and q[2] > 200 for q in f.raw["fill"]), "a terminal on the theme's ground", 10)
        p.press(p.any("Hide", "=Close", "window-close", inside=Rect(p.now.size[0] - 60, 0, 60, 50)))
        p.see("=New session", 5)
    put_on(p, "Girders", "Default")
    p.until(lambda f: not edges(f), "the old bars gone", 5)


@check(web=True, s=60)
def theme_too_new(p):
    "A theme's package made for another version of Baude is its colours only: none of its cards, and nothing breaks"
    package(p, "Later", {"cards": {}, "surfaces": {"inbox": "foil"}}, baude={"wire_min": 900})
    p.see("=New session", 10)
    ink = p.now.find("=Inbox", kind="text").words[0].ink
    put_on(p, "Default", "Later")
    p.rest(1.5)
    expect(not on_paper(p.now, p.side, PAPERS) and p.now.find("=Inbox", kind="text").words[0].ink == ink, "its cards are drawn all the same")
    put_on(p, "Later", "Default")


@check("5-96", own=True, s=120, ways=(DARK,))
def disk_full(p):
    "With no room on this computer's disk that's said once, in plain words, and a setting, a message and another chat go on as ever"
    p.see("New session")
    p.quit()
    p.more["BAUDE_FAKE_DISK_FULL"] = "1"
    p.start()
    general(p)
    p.press("Accent Colour: System")
    p.see("=Orange", 3)
    p.press("=Orange")
    p.see("Accent Colour: Orange", 3)
    p.see("disk is full", 5)
    picture(p, "disk-full")
    p.gone("disk is full", 15)
    p.key("esc")
    p.gone("Accent Colour: Orange", 5)
    w = p.watch()
    title = p.mine()
    first = p.fresh("still going")
    p.say(first)
    p.until(lambda f: p.host_has(first) == 1, "its message at the host", 20)
    p.done()
    p.mine()
    p.say(p.fresh("here as well"))
    p.done()
    p.go_to(title)
    p.see(first, 10)
    w.stop()
    expect(not any("disk is full" in f.all for f in w.frames), "it was said again")


@check("6-284", own=True, s=100, ways=(DARK,))
def settings_large(p):
    "In a window 700 wide with everything twice as large, every page of Settings is inside the dialog: no switch, button or box past its side"
    general(p)
    another_writes(p, {"text_scale": 2.0, "icon_scale": 2.0})
    p.resize(700, 800)
    p.rest(1)
    p.settle(0.4, 5)
    wrong, names = [], ("General", "Subscriptions", "Access", "Telemetry", "Operators", "Packages", "Dependencies")
    for name in names:
        page = p.now.find(f"={name}", kind="control")
        if not page: continue
        p.press(page)
        p.settle(0.5, 6)
        picture(p, f"large-{name.lower()}")
        for _ in range(4):
            wrong += [f"{name}: {c.role} {c.name[:40]!r} ends at {c.rect.right:.0f}, the dialog at 676" for c in p.now.controls
                      if c.rect.y > 80 and 24 < c.rect.x < 676 < c.rect.right]
            p.scroll((350, 500), 500)
            p.settle(0.2, 3)
    expect(not wrong, "; ".join(dict.fromkeys(wrong)))


@check("6-285", own=True, s=90, ways=(DARK,))
def settings_in_two(p):
    "What's set in one window shows in the other at once; two set within a second both stay, after a restart too"
    p.go_to("Repaint the hands")
    p.key("cmd+n")
    p.until(lambda f: len(p.windows) == 2, "a second window", 8)
    p.window(1)
    p.until(lambda f: f.find("Juniper"), "its list", 10)
    general(p)
    p.window(0)
    general(p)
    def wrap(f):
        return next((c.on for c in f.controls if "Wrap long lines" in (c.name, c.value) and 40 < c.rect.w < 60), None)

    p.until(lambda f: wrap(f) is True, "Wrap on by default", 3)
    p.press("Wrap long lines")
    p.press("Accent Colour: System")
    p.press(p.see("=Orange", 3))
    p.see("Accent Colour: Orange", 3)
    p.window(1)
    p.see("Accent Colour: Orange", 2)
    p.until(lambda f: wrap(f) is False, "Wrap off in the second window", 2)
    picture(p, "other-window")
    p.window(0)
    p.rest(1.5)
    p.see("Accent Colour: Orange", 1)
    at = p.rig.root / "apps" / p.name / "app/settings.json"
    kept = json.loads(at.read_text())
    # Wrap long lines starts on. Its single press must survive the accent change.
    expect(kept.get("accent") == "orange" and kept.get("code_wrap") is False, f"kept: {kept}")
    p.again()
    general(p)
    p.see("Accent Colour: Orange", 5)
    p.until(lambda f: wrap(f) is False, "Wrap still off after restart", 3)


@check("1-98", "6-287", own=True, s=90, ways=(DARK, LIGHT))
def accent_everywhere(p):
    "The accent picked colours the switches, the dialog's own button and the chat's marks at once, and nothing's left in the one before"
    p.go_to("Repaint the hands")
    blue = lambda f: [Rect(*x[:4]) for x in f.raw["fill"] if hue(x[8]) == "blue" and x[2] > 5 and x[3] > 5]
    orange = lambda f: [Rect(*x[:4]) for x in f.raw["fill"] if hue(x[8]) == "orange" and x[2] > 5 and x[3] > 5]
    general(p)
    was = blue(p.now)
    expect(was, "nothing was in the accent to begin with")
    p.press("Accent Colour: System")
    p.press(p.see("=Orange", 3))
    p.see("Accent Colour: Orange", 3)
    p.settle(0.5, 5)
    picture(p, "accent-orange")
    expect(orange(p.now) and not blue(p.now), f"still blue: {blue(p.now)[:4]}; orange: {len(orange(p.now))}")
    p.key("esc")
    p.settle(0.5, 5)
    expect(orange(p.now) and not blue(p.now), f"in the window still blue: {blue(p.now)[:4]}; orange: {len(orange(p.now))}")


def hue(c):
    r, g, b = (int(c[i:i + 2], 16) for i in (0, 2, 4))
    if max(r, g, b) - min(r, g, b) < 90: return ""
    return "blue" if b == max(r, g, b) and r < 110 else "orange" if r == max(r, g, b) and b < 90 and 60 < g < 200 else ""


def faint(f, least=2.5):
    """The words that hardly show on what's behind them (what's off is greyed on purpose, and shows still)."""
    out = []
    for t in f.texts:
        at = f.fill(max(t.rect.x, t.seen.x) + 1, t.rect.cy)
        if not at or t.seen.h < 6 or t.seen.w < 6 or not re.match(r"\w.{2}", t.text): continue
        if re.search(r"k / \d+k$", t.text): continue        # (the meter's bar is said by its whole length, not what's cut of it)
        k = int(t.ink[6:8] or "ff", 16) / 255
        ink = "".join(f"{round(int(t.ink[i:i + 2], 16) * k + int(at[i:i + 2], 16) * (1 - k)):02x}" for i in (0, 2, 4))
        if t.ink[6:8] == "4a": continue         # (half as strong as a note is: what can't be used now, and only that)
        if apart(ink, at[:6]) < least: out.append(f"{t.text[:30]!r} {t.ink} on {at}")
    return out


@check("6-288", own=True, s=100, ways=(DARK,))
def look_follows(p):
    "The system going light and dark again, a chat, Settings and the Inbox change with it while they're open, with no words left in the colours of before"
    p.more["BAUDE_LOOK"] = ""                       # (the system's, not one picked for it)
    p.again()
    p.go_to("Repaint the hands")
    for place in ("chat", "settings", "inbox"):
        if place == "settings": general(p)
        if place == "inbox": p.press("=Inbox"); p.see("Search the Inbox", 8)
        for dark in (False, True):
            p.verb('shell looks {"dark":%s,"still":false}' % ("true" if dark else "false"))
            p.rest(0.6)
            p.settle(0.3, 5)
            ground = p.pixels()(p.now.size[0] / 2, p.now.size[1] / 2 + 40)
            wrong = faint(p.now)
            p.shot(f"look-{place}-{'dark' if dark else 'light'}.png")
            expect((sum(ground) < 330) == dark, f"{place}: its ground is {ground} as the system went {'dark' if dark else 'light'}")
            expect(not wrong, f"{place}, {'dark' if dark else 'light'}: " + "; ".join(wrong[:6]))
        if place == "settings": p.key("esc"); p.rest(0.6)


@check("3-99", own=True, s=100, ways=(DARK,))
def telemetry_stays(p):
    "Telemetry scrolled down stays there to the point while its numbers go on coming"
    general(p)
    p.press("=Telemetry")
    p.see("Tokens by Day", 20)
    where = (p.now.size[0] / 2 + 60, p.now.size[1] * 0.6)
    p.scroll(where, 900)
    p.settle(0.4, 5)
    far = lambda: max((s[5] for s in p.now.raw["scroll"] if Rect(*s[:4]).holds(*where)), default=0)
    was = far()
    expect(was > 100, f"it didn't scroll: {was}")
    w = p.watch()
    p.rest(30)
    w.stop()
    expect(abs(far() - was) < 0.5, f"it was {was} down and is {far()}")


def unread(p, least, inside=None, before=()):
    """The words on the window that hardly show on what's drawn behind them: [(contrast, words, ink, ground)], the worst first. (Not what's white on a
    theme's own title bar: XP's buttons are as light as Windows XP's. Nor what was there `before` a menu opened: it may lie under it, one of the menu's
    arrows where its letters are.)"""
    look, out = p.pixels(), []
    for t in p.now.texts:
        x, y = max(t.rect.x, t.seen.x) - 2, t.seen.cy
        if (t.text, t.rect) in before or t.seen.h < 8 or t.seen.w < 8 or x < 1 or inside and not inside.holds(x, y) or not re.match(r"\w.{2}", t.text): continue
        under = p.now.under(t.seen.cx, t.seen.cy)
        if under and under.off or t.rect.y < 46 and t.ink[:6] == "ffffff" or re.search(r"k / \d+k$", t.text): continue
        ground = "".join(f"{v:02x}" for v in look(x, y)[:3])
        k = int(t.ink[6:8] or "ff", 16) / 255
        # (the Mac's app mixes a thin ink in linear light: it's lighter than halfway between the two as they're written)
        ink = "".join(f"{written(lit(t.ink[i:i + 2]) * k + lit(ground[i:i + 2]) * (1 - k)):02x}" for i in (0, 2, 4))
        # (under a list or a dialog it's told all the same: it's seen where some of its letters have their own colour)
        there = [look(t.seen.x + n / 2, t.seen.cy + d) for n in range(0, int(min(t.seen.w, 40) * 2)) for d in (-3, 0, 2)]
        if not any(sum(abs(c - int(ink[i:i + 2], 16)) for c, i in zip(s, (0, 2, 4))) < 40 for s in there): continue
        if apart(ink, ground) < least: out.append((round(apart(ink, ground), 1), t.text[:28], ink, ground))
    return sorted(out)


@check("1-109", "4-118", "5-101", own=True, s=170, ways=(DARK, LIGHT))
def themes_read(p):
    "In every bundled theme the words of a chat, its code, the menu, the / list, the Inbox and Settings show on what's behind them"
    p.go_to("Repaint the hands")
    names = ("Claude", "IceWM", "XP")
    was, wrong = "Default", []
    for name in names:
        wear(p, was, name)
        was = name
        there = set()
        def look(place):
            p.settle(0.3, 4)
            # (XP's left bar is Windows XP's: white on its light blue)
            bad = [b for b in unread(p, 3.0, Rect(140, 24, 820, 700) if place == "settings" else None, there if place in ("menu", "commands") else ()) if not (name == "XP" and (b[2] == "ffffff" and b[0] >= 2.5 or b[1] == "clock"))]
            if bad:
                p.shot(f"theme-{re.sub('[^a-z0-9]+', '-', name.lower())}-{place}-{'light' if p.light else 'dark'}.png")
                wrong.append(f"{name}, {place}: " + ", ".join(f"{w!r} {c} ({i} on {g})" for c, w, i, g in bad[:4]))
        look("chat")
        there |= {(t.text, t.rect) for t in p.now.texts}
        p.press(p.any("=Menu", "Main menu")); p.rest(0.4); look("menu"); p.key("esc")
        p.press(p.box); p.type("/"); p.rest(0.6); look("commands"); p.key("esc"); p.key("cmd+a"); p.key("backspace")
        general(p); look("settings"); p.key("esc"); p.rest(0.3)
    expect(not wrong, f"{len(wrong)} places of {len(names)} themes: " + " | ".join(wrong))


def cut_in(p, field):
    """How far in from its left edge the first row of the box round a field starts: about nothing where its corner's square."""
    look, y = p.pixels(), field.cy
    same = lambda a, b: sum(abs(m - n) for m, n in zip(a, b)) < 12
    x = field.x + 1
    ground = look(x, y)
    while x > 0 and same(look(x - 0.5, y), ground): x -= 0.5
    in_, top = x + 7, y          # (past the corner, before the words)
    while top > 0 and same(look(in_, top - 0.5), ground): top -= 0.5
    # (outside a box with an edge may be of its own colour: it's the last bit of the corner that tells)
    return max((n / 2 + 0.5 for n in range(14) if not same(look(x + n / 2, top), ground)), default=0)


@check("1-63", own=True, s=100, ways=(DARK, LIGHT))
def square_searches(p):
    "In a theme with square corners the search boxes of ⌘K and of the model list are square too, and in Default they're rounded"
    p.mine()
    def both(name):
        out = []
        p.key("cmd+k"); p.until(lambda f: f.field and f.find("Search", kind="text"), "⌘K", 5); p.settle(0.4, 4)
        out.append(cut_in(p, p.now.field.rect)); p.shot(f"square-names-{name}.png"); p.key("esc"); p.rest(0.3)
        p.press(p.any("Opus 5.6", "Opus…", inside=Rect(0, 0, 2000, 44)))
        p.until(lambda f: f.field and "Search models" in (f.field.name or ""), "the models", 5); p.settle(0.4, 4)
        out.append(cut_in(p, p.now.field.rect)); p.shot(f"square-models-{name}.png"); p.key("esc"); p.rest(0.3)
        return out
    own = both("default")
    wear(p, "Default", "IceWM")
    square = both("icewm")
    expect(min(own) >= 1.5, f"Baude's own aren't rounded: {own}")
    expect(max(square) <= 1, f"IceWM's aren't square: {square}, Baude's own {own}")


@check("6-289", own=True, s=90, ways=(DARK,))
def code_font(p):
    "Another code font picked in Settings is what a chat's code is in at once, and after a restart; the words around it stay as they were"
    p.go_to("Repaint the hands")
    def drawn(words):
        """How those letters are drawn (which font it is isn't told)."""
        at = p.until(lambda f: next((t for t in f.texts if t.text.strip().startswith(words) and t.seen.h > 8), None), words, 10).rect
        look = p.pixels()
        return [sum(look(at.x + n / 2, at.y + m / 2)) // 96 for m in range(int(at.h * 2)) for n in range(int(min(at.w, 60) * 2))]
    was, said = drawn("oil"), drawn("New session")
    general(p)
    p.press("Code Font: JetBrains Mono")
    p.settle(0.3, 4)
    picture(p, "code-fonts")
    p.press(p.see("=Fira Code", 3))
    p.gone("Code Font: JetBrains Mono", 5)
    p.key("esc")
    p.gone("=Code Font", 4)
    p.settle(0.4, 4)
    p.shot("code-font.png")
    now = drawn("oil")
    expect(now != was, "the code is drawn as before")
    expect(drawn("New session") == said, "the other words changed too")
    p.again()
    p.see("Juniper", 15)
    p.settle(0.5, 6)
    expect(drawn("oil") == now, "after a restart the code isn't in the font picked")



SETTINGS_PAGES = ("General", "Operator", "Access", "Usage", "Subscriptions", "Dependencies", "Telemetry")


def page_down(f):
    """How far down the open page of Settings is: it's under its Close, and what's behind it scrolls too."""
    shut = f.find("Close", kind="control")
    return next((s[5] for s in reversed(f.raw["scroll"]) if shut and s[1] >= shut.rect.bottom - 2 and s[0] < f.size[0] / 2 < s[0] + s[2] and 0 <= shut.rect.right - s[0] - s[2] + 8 < 60), None)


def pages_of(p):
    """Each of Settings' pages from its top to its end: (its name, where it's drawn), a time for each part in sight."""
    for name in SETTINGS_PAGES:
        tab = p.now.find(f"={name}", kind="control")
        if not tab: continue                     # (a host may not have it)
        p.press(tab)
        p.settle(0.5, 6)
        shut = p.see("Close", kind="control").rect
        box = Rect(p.now.size[0] - shut.right - 4, shut.bottom + 6, 2 * shut.right + 8 - p.now.size[0], p.now.size[1] - 2 * shut.bottom)
        for _ in range(30):
            yield name, box
            was = page_down(p.now)
            p.scroll((box.x + box.w / 2, box.y + box.h - 12), box.h * 0.8)
            p.settle(0.25, 3)
            if page_down(p.now) == was: break


@check("6-284", "6-288", ways=BOTH, web=True, s=150)
def settings_fit(p):
    "Nothing on any of Settings' pages runs off its side or is too near its ground to read, in light and dark, wide and narrow"
    general(p)
    out, dull, seen = {}, {}, set()
    for name, box in pages_of(p):
        seen.add(name)
        for c in p.now.controls:
            r = c.rect
            if c.name and r.y > box.y and r.bottom < box.bottom and r.w > 0 and (r.x < box.x - 1 or r.right > box.right + 1) and r.w < p.now.size[0] - 60:
                if box.holds(r.cx, r.cy) or r.x < box.right < r.right: out[f"{name}: {c.name}"] = (round(r.x), round(r.right))
        for t in p.now.texts:
            if not t.icon and re.match(r"\w.{2}", t.text) and t.seen.h > 6 and box.holds(t.rect.x, t.rect.cy) and t.ink[6:] in ("", "ff"):
                under = p.now.fill(t.rect.x + 1, t.rect.cy)
                if under and (far := apart(t.ink[:6], under[:6])) < 3: dull[f"{name}: {t.text}"] = round(far, 1)
                if t.rect.right > box.right + 1: out[f"{name}: {t.text}"] = (round(t.rect.x), round(t.rect.right))
    p.shot(f"settings-fit-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
    expect({"General", "Subscriptions", "Dependencies", "Telemetry"} <= seen, f"only these pages were there: {seen}")
    expect(not out, f"past the side: {dict(list(out.items())[:8])}")
    expect(not dull, f"too faint to read: {dict(list(dull.items())[:8])}")


@check("6-285", "3-99", web=True, s=90)
def settings_stay(p):
    "A page of Settings stays where it's scrolled as something on it is changed, and the change is there at once"
    general(p)
    # In a short window the Size heading alone is visible after 300 points.
    p.scroll("=Accent Colour", 460)
    p.settle(0.4, 5)
    p.see("=Text Scale", 4, kind="text")
    r = p.see("Text Scale +", 4).rect
    p.press("Text Scale +")
    p.show("110%", 3)
    p.settle(0.4, 5)
    now = p.see("Text Scale +", 2).rect
    expect(abs(now.y - r.y) < 40, f"it went from {r.y:.0f} to {now.y:.0f} as the size was changed")
    p.press("Text Scale −") if p.now.find("Text Scale −") else p.press("Text Scale -")
    p.show("100%", 3)
    p.press("=Dependencies")
    p.see("Claude Code", 10)
    p.settle(0.5, 6)
    mid = (p.now.size[0] / 2, p.now.size[1] * 0.6)
    p.scroll(mid, 300)
    p.settle(0.4, 5)
    was = page_down(p.now)
    expect(was, "the list didn't scroll")
    p.rest(4)                                   # (it's read again meanwhile)
    expect(page_down(p.now) == was, f"the list went from {was} to {page_down(p.now)} by itself")


@check("6-286", ways=(DARK,), own=True, s=80, web=True)
def width_at_first(p):
    "With nothing set, what's said takes the window's width; turned off it's a column in the middle, and stays one after a restart"
    p.go_to("Fix the slow clock")
    p.settle(0.4, 5)
    def lines():
        at = p.pane
        got = [l.rect for l in p.now.lines if l.seen.h > 4 and at.holds(l.rect.x + 1, l.rect.cy) and len(l.text) > 12]
        return min(r.x for r in got) - at.x
    p.shot("width-at-first.png")
    p.until(lambda f: any(p.pane.holds(l.rect.x + 1, l.rect.cy) and len(l.text) > 12 for l in f.lines), "what's said", 6)
    wide = lines()
    p.press(p.any("open-menu", "=Menu"))
    p.press("Full-width text")
    p.key("esc")
    p.settle(0.4, 5)
    column = lines()
    p.shot("width-column.png")
    expect(column > wide + 20, f"what's said starts {wide:.0f} in, and {column:.0f} with it off")
    p.again()
    p.go_to("Fix the slow clock")
    p.settle(0.5, 6)
    expect(abs(lines() - column) < 4, f"after a restart it starts {lines():.0f} in, not {column:.0f}")


@check("6-310", "P556-1", own=True, ways=(DARK,), s=80)
def crash_told(p):
    "A run of the app that ends by a fault is told of by the next one: Telemetry's Errors has it with where it was, once"
    import os, signal
    p.see("New session")
    p.rest(1.5)
    os.kill(p.p.pid, signal.SIGTRAP)
    p.p.wait(10)
    p.again()
    p.see("New session", 10)
    h = p.rig.host()
    ours = lambda: [e for e in h.ask("telemetry_read", what=["errors"], **{"from": time.time() - 900}).get("errors") or [] if e["kind"] == "crash" and e["app"] == "baude"]
    p.until(lambda f: time.sleep(0.5) or ours(), "the crash with the host", 20)
    e = ours()[0]
    expect("SIGTRAP" in e["message"] and e["stack"] and e["count"] == 1, f"it says {e}")
    p.again()
    p.see("New session", 10)
    p.rest(4)
    expect([x["count"] for x in ours()] == [1], f"told again: {ours()}")
    general(p)
    p.press("=Telemetry")
    p.see("Tokens by Day", 8)
    where = (p.see("Tokens by Day").rect.x + 40, p.now.size[1] * 0.6)
    for _ in range(60):
        if p.now.find("SIGTRAP"): break
        p.scroll(where, 200)
        p.rest(0.2)
    p.see("SIGTRAP", 2)
    p.shot("telemetry-crash.png")
    h.close()


@check("AM", own=True, ways=(DARK,), s=80)
def opens_after_two_falls(p):
    "What was open is there after one run that fell, and left closed after two in a row, so a chat that ends the app can't keep it from opening"
    p.more["BAUDE_KEEP_SAID"] = "1"
    p.again()
    p.mine()
    words = p.fresh("a chat that falls")
    p.say(words)
    p.show(words, 8, inside=p.pane)
    p.done()
    p.rest(2)
    said = p.rig.root / "apps" / p.name / "app/said.txt"
    def fall():
        p.quit()
        with open(said, "a") as f: f.write("blood trap: utf8_boundary in client:client.signal.literal at client/signal/finder.blood:15\n")
        p.start()
    fall()
    p.show(words, 15, inside=p.pane)
    p.rest(2)
    fall()
    p.see("New session", 12)
    p.rest(3)
    expect(words not in p.now.words(p.pane), "the chat is open again after two falls")


@check("P556-1", own=True, ways=(DARK,), s=80)
def trap_told(p):
    "A run that a trap of Blood's ended is told of by the next one, with where it was and what was on screen; one that was only quit isn't"
    h = p.rig.host()
    ours = lambda: [e for e in h.ask("telemetry_read", what=["errors"], **{"from": time.time() - 900}).get("errors") or [] if e["kind"] == "crash" and e["app"] == "baude"]
    p.more["BAUDE_KEEP_SAID"] = "1"
    p.again()
    p.see("New session", 10)
    p.press(p.any("open-menu", "=Menu"))
    p.press("=Changelog")
    p.rest(1.5)
    said = p.rig.root / "apps" / p.name / "app/said.txt"
    p.again()
    p.see("New session", 10)
    p.rest(4)
    expect(not ours(), f"it was quit, and tells {ours()}")
    p.press(p.any("open-menu", "=Menu"))
    p.press("=Changelog")
    p.rest(1.5)
    p.quit()
    # (nothing makes one here: what a trap says goes where the app's stderr went)
    expect(said.exists() and "screen Changelog.dialog" in said.read_text(), "what's on screen isn't kept")
    with open(said, "a") as f: f.write("blood trap: bounds_check in views.git.draw at views/git/git.blood:41: index 5 out of bounds for len 1\n")
    p.start()
    p.see("New session", 10)
    p.until(lambda f: time.sleep(0.5) or ours(), "the trap with the host", 20)
    [e] = ours()
    expect(e["type"] == "trap" and e["line"] == 41 and e["screen"] == "Changelog.dialog" and abs(e["last"] - time.time()) < 60, f"it says {e}")
    h.close()


@check("3-107", "3-108", own=True, ways=(DARK,), s=100, web=True)
def missing_then_there(p):
    "A program that isn't there is said as such with what installs it, and no error of the system's; put there meanwhile it's seen as Settings is opened again"
    # (a host looks where installers put programs too, and finds the machine's own there)
    if any(pathlib.Path(d, "codex").exists() for d in ("/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/snap/bin")): raise NotBuilt("a machine with no Codex of its own")
    there, away = p.rig.root / "bin/codex", p.rig.root / "bin/codex.away"
    there.rename(away)
    p.again()
    pages = {}
    def open_(name):
        p.press(p.see(f"={name}", 5, kind="control"))
        p.see("Antigravity CLI" if name == "Subscriptions" else "Claude Code", 12, kind="text")
        p.settle(0.5, 6)
        pages[name] = p.now.all
    def beside(name):
        r = p.see("=" + name, 8, kind="text").rect
        return " ".join(l.text for l in p.now.lines if abs(l.rect.cy - r.cy) < 14 and l.rect.x > r.right)
    general(p)
    open_("Subscriptions")
    expect("npm" in beside("Codex CLI") or "brew" in beside("Codex CLI"), f"beside Codex CLI: {beside('Codex CLI')!r}")
    p.shot("codex-missing.png")
    open_("Dependencies")
    expect("Installed" not in beside("Codex CLI") and beside("Codex CLI"), f"beside Codex CLI: {beside('Codex CLI')!r}")
    for name, said in pages.items(): expect(not re.search(r"Errno|No such file|os error|ENOENT", said), f"{name} has the system's error: {said[-600:]}")
    p.key("esc")
    p.gone("=Dependencies", 4)
    away.rename(there)
    p.rest(1)
    general(p)
    p.press(p.see("=Subscriptions", 5, kind="control"))
    p.until(lambda f: f.find("Antigravity CLI", kind="text") and not f.find("=Codex CLI", kind="text"), "Codex no longer missing", 3)
    p.press(p.see("=Dependencies", 5, kind="control"))
    p.until(lambda f: (r := f.find("=Codex CLI", kind="text")) and any(l.text == "Installed" and 0 < l.rect.x - r.rect.right and abs(l.rect.cy - r.rect.cy) < 16 for l in f.lines), "it's Installed", 3)


@check("1-77", own=True, ways=(DARK,), s=100, web=True)
def meta_model_picked(p):
    "The model picked for Meta in Settings is what answers it, and its send button names it"
    general(p)
    p.press("Model: Haiku")
    p.until(lambda f: f.field, "its search with the keys", 3)
    p.type("sonnet"); p.settle(0.2, 4)
    p.key("enter")
    p.see("Model: Sonnet", 4)
    p.key("esc")
    p.gone("Model: Sonnet", 4)
    p.key("ctrl+m")
    p.until(lambda f: f.field and "Meta" in f.field.name, "Meta's box", 6)
    words = p.fresh("which are you")
    p.type(words)
    p.settle(0.3, 4)
    box = p.now.field.rect
    p.hover((box.right - 18, box.bottom - 18))
    p.until(lambda f: re.search(r"Sonnet", " ".join(l.text for l in f.lines if l.rect.y < box.y + 4 and l.rect.bottom > box.y - 70)), "the model in Send's tip", 4)
    p.shot("meta-send-tip.png")
    p.key("cmd+enter")
    p.until(lambda f: not p.is_working(f) and p.bubble(words, f), "its answer", 25)
    chats = p.rig.host().chats().values()
    mine = [c for c in chats if c.get("meta") or "sonnet" in str(c.get("model"))]
    expect(any("sonnet" in str(c.get("model")) for c in mine), f"no chat of Meta's runs on it: {[(c.get('title'), c.get('model')) for c in chats][:8]}")


@check("3-118", ways=(DARK, LIGHT), s=60, web=True)
def round_on_its_dialog(p):
    "A Bot's picture in Bot Settings is a disc: outside its circle is the dialog's own colour"
    from checks.left import in_list
    r = p.need("=Willow", kind="text").rect
    p.press((r.cx, r.cy), button=1)
    p.press(p.see("Bot Settings", 3, kind="text"))
    p.until(lambda f: f.field and f.field.value == "Willow", "its name in the box", 4)
    p.settle(0.4, 5)
    p.shot(f"bot-settings-{'light' if p.light else 'dark'}.png")
    box = p.now.field.rect
    near = [Rect(*x[:4]) for k in ("pic", "fill") for x in p.now.raw[k] if 36 < x[2] < 160 and abs(x[2] - x[3]) < 1 and abs(x[0] + x[2] / 2 - p.now.size[0] / 2) < 260 and abs(x[1] - box.y) < 260]
    expect(near, "its picture isn't in the dialog")
    d, get = max(near, key=lambda r: r.w), p.pixels()
    ground = get(d.x - 6, d.cy)
    for x, y in ((d.x + 2, d.y + 2), (d.right - 3, d.y + 2), (d.x + 2, d.bottom - 3)):
        expect(sum(abs(a - b) for a, b in zip(get(x, y), ground)) < 8, f"at {x:.0f},{y:.0f} it's {get(x, y)}, the dialog's {ground}; the picture's {d}")
    expect(sum(abs(a - b) for a, b in zip(get(d.cx, d.y + 4), ground)) > 30, "the disc isn't there")


@check("7-91", own=True, ways=(DARK,), s=420)
def level_while_streaming(p):
    "Five minutes of a reply streaming add to what the app holds no more than what it says could take, not something for each time it's told"
    from speed import footprint
    p.go_to("Fix the slow clock")
    p.say("SLOW 4000")
    p.rest(60)
    expect(p.is_working(p.now), "it isn't streaming")
    sizes = [footprint(p)]
    for _ in range(4):
        p.rest(60)
        sizes.append(footprint(p))
    expect(p.is_working(p.now), "it ended early")
    print(f"        {[round(x, 1) for x in sizes]} MB")
    expect(sizes[-1] - sizes[0] < 12, f"it went from {sizes[0]:.0f} to {sizes[-1]:.0f} MB in four minutes: {sizes}")


@check("P802-1", own=True, web=True, ways=(DARK,), s=70)
def family_card_searched(p):
    "Under a theme with a card for a family and another for a chat alone, one of a family that a search finds is still on the family's card"
    package(p, "Sheets", {"cards": {"bot": "greeting", "group": "postcard", "leaf": ["kraft"]}, "surfaces": {}})
    p.see("=New session", 10)
    put_on(p, "Default", "Sheets")
    p.see("Juniper", 12, kind="text", inside=p.side)

    def ground(title):
        """What its row's on, brought into sight."""
        for _ in range(40):
            t = p.now.find("=" + title, kind="text", inside=p.side)
            if t and t.rect.bottom < p.now.size[1] - 20: break
            p.scroll((p.edge / 2, p.now.size[1] * 0.8), 260)
            p.settle(0.4, 5)
        t = p.see("=" + title, 4, kind="text", inside=p.side).rect
        return (p.now.fill(t.x + 1, t.cy) or "")[:6]
    family, alone = ground("Count the shelves"), None
    p.scroll((p.edge / 2, p.now.size[1] * 0.8), -20000)
    p.settle(0.4, 5)
    alone = ground("Repaint the hands")
    expect(family and alone and family != alone, f"a family's card is {family!r}, a chat's alone {alone!r}")
    p.scroll((p.edge / 2, p.now.size[1] * 0.8), -20000)
    p.settle(0.4, 5)
    p.press("Search sessions", role="field")
    p.type("books on it")
    p.until(lambda f: f.find("=Count the books on it", kind="text", inside=p.side) and not f.find("Juniper", kind="text", inside=p.side) and not f.find("Repaint the hands", kind="text", inside=p.side), "it found, and nothing of others'", 8)
    p.settle(0.5, 5)
    p.shot(f"family-found-{p.name}.png")
    expect(ground("Count the books on it") == family, f"found it's on {ground('Count the books on it')}, its family's card is {family}")


@check("P913-1", own=True, web=True, ways=(DARK, LIGHT), s=70)
def bots_own_cards(p):
    "Under a paper theme each Bot's card in the sidebar has the paper, the trim and the ornament its id picks, and the same ones after a restart"
    import reference, zlib
    package(p, "Sheets", {"cards": {"bot": "greeting", "group": "postcard", "leaf": ["kraft"]}, "surfaces": {}})
    p.see("=New session", 10)
    put_on(p, "Default", "Sheets")
    papers, trims = ("8e1520", "1e4634", "f6eedb", "c4a074"), ("rule", "ribbon", "stamp")
    hung = ("bauble", "holly", "star", "none")
    bows, hangs = {(38, 26): "ribbon", (34, 34): "stamp"}, {(18, 32): "bauble", (24, 20): "holly", (20, 20): "star"}
    bots = {t: p.rig.ids[k] for k, t in reference.titles(p.rig).items() if t in ("Juniper", "Willow", "Sorrel", "Bracken")}   # (with a card of their own)
    expect(len(bots) > 2, f"too few Bots to tell: {bots}")

    def has(f, b):
        t = f.find(b, kind="text", inside=p.side)
        if not t:
            return None
        t = t.rect
        near = [(round(c[2]), round(c[3])) for c in f.raw["pic"] if p.side.holds(c[0], t.y) and c[0] > t.x + 40 and t.y - 45 < c[1] < t.y + 12]
        return (f.fill(t.x + 1, t.cy) or "")[:6], next((bows[s] for s in near if s in bows), "rule"), next((hangs[s] for s in near if s in hangs), "none")

    def told():
        out = {}
        p.see("Juniper", 12, kind="text", inside=p.side)       # (the list's there)
        for b, key in bots.items():
            n = zlib.crc32(key.encode()) % 48
            due = papers[n % 4], trims[n // 4 % 3], hung[n // 12]
            for turn in range(3):                              # (rows move as the other hosts' chats come)
                p.scroll((p.edge / 2, p.now.size[1] * 0.8), -20000)
                p.settle(0.4, 5)
                for _ in range(8):
                    t = p.now.find(b, kind="text", inside=p.side)
                    if t and t.rect.bottom < p.now.size[1] - 20:
                        break
                    p.scroll((p.edge / 2, p.now.size[1] * 0.8), 150)
                    p.settle(0.4, 5)
                try:                                           # (its pictures are drawn a moment after the paper)
                    p.until(lambda f: has(f, b) == due, "its card", 3)
                    break
                except Wrong:
                    expect(turn < 2, f"{b} has {has(p.now, b)}, its id picks {due}")
            out[b] = due
        return out
    first = told()
    p.shot(f"bots-own-cards-{p.name}.png")
    expect(len(set(first.values())) > 1, "every Bot's is alike")
    p.again()
    p.see("=New session", 10)
    told()


@check("P744-1", own=True, web=True, ways=(DARK, LIGHT), s=50)
def inbox_tabs_dressed(p):
    "A theme's sheet dresses the row of the Inbox's tabs by its own name, .inbox-tabs, and nothing under it"
    package(p, "Tabbed", {"surfaces": {}}, css="window.background box.inbox-page box.inbox-tabs { background-color: #224466; }\n")
    p.see("=New session", 10)
    inbox(p)
    at = lambda f, y: (f.fill(f.size[0] - 30, y) or "")[:6]
    expect(at(p.now, 20) != "224466", "it's that colour without the theme")
    put_on(p, "Default", "Tabbed")
    inbox(p)
    p.until(lambda f: any(at(f, y) == "224466" for y in range(4, 80, 4)), "the tabs' row in the theme's colour", 5)
    p.shot(f"inbox-tabs-{p.name}.png")
    expect(at(p.now, p.now.size[1] * 0.6) != "224466", "all the page is that colour")


@check("6-292", ways=(DARK,), s=100, web=True)
def rows_answer(p):
    "On General a press anywhere on a switch's row turns it, once, and what's picked opens its list; a value cut short is whole in its tip; the filter of hosts has a search"
    general(p)
    for name in ("Wrap long lines", "Full-width text"):
        on = lambda f=None: next((c.on for c in (f or p.now).controls if name in (c.name, c.value) and 40 < c.rect.w < 60), None)
        r = p.see("=" + name, 4, kind="text").rect
        was = on()
        for _ in range(2):
            p.press((r.cx, r.cy))
            p.until(lambda f: on(f) != was, f"{name} turned by its row", 3)
            p.settle(0.4, 4)
            expect(on() != was, f"{name} turned twice")
            was = on()
    p.press(p.see("Theme: Default", kind="control"))
    p.until(lambda f: len([l for l in f.lines if l.text == "Default"]) > 1, "the list of themes", 4)
    p.key("esc")
    p.settle(0.3, 4)
    p.press("=Dependencies")
    p.see("Claude Code", 10)
    p.settle(0.4, 5)
    p.press(p.any("Hosts: Workshop", "Hosts: local"))
    p.see("Search hosts", 4)
    p.key("esc")
    p.settle(0.3, 4)
    cut = p.until(lambda f: next((l for l in f.lines if l.text.startswith("curl") and l.text.endswith("…")), None), "a command that's cut", 5)
    p.hover(cut.rect)
    whole = p.until(lambda f: next((l for l in f.lines if l.text.startswith(cut.text[:-1]) and not l.text.endswith("…")), None), "the whole of it in its tip", 3)
    p.shot("deps-tip.png")



@check("6-287", own=True, ways=(DARK,), s=90)
def accent_in_each_window(p):
    "The accent picked in one window's Settings is in the other at once, and System brings the theme's own back to both"
    def warm(f):
        """How much in sight is of an orange."""
        orange = lambda c: isinstance(c, str) and re.fullmatch(r"[0-9a-f]{6,8}", c) and int(c[:2], 16) > int(c[4:6], 16) + 80 and int(c[:2], 16) > int(c[2:4], 16) + 60
        return sum(1 for t in f.texts if orange(t.ink)) + sum(1 for x in f.raw["fill"] if orange(x[8]))
    p.go_to("Files by their names")
    p.key("cmd+n")
    p.rest(1)
    p.window(1)
    p.go_to("Files by their names")
    p.settle(0.4, 5)
    cold = warm(p.now)
    p.window(0)
    for name in ("Orange", "System"):
        general(p)
        p.press(p.any("Accent Colour: System", "Accent Colour: Orange"))
        p.press(p.see("=" + name, 3, last=True))
        p.see("Accent Colour: " + name, 3)
        p.key("esc")
        p.settle(0.4, 5)
        p.shot(f"accent-first-{name}.png")
        p.window(1)
        p.until(lambda f: (warm(f) > cold) == (name == "Orange"), f"the second window in {name}", 4)
        p.shot(f"accent-second-{name}.png")
        p.window(0)
