"""File links read one way everywhere (baudelib.fileuri, BaudeInternal#556)."""
import unittest

from baudelib import fileuri


class FileUriTests(unittest.TestCase):
    def test_split(self):
        self.assertEqual(fileuri.split("file:///tmp/mockups/index.html"), ("/tmp/mockups/index.html", None))
        self.assertEqual(fileuri.split("file://localhost/a/b.py#L12"), ("/a/b.py", 12))
        self.assertEqual(fileuri.split("file:///a/b.py#L12-L20"), ("/a/b.py", 12))
        self.assertEqual(fileuri.split("/x/y.py:30:2"), ("/x/y.py", 30))
        self.assertEqual(fileuri.split("Makefile:12"), ("Makefile", 12))
        self.assertEqual(fileuri.split("app.py"), ("app.py", None))

    def test_web_urls_are_not_files(self):
        for url in ("https://example.com/a.html", "mailto:a@example.com", "baude://chat/x"):
            self.assertIsNone(fileuri.split(url), url)

    def test_spellings(self):
        self.assertEqual(fileuri.spellings("/tmp/a%20b.txt"), ["/tmp/a%20b.txt", "/tmp/a b.txt"])
        self.assertEqual(fileuri.spellings("/tmp/ab.txt"), ["/tmp/ab.txt"])

    def test_as_path(self):
        self.assertEqual(fileuri.as_path("file:///a.py#L12"), "/a.py:12")
        self.assertEqual(fileuri.as_path("file:///a.py#L12-L20"), "/a.py:12")
        self.assertEqual(fileuri.as_path("file:///a.py"), "/a.py")

    def test_strip(self):
        self.assertEqual(fileuri.strip("file:///tmp/x.html"), "/tmp/x.html")
        self.assertEqual(fileuri.strip(" /tmp/x.html "), "/tmp/x.html")


if __name__ == "__main__":
    unittest.main()
