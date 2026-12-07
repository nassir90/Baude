"""What a sandbox's daemon left on disk, as files.json lists it: each file's path as a pattern (its folder's
placeholder, <placeholders> for ids, dates and names), its format and, for JSON, its keys."""
import json
import os
import re
import socket
import stat

SKIP_DIRS = {"bin", "logs", "bins", "launchers"}
SEEDED = {"proj/README.md", "proj/notes.txt", "proj/src/main.py", "run.json", ".gitconfig"}
NAMES = [
    (re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"), "<uuid>"),
    (re.compile(r"\b20\d\d-\d\d-\d\d\b"), "<date>"),
    (re.compile(r"\b[0-9a-f]{32}\b"), "<id32>"),
    (re.compile(r"\b[0-9a-f]{16}\b"), "<id>"),
    (re.compile(r"\b[0-9a-f]{12}\b"), "<version>"),
    (re.compile(r"Fixture Bot"), "<bot>"),
    (re.compile(r"\b(alpha|beta)\b"), "<name>"),
]


def _keys(obj):
    """An object's keys as files.json says them: ids and paths as placeholders."""
    out = set()
    for k in obj:
        for rx, ph in NAMES[:5]:
            k = ph if rx.fullmatch(k) else k
        out.add("<path>" if k.startswith(("/", "~")) else k)
    return sorted(out)[:80]


def _format(path):
    try:
        st = os.lstat(path)
    except OSError:
        return "gone", None
    if stat.S_ISSOCK(st.st_mode):
        return "unix socket", None
    if stat.S_ISLNK(st.st_mode):
        return "symlink", None
    try:
        with open(path, "rb") as f:
            head = f.read(1 << 20)
    except OSError:
        return "unreadable", None
    if head.startswith(b"SQLite format 3"):
        return "sqlite", None
    if head.startswith(b"\x89PNG"):
        return "png", None
    if not head:
        return "empty", None
    try:
        text = head.decode()
    except UnicodeDecodeError:
        return "binary", None
    try:
        obj = json.loads(text)
        if not path.endswith(".jsonl"):
            return "json", _keys(obj) if isinstance(obj, dict) else f"json {type(obj).__name__}"
    except ValueError:
        pass
    lines = [ln for ln in text.splitlines() if ln.strip()]
    try:
        objs = [json.loads(ln) for ln in lines]
        if objs and all(isinstance(o, dict) for o in objs):
            return "jsonl", _keys({k: None for o in objs for k in o})
    except ValueError:
        pass
    ext = os.path.splitext(path)[1]
    return {".md": "markdown", ".py": "python script", ".sh": "shell script", ".log": "text log",
            ".lock": "lock file"}.get(ext, "text"), None


def snapshot(sb, state_dirs):
    """{pattern: (format, keys)} of what's under sb's folders now. state_dirs: {daemon name: its --state}."""
    hostname = socket.gethostname()
    roots = [(d, "$STATE") for d in state_dirs.values()] + [
        (sb.xdg["data"], "$DATA"), (sb.xdg["config"], "$CONFIG"), (sb.xdg["cache"], "$CACHE"),
        (sb.xdg["state"], "$XDG_STATE"), (sb.run, "$RUN"), (sb.home, "$HOME")]
    out, taken = {}, set()
    for root, label in roots:
        for dirpath, dirnames, filenames in os.walk(root):
            rel_dir = os.path.relpath(dirpath, root)
            if rel_dir == "." and label == "$HOME":
                dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
            if ".git" in dirnames:
                dirnames.remove(".git")
                if not os.path.exists(os.path.join(dirpath, ".git", "baude-seeded")) and \
                        not (label == "$HOME" and rel_dir == "proj"):
                    filenames = filenames + [".git"]
            for name in filenames:
                if name.startswith(".") and name.endswith(".tmp"):
                    continue
                full = os.path.join(dirpath, name)
                if full in taken:
                    continue
                taken.add(full)
                rel = os.path.normpath(os.path.join(rel_dir, name))
                if label == "$HOME" and (rel in SEEDED or rel.startswith(("proj/.git", ".kube/"))):
                    continue
                pattern = f"{label}/{rel}".replace(hostname, "<hostname>")
                if label == "$HOME" and rel.startswith(".claude/projects/"):
                    pattern = re.sub(r"\.claude/projects/[^/]+", ".claude/projects/<project>", pattern)
                for rx, ph in NAMES:
                    pattern = rx.sub(ph, pattern)
                if name == ".git":
                    out[pattern] = ("git repository", None)
                else:
                    got = _format(full)
                    if got != ("gone", None):
                        out[pattern] = got
            for d in list(dirnames):
                if os.path.join(dirpath, d) in {r for r, _ in roots}:
                    dirnames.remove(d)  # (walked as its own root)
    return out


def merge(observed, snap, case):
    for pattern, (fmt, keys) in snap.items():
        e = observed.setdefault(pattern, {"format": fmt, "by": []})
        if e["format"] != fmt and fmt not in e["format"].split(" or "):
            e["format"] = f"{e['format']} or {fmt}"
        if isinstance(keys, list):
            e["keys"] = sorted(set(e.get("keys") or []) | set(keys))
        elif keys:
            e["keys"] = keys
        if case not in e["by"]:
            e["by"] = sorted(e["by"] + [case])
    return observed
