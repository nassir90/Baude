"""Shared: the docs and skills every agent on every host is told of (BaudeInternal#448). They're a notebook kept by a
Bot called Librarian, on whichever host of the mesh it lives: its docs, as Record shows any Bot's. Each host keeps a
copy of its pages (refreshed every REFRESH_S, and as the Librarian's docs here change), tells every chat it starts
what pages there are (told), and writes each skill page out for Claude and Codex (export).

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

LIBRARIAN = "Librarian"
NOTEBOOK = "Shared"  # (the Librarian's docs as Record lists them: among the notebooks, not the Bots)
REFRESH_S = 300
AGAIN_S = 20  # (nothing reached: read again this soon)
LOOK_EVERY = 6  # (the Librarian looked for again every this many refreshes, in case it's moved)
MARK = ".baude-shared"  # (in each skill folder written: what may be written over and taken away)
PAGES_MAX = 400  # (pages read at most: a notebook that's grown past it is listed, its last pages left out)
TOLD_MAX = 60  # (pages named to a chat at most: the rest are listed by shared_docs)


def is_librarian(meta):
    """Is a session's meta the Librarian Bot's (its name, its case aside)."""
    bot = (meta or {}).get("bot") or {}
    return (bot.get("name") or "").strip().casefold() == LIBRARIAN.casefold()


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
    """This host's copy of the Shared notebook (server: the Server it's in): where the Librarian is, its pages."""

    def __init__(self, server):
        self.server = server
        self.lock = threading.Lock()
        self.wake = threading.Event()
        self.pages, self.where, self.session = {}, None, None  # ({path: text}; the Librarian's host id and session)
        self.refreshes, self.reading = 0, threading.Lock()

    def start(self):
        threading.Thread(target=self._loop, daemon=True, name="shared").start()

    def poke(self):
        """Read again soon (the Librarian's docs here changed)."""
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
        """((host id, session id) of the Librarian: this host's first, else the nearest member's that has one, or
        None; whether that's sure: every member answered, and the mesh is linked)."""
        server = self.server
        with server.lock:
            here = next((s.id for s in server.sessions.values() if is_librarian(s.meta) and
                         not s.meta.get("archived")), None)
        if here is not None:
            return (server.me["id"], here), True
        with server.mesh.lock:
            members = sorted(server.mesh.hops, key=lambda m: (server.mesh.hops[m], m))  # (the nearest first)
        sure = bool(members) or not server.mesh.outs  # (no members yet, links to make: not linked yet)
        for member in members:
            if member == server.me["id"]:
                continue
            try:
                listed = self._ask(member, {"op": "subscribe", "archived": False}).get("sessions") or []
            except (OSError, ValueError):
                sure = False
                continue
            found = next((s["id"] for s in listed if s.get("bot") and not s.get("archived") and
                          (s["bot"].get("name") or "").strip().casefold() == LIBRARIAN.casefold()), None)
            if found:
                return (member, found), True
        return None, sure

    def _ask(self, member, msg, timeout=10):
        """One request to member's host process, its answer (an error's: ValueError)."""
        ch, _info = self.server.mesh.channel(member, timeout=timeout)
        try:
            ch.sock.settimeout(timeout)
            ch.send({**msg, "req": 1})
            while (got := ch.reply()) is not None:
                if got.get("req") == 1:
                    if got.get("op") == "error":
                        raise ValueError(got.get("error") or "refused")
                    return got
            raise OSError("lost the connection to its host before it answered")
        finally:
            ch.close()

    def docs(self, where, sid, action, path=None):
        """bot_docs on the Librarian, on its host; here, its files read as they are (bot_docs would version them with
        git each time, which a write's git may be doing at the same moment)."""
        if where == self.server.me["id"]:
            return self._local(sid, action, path)
        return self._ask(where, {"op": "bot_docs", "session": sid, "action": action, **({"path": path} if path else {})})

    def _local(self, sid, action, path):
        from baudelib import docsreview
        from baudelib.serverstate import bot_dir
        with self.server.lock:
            s = self.server.sessions.get(sid)
            meta = dict(s.meta) if s is not None else None
        if meta is None or not meta.get("bot"):
            raise ValueError("the Librarian isn't here any more")
        docs = os.path.join(bot_dir(self.server.state_dir, meta), "docs")
        if action == "list":
            entries = []
            for root, dirs, files in os.walk(docs, followlinks=False):
                dirs[:] = sorted(d for d in dirs if not os.path.islink(os.path.join(root, d)))
                for name in sorted(files):
                    full = os.path.join(root, name)
                    if not os.path.islink(full):
                        entries.append({"path": os.path.relpath(full, docs).replace(os.sep, "/"), "directory": False})
            return {"entries": entries}
        return {"path": path, "text": docsreview.doc_path(docs, path).read_text(encoding="utf-8")}

    def refresh(self):
        """The Librarian found (where it was last, else looked for again: every LOOK_EVERY refreshes too), its pages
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
                if sure:  # (every member answered, and none has a Librarian: there are no Shared docs)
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
        for path in entries[:PAGES_MAX]:
            try:
                pages[path] = self.docs(*found, "read", path).get("text") or ""
            except (OSError, ValueError):
                if path not in before:
                    return self.soon()
                pages[path] = before[path]
        self.keep(pages, found)

    def keep(self, pages, found):
        with self.lock:
            self.pages = pages
            self.where, self.session = found if found is not None else (None, None)
        export(skills(pages), targets(), os.path.join(self.server.state_dir, "shared-skills.json"), self.server.log)

    def soon(self):
        """Read again in AGAIN_S, not REFRESH_S."""
        threading.Timer(AGAIN_S, self.wake.set).start()

    def told(self):
        """What every chat is told as it starts: that there are Shared docs, their pages, and how to read them; None
        while there are none."""
        with self.lock:
            paths = sorted(self.pages)
        if not paths:
            return None
        named = [p[:-3] for p in paths[:TOLD_MAX]]
        more = f" (and {len(paths) - TOLD_MAX} more)" if len(paths) > TOLD_MAX else ""
        return ("There are Shared docs, for every agent on every host, kept by the Bot Librarian. Their pages: "
                + ", ".join(named) + more + ". Read the ones your work touches with mcp__chat__shared_docs (action "
                "read, path e.g. \"" + paths[0] + "\"); list them with action list. Pages with a description in their "
                "header are also your skills. To change one, tell the person: the Librarian proposes edits, they "
                "accept them.")

    def listing(self):
        """(host id, session id, paths) as this host last read them."""
        with self.lock:
            return self.where, self.session, sorted(self.pages)

