"""The resource pages at phone width, with actual touch events on the rig's fakes."""
from checks import *
from checks.phone import Finger, finger, pick_menu
from checks.docker import names, on_row
from checks.databases import card


def page(p, name):
    h = Finger(p)
    h.list()
    pick_menu(p, h, name)
    return h


def pods(p):
    h = page(p, "Kubernetes")
    h.tap(p.until(lambda f: next((w for w in f.texts if w.text == "Home" and 50 < w.rect.y < 110), None), "Home", 15))
    h.tap("=Pods", kind="text")
    p.show("255 pods", 15)
    h.tap("=Filter")
    p.type("web")
    p.show("3 pods of", 10)
    p.settle(0.3, 5)
    return h, [n for n in names(p.now) if n.startswith("web-")]


@finger("2-72", "6-280", s=90)
def pod_tabs_touch(p):
    "Pod logs can be switched with a swipe, their container changed and search opened and closed"
    h, rows = pods(p)
    for name in rows:
        h.tap(on_row(p, name, 0).rect)
        p.rest(0.6)
    p.show("Previous", 8)
    def tab(f, name):
        return next((c.rect for c in f.controls if name.rstrip("…") in (c.value or "") and c.rect.y > 320 and c.rect.h < 55), None)
    last = p.until(lambda f: tab(f, rows[-1]), "newest tab", 5)
    p.shot(f"touch-tabs-{p.light}.png")
    h.stroke(36, last.cy, 290, 0)
    h.tap(p.until(lambda f: tab(f, rows[0]), "first tab after swiping", 5))
    p.rest(0.5)
    h.tap(next(w for w in p.now.texts if w.text == "web" and w.rect.y > 320))
    h.tap(p.see("=proxy", last=True))
    p.until(lambda f: any(w.text == "proxy" and w.rect.y > 320 for w in f.texts), "proxy selected", 8)
    h.tap("=Previous")
    p.until(lambda f: f.has("its previous run") or f.has("kubectl:"), "previous log", 10)
    def search(f):
        return max((c for c in f.controls if c.rect.y > 320 and "Find" in (c.value + c.name) and c.rect.right <= 390), key=lambda c: c.rect.x, default=None)
    h.tap(p.until(search, "log search", 5))
    p.show("Find", 5)
    p.shot(f"touch-find-{p.light}.png")
    h.tap(p.until(search, "search can be closed by the same button", 4))
    p.until(lambda f: not f.has("Find"), "search closed", 4)


@finger("3-90", s=90)
def docker_touch(p):
    "Open a container, inspect and dismiss it, follow its log and return to the list"
    h = page(p, "Docker")
    p.show("running containers", 15)
    p.shot(f"touch-docker-{p.light}.png")
    for i in range(3):
        at = on_row(p, "harbour-web", i).rect
        expect(min(at.w, at.h) >= 36, f"small action on the row: {at}")
    p.see("=Running (healthy)", 5)
    h.tap("=harbour-web", kind="text")
    p.show("RestartCount", 10)
    p.shot(f"touch-inspect-{p.light}.png")
    h.back()
    p.until(lambda f: "chatter" in names(f), "the table again", 5)
    h.tap(on_row(p, "harbour-web", 0).rect)
    p.show("GET /tides/today", 12)
    p.resize(844, 390)
    p.rest(0.6)
    p.shot(f"touch-log-{p.light}.png")
    h.back()
    p.until(lambda f: not f.has("GET /tides/today") and "chatter" in names(f), "log closed", 6)


@finger("6-282", "3-96", s=90)
def tables_touch(p):
    "Choose a server and database, show rows and swipe to columns off screen"
    h = page(p, "Databases")
    p.show("0 tables", 15)
    def choose(prefix, name):
        h.tap(p.until(lambda f: next((w for w in f.texts if w.text.startswith(prefix) and 45 < w.rect.y < 90), None), prefix, 8))
        p.rest(0.6)
        row = p.until(lambda f: next((w.rect for w in f.texts if w.text.startswith(name) and w.rect.y > 90), None), name + " menu row", 6)
        h.tap(row)
    choose("graph", "harbour-db")
    p.show("cargo", 10)
    choose("cargo", "harbour")
    p.show("8 tables", 12)
    p.settle(0.4, 5)
    p.shot(f"touch-tables-{p.light}.png")
    h.tap(card(p.now, "captains"))
    h.tap("=Rows")
    p.show("public.captains: first", 12)
    p.shot(f"touch-data-{p.light}.png")
    p.see("=tide-0", 5)
    h.stroke(320, 690, -270, 0)
    p.show("•••", 6)
    p.lack("tide-0", 5)
    h.back()
    p.until(lambda f: not f.has("public.captains") and f.has("8 tables"), "Back leaves the diagram open", 5)
    h.tap("=Search")
    p.type("berth")
    p.show("1 out of 3", 6)
    h.back()
    p.show("8 tables", 6)


@finger("3-90", own=True, s=100)
def docker_reconnect_touch(p):
    "After a cut while switching Docker pages, the selected page can be read again"
    p.rig.link("near", "slow")
    try:
        h = page(p, "Docker")
        p.show("running containers", 20)
        h.tap(p.see("=Running", kind="text"))
        h.tap("=Images", kind="text")
        p.rig.link("near", "cut")
        p.rest(3)
    finally:
        p.rig.link("near", "ok")
    p.until(lambda f: f.has("Repository") or f.has("Try Again"), "images or a retry", 22)
    if not p.now.has("Repository"):
        h.tap("=Try Again")
    p.show("Repository", 15)


@finger("6-281", s=75)
def pod_cancel_touch(p):
    "The pod menu and the cancellation button stay in reach"
    h, rows = pods(p)
    h.tap(on_row(p, rows[1], 2).rect)
    h.tap("=Delete")
    p.show("In namespace harbour, on harbour.", 6)
    p.show("which may start another in its place", 6)
    p.shot(f"touch-delete-{p.light}.png")
    h.tap("=Cancel")
    p.until(lambda f: not f.has("Delete pod") and rows[1] in names(f), "the same pod", 8)


@finger("6-282", own=True, s=90)
def database_return_touch(p):
    "A link lost while listing servers recovers without closing Databases"
    h = Finger(p)
    h.list()
    p.rig.link("near", "slow")
    try:
        pick_menu(p, h, "Databases")
        p.rig.link("near", "cut")
        p.rest(4)
        p.shot(f"touch-away-{p.light}.png")
    finally:
        p.rig.link("near", "ok")
    p.show("_system", 25)


@finger("2-73", s=75)
def docker_shell_touch(p):
    "Open the shell from a container, type into it and close it with Back"
    h = page(p, "Docker")
    p.show("running containers", 15)
    h.tap(on_row(p, "harbour-db", 1).rect)
    p.show("made-up shell", 12)
    p.type("echo tide$((6*7))\n")
    p.show("tide42", 6)
    p.shot(f"touch-shell-{p.light}.png")
    h.back()
    p.until(lambda f: not f.has("tide42") and "chatter" in names(f), "the container list", 6)


@finger("2-72", s=90)
def pod_shell_back_touch(p):
    "After a turn, Back closes the pod shell and leaves the other tab open"
    h, rows = pods(p)
    h.tap(on_row(p, rows[0], 0).rect)
    p.show("Previous", 10)
    h.tap(on_row(p, rows[1], 1).rect)
    p.show("made-up shell", 12)
    p.type("echo ebb$((40+2))\n")
    p.show("ebb42", 6)
    h.tap("=Esc")
    p.rest(0.4)
    p.show("ebb42", 3)
    p.resize(844, 390)
    p.rest(0.7)
    h.back()
    p.until(lambda f: not f.has("ebb42") and f.has("Previous"), "the pod log again", 8)
