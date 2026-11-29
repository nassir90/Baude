"""Theme packages on a host (baudelib/themes.py): a .baudetheme installed, listed with its size and SHA-256, its
colours read from inside it, given back in parts by theme_file, and one that reaches outside itself refused."""
import base64
import hashlib
import json
import os
import shutil
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tools"))
from baudelib import themes  # noqa: E402
import baudetheme  # noqa: E402

SAMPLE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "themes", "snowglobe")


class ThemePackages(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.was = os.environ.get("XDG_DATA_HOME")
        os.environ["XDG_DATA_HOME"] = self.dir
        self.pkg = os.path.join(self.dir, "snowglobe.baudetheme")
        baudetheme.pack(SAMPLE, self.pkg)

    def tearDown(self):
        if self.was is None:
            os.environ.pop("XDG_DATA_HOME", None)
        else:
            os.environ["XDG_DATA_HOME"] = self.was
        shutil.rmtree(self.dir)

    def test_packed_with_its_colours(self):
        with zipfile.ZipFile(self.pkg) as z:
            names = set(z.namelist())
            colours = json.loads(z.read("colours.json"))
        self.assertTrue({"manifest.json", "tokens.json", "scene/index.html", "colours.json"} <= names)
        self.assertEqual(colours["light"]["libadwaita.accent_bg_color"], "#3a4a9a")

    def test_installed_listed_and_fetched_in_parts(self):
        self.assertEqual(themes.install_package(self.pkg), "Snowglobe")
        listed = {t["name"]: t for t in themes.listing()}
        t = listed["Snowglobe"]
        self.assertNotIn("error", t)
        self.assertEqual(t["dark"]["libadwaita.accent_bg_color"], "#6a7ad8")  # (tokens.json read from the package)
        with open(self.pkg, "rb") as fh:
            whole = fh.read()
        self.assertEqual(t["package"], {"size": len(whole), "sha256": hashlib.sha256(whole).hexdigest(), "version": "1.0"})
        got, offset = b"", 0
        while True:
            part = themes.package_part("Snowglobe", offset, 1000)
            data = base64.b64decode(part["data"])
            if not data:
                break
            got += data
            offset += len(data)
        self.assertEqual(got, whole)

    def test_one_reaching_outside_refused(self):
        bad = os.path.join(self.dir, "bad.baudetheme")
        with zipfile.ZipFile(bad, "w") as z:
            z.writestr("manifest.json", json.dumps({"name": "Bad"}))
            z.writestr("../escape.txt", "x")
        with self.assertRaises(ValueError):
            themes.install_package(bad)
        with zipfile.ZipFile(bad, "w") as z:
            z.writestr("scene/index.html", "")
        with self.assertRaises(ValueError):
            themes.install_package(bad)

    def test_no_package_no_part(self):
        themes.save("Plain", css="label {}\n")
        self.assertNotIn("package", themes.theme("Plain"))
        with self.assertRaises(ValueError):
            themes.package_part("Plain")


if __name__ == "__main__":
    unittest.main()
