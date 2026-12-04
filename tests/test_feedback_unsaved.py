"""Send Feedback with the disk full (BaudeInternal#537): the note isn't half written, it's kept in memory
(UnsavedNote) and filed from there, its captures' pictures put up from their bytes."""
import errno
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import gi  # noqa: E402
gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
import feedback  # noqa: E402
import fixes  # noqa: E402

PNG = b"\x89PNG\r\n\x1a\n" + b"\0" * 32


class Cap:
    width, height, regions, items = 20, 10, [[1, 1, 4, 4]], []
    png = PNG

    def text_in(self, _region):
        return [{"text": "Send"}]

    def page_text(self):
        return "Send"

    def marked_png(self, _renderer, _win):
        return PNG + b"marked"


class Draft:
    text, send_transcript, captures = "The send button does nothing", False, [Cap()]


def full(*_a, **_k):
    raise OSError(errno.ENOSPC, "No space left on device")


class UnsavedNoteTests(unittest.TestCase):
    def test_full_disk_kept_in_memory_and_filed_from_there(self):
        with tempfile.TemporaryDirectory() as home, patch.dict(os.environ, {"XDG_DATA_HOME": home}):
            with patch("os.replace", side_effect=full):
                note = feedback.save_feedback(Draft(), None)
            self.assertIsInstance(note, feedback.UnsavedNote)
            self.assertEqual(os.listdir(feedback.feedback_dir()), [], "nothing half written left behind")
            self.assertIn("The send button does nothing", note.files["feedback.md"])
            self.assertEqual(note.files["capture-1-marked.png"], PNG + b"marked")
            put, made = [], []

            def gh(*args, body=None, **_kw):
                if args[:2] == ("issue", "create"):
                    made.append(body)
                    return True, "https://github.com/example/notes/issues/7"
                if "PUT" in args:
                    put.append(args[3])
                return True, ""
            with patch.object(fixes, "gh", gh), patch.object(feedback, "gh", gh), \
                    patch.object(fixes, "code_repo", lambda: "example/code"):
                url = feedback.file_unsaved(note, "example/notes")
            self.assertEqual(url, "https://github.com/example/notes/issues/7")
            self.assertEqual(put, [f"repos/example/notes/contents/baude-note-{note.name}/capture-1-marked.png"])
            self.assertIn(f"`baude-note-{note.name}`", made[0])
            self.assertIn("feedback-shots", made[0])

    def test_saved_as_before_with_room(self):
        with tempfile.TemporaryDirectory() as home, patch.dict(os.environ, {"XDG_DATA_HOME": home}):
            folder = feedback.save_feedback(Draft(), None)
            self.assertEqual(sorted(os.listdir(folder)), ["capture-1-marked.png", "capture-1.png", "capture-1.txt",
                                                          "captures.json", "feedback.md"])


if __name__ == "__main__":
    unittest.main()
