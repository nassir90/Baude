"""Claude's untrusted workspace (BaudeInternal#545): its stderr line read, and the folder trusted only in this host's
own Claude configs, only for the chat's folder or one it's in."""
import json
import os
import tempfile
import unittest
from unittest.mock import patch

from baudelib import claudetrust

LINE = ('Ignoring 2 permissions.allow entries from .claude/settings.json: this workspace has not been trusted. Run '
        'Claude Code interactively here once and accept the trust dialog, or set projects["{folder}"].'
        'hasTrustDialogAccepted: true in {config}.')


class TrustTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.config = os.path.join(self.dir, "accounts", "claude-x", ".claude.json")
        os.makedirs(os.path.dirname(self.config))
        with open(self.config, "w") as f:
            json.dump({"mcpServers": {"a": {}}, "projects": {"/elsewhere": {"x": 1}}}, f)
        p = patch.object(claudetrust, "configs", lambda: {os.path.realpath(self.config)})
        p.start()
        self.addCleanup(p.stop)

    def test_read(self):
        self.assertEqual(claudetrust.untrusted(LINE.format(folder="/w", config=self.config)), ("/w", self.config, 2))
        self.assertIsNone(claudetrust.untrusted("Ignoring nothing at all"))

    def test_trusted_and_the_rest_kept(self):
        os.makedirs(os.path.join(self.dir, "w"), exist_ok=True)
        w = os.path.join(self.dir, "w")
        claudetrust.trust(w, self.config, w)
        with open(self.config) as f:
            data = json.load(f)
        self.assertTrue(data["projects"][w]["hasTrustDialogAccepted"])
        self.assertEqual(data["projects"]["/elsewhere"], {"x": 1})
        self.assertEqual(data["mcpServers"], {"a": {}})
        self.assertEqual(os.stat(self.config).st_mode & 0o777, 0o600)

    def test_only_its_own_configs_and_folder(self):
        other = os.path.join(self.dir, ".claude.json")
        with self.assertRaises(ValueError):
            claudetrust.trust("/w", other, "/w")
        for folder, cwd in (("/etc", "/w"), ("/", "/w"), ("/w", "/w/app"), ("w", "w"), ("/w", None)):
            with self.assertRaises(ValueError, msg=(folder, cwd)):  # (another's, /, a parent, relative, none)
                claudetrust.trust(folder, self.config, cwd)


if __name__ == "__main__":
    unittest.main()
