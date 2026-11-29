"""Accepted copies of a Bot's docs, beside its memory's (its Home's): memory.seen.md."""
import hashlib
import json
import os
from pathlib import Path
import tempfile

from baudelib import wording

MEMORY = "Home.md"  # (a Bot's memory: its docs' Home, the page every Record notebook has: recordstore.HOME)
OLD_MEMORY = "memory.md"  # (where it was till then: folded into Home as it's next seen, fold_memory)
MAX_BYTES = 1 << 20


def doc_path(docs, name):
    if not isinstance(name, str) or not name or "\\" in name or any(p in ("", ".", "..") for p in name.split("/")):
        raise ValueError("invalid Bot doc path")
    path = Path(docs, name)
    if not path.resolve().is_relative_to(Path(docs).resolve()):
        raise ValueError("Bot doc path leaves docs")
    if path.is_symlink():
        raise ValueError("Bot doc cannot be a link")
    return path


def text_at(path):
    try:
        with path.open(encoding="utf-8") as f:
            return f.read()
    except FileNotFoundError:
        return None


def write_doc(path, text):
    if not isinstance(text, str) or len(text.encode("utf-8")) > MAX_BYTES:
        raise ValueError("Bot doc text must be at most 1 MiB")
    replace_text(path, text)


def replace_text(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                     prefix=".doc-", delete=False) as f:
        f.write(text)
    try:
        os.replace(f.name, path)
    finally:
        Path(f.name).unlink(missing_ok=True)


def fold_memory(old, home):
    """A Bot's memory where it was (old: its docs' memory.md, or its folder's, older still) folded into its Home and
    taken away: Home becomes it if Home's blank, or is it, a blank line, then what Home had. Whether it did."""
    if not old.is_file() or old.is_symlink() or home.is_symlink():
        return False
    text, kept = old.read_text(encoding="utf-8"), text_at(home) or ""
    if kept.strip() and text.strip() and kept.strip() != text.strip():
        replace_text(home, text.rstrip("\n") + "\n\n" + kept)
    elif not kept.strip():
        replace_text(home, text)
    old.unlink()
    snapshot = home.parent.parent / "docs.seen.json"  # (Home's reviewed against memory.seen.md now, as the memory was)
    try:
        with snapshot.open(encoding="utf-8") as f:
            seen = json.load(f)
        if not snapshot.is_symlink() and (MEMORY in seen or OLD_MEMORY in seen):
            replace_text(snapshot, json.dumps({k: v for k, v in seen.items() if k not in (MEMORY, OLD_MEMORY)},
                                              ensure_ascii=False))
    except (FileNotFoundError, ValueError):
        pass
    return True


class Review:
    """The current files and their accepted copies. An unambiguous rename keeps its page as one change."""

    def __init__(self, docs):
        self.docs = Path(docs)
        self.snapshot = self.docs.parent / "docs.seen.json"
        self.current, self.skipped = {}, set()
        for root, dirs, files in os.walk(docs, followlinks=False):
            dirs[:] = [d for d in dirs if not Path(root, d).is_symlink()]
            for file in files:
                path = Path(root, file)
                name = path.relative_to(self.docs).as_posix()
                if name in (MEMORY, OLD_MEMORY) or not file.endswith(".md") or path.is_symlink() or not path.is_file():
                    continue
                try:
                    if path.stat().st_size > MAX_BYTES:
                        self.skipped.add(name)
                    elif (text := text_at(path)) is not None:
                        self.current[name] = text
                except FileNotFoundError:
                    continue
                except UnicodeDecodeError:
                    self.skipped.add(name)
        if self.snapshot.is_symlink():
            raise ValueError("Bot docs snapshot cannot be a link")
        try:
            with self.snapshot.open(encoding="utf-8") as f:
                self.seen = json.load(f)
        except FileNotFoundError:
            self.seen = self.current.copy()
            self.save()

        added = self.current.keys() - self.seen.keys()
        removed = self.seen.keys() - self.current.keys() - self.skipped
        old_paths, new_paths = {}, {}
        for name in removed:
            old_paths.setdefault(self.seen[name], []).append(name)
        for name in added:
            new_paths.setdefault(self.current[name], []).append(name)
        self.moves = {paths[0]: old_paths[text][0] for text, paths in new_paths.items()
                      if len(paths) == 1 and len(old_paths.get(text, ())) == 1}
        self.moved_from = set(self.moves.values())

    def save(self):
        replace_text(self.snapshot, json.dumps(self.seen, ensure_ascii=False))

    def changes(self):
        out = {}
        for name in sorted(self.current.keys() | self.seen.keys()):
            if name in self.moved_from or name in self.skipped:
                continue
            if name in self.moves:
                out[name] = "moved"
            elif name not in self.seen:
                out[name] = "added"
            elif name not in self.current:
                out[name] = "removed"
            elif self.current[name] != self.seen[name]:
                out[name] = "edited"
        memory = text_at(self.docs / MEMORY)
        seen = text_at(self.docs.parent / "memory.seen.md")
        if seen is not None and memory != seen:
            out[MEMORY] = "edited"
        return out

    def read(self, name, path):
        source = self.moves.get(name)
        text = text_at(path)
        seen = self.seen.get(source or name)
        if name in self.skipped:
            return {"path": name, "text": text or ""}
        kind = ("moved" if source else "removed" if text is None and seen is not None else
                "added" if text is not None and seen is None else "edited" if text != seen else None)
        encoded = json.dumps([name, text, seen, source, name in self.moved_from]).encode()
        return {"path": name, "text": text or "", "seen": seen or "",
                "change": kind, "from": source, "revision": hashlib.sha256(encoded).hexdigest()}

    def decide(self, msg, name, path):
        before = self.read(name, path)
        if not msg.get("revision") or msg["revision"] != before.get("revision") or name in self.moved_from:
            raise ValueError(wording.say("host_errors.doc_changed"))
        kind, decision = before["change"], msg.get("decision")
        source = before["from"]
        if isinstance(decision, bool) and kind in ("added", "removed", "moved"):
            if kind == "added":
                if decision:
                    self.seen[name] = before["text"]
                else:
                    path.unlink()
            elif kind == "removed":
                if decision:
                    self.seen.pop(name)
                else:
                    write_doc(path, before["seen"])
            elif decision:
                self.seen[name] = self.seen.pop(source)
            else:
                old_path = doc_path(self.docs, source)
                old_path.parent.mkdir(parents=True, exist_ok=True)
                if os.path.lexists(old_path):
                    raise ValueError(wording.say("host_errors.doc_changed"))
                os.replace(path, old_path)
        elif kind in (None, "edited"):
            text, seen = msg.get("text"), msg.get("seen")
            if not isinstance(seen, str) or len(seen.encode("utf-8")) > MAX_BYTES:
                raise ValueError("Bot doc text must be at most 1 MiB")
            if text != before["text"] or not path.is_file():
                write_doc(path, text)
            self.seen[name] = seen
        else:
            raise ValueError(wording.say("host_errors.doc_changed"))
        self.save()
        return Review(self.docs).read(name, path)
