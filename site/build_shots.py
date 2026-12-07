#!/usr/bin/env python3
"""Build Baude's page for mpts.ie/apps/baude into public/apps/baude/.

Takes the screenshot matrix (../screenshots/, made by tests/screenshots.py or tests/screenshots.sh),
converts the scenes listed below to WebP in both themes (full size, and a smaller one for the grid),
makes the square card for mpts.ie/apps, writes index.html from page.html with the grid filled in, and puts the Android
app beside it (baude-android.apk, from android/: npm run build:apk builds it), with what the app looks at to update
itself (baude-android.json: the APK's versionCode and versionName, its size and sha256), and the theme index
(themes.json, and the theme packages beside it in themes/: publish_themes) the apps look at for their themes, and the
Rust daemon's feed (baude-daemon.json, and its tarballs beside it: publish_daemon) an installed daemon updates itself
from. `build_shots.py --daemon rust-v0.1.N` picks the daemon published: stage_daemon.
Needs Pillow.
"""
import hashlib
import html
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

try:
    from PIL import Image
except ImportError:
    sys.exit("build_shots.py needs Pillow (pip install pillow, or brew install pillow)")

HERE = os.path.dirname(os.path.abspath(__file__))
MATRIX = os.path.join(HERE, "..", "screenshots")
APK = os.path.join(HERE, "..", "android", "app", "build", "outputs", "apk", "debug", "app-debug.apk")
OUT = os.path.join(HERE, "public", "apps", "baude")
FEED = "https://mpts.ie/apps/baude/baude-android.json"  # (what the app looks at, as it's live: publish_apk's)
# (the theme packages published: kept off the repo, in this folder (BAUDE_SITE_THEMES names another), each a .baudetheme)
THEMES_DIR = os.environ.get("BAUDE_SITE_THEMES") or os.path.expanduser("~/projects/baude-site-themes")
# (the Rust daemon published: the release stage_daemon took, kept off the repo here (BAUDE_SITE_DAEMON names another))
DAEMON_DIR = os.environ.get("BAUDE_SITE_DAEMON") or os.path.expanduser("~/projects/baude-site-daemon")
DAEMON_FEED = "https://mpts.ie/apps/baude/baude-daemon.json"  # (what installed daemons look at, as it's live)
RELEASES = "https://github.com/nassir90/Baude/releases/download"
DAEMON_TARGETS = ("aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
# (what goes into the daemon: its version code counts rust-next's commits (not merges) that change these, as the APK's
# versionCode counts android/'s; DAEMON_FROM is added, for if what's counted ever has to change and the count drop)
DAEMON_PATHS = ("rust", "schema")
DAEMON_FROM = 0
THEMES = ("light", "dark")
GRID_WIDTH = 760  # the grid's image width: two columns on a 1040px page, sharp on 2x screens

# (scene in the matrix, caption), in the order they appear on the page
SHOTS = [
    ("02-turn-complete", "A finished turn: thinking, the reply in markdown, a tool call, and what it cost"),
    ("29-tool-group-open", "Tool calls in a row fold into one line; open it for each call, a line each, its Command and Output a click away"),
    ("10-permission-bash", "Manual mode asks before each call, shown as what it means: a command and its description"),
    ("11-permission-edit", "An edit to approve, as a red and green diff"),
    ("14-permission-mcp", "MCP tools under friendly names, their fields as rows"),
    ("20-tool-views", "Readable tool calls: Read, Grep, Glob, a to-do list, a subagent"),
    ("21-output-text", "Commands and their output, in separate sections"),
    ("21b-output-long", "Long output scrolls in its own pane instead of pages of chat"),
    ("22-output-error", "A failing command, marked as such"),
    ("25-image-read", "When Claude reads an image, the card is just the image"),
    ("26-image-viewer", "Click any image for a full-window view; ← and → step through the chat's images"),
    ("30-markdown-gallery", "Markdown: headings, lists, quotes, code blocks, tables"),
    ("35-table-wide", "A table wider than the chat scrolls sideways instead of squashing its columns"),
    ("36-auto-links", "Links, artifacts by their titles, and file paths that open in your editor at the line"),
    ("32-user-bubble", "Your messages, with markdown and attachments"),
    ("40-composer-markdown", "The input box previews markdown as you type"),
    ("42-composer-attachments", "Attach images, PDFs and files with +, paste or drag and drop"),
]
CARD = ("02-turn-complete", "dark", (0, 0, 760, 760))  # the square still on mpts.ie/apps


def webp(src, dest, width=None):
    im = Image.open(src).convert("RGB")
    if width and im.width > width:
        im = im.resize((width, round(im.height * width / im.width)), Image.LANCZOS)
    im.save(dest, "WEBP", quality=86, method=6)
    return im.size


def read_live(live, what):
    """The feed live at live, as JSON; None if none's published yet (404). Anything else stops the build."""
    try:
        with urllib.request.urlopen(urllib.request.Request(live, headers={"Cache-Control": "no-cache", "User-Agent": "baude-site-build"}),
                                    timeout=30) as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        sys.exit(f"not publishing {what}: couldn't read {live}: {e}")
    except (OSError, ValueError) as e:
        sys.exit(f"not publishing {what}: couldn't read {live}: {e}")


def sha256_of(path):
    sha = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            sha.update(chunk)
    return sha.hexdigest()


def publish_apk(built_apk, out, live=FEED):
    """built_apk copied into out as baude-android.apk, and baude-android.json beside it: the build's versionCode and
    versionName (from the output-metadata.json Gradle writes beside built_apk), the APK's name, size and sha256. The
    app (android/.../Update.kt) downloads a higher versionCode and installs it only if it's the size and sha256 said
    here. Refused (the build stops, nothing copied) for a build with changes that aren't committed or a versionCode
    Gradle was given, or one whose versionCode is below the one live (live: the feed now published, None not to
    look); the same versionCode (nothing in the app changed) is published again, and phones leave it be."""
    with open(os.path.join(os.path.dirname(built_apk), "output-metadata.json")) as f:
        built = json.load(f)["elements"][0]
    code, name = built["versionCode"], built["versionName"]
    if not re.fullmatch(r"[0-9a-f]{4,40}", name):
        sys.exit(f"not publishing the Android app built as {name}: build it from a clean checkout "
                 "(android/, emission.py, emissioncontrol.py and schema/ committed)")
    if live:
        try:
            was = (read_live(live, "the Android app") or {"versionCode": 0})["versionCode"]
        except (KeyError, TypeError) as e:
            sys.exit(f"not publishing the Android app: couldn't read {live}: {e}")
        if code < was:
            sys.exit(f"not publishing the Android app: its versionCode {code} is below the live one's, {was} "
                     "(an older checkout, or a branch behind main?)")
        if code == was:
            print(f"the Android app is versionCode {code}, as the live one is: phones won't update")
    apk = os.path.join(out, "baude-android.apk")
    shutil.copyfile(built_apk, apk)
    feed = {"versionCode": code, "versionName": name,
            "apk": os.path.basename(apk), "size": os.path.getsize(apk), "sha256": sha256_of(apk)}
    with open(os.path.join(out, "baude-android.json"), "w") as f:
        json.dump(feed, f, indent=1)
        f.write("\n")


def live_daemon_code(live, what):
    """The highest versionCode the daemon feed live at live lists (0: none published yet)."""
    feed = read_live(live, what) if live else None
    try:
        return max((d["versionCode"] for d in (feed or {}).get("daemons", [])), default=0)
    except (KeyError, TypeError, AttributeError) as e:
        sys.exit(f"not publishing {what}: couldn't read {live}: {e}")


def stage_daemon(tag, folder=DAEMON_DIR, live=DAEMON_FEED, repo=os.path.join(HERE, ".."), releases=RELEASES, built=None):
    """A release of rust-next's (tag: rust-v0.1.N) taken as the Rust daemon the site publishes: its daemon tarball for
    each of DAEMON_TARGETS downloaded into folder (what was there replaced) and checked against the .sha256 beside it,
    and folder/baude-daemon.json written: {"daemons": [{target, versionCode, versionName, file, size, sha256}]}.
    versionCode is how many of rust-next's commits (not merges) up to the release's change DAEMON_PATHS, plus
    DAEMON_FROM, as the APK's versionCode is made; versionName is the release's commit. An installed daemon
    (rust/daemon-core/src/release.rs) takes a higher versionCode for its target, only if it's that size and sha256.
    Refused (nothing replaced) for a build that isn't a release of rust-next (a PR's -dev build, a tag on another
    branch), a checkout too shallow to count in, a target missing, a tarball not its .sha256, or a versionCode
    below the one live (live: the feed now published, None not to look).
    built: a folder of tarballs built here instead (baude-daemon-<version>-<target>.tar.gz, as the release workflow
    packs them), tag then a commit of rust-next's they were built from; the targets found are published, the rest
    left out (a daemon on one of those sees none for it and stays as it is)."""
    what = f"the Rust daemon of {tag}"
    m = re.fullmatch(r"rust-v(\d+\.\d+\.\d+)", tag)
    if not m and not built:
        sys.exit(f"not publishing {tag}: give a release of rust-next's, rust-v0.1.N (not a PR's -dev build)")
    version = m[1] if m else None

    def git(*argv):
        done = subprocess.run(["git", "-C", repo, *argv], capture_output=True, text=True)
        if done.returncode:
            sys.exit(f"not publishing {what}: git {argv[0]}: {(done.stderr or done.stdout).strip()}")
        return done.stdout.strip()

    git("fetch", "--quiet", "origin", "+refs/heads/rust-next:refs/remotes/origin/rust-next",
        *([f"+refs/tags/{tag}:refs/tags/{tag}"] if m else []))
    if git("rev-parse", "--is-shallow-repository") != "false":
        sys.exit(f"not publishing {what}: {repo} is a shallow checkout: its version code can't be counted")
    commit = git("rev-parse", f"{tag}^{{commit}}")
    if subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", commit, "origin/rust-next"]).returncode:
        sys.exit(f"not publishing {what}: {commit[:12]} isn't on rust-next")
    code = DAEMON_FROM + int(git("rev-list", "--count", "--no-merges", "--full-history", commit, "--", *DAEMON_PATHS))
    name = git("rev-parse", "--short", commit)
    was = live_daemon_code(live, what)
    if code < was:
        sys.exit(f"not publishing {what}: its versionCode {code} is below the live one's, {was}")
    if code == was:
        print(f"{tag}'s daemon is versionCode {code}, as the live one is: installed daemons won't update")
    parent = os.path.dirname(os.path.abspath(folder))
    os.makedirs(parent, exist_ok=True)
    staged = tempfile.mkdtemp(prefix=".daemon-", dir=parent)
    try:
        daemons = []
        for target in DAEMON_TARGETS:
            if built:
                files = sorted(f for f in os.listdir(built) if f.startswith("baude-daemon-")
                               and f.endswith(f"-{target}.tar.gz"))
                if not files:
                    continue
                file = files[-1]
                path = os.path.join(staged, file)
                shutil.copyfile(os.path.join(built, file), path)
                daemons.append({"target": target, "versionCode": code, "versionName": name, "file": file,
                                "size": os.path.getsize(path), "sha256": sha256_of(path)})
                continue
            file = f"baude-daemon-{version}-{target}.tar.gz"
            path = os.path.join(staged, file)
            try:
                urllib.request.urlretrieve(f"{releases}/{tag}/{file}", path)
                with urllib.request.urlopen(f"{releases}/{tag}/{file}.sha256", timeout=30) as r:
                    want = r.read().decode().split()[0].lower()
            except (OSError, IndexError, UnicodeDecodeError) as e:
                sys.exit(f"not publishing {what}: couldn't download {file} (and its .sha256): {e}")
            got = sha256_of(path)
            if got != want:
                sys.exit(f"not publishing {what}: {file} isn't what its .sha256 says (sha256 {got})")
            daemons.append({"target": target, "versionCode": code, "versionName": name, "file": file,
                            "size": os.path.getsize(path), "sha256": got})
        if not daemons:
            sys.exit(f"not publishing {what}: no baude-daemon-*-<target>.tar.gz in {built}")
        with open(os.path.join(staged, "baude-daemon.json"), "w") as f:
            json.dump({"daemons": daemons}, f, indent=1)
            f.write("\n")
        if os.path.isdir(folder):
            shutil.rmtree(folder)
        os.rename(staged, folder)
    finally:
        if os.path.isdir(staged):
            shutil.rmtree(staged)
    print(f"{what}: versionCode {code} ({name}), {len(daemons)} targets -> {folder}; the site's next build publishes it")


def publish_daemon(folder, out, live=DAEMON_FEED):
    """The Rust daemon stage_daemon took (folder's baude-daemon.json and the tarballs it lists) copied into out, each
    tarball checked to be the size and sha256 it says. None (nothing published, and no daemon feed) without a feed in
    folder; one that doesn't check out, or a versionCode below the live one's, stops the build."""
    for f in os.listdir(out):
        if f == "baude-daemon.json" or (f.startswith("baude-daemon-") and f.endswith(".tar.gz")):
            os.remove(os.path.join(out, f))
    try:
        with open(os.path.join(folder, "baude-daemon.json")) as f:
            feed = json.load(f)
    except FileNotFoundError:
        return None
    except ValueError as e:
        sys.exit(f"not publishing the Rust daemon: {folder}/baude-daemon.json: {e}")
    what = "the Rust daemon"
    code = max(d["versionCode"] for d in feed["daemons"])
    was = live_daemon_code(live, what)
    if code < was:
        sys.exit(f"not publishing {what}: its versionCode {code} is below the live one's, {was} "
                 f"(an older release in {folder}?)")
    for d in feed["daemons"]:
        src = os.path.join(folder, os.path.basename(d["file"]))
        if not os.path.isfile(src) or os.path.getsize(src) != d["size"] or sha256_of(src) != d["sha256"]:
            sys.exit(f"not publishing {what}: {src} isn't the size and sha256 baude-daemon.json says")
        shutil.copyfile(src, os.path.join(out, os.path.basename(d["file"])))
    shutil.copyfile(os.path.join(folder, "baude-daemon.json"), os.path.join(out, "baude-daemon.json"))
    return feed


def publish_themes(folder, out):
    """The theme index: each .baudetheme in folder copied into out/themes/ as <name>-<version>.baudetheme, and
    out/themes.json listing them ({"themes": [{name, title, version, description, baude, format, size, sha256, url}]}, url
    beside themes.json). baude is the Baude wire versions the package says it works with ({wire_min, wire_max}); an app
    takes the newest version of a theme it works with. Nothing (an empty list) with no folder; a file that isn't a
    package with a manifest naming it and its version stops the build."""
    sys.path.insert(0, os.path.join(HERE, ".."))
    from baudelib import themes as host_themes
    found = sorted(f for f in os.listdir(folder) if f.endswith(".baudetheme")) if folder and os.path.isdir(folder) else []
    dest = os.path.join(out, "themes")
    if os.path.isdir(dest):
        shutil.rmtree(dest)
    os.makedirs(dest)
    listed = []
    for f in found:
        src = os.path.join(folder, f)
        try:
            m = host_themes.read_manifest(src)
        except ValueError as e:
            sys.exit(f"not publishing the themes: {f}: {e}")
        version = str(m.get("version") or "")
        if not version:
            sys.exit(f"not publishing the themes: {f}'s manifest gives no version")
        name = f"{m['name']}-{version}.baudetheme".replace(" ", "-")
        shutil.copyfile(src, os.path.join(dest, name))
        with open(os.path.join(dest, name), "rb") as fh:
            sha = hashlib.sha256(fh.read()).hexdigest()
        compat = m.get("baude") if isinstance(m.get("baude"), dict) else {}
        listed.append({"name": m["name"], "title": str(m.get("title") or m["name"]), "version": version,
                       "description": str(m.get("description") or ""),
                       "baude": {k: compat[k] for k in ("wire_min", "wire_max") if isinstance(compat.get(k), int)},
                       "format": m["format"] if isinstance(m.get("format"), int) else 1,
                       "size": os.path.getsize(os.path.join(dest, name)), "sha256": sha, "url": f"themes/{name}"})
    with open(os.path.join(out, "themes.json"), "w") as fh:
        json.dump({"themes": listed}, fh, indent=1)
        fh.write("\n")
    return listed


def main():
    missing = [f"{name}-{t}.png" for name, _ in SHOTS for t in THEMES
               if not os.path.exists(os.path.join(MATRIX, f"{name}-{t}.png"))]
    if missing:
        sys.exit(f"missing from {os.path.normpath(MATRIX)}: {', '.join(missing)}\n"
                 "run tests/screenshots.py (macOS) or tests/screenshots.sh (Linux) first")
    shots = os.path.join(OUT, "shots")
    os.makedirs(shots, exist_ok=True)
    items = []
    for name, caption in SHOTS:
        for t in THEMES:
            src = os.path.join(MATRIX, f"{name}-{t}.png")
            full = webp(src, os.path.join(shots, f"{name}-{t}.webp"))
            small = webp(src, os.path.join(shots, f"{name}-{t}-sm.webp"), GRID_WIDTH)
        cap = html.escape(caption)
        items.append(
            f'    <figure class="shot"><a href="shots/{name}-light.webp" data-name="{name}">'
            f'<img src="shots/{name}-light-sm.webp" width="{small[0]}" height="{small[1]}" alt="{cap}" '
            f'loading="lazy" decoding="async"></a><figcaption>{cap}</figcaption></figure>')
    name, theme, box = CARD
    card = Image.open(os.path.join(MATRIX, f"{name}-{theme}.png")).convert("RGB").crop(box).resize((720, 720), Image.LANCZOS)
    card.save(os.path.join(OUT, "card.jpg"), "JPEG", quality=88, optimize=True, progressive=True)
    with open(os.path.join(HERE, "page.html")) as f:
        page = f.read().replace("<!-- SHOTS -->", "\n".join(items))
    with open(os.path.join(OUT, "index.html"), "w") as f:
        f.write(page)
    if not os.path.exists(APK):
        sys.exit(f"missing {os.path.normpath(APK)}: run npm run build:apk first")
    publish_apk(APK, OUT)
    daemon = publish_daemon(DAEMON_DIR, OUT)
    print(f"the Rust daemon, versionCode {daemon['daemons'][0]['versionCode']} -> baude-daemon.json" if daemon else
          f"no Rust daemon published (none staged in {DAEMON_DIR}: build_shots.py --daemon rust-v0.1.N)")
    themes = publish_themes(THEMES_DIR, OUT)
    print(f"{len(themes)} theme packages -> themes.json")
    total = sum(os.path.getsize(os.path.join(shots, n)) for n in os.listdir(shots))
    print(f"{len(SHOTS)} screenshots in two themes ({total / 1e6:.1f} MB) -> {os.path.relpath(OUT, HERE)}")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--daemon"] and len(sys.argv) == 3:
        stage_daemon(sys.argv[2])
    elif sys.argv[1:2] == ["--daemon"] and len(sys.argv) == 5 and sys.argv[3] == "--built":
        stage_daemon(sys.argv[2], built=sys.argv[4])
    elif sys.argv[1:]:
        sys.exit("usage: build_shots.py [--daemon rust-v0.1.N | --daemon <rust-next commit> --built DIR]")
    else:
        main()
