"""A stand-in for `docker`: made-up containers, images, volumes, networks and Compose projects, for the Docker page and for
Databases. It never runs or asks the real one. What's done to them is kept in the rig (`--at`), so a container stopped stays so.

Contexts: harbour (the current one), quiet (nothing in it), and away, whose Docker isn't running.
"""
import json, os, pathlib, sys, time

ARGS = sys.argv[1:]
AT = pathlib.Path(ARGS.pop(ARGS.index("--at") + 1)) / "docker.json"
ARGS.remove("--at")
AWAY = "Cannot connect to the Docker daemon at unix:///run/away/docker.sock. Is the docker daemon running?"
WORDS = "tide lamp rope chart signal ferry anchor mooring bell ledger".split()


def fail(said, code=1):
    print(said, file=sys.stderr)
    sys.exit(code)


def number(name):
    """An id of 64, always the same for that name."""
    n = 7
    for c in name.encode():
        n = (n * 1000003 + c) % (1 << 256)
    return f"{pow(n, 5, (1 << 256) - 189):064x}"


def ago(s):
    return time.strftime("%Y-%m-%d %H:%M:%S +0000 UTC", time.gmtime(time.time() - s))


def first():
    c = lambda name, image, state, status, age, ports="", project="": {"name": name, "image": image, "state": state, "status": status, "at": time.time() - age, "ports": ports, "project": project}
    many = [c(f"night-job-{i:02}", "tidewater/jobs:1.8", "exited", "Exited (0) 2 days ago" if i % 7 else "Exited (137) 2 days ago", 172800 + i * 3700, project="night-jobs") for i in range(1, 41)]
    return {"containers": [
        c("harbour-web", "tidewater/web:2.4.1", "running", "Up 3 hours (healthy)", 11000, "0.0.0.0:8080->80/tcp, [::]:8080->80/tcp", "harbour"),
        c("harbour-api", "tidewater/api:2.4.1", "running", "Up 3 hours (unhealthy)", 11010, "127.0.0.1:9000->9000/tcp", "harbour"),
        c("harbour-db", "postgres:16", "running", "Up 9 days", 800000, "5432/tcp", "harbour"),
        c("harbour-cache", "redis:7-alpine", "running", "Up 9 days (health: starting)", 800010, "6379/tcp", "harbour"),
        c("chatter", "tidewater/chatter:latest", "running", "Up 20 minutes", 1200),
        c("graph-store", "arangodb:3.11", "running", "Up 9 days", 800500, "8529/tcp"),
        c("tide-tables", "tidewater/tables:0.9", "exited", "Exited (1) 4 hours ago", 90000, "", "harbour"),
        c("old-lighthouse", "nginx:1.25", "exited", "Exited (0) 5 weeks ago", 3100000),
        c("dry-dock", "alpine:3.20", "created", "Created", 5000),
        c("fog-signal", "tidewater/fog:3", "paused", "Up 2 days (Paused)", 180000)] + many,
        "images": [[r, t, s, a] for r, t, s, a in (("tidewater/web", "2.4.1", "187MB", 86400), ("tidewater/api", "2.4.1", "1.24GB", 86500), ("tidewater/chatter", "latest", "9.41MB", 4000), ("tidewater/jobs", "1.8", "412MB", 900000), ("postgres", "16", "438MB", 5000000),
                   ("redis", "7-alpine", "41.2MB", 5100000), ("arangodb", "3.11", "611MB", 9000000), ("nginx", "1.25", "188MB", 21000000), ("alpine", "3.20", "7.8MB", 12000000), ("<none>", "<none>", "1.19GB", 172000))],
        "volumes": [["harbour_data", "harbour"], ["harbour_cache", "harbour"], ["lamp_oil", ""], [number("loose volume"), ""]],
        "networks": [["bridge", "bridge", "local"], ["host", "host", "local"], ["none", "null", "local"], ["harbour_default", "bridge", "local"], ["night-jobs_default", "bridge", "local"]]}


def kept():
    return json.loads(AT.read_text()) if AT.exists() else first()


def keep(d):
    new = AT.with_suffix(".new")
    new.write_text(json.dumps(d))
    new.replace(AT)


def lines(rows):
    print("\n".join(json.dumps(r) for r in rows))


def option(flag, default=""):
    return ARGS[ARGS.index(flag) + 1] if flag in ARGS else default


def shown(c):
    return {"ID": number(c["name"]), "Names": c["name"], "Image": c["image"], "State": c["state"], "Status": c["status"], "Ports": c["ports"], "CreatedAt": ago(time.time() - c["at"]),
            "Labels": f"com.docker.compose.project={c['project']},com.docker.compose.service={c['name'].split('-')[-1]}" if c["project"] else ""}


def turn(c, what):
    c["state"], c["status"] = {"stop": ("exited", "Exited (0) 1 second ago"), "start": ("running", "Up 1 second"), "restart": ("running", "Up 1 second")}[what]


def log(name, follow, tail):
    """`chatter` writes 200 lines a second while it's followed, the others one; and one of them writes what a log can have in it."""
    quick = name == "chatter"
    n = 3000 if quick else 60
    line = lambda i: f"{time.strftime('%H:%M:%S', time.gmtime(1_760_000_000 + i))} {'WARN' if i % 11 == 0 else 'INFO'}  {name}: {WORDS[i % 10]} {i} came in from the {WORDS[(i * 7) % 10]}, {i * 37 % 1000} ms"
    out = [line(i) for i in range(max(0, n - tail), n)]
    if name == "harbour-web":
        out[-3:-3] = ["\x1b[32mGET\x1b[0m /tides/today \x1b[1m200\x1b[0m", "a very long line: " + " ".join(WORDS * 14), '{"level":"error","said":"the lamp is out","at":"pier 4"}']
    sys.stdout.write("\n".join(out) + "\n")
    sys.stdout.flush()
    burst = 5200 if quick else 1            # (more than a followed log keeps: its first lines go while it's looked at)
    while follow:
        for _ in range(burst):
            sys.stdout.write(line(n) + "\n")
            n += 1
        burst = 20 if quick else 1
        sys.stdout.flush()
        time.sleep(0.1 if quick else 1)


if ARGS[:2] == ["context", "ls"]:
    lines([{"Name": n, "DockerEndpoint": f"unix:///run/{n}/docker.sock", "Current": n == "harbour", "Description": ""} for n in ("harbour", "quiet", "away")])
    sys.exit()
context = "harbour"
if ARGS[:1] == ["--context"]:
    context, ARGS = ARGS[1], ARGS[2:]
if context == "away":
    fail(AWAY)
d = kept() if context == "harbour" else {"containers": [], "images": [], "volumes": [], "networks": []}
verb = ARGS[0] if ARGS else ""
named = lambda x: next((c for c in d["containers"] if x in (c["name"], number(c["name"]))), None) or fail(f"Error response from daemon: No such container: {x[:12]}")

if verb == "ps":
    rows = [c for c in d["containers"] if "--all" in ARGS or c["state"] in ("running", "paused")]
    print("\n".join(number(c["name"]) for c in rows)) if "-q" in ARGS else lines(shown(c) for c in rows)
elif ARGS[:2] == ["image", "ls"]:
    lines({"Repository": r, "Tag": t, "ID": "sha256:" + number(r + t), "Size": s, "CreatedAt": ago(a)} for r, t, s, a in d["images"])
elif ARGS[:2] == ["volume", "ls"]:
    lines({"Name": n, "Driver": "local", "Labels": f"com.docker.compose.project={p}" if p else "", "Mountpoint": f"/var/lib/docker/volumes/{n}/_data"} for n, p in d["volumes"])
elif ARGS[:2] == ["network", "ls"]:
    lines({"Name": n, "ID": number(n), "Driver": k, "Scope": s, "CreatedAt": ago(800000)} for n, k, s in d["networks"])
elif ARGS[:2] == ["compose", "ls"]:
    out = []
    for p in sorted({c["project"] for c in d["containers"]} - {""}):
        states = [c["state"] for c in d["containers"] if c["project"] == p]
        out.append({"Name": p, "Status": ", ".join(f"{s}({states.count(s)})" for s in sorted(set(states))), "ConfigFiles": f"/srv/{p}/compose.yaml"})
    print(json.dumps(out))
elif verb == "compose" and ARGS[1] == "-p":
    project, what = ARGS[2], ARGS[3]
    of = [c for c in d["containers"] if c["project"] == project]
    if what == "logs":
        for c in of[:3]:
            log(c["name"], False, 20)
        if "-f" in ARGS:
            log(of[0]["name"], True, 1)
    elif what == "ps":
        lines(shown(c) for c in of)
    else:
        time.sleep(0.6)
        if what == "down":
            d["containers"] = [c for c in d["containers"] if c["project"] != project]
            d["networks"] = [n for n in d["networks"] if n[0] != project + "_default"]
        else:
            for c in of:
                turn(c, what)
        keep(d)
elif verb == "logs":
    log(named(ARGS[-1])["name"], "-f" in ARGS, int(next((a.split("=")[1] for a in ARGS if a.startswith("--tail=")), "1000")))
elif verb in ("start", "stop", "restart", "rm") and len(ARGS) == 2:
    c = named(ARGS[1])
    time.sleep(0.6 if verb != "rm" else 0)
    if verb == "rm":
        d["containers"].remove(c)
    else:
        turn(c, verb)
    keep(d)
    print(ARGS[1])
elif verb in ("image", "volume", "network") and ARGS[1] == "rm":
    kind, x = verb + "s", ARGS[2]
    for row in d[kind]:
        whole = f"{row[0]}:{row[1]}" if verb == "image" else row[0]
        if x in (whole, number(row[0]), "sha256:" + number(row[0] + row[1])):
            if verb == "image" and any(c["image"] == whole for c in d["containers"]):
                fail(f"Error response from daemon: conflict: unable to remove repository reference \"{whole}\" (must force) - container {number(next(c['name'] for c in d['containers'] if c['image'] == whole))[:12]} is using its referenced image")
            d[kind].remove(row)
            keep(d)
            print(whole)
            sys.exit()
    fail(f"Error response from daemon: No such {verb}: {x}")
elif "inspect" in ARGS[:2] and "--format" not in ARGS:
    x = ARGS[-1]
    c = next((c for c in d["containers"] if x in (c["name"], number(c["name"]))), None)
    if not c and ARGS[0] == "container": fail(f"Error response from daemon: No such container: {x}")
    print(json.dumps([{"Id": number(c["name"]), "Name": "/" + c["name"], "Created": ago(time.time() - c["at"]), "State": {"Status": c["state"], "Running": c["state"] == "running", "Pid": 4242, "ExitCode": 0},
                       "Config": {"Image": c["image"], "Env": ["TZ=Europe/Dublin", "LAMP=on"], "Labels": {"com.docker.compose.project": c["project"]}, "Tty": False}, "Mounts": [], "RestartCount": 0} if c else
                      {"Id": x, "Name": x, "Driver": "local", "Options": None, "Labels": {}}], indent=4))
elif verb == "inspect" and "--format" in ARGS:
    # (which of them are databases: its name, image and environment, a line each)
    for x in ARGS[ARGS.index("--format") + 2:]:
        c = named(x)
        env = ["PG_MAJOR=" + c["image"].split(":")[-1], "POSTGRES_USER=pilot"] if c["image"].startswith("postgres:") else ["LAMP=on"]
        print(json.dumps("/" + c["name"]), json.dumps(c["image"]), json.dumps(env))
elif verb == "exec":
    at = next(i for i, a in enumerate(ARGS) if i and not a.startswith("-") and ARGS[i - 1] not in ("-e", "--env"))
    c, run = named(ARGS[at]), ARGS[at + 1:]
    if run[:2] == ["sh", "-c"] and "-it" in ARGS:
        print(f"(a made-up shell in {c['name']})")
        sys.stdout.flush()
        os.environ.pop("ENV", None)
        os.environ["PS1"] = "/app # "
        os.execv("/bin/sh", ["sh"])
    if run[0] in ("echo", "sleep"):
        os.execvp(run[0], run)
    hung = AT.parent / "hung"
    if hung.exists() and c["name"] in hung.read_text().split():
        # (a server that takes a question and never answers it)
        time.sleep(60)
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent)); import fake_db
    fake_db.answered(c["name"], run)
    fail(f"{c['name']}: no such program here", 127)
else:
    fail(f"docker: '{' '.join(ARGS)}' is not a docker command.\nSee 'docker --help'")
