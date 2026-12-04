"""Phone feedback's captures, kept on a host with the note."""
import base64
import json
import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

from baudelib.serverrun import ServerRunning


PNG = b"\x89PNG\r\n\x1a\n" + b"capture"


class PhoneFeedbackTests(unittest.TestCase):
    def test_capture_is_kept_with_note_and_not_uploaded(self):
        cap = {"png": base64.b64encode(PNG).decode(), "width": 20, "height": 10, "regions": [[2, 3, 8, 5]]}
        captures = ServerRunning._feedback_captures([cap])
        with tempfile.TemporaryDirectory() as home, patch.dict(os.environ, {"XDG_DATA_HOME": home}):
            host = object.__new__(ServerRunning)
            host.state_dir = home
            host.feedback_lock = threading.Lock()
            host.feedback_filed = {}
            host.log = lambda *_: None
            sent = []

            class Gh:
                @staticmethod
                def upload_note_pictures(*_a, **_k):  # (no repo to put pictures on here: kept with the note)
                    return {}

                def gh(self, *args, body=None, **_kw):
                    if args[1] == "list":
                        return True, "[]"
                    sent.append(body)
                    return True, "https://github.com/example/repo/issues/12"

            replies = []
            host._file_feedback(Gh(), "android-example", "A broken screen", ["session: abc"], captures,
                                "A broken screen", "sent `baude-note-android-example`", "`baude-note-android-example`",
                                "example/repo", lambda *a, **k: replies.append((a, k)))
            folder = os.path.join(home, "baude", "feedback", "android-android-example")
            self.assertEqual((Path(folder) / "capture-1.png").read_bytes(), PNG)
            self.assertIn("## Capture 1", (Path(folder) / "feedback.md").read_text())
            self.assertEqual(json.loads((Path(folder) / "captures.json").read_text())[0]["regions"], [[2, 3, 8, 5]])
            self.assertEqual(json.loads((Path(folder) / "issue.json").read_text())["number"], 12)
            self.assertIn("kept with the note", sent[0])
            self.assertNotIn(cap["png"], sent[0])
            self.assertEqual(replies[0][0], ("feedback_filed",))

    def test_rejects_oversize_and_outside_regions(self):
        cap = {"png": base64.b64encode(PNG).decode(), "width": 20, "height": 10, "regions": [[15, 3, 8, 5]]}
        with self.assertRaisesRegex(ValueError, "regions"):
            ServerRunning._feedback_captures([cap])
        cap["regions"] = []
        cap["png"] = base64.b64encode(PNG + b"x" * 3_750_000).decode()
        with self.assertRaisesRegex(ValueError, "image limit"):
            ServerRunning._feedback_captures([cap])


if __name__ == "__main__":
    unittest.main()
