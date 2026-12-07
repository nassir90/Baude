#!/usr/bin/env python3
"""tests/screenshots.py's scenes, unchanged, with this machine's host process the Rust daemon instead of the Python one
in this process (tests/rust_daemon.py): what shows Baude's desktop app works against it (BaudeInternal#612). Run it
and screenshots.py into two folders and compare them (tests/rust_daemon_compare.py).

    BAUDE_RUST_DAEMON=rust/target/debug/baude-daemon xvfb-run python3 tests/rust_daemon_scenes.py [-k NAME] --out DIR

Everything's test_baude's throwaway setup (temp HOME, XDG and runtime folders, the fake claude, no ssh). A scene that
changes the environment the host reads restarts the Rust daemon onto it before its next window or request to the host
(the Python one, in this process, reads it as it changes). The scenes that reach into the Python host process's own
objects (hosts._HERE: a restart held, its blockers; serverstate.Session's subscription_off) have nothing to reach."""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))

import screenshots  # noqa: E402  (test_baude's throwaway environment, set as it's imported)
import rust_daemon  # noqa: E402

_window = screenshots.T.App.window


def _window_after_restart(self, *args, **kwargs):
    """A scene's window made once the daemon's restarted onto what the last scene set (or put back): restarted on an
    idle, it'd stop under the new window's chat as it starts."""
    rust_daemon.restart()
    return _window(self, *args, **kwargs)


screenshots.T.App.window = _window_after_restart
rust_daemon.install()

if __name__ == "__main__":
    try:
        screenshots.main()
    finally:
        rust_daemon.stop()
