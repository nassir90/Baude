"""Theme packages on a host (baudelib/themes.py): a .baudetheme installed, listed with its size, SHA-256 and version,
its colours read from inside it, given back in parts by theme_file, and one that reaches outside itself refused. The
package is the app's own sample, Lanterns (android/tools/themes/sample.py)."""
import base64
import hashlib
import json
import os
import shutil
import sys
import tempfile
import unittest
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from baudelib import themes  # noqa: E402

SAMPLE = os.path.join(HERE, "..", "android", "app", "src", "test", "resources", "themes", "Lanterns.baudetheme")


class ThemePackages(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.was = os.environ.get("XDG_DATA_HOME")
        os.environ["XDG_DATA_HOME"] = self.dir
        os.environ["BAUDE_THEME_SITE"] = "0"  # (no look at the real site as themes are listed)
        self.pkg = os.path.join(self.dir, "Lanterns.baudetheme")
        shutil.copyfile(SAMPLE, self.pkg)

    def tearDown(self):
        if self.was is None:
            os.environ.pop("XDG_DATA_HOME", None)
        else:
            os.environ["XDG_DATA_HOME"] = self.was
        shutil.rmtree(self.dir)

    def test_installed_listed_and_fetched_in_parts(self):
        self.assertEqual(themes.install_package(self.pkg), "Lanterns")
        t = {t["name"]: t for t in themes.listing()}["Lanterns"]
        self.assertNotIn("error", t)
        self.assertEqual(t["dark"]["libadwaita.accent_bg_color"], "#d97333")  # (tokens.json read from the package)
        with open(self.pkg, "rb") as fh:
            whole = fh.read()
        self.assertEqual(t["package"], {"size": len(whole), "sha256": hashlib.sha256(whole).hexdigest(), "version": "1", "format": 1})
        got, offset = b"", 0
        while True:
            part = themes.package_part("Lanterns", offset, 1000)
            self.assertEqual(part["sha256"], t["package"]["sha256"])
            data = base64.b64decode(part["data"])
            if not data:
                break
            got += data
            offset += len(data)
        self.assertEqual(got, whole)

    def test_css_read_from_the_package(self):
        with zipfile.ZipFile(self.pkg, "a") as z:
            z.writestr("theme.css", "window { color: red; }\n")
        themes.install_package(self.pkg)
        self.assertIn("color: red", themes.theme("Lanterns")["css"])

    def test_one_reaching_outside_refused(self):
        bad = os.path.join(self.dir, "bad.baudetheme")
        with zipfile.ZipFile(bad, "w") as z:
            z.writestr("manifest.json", json.dumps({"name": "Bad"}))
            z.writestr("../escape.txt", "x")
        with self.assertRaises(ValueError):
            themes.install_package(bad)
        with zipfile.ZipFile(bad, "w") as z:  # (no manifest)
            z.writestr("scene.json", "{}")
        with self.assertRaises(ValueError):
            themes.install_package(bad)

    def test_no_package_no_part(self):
        themes.save("Plain", css="label {}\n")
        self.assertNotIn("package", themes.theme("Plain"))
        with self.assertRaises(ValueError):
            themes.package_part("Plain")


    def _with(self, version, compat=None, extra=b""):
        """The sample package as another version (its manifest's version and baude changed), at a path of its own."""
        out = os.path.join(self.dir, f"Lanterns-{version}.baudetheme")
        with zipfile.ZipFile(self.pkg) as zin, zipfile.ZipFile(out, "w") as z:
            for n in zin.namelist():
                data = zin.read(n)
                if n == "manifest.json":
                    m = json.loads(data)
                    m["version"] = version
                    if compat is not None:
                        m["baude"] = compat
                    data = json.dumps(m).encode()
                z.writestr(n, data)
            if extra:
                z.writestr("notes.txt", extra)
        return out

    def test_compat_listed_and_versions_ordered(self):
        themes.install_package(self._with("2", {"wire_min": 55}))
        self.assertEqual(themes.theme("Lanterns")["package"]["baude"], {"wire_min": 55})
        self.assertTrue(themes.newer("2026.11.29.1915", "2025.12.1"))
        self.assertTrue(themes.newer("1.10", "1.9"))
        self.assertFalse(themes.newer("1", "1"))
        self.assertTrue(themes.newer("1", ""))
        self.assertTrue(themes.works({"wire_min": 55}, 55))
        self.assertFalse(themes.works({"wire_min": 56}, 55))
        self.assertFalse(themes.works({"wire_max": 54}, 55))

    def test_site_index_published_and_taken_up(self):
        sys.path.insert(0, os.path.join(HERE, "..", "site"))
        import build_shots
        site = os.path.join(self.dir, "site-themes")
        os.makedirs(site)
        shutil.copyfile(self._with("3", {"wire_min": 1}, b"three"), os.path.join(site, "a.baudetheme"))
        shutil.copyfile(self._with("9", {"wire_min": 10_000}, b"nine"), os.path.join(site, "b.baudetheme"))  # (too new for any host)
        out = os.path.join(self.dir, "public")
        os.makedirs(out)
        listed = build_shots.publish_themes(site, out)
        self.assertEqual(sorted(t["version"] for t in listed), ["3", "9"])
        index = json.load(open(os.path.join(out, "themes.json")))["themes"]
        self.assertEqual({t["url"] for t in index}, {"themes/Lanterns-3.baudetheme", "themes/Lanterns-9.baudetheme"})
        self.assertEqual({t["format"] for t in index}, {1})  # (the sample's format)
        # (a host with version 1 here takes 3 from the site, not 9, which wants a newer Baude)
        themes.install_package(self.pkg)
        fetch = lambda url: open(os.path.join(out, url.split("https://site.test/")[1]), "rb").read()
        self.assertEqual(themes.site_update("https://site.test/themes.json", fetch), ["Lanterns"])
        self.assertEqual(themes.theme("Lanterns")["package"]["version"], "3")
        self.assertEqual(themes.site_update("https://site.test/themes.json", fetch), [])  # (up to date: nothing)


if __name__ == "__main__":
    unittest.main()
