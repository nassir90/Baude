#!/usr/bin/env python3
"""The daemon's contract as data, made from the schema, the code and the recorded cases:

  inventory.json  every request a daemon takes (its fields, the answers it was seen to give, where the code handles
                  it), every reply, event and frame, the error codes, the protocol's constants
  files.json      every file the daemon reads or writes under its state, data, config, cache and runtime folders:
                  where the code names it, and, for those the recordings saw, its format and shape

    python3 rust/contract/inventory.py           # both written
    python3 rust/contract/inventory.py --check   # exit 1 if either isn't as it would be written now, or the code
                                                 # and the schema disagree (an op the code compares that the schema
                                                 # hasn't, a request no daemon module names, an error code the
                                                 # schema's Error hasn't, an answer the cases saw that's no message)

The recordings' part (answers seen, files seen) comes from cases/*.json and cases/_files.json, which record.py
writes; the rest is read from the code each time, so a request, a field or a file added there shows here once this
is run again, and --check fails until it is."""
import argparse
import collections
import glob
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, ROOT)
from baudelib import access, emissiontools, multiplexlink, notes, wire  # noqa: E402

INVENTORY = os.path.join(HERE, "inventory.json")
FILES = os.path.join(HERE, "files.json")
OBSERVED = os.path.join(HERE, "cases", "_files.json")
# (the daemon's code: what baude_headless.py serve runs; the heads' own client code and the task SDK aren't it)
NOT_DAEMON = {"baudelib/client.py", "baudelib/tasksdk.py", "baudelib/menubar.py", "baudelib/notifier.py",
              "baudelib/phonebrowser.py"}
COMPARED = re.compile(r"""\bop\s*(?:==|!=)\s*["']([a-z_]+)["']|\bop\s+(?:not\s+)?in\s+\(([^)]*)\)""")
DIR_CALL = re.compile(r"(?:state_dir|data_dir|config_dir|cache_dir|runtime_dir)\(([^()]*)\)")
JOIN = re.compile(r"os\.path\.join\(\s*(self\.(?:state_dir|dir|root|folder|state)|state_dir|state|root|folder|base)"
                  r"\s*,\s*([^)]*)\)")
LITERAL = re.compile(r"""f?"([^"]+)"|f?'([^']+)'""")


def daemon_modules():
    out = sorted(glob.glob(os.path.join(ROOT, "baudelib", "*.py"))) + [os.path.join(ROOT, "baude_headless.py")]
    return [p for p in out if os.path.relpath(p, ROOT) not in NOT_DAEMON]


def _types(schema):
    if "$ref" in schema:
        return [schema["$ref"].removesuffix(".json")]
    if "anyOf" in schema:
        return sorted({t for s in schema["anyOf"] for t in _types(s)})
    if "enum" in schema:
        return sorted({type(v).__name__.replace("str", "string").replace("NoneType", "null") for v in schema["enum"]})
    if "const" in schema:
        return ["const"]
    t = schema.get("type", "any")
    return t if isinstance(t, list) else [t]


def _fields(d):
    req = set(d.get("required") or ())
    out = []
    for name, p in d.get("properties", {}).items():
        f = {"name": name, "types": _types(p), "required": name in req}
        if "enum" in p:
            f["enum"] = p["enum"]
        out.append(f)
    return out


def _first_sentence(text):
    text = (text or "").strip()
    m = re.match(r"(.+?[.:])(\s|$)", text)
    return (m[1] if m else text)[:240]


def recorded():
    """[(case name, step)] of every recorded case."""
    out = []
    for path in sorted(glob.glob(os.path.join(HERE, "cases", "*.json"))):
        if os.path.basename(path).startswith("_"):
            continue
        with open(path) as f:
            case = json.load(f)
        out.extend((case["name"], s) for s in case["steps"])
    return out


def scan_code():
    """(literal → [file:line] for each string in a daemon module, ops compared → [file:line])."""
    literals, compared = collections.defaultdict(set), collections.defaultdict(set)
    for path in daemon_modules():
        rel = os.path.relpath(path, ROOT)
        with open(path) as f:
            for i, line in enumerate(f, 1):
                for m in re.finditer(r"""["']([a-z][a-z_]*)["']""", line):
                    literals[m[1]].add(rel)
                for m in COMPARED.finditer(line):
                    ops = [m[1]] if m[1] else re.findall(r"""["']([a-z_]+)["']""", m[2] or "")
                    for op in ops:
                        compared[op].add(f"{rel}:{i}")
    return literals, compared


def build_inventory(problems):
    literals, compared = scan_code()
    steps = recorded()
    answers, cases_of, codes_seen = collections.defaultdict(set), collections.defaultdict(set), set()
    for name, step in steps:
        op = step["send"].get("op")
        for a in step["answers"]:
            if isinstance(a, dict) and isinstance(a.get("op"), str):
                answers[op].add(a["op"])
                if isinstance(a.get("code"), str) and a.get("op") == "error":
                    codes_seen.add(a["code"])
        cases_of[op].add(name)
    by_kind = collections.defaultdict(list)
    ops_known = set()
    for name in sorted(wire.MESSAGES):
        d, kind = wire.DEFS[name], wire.KIND[name]
        op = d["properties"]["op"]["const"]
        ops_known.add(op)
        entry = {"op": op, "type": name, "schema": f"schema/types/{name}.{kind}.json",
                 "about": _first_sentence(d.get("description")), "fields": _fields(d)}
        if kind == "request":
            entry["handled_in"] = sorted(literals.get(op, ()))
            entry["answers_seen"] = sorted(answers.get(op, ()))
            entry["cases"] = sorted(cases_of.get(op, ()))
            if not entry["handled_in"]:
                problems.append(f"request {op}: no daemon module names it")
        by_kind[kind].append(entry)
    tables = {
        "multiplex_call": {"about": "multiplex's call.op: a Bot's terminal tools (baudelib/multiplexlink.py OPS)",
                           "ops": list(multiplexlink.OPS)},
        "emission_host_call": {"about": "emission's call.op from a Bot's tools (emissiontools.HOST_OPS)",
                               "ops": sorted(emissiontools.HOST_OPS)},
        "emission_pane_call": {"about": "emission's call.op from a Browser pane's own (emissiontools.PANE_OPS)",
                               "ops": sorted(emissiontools.PANE_OPS)},
        "notebook_edits": {"about": "the notebook edit requests and what each does (notes.EDIT_OPS)",
                           "ops": dict(notes.EDIT_OPS)},
    }
    inner = {op for t in tables.values() for op in t["ops"]}
    for entry in by_kind["request"]:
        rule = access.OPS.get(entry["op"])
        entry["access"] = rule if isinstance(rule, str) or rule is None else "by its fields"
        if entry["op"] in access.FOUND:
            entry["access"] = "as the chat's found (its own rules first)"
        elif entry["op"] in access.CHATLESS:
            entry["access"] = "manage, no chat"
    for op, where in sorted(compared.items()):
        if op not in ops_known and op not in inner and not op.startswith("_"):
            problems.append(f"op {op!r} compared at {sorted(where)[0]}, but no message in schema/types has it")
    for req_op, seen in sorted(answers.items()):
        for a in seen:
            if a not in ops_known:
                problems.append(f"a case's {req_op} was answered {a!r}, which is no message in schema/types")
    error = wire.DEFS["Error"]["properties"]["code"]
    codes = list(error.get("enum") or [])
    for c in sorted(set(wire.SAID) | codes_seen | _code_literals()):
        if c not in codes:
            problems.append(f"error code {c!r} isn't in schema/types/Error.reply.json")
    return {
        "about": "Made by rust/contract/inventory.py from schema/, the daemon's code and the recorded cases: don't "
                 "edit by hand.",
        "version": wire.VERSION,
        "framing": "One JSON object a line (UTF-8, ending in a newline) each way, on a Unix socket (or ssh's stdin "
                   "and stdout through baude-headless connect). Each end pings at least every PING_S seconds; one "
                   "silent for SILENT_S is taken for gone. A request carries a req of the client's pick, and every "
                   "answer to it carries it back; events carry none.",
        "counts": {{"reply": "replies"}.get(k, k + "s"): len(v) for k, v in sorted(by_kind.items())},
        "requests": by_kind["request"],
        "replies": by_kind["reply"],
        "events": by_kind["event"],
        "frames": by_kind["frame"],
        "op_tables": tables,
        "access_capabilities": list(access.RULES),
        "errors": [{"code": c, "says": wire.SAID.get(c), "seen": c in codes_seen} for c in codes],
        "error_reply": {"fields": _fields(wire.DEFS["Error"])},
        "constants": {k: v["const"] for k, v in sorted(wire.VARIABLES.items())},
    }


def _code_literals():
    out = set()
    for path in daemon_modules():
        with open(path) as f:
            out.update(re.findall(r"""code=["']([a-z_]+)["']""", f.read()))
    return out


def scan_files():
    """Each file or folder name the daemon's code joins onto one of its folders: {name: [file:line]}."""
    found = collections.defaultdict(set)
    for path in daemon_modules():
        rel = os.path.relpath(path, ROOT)
        with open(path) as f:
            for i, line in enumerate(f, 1):
                for m in list(DIR_CALL.finditer(line)) + list(JOIN.finditer(line)):
                    args = m[1] if m.re is DIR_CALL else m[2]
                    lits = [a or b for a, b in LITERAL.findall(args)]
                    if lits:
                        found[" / ".join(lits)].add(f"{rel}:{i}")
    return found


def build_files():
    observed = {}
    if os.path.exists(OBSERVED):
        with open(OBSERVED) as f:
            observed = json.load(f)
    static = scan_files()
    entries = []
    for pattern, info in sorted(observed.items()):
        named = sorted({w for name, where in static.items() for w in where
                        if any(part.split("{")[0] and part.split("{")[0] in pattern for part in name.split(" / "))})
        entries.append({"path": pattern, **info, "named_at": named[:6]})
    seen_text = " ".join(observed)
    for name, where in sorted(static.items()):
        parts = [p.split("{")[0].strip(" /.") for p in name.split(" / ")]
        if any(p and p in seen_text for p in parts):
            continue
        entries.append({"path": name, "format": "not seen in the recordings", "named_at": sorted(where)[:6]})
    return {
        "about": "Made by rust/contract/inventory.py: the files a daemon reads and writes. path is relative to the "
                 "sandbox's folders ($STATE: --state; $DATA, $CONFIG, $CACHE: the XDG folders; $RUN: the runtime "
                 "folder; $HOME), <placeholders> for what differs (a session's id, a run's, a date); format and "
                 "keys are as the recordings saw them, by: the cases that wrote it. Names the code joins onto a "
                 "folder that no recording wrote are listed by their code, format \"not seen in the recordings\".",
        "files": entries,
    }


def dumps(obj):
    return json.dumps(obj, indent=1, ensure_ascii=False) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    problems = []
    outputs = {INVENTORY: dumps(build_inventory(problems)), FILES: dumps(build_files())}
    stale = []
    for path, text in outputs.items():
        if args.check:
            try:
                with open(path) as f:
                    if f.read() != text:
                        stale.append(os.path.relpath(path, ROOT))
            except OSError:
                stale.append(os.path.relpath(path, ROOT))
        else:
            with open(path, "w") as f:
                f.write(text)
    for p in problems:
        print(f"inventory: {p}", file=sys.stderr)
    for s in stale:
        print(f"inventory: {s} isn't as the code and cases make it now: run rust/contract/inventory.py",
              file=sys.stderr)
    if not args.check:
        inv = json.loads(outputs[INVENTORY])
        print(f"{inv['counts']}; {len(json.loads(outputs[FILES])['files'])} files")
    return 1 if problems or stale else 0


if __name__ == "__main__":
    sys.exit(main())
