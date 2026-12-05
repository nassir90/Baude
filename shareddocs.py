"""The Shared docs in Baude (BaudeInternal#448): a page in the main area, opened from its row under Meta, showing the
Librarian Bot's docs (baudelib/shared.py: the notebook every agent on every host is told of) as a Bot's Memory page
shows a Bot's, its list of pages beside the page. With no Librarian in the mesh, a button makes one on this host."""
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, GLib, Gtk  # noqa: E402

import botmemory  # noqa: E402
import widgets  # noqa: E402
from baudelib import shared, wire, wording  # noqa: E402
from sessionlist import network  # noqa: E402


def librarian():
    """The Librarian's listing, as the network lists it (this machine's first), or None."""
    found = [s for s in network().sessions() if (s.get("bot") or {}).get("name", "").strip().casefold() ==
             shared.LIBRARIAN.casefold() and not s.get("archived")]
    def near(s):  # (as the host's Shared.find has it: this machine's, then a reached host's, nearest first)
        r = s.get("server")
        return (not getattr(r, "mine", False), getattr(r, "state", "") != "alive",
                ((getattr(r, "mesh", None) or {}).get("hops") or 99), getattr(r, "key", ""))
    found.sort(key=near)
    return found[0] if found else None


class SharedPage(Gtk.Stack):
    """The Librarian's docs (botmemory.BotMemory, pointed at it), or, while there's none, why and a way to make it."""

    def __init__(self, win):
        super().__init__(vexpand=True, hexpand=True)
        self.win = win
        self.docs = botmemory.BotMemory(win)
        self.add_named(self.docs, "docs")
        self.none = Adw.StatusPage(title=wording.say("shared_docs.none"), icon_name="text-x-generic-symbolic",
                                   vexpand=True)
        self.make = Gtk.Button(label=wording.say("shared_docs.make"), halign=Gtk.Align.CENTER,
                               css_classes=["pill", "suggested-action"])
        self.make.connect("clicked", lambda *_: self.make_librarian())
        self.none.set_child(self.make)
        self.add_named(self.none, "none")
        self.shown_sid = None

    def show(self):
        """The Librarian's docs, read again (its pages beside them), or the page saying there's none yet."""
        s = librarian()
        if s is None:
            self.shown_sid = None
            self.docs.show(None)
            self.set_visible_child_name("none")
            return
        self.set_visible_child_name("docs")
        if s["id"] != self.shown_sid:
            self.shown_sid = s["id"]
            self.docs.show({"id": s["id"], "remote": s["server"], "bot": s["bot"]})
            GLib.idle_add(lambda: self.docs.show_pages(True) and False)
        else:
            self.docs.refresh()

    def make_librarian(self):
        """A chat started on this machine's host, in its home folder, made the Bot Librarian; then shown."""
        r = next((r for r in network().alive() if r.mine), None)
        if r is None:
            return self.failed(wording.say("shared_docs.no_host"))
        self.make.set_sensitive(False)

        def started(reply):
            if reply.get("op") != "started":
                return self.failed(wire.said(reply))
            sid = reply["session"]["id"]
            r.request({"op": "bot", "session": sid, "bot": {"name": shared.LIBRARIAN, "picture": None}}, made)

        def made(reply):
            if reply.get("op") == "error":
                return self.failed(wire.said(reply))
            self.waiting = 0
            GLib.timeout_add(500, self.listed)  # (shown once its host lists it a Bot; the button off till then)
        r.request({"op": "start", "prompt": "", "cwd": "~", "mode": "auto"}, started)

    def listed(self):
        """The Librarian made: shown once the network lists it (its button off meanwhile, 30 s at most)."""
        self.waiting += 1
        if librarian() is not None or self.waiting > 60:
            self.make.set_sensitive(True)
            if self.get_mapped():
                self.show()
            return False
        return True

    def failed(self, why):
        self.make.set_sensitive(True)
        widgets.toast(self, wording.say("shared_docs.make_failed", why=why or "?"))
