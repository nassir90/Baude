"""A Bot's memory, on the side panel's Memory page: its docs' Home on its host (Home.md: the memory op), in Record's page editor
(diaryeditor.DiaryEditor). What the Bot wrote there since you last decided is shown as Record shows Meta's edits, each
change green and red, with decisions in the review bar, against what you've accepted (memory.seen.md, beside it on its
host). What you write, accept or reject is saved to its host a moment after, as long as the Bot hasn't written in it
since it was read; if it has, the host says so with what it wrote, and what you did is put in with that (merge) and
saved.

Its other docs (BaudeInternal#356: docs/ in the Bot's folder, its memory their Home, Home.md, as every Record notebook has) are pages as Record's
are: a page's file <name>.md, its sub-pages in a folder of its name beside it (Work.md, Work/Plans.md: Work:Plans), as
Zim keeps them (recordstore.page_paths). They're reached from the breadcrumb over it (docs / a page / its sub-page: each
a menu of the pages under it) or the list of pages beside it (☰ at the breadcrumb's end: Record's own, PagesList), each
read and saved whole through the bot_docs op; a host without docs shows only the memory."""
import difflib
import errno
import os
import time
import uuid

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk  # noqa: E402

import panels  # noqa: E402
import reviewbar  # noqa: E402
import widgets  # noqa: E402
from baudelib import wire, wording  # noqa: E402
from baudelib.client import UNREACHED  # noqa: E402

PAGE = "Memory"
MEMORY = "Home"  # (the memory's page: Home.md in the Bot's docs, Record's recordstore.HOME)


def page_path(page):
    """A page's file in docs/ (Work:Plans: Work/Plans.md)."""
    return page.replace(":", "/") + ".md"


def _missing_doc(reply):
    """Whether an error reply to a plain bot_docs read says the file does not exist on the host."""
    said = wire.said(reply) or ""
    if not said or said in UNREACHED:
        return False
    low = said.lower()
    return os.strerror(errno.ENOENT).lower() in low or "no such file" in low


def doc_pages(entries):
    """The pages a docs listing has (bot_docs' entries): each .md file's, and each folder's (a parent with nothing
    written yet, when it has no file of its own), sorted as Record's are; and those with a file."""
    files = {e["path"][:-3].replace("/", ":") for e in entries if not e["directory"] and e["path"].endswith(".md")}
    names = set(files) | {e["path"].replace("/", ":") for e in entries if e["directory"]}
    for n in list(names):
        while ":" in n:
            n = n.rpartition(":")[0]
            names.add(n)
    return sorted(names, key=lambda n: [s.lower() for s in n.split(":")]), files


def memory_of(info, remotes=()):
    """Whose memory the open chat (the sidebar's info) has on its Memory page, as show takes it ({id, remote, bot}), or
    None: a Bot's own; a Bot's subchat's, its Bot's (bot_of), on the Bot's host (one of remotes, the network's; none
    named: the chat's own), BaudeInternal#400; None for a chat of no Bot's, or one whose Bot's host isn't known here."""
    info = info or {}
    if info.get("bot") or info.get("remote") is None:
        return info if info.get("bot") else None
    of = info.get("bot_of")
    if not isinstance(of, dict) or not wire.is_id(of.get("id") or ""):
        return None
    host = of.get("host")
    remote = info["remote"] if not host or host == info["remote"].key else next(
        (r for r in remotes if r.key == host), None)
    return {"id": of["id"], "remote": remote, "bot": {"name": of.get("name") or "Bot"}} if remote is not None else None


SAVE_MS = 600  # (what's typed, saved this long after the last key)
TRIES = 3  # (a save the Bot's writing came before: sent again on what it wrote, this many times in all)
_css_loaded = False
_host_type = None


def _lines(text):
    return text.splitlines(keepends=True)


def changes(seen, now):
    """The Bot's changes to its memory, seen -> now, as Record's proposals (recordchat.RecordChat's): [{id, old, new,
    start, ...}], start where old begins in seen, old whole lines of it. Lines put in go with the line before them, as
    it is (the line after, at the top), so they're shown where they go; lines changed one for one are a change each,
    each with its own Accept and Reject."""
    a, b = _lines(seen), _lines(now)
    starts = [0]
    for line in a:
        starts.append(starts[-1] + len(line))
    out, lead = [], ""

    def add(i, old, new):
        out.append({"id": str(uuid.uuid4()), "notebook": PAGE, "page": PAGE, "old": old, "new": new,
                    "start": starts[i], "status": "pending", "t": time.time() + len(out)})
    ops = [o for o in difflib.SequenceMatcher(a=a, b=b, autojunk=False).get_opcodes() if o[0] != "equal"]
    for n, (op, i1, i2, j1, j2) in enumerate(ops):
        put = "".join(b[j1:j2])
        if op == "insert" and i1 > 0:
            add(i1 - 1, a[i1 - 1], lead + a[i1 - 1] + put if i1 == 1 else a[i1 - 1] + put)
            lead = ""
        elif op == "insert" and not a:
            add(0, "", put)
        elif op == "insert":  # (at the top: with the first line, or the next's lines put in after it, if there are)
            if n + 1 < len(ops) and ops[n + 1][0] == "insert" and ops[n + 1][1] == 1:
                lead = put
            else:
                add(0, a[0], put + a[0])
        elif op == "replace" and i2 - i1 == j2 - j1:
            for k in range(i2 - i1):
                if a[i1 + k] != b[j1 + k]:
                    add(i1 + k, a[i1 + k], b[j1 + k])
        else:
            add(i1, "".join(a[i1:i2]), put)
    return out


def merge(base, ours, theirs):
    """ours and theirs, each base with changes of its own, in one: both's changes made (one both made, once), by
    base's lines; or None if they change the same lines, or put lines in at one place, differently."""
    a = _lines(base)

    def hunks(other):
        b = _lines(other)
        return [(i1, i2, tuple(b[j1:j2])) for op, i1, i2, j1, j2 in
                difflib.SequenceMatcher(a=a, b=b, autojunk=False).get_opcodes() if op != "equal"]
    both = sorted(set(hunks(ours)) | set(hunks(theirs)))
    for x, y in zip(both, both[1:]):
        if y[0] < x[1] or x[0] == x[1] == y[0] == y[1]:
            return None
    out, at = [], 0
    for i1, i2, lines in both:
        out += [*a[at:i1], *lines]
        at = i2
    return "".join(out + a[at:])


class _Store:
    """DiaryEditor's window's Store (recordui.EditorHost.store): a change saved to the Bot's host (BotMemory.save_soon),
    its page's file there, and Record's settings: the markup on the caret's line, spelling checked."""
    markup = "line"
    spell_check = True

    def __init__(self, owner):
        self.owner = owner
        self.meta = {"messages": []}

    def save(self):
        self.owner.save_soon()

    def page_file(self, _notebook, _page):
        return self.owner.path


class _Pages:
    """DiaryEditor's pages' list (recordui.EditorHost.pages): its one page, Memory, listed; what's typed in it or its
    title kept as it is."""
    def names(self):
        return [PAGE], []

    def prune(self, *_a):
        pass

    def changed(self, *_a):
        pass

    def typed(self, *_a):
        pass


class _Chat:
    """DiaryEditor's Record (recordui.EditorHost.chat): a change accepted or rejected saved to the Bot's host
    (BotMemory.decided); a selection, a move, a tint and a card kept as they are."""
    agent = None  # (what's proposed is the notebook's, recordmeta.pending_edits: the Bot's changes)

    def __init__(self, owner):
        self.owner = owner

    def decided(self, p):
        self.owner.decided(p)

    def set_selection(self, *_a):
        pass

    def follow_moves(self, *_a):
        pass

    def edit_cards_changed(self, *_a):
        pass

    def tint(self, *_a):
        pass


class _Tabs:
    """DiaryEditor's window's tabs (recordui.EditorHost.tabs): the page is the side panel's, so asked for its tab it's
    None, and a retitle keeps the panel's name."""
    def get(self, _key):
        return None

    def retitle(self, *_a, **_k):
        pass


class _Host:
    """What diaryeditor.DiaryEditor takes as its window (a recordui.EditorHost, its base: BotMemory._ensure_editor):
    Baude's window's focus, its toasts, @-refs, and links to the Bot's doc pages and files."""
    pages_made = False

    def __init__(self, owner, win):
        self.owner, self.win = owner, win
        self.store, self.pages, self.chat, self.tabs = _Store(owner), _Pages(), _Chat(owner), _Tabs()
        self.current = None

    def get_focus(self):
        return self.win.get_focus()

    def toast(self, text):
        widgets.toast(self.owner, text)

    def shown_page(self, page=None):
        return self.owner.shown_page() if hasattr(self.owner, "shown_page") else (page or PAGE)

    def space(self):
        panel = getattr(self.win, "panel", None)
        meta_chat = getattr(panel, "meta", None)
        return meta_chat.space() if hasattr(meta_chat, "space") else None

    def open_note(self, name, select=True):
        """A [[link]] followed: the Bot's doc page it names (page_named), read from its host before being treated as
        new."""
        if not hasattr(self.owner, "pick"):
            return None
        self.owner.pick(self.owner.page_named(name))
        return self.owner.editor

    def open_link(self, uri):
        """A [name](uri) link clicked in a page: a Bot doc (.md), a file path (markdownview's resolver), or a web URL
        (False -> Gtk.UriLauncher). Unresolved non-URLs toast rather than silently failing."""
        import recordstore
        if hasattr(self.owner, "pick"):
            docs_dir = os.path.dirname(self.owner.path) if getattr(self.owner, "path", None) else None
            if (page := recordstore.md_link_page(self.owner.shown_page(), uri, getattr(self.owner, "pages", ()),
                                                 docs_dir=docs_dir, aliases={PAGE: MEMORY})) is not None:
                self.owner.pick(page)
                return True
        anchor = self.owner.editor.view if getattr(self.owner, "editor", None) is not None else self.owner
        return recordstore.open_uri_link(self.win, uri, anchor=anchor, on_ref=self.open_ref, toast=self.toast)

    def open_ref(self, name):
        """An @ref clicked in a Bot's memory or doc: a chat or folder name via Baude's ref opening, a GitHub ref, or
        a toast if nothing resolves."""
        space = self.space()
        if space is not None and (item := space.find(name)) is not None:
            import refpopovers
            refpopovers.palette_open(self.win, item)
            return
        if wire.is_id(name) and (sidebar := getattr(self.win, "sidebar", None)) is not None:
            import baudemeta
            import refpopovers
            if any(i.get("id") == name for i in baudemeta.all_chats(sidebar)):
                refpopovers.palette_open(self.win, {"kind": "chat", "id": name})
                return
        anchor = self.owner.editor.view if getattr(self.owner, "editor", None) is not None else self.owner
        if hasattr(self.win, "open_ref"):
            if hasattr(self.win, "signal"):
                import refkinds
                sig = self.win.signal
                if sig is not None and (name in sig.refs or refkinds.ref_hashlike(name)):
                    self.win.open_ref(name, anchor)
                    return
            elif self.win.open_ref(name, anchor) is not False:
                return
        import lookupgit
        if (url := lookupgit.github_url(name)) is not None:
            import fixview
            fixview.web(self.win, url)
            return
        self.toast(f"@{name}: not found")


class BotMemory(Gtk.Box):
    """The Memory page: the open Bot's memory, read from its host (show), edited in Record's page editor."""

    def __init__(self, win):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        self.win, self.sid, self.remote, self.path, self.editor = win, None, None, None, None
        self.asked = 0  # (the read the page waits for: one asked for before another Bot's was is let be)
        self.base = None  # (its memory as its host last said: {text, seen, mtime}, what a save's sent on)
        self.dirty = False  # (written in, or a change accepted or rejected, since it was last sent)
        self.saving = None  # (the save's timer)
        self.sending = 0  # (saves of this Bot's memory sent since it was shown, not answered yet)
        self.again = False  # (a read wanted, once what's written is in)
        self.after = {}  # (what's written in a Bot's memory left while a save of it was answered: {asked: (text, seen)},
        # sent once it is)
        self.failed = False  # (the last read failed: read again when it's shown again)
        self.entries, self.doc, self.files = [], None, set()  # (its docs as listed; the page shown, None: the
        self.doc_base, self.doc_asked, self.doc_saving = None, 0, None  # memory; the pages written in)
        self.doc_marks, self.review_docs, self.listed_docs = {}, False, False
        self.doc_sending = None
        self.selected_change = 0
        self.review = reviewbar.DocsBar(self.step_change, self.decide_change)
        self.bar = Gtk.Box(spacing=4, margin_start=8, margin_end=6, margin_top=4, margin_bottom=4, visible=False)
        self.crumbs = Gtk.Box(spacing=0)
        self.bar.append(Gtk.ScrolledWindow(child=self.crumbs, hexpand=True, vscrollbar_policy=Gtk.PolicyType.NEVER,
                                           hscrollbar_policy=Gtk.PolicyType.EXTERNAL, propagate_natural_height=True))
        self.tree_btn = Gtk.ToggleButton(icon_name="view-list-symbolic", css_classes=["flat"],
                                         tooltip_text=wording.say("bot_memory.all_docs"), valign=Gtk.Align.CENTER)
        record = Gtk.Button(icon_name="document-open-symbolic", css_classes=["flat"], valign=Gtk.Align.CENTER,
                            tooltip_text=wording.say("bot_memory.open_in_record"))
        record.connect("clicked", lambda *_: self.open_in_record())
        self.bar.append(record)
        self.bar.append(self.tree_btn)
        self.append(self.bar)
        import pickers
        self.tree = pickers.TreeList(selection_mode=Gtk.SelectionMode.SINGLE, css_classes=["navigation-sidebar"])
        self.tree.connect("row-activated", lambda _l, row: self.pick(row.page))  # (Record's list of pages: PagesList)
        self.tree_scroll = Gtk.ScrolledWindow(child=self.tree, width_request=150, visible=False,
                                              hscrollbar_policy=Gtk.PolicyType.NEVER)
        self.tree_scroll.add_css_class("session-sidebar")  # (Baude's and Record's compact rows: recordwindow's books)
        self.main = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, hexpand=True)
        widgets.inside(self.main, start=False)  # (the dark inside a subagent's chat and a Record page are read in; the
                                                # bar and the pages on the side panel's own colour, as a sidebar is)
        self.split = widgets.paned_grip(Gtk.Paned(
            orientation=Gtk.Orientation.HORIZONTAL,
            start_child=self.tree_scroll,
            end_child=self.main,
            resize_start_child=False,
            resize_end_child=True,
            shrink_start_child=False,
            shrink_end_child=False,
            wide_handle=False,
            vexpand=True,
        ))
        self.split.add_css_class("main-split")
        self.split.add_css_class("inside-after")
        self.tree_slide = panels.PaneSlide(self.split, self.tree_scroll, [self.tree_btn], end=False)
        self.tree_slide.open_size = 200
        self.tree_scroll.connect("notify::visible", lambda *_: self._sync_pages())
        self.append(self.split)
        self.offline = Gtk.Label(wrap=True, xalign=0, visible=False)  # (its host not reached: said above the memory,
        self.offline.add_css_class("memory-offline")                # greyed below it, as it was last read)
        grey = Gtk.CssProvider()
        grey.load_from_string(".memory-offline { background: alpha(currentColor, 0.08); color: alpha(currentColor, "
                              "0.75); padding: 8px 12px; }")
        self.offline.get_style_context().add_provider(grey, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.main.append(self.offline)
        self.empty = Adw.StatusPage(icon_name="document-edit-symbolic", vexpand=True)
        self.main.append(self.empty)
        self.main.append(self.review.box)
        self._status()

    def _ensure_editor(self):
        global _css_loaded, _host_type
        if self.editor is not None:
            return
        import diaryeditor  # (Record's page editor: beside this file)
        import recordui
        if not _css_loaded:
            css = Gtk.CssProvider()
            css.load_from_string(recordui.EDITOR_CSS)
            Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), css,
                                                      Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
            _css_loaded = True
        if _host_type is None:
            _host_type = type("BotMemoryHost", (_Host, recordui.EditorHost), {})
        self.notebook = {"id": PAGE, "pages": {PAGE: ""}, "messages": []}  # (its changes: messages' proposals)
        self.host = _host_type(self, self.win)
        self.host.current = self.notebook
        self.editor = diaryeditor.DiaryEditor(self.host, self.notebook, PAGE)
        self.editor.title.get_parent().set_visible(False)  # (its name the panel's, on its tab)
        self.editor.set_vexpand(True)
        self.editor.review_only = True
        self.main.insert_child_after(self.editor, self.empty)
        self.fit_width()

    def fit_width(self):
        """The text as wide as Baude's Full-width text has it (Record's page's column otherwise)."""
        if self.editor is not None:
            import widgets as w
            full = w.load_settings().get("full_width", True)
            self.editor.clamp.set_maximum_size(100_000 if full else self.editor.WIDTH)
            self.editor.clamp.set_tightening_threshold(100_000 if full else 400)

    def reached(self, ok, why=None):
        """Read (the page as it is), or not (why: the error said): the memory as it was last read, greyed, not to be
        written in, under a line saying what's wrong (why in its tooltip); nothing read yet, what's wrong in its
        place."""
        if self.doc is not None:
            return
        self.failed = not ok
        gone = getattr(self.remote, "state", "alive") != "alive" or why in UNREACHED
        said = wording.say("bot_memory.cant_connect") if gone else wording.say("bot_memory.couldnt_load")
        if not ok and self.base is None:
            self.offline.set_visible(False)
            return self._status(said.rstrip("."), wording.say("bot_memory.shown_when_back") if gone else why or "")
        self.offline.set_label(wording.say("bot_memory.last_saved", said=said) if not ok else "")
        self.offline.set_tooltip_text(why if not ok and not gone else None)
        self.offline.set_visible(not ok)
        if self.editor is not None:
            self.editor.set_sensitive(ok)
            self.update_review()

    def _status(self, title=wording.say("bot_memory.no_memory"), text=""):
        """The status page in the editor's place: before a Bot's memory is first read, or what went wrong reading it."""
        self.review.update()
        self.empty.set_title(title)
        self.empty.set_description(text)
        self.empty.set_visible(True)
        if self.editor is not None:
            self.editor.set_visible(False)

    def show(self, info):
        """The open chat (info, the sidebar's: its id, its host, whether it's a Bot; or None) shown: a Bot's memory read
        from its host, the page empty and not to be written in till that's in."""
        self.fit_width()
        info = info or {}
        sid, remote = info.get("id"), info.get("remote")
        bot = bool(info.get("bot")) and sid is not None and remote is not None
        if bot and sid == self.sid and remote is self.remote and self.failed \
                and not self.dirty:
            return self.refresh()  # (the same Bot, its last read failed: its host may be back)
        if bot and sid == self.sid and remote is self.remote or not bot and self.sid is None:
            return  # (shown already: refresh reads it again)
        if sid is not None and sid == self.sid:
            self._let_go()  # (the same chat a Bot no more: its memory kept on its host as it was last saved)
        elif self.dirty and self.sending:
            self._let_go()  # (another chat, a save of this one's on its way: what's written since, sent after it)
            self.after[self.asked] = (self.written(), self.editor.kept())
        else:
            self.flush()  # (another chat: what's written in this one saved first)
        self.flush_doc()
        self.asked += 1  # (what's asked and saved for the Bot shown before: let be as it's answered)
        self.sid, self.remote = (sid, remote) if bot else (None, None)
        self.entries, self.doc, self.files, self.doc_base = [], None, set(), None
        self.doc_marks, self.review_docs, self.listed_docs, self.doc_sending = {}, False, False, None
        self.doc_asked += 1
        self.selected_change = 0
        self.review.update()
        self.offline.set_visible(False)
        self.bar.set_visible(False)
        self.tree_scroll.set_visible(False)
        self.base, self.again, self.sending = None, False, 0
        if self.editor is not None:
            self.notebook["pages"][PAGE] = ""
            self.notebook["messages"] = []
            self.editor.reload(pending=True)
            self.editor.set_sensitive(False)
            self.editor.set_visible(True)
            self.empty.set_visible(False)
        if bot:
            self._ask()
            self.list_docs()

    def refresh(self):
        """Read again (a turn of the Bot's ended: it may have written in it), once what's written here is saved."""
        if self.sid is None or self.remote is None:
            return
        self.list_docs(refresh_open=True)
        if self.dirty or self.saving is not None or self.sending:
            self.again = True
            if self.saving is None and not self.sending:
                self.flush()
            return
        self._ask()

    def _ask(self):
        asked = self.asked
        self.remote.request({"op": "memory", "session": self.sid}, lambda r: self._read(asked, r))

    def _read(self, asked, reply):
        if asked != self.asked:
            return
        if reply.get("op") == "error":
            return self.reached(False, wire.said(reply) or wording.say("bot_memory.no_reason"))
        if self.dirty or self.saving is not None or self.sending:
            self.again = True  # (written in since it was asked for: that's saved, then it's read again)
            return
        self._take(reply)

    def _take(self, reply):
        """The memory as its host has it (a read's, or a save's reply), the page showing it, unless it does already:
        what's accepted, and the Bot's changes since, as Record's proposals; the caret where it was."""
        self.reached(True)
        text = reply.get("text") or ""
        seen = reply.get("seen")
        seen = text if seen is None else seen  # (a host that keeps no seen: what's there taken as accepted)
        self.base = {"text": text, "seen": seen, "mtime": reply.get("mtime")}
        self.path = reply.get("path") or self.path
        self.mark_page(MEMORY, "edited" if seen != text else None)
        if self.doc is not None:
            return  # (another doc shown: the memory's kept for when it's picked again)
        self._ensure_editor()
        ed = self.editor
        if not (ed.get_sensitive() and ed.kept() == seen and self.written() == text):
            self.notebook["pages"][PAGE] = seen
            self.notebook["messages"] = [{"proposals": changes(seen, text)}]
            ed.reload(pending=True)
        ed.set_sensitive(True)
        ed.view.set_editable(True)
        ed.set_visible(True)
        self.empty.set_visible(False)
        self.update_review(scroll=not ed.proposals or not self.review.n)

    def written(self):
        """The memory as it's to be on its host: what's accepted, with what's still waiting put in, so a change not
        decided yet isn't lost."""
        ed = self.editor
        text = ed.kept()
        import recordmeta
        for e in sorted((e for e in ed.proposals if e["p"].get("status") == "pending"),
                        key=lambda e: -ed.kept_offset(ed.buf.get_iter_at_mark(e["a"]).get_offset())):
            p = e["p"]
            at = ed.kept_offset(ed.buf.get_iter_at_mark(e["a"]).get_offset())
            if p["old"] and text[at:at + len(p["old"])] != p["old"]:
                at, _found = recordmeta.place_change(text, p["old"], at)
                if at is None:
                    continue
            text = text[:at] + p["new"] + text[at + len(p["old"]):]
        return text

    def decided(self, _p):
        self.save_soon()
        kind = self.doc_base.get("change") if self.doc is not None and self.doc_base else None
        self.mark_page(self.shown_page(), (kind or "edited") if self.editor.proposals else None)
        self.update_review()

    def update_review(self, scroll=False):
        if self.editor is None:
            return
        structural = self.doc_base.get("change") if self.doc is not None and self.doc_base else None
        structural = structural if structural in ("added", "removed", "moved") else None
        n = 1 if structural else len(self.editor.proposals)
        self.selected_change = min(self.selected_change, max(0, n - 1))
        status = wording.say(f"bot_memory.doc_{structural}") if structural else None
        if structural == "moved" and (source := self.doc_base.get("from")):
            status = wording.say("bot_memory.doc_moved_from", path=source)
        self.review.update(n, self.selected_change, status, self.editor.get_sensitive())
        current = self.editor.proposals[self.selected_change]["p"] if self.editor.proposals and not structural else None
        self.editor.select_proposal(current)
        if scroll and self.editor.proposals:
            self.editor.show_proposal(self.editor.proposals[self.selected_change]["p"], scroll=True)

    def step_change(self, delta):
        if self.review.n > 1:
            self.selected_change = (self.selected_change + delta) % self.review.n
            self.update_review(scroll=True)

    def decide_change(self, accept, all_):
        if not self.editor.get_sensitive() or not self.review.n:
            return
        if self.doc_base and self.doc is not None and self.doc_base.get("change") in ("added", "removed", "moved"):
            return self.flush_doc(decision=accept)
        old_index = self.selected_change
        proposals = [e["p"] for e in self.editor.proposals]
        for proposal in proposals if all_ else proposals[old_index:old_index + 1]:
            self.editor.decide(proposal, accept)
        self.selected_change = old_index if old_index < len(self.editor.proposals) else 0
        self.update_review(scroll=True)

    def mark_page(self, page, kind):
        if self.doc_marks.get(page) == kind:
            return
        if kind:
            self.doc_marks[page] = kind
        else:
            self.doc_marks.pop(page, None)
        if self.bar.get_visible():
            self.draw_tree()


    def save_soon(self):
        if self.sid is None or self.editor is None or self.editor.loading or not self.editor.get_sensitive():
            return
        if self.doc is not None:
            if self.doc_saving is not None:
                GLib.source_remove(self.doc_saving)
            self.doc_saving = GLib.timeout_add(SAVE_MS, self.flush_doc)
            return
        self.dirty = True
        if self.saving is not None:
            GLib.source_remove(self.saving)
        self.saving = GLib.timeout_add(SAVE_MS, self.flush)

    def _let_go(self):
        if self.saving is not None:
            GLib.source_remove(self.saving)
        self.saving, self.dirty = None, False

    def flush(self):
        """What's written, accepted and rejected, saved to the Bot's host now (if anything is, and its host is there;
        one save at a time, the next sent as the one before is answered)."""
        if self.doc is not None:
            return self.flush_doc()
        if self.saving is not None:
            GLib.source_remove(self.saving)
        self.saving = None
        if not self.dirty or self.sid is None or self.remote is None or self.base is None or self.sending:
            return False
        if getattr(self.remote, "state", "alive") != "alive":
            widgets.toast(self, wording.say("bot_memory.not_saved"))
            return False  # (still to save: with the next change, or read)
        self.dirty = False
        self._send(self.asked, self.sid, self.remote, self.base, self.written(), self.editor.kept())
        return False

    def _send(self, asked, sid, remote, base, ours, seen, tries=TRIES):
        """ours (the memory as it's to be, seen what's accepted of it) sent to be kept, on base (the memory as its host
        last said: {text, mtime}, and theirs, if it said since that the Bot had made it that and the page doesn't show
        it yet: put in with ours first)."""
        text = ours
        if base.get("theirs") is not None:
            text = merge(base["text"], ours, base["theirs"])
            if text is None:
                widgets.toast(self, wording.say("bot_memory.conflict"))
                text = base["theirs"]
        if asked == self.asked:
            self.sending += 1
        remote.request({"op": "memory", "session": sid, "text": text, "seen": seen, "base_mtime": base["mtime"]},
                       lambda r: self._sent(asked, sid, remote, base, ours, seen, tries, r))

    def _sent(self, asked, sid, remote, base, ours, seen, tries, reply):
        """A save answered: what its host has now kept (and shown, if the page doesn't show it); or, the Bot having
        written in it since it was read, what was done here put in with what it wrote (merge), and sent again. If both
        changed the same lines, the Bot's text is kept as it is, and what you'd written shown as its changes, to take
        back."""
        mine = asked == self.asked
        if mine:
            self.sending -= 1
        said = {"text": reply.get("text") or "", "seen": reply.get("seen"), "mtime": reply.get("mtime")}
        if reply.get("op") == "error" and "text" in reply and tries > 1:
            return self._send(asked, sid, remote, {**said, "text": base["text"], "theirs": said["text"]}, ours, seen,
                              tries - 1)
        if reply.get("op") == "error":
            widgets.toast(self, wording.say("bot_memory.couldnt_save",
                                            why=wire.said(reply) or wording.say("bot_memory.no_reason")))
            if mine:
                self.dirty = True  # (still to save: with the next change, or read)
            self.after.pop(asked, None)
            return
        # (written in as that was saved, here or in a Bot's left: sent now, on what's kept, the Bot's changes that the
        # page didn't show put in with it)
        on = {**said, "text": ours, "theirs": said["text"] if said["text"] != ours else None}
        if not mine:
            if (later := self.after.pop(asked, None)) is not None:
                self._send(asked, sid, remote, on, *later)
            return
        if self.dirty or self.saving is not None:
            self.base = on
            if self.saving is None:
                self.flush()
            return
        self._take(reply)
        if self.again:
            self.again = False
            self._ask()

    # ---- its docs (BaudeInternal#356)
    def list_docs(self, refresh_open=False):
        """Its docs listed from its host: the breadcrumb, tree and marks drawn from them."""
        asked, sid = self.asked, self.sid
        msg = {"op": "bot_docs", "session": sid, "action": "list"}

        def listed(reply, fallback=True):
            if asked != self.asked:
                return
            if reply.get("op") != "bot_docs" and fallback:
                self.remote.request(msg, lambda r: listed(r, False))
                return
            self._listed(reply)
            if refresh_open and self.doc is not None and not self.doc_saving and not self.doc_sending:
                self.load_doc(self.doc)

        self.remote.request({**msg, "review": True}, listed)

    def _listed(self, reply):
        if reply.get("op") != "bot_docs":
            if not self.entries:
                self.bar.set_visible(False)
                self.tree_scroll.set_visible(False)
            return
        self.listed_docs = True
        self.review_docs = "changes" in reply
        marks = {p[:-3].replace("/", ":"): kind for p, kind in (reply.get("changes") or {}).items()}
        if (self.dirty or self.sending or not self.review_docs) and self.base is not None:
            if self.doc_marks.get(MEMORY):
                marks[MEMORY] = self.doc_marks[MEMORY]
            else:
                marks.pop(MEMORY, None)
        self.doc_marks = marks
        self.entries = reply.get("entries") or []
        removed = [{"path": page_path(p), "directory": False} for p, kind in marks.items() if kind == "removed"]
        self.pages, self.files = doc_pages(self.entries + removed)
        self.bar.set_visible(True)
        self.draw_crumbs()
        self.draw_tree()

    def _sync_pages(self):
        on = self.tree_scroll.get_visible()
        self.review.compact(on)
        self.main.set_margin_start(widgets.INSIDE_GAP if on else 0)

    def show_pages(self, on):
        """The list of pages beside the page, or not (☰)."""
        self.tree_slide.set_shown(on)

    def shown_page(self):
        return self.doc or MEMORY

    def page_named(self, name):
        """The doc page a link names (Memory or Home: the memory; +Sub from shown_page; Work:Plans or Work/Plans;
        any case), resolved through recordstore.page_target."""
        import recordstore
        return recordstore.page_target(self.shown_page(), name, getattr(self, "pages", ()), aliases={PAGE: MEMORY})

    def under(self, page):
        """The pages right under one ("" for the top)."""
        return [n for n in getattr(self, "pages", []) if n.rpartition(":")[0] == page and n != page]

    def draw_crumbs(self):
        """docs / a page / … / the page shown: each a menu of the pages under it (the page shown's, if it has any)."""
        while (child := self.crumbs.get_first_child()) is not None:
            self.crumbs.remove(child)
        parts = self.shown_page().split(":")
        for i in range(len(parts) + 1):
            here = ":".join(parts[:i])
            if i:
                self.crumbs.append(Gtk.Label(label="/", css_classes=["dim-label"]))
            label = Gtk.Label(label=parts[i - 1] if i else wording.say("bot_memory.docs"),
                              css_classes=["heading"] if i == len(parts) else [])
            if i == len(parts) and not self.under(here):
                label.set_margin_start(6)
                label.set_margin_end(6)
                self.crumbs.append(label)
                continue
            b = Gtk.MenuButton(child=label, css_classes=["flat"], popover=self.level_menu(here))  # (a child of its
            self.crumbs.append(b)                                                                # own: no arrow)

    def crumb_labels(self):
        """What the breadcrumb says, in order (its tests')."""
        out, child = [], self.crumbs.get_first_child()
        while child is not None:
            out.append(child.get_label() if isinstance(child, Gtk.Label) else child.get_child().get_label())
            child = child.get_next_sibling()
        return out

    def level_menu(self, page):
        """The pages under one (the top's, ""), as a menu: one picked, shown."""
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        pop = Gtk.Popover(child=box, css_classes=["menu"])
        for name in self.under(page):
            b = Gtk.Button(child=Gtk.Label(label=name.rpartition(":")[2], xalign=0), css_classes=["flat"])
            if name not in self.files:
                b.get_child().add_css_class("dim-label")
            b.connect("clicked", lambda _b, name=name: (pop.popdown(), self.pick(name)))
            box.append(b)
        return pop

    def draw_tree(self):
        """The pages as Record lists them (recordreader.PagesList): each sub-page on a line off its parent's,
        indented; one with nothing written in it yet grey and italic; the one shown picked."""
        import metalook
        import pickers
        while (r := self.tree.get_row_at_index(0)) is not None:
            self.tree.remove(r)
        rows = {}
        for name in self.pages:
            depth = name.count(":")
            box = pickers.row_line(depth)
            lb = pickers.FadeLabel(label=name.rpartition(":")[2], xalign=0, hexpand=True)
            if name not in self.files:
                lb.add_css_class("dim-label")
                lb.add_css_class("page-placeholder")
            box.append(lb)
            row = rows[name] = Gtk.ListBoxRow(child=box, tooltip_text=name if depth else None)
            if (kind := self.doc_marks.get(name)) in ("added", "edited", "moved", "removed"):
                metalook.paint_label(lb, kind)
                row.set_tooltip_text(wording.say(f"bot_memory.doc_{kind}"))
            row.page, row.tree_anchor = name, lb
            row.tree_parent = rows.get(name.rpartition(":")[0]) if depth else None
            self.tree.append(row)
            if name == self.shown_page():
                self.tree.select_row(row)

    def pick(self, page):
        """A page shown: the memory, or another, read whole from its host (one with nothing written yet: empty, made
        as it's written in)."""
        if page == self.shown_page():
            return
        self.flush()  # (what's written in the one shown saved first)
        self.doc = None if page == MEMORY else page
        self.doc_base, self.doc_sending = None, None
        self.doc_asked += 1
        self.selected_change = 0
        self.review.update()
        self.offline.set_visible(False)
        self.draw_crumbs()
        self.draw_tree()
        if self.editor is not None:
            self.editor.set_sensitive(False)
        if self.doc is None:
            if self.base is not None:
                self.notebook["pages"][PAGE] = ""
                self._take({"text": self.base["text"], "seen": self.base["seen"], "mtime": self.base["mtime"]})
            self._ask()
            return
        self.load_doc(page)

    def load_doc(self, page, fresh=False):
        self.doc_asked += 1
        asked = self.doc_asked
        if self.remote is None or self.sid is None:
            return
        msg = {"op": "bot_docs", "session": self.sid, "action": "read", "path": page_path(page)}
        use_review = self.review_docs or not getattr(self, "listed_docs", False)

        def finish(reply, missing=False, review_ok=use_review):
            if asked != self.doc_asked:
                return
            if missing and not fresh and (not getattr(self, "listed_docs", False)
                                          or page not in getattr(self, "pages", ())):
                def relisted(listed):
                    if asked != self.doc_asked:
                        return
                    if listed.get("op") == "bot_docs":
                        self._listed(listed)
                        hit = self.page_named(page)
                        if hit != page:
                            self.doc = None if hit == MEMORY else hit
                            self.draw_crumbs()
                            self.draw_tree()
                            if self.doc is None:
                                self._ask()
                            else:
                                self.load_doc(hit, fresh=True)
                            return
                    elif (wire.said(listed) or "") in UNREACHED:
                        return self._doc_read(page, listed)
                    self._doc_read(page, reply)

                lmsg = {"op": "bot_docs", "session": self.sid, "action": "list"}
                self.remote.request({**lmsg, "review": True} if review_ok else lmsg, relisted)
                return
            self._doc_read(page, reply)

        def got(reply, fallback=use_review):
            if asked != self.doc_asked:
                return
            if reply.get("op") != "bot_docs":
                if fallback and not self.review_docs:
                    self.remote.request(msg, lambda r: got(r, False))
                    return
                if _missing_doc(reply):
                    return finish({"op": "bot_docs", "text": ""}, missing=True, review_ok=False)
                return self._doc_read(page, reply)
            missing = not (reply.get("text") or "") and not (reply.get("seen") or "") and reply.get("change") is None
            finish(reply, missing=missing, review_ok=use_review and fallback)

        self.remote.request({**msg, "review": True} if use_review else msg, got)

    def _doc_read(self, page, reply):
        if page != self.doc:
            return
        if reply.get("op") != "bot_docs":
            widgets.toast(self, wording.say("bot_memory.couldnt_load_doc",
                                            why=wire.said(reply) or wording.say("bot_memory.no_reason")))
            return
        self._ensure_editor()
        before = self.doc_base
        self.doc_base = reply
        text = reply.get("text") or ""
        seen = reply.get("seen", text)
        kind = reply.get("change")
        if before is None or self.editor.kept() != seen or self.written() != text:
            self.notebook["pages"][PAGE] = seen
            self.notebook["messages"] = [{"proposals": changes(seen, text)}]
            self.editor.reload(pending=True)
        self.editor.set_sensitive(True)
        self.editor.view.set_editable(kind not in ("added", "removed", "moved"))
        self.editor.set_visible(True)
        self.empty.set_visible(False)
        self.mark_page(page, kind)
        self.update_review(scroll=before is None)

    def record_args(self):
        """record.py's arguments opening the Bot's docs as a notebook of its host's (its host process lists them:
        #356): this machine's Bots' under their own entry, another host's under that host."""
        key = "bots-here" if getattr(self.remote, "mine", False) else self.remote.key
        return ["--host", key, "--notebook", "bot:" + self.sid]

    def open_in_record(self):
        """Record (record.py, beside this file) opened on the Bot's docs; one running already is handed them."""
        import widgets
        self.flush()  # (what's written here: on its host first, so Record lists it)
        widgets.open_record(self, self.record_args())

    def flush_doc(self, decision=None):
        """Save what's written or decided on this page, against the revision it was read at."""
        if self.doc_saving is not None:
            GLib.source_remove(self.doc_saving)
        self.doc_saving = None
        if self.doc is None or self.editor is None or self.doc_base is None or self.remote is None or self.doc_sending:
            return False
        text, seen = self.written(), self.editor.kept()
        base = self.doc_base
        if decision is None and text == base.get("text") and seen == base.get("seen", text):
            return False
        page, listed, asked = self.doc, self.asked, self.doc_asked
        msg = {"op": "bot_docs", "session": self.sid, "action": "write", "path": page_path(page), "text": text}
        if "revision" in base:
            msg.update(action="review", seen=seen, revision=base["revision"])
            if decision is not None:
                msg["decision"] = decision
        self.doc_sending = sent = object()
        self.editor.set_sensitive(False)
        self.update_review()

        def saved(reply):
            ok = reply.get("op") == "bot_docs"
            if asked == self.doc_asked and self.doc_sending is sent:
                self.doc_sending = None
                self.editor.set_sensitive(True)
                if ok:
                    self._doc_read(page, reply)
                else:
                    self.update_review()
                    if wire.said(reply) == wording.say("host_errors.doc_changed"):
                        self.load_doc(page)
            if not ok:
                widgets.toast(self, wording.say("bot_memory.couldnt_save",
                                                why=wire.said(reply) or wording.say("bot_memory.no_reason")))
            if listed == self.asked and ok:
                self.list_docs()

        self.remote.request(msg, saved)
        return False

    def stop(self):
        """Its window closing: what's written saved now, and the editor's timers stopped."""
        self.flush()
        if self.editor is not None:
            self.editor.stop()


class _Look:
    """What a review's editor (review) takes for its owner: nothing's saved or decided, its page only looked at."""
    path = None
    editor = None

    def save_soon(self):
        pass

    def decided(self, _p):
        pass


def review(win, old, new):
    """What changed from old to new, drawn as Record draws a change on its page (diaryeditor.DiaryEditor: the old
    struck through in red, the new in green after it, the page's own formatting kept), only to look at: no Accept or
    Reject, nothing to write in (an Inbox ask's earlier version, its Changes)."""
    global _css_loaded, _host_type
    import diaryeditor
    import recordui
    if not _css_loaded:
        css = Gtk.CssProvider()
        css.load_from_string(recordui.EDITOR_CSS)
        Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        _css_loaded = True
    if _host_type is None:
        _host_type = type("BotMemoryHost", (_Host, recordui.EditorHost), {})
    owner = _Look()
    notebook = {"id": PAGE, "pages": {PAGE: old}, "messages": [{"proposals": changes(old, new)}]}
    host = _host_type(owner, win)
    host.current = notebook
    ed = diaryeditor.DiaryEditor.__new__(diaryeditor.DiaryEditor)
    ed.review_only = True
    diaryeditor.DiaryEditor.__init__(ed, host, notebook, PAGE)
    owner.editor = ed
    ed.title.get_parent().set_visible(False)
    ed.view.set_editable(False)
    ed.view.set_cursor_visible(False)
    ed.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.NEVER)  # (as tall as it is: the page it's on scrolls)
    ed.scroll.set_propagate_natural_height(True)
    ed.scroll.set_vexpand(False)
    ed.set_vexpand(False)
    ed.clamp.set_maximum_size(100_000)  # (the width it's given, not Record's page's column)
    ed.clamp.set_tightening_threshold(100_000)
    ed.reload(pending=True)
    return ed
