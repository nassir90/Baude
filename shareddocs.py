"""The Shared docs in Baude (BaudeInternal#448): a page in the main area, opened from its row under Meta, showing the
Shared notebook (baudelib/shared.py: the docs every agent on every host is told of, no chat's or Bot's) as a Bot's
Memory page shows a Bot's docs, its list of pages beside the page: from the host that keeps it (this machine's if
its own has pages, else the first host's that has; none has: this machine's, where what's written starts it)."""
import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

import botmemory  # noqa: E402
from baudelib import shared  # noqa: E402
from sessionlist import network  # noqa: E402


class SharedPage(Gtk.Box):
    """The Shared notebook (botmemory.BotMemory, pointed at it by session shared.SESSION on its host)."""

    def __init__(self, win):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, vexpand=True, hexpand=True)
        self.win = win
        self.docs = botmemory.BotMemory(win)
        self.append(self.docs)
        self.shown_on, self.looking = None, 0

    def show(self):
        """The notebook shown from the host that keeps it, read again; looked for again each time it's opened."""
        remotes = sorted(network().alive(), key=lambda r: not getattr(r, "mine", False))
        if not remotes:
            return
        self.looking += 1
        looking, left, found = self.looking, [len(remotes)], {}

        def done():
            keeper = next((r for r in remotes if found.get(id(r))), None) or remotes[0]
            if keeper is not self.shown_on:
                self.shown_on = keeper
                self.docs.show({"id": shared.SESSION, "remote": keeper, "bot": {"name": shared.NOTEBOOK}})
                GLib.idle_add(lambda: self.docs.show_pages(True) and False)
            else:
                self.docs.refresh()

        for r in remotes:
            def listed(reply, r=r):
                entries = reply.get("entries") if reply.get("op") == "bot_docs" else None

                def home(read):
                    found[id(r)] = shared.has_pages(entries or [], read.get("text") or "" if read.get("op") == "bot_docs"
                                                    else "")
                    finish()
                if entries is None:
                    finish()
                else:
                    r.request({"op": "bot_docs", "session": shared.SESSION, "action": "read", "path": "Home.md"}, home)

            def finish():
                left[0] -= 1
                if left[0] == 0 and looking == self.looking:
                    done()
            r.request({"op": "bot_docs", "session": shared.SESSION, "action": "list"}, listed)
