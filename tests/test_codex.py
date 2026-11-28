"""Codex's adapter (baudelib/codex.py): what of its stderr is shown, and how."""
import os
import sys
import threading
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import codex  # noqa: E402

PLAIN = ("2026-11-28T13:37:40.022626Z ERROR codex_core::tools::router: error=apply_patch verification failed: "
         "Failed to find expected lines in /Users/chinaza/projects/Baude-antigravity-acp/subscriptionpage.py:")
AFTER = ['PROVIDERS = (("claude", "report.claude", "claude"), ("codex", "programs.codex", "openai"))',
         'CODEX_CLI = "codex"  # (Codex\'s CLI\'s own sign-in\'s usage key, as its host says it: accounts.CODEX_CLI)']


class CodexStderrTests(unittest.TestCase):
    def test_plain_text_error_is_one_line(self):
        """Its plain-text log's error line, said plainly: no timestamp, level, module or error= (#322)."""
        kind, text = codex.stderr_notice(PLAIN)
        self.assertEqual(kind, "error")
        self.assertEqual(text, "Codex: apply_patch verification failed: Failed to find expected lines in "
                               "/Users/chinaza/projects/Baude-antigravity-acp/subscriptionpage.py")
        self.assertIsNone(codex.stderr_notice("2026-11-28T13:37:40Z WARN codex_core::x: something minor"))
        self.assertEqual(codex.stderr_notice("thread 'main' panicked at src/x.rs:1"),
                         ("raw", "thread 'main' panicked at src/x.rs:1"))

    def test_lines_an_error_says_follow_are_not_shown(self):
        """The patch's lines after an error ending in ':' aren't shown, each a note of its own; a line after the
        next log line is (#322)."""
        server = object.__new__(codex.AppServer)
        server.said, server.said_lock, shown = {}, threading.Lock(), []
        server.stderr = shown.append
        server.current_model = lambda: None
        for line in [PLAIN, *AFTER, "2026-11-28T13:37:41Z INFO codex_core::x: fine", "a crash, said raw"]:
            server.notice(line + "\n")
        self.assertEqual(shown, [codex.stderr_notice(PLAIN)[1], "a crash, said raw"])


if __name__ == "__main__":
    unittest.main()
