"""Recorded cases: what's sent to a daemon, what it answers, and how two runs' answers are made comparable.

A case is a JSON file in cases/: {name, setup: [setup names, sandbox.SETUPS], daemons: [names], steps: [...],
events: {required, seen}}. A step is {daemon, conn, send, answers, wait}: send is a request as sent, normalised;
answers are the messages carrying its req, normalised, in the order they came; wait is how many answers to wait for
(and an event to wait for: until) before the next step. Messages without a req (events) are compared as signatures
(op, and a claude event's message type): those every recording saw are required, any never recorded are reported.

Normalising: what differs every run is said as a placeholder, the same value the same placeholder throughout a case,
so it can be sent back (an id a start answered, then sent in input): ids (UUIDs, hex ids, tokens) as $id<n> in the
order they're first seen; the sandbox's folders as $SB, $RUN and the checkout as $CHECKOUT; times as $time; pids as
$pid. A value two recordings of a case disagreed on is "*" in the case: anything matches it."""
import json
import os
import re
import uuid

UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
HEXID = re.compile(r"\b[0-9a-f]{16,64}\b")
ISO = re.compile(r"\b20\d\d-\d\d-\d\d[T ]\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:?\d\d)?")
CLOCK = re.compile(r"\b\d\d?:\d\d(:\d\d)?\b")
BIND_KEYS = {"mtime", "base_mtime"}  # (numbers a later request sends back: placeholders, not $time)
ID_KEYS = {"stamp", "token", "run", "conn", "span", "parent", "nonce", "key_id", "secret", "cli_id", "uuid", "run_id"}
TIME_KEYS = {"pid", "ppid", "port", "elapsed", "ms", "took", "duration", "duration_ms", "uptime", "rss", "cpu",
             "size_bytes"}
ANY = "*"
IGNORED_EVENTS = {"ping"}


class Names:
    """A case's placeholders, both ways: normalise (a value as it was in this run → its placeholder) and denormalise."""

    def __init__(self, paths, exact=None):
        self.paths = sorted(((v, k) for k, v in paths.items() if v), key=lambda p: -len(p[0]))
        self.exact = {v: k for k, v in (exact or {}).items() if v}  # (whole values only: the machine's short name)
        self.ids, self.back = {}, {k: v for k, v in (exact or {}).items() if v}

    def ident(self, value):
        if value not in self.ids:
            label = f"$id{len(self.ids) + 1}"
            self.ids[value], self.back[label] = label, value
        return self.ids[value]

    def text(self, s, mint=True):
        if s in self.exact:
            return self.exact[s]
        for real, label in self.paths:
            s = s.replace(real, label)
        known = (lambda m: self.ident(m[0])) if mint else (lambda m: self.ids.get(m[0], m[0]))
        s = UUID.sub(known, s)
        s = HEXID.sub(lambda m: known(m) if not m[0].isdigit() else m[0], s)
        if mint:
            s = ISO.sub("$date", s)
        return s

    def norm_send(self, v):
        """A request as sent, normalised only as far as it can be sent back: ids and values already seen in answers
        as their placeholders, the sandbox's paths as theirs; everything else as it was."""
        if isinstance(v, dict):
            return {k: self.norm_send(x) for k, x in v.items()}
        if isinstance(v, list):
            return [self.norm_send(x) for x in v]
        if isinstance(v, bool) or v is None:
            return v
        if isinstance(v, (int, float)):
            return self.ids.get(v, v)
        if isinstance(v, str):
            return self.ids[v] if v in self.ids else self.text(v, mint=False)
        return v

    def norm(self, v, key=None):
        if isinstance(v, dict):
            return {k: self.norm(x, k) for k, x in v.items()}
        if isinstance(v, list):
            return [self.norm(x, key) for x in v]
        if isinstance(v, bool) or v is None:
            return v
        if isinstance(v, (int, float)):
            if key in BIND_KEYS:
                return self.ident(v)
            if 1.5e18 < v < 2.5e18:
                return "$time"
            if key in TIME_KEYS or 1.5e9 < v < 2.5e9 or 1.5e12 < v < 2.5e12:
                return "$time" if key not in TIME_KEYS else f"${key}"
            return v
        if isinstance(v, str):
            if (key in ID_KEYS or key == "id") and v and not v.startswith("$"):
                return self.ident(v)
            return self.text(v)
        return v

    def denorm(self, v):
        if isinstance(v, dict):
            return {k: self.denorm(x) for k, x in v.items()}
        if isinstance(v, list):
            return [self.denorm(x) for x in v]
        if isinstance(v, str) and "$" in v:
            if re.fullmatch(r"\$id\d+", v) and v not in self.back:  # (one the case made up: made up again)
                real = str(uuid.uuid4())
                self.ids[real], self.back[v] = v, real
            if v in self.back:
                return self.back[v]
            for label, real in self.back.items():
                v = re.sub(re.escape(label) + r"(?!\d)", lambda _m: str(real), v)
            for real, label in self.paths:
                v = v.replace(label, real)
        return v


def signature(msg):
    """An event as compared: its op, and for a claude event its message's type (and subtype)."""
    sig = msg.get("op", "?")
    inner = msg.get("msg") or msg.get("message") or msg.get("event")
    if isinstance(inner, dict) and isinstance(inner.get("type"), str):
        sig += ":" + inner["type"] + (":" + inner["subtype"] if isinstance(inner.get("subtype"), str) else "")
    return sig


def merge(a, b):
    """Two recordings' normalised values as one: where they differ, ANY."""
    if isinstance(a, dict) and isinstance(b, dict) and a.keys() == b.keys():
        return {k: merge(a[k], b[k]) for k in a}
    if isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        return [merge(x, y) for x, y in zip(a, b)]
    return a if a == b else ANY


VOLATILE = (".health.memory.host", ".server.notes", ".server.edits", ".session.size", ".session.written",
            ".session.ended.size")  # (what differs from run to run though two recordings may agree on it: a
# process's memory, a stamp of files another process may be writing, a transcript's length in bytes)


def diff(want, got, path=""):
    """Where got isn't as want has it (ANY matching anything): [(path, want, got)]."""
    if want == ANY or path.endswith(VOLATILE):
        return []
    if isinstance(want, dict) and isinstance(got, dict):
        out = []
        for k in sorted(want.keys() | got.keys()):
            if k not in got:
                out.append((f"{path}.{k}", want[k], "(missing)"))
            elif k not in want:
                out.append((f"{path}.{k}", "(absent)", got[k]))
            else:
                out.extend(diff(want[k], got[k], f"{path}.{k}"))
        return out
    if isinstance(want, list) and isinstance(got, list):
        if len(want) != len(got):
            return [(path, f"{len(want)} items", f"{len(got)} items")]
        return [d for i, (w, g) in enumerate(zip(want, got)) for d in diff(w, g, f"{path}[{i}]")]
    return [] if want == got else [(path, want, got)]


def load(path):
    with open(path) as f:
        return json.load(f)


def save(path, case):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        json.dump(case, f, indent=1, sort_keys=False)
        f.write("\n")
