"""The side panel itself (schema/ui/SidePanel.region.json): open, shut, dragged narrow and wide, a Bot's pages."""
from side_panel_shots import Scene


def background(host, *asks):
    sid = host.start("BACKGROUND HOLD", wait=False)
    host.seen(lambda m: m.get("op") == "claude" and m.get("session") == sid
              and (m.get("msg") or {}).get("subtype") == "task_started", what="its background task")
    return {"session": sid, "scene": list(asks)}


def bot(host):
    sid = host.start("hello", title="Write the release notes for 2.4", wait=False)
    host.request({"op": "bot", "session": sid, "bot": {"name": "Juniper"}})  # (made a Bot, as the Python scene's is)
    return {"session": sid, "scene": []}


SCENES = [
    # the panel open on Processes, the ⚙ button saying what runs
    Scene("frame-open", "processes", lambda h: background(h, "open:bg1"), python="72-panel-processes"),
    # shut: the chat the whole width, the ⚙ button there
    Scene("frame-closed", "processes", lambda h: background(h, "panel:shut"), python="72e-panel-closed"),
    # as narrow as it goes: the switcher scrolled, Signal (the last page) in view (P748, P789)
    Scene("frame-narrow", "refs", lambda h: background(h, "panel:narrow"), python="72f-panel-narrow"),
    # as wide as it goes: stopped where the chat's at its least (P115)
    Scene("frame-widest", "processes", lambda h: background(h, "panel:widest"),
          python="72c-panel-dragged-over-busy-chat"),
    # a Bot's chat: Memory, Browser and Tasks in the switcher
    Scene("frame-bot", "memory", bot, python="55v3-network-bot-memory"),
]
