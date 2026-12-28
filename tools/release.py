#!/usr/bin/env python3
"""Gives a version out: python3 -I tools/release.py NAME --mac FOLDER --linux DIR --apk FILE [--publish] [--repo OWNER/NAME] --key FILE [--notes FILE] --commit SHA [--out DIR]

DIR holds the Linux desktop and host tarballs. FOLDER holds the Mac host tarball and apps (BAUDE_RELEASE=NAME sh desktop/bundle.sh, its out/), FILE is Android's (GIVEN=1 NAME=NAME sh android/build.sh).
Each is looked over, put in a zip and signed for with the key, in DIR (out/release-NAME): the files, and apps.json, which lists them. Without --publish
that's all. With it: a release blood-vNAME on GitHub with the files, each fetched back and compared, and only then apps.json put on the branch blood-feed,
where every app that was given out looks (client/update.blood, FEED). An app's older versions leave the list, the release stays."""
import argparse, base64, datetime, hashlib, json, os, pathlib, plistlib, re, subprocess, sys, tempfile, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE / "test"))
from signing import signed

APPS = {"dev.baude.Blood": "baude-blood", "dev.baude.Record.Blood": "record-blood", "dev.baude.Emission.Blood": "emission-blood", "dev.baude.Multiplex.Blood": "multiplex-blood"}
BRANCH, FEED = "blood-feed", "apps.json"


def run(*a, **k): return subprocess.run([str(x) for x in a], check=True, capture_output=True, text=True, **k).stdout


def private(at):
    """Words of this computer and its person in what's given out."""
    home = os.path.expanduser("~").encode()
    for f in [at] if at.is_file() else sorted(at.rglob("*")):
        if f.is_file() and not f.is_symlink() and home in f.read_bytes():
            yield f


def mac(folder, name, commit):
    found = {}
    for app in sorted(folder.glob("*.app")):
        info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
        which = APPS.get(info["CFBundleIdentifier"])
        if not which: continue
        if info["BaudeCommit"] != commit or info["CFBundleShortVersionString"] != name or info["BaudeRelease"] != name or info["BaudeCheckout"]: sys.exit(f"{app.name} wasn't made with BAUDE_RELEASE={name}")
        run("codesign", "--verify", "--strict", "--deep", app)
        arch = run("lipo", "-archs", app / "Contents/MacOS" / info["CFBundleExecutable"]).split()
        if arch != ["arm64"]: sys.exit(f"{app.name} is for {arch}")
        found[which] = app, int(info["CFBundleVersion"].replace(".", ""))
    if set(found) != set(APPS.values()): sys.exit(f"not every app is in {folder}: {sorted(found)}")
    return found


def phone(apk, name):
    tools = sorted((pathlib.Path(os.environ.get("ANDROID_HOME", "~/Library/Android/sdk")).expanduser() / "build-tools").iterdir())[-1]
    said = run(tools / "aapt2", "dump", "badging", apk).splitlines()[0]
    app, code, version = (re.search(rf"\b{k}='([^']*)'", said)[1] for k in ("name", "versionCode", "versionName"))
    if (app, version) != ("baude.blood", name): sys.exit(f"{apk} is {app} {version}")
    if "assets/given" not in run("unzip", "-Z1", apk).split(): sys.exit(f"{apk} wasn't made with GIVEN=1")
    run(HERE / "android/build.sh", "--check-owner")
    java = os.environ.get("JAVA_HOME", "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home")
    certs = run(tools / "apksigner", "verify", "--print-certs", apk, env={**os.environ, "JAVA_HOME": java, "PATH": f"{java}/bin:{os.environ['PATH']}"})
    if "91315cd6a3e3394463480eb7b6d4067970f02dd4ddb178ac92f0022d15388fb5" not in certs: sys.exit(f"{apk} is signed by another key")
    return int(code)


def fetched(url):
    for n in range(6):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={"Cache-Control": "no-cache", "User-Agent": "baude-release"}), timeout=120) as r: return r.read()
        except OSError as e:
            if n == 5: raise
            time.sleep(3)


MAC = "aarch64-apple-darwin"
LINUX = "x86_64-unknown-linux-gnu"
LINUX_APPS = ("baude-blood", "record-blood", "multiplex-blood")


def archive(path, target, host, a, out):
    """Check the archive without unpacking anything from the builder."""
    import tarfile
    app = "host-blood" if host else "baude-blood"
    root = app if host else "baude-blood-linux-x86_64"
    exe = root + "/bin/" + ("baude-daemon" if host else app)
    agent = root + "/bin/emission-blood-agent"
    driver = root + "/bin/chromium.py"
    companions = {agent, driver} if host and target == LINUX else set()
    with tarfile.open(path, "r:gz") as t:
        names = set()
        for m in t:
            parts = pathlib.PurePosixPath(m.name).parts
            alias = not host and m.name in {root + "/bin/" + x for x in LINUX_APPS if x != app}
            if (not parts or parts[0] != root or ".." in parts or m.name in names or
                    not (m.isfile() or m.isdir() or (alias and m.issym() and m.linkname == app))):
                sys.exit(f"unexpected archive entry: {m.name}")
            if m.name.startswith(root + "/bin/") and not (m.name == exe or alias or m.name in companions):
                sys.exit(f"unexpected executable: {m.name}")
            names.add(m.name)
        for name in companions:
            if name not in names or not t.getmember(name).isfile() or not t.getmember(name).size:
                sys.exit(f"missing or empty Linux host companion: {name}")
        if companions:
            if not t.getmember(agent).mode & 0o111:
                sys.exit(f"{agent} not executable")
            head = t.extractfile(agent).read(20)
            if head[:6] != b"\x7fELF\x02\x01" or head[18:20] != b"\x3e\x00":
                sys.exit(f"expected x86_64 ELF for {agent}")
            if t.extractfile(driver).read() != (HERE / "apps/emission/native/chromium.py").read_bytes():
                sys.exit("Linux host has the wrong Chromium driver")
        info = json.load(t.extractfile(root + "/release.json"))
        if (info["app"], info["release"], info["target"], info["commit"], info["checkout"]) != (app, a.name, target, a.commit, ""):
            sys.exit(f"{path} does not match release")
        if not host:
            for part in LINUX_APPS:
                entry = t.getmember(root + "/bin/" + part)
                if part != app and not entry.issym(): sys.exit(f"wrong Linux alias: {part}")
            t.getmember(root + "/share/baude-blood/icon.png")
        if not t.getmember(exe).mode & 0o111: sys.exit(f"{exe} not executable")
        data = t.extractfile(exe).read()
        if target == LINUX:
            if data[:6] != b"\x7fELF\x02\x01" or data[18:20] != b"\x3e\x00": sys.exit("expected x86_64 ELF")
        else:
            with tempfile.TemporaryDirectory() as tmp:
                binary = pathlib.Path(tmp) / "baude-daemon"
                binary.write_bytes(data)
                run("codesign", "--verify", "--strict", binary)
                if run("lipo", "-archs", binary).strip() != "arm64": sys.exit("expected arm64 host")
        if os.path.expanduser("~").encode() in data or b"/home/" in data and re.search(rb"/home/[^/ ]+/projects/", data):
            sys.exit(f"builder home in {exe}")
    to = out / f"{app}-{a.name}-{target}.tar.gz"
    to.write_bytes(path.read_bytes())
    return [(part, target, int(info["code"]), to) for part in ([app] if host else LINUX_APPS)]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--linux", type=pathlib.Path)
    p.add_argument("--no-linux", action="store_true", help="its builder is out of reach: the list keeps the Linux version it has")
    p.add_argument("name"); p.add_argument("--mac", type=pathlib.Path); p.add_argument("--apk", type=pathlib.Path); p.add_argument("--publish", action="store_true")
    p.add_argument("--repo", default="nassir90/Baude"); p.add_argument("--key", type=pathlib.Path, required=True)
    p.add_argument("--notes", type=pathlib.Path); p.add_argument("--commit", default=""); p.add_argument("--out", type=pathlib.Path)
    a = p.parse_args()
    if not re.fullmatch(r"[0-9]+(\.[0-9]+)+", a.name) or not (a.mac and a.commit) or bool(a.linux) == a.no_linux or (a.publish and not a.apk): p.error("a version such as 1.0.0, and what to give out")
    seed, tag = a.key.read_bytes(), f"blood-v{a.name}"
    if len(seed) != 32: sys.exit(f"{a.key} isn't a key")
    public = base64.b64encode(signed(seed, b"")[0]).decode()
    if public not in (HERE / "client/update.blood").read_text(): sys.exit("the apps know another key (client/update.blood, FEED_KEY)")
    out = a.out or HERE / f"out/release-{a.name}"
    out.mkdir(parents=True, exist_ok=False)
    notes = a.notes.read_text().strip() if a.notes else ""
    files = []
    for which, (app, code) in mac(a.mac, a.name, a.commit).items():
        if at := list(private(app)): sys.exit(f"this computer's home is named in {at[:5]}")
        to = out / f"{which}-{a.name}-aarch64-apple-darwin.zip"
        run("ditto", "-c", "-k", "--keepParent", app, to)
        files.append((which, "aarch64-apple-darwin", code, to))
    files.extend(archive(a.mac / "host-blood.tar.gz", MAC, True, a, out))
    if a.linux:
        files.extend(archive(a.linux / "host-blood.tar.gz", LINUX, True, a, out))
        files.extend(archive(a.linux / "baude-blood-linux-x86_64.tar.gz", LINUX, False, a, out))
    if len({code for _, _, code, _ in files[4:]}) != 1: sys.exit("inconsistent suite build numbers")
    if a.apk:
        code = phone(a.apk, a.name)
        to = out / f"baude-blood-{a.name}-android-arm64.apk"
        with tempfile.TemporaryDirectory() as x:
            run("unzip", "-q", a.apk, "-d", x)
            if at := list(private(pathlib.Path(x))): sys.exit(f"this computer's home is named in {at[:5]}")
        to.write_bytes(a.apk.read_bytes())
        files.append(("baude.blood", "android-arm64", code, to))
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    apps = []
    for app, target, code, f in files:
        body = f.read_bytes()
        o = {"app": app, "target": target, "versionCode": code, "versionName": a.name, "file": f"https://github.com/{a.repo}/releases/download/{tag}/{f.name}", "size": len(body),
             "sha256": hashlib.sha256(body).hexdigest(), "commit": a.commit, "publishedAt": now, "releaseUrl": f"https://github.com/{a.repo}/releases/tag/{tag}", "notes": notes}
        text = "\n".join(["baude app 1", app, target, *(str(o[k]) for k in ("versionCode", "versionName", "file", "size", "sha256", "commit", "publishedAt", "releaseUrl", "notes"))])
        o["sig"] = base64.b64encode(signed(seed, text.encode())[1]).decode()
        apps.append(o)
    (out / FEED).write_text(json.dumps({"apps": apps}, indent=1, ensure_ascii=False) + "\n")
    for o in apps: print(f"{o['app']:16} {o['target']:21} {o['versionCode']} {o['size'] / 1e6:6.1f} MB {o['sha256'][:12]}")
    if not a.publish: print(f"in {out}; nothing published"); return
    def current():
        have = subprocess.run(["gh", "api", f"repos/{a.repo}/contents/{FEED}?ref={BRANCH}"], capture_output=True, text=True)
        old = json.loads(have.stdout) if have.returncode == 0 else None
        if old is None and "404" not in have.stderr: sys.exit(have.stderr)
        was = json.loads(base64.b64decode(old["content"])) if old else {"apps": []}
        for o in was["apps"]:
            if any((o["app"], o["target"]) == (n["app"], n["target"]) and o["versionCode"] >= n["versionCode"] for n in apps): sys.exit(f"{o['app']} {o['versionCode']} is out already")
        return old, was
    current()
    (out / "notes.md").write_text(notes or f"Baude Blood {a.name}")
    run("gh", "release", "create", tag, "-R", a.repo, "--title", f"Baude Blood {a.name}", "--notes-file", out / "notes.md", *(["--target", a.commit] if a.commit else []), *dict.fromkeys(f for *_, f in files))
    for o in {o["file"]:o for o in apps}.values():
        if hashlib.sha256(fetched(o["file"])).hexdigest() != o["sha256"]: sys.exit(f"{o['file']} isn't what was signed: nothing's listed")
    # Refresh after upload and retry an optimistic write if the other
    # platform updated the feed concurrently.
    for attempt in range(4):
        old, was = current()
        keep = [o for o in was["apps"] if (o["app"], o["target"]) != ("emission-blood", LINUX) and not any((o["app"], o["target"]) == (n["app"], n["target"]) for n in apps)]
        body = json.dumps({"apps": keep + apps}, indent=1, ensure_ascii=False) + "\n"
        try:
            put(a.repo, body, old, a.name)
            break
        except subprocess.CalledProcessError as e:
            if attempt == 3 or "409" not in str(e.stderr): raise
    print(f"https://github.com/{a.repo}/releases/tag/{tag}")


def put(repo, body, old, name):
    """The list, on a branch with nothing else on it."""
    api = lambda path, o, how="POST": json.loads(run("gh", "api", f"repos/{repo}/{path}", "--method", how, "--input", "-", input=json.dumps(o)))
    said = f"Baude Blood {name}"
    if old: api(f"contents/{FEED}", {"message": said, "branch": BRANCH, "sha": old["sha"], "content": base64.b64encode(body.encode()).decode()}, "PUT"); return
    tree = api("git/trees", {"tree": [{"path": FEED, "mode": "100644", "type": "blob", "content": body}]})
    api("git/refs", {"ref": f"refs/heads/{BRANCH}", "sha": api("git/commits", {"message": said, "tree": tree["sha"], "parents": []})["sha"]})


if __name__ == "__main__": main()
