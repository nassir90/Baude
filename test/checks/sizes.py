"""Every page at Settings' Text Scale and Icon Scale of 130 %: nothing said is wider than its box, reaches out of what it's in or lies over
something else said, and what's drawn has grown. The app says so itself (views/fit.blood)."""
from checks import *
from checks import accounts, databases, docker, feedback, inbox, kube, meta, palette, settings, terminal, work
from checks import left as chats, record as notebooks

LARGE = {"text_scale": 1.3, "icon_scale": 1.3}
OWN = 12.0                              # (what most is written in at 100 %; nothing's that at 130 %)


class Pages:
    """The places a check opens, and what's wrong in each."""

    def __init__(self, p):
        self.p, self.wrong, self.at = p, [], None

    def look(self, name, scrolls=False, drawn=False):
        """scrolls: code and tables that slide in a box of their own are cut at its edges. drawn: a picture whose words are as large as it's zoomed."""
        p = self.p
        try:
            p.settle(0.3, 3)
        except Wrong:
            pass                        # (something on it moves by itself)
        for what, words, ink, box, other in p.misfits():
            if what == "cut" and (scrolls or box.h > 60 and ink.x < box.right and ink.right <= box.right):
                continue                # (half a line at the edge of a list)
            self.wrong.append(f"{name}: {words[:40]!r} " + {"wide": "is wider than its place", "tall": "is taller than its place", "outside": "reaches out of its box", "cut": "is cut", "over": f"lies over {other[:30]!r}"}[what])
        small = [w for w in p.now.texts if abs(w.size - OWN) < 0.05 and w.face not in terminal.FACES] if not drawn else []
        self.wrong += [f"{name}: {w.text[:40]!r} is {w.size:.1f} points, as if nothing were enlarged" for w in small[:3]]
        if self.wrong and not self.at:
            self.at = name
            p.shot(f"sizes-{name.replace(' ', '-')}.png")

    def done(self):
        expect(not self.wrong, f"{len(self.wrong)} things don't fit: " + "; ".join(dict.fromkeys(self.wrong)))


def menu(p, pages, name, *buttons):
    p.press(p.any(*buttons))
    p.rest(0.5)
    pages.look(name, scrolls=True)         # (what's under it may slide)
    p.key("esc")
    p.rest(0.3)




@check(s=60, settings=LARGE)
def large_chats(p):
    """A chat of every tool, one of every language and one of tables, at 130 %."""
    pages = Pages(p)
    for title in ("One of every tool", "The lamp in every language", "Forty columns, three hundred rows"):
        p.go_to(title)
        pages.look(title, scrolls=True)
    pages.done()


@check(s=60, settings=LARGE)
def large_composer(p):
    """The message box, its list of commands, and what a chat asks, at 130 %."""
    pages = Pages(p)
    p.mine()
    p.press(p.box)
    p.type("Some words, `code`, and")
    p.key("shift+enter")
    p.type("- one")
    pages.look("a message being written", scrolls=True)
    p.key("cmd+a")
    p.key("backspace")
    p.say("ASK")
    p.see("Allow", 20)
    pages.look("a permission", scrolls=True)
    p.press("=Deny")
    p.done()
    p.press(p.box)
    p.type("/")
    p.see("/compact", 5)
    pages.look("the list of commands", scrolls=True)
    p.key("esc")
    pages.done()


@check(s=60, settings=LARGE)
def large_menus(p):
    """☰, the header's drop-downs, the left bar's lists and a chat's menu, at 130 %."""
    pages = Pages(p)
    p.go_to("Fix the slow clock")
    menu(p, pages, "the main menu", "open-menu", "=Menu")
    for name, buttons in (("the models", ("Opus", "Model")), ("the efforts", ("High effort", "Thinking effort")), ("the modes", ("=Manual", "Permission mode"))):
        if p.now.find(buttons[0]):      # (a narrow window has them in its ☰)
            menu(p, pages, name, *buttons)
    menu(p, pages, "the groups", "All groups", "Group by")
    menu(p, pages, "the hosts", "All hosts")
    chats.menu(p, "Fix the slow clock")
    p.rest(0.5)
    pages.look("a chat's menu", scrolls=True)
    p.key("esc")
    pages.done()


@check(s=60, settings=LARGE)
def large_dialogs(p):
    """New Group, Rename and the palette, at 130 %."""
    pages = Pages(p)
    p.press(p.any("All groups", "Group by"))
    p.press(p.any("New Group"))
    pages.look("a new group", scrolls=True)
    p.key("esc")
    chats.menu(p, "Fix the slow clock")
    p.press("=Rename")
    pages.look("a new name", scrolls=True)
    p.key("esc")
    p.rest(0.3)
    palette.opened(p)
    p.type("clock")
    p.rest(1)
    pages.look("the palette", scrolls=True)
    pages.done()


@check(own=True, s=90, settings=LARGE)
def large_feedback(p):
    """Send Feedback, at 130 %."""
    pages = Pages(p)
    feedback.opened(p)
    pages.look("Send Feedback", scrolls=True)
    pages.done()


@check(s=90, settings=LARGE)
def large_panel(p):
    """The side panel's pages, at 130 %."""
    pages = Pages(p)
    p.go_to("Juniper")
    at = work.panel(p, "Memory")
    for name in ("Memory", "Tasks", "Subagents", "Processes", "Side questions", "Artifacts", "Browser", "Files", "Git"):
        p.press(p.need(name, inside=Rect(at.x, 0, 2000, 130)))
        p.rest(0.5)
        pages.look(name, scrolls=True)
    pages.done()


@check(s=90, settings=LARGE)
def large_settings(p):
    """Settings' pages, and an account being added, at 130 %."""
    pages = Pages(p)
    settings.general(p)
    tabs = [n for n in ("Subscriptions", "Hosts", "Dependencies", "Telemetry", "Access", "Voice") if p.now.find("=" + n)]
    pages.look("General")
    p.scroll("=Accent Colour", 6000)
    p.rest(0.5)
    pages.look("the end of General")
    for name in tabs:
        p.press(p.any("=" + name))
        p.rest(1.5)
        pages.look(name)
    pages.done()


@check(s=60, settings=LARGE)
def large_account(p):
    """An account being added, at 130 %."""
    pages = Pages(p)
    settings.general(p)                     # (its ☰ is longer than a low window)
    p.press(p.any("=Subscriptions"))
    p.press(p.see("Add Subscription", 5))
    p.see("Add a Subscription", 3)
    pages.look("whose account")
    p.press(p.see("Claude", role="button", last=True))
    p.see("Add Claude account", 3)
    pages.look("a new account")
    pages.done()


@check(s=60, settings=LARGE)
def large_docker(p):
    """Docker's containers and images, at 130 %."""
    pages = Pages(p)
    docker.open_it(p, "All")
    pages.look("all containers")
    docker.to_page(p, "Images")
    pages.look("images")
    pages.done()


@check(s=60, settings=LARGE)
def large_kubernetes(p):
    """Kubernetes' first page and its pods, at 130 %."""
    pages = Pages(p)
    kube.open_it(p, "")
    pages.look("Home")
    kube.to_page(p, "Pods")
    pages.look("pods")
    pages.done()


@check(s=60, settings=LARGE)
def large_databases(p):
    """A database's tables, and one's rows, at 130 %."""
    pages = Pages(p)
    databases.open_it(p)
    pages.look("tables", drawn=True)
    p.press(databases.card(p.now, "captains"))
    p.press(next(w.rect for w in reversed(p.now.texts) if w.text == "Rows"))        # (the page under it has words there too)
    p.rest(1.5)
    pages.look("rows", drawn=True)
    pages.done()


@check(s=60, settings=LARGE)
def large_others(p):
    """A terminal, the Inbox, Meta and Ongoing Feedback, at 130 %."""
    pages = Pages(p)
    inbox.inbox(p)
    pages.look("the Inbox", scrolls=True)
    meta.open_meta(p)
    pages.look("Meta", scrolls=True)
    terminal.open_it(p)
    terminal.run(p, "echo lit")
    pages.look("a terminal")
    p.key(terminal.OWN + "w")               # (and its shell with it)
    p.until(lambda f: not terminal.rows(f), "nothing left of it")
    pages.done()


@check(s=60, settings=LARGE, record=notebooks.books)
def large_record(p):
    """Record, and its ☰, at 130 %."""
    pages = Pages(p)
    pages.look("a page")
    menu(p, pages, "its menu", "open-menu", "=Menu")
    pages.done()


@check(settings=LARGE, ways=(Way(False, (1100, 760)), Way(True, (800, 760))))
def large_header(p):
    """The header with the side panel open and shut, at 130 %: each button's words are whole, or cut with an ellipsis, never at their start."""
    p.go("Juniper")
    p.rest(1.2)
    pages = Pages(p)
    for n in range(2):
        pages.look(f"header {n}", scrolls=True)
        top = [tidy(l.text) for l in p.now.lines if l.rect.bottom <= 60 and l.rect.x > p.edge]
        expect(any("effort" in t for t in top) or p.now.size[0] < 1000, f"no effort among {top}")
        for l in p.now.lines:
            if l.rect.bottom <= 60 and l.rect.x > p.edge:
                expect(l.seen.x <= l.rect.x + 0.6, f"{l.text!r} loses its start")
        p.key("ctrl+opt+b")
        p.rest(0.6)
    pages.done()
