"""Shared: the docs and skills every agent on every host is told of (BaudeInternal#448). They're a notebook of their
own, no chat's or Bot's: a folder on the host that keeps them (state_dir/shared, laid out as a Bot's docs are, and
answered as theirs are, by bot_docs and memory with session SESSION), edited by the person in Baude and Record, an
agent's writes being changes for them to accept. The host that keeps it is the one whose notebook has pages: this
one if its own has, else the nearest that has; with none anywhere, the first written to. Each host keeps a copy of
its pages (refreshed every REFRESH_S, and as they're written here), tells every chat it starts what pages there are
(told), and writes each skill page out for Claude and Codex (export).

A skill is a page whose text opens with a header giving its description, as a SKILL.md does:

    ---
    description: What it's for, and when to use it
    ---

It's written out as <name>/SKILL.md (name: the page's own name, in lower case with hyphens), its sub-pages (the
folder of its name) beside it as further files, into ~/.claude/skills and Codex's skills folder. A folder this didn't
write is left alone (a .baude-shared file marks those it did); one whose page is gone is taken away again."""
import os
import re
import shutil
import threading

from baudelib import atomicfile

SESSION = "shared"  # (what bot_docs and memory are asked for it by, in place of a Bot's session)
NOTEBOOK = "Shared"  # (its name, as Record and Baude list it)
REFRESH_S = 300
AGAIN_S = 20  # (nothing reached: read again this soon, then twice as long each time it isn't, up to REFRESH_S)
LOOK_EVERY = 6  # (the host that keeps it looked for again every this many refreshes)
MARK = ".baude-shared"  # (in each skill folder written: what may be written over and taken away)
PAGES_MAX = 400  # (pages read at most: a notebook that's grown past it is listed, its last pages left out)
TOLD_MAX = 60  # (pages named to a chat at most: the rest are listed by shared_docs)


class _Owner:
    """What a Bot's docs are kept by, for the Shared notebook (serverrun's bot_docs and bot_memory take it as they
    take a Bot's session): its folder, bot_dir's, state_dir/shared."""
    id = SESSION
    meta = {"id": SESSION, "shared": True, "bot": {"name": NOTEBOOK}}


NOTEBOOK_OWNER = _Owner()


def has_pages(entries, home=""):
    """Has a Shared notebook anything in it: a page besides Home, or Home with words in it."""
    return any(e["path"] != "Home.md" for e in entries if not e.get("directory") and e["path"].endswith(".md")) or \
        bool(home.strip())


def old_host(error):
    """Is an error answer to bot_docs on SESSION a host's that has no Shared notebook at all (code from before it:
    "no session shared"), not a failure of one that may keep it?"""
    return str(error).startswith("no session")


def header(text):
    """(fields, the rest) of a page opening with a --- header of "key: value" lines; ({}, text) if it doesn't."""
    if not text.startswith("---\n"):
        return {}, text
    end = text.find("\n---", 4)
    if end < 0:
        return {}, text
    fields = {}
    for line in text[4:end].splitlines():
        key, sep, value = line.partition(":")
        if sep and key.strip():
            fields[key.strip().lower()] = value.strip().strip('"').strip("'")
    return fields, text[end + 4:].lstrip("\n")


def skill_name(path):
    """A skill page's name for its folder: its page's own name in lower case, hyphens between words."""
    stem = os.path.basename(path)[:-3] if path.endswith(".md") else os.path.basename(path)
    return re.sub(r"[^a-z0-9]+", "-", stem.lower()).strip("-")[:64]


def skills(pages):
    """{name: {file: text}} of the pages that are skills: SKILL.md (its header with its name and description), and its
    sub-pages, by their paths under its folder."""
    out = {}
    for path, text in sorted(pages.items()):
        fields, body = header(text)
        name = skill_name(path)
        if not fields.get("description") or not name or name in out:
            continue
        head = f"---\nname: {name}\ndescription: {fields['description']}\n---\n\n"
        files = {"SKILL.md": head + body}
        under = path[:-3] + "/"
        for sub, subtext in pages.items():
            if sub.startswith(under) and sub[len(under):] != "SKILL.md":
                files[sub[len(under):]] = subtext
        out[name] = files
    return out


def unchanged(where, files):
    """Has the folder these files, and no others (but MARK), already."""
    try:
        there = {os.path.relpath(os.path.join(root, f), where) for root, _d, fs in os.walk(where) for f in fs} - {MARK}
        if there != set(files):
            return False
        for rel, text in files.items():
            with open(os.path.join(where, rel), encoding="utf-8") as f:
                if f.read() != text:
                    return False
        return True
    except (OSError, UnicodeDecodeError):
        return False


def targets():
    """The skills folders written to: Claude Code's (~/.claude/skills) and Codex's (CODEX_HOME's, ~/.codex's)."""
    home = os.path.expanduser("~")
    codex = os.environ.get("CODEX_HOME") or os.path.join(home, ".codex")
    return [os.path.join(home, ".claude", "skills"), os.path.join(codex, "skills")]


def export(wanted, folders, manifest_path, log=lambda *_: None):
    """wanted's skills written into each folder, and those written before (the manifest's) that aren't wanted taken
    away; a folder of the same name this didn't write (no MARK) left alone. The manifest kept: {folder: [names]}."""
    before = atomicfile.read_json(manifest_path) or {}
    after = {}
    for folder in folders:
        written = []
        for name in before.get(folder) or []:
            where = os.path.join(folder, name)
            if name not in wanted and os.path.isfile(os.path.join(where, MARK)):
                shutil.rmtree(where, ignore_errors=True)
        for name, files in wanted.items():
            where = os.path.join(folder, name)
            ours = name in (before.get(folder) or []) or os.path.isfile(os.path.join(where, MARK))
            if os.path.lexists(where) and not ours:
                log(f"shared: {where} is there already and isn't Shared's: left as it is")
                continue
            if unchanged(where, files):  # (as it is: not rewritten under an agent reading it)
                written.append(name)
                continue
            try:
                if os.path.isdir(where):  # (its files as the page has them now: gone sub-pages taken away)
                    shutil.rmtree(where)
                os.makedirs(where)
                with open(os.path.join(where, MARK), "w") as f:  # (first: one half written is still ours to mend)
                    f.write("Written by Baude from the Shared notebook: edit the page there, not this.\n")
                for rel, text in files.items():
                    path = os.path.normpath(os.path.join(where, rel))
                    if not path.startswith(where + os.sep):
                        continue
                    os.makedirs(os.path.dirname(path), exist_ok=True)
                    with open(path, "w", encoding="utf-8") as f:
                        f.write(text)
                written.append(name)
            except OSError as e:
                log(f"shared: couldn't write {where}: {e}")
                if os.path.isfile(os.path.join(where, MARK)):
                    written.append(name)  # (kept in the manifest: mended, or taken away, next time)
        after[folder] = written
    atomicfile.write_json(manifest_path, after)


class Shared:
    """This host's copy of the Shared notebook (server: the Server it's in): the host that keeps it, its pages."""

    def __init__(self, server):
        self.server = server
        self.lock = threading.Lock()
        self.wake = threading.Event()
        self.pages, self.where, self.session = {}, None, None  # ({path: text}; the host that keeps it, and SESSION)
        self.refreshes, self.reading = 0, threading.Lock()
        self.misses = 0  # (refreshes in a row that reached too little: soon's wait doubles with each)
        self.none_anywhere = False  # (every member answered and none has pages: this host's may start it)

    def start(self):
        threading.Thread(target=self._loop, daemon=True, name="shared").start()

    def poke(self):
        """Read again soon (the notebook here was written)."""
        self.misses = 0
        self.wake.set()

    def _loop(self):
        while not self.server.stopped.is_set():
            try:
                self.refresh()
            except Exception as e:  # noqa: BLE001 (a bad page or a host gone mid-read: tried again next time)
                self.server.log(f"shared: {e}")
            self.wake.wait(REFRESH_S)
            self.wake.clear()

    def find(self):
        """((host id, SESSION) of the host that keeps the Shared notebook: this one if its own has pages, else the
        nearest member's that has; None if none has; whether that's sure: every member answered). A member that
        answers that it has no session SESSION (one on code from before the Shared notebook: old_host) has answered:
        it has none to give. One that can't be reached, or answers another error, leaves it unsure."""
        server = self.server
        if has_pages(self._local("list")["entries"], self._local("read", "Home.md")["text"]):
            return (server.me["id"], SESSION), True
        with server.mesh.lock:
            members = sorted(server.mesh.hops, key=lambda m: (server.mesh.hops[m], m))  # (the nearest first)
        sure = bool(members) or not server.mesh.outs  # (no members yet, links to make: not linked yet)
        for member in members:
            if member == server.me["id"]:
                continue
            try:  # (both on one connection: one tunnel through the mesh, not one a request)
                listed, home = self._ask_all(member, [{"op": "bot_docs", "session": SESSION, "action": "list"},
                                                      {"op": "bot_docs", "session": SESSION, "action": "read",
                                                       "path": "Home.md"}])
            except OSError:
                sure = False
                continue
            if isinstance(listed, ValueError):
                if old_host(listed):  # (it answered: no Shared notebook there)
                    continue
                sure = False  # (any other error, a git failure say: it may keep one, asked again soon)
                continue
            if has_pages(listed.get("entries") or [], "" if isinstance(home, ValueError) else home.get("text") or ""):
                return (member, SESSION), True
        return None, sure

    def _ask(self, member, msg, timeout=10):
        """One request to member's host process, its answer (an error's: ValueError)."""
        got = self._ask_all(member, [msg], timeout)[0]
        if isinstance(got, ValueError):
            raise got
        return got

    def _ask_all(self, member, msgs, timeout=10):
        """Requests to member's host process, sent in turn on one connection: their answers, in order (an error's a
        ValueError in its place). OSError if it can't be reached, or the connection's lost before they're answered."""
        ch, _info = self.server.mesh.channel(member, timeout=timeout)
        try:
            ch.sock.settimeout(timeout)
            out = []
            for n, msg in enumerate(msgs, 1):
                ch.send({**msg, "req": n})
                while True:
                    if (got := ch.reply()) is None:
                        raise OSError("lost the connection to its host before it answered")
                    if got.get("req") == n:
                        break
                out.append(ValueError(got.get("error") or "refused") if got.get("op") == "error" else got)
            return out
        finally:
            ch.close()

    def docs(self, where, sid, action, path=None):
        """bot_docs on the Shared notebook, on the host that keeps it; here, its files read as they are (bot_docs
        would version them with git each time, which a write's git may be doing at the same moment)."""
        if where == self.server.me["id"]:
            return self._local(action, path)
        return self._ask(where, {"op": "bot_docs", "session": sid, "action": action, **({"path": path} if path else {})})

    def read_pages(self, where, sid, paths):
        """{path: its text, or a ValueError/OSError for one that couldn't be read} of the pages paths, on the host
        that keeps it: another's on one connection (not one a page). OSError if that host can't be reached at all."""
        if where == self.server.me["id"]:
            out = {}
            for p in paths:
                try:
                    out[p] = self._local("read", p).get("text") or ""
                except (OSError, ValueError) as e:  # (a page that can't be read: what was read before kept)
                    out[p] = e
            return out
        got = self._ask_all(where, [{"op": "bot_docs", "session": sid, "action": "read", "path": p} for p in paths])
        return {p: g if isinstance(g, ValueError) else g.get("text") or "" for p, g in zip(paths, got)}

    def _local(self, action, path=None):
        from baudelib import docsreview
        from baudelib.serverstate import bot_dir
        docs = os.path.join(bot_dir(self.server.state_dir, NOTEBOOK_OWNER.meta), "docs")
        if action == "list":
            entries = []
            for root, dirs, files in os.walk(docs, followlinks=False):
                dirs[:] = sorted(d for d in dirs if not os.path.islink(os.path.join(root, d)))
                for name in sorted(files):
                    full = os.path.join(root, name)
                    if not os.path.islink(full) and not name.startswith("."):
                        entries.append({"path": os.path.relpath(full, docs).replace(os.sep, "/"), "directory": False})
            return {"entries": entries}
        try:
            return {"path": path, "text": docsreview.doc_path(docs, path).read_text(encoding="utf-8")}
        except FileNotFoundError:
            return {"path": path, "text": ""}

    def refresh(self):
        """The host that keeps the notebook found (where it was last, else looked for again: every LOOK_EVERY refreshes too), its pages
        read, the skills in them written out. Nothing reached (the mesh not linked yet, as the host starts; a host
        gone a moment; a page that couldn't be read): what was read before kept, and tried again soon."""
        with self.reading:  # (one at a time: a slow one finishing after a later one would put back what it found)
            self._refresh()

    def _refresh(self):
        self.refreshes += 1
        found = (self.where, self.session) if self.session and self.refreshes % LOOK_EVERY else None
        listed = None
        if found is not None:
            try:
                listed = self.docs(*found, "list")
            except (OSError, ValueError):
                found = None
        if found is None:
            found, sure = self.find()
            if found is None:
                if sure:  # (every member answered, and none has pages: there are no Shared docs)
                    self.none_anywhere = True
                    self.keep({}, None)
                else:
                    self.soon()
                return
            try:
                listed = self.docs(*found, "list")
            except (OSError, ValueError):
                return self.soon()
        with self.lock:
            before = dict(self.pages) if (self.where, self.session) == found else {}
        pages = {}
        entries = [e["path"] for e in listed.get("entries") or []
                   if not e.get("directory") and e["path"].endswith(".md")]
        try:
            read = self.read_pages(*found, entries[:PAGES_MAX])
        except OSError:
            return self.soon()
        for path, text in read.items():
            if isinstance(text, Exception):
                if path not in before:
                    return self.soon()
                text = before[path]
            pages[path] = text
        self.keep(pages, found)

    def keep(self, pages, found):
        self.misses = 0
        if found is not None:
            self.none_anywhere = False
        with self.lock:
            self.pages = pages
            self.where, self.session = found if found is not None else (None, None)
        export(skills(pages), targets(), os.path.join(self.server.state_dir, "shared-skills.json"), self.server.log)

    def soon(self):
        """Read again sooner than REFRESH_S: AGAIN_S, then twice as long each time in a row it reaches too little
        (a member out of reach for hours isn't asked after every twenty seconds by every host)."""
        wait = min(REFRESH_S, AGAIN_S * 2 ** min(self.misses, 8))
        self.misses += 1
        if wait < REFRESH_S:
            threading.Timer(wait, self.wake.set).start()

    def told(self):
        """What every chat is told as it starts: that there are Shared docs, their pages, and how to read them; None
        while there are none."""
        with self.lock:
            paths = sorted(self.pages)
        if not paths:
            return None
        named = [p[:-3] for p in paths[:TOLD_MAX]]
        more = f" (and {len(paths) - TOLD_MAX} more)" if len(paths) > TOLD_MAX else ""
        return ("There are Shared docs, for every agent on every host. Their pages: "
                + ", ".join(named) + more + ". Read the ones your work touches with mcp__chat__shared_docs (action "
                "read, path e.g. \"" + paths[0] + "\"); list them with action list. Pages with a description in their "
                "header are also your skills. To change one, write it with action write: it's proposed to the person, who "
                "accepts or rejects it.")

    def here(self):
        """Is this host's own the Shared notebook to show and write in: it keeps it, or it's sure none has pages."""
        with self.lock:
            return self.where == self.server.me["id"] or self.where is None and self.none_anywhere

    def listing(self):
        """(host id that keeps it, SESSION, paths) as this host last read them."""
        with self.lock:
            return self.where, self.session, sorted(self.pages)

