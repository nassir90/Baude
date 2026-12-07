#!/usr/bin/env python3
"""Meta's scenes' conversation: meta.json written where both apps keep it ($XDG_DATA_HOME/baude/meta.json), the
scene's messages and actions in it, naming the seeded chats by their ids. Fixture data only.

    meta_seed.py IDS.json SCENE
"""
import json
import os
import sys
import time

ids = json.load(open(sys.argv[1]))
scene = sys.argv[2]
now = time.time()
acme = [ids.get("create"), ids.get("questions")]


def user(text, ago):
    return {"role": "user", "text": text, "t": now - ago}


def meta(text, ago, items=None, actions=None):
    m = {"role": "meta", "text": text, "t": now - ago, "model": "haiku"}
    if items is not None:
        m["items"] = items
    if actions:
        m["actions"] = actions
    return m


messages, actions = [], []
if scene in ("meta-main-area", "meta-shell", "meta-shell-working", "meta-working"):
    messages = [user("Which of my chats are still running on lab-mac?", 120),
                meta("Two: **Speed up the tokenizer's hot loop** and **List the files in the build folder**. Both are "
                     "on Opus 5.5.", 110)]
elif scene in ("meta-cards", "meta-cards-undone", "meta-select"):
    moved = {"id": "a1b2c3", "label": "Moved 2 chats to the group Acme", "kind": "move_chats",
             "undo": {"before": {acme[0]: None, acme[1]: None}, "group": "Acme", "made": True},
             "redo": {"ids": acme, "group": "Acme", "made": True},
             "state": "undone" if scene == "meta-cards-undone" else "done", "kept": False,
             "marks": [["chat", acme[0], "moved", "to Acme"], ["chat", acme[1], "moved", "to Acme"]], "t": now - 60}
    scale = {"id": "d4e5f6", "label": "Text size: 1.0 → 1.1", "kind": "setting",
             "undo": {"name": "text_scale", "value": 1.0}, "redo": {"name": "text_scale", "value": 1.1},
             "state": "done", "kept": True, "marks": [], "t": now - 58}
    actions = [moved, scale]
    messages = [
        user("Put the Acme chats in a group called Acme, and make the text a bit bigger", 90),
        meta("Moved both to **Acme**, and the text is 1.1 now.", 55, items=[
            {"kind": "tool", "id": "t1", "name": "mcp__meta__app_index", "input": {"section": "chats", "filter": "acme"},
             "state": "done", "result": "App creation test · ~/projects/acme-app\nAcme code questions · ~/projects/acme-app",
             "actions": [], "shown": []},
            {"kind": "tool", "id": "t2", "name": "mcp__meta__move_chats", "input": {"chats": acme, "group": "Acme"},
             "state": "done", "result": "Moved to the group Acme (action a1b2c3).", "actions": ["a1b2c3"], "shown": []},
            {"kind": "tool", "id": "t3", "name": "mcp__meta__set_setting", "input": {"name": "text_scale", "value": 1.1},
             "state": "done", "result": "text_scale is 1.1 now.", "actions": ["d4e5f6"],
             "shown": [{"kind": "setting", "name": "text_scale", "set": 1.1}]},
            {"kind": "text", "text": "Moved both to **Acme**, and the text is 1.1 now."}], actions=["a1b2c3", "d4e5f6"]),
        user("Which chats mention the router?", 40),
        meta("These two:", 35, items=[
            {"kind": "tool", "id": "t4", "name": "mcp__meta__show", "input": {"what": "chats", "items": acme},
             "state": "done", "result": "Shown under your reply.", "actions": [],
             "shown": [{"kind": "chats", "items": acme}]},
            {"kind": "text", "text": "These two:"}]),
    ]
elif scene == "meta-edit":
    messages = [
        user("Rename the loader's function to load_settings in @settings.py", 50),
        meta("Renamed it.", 40, items=[
            {"kind": "tool", "id": "t1", "name": "Edit", "input": {
                "file_path": "~/projects/sessions-proj/settings.py",
                "old_string": "def load():\n    return json.load(open(PATH))",
                "new_string": "def load_settings():\n    return json.load(open(PATH))"},
             "state": "done", "result": "The file has been updated.", "actions": [], "shown": []},
            {"kind": "text", "text": "Renamed it: `load()` is `load_settings()` now."}]),
    ]
    messages[0]["refs"] = [{"surface": "settings.py", "what": "file, ~/projects/sessions-proj/settings.py",
                            "icon": "text-x-generic-symbolic"}]
elif scene in ("meta-shell-answer", "meta-shell-form", "meta-shell-done", "meta-form", "meta-live", "meta-ask"):
    messages = []
path = os.path.join(os.environ["XDG_DATA_HOME"], "baude", "meta.json")
os.makedirs(os.path.dirname(path), exist_ok=True)
with open(path, "w") as f:
    json.dump({"messages": messages, "actions": actions, "past": [], "told": []}, f)

# (every app starts a scene with no groups: one app's run of it mustn't leave a group the next finds made already)
settings = os.path.join(os.environ["XDG_CONFIG_HOME"], "baude", "settings.json")
try:
    with open(settings) as f:
        st = json.load(f)
except (OSError, ValueError):
    st = None
if isinstance(st, dict):
    for key in ("chat_groups", "group_names"):
        st.pop(key, None)
    with open(settings, "w") as f:
        json.dump(st, f, indent=2)
