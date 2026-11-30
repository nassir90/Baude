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


class CodexItemTests(unittest.TestCase):
    def proc(self):
        proc = object.__new__(codex.CodexProc)
        proc.tools, proc.patches, proc.emitted = set(), {}, []
        proc.emit = lambda kind, **fields: proc.emitted.append({"type": kind, **fields})
        return proc

    def test_compaction_marked(self):
        """Codex compacting its conversation is marked in the chat as Claude Code's compaction is (#324)."""
        proc = self.proc()
        proc.item({"type": "contextCompaction", "id": "c1"}, False)
        proc.item({"type": "contextCompaction", "id": "c1"}, True)
        self.assertEqual([(e.get("subtype"), e.get("status")) for e in proc.emitted],
                         [("status", "compacting"), ("status", None), ("compact_boundary", None)])

    def test_image_viewed_shown(self):
        """A picture Codex looked at (imageView) is a Read whose result is the picture (#324)."""
        import tempfile
        proc = self.proc()
        with tempfile.NamedTemporaryFile(suffix=".png") as f:
            f.write(b"\x89PNG\r\n\x1a\nfake")
            f.flush()
            proc.item({"type": "imageView", "id": "v1", "path": f.name}, True)
        use = proc.emitted[0]["message"]["content"][0]
        self.assertEqual((use["name"], use["input"]["file_path"]), ("Read", f.name))
        result = proc.emitted[1]["message"]["content"][0]
        self.assertEqual(result["content"][0]["type"], "image")
        self.assertEqual(result["content"][0]["source"]["media_type"], "image/png")
        proc.item({"type": "imageView", "id": "v2", "path": "/no/such.png"}, True)
        self.assertTrue(proc.emitted[-1]["message"]["content"][0]["is_error"])

    def test_command_execution_produces_one_line_summary(self):
        name, inp, _out = codex.tool({"type": "commandExecution",
                                      "command": "/bin/zsh -lc 'git status --short'", "cwd": "/tmp"})
        self.assertEqual(name, "Bash")
        self.assertEqual(inp["description"], "git status --short")

        _n, inp2, _o = codex.tool({"type": "commandExecution",
                                   "command": "/bin/bash -lc 'rg foo baudelib/'",
                                   "commandActions": [{"type": "search", "query": "foo", "path": "baudelib/"}]})
        self.assertEqual(inp2["description"], "Search foo in baudelib/")

        _n, inp3, _o = codex.tool({"type": "commandExecution",
                                   "command": "/bin/zsh -lc 'cat README.md'",
                                   "commandActions": [{"type": "read", "path": "README.md"}]})
        self.assertEqual(inp3["description"], "Read README.md")

        _n, inp4, _o = codex.tool({"type": "commandExecution",
                                   "command": "/bin/zsh -lc 'echo a\necho b'",
                                   "reason": "Check environment"})
        self.assertEqual(inp4["description"], "Check environment")


if __name__ == "__main__":
    unittest.main()
