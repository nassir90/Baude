"""Processes: the open chat's background commands (schema/ui/Processes.panel.json)."""
from side_panel_shots import Scene


def background(host):
    sid = host.start("BACKGROUND HOLD", wait=False)
    host.seen(lambda m: m.get("op") == "claude" and m.get("session") == sid
              and (m.get("msg") or {}).get("subtype") == "task_started", what="its background task")
    return {"session": sid, "scene": ["open:bg1"]}


SCENES = [
    Scene("processes", "processes", background, python="72-panel-processes"),
]
