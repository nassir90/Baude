"""The side panel itself (schema/ui/SidePanel.region.json): open, shut, dragged narrow and wide, a Bot's pages."""
from side_panel_shots import Host, Scene


def background(host, *asks):
    sid = host.start("BACKGROUND HOLD", wait=False)
    host.seen(lambda m: m.get("op") == "claude" and m.get("session") == sid
              and (m.get("msg") or {}).get("subtype") == "task_started", what="its background task")
    return {"session": sid, "scene": list(asks)}


def bot(host):
    sid = host.start("BACKGROUND HOLD", wait=False)
    host.request({"op": "bot", "session": sid, "bot": {"name": "Juniper"}})  # (made a Bot)
    return {"session": sid, "scene": []}


def py_bot(app):
    """The Python window's chat made a Bot through the same host (55v3-network-bot-memory's needs the scenes' lab
    network): Memory, Browser and Tasks in its switcher, Memory shown."""
    import test_baude as T
    from scenelib import opts
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "bg1" in win.panel.proc_rows, "row")
    Host().request({"op": "bot", "session": win.session_id, "bot": {"name": "Juniper"}})
    T.wait_for(lambda: win.panel.tasks_page.get_visible(), "its Bot's pages")
    win.show_panel(True, "memory")
    T.pump(1.5)
    return win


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
    Scene("frame-bot", "memory", bot, py_build=py_bot),
]
