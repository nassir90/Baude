"""Docker (☰ → Docker) on the rig's made-up one (fake_docker.py): each check has containers of its own to change."""
from checks import *


def must(ok, what):
    if not ok:
        raise Wrong(what)


def open_it(p, page=""):
    on_host(p, "Workshop")
    p.press(p.any(*("=Menu", "open-menu")))
    p.rest(0.3)
    p.press(p.any("=Docker"))
    if p.until(lambda f: f.has("isn't in this version yet") and 1 or re.search(r"\d+ running containers", f.all) and 2, "the running containers", 15) == 1:
        raise NotBuilt("Docker")
    if page:
        to_page(p, page)


def on_host(p, host):
    """New session's host (what the pages open on), picked where the left pane's list has it."""
    if not p.now.has("New session"):
        p.press(p.any("sidebar-show", "=Sidebar"))
        p.rest(0.4)
    names = ("Workshop", "local") if host == "Workshop" else (host,)            # (the app's own host is "local" there; a page has none)
    now = lambda f: next((w for w in f.texts if w.text in ("Workshop", "Attic", "local") and w.rect.y < 90), None)
    w = p.until(now, "the host beside New session", 15)
    if w.text not in names:
        # (a host that isn't connected yet isn't in the list)
        for _ in range(8):
            p.press(w.rect)
            p.rest(0.3)
            to = next((h for h in (p.now.find("=" + n, last=True) for n in names) if h), None)
            if to: break
            p.key("esc")
            p.rest(1.5)
        expect(to, f"{host} isn't in the list")
        p.press(to)
        p.until(lambda f: now(f) and now(f).text in names, "the host picked")


def to_page(p, name):
    if not p.now.has("Networks"):           # (no room for the sidebar: a list of the pages)
        p.press(next(w.rect for w in p.now.texts if w.text in ("Running", "All", "Images") and w.rect.y < 100))
        p.rest(0.3)
    p.press(p.now.find("=" + name, last=True))
    p.rest(0.4)


def head(f, *titles):
    """A column's title, over the table."""
    cut = lambda t: t in titles or len(t) > 2 and t.endswith("…") and any(x.startswith(t[:-1]) for x in titles)
    return next(w for w in f.texts if cut(w.text) and 46 < w.rect.y < 110 and w.rect.x < f.size[0] - 60)


def names(f):
    """The table's first column, top first."""
    at = next((w.rect for w in f.texts if w.text in ("Name", "Repository") and 46 < w.rect.y < 110), None)
    return [w.text for w in sorted((w for w in f.texts if at and abs(w.rect.x - at.x) < 3 and w.rect.y > at.y + 12 and w.rect.h > 10 and "containers" not in w.text), key=lambda w: w.rect.y)]


def on_row(p, name, nth):
    """One of the buttons at the end of a row: 0 its log, 1 its shell, 2 what's done to it."""
    def there(f):
        y = next((w.rect for w in f.texts if w.text == name and w.rect.y > 80), None)
        return y and sorted((c for c in f.controls if c.rect.w in (24, 36) and c.rect.h == c.rect.w and abs(c.rect.cy - y.cy) < 12), key=lambda c: c.rect.x)
    return p.until(there, f"{name}'s row", 6)[nth]


@check("3-90", "3-91", web=True)
def docker_table(p):
    "☰ → Docker lists the running containers; its pages, a column's order and the box each show what they say, nothing beneath it has a tip, and Escape closes it"
    open_it(p)
    p.move("=Containers", steps=4)          # (New session is under it)
    p.rest(1)
    must(not p.now.has("Ctrl+N"), "the tip of what's beneath it")
    must(names(p.now) == sorted(names(p.now)), "not by name")
    p.press(head(p.now, "Name").rect)
    p.until(lambda f: names(f) == sorted(names(f), reverse=True), "the names the other way")
    # (at 800 points the last columns have no room)
    if p.now.size[0] > 1000:
        p.press(head(p.now, "Age").rect)
        p.until(lambda f: names(f)[:1] == ["chatter"], "the newest first")
    to_page(p, "All")
    p.until(lambda f: re.search(r"\b(49|50) containers", f.words()), "all of them", 8)       # (docker_acts removes one)
    r = head(p.now, "Name").rect
    p.scroll((r.x + 40, r.y + 200), 1500)
    p.rest(0.5)
    p.until(lambda f: len(names(f)) > 8, "rows after scrolling")
    p.press("=Filter")
    p.type("lighthouse")
    p.until(lambda f: f.has("1 containers of") and "old-lighthouse" in names(f), "what's typed in the box")
    p.key("esc")
    p.until(lambda f: not f.has("containers of"), "Docker closed")


@check("2-72", web=True)
def docker_filter(p):
    "a column's funnel lists its values with their counts, one picked shows only its rows, and it's kept"
    open_it(p, "All")
    p.until(lambda f: re.search(r"\b(49|50) containers", f.words()), "all of them", 8)       # (docker_acts removes one)
    at = head(p.now, "Status").rect
    p.move(at)
    p.rest(0.3)
    p.press(min((c for c in p.now.controls if c.rect.w == 18 and abs(c.rect.y - at.y) < 12 and c.rect.x > at.x), key=lambda c: c.rect.x))
    p.show("Exited (", 3)
    p.press(p.until(lambda f: next((w for w in f.texts if re.fullmatch(r"Running \([56]\)", w.text)), None), "how many are running", 3))
    p.until(lambda f: re.search(r"\b[56] containers of", f.words()), "only those running")
    to_page(p, "Images")
    p.until(lambda f: f.has("10 images"), "the images", 8)
    to_page(p, "All")
    p.until(lambda f: re.search(r"\b[56] containers of", f.words()), "the filter kept", 8)


@check("2-72", web=True, ways=BOTH)
def docker_details(p):
    "a row pressed shows what Docker says of it beside the table, as JSON or YAML; Escape puts it away, then Docker"
    open_it(p)
    p.press("=harbour-api")
    p.show('"RestartCount"', 6)
    p.press("=YAML")
    p.until(lambda f: f.has("RestartCount: 0") or f.has("RestartCount") and not f.has('"RestartCount"'), "YAML", 6)
    p.press("=JSON")
    p.show('"RestartCount"', 6)
    p.key("esc")
    p.lack("RestartCount")
    p.show("7 running containers")
    p.key("esc")
    p.lack("7 running containers")


@check("2-73", web=True, ways=BOTH)
def docker_logs(p):
    "a container's log is followed in the dock: at its newest line till it's scrolled up, found in, wrapped; and it says when it's lost"
    open_it(p)
    p.press(on_row(p, "chatter", 0))
    p.show("following", 6)
    line = lambda f: max((int(m.group(1)) for w in f.texts if (m := re.search(r"chatter: \w+ (\d+) came", w.text))), default=0)
    p.until(lambda f: line(f) > 8100, "its newest lines", 8)
    was = line(p.now)
    p.until(lambda f: line(f) > was + 100, "more as they come", 6)
    log = next(w for w in p.now.texts if " came in" in w.text).rect
    p.scroll((log.x + 60, log.y + 60), -1200)
    p.rest(0.6)
    was = line(p.now)
    p.rest(1.2)
    must(line(p.now) <= was + 2, "it went on though it was scrolled up")
    p.key("esc")
    p.lack("following")
    p.press(on_row(p, "harbour-web", 0))
    p.show("GET /tides/today 200", 6)
    p.show("harbour-web · harbour")


@check("2-73", web=True, ways=(DARK,))
def logs_apart(p):
    "Two logs and a shell in the dock each keep their place: gone back to, one that was followed still is, and one scrolled up is where it was left"
    open_it(p)
    line = lambda f: max((int(m.group(1)) for w in f.texts if (m := re.search(r"chatter: \w+ (\d+) came", w.text))), default=0)
    def back(): p.press(on_row(p, "chatter", 0))
    def goes_on(after):
        was = p.until(line, f"its lines after {after}", 6)
        p.until(lambda f: line(f) > was + 100, f"more as they come after {after}", 6)
    back()
    goes_on("it's opened")
    p.press(on_row(p, "harbour-web", 0))
    p.show("GET /tides/today 200", 6)
    back()
    goes_on("another log")
    p.press(on_row(p, "harbour-db", 1))
    p.show("a made-up shell in harbour-db", 8)
    back()
    goes_on("a shell")
    log = next(w for w in p.now.texts if " came in" in w.text).rect
    p.scroll((log.x + 60, log.y + 60), -1200)
    p.rest(0.6)
    was = line(p.now)
    p.press(on_row(p, "harbour-web", 0))
    p.show("GET /tides/today 200", 6)
    back()
    p.until(line, "its lines where it was left", 6)
    p.rest(0.6)
    must(abs(line(p.now) - was) <= 2, f"left at {was}, it's at {line(p.now)}")


@check("2-73", web=True)
def docker_shell(p):
    "a shell in a running container is typed in at once, in a tab beside its log; its × ends it"
    open_it(p)
    p.press(on_row(p, "harbour-db", 1))
    p.show("a made-up shell in harbour-db", 8)
    p.type("echo $((6*7))x")
    p.key("enter")
    p.show("42x", 5)
    p.press(on_row(p, "harbour-db", 0))
    p.show("following", 6)
    p.press(p.now.find("=harbour-db · harbour"))
    p.show("42x", 4)
    p.type("exit 3")
    p.key("enter")
    p.until(lambda f: any("docker exited with 3" in l.text or l.text.startswith("docker exited") and l.text.endswith("…") for l in f.lines), "docker exited with 3", 5)


@check("2-72", web=True, ways=BOTH)
def docker_acts(p):
    "⋮ starts and stops a container, saying so, and removes one once it's asked"
    open_it(p, "All")
    p.press("=Filter")
    p.type("dry-dock")
    p.show("1 containers of", 6)
    p.press(on_row(p, "dry-dock", -1))
    p.press("=Start")
    p.show("Starting dry-dock…", 3)
    p.until(lambda f: any(re.match("Running|Runni.*…", w.text) and w.rect.x > 300 for w in f.texts), "it running", 8)
    p.rest(0.3)
    p.press(on_row(p, "dry-dock", -1))
    p.press("=Remove")
    p.show("Remove container dry-dock?", 4)
    p.show("On harbour.")
    head = next(l for l in p.now.lines if "Remove container dry-dock?" in l.text)
    p.press((head.rect.cx, head.rect.cy), times=3)
    p.rest(0.2)
    p.key("cmd+c")
    expect(tidy(p.copied()) == "Remove container dry-dock?", f"three presses on the question copied {p.copied()!r}")
    p.press("=Cancel")
    p.lack("Remove container dry-dock?")
    p.press(on_row(p, "dry-dock", -1))
    p.press("=Remove")
    p.show("Remove container dry-dock?", 4)
    p.press(p.now.find("=Remove", last=True))
    p.until(lambda f: f.has("0 containers of"), "it gone", 10)


@check("2-72", web=True)
def docker_away(p):
    "a context whose Docker isn't running says so, with what starts it to copy; Try Again asks again; a host without Docker says how it's installed"
    open_it(p)
    p.press(next(w.rect for w in p.now.texts if w.text == "harbour" and w.rect.y < 46))
    p.show("away", 3)
    p.press("=away")
    p.show("Docker isn't running", 8)
    p.show("away: Docker isn't running")
    p.show("Try Again")
    p.press("=Try Again")
    p.rest(1)
    p.show("Docker isn't running", 6)


@check("3-91")
def docker_status(p):
    "Status names the state and health or exit code. Age is separate."
    p.resize(1520, 900)
    open_it(p)
    def row(name, state):
        y = p.until(lambda f: next((w.rect.cy for w in f.texts if w.text == name and w.rect.y > 75), None), name + " in table", 8)
        cells = [w.text for w in p.now.texts if abs(w.rect.cy - y) < 10]
        must(state in cells and not any("Up " in s or " ago" in s and "Exited" in s for s in cells), str(cells))
        age = head(p.now, "Age").rect
        must(any(abs(w.rect.cy - y) < 10 and abs(w.rect.x - age.x) < 6 for w in p.now.texts), "missing age")
    row("harbour-web", "Running (healthy)")
    to_page(p, "All")
    p.press("=Filter")
    p.type("tide-tables")
    row("tide-tables", "Exited (1)")
