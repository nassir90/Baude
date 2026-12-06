"""themes — the themes this machine's host keeps (the themes, theme_save and theme_remove ops) and what each comes to:
a folder, $XDG_DATA_HOME/baude/themes/<name>/, holding theme.css (GTK CSS, for the desktop apps, drawn over all of
theirs) and tokens.json (colours over schema/tokens', for every app, the phone's too). Either may be left out.

tokens.json is a resolver document as schema/tokens/baude.resolver.json is (W3C Design Tokens, 2025.10), its sources
written in it: its sets go over Baude's own, then its theme modifier's light or dark context over Baude's light or
dark. A theme sets colours only, and only libadwaita's and baude's (the groups every app draws in): the phone's
measures are made as it's built. What it comes to is worked out here, for every app alike: each colour that isn't
Baude's own, light and dark, as #rrggbb or #rrggbbaa (a colour another is made of, set, makes that one too). No GTK.

A theme.css styles the apps' own classes (theming.CSS has them) and GTK's; a few are there for themes alone: the
sessions sidebar itself (and Record's left bar) is .baude-sidebar (.session-sidebar is its rows' look, which others share), its top (New
session down to the search) .sidebar-top, each chat's row in it .chat-row (a sub-chat's .sub-row too; a folder's heading
has neither), and the Inbox is .inbox-page, in its own pane (its tabs: .inbox-tabs, a .baude-inside as the chat's is).
The composer's Send is .composer-send (a Stop too, while a reply comes: then .destructive-action), and an empty chat's
greeting (a package's skin.json welcome) .chat-greeting.
Pictures go in as data: URLs (url("data:image/jpeg;base64,...")), the file staying under SIZE_MAX.
While a desktop app draws a package's scene behind a window, that window has .scene-on (themescene: added as the scene
is put in, taken off when it's taken away or can't be drawn; kept while it's paused, its last frame showing), with
.scene-home, .scene-chat or .scene-inbox for the shot: a theme.css scopes a still picture of its scene, a fallback for
an app that doesn't draw it, to window:not(.scene-on), so the live scene shows through instead.

A theme may keep a package too, <name>/package.baudetheme: a zip of manifest.json (its name, version, credits, what
its skin and scene are), tokens.json and theme.css (read from it where the folder has none of its own), colours.json
(its colours worked out, for a phone with no host), skin.json, skin/ and fonts/ (the look of the apps' own views)
and its scene (scene.json with glTF models, textures and GLSL, drawn behind the phone's views and the desktop apps'
windows; android/README-themes.md has the format). Its manifest may give options (options()): choices a person
picks for themselves (a sidebar drawn one way or another), each choice's CSS drawn after its theme.css; what's picked
is kept per person in settings.json's theme_options, by theme (option_css). The themes op says it has one (its size and SHA-256), and
theme_file gives it in parts for the phone, or another machine's desktop apps, to install. install_package() puts a
.baudetheme file here (python3 -m baudelib.themes install FILE)."""
import copy
import json
import os
import re
import shutil
import sys
import hashlib
import zipfile

from baudelib import atomicfile, paths, tokens

GROUPS = ("libadwaita", "baude")  # (what a theme's colours may set)
CONTEXTS = ("light", "dark")
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9 _-]{0,39}")
CSS_FILE, TOKENS_FILE = "theme.css", "tokens.json"
SIZE_MAX = 256 * 1024  # (a theme's file, at most)
PACKAGE_FILE = "package.baudetheme"
PACKAGE_MAX = 64 * 1024 * 1024  # (a package, at most)
PART_MAX = PART_DEFAULT = 1024 * 1024  # (theme_file's parts: 1 MiB, 1.4 MB once base64-encoded)
ALPHA = re.compile(r"alpha\(\{([\w.-]+)\}, ([\d.]+)\)")  # (a colour made of another: dev.baude.gtk's)


def folder():
    return paths.data_dir("baude", "themes")


def check_name(name):
    if not isinstance(name, str) or not NAME.fullmatch(name):
        raise ValueError("A theme's name is 1 to 40 letters, digits, spaces, - or _, starting with a letter or digit.")
    return name


def names():
    """The themes here, by name, in order."""
    try:
        listed = os.listdir(folder())
    except OSError:
        return []
    return sorted((n for n in listed if NAME.fullmatch(n) and any(
        os.path.isfile(os.path.join(folder(), n, f)) for f in (CSS_FILE, TOKENS_FILE, PACKAGE_FILE))), key=str.lower)


def files(name):
    """A theme's files as they're written: {"css": text or None, "tokens": data or None}; None if it isn't here."""
    where = os.path.join(folder(), check_name(name))
    if not os.path.isdir(where):
        return None
    out = {"css": None, "tokens": None}
    for key, f in (("css", CSS_FILE), ("tokens", TOKENS_FILE)):
        try:
            with open(os.path.join(where, f), encoding="utf-8") as fh:
                text = fh.read(SIZE_MAX + 1)
        except FileNotFoundError:
            text = _from_package(name, f)
            if text is None:
                continue
        if len(text) > SIZE_MAX:
            raise ValueError(f"{name}'s {f} is over {SIZE_MAX // 1024} KB.")
        if key == "css":
            out["css"] = text
        else:
            try:
                out["tokens"] = json.loads(text)
            except ValueError as e:
                raise ValueError(f"{name}'s {f} isn't JSON: {e}") from None
    return out


def _from_package(name, f):
    """f's text in name's package, if it has one with f in it."""
    path = package_path(name)
    if not os.path.isfile(path):
        return None
    try:
        with zipfile.ZipFile(path) as z:
            with z.open(f) as fh:
                return fh.read(SIZE_MAX + 1).decode("utf-8")
    except (KeyError, OSError, zipfile.BadZipFile, UnicodeDecodeError):
        return None


def package_path(name):
    return os.path.join(folder(), check_name(name), PACKAGE_FILE)


_shas = {}  # (path: (mtime, size, sha256), so a package is hashed once while it's unchanged)


def package(name):
    """name's package as the wire has it (ThemePackage.json): its size, SHA-256 and version; None with none."""
    path = package_path(name)
    try:
        st = os.stat(path)
    except OSError:
        return None
    kept = _shas.get(path)
    if not kept or kept[:2] != (st.st_mtime_ns, st.st_size):
        h = hashlib.sha256()
        with open(path, "rb") as fh:
            for block in iter(lambda: fh.read(1 << 20), b""):
                h.update(block)
        kept = _shas[path] = (st.st_mtime_ns, st.st_size, h.hexdigest())
    out = {"size": st.st_size, "sha256": kept[2]}
    try:
        with zipfile.ZipFile(path) as z:
            manifest = json.loads(z.read("manifest.json"))
        version = manifest.get("version")
        if isinstance(version, str) and version:
            out["version"] = version
        if c := compat(manifest):
            out["baude"] = c
        if isinstance(manifest.get("format"), int):
            out["format"] = manifest["format"]
        if opts := options(manifest):
            out["options"] = opts
    except (KeyError, OSError, ValueError, zipfile.BadZipFile, AttributeError):
        pass
    return out


OPTION_ID = re.compile(r"[a-z0-9][a-z0-9_-]{0,31}")
OPTIONS_MAX, CHOICES_MAX, TITLE_MAX = 8, 8, 40  # (a manifest's options, each one's choices, a title's length, at most)


def options(manifest):
    """A package manifest's options (its "options", schema/types/ThemeOption.json), checked: each {id, title, choices:
    [{id, title, css?}], default}, its default its own default if that's one of its choices, else its first choice. An
    option or choice that isn't as one is left out (an option left with no choices too)."""
    out = []
    listed = manifest.get("options") if isinstance(manifest, dict) else None
    for o in listed if isinstance(listed, list) else []:
        if not isinstance(o, dict) or not isinstance(o.get("id"), str) or not OPTION_ID.fullmatch(o["id"]) \
                or any(o["id"] == kept["id"] for kept in out):
            continue
        choices = []
        for c in o.get("choices") if isinstance(o.get("choices"), list) else []:
            if not isinstance(c, dict) or not isinstance(c.get("id"), str) or not OPTION_ID.fullmatch(c["id"]) \
                    or any(c["id"] == kept["id"] for kept in choices):
                continue
            choice = {"id": c["id"], "title": _title(c.get("title"), c["id"])}
            if isinstance(c.get("css"), str) and c["css"]:
                choice["css"] = c["css"]
            choices.append(choice)
        if not choices:
            continue
        ids = [c["id"] for c in choices[:CHOICES_MAX]]
        out.append({"id": o["id"], "title": _title(o.get("title"), o["id"]), "choices": choices[:CHOICES_MAX],
                    "default": o["default"] if o.get("default") in ids else ids[0]})
    return out[:OPTIONS_MAX]


def _title(value, fallback):
    return value.strip()[:TITLE_MAX] if isinstance(value, str) and value.strip() else fallback


def picked_choices(opts, picks):
    """Each option's choice: picks' (an {option id: choice id}, settings.json's theme_options for the theme) where it's
    one of its choices, else its default. {option id: choice}."""
    picks = picks if isinstance(picks, dict) else {}
    out = {}
    for o in opts:
        want = picks.get(o["id"])
        out[o["id"]] = next((c for c in o["choices"] if c["id"] == want), None) or \
            next(c for c in o["choices"] if c["id"] == o["default"])
    return out


def option_css(name, picks):
    """The CSS of the choices picked (picks: settings.json's theme_options for name) of name's package's options, in
    their order, to draw after its theme.css; "" with none (a theme without a package, or options)."""
    info = package(name) if NAME.fullmatch(name or "") else None
    opts = (info or {}).get("options") or []
    parts = []
    for o in opts:
        choice = picked_choices([o], picks)[o["id"]]
        if choice.get("css") and (text := _from_package(name, choice["css"])) is not None:
            if len(text) <= SIZE_MAX:
                parts.append(text)
            else:
                print(f"themes: {name}'s {choice['css']} is over {SIZE_MAX // 1024} KB", file=sys.stderr)
    return "\n".join(parts)


def compat(manifest):
    """The Baude wire versions a package's manifest says it works with ({wire_min, wire_max}, either left out), or {}."""
    c = manifest.get("baude") if isinstance(manifest, dict) else None
    return {k: c[k] for k in ("wire_min", "wire_max") if isinstance(c, dict) and isinstance(c.get(k), int)}


def works(c, wire_version=None):
    """Whether a package of compat c (compat()) works with this wire version (this host's, if none's given)."""
    from baudelib import wire
    v = wire.VERSION if wire_version is None else wire_version
    return c.get("wire_min", 0) <= v and (c.get("wire_max") is None or v <= c["wire_max"])


def newer(a, b):
    """Whether version a is newer than b: their numbers compared in turn ("2026.11.29.1915" > "2025.12.1"); any
    version is newer than none."""
    def parts(v):
        return [int(n) for n in re.findall(r"\d+", v or "")]
    return bool(a) and parts(a) > parts(b)


SITE_INDEX = "https://mpts.ie/apps/baude/themes.json"  # (the site's theme index: site/build_shots.py's publish_themes)
SITE_EVERY_S = 3600  # (how often a host looks there, at most, as its themes are listed)
_site = {"at": 0.0}


def site_update(index_url=SITE_INDEX, fetch=None):
    """Each theme kept here as a package brought up to date from the site's index: the newest version of it there
    newer than the one here and working with this host's wire version, downloaded, checked against the index's size
    and sha256, and installed. The names updated."""
    import urllib.parse
    import urllib.request
    fetch = fetch or (lambda url: urllib.request.urlopen(urllib.request.Request(
        url, headers={"Cache-Control": "no-cache", "User-Agent": "baude-host"}), timeout=60).read())
    index = json.loads(fetch(index_url)).get("themes") or []
    updated = []
    for name in names():
        here = package(name)
        if here is None:
            continue
        offered = [t for t in index if isinstance(t, dict) and t.get("name") == name and works(t.get("baude") or {})
                   and newer(str(t.get("version") or ""), here.get("version", ""))]
        if not offered:
            continue
        best = offered[0]
        for t in offered[1:]:
            if newer(str(t["version"]), str(best["version"])):
                best = t
        data = fetch(urllib.parse.urljoin(index_url, best["url"]))
        if len(data) != best.get("size") or hashlib.sha256(data).hexdigest() != best.get("sha256"):
            continue  # (not what the index says: left as it is, looked at again later)
        tmp = os.path.join(folder(), name, PACKAGE_FILE + ".site")
        with open(tmp, "wb") as fh:
            fh.write(data)
        try:
            install_package(tmp)
            updated.append(name)
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)
    return updated


def _site_soon():
    """The site looked at for newer packages, in the background, if it wasn't in the last SITE_EVERY_S (and
    BAUDE_THEME_SITE isn't "0": tests)."""
    import threading
    import time
    if os.environ.get("BAUDE_THEME_SITE") == "0" or time.time() - _site["at"] < SITE_EVERY_S:
        return
    _site["at"] = time.time()

    def run():
        try:
            site_update()
        except Exception as e:  # (offline, the site down: looked at again later)
            print(f"themes: the site: {e}", file=sys.stderr)
    threading.Thread(target=run, name="themes-site", daemon=True).start()


def package_part(name, offset=0, length=None):
    """A part of name's package (theme_file): {name, offset, size, sha256, data (base64)}. ValueError if it has none."""
    import base64
    info = package(name)
    if info is None:
        raise ValueError(f"{name} has no package.")
    offset = max(0, int(offset or 0))
    length = min(PART_MAX, max(1, int(length or PART_DEFAULT)))
    with open(package_path(name), "rb") as fh:
        fh.seek(offset)
        data = fh.read(length)
    return {"name": name, "offset": offset, "size": info["size"], "sha256": info["sha256"],
            "data": base64.b64encode(data).decode("ascii")}


def read_manifest(path):
    """A .baudetheme's manifest.json, checked: ValueError, saying what's wrong, if it isn't a theme package."""
    if os.path.getsize(path) > PACKAGE_MAX:
        raise ValueError(f"A theme package is at most {PACKAGE_MAX // (1024 * 1024)} MB.")
    try:
        with zipfile.ZipFile(path) as z:
            for info in z.infolist():
                parts = info.filename.replace("\\", "/").split("/")
                if info.filename.startswith("/") or ".." in parts:
                    raise ValueError(f"{info.filename}: a package's files stay inside it.")
            manifest = json.loads(z.read("manifest.json"))
    except KeyError:
        raise ValueError("A theme package has a manifest.json at its top.") from None
    except zipfile.BadZipFile:
        raise ValueError("A theme package is a zip file.") from None
    if not isinstance(manifest, dict):
        raise ValueError("manifest.json is an object.")
    check_name(manifest.get("name"))
    return manifest


def install_package(path):
    """A .baudetheme put here, as the theme its manifest names (its folder's package.baudetheme, replacing one there):
    its name. Its tokens are checked as a theme's are."""
    manifest = read_manifest(path)
    name = manifest["name"]
    with zipfile.ZipFile(path) as z:
        if "tokens.json" in z.namelist():
            colours(json.loads(z.read("tokens.json")))
    with open(path, "rb") as f:
        atomicfile.write(os.path.join(folder(), name, PACKAGE_FILE), f.read(), strict=True)
    return name


def _sources(doc, context):
    """The token trees a theme's resolver document puts over Baude's for context, in its order."""
    if not isinstance(doc, dict):
        raise ValueError("tokens.json is a resolver document: {\"sets\": ..., \"modifiers\": {\"theme\": "
                         "{\"contexts\": {\"light\": [...], \"dark\": [...]}}}}.")
    order = doc.get("resolutionOrder") or ([{"$ref": f"#/sets/{s}"} for s in doc.get("sets") or {}] +
                                           [{"$ref": f"#/modifiers/{m}"} for m in doc.get("modifiers") or {}])
    out = []
    for step in order:
        ref = step.get("$ref", "") if isinstance(step, dict) else ""
        parts = ref.split("/")
        if len(parts) != 3 or parts[0] != "#" or parts[1] not in ("sets", "modifiers"):
            raise ValueError(f"tokens.json: {ref!r} isn't a set or a modifier of its own (#/sets/<name>).")
        part = (doc.get(parts[1]) or {}).get(parts[2])
        if not isinstance(part, dict):
            raise ValueError(f"tokens.json: there's no {ref}.")
        if parts[1] == "modifiers":
            contexts = part.get("contexts") or {}
            if set(contexts) - set(CONTEXTS):
                raise ValueError("tokens.json: a modifier's contexts are light and dark.")
            part = contexts.get(context) or []
        else:
            part = part.get("sources") or []
        for source in part:
            if not isinstance(source, dict) or "$ref" in source:
                raise ValueError("tokens.json: its sources are written in it (no $ref to other files).")
            out.append(source)
    return out


def _flat(node, path=(), kind=None, ext=None, into=None):
    """Every token under node, by its dotted path: (its $value, its $type, its $extensions)."""
    into = {} if into is None else into
    kind, ext = node.get("$type", kind), {**(ext or {}), **node.get("$extensions", {})}
    if "$value" in node:
        into[".".join(path)] = (node["$value"], kind, ext)
        return into
    for k, v in node.items():
        if not k.startswith("$") and isinstance(v, dict):
            _flat(v, path + (k,), kind, ext, into)
    return into


def _rgba(value, where):
    """A colour's value as (r, g, b, a), 0 to 1: sRGB's components, or its hex alone."""
    if not isinstance(value, dict):
        raise ValueError(f"{where}: a colour is {{\"colorSpace\": \"srgb\", \"components\": [r, g, b], "
                         "\"alpha\"?: a}} or {\"hex\": \"#rrggbb\"}, or an alias ({libadwaita.view_bg_color}).")
    if "components" in value:
        if value.get("colorSpace", "srgb") != "srgb":
            raise ValueError(f"{where}: a theme's colours are sRGB.")
        c = value["components"]
        if not (isinstance(c, list) and len(c) == 3 and all(isinstance(x, (int, float)) and 0 <= x <= 1 for x in c)):
            raise ValueError(f"{where}: components are three numbers from 0 to 1.")
        rgb = list(c)
    elif isinstance(value.get("hex"), str) and re.fullmatch(r"#[0-9a-fA-F]{6}", value["hex"]):
        rgb = [int(value["hex"][i:i + 2], 16) / 255 for i in (1, 3, 5)]
    else:
        raise ValueError(f"{where}: a colour needs its components or its hex.")
    a = value.get("alpha", 1)
    if not isinstance(a, (int, float)) or not 0 <= a <= 1:
        raise ValueError(f"{where}: alpha is from 0 to 1.")
    return (*rgb, a)


def _resolve(flat, path, seen=()):
    """path's colour as (r, g, b, a), its aliases followed."""
    if path in seen:
        raise ValueError(f"tokens.json: an alias's loop, {' -> '.join(seen + (path,))}")
    if path not in flat:
        raise ValueError(f"tokens.json: there's no token {path}.")
    value, kind, _ext = flat[path]
    if kind != "color":
        raise ValueError(f"{path} is a {kind}: a theme sets colours.")
    if (to := tokens.alias(value)) is not None:
        return _resolve(flat, to, seen + (path,))
    return _rgba(value, path)


def hex_of(rgba):
    r, g, b, a = (round(x * 255) for x in rgba)
    return f"#{r:02x}{g:02x}{b:02x}" + (f"{a:02x}" if a < 255 else "")


def _colour(flat, path, set_=()):
    """path's colour in flat: one made of another (dev.baude.gtk's alpha({other}, n)) as GTK's CSS makes it, unless
    the theme sets it itself."""
    made = ALPHA.fullmatch(flat[path][2].get(tokens.GTK, "")) if path not in set_ else None
    if made and made.group(1) in flat:
        r, g, b, a = _resolve(flat, made.group(1))
        return r, g, b, a * float(made.group(2))
    return _resolve(flat, path)


def colours(doc):
    """What a theme's tokens.json comes to: {"light": {path: hex}, "dark": {path: hex}}, each colour of libadwaita's
    and baude's that isn't Baude's own. ValueError, saying what's wrong, for one that isn't as a theme's is."""
    out = {}
    for context in CONTEXTS:
        base = tokens.tree(context)
        own, merged, set_ = _flat(base), copy.deepcopy(base), set()
        for source in _sources(doc, context) if doc is not None else ():
            for path in _flat(source):
                if path.split(".")[0] not in GROUPS:
                    raise ValueError(f"{path}: a theme sets libadwaita's and baude's colours only.")
                if path not in own:
                    raise ValueError(f"tokens.json: there's no token {path} (schema/tokens has those it can set).")
                set_.add(path)
            tokens._merge(merged, copy.deepcopy(source))
        flat = _flat(merged)
        out[context] = {}
        for path, (_value, kind, _ext) in flat.items():
            if path.split(".")[0] in GROUPS and kind == "color":
                if (now := hex_of(_colour(flat, path, set_))) != hex_of(_colour(own, path)):
                    out[context][path] = now
    return out


def theme(name):
    """A theme as the wire has it (Theme.json): its name, its CSS and its colours light and dark; an error in place
    of them if its files aren't as a theme's are."""
    try:
        f = files(name)
        if f is None:
            return {"name": name, "error": f"There's no theme {name}."}
        out = {"name": name, "css": f["css"] or "", **colours(f["tokens"])}
        if (pkg := package(name)) is not None:
            out["package"] = pkg
        return out
    except (OSError, ValueError) as e:
        return {"name": name, "error": str(e)}


def listing():
    if any(os.path.isfile(package_path(n)) for n in names()):
        _site_soon()  # (a theme here that's a package: kept up to date from the site's index)
    return [theme(n) for n in names()]


def save(name, css=None, tokens_doc=None):
    """A theme written (made, or its files replaced), once its tokens are checked: what it had before
    ({"css", "tokens"}, or None if it's new), for its undo."""
    check_name(name)
    if css is not None and (not isinstance(css, str) or len(css.encode()) > SIZE_MAX):
        raise ValueError(f"A theme's CSS is text, at most {SIZE_MAX // 1024} KB.")
    if css is None and tokens_doc is None:
        raise ValueError("A theme has CSS, tokens or both.")
    if tokens_doc is not None:
        colours(tokens_doc)
        if len(json.dumps(tokens_doc).encode()) > SIZE_MAX:
            raise ValueError(f"A theme's tokens are at most {SIZE_MAX // 1024} KB.")
    before = files(name)
    where = os.path.join(folder(), name)
    os.makedirs(where, exist_ok=True)
    for f, data in ((CSS_FILE, css), (TOKENS_FILE, None if tokens_doc is None else json.dumps(tokens_doc, indent=2))):
        path = os.path.join(where, f)
        if data is None:
            if os.path.exists(path):
                os.remove(path)
            continue
        atomicfile.write(path, data, strict=True)
    return before


def remove(name):
    """A theme taken away: what it had ({"css", "tokens"}), for its undo; None if it wasn't here."""
    before = files(name)
    if before is not None:
        shutil.rmtree(os.path.join(folder(), name))
    return before


if __name__ == "__main__":  # (python3 -m baudelib.themes install FILE: a .baudetheme kept here)
    import sys
    if len(sys.argv) == 3 and sys.argv[1] == "install":
        try:
            print(f"Installed {install_package(sys.argv[2])} in {folder()}.")
        except (OSError, ValueError) as e:
            sys.exit(str(e))
    else:
        sys.exit("python3 -m baudelib.themes install FILE.baudetheme")
