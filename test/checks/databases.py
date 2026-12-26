"""Databases (☰ → Databases) on the rig's made-up servers (fake_db.py): harbour-db has harbour, cargo and postgres, graph-store is ArangoDB's."""
from checks import *
from checks.docker import must, on_host


def open_it(p):
    on_host(p, "Workshop")
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    p.press(p.any("=Databases"))
    p.until(lambda f: f.has("_system"), "the servers", 25)
    # (the graph's server is listed first, and has nothing in its first database)
    pick(p, "graph-store", "harbour-db")
    p.until(lambda f: f.has("crates"), "cargo's tables, the first by name", 25)
    pick(p, "cargo", "harbour")
    p.until(lambda f: f.has("8 tables") and f.has("captains"), "harbour's tables", 25)
    p.rest(0.4)


def pick(p, was, to):
    """A list of the bar, and another picked in it."""
    p.press(next(w.rect for w in p.now.texts if w.text.startswith(was) and w.rect.y < 84 and (w.rect.x > 100 or w.rect.y > 46)))
    p.rest(0.4)
    p.press(next(w.rect for w in reversed(p.now.texts) if w.text.startswith(to) and w.rect.y > 40))


def card(f, name):
    return next((w.rect for w in f.texts if w.text == name and w.rect.y > 46), None)


@check("6-282", "3-96", web=True)
def databases_pick(p):
    "☰ → Databases draws the first database's tables with their columns, types and rows; another schema, database and server are picked in the bar; Escape closes it"
    open_it(p)
    # (where the bar has no room its name is cut, and whole in the list)
    if not p.now.has("harbour-db (Postgres"):
        p.press(next(w.rect for w in p.now.texts if w.text.startswith("harbour-db") and w.rect.y < 46))
        p.show("harbour-db (Postgres", 3)
        p.key("esc")
        p.until(lambda f: not f.has("harbour-db (Postgres"), "the list closed", 3)
    for x in ("ships_in_port", "materialized view", "integer?", "foreign keys", "read-only"):
        p.show(x, 3)
    pick(p, "public", "billing")
    p.until(lambda f: f.has("invoices") and not f.has("captains"), "billing's tables", 5)
    p.press(next(w.rect for w in p.now.texts if w.text == "harbour" and w.rect.y < 84 and w.rect.x > 200))
    p.rest(0.4)
    p.press(p.now.find("=cargo", last=True))
    p.until(lambda f: f.has("crates"), "cargo's tables", 12)
    pick(p, "harbour-db", "graph-store")
    p.until(lambda f: f.has("0 tables"), "the graph's server", 12)
    p.press(next(w.rect for w in p.now.texts if w.text == "_system" and w.rect.y < 84))
    p.rest(0.4)
    p.press(p.now.find("=charts", last=True))
    p.until(lambda f: f.has("_key"), "the graph's collections", 12)
    p.key("esc")
    p.until(lambda f: not f.has("read-only"), "Databases closed")


@check("6-282", web=True, ways=BOTH)
def databases_rows(p):
    "a table pressed is selected and its links lit; Rows, or pressing it twice, shows its first rows, what looks secret hidden"
    open_it(p)
    p.press(card(p.now, "captains"))
    p.rest(0.4)
    p.press("=Rows")
    p.until(lambda f: f.has("public.captains: first"), "captains' rows", 10)
    p.show("•••", 3)
    p.show("NULL", 3)
    p.press(card(p.now, "ships"), times=2)
    p.until(lambda f: f.has("public.ships: first"), "ships' rows", 10)


@check("6-282", web=True)
def databases_find(p):
    "what's typed finds tables and columns, the first shown and counted; Enter goes to the next, Shift+Enter back; Escape clears it, then closes"
    open_it(p)
    p.press("=Search")
    p.type("berth")
    p.show("1 out of 3", 4)
    p.key("enter")
    p.show("2 out of 3", 3)
    p.key("shift+enter")
    p.show("1 out of 3", 3)
    p.key("esc")
    p.until(lambda f: f.has("8 tables"), "all of it again", 3)
    p.key("esc")
    p.until(lambda f: not f.has("read-only"), "Databases closed")


@check("6-282", web=True)
def databases_view(p):
    "the ground dragged moves it, a card dragged moves the card alone; the buttons zoom, and Fit has all of it again"
    open_it(p)
    a, b = card(p.now, "ships"), card(p.now, "captains")
    p.drag(a, (a.cx + 60, a.cy + 40))
    p.rest(0.4)
    c, d = card(p.now, "ships"), card(p.now, "captains")
    must(abs(c.x - a.x - 60) < 4 and abs(c.y - a.y - 40) < 4, f"the card went from {a} to {c}")
    must(abs(d.x - b.x) < 2, "the other card moved too")
    p.press("zoom-in")
    p.rest(0.4)
    must(card(p.now, "captains").h > d.h, "no bigger after Zoom in")
    p.press("zoom-fit-best")
    p.rest(0.4)
    must(all(card(p.now, t) for t in ("ships", "visits", "tides", "lamps")), "not all of it after Fit")


@check("P443-1", web=True, s=90)
def program_missing(p):
    "On a host with neither Docker nor kubectl, Databases, Docker and Kubernetes each say what's missing, how to get it (the command, with Copy, or its page) and Try Again"
    on_host(p, "Attic")
    for page, program in (("Databases", "Docker"), ("Docker", "Docker"), ("Kubernetes", "kubectl")):
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.3)
        p.press(p.any("=" + page))
        said = "Docker isn't installed" if page == program else f"{page} needs {program}"
        p.see(said, 20)
        p.see("=Try Again", 3)
        if p.now.find("=Install Page"):
            had = len(p.opened())
            p.press(p.now.find("=Install Page"))
            p.until(lambda f: len(p.opened()) > had and p.opened()[-1].startswith("https://"), "its page", 4)
        else:
            p.press(p.any("=Copy", "edit-copy"))
            p.see("then Try Again", 3)
            expect(program.lower() in p.copied().lower(), f"it copied {p.copied()!r}")
        p.press(p.any("=Try Again"))
        p.rest(0.6)
        p.see(said, 10)
        p.shot(f"missing-{page.lower()}-{p.name}.png")
        p.key("esc")
        p.until(lambda f: not f.has(said), f"{page} closed", 4)


@check(web=True, own=True, s=90)
def one_slow_database(p):
    "One database server that never answers holds up no other: Databases has the rest within ten seconds"
    hung = p.rig.root / "hung"
    hung.write_text("harbour-db")
    try:
        on_host(p, "Workshop")
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.3)
        p.press(p.any("=Databases"))
        p.until(lambda f: f.has("_system"), "the server that answers", 14)
        pick(p, "_system", "charts")
        p.until(lambda f: f.has("_key"), "its collections", 12)
        p.shot(f"one-slow-database-{p.name}.png")
    finally:
        hung.unlink()
