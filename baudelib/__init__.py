"""baudelib: what Baude knows of Claude Code, without GTK, for Baude and for programs with no window.

- claude: the claude binary, and a headless claude speaking stream-json (ClaudeProc)
- transcripts: Claude Code's transcripts, and the conversation each records
- wire: the messages Baude and a server say to each other, a JSON object a line
- server: the host process: Claude Code sessions started and steered on its socket, here or over ssh
- client: a server as Baude sees it: its sessions, a transcript mirrored, a session steered (RemoteProc)
- selfupdate: kept up to date from git (Baude's and Record's updater's, and the host process's own)
- tokens: Baude's design tokens (schema/tokens), light and dark: what the CSS and the drawing are made of
"""
import os as _os

# (where installers put commands, after PATH's own: a process started by launchd or over ssh has a short PATH, and an
# installer's folder may not be on it yet. Every Baude process widens its PATH with them as baudelib's imported, so a
# program looked for (deps' which, shutil.which anywhere) is found, and what it runs (an npm launcher's node) is too,
# as in a login shell: BaudeInternal#437)
BIN_FOLDERS = ("~/.local/bin", "/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "~/.npm-global/bin",
               "~/.bun/bin", "/snap/bin")


def widen_path():
    """BIN_FOLDERS that are there and not on PATH put after it."""
    have = [d for d in _os.environ.get("PATH", "").split(_os.pathsep) if d]
    more = [d for d in (_os.path.expanduser(f) for f in BIN_FOLDERS) if d not in have and _os.path.isdir(d)]
    if more:
        _os.environ["PATH"] = _os.pathsep.join(have + more)


widen_path()
