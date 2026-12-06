"""themepackage — a theme package (.baudetheme, android/README-themes.md) as the desktop apps draw it: the one in this
machine's themes folder (baudelib.themes.package_path), unpacked once into a cache folder named by its SHA-256
($XDG_CACHE_HOME/baude/theme-packages/<sha256>/), its manifest, skin.json and scene.json read from there, its fonts
given to Pango, its pictures decoded. Read only while a theme with a package is drawn (themelook)."""
import json
import os
import shutil
import sys
import zipfile

from baudelib import paths, themes

TOTAL_MAX = 200 * 1024 * 1024  # (unpacked, at most)
FORMAT = 3  # (the newest package format the desktop draws, as the phone's ThemePackage.FORMAT: 1, the first; 2,
# refraction (sceneColor), floating slots and slot sources, the blob and orbs skins; 3, a plain skin and its keys. One
# newer is drawn as its colours)
KEPT = 3  # (packages kept unpacked: the newest few)
FONT_FILES = (".ttf", ".otf", ".ttc")  # (what's given to Pango from a package's fonts/)
_fonts = {}  # (a font file's path: the family Pango knows it by, once it's been added)


def cache_root():
    return paths.cache_dir("baude", "theme-packages")


class ThemePackage:
    def __init__(self, folder, manifest, sha256):
        self.dir, self.manifest, self.sha256 = folder, manifest, sha256
        self.name = manifest.get("name") or os.path.basename(folder)
        self.scene = self.json(manifest.get("scene"))
        self.skin = self.json(manifest.get("skin"))

    def file(self, path):
        """path inside the package, if it's a file there (and doesn't lead out of it)."""
        if not isinstance(path, str) or not path:
            return None
        full = os.path.realpath(os.path.join(self.dir, path))
        return full if full.startswith(os.path.realpath(self.dir) + os.sep) and os.path.isfile(full) else None

    def bytes(self, path):
        f = self.file(path)
        if f is None:
            return None
        with open(f, "rb") as fh:
            return fh.read()

    def text(self, path):
        data = self.bytes(path)
        return None if data is None else data.decode("utf-8")

    def json(self, path):
        try:
            text = self.text(path)
            return json.loads(text) if text else None
        except ValueError as e:
            print(f"baude: {self.name}'s {path} isn't JSON: {e}", file=sys.stderr)
            return None

    def font(self, key):
        """The family of the skin's font key (fonts.title, fonts.label), added to Pango's fonts; None without one."""
        path = self.file(((self.skin or {}).get("fonts") or {}).get(key))
        return font_family(path) if path else None

    def give_fonts(self):
        """Every font in the package's fonts/ given to Pango (once each), so its theme.css can name their families
        (IceWM's whole look is in DejaVu Sans, a font a Mac doesn't have): the families it could add."""
        try:
            names = sorted(os.listdir(os.path.join(self.dir, "fonts")))
        except OSError:
            return []
        paths = [self.file("fonts/" + n) for n in names if n.lower().endswith(FONT_FILES)]
        return [family for path in paths if path and (family := font_family(path))]


def font_family(path):
    """A font file given to Pango (once): its family's name, or None if it can't be."""
    if path in _fonts:
        return _fonts[path]
    family = None
    try:
        import gi
        gi.require_version("PangoCairo", "1.0")
        from gi.repository import PangoCairo
        fm = PangoCairo.FontMap.get_default()
        before = {f.get_name() for f in fm.list_families()}
        if fm.add_font_file(path):
            fm.changed()
            after = [f.get_name() for f in fm.list_families() if f.get_name() not in before]
            family = after[0] if after else _family_named(path, fm)
    except Exception as e:  # noqa: BLE001 (a font that can't be added: the app's own is drawn instead)
        print(f"baude: a theme's font {os.path.basename(path)}: {e}", file=sys.stderr)
    _fonts[path] = family
    return family


def _family_named(path, fm):
    """The family of a font added again (or one the system has already): guessed from its file's name."""
    stem = os.path.splitext(os.path.basename(path))[0].split("-")[0]
    names = {f.get_name().replace(" ", "").lower(): f.get_name() for f in fm.list_families()}
    return names.get(stem.lower())


def load(name):
    """name's package (the one in this machine's themes folder), unpacked if it isn't yet: a ThemePackage, or None
    with none. ValueError, saying why, for a package that can't be read."""
    path = themes.package_path(name)
    info = themes.package(name)
    if info is None:
        return None
    sha = info["sha256"]
    where = os.path.join(cache_root(), sha)
    if not os.path.isfile(os.path.join(where, "manifest.json")):
        _unpack(path, where)
    try:
        with open(os.path.join(where, "manifest.json"), encoding="utf-8") as fh:
            manifest = json.load(fh)
    except (OSError, ValueError) as e:
        raise ValueError(f"its manifest.json can't be read: {e}") from None
    try:
        os.utime(where)
    except OSError:
        pass
    return ThemePackage(where, manifest, sha)


def _unpack(path, where):
    themes.read_manifest(path)  # (its names checked: none leads outside it)
    tmp = where + ".incoming"
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    total = 0
    try:
        with zipfile.ZipFile(path) as z:
            for info in z.infolist():
                total += info.file_size
                if total > TOTAL_MAX:
                    raise ValueError(f"it unpacks to over {TOTAL_MAX // (1024 * 1024)} MB")
            z.extractall(tmp)
        os.replace(tmp, where)
    except (OSError, zipfile.BadZipFile) as e:
        raise ValueError(str(e)) from None
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    _prune(keep=where)


def _prune(keep):
    """Only the newest few unpacked packages kept."""
    root = cache_root()
    try:
        kept = sorted((os.path.join(root, d) for d in os.listdir(root) if not d.endswith(".incoming")),
                      key=os.path.getmtime, reverse=True)
    except OSError:
        return
    for old in kept[KEPT:]:
        if old != keep:
            shutil.rmtree(old, ignore_errors=True)


def decode_image(data):
    """A picture's bytes (PNG, JPEG) decoded: (pixels, width, height, channels), its rows packed top first; None if
    it can't be."""
    import gi
    gi.require_version("GdkPixbuf", "2.0")
    from gi.repository import GdkPixbuf, GLib
    try:
        loader = GdkPixbuf.PixbufLoader()
        loader.write(data)
        loader.close()
        pb = loader.get_pixbuf()
    except GLib.Error:
        return None
    if pb is None:
        return None
    w, h, n, stride = pb.get_width(), pb.get_height(), pb.get_n_channels(), pb.get_rowstride()
    raw = pb.read_pixel_bytes().get_data()
    row = w * n
    if stride != row:
        raw = b"".join(raw[y * stride:y * stride + row] for y in range(h))
    return raw, w, h, n
