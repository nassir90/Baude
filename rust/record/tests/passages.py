"""Run with the snapshot-enabled record-gpui binary as the only argument."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory() as root:
    env = os.environ.copy()
    env.pop("WAYLAND_DISPLAY", None)
    for key in ("HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME",
                "XDG_RUNTIME_DIR", "BAUDE_RUNTIME_DIR", "RECORD_DATA", "CLAUDE_CONFIG_DIR"):
        folder = Path(root, key)
        folder.mkdir()
        env[key] = str(folder)
    env.update(BAUDE_SNAPSHOT_RENDER="1", BAUDE_UPDATE="0", BAUDE_SSH="false",
               BAUDE_MENU_BAR="0")
    for mode, expected in (("remove", "Record passage removal passed"), ("shared", "Ordinary chat selection "),
                           ("prompt", "Record selection 1 Some(\"[1] Day 30 Review the outline and send a [2] Day 32 ")):
        env["RECORD_ACT"] = "passages:" + mode
        shot = Path(root, mode + ".png")
        result = subprocess.run([sys.argv[1], "--snapshot", shot, "--scene", "light", *(["--scene", "shared-wrap"] if mode == "shared" else []), "--size", "1100x720"],
                                env=env, capture_output=True, timeout=60, text=True)
        if result.returncode or not shot.is_file() or expected not in result.stderr:
            raise AssertionError(f"{mode}: {result.stderr}")
