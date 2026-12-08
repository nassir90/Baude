"""Recorded cases: what's sent to a daemon, what it answers, and how two runs' answers are made comparable.

A case is a JSON file in cases/: {name, setup: [setup names, sandbox.SETUPS], daemons: [names], steps: [...],
files: {...}}. A step is {daemon, conn, send, answers, events, wait}: send is a request as sent; answers are the
messages carrying its req, normalised, in the order they came; events are the messages with no req that came on any
connection meanwhile, normalised, compared as a multiset (match_events); wait is how many answers to wait for (and
an event to wait for: until) before the next step. files is what the daemon left on disk by the case's end
(files_seen.py), compared too (match_files).

Normalising: what differs every run is said as a placeholder, the same value the same placeholder throughout a case,
so it can be sent back (an id a start answered, then sent in input). A placeholder says the shape of what it stands
for, and a value of another shape doesn't match it: $uuid_<n> (a UUID), $hex<len>_<n> (lowercase hex of that
length), $id_<n> (any other value under an id's key: ID_KEYS), $int_<n> (a number a later request sends back:
BIND_KEYS). Ids are bound only from the keys that hold them (and UUIDs, wherever they are); once bound, a value is its
placeholder in any text too. Times are $time only under a time's key (TIME_KEY) and in an epoch's range; the
sandbox's folders are $SB, $RUN and the checkout $CHECKOUT; the machine's names $hostname and the rest. A value the
two recordings of a case disagreed on is a type marker ($string, $int, $number, $bool, $object, $array): any value of
that type matches it; "*" (anything) only where they disagreed on the type too."""
import base64
import json
import os
import re
import secrets
import uuid

UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
HEX = re.compile(r"[0-9a-f]{8,64}")
ISO = re.compile(r"\b20\d\d-\d\d-\d\d[T ]\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:?\d\d)?")
LABEL = re.compile(r"\$(e?)(uuid|hex\d+|id|int)_(\d+)")
BIND_KEYS = {"mtime", "base_mtime"}  # (numbers a later request sends back)
ID_KEYS = {"id", "session", "ask", "stamp", "token", "run", "conn", "span", "parent", "nonce", "key_id", "secret",
           "cli_id", "uuid", "run_id", "request_id", "tool_use_id", "under", "to", "fork_from", "spawned_by"}
TIME_KEY = re.compile(r"^(at|t|ts|time|when|created|said|updated|started|ended|made|since|until|seen|resets|expires|"
                      r"last|next|from|written|modified|began|asked|answered|raised|sent|stopped|archived|deleted|"
                      r"opened|closed|done|due|stamp|clock|resume_at|bot_child_archive_at|newest_at)$|_at$|_time$")
COUNT_KEYS = {"pid", "ppid", "pgid", "port", "elapsed", "took", "duration", "duration_ms", "uptime", "rss", "cpu",
              "size_bytes"}  # (numbers that differ every run: their type kept, $int or $number)
ANY = "*"
MARKERS = {"$string": (str,), "$int": (int,), "$number": (int, float), "$bool": (bool,), "$object": (dict,),
           "$array": (list,), "$null": (type(None),)}
IGNORED_EVENTS = {"ping"}
COALESCED = {"sessions"}  # (a listing of the whole state, sent a moment after changes, several taken as one: how
# many come, and which in-between states they show, depends on timing. Each must be shaped as the recordings' were
# (fits_shape), at least one where they sent one, and no more than they sent; the sessions in it are compared in full
# where an answer gives them: started, attached, subscribe's)
# (fields that differ from run to run though two recordings may agree on them: compared by type only. Exact paths
# from an answer's or event's top, [*] for any index.)
VOLATILE = (".server.health.memory.host", ".server.notes", ".server.edits", ".state.health.memory.host",
            ".session.size", ".session.written", ".session.ended.size", ".sessions[*].size",
            ".sessions[*].written", ".sessions[*].ended.size", ".health.memory.host",
            # (the machine's: its memory, and what its health says of it, a disk nearly full)
            ".server.health.memory.total", ".server.health.items", ".state.health.memory.total",
            ".state.health.items", ".health.memory.total", ".health.items")
VOLATILE_OPS = {"turn_ended": (".size",)}  # (by the message's op: a turn's transcript size in bytes)
TIMED_FILES = ("$STATE/telemetry/memory/", "$STATE/telemetry/metrics/", "$STATE/telemetry/counters/",
               "$STATE/heartbeat.json")  # (written on a timer: there only if the case ran long enough)
_VOLATILE = re.compile("|".join(re.escape(v).replace(r"\[\*\]", r"\[\d+\]") + "$" for v in VOLATILE))


def _kind(value):
    if isinstance(value, bool):
        return "id"
    if isinstance(value, (int, float)):
        return "int"
    if UUID.fullmatch(value):
        return "uuid"
    if HEX.fullmatch(value):
        return f"hex{len(value)}"
    return "id"


def _type(v):
    for name, types in (("$bool", (bool,)), ("$int", (int,)), ("$number", (float,)), ("$string", (str,)),
                        ("$object", (dict,)), ("$array", (list,)), ("$null", (type(None),))):
        if isinstance(v, types):
            return name
    return ANY


class Names:
    """A case's placeholders, both ways: normalise (a value as it was in this run → its placeholder) and denormalise."""

    def __init__(self, paths, exact=None):
        self.paths = sorted(((v, k) for k, v in paths.items() if v), key=lambda p: -len(p[0]))
        self.exact = {v: k for k, v in (exact or {}).items() if v}  # (whole values only: the machine's short name)
        self.ids, self.back = {}, {k: v for k, v in (exact or {}).items() if v}

    def ident(self, value, local=None):
        """value's placeholder: the case's, or (local: an event's own) a new one in local."""
        if value in self.ids:
            return self.ids[value]
        if local is not None:
            if value not in local:
                local[value] = f"$e{_kind(value)}_{len(local) + 1}"
            return local[value]
        label = f"${_kind(value)}_{len(self.ids) + 1}"
        self.ids[value], self.back[label] = label, value
        return label

    def bind(self, v, key=None, local=None, shape=None):
        """The ids in v, from the keys that hold them, bound (before any text's normalised, so one said in a
        message's text before its own field is its placeholder there too). When shape is a recorded value, dict keys
        are walked in shape's order first so placeholder numbering doesn't depend on key order."""
        if isinstance(v, dict):
            if isinstance(shape, dict):
                keys = [k for k in shape if k in v] + sorted(k for k in v if k not in shape)
                for k in keys:
                    self.bind(v[k], k, local, shape.get(k))
            else:
                for k, x in v.items():
                    self.bind(x, k, local)
        elif isinstance(v, list):
            shapes = shape if isinstance(shape, list) else ()
            for i, x in enumerate(v):
                self.bind(x, key, local, shapes[i] if i < len(shapes) else None)
        elif isinstance(v, str) and v and not v.startswith("$") and (key in ID_KEYS or UUID.fullmatch(v)):
            if not any(v == real for real, _label in self.paths):
                self.ident(v, local)
        elif isinstance(v, (int, float)) and not isinstance(v, bool) and key in BIND_KEYS:
            self.ident(v, local)

    def text(self, s, local=None, mint=True):
        if s in self.exact:
            return self.exact[s]
        for real, label in self.paths:
            s = s.replace(real, label)
        known = {**self.ids, **(local or {})}
        if s in known:
            return known[s]
        s = UUID.sub(lambda m: self.ident(m[0], local) if mint else known.get(m[0], m[0]), s)
        for real, label in sorted(known.items(), key=lambda p: -len(str(p[0]))):
            if isinstance(real, str) and len(real) >= 8 and real in s:
                s = s.replace(real, label)
        if mint:
            s = ISO.sub("$date", s)
        return s

    def norm(self, v, key=None, local=None, top=True, shape=None):
        """An answer (or, local given, an event: ids it says first are its own) normalised."""
        if top:
            self.bind(v, key, local, shape)
        if isinstance(v, dict):
            return {k: self.norm(x, k, local, False) for k, x in v.items()}
        if isinstance(v, list):
            return [self.norm(x, key, local, False) for x in v]
        if isinstance(v, bool) or v is None:
            return v
        if isinstance(v, (int, float)):
            if key in BIND_KEYS:
                return self.ident(v, local)
            if key in COUNT_KEYS:
                return "$int" if isinstance(v, int) else "$number"
            if key is not None and TIME_KEY.search(key) and (1.5e9 < v < 2.5e9 or 1.5e12 < v < 2.5e12 or
                                                            1.5e18 < v < 2.5e18):
                return "$time"
            return v
        if isinstance(v, str):
            return self.text(v, local)
        return v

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

    def _mint(self, label):
        m = LABEL.fullmatch(label)
        kind = m[2]
        real = str(uuid.uuid4()) if kind in ("uuid", "id") else secrets.token_hex(int(kind[3:]) // 2 + 1)[
            :int(kind[3:])] if kind.startswith("hex") else secrets.randbelow(1 << 30)
        self.ids[real], self.back[label] = label, real
        return real

    def denorm(self, v):
        if isinstance(v, dict):
            return {k: self.denorm(x) for k, x in v.items()}
        if isinstance(v, list):
            return [self.denorm(x) for x in v]
        if isinstance(v, str) and "$" in v:
            if LABEL.fullmatch(v) and v not in self.back:  # (one the case made up: made up again)
                self._mint(v)
            if v in self.back:
                return self.back[v]
            v = LABEL.sub(lambda m: str(self.back[m[0]]) if m[0] in self.back else m[0], v)
            for real, label in self.paths:
                v = v.replace(label, real)
        return v


def signature(msg):
    """An event's kind: its op, and for a claude event its message's type (and subtype)."""
    sig = msg.get("op", "?") if isinstance(msg, dict) else "?"
    inner = msg.get("msg") if isinstance(msg, dict) else None
    if isinstance(inner, dict) and isinstance(inner.get("type"), str):
        sig += ":" + inner["type"] + (":" + inner["subtype"] if isinstance(inner.get("subtype"), str) else "")
    return sig


def merge(a, b):
    """Two recordings' normalised values as one: where they differ, a type marker (ANY where the types differ)."""
    if a == b:
        return a
    if isinstance(a, dict) and isinstance(b, dict):
        return {k: merge(a[k], b[k]) for k in a} if a.keys() == b.keys() else "$object"
    if isinstance(a, list) and isinstance(b, list):
        return [merge(x, y) for x, y in zip(a, b)] if len(a) == len(b) else "$array"
    if a in MARKERS and b in MARKERS:
        return a if a == b else ANY
    for v in (a, b):
        if isinstance(v, str) and v in MARKERS:
            other = b if v is a else a
            return v if isinstance(other, MARKERS[v]) and not (isinstance(other, bool) and v != "$bool") else ANY
    ta, tb = _type(a), _type(b)
    if ta == tb:
        return ta
    if {ta, tb} == {"$int", "$number"}:
        return "$number"
    return ANY


def _matches_marker(want, got):
    types = MARKERS[want]
    if isinstance(got, bool) and want != "$bool":
        return False
    if isinstance(got, str) and got in MARKERS:  # (a number said as $int by normalising)
        return got == want or (want == "$number" and got == "$int")
    if isinstance(got, str) and got == "$time":
        return want in ("$int", "$number", "$string")
    return isinstance(got, types)


def _parse_json_value(s):
    """Parse s as a JSON object/array (or base64-encoded JSON/JSONL) for structural comparison, or None."""
    if not isinstance(s, str):
        return None
    stripped = s.strip()
    if stripped.startswith(("{", "[")):
        try:
            v = json.loads(stripped)
            if isinstance(v, (dict, list)):
                return v
        except ValueError:
            pass
    return None


def _parse_b64_json(s):
    """Decode base64 s and parse as JSON or JSONL, or None."""
    if not isinstance(s, str) or len(s) < 4:
        return None
    try:
        raw = base64.b64decode(s, validate=True).decode("utf-8")
    except Exception:
        return None
    v = _parse_json_value(raw)
    if v is not None:
        return v
    lines = [ln for ln in raw.splitlines() if ln.strip()]
    if lines:
        try:
            parsed = [json.loads(ln) for ln in lines]
            if all(isinstance(o, dict) for o in parsed):
                return parsed
        except ValueError:
            pass
    return None


def _is_error_text(path, op):
    """Whether path holds free-form error wording (which may differ in phrasing or drop Python exception names)."""
    if op == "error" and path in (".error", ".detail"):
        return True
    if path.endswith(".error") or (op in ("kube_end", "docker_end") and path == ".said"):
        return True
    return False


def diff(want, got, path="", op=None):
    """Where got isn't as want has it: [(path, want, got)].
    Compares parsed values: ignores dict key order, JSON whitespace, error wording and Python type names."""
    if path == "" and isinstance(want, dict):
        op = want.get("op")
    if want == ANY:
        return []
    if _VOLATILE.search(path) or path in VOLATILE_OPS.get(op, ()):
        return [] if _type(want) == _type(got) or want in MARKERS else [(path, f"a {_type(want)}", got)]
    if isinstance(want, str) and want in MARKERS:
        return [] if _matches_marker(want, got) else [(path, f"a {want[1:]}", got)]
    if isinstance(want, dict) and isinstance(got, dict):
        out = []
        for k in sorted(want.keys() | got.keys()):
            if k not in got:
                out.append((f"{path}.{k}", want[k], "(missing)"))
            elif k not in want:
                out.append((f"{path}.{k}", "(absent)", got[k]))
            else:
                out.extend(diff(want[k], got[k], f"{path}.{k}", op))
        return out
    if isinstance(want, list) and isinstance(got, list):
        if len(want) != len(got):
            return [(path, f"{len(want)} items", f"{len(got)} items")]
        return [d for i, (w, g) in enumerate(zip(want, got)) for d in diff(w, g, f"{path}[{i}]", op)]
    if want == got:
        return []
    if isinstance(want, str) and isinstance(got, str):
        if _is_error_text(path, op) and bool(want) == bool(got):
            return []
        if path.endswith(".headers.Content-Length") and want.isdigit() and got.isdigit():
            return []
        pw, pg = _parse_json_value(want), _parse_json_value(got)
        if pw is not None and pg is not None:
            return diff(pw, pg, path, op)
        if path.endswith(".data"):
            bw, bg = _parse_b64_json(want), _parse_b64_json(got)
            if bw is not None and bg is not None:
                return diff(bw, bg, path, op)
    return [(path, want, got)]


def canon(v):
    return json.dumps(v, sort_keys=True)


def merge_events(a, b):
    """Two recordings' events of a step as one: {signature: {count: [least, most], bodies: [...]}}. A kind sent as
    many times in both: its bodies paired, each with the one most like it, and merged; one sent a different number
    of times: every body either sent, as the ones it may be."""
    out = {}
    for sig in sorted({signature(e) for e in a} | {signature(e) for e in b}):
        xs = sorted((e for e in a if signature(e) == sig), key=canon)
        ys = sorted((e for e in b if signature(e) == sig), key=canon)
        if len(xs) == len(ys):
            left, bodies = list(ys), []
            for x in xs:
                y = min(left, key=lambda c: len(diff(x, c)))
                left.remove(y)
                bodies.append(merge(x, y))
            out[sig] = {"count": [len(xs), len(xs)], "bodies": bodies}
        else:
            seen, bodies = set(), []
            for e in xs + ys:
                if canon(e) not in seen:
                    seen.add(canon(e))
                    bodies.append(e)
            out[sig] = {"count": sorted([len(xs), len(ys)]), "bodies": bodies}
    return out


def fits_shape(want, got):
    """Is got shaped as want: the same keys at every level, each leaf of want's type (or null, a field not yet
    filled in, or want null and got any)?"""
    if isinstance(want, dict):
        return isinstance(got, dict) and want.keys() == got.keys() and all(fits_shape(want[k], got[k]) for k in want)
    if isinstance(want, list):
        return isinstance(got, list) and (not want or all(any(fits_shape(w, g) for w in want) for g in got))
    if want is None or got is None or want == ANY:
        return True
    if isinstance(want, str) and want in MARKERS:
        return _matches_marker(want, got) or isinstance(got, str) and want == "$string"
    if isinstance(want, bool) or isinstance(got, bool):
        return isinstance(want, bool) and isinstance(got, bool)
    if isinstance(want, (int, float)):
        return isinstance(got, (int, float)) or got in ("$time", "$int", "$number")
    return isinstance(got, str)


def shape_diff(want, got, path=""):
    """Where got isn't shaped as want (fits_shape): the first such path, or None."""
    if isinstance(want, dict):
        if not isinstance(got, dict):
            return path
        if want.keys() != got.keys():
            return f"{path} keys {sorted(want.keys() ^ got.keys())}"
        return next((d for k in want if (d := shape_diff(want[k], got[k], f"{path}.{k}")) is not None), None)
    if isinstance(want, list):
        if not isinstance(got, list):
            return path
        for i, g in enumerate(got):
            if want and not any(fits_shape(w, g) for w in want):
                return shape_diff(want[0], g, f"{path}[{i}]") or f"{path}[{i}]"
        return None
    return None if fits_shape(want, got) else path


def match_events(want, got):
    """A step's events against its recording's (merge_events): (missing: [(signature, body)], extra: [event])."""
    missing, extra = [], []
    for sig in sorted(set(want) | {signature(e) for e in got}):
        w = want.get(sig, {"count": [0, 0], "bodies": []})
        g = [e for e in got if signature(e) == sig]
        least, most = w["count"]
        if sig in COALESCED:
            least = min(least, 1)
        if least == most and sig not in COALESCED:  # (one-to-one)
            left = list(w["bodies"])
            for e in g:
                hit = next((b for b in left if not diff(b, e)), None)
                if hit is None:
                    extra.append(e)
                else:
                    left.remove(hit)
            missing.extend((sig, b) for b in left)
        elif sig in COALESCED:  # (each shaped as theirs, one at least: the Python daemon itself sometimes sends the
            # same listing twice in a row as a turn starts, so a repeat isn't counted against a daemon)
            fits = [e for e in g if any(fits_shape(b, e) for b in w["bodies"])]
            extra.extend(e for e in g if e not in fits)
            if least and not fits:
                missing.append((sig, w["bodies"][0]))
        else:  # (as many as the recordings sent, at least and at most, each one of theirs)
            fits = [e for e in g if any(not diff(b, e) for b in w["bodies"])]
            extra.extend(e for e in g if e not in fits)
            extra.extend(fits[most:])
            missing.extend((sig, w["bodies"][0]) for _ in range(least - min(len(fits), most)))
    return missing, extra


def match_files(want, got):
    """What the daemon left on disk against the recording's: [(path, want, got)]."""
    out = []
    got = {p: {"format": f, "keys": k} for p, (f, k) in got.items()}
    for pattern in sorted(set(want) | set(got)):
        w, g = want.get(pattern), got.get(pattern)
        if g is None:
            if w.get("required", True) and not pattern.startswith(TIMED_FILES):
                out.append((pattern, w["format"], "(not written)"))
            continue
        if w is None:
            if not pattern.startswith(TIMED_FILES):
                out.append((pattern, "(not written)", g["format"]))
            continue
        if g["format"] not in w["format"].split(" or "):
            out.append((pattern, w["format"], g["format"]))
        if isinstance(w.get("keys"), list) or isinstance(g.get("keys"), list):
            have = set(g.get("keys") or [])
            allowed, needed = set(w.get("keys") or []), set(w.get("keys_required", w.get("keys")) or [])
            for k in sorted(have - allowed):
                out.append((f"{pattern} key {k}", "(absent)", "(present)"))
            for k in sorted(needed - have):
                out.append((f"{pattern} key {k}", "(present)", "(missing)"))
    return out


def merge_files(a, b):
    """Two recordings' files ({pattern: (format, keys)}) as one: {pattern: {format, keys, keys_required?,
    required}}."""
    out = {}
    for pattern in sorted(set(a) | set(b)):
        x, y = a.get(pattern), b.get(pattern)
        fmts = sorted({f for f in (x and x[0], y and y[0]) if f})
        keys = [k for k in (x and x[1], y and y[1]) if isinstance(k, list)]
        e = {"format": " or ".join(fmts), "required": x is not None and y is not None}
        if keys:
            e["keys"] = sorted(set().union(*keys))
            need = sorted(set(keys[0]).intersection(*keys)) if len(keys) == 2 and e["required"] else e["keys"]
            if need != e["keys"]:
                e["keys_required"] = need
        else:
            k = (x and x[1]) or (y and y[1])
            if k:
                e["keys"] = k
        out[pattern] = e
    return out


def load(path):
    with open(path) as f:
        return json.load(f)


def save(path, case):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        json.dump(case, f, indent=1, sort_keys=False)
        f.write("\n")
