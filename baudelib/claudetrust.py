"""A folder Claude Code hasn't been told to trust (BaudeInternal#545): its permission rules (.claude/settings.json's
permissions.allow) ignored, as its stderr says, and how to trust it, said plainly with a button, not a line telling
someone to edit JSON. No GTK."""
import json
import os
import re

from baudelib import accounts, atomicfile

_SAID = re.compile(r"Ignoring (\d+) permissions?\.\w+ entr(?:y|ies) from .*?this workspace has not been trusted.*?"
                   r"projects\[\"([^\"]+)\"\]\.hasTrustDialogAccepted: true in (\S+?\.claude\.json)", re.S)


def untrusted(text):
    """(the folder, the .claude.json to say it in, how many rules are ignored) for Claude's line saying a workspace
    isn't trusted, else None."""
    m = _SAID.search(text or "")
    return (m[2], m[3].rstrip(".,"), int(m[1])) if m else None


def configs():
    """The .claude.json files a trust may be written to here: the host's own, and each account's folder's."""
    out = {os.path.realpath(accounts._host_claude_json())}
    root = accounts.root()
    if os.path.isdir(root):
        out |= {os.path.realpath(os.path.join(root, n, ".claude.json")) for n in os.listdir(root)}
    return out


def trust(folder, config, cwd):
    """folder trusted in config (projects[folder].hasTrustDialogAccepted), as Claude's own trust dialog does it:
    ValueError unless config is one of this host's Claude configs and folder is the chat's folder or one it's in."""
    real = os.path.realpath(config)
    if os.path.basename(real) != ".claude.json" or real not in configs():
        raise ValueError(f"{config} isn't one of this host's Claude configs")
    folder, cwd = os.path.normpath(folder), os.path.normpath(cwd or "")
    if not (cwd == folder or cwd.startswith(folder.rstrip(os.sep) + os.sep)):
        raise ValueError(f"{folder} isn't this chat's folder")
    try:
        with open(real, encoding="utf-8") as f:
            data = json.load(f)
    except FileNotFoundError:
        data = {}
    if not isinstance(data, dict):
        raise ValueError(f"{config} isn't a Claude config")
    projects = data.setdefault("projects", {})
    projects.setdefault(folder, {})["hasTrustDialogAccepted"] = True
    atomicfile.write_json(real, data, mode=0o600, strict=True, indent=2)
