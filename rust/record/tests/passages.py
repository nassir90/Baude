"""Run with the snapshot-enabled record-gpui binary as the only argument on macOS."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

if sys.platform != "darwin":
    raise SystemExit("This offscreen driver requires the macOS snapshot backend")
with tempfile.TemporaryDirectory() as root:
    env = os.environ.copy()
    for key in ("HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME",
                "XDG_RUNTIME_DIR", "BAUDE_RUNTIME_DIR", "RECORD_DATA", "CLAUDE_CONFIG_DIR"):
        folder = Path(root, key)
        folder.mkdir()
        env[key] = str(folder)
    env.update(BAUDE_SNAPSHOT_RENDER="1", BAUDE_UPDATE="0", BAUDE_SSH="false",
               BAUDE_MENU_BAR="0", RECORD_ACT="passages:remove")
    shot = Path(root, "removed.png")
    result = subprocess.run([sys.argv[1], "--snapshot", shot, "--scene", "light", "--size", "1100x720"],
                            env=env, capture_output=True, timeout=60, text=True, check=True)
    assert shot.is_file() and "Record passage removal passed" in result.stderr, result.stderr
