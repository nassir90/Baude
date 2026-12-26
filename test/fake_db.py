"""What the made-up databases in fake_docker.py's containers and fake_kubectl.py's pods answer: `psql` for the ones of Postgres, `arangosh`
for the graph's. Only the questions Baude's host asks are known."""
import json, re, sys

INT, TEXT, TIME, BOOL, JSON = "integer", "text", "timestamp with time zone", "boolean", "jsonb"
# a table: its kind, how many rows, its columns (name, type, null, key: "" / "pk" / "table.column")
HARBOUR = {
    ("public", "ships"): ("r", 1840, [("id", INT, 0, "pk"), ("name", TEXT, 0, ""), ("flag", TEXT, 1, ""), ("length_m", "numeric", 1, ""), ("captain_id", INT, 1, "captains.id"), ("built_at", TIME, 1, "")]),
    ("public", "captains"): ("r", 612, [("id", INT, 0, "pk"), ("name", TEXT, 0, ""), ("email", TEXT, 1, ""), ("password_hash", TEXT, 0, ""), ("mentor_id", INT, 1, "captains.id")]),
    ("public", "berths"): ("r", 48, [("id", INT, 0, "pk"), ("pier", TEXT, 0, ""), ("depth_m", "numeric", 0, "")]),
    ("public", "visits"): ("p", 2413377, [("id", "bigint", 0, "pk"), ("ship_id", INT, 0, "ships.id"), ("berth_id", INT, 1, "berths.id"), ("arrived_at", TIME, 0, ""), ("left_at", TIME, 1, ""), ("cargo", JSON, 1, "")]),
    ("public", "tides"): ("r", 90210, [("at", TIME, 0, "pk"), ("height_m", "numeric", 0, ""), ("measured", BOOL, 0, "")]),
    ("public", "lamps"): ("r", 7, [("id", INT, 0, "pk"), ("berth_id", INT, 0, "berths.id"), ("lit", BOOL, 0, "")]),
    ("public", "ships_in_port"): ("v", 0, [("ship_id", INT, 1, ""), ("name", TEXT, 1, ""), ("pier", TEXT, 1, "")]),
    ("public", "busiest_days"): ("m", 365, [("day", "date", 1, ""), ("visits", "bigint", 1, "")]),
    ("billing", "invoices"): ("r", 51200, [("id", INT, 0, "pk"), ("visit_id", "bigint", 0, "public.visits.id"), ("total", "numeric", 0, ""), ("paid_at", TIME, 1, ""), ("api_token", TEXT, 1, "")]),
    ("billing", "rates"): ("r", 12, [("pier", TEXT, 0, "pk"), ("per_day", "numeric", 0, "")]),
}
CARGO = {("public", "crates"): ("r", 300, [("id", INT, 0, "pk"), ("label", TEXT, 0, ""), ("weight_kg", "numeric", 1, "")]), ("public", "holds"): ("r", 20, [("id", INT, 0, "pk"), ("crate_id", INT, 0, "crates.id")])}
LEDGER = {("public", "entries"): ("r", 8800, [("id", INT, 0, "pk"), ("account_id", INT, 0, "accounts.id"), ("amount", "numeric", 0, "")]), ("public", "accounts"): ("r", 90, [("id", INT, 0, "pk"), ("name", TEXT, 0, "")])}
# by server: its databases
SERVERS = {"harbour-db": {"harbour": HARBOUR, "cargo": CARGO, "postgres": {}}, "postgres-0": {"ledger": LEDGER, "postgres": {}}}
WORDS = "tide lamp rope chart signal ferry anchor mooring bell ledger".split()


def out(x):
    sys.stdout.write((x if isinstance(x, str) else json.dumps(x, separators=(",", ":"))) + "\n")
    sys.exit()


def schema(tables):
    r = {"columns": [], "pks": [], "fks": [], "tables": []}
    for (s, t), (kind, rows, cols) in sorted(tables.items()):
        r["tables"].append({"s": s, "t": t, "rows": rows, "kind": kind})
        for c, type_, null, key in cols:
            r["columns"].append({"s": s, "t": t, "c": c, "type": type_, "null": bool(null), "def": None})
            if key == "pk":
                r["pks"].append({"s": s, "t": t, "c": c})
            elif key:
                to = key.split(".")
                r["fks"].append({"s": s, "t": t, "c": c, "rs": to[-3] if len(to) == 3 else s, "rt": to[-2], "rc": to[-1]})
    return r


def value(name, type_, null, i):
    if null and i % 5 == 3:
        return None
    if type_ in (INT, "bigint"):
        return i + 1
    if type_ == "numeric":
        return round(3.5 + i * 1.25, 2)
    if type_ == BOOL:
        return i % 3 != 0
    if type_ == JSON:
        return {"crates": i * 3, "of": [WORDS[i % 10], WORDS[(i + 3) % 10]]}
    if type_ == TIME:
        return f"2026-01-{i % 28 + 1:02}T0{i % 10}:15:00+00:00"
    if type_ == "date":
        return f"2026-01-{i % 28 + 1:02}"
    return f"{WORDS[i % 10]}-{i}" if name != "email" else f"{WORDS[i % 10]}{i}@harbour.example"


def psql(server, args):
    """`args`: psql and its options."""
    of = SERVERS.get(server)
    if of is None:
        sys.exit("psql: error: could not connect to server")
    base = args[args.index("-d") + 1]
    if base == "template1":
        base = "postgres"
    if base not in of:
        sys.stderr.write(f'psql: error: FATAL:  database "{base}" does not exist\n')
        sys.exit(2)
    asked = [args[i + 1] for i, a in enumerate(args) if a == "-c"][1:-1][0]
    if "from pg_database" in asked:
        out("\n".join(sorted(of)))
    if "'pks'" in asked:
        out(schema(of[base]))
    m = re.search(r'select \* from "([^"]+)"\."([^"]+)" limit (\d+)', asked)
    if m and (m[1], m[2]) in of[base]:
        kind, rows, cols = of[base][m[1], m[2]]
        out([{c: value(c, t, n, i) for c, t, n, _ in cols} for i in range(min(rows if kind != "v" else 9, int(m[3])))])
    sys.stderr.write("ERROR:  syntax error at or near what a person made up\n")
    sys.exit(1)


GRAPH = {"places": (120, [("_key", "string", 50), ("name", "string", 50), ("depth", "number", 31)]), "ships": (64, [("_key", "string", 50), ("name", "string", 50)]),
         "sails_to": (900, [("_from", "string", 50), ("_to", "string", 50), ("miles", "number", 50)]), "notes": (0, [])}


def arangosh(program):
    program = program.replace("@@", "@")
    if "_databases()" in program:
        out(["_system", "charts"])
    if "_collections()" in program:
        if "charts" not in program:
            out({"tables": [], "links": [], "graphs": []})
        out({"tables": [{"name": n, "edge": n == "sails_to", "count": k, "sampled": min(k, 50), "attrs": [{"name": a, "type": t, "k": x} for a, t, x in attrs]} for n, (k, attrs) in GRAPH.items()],
             "links": [{"rel": "sails_to", "from_attr": "_from", "to_attr": "_to", "from": "ships", "to": "places"}], "graphs": []})
    m = re.search(r'"@c": "(\w+)"', program)
    if m and m[1] in GRAPH:
        k, attrs = GRAPH[m[1]]
        out([{a: (f"{WORDS[i % 10]}{i}" if t == "string" else i * 4) for a, t, _ in attrs} for i in range(min(k, 50))])
    sys.exit("arangosh: no such question here")


def answered(server, run):
    """The answer to a program run in a container, if it's one of a database's (it ends there)."""
    if run[:1] == ["env"]:
        run = run[2:]
    if run[:1] == ["psql"]:
        psql(server, run)
    if run[:2] == ["sh", "-c"] and "arangosh" in run[2]:
        arangosh(run[4])
