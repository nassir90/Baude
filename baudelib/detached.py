"""A program started to outlive this one, what it says kept in a log."""
import os
import subprocess


def start(argv, log_path, cwd=None, env=None):
    """argv started in a session of its own (it stays when this ends), its output appended to log_path; the Popen, for
    a look at whether it's gone at once (poll)."""
    os.makedirs(os.path.dirname(log_path), exist_ok=True)
    with open(log_path, "ab") as log:
        return subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True,
                                cwd=cwd, env=env)
