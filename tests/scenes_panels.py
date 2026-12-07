"""scenes_panels — tests/screenshots.py's scenes of the network (hosts and their sessions), the sidebar's folders
and live sessions, background tasks, the side panel's pages (processes, subagents, side questions, artifacts), Send
Feedback and the Feedback tab, models, context, width and zoom.
"""
import json
import os
import shutil
import sys
import time

import fixes_fixture  # noqa: E402
import test_baude as T  # noqa: E402  (sets up the throwaway env: fake claude, temp config dirs)
from test_baude import Gdk, GLib, Gtk, baude  # noqa: E402
from baudelib import wording  # noqa: E402

from scenelib import H, HERE, SIDEBAR, W, age, opts, scene, sidebar_row, sidebar_sessions


# ---------------------------------------------------------------- network --

NET = {}


def network_fixture():
    """Servers as Baude finds them on the network (baudelib.server, here on loopback, running the fake claude, each
    saying it's on a machine of its own): lab-mac, there, with sessions in the Lab and Planning groups (one asking
    whether it may run a command); and build-box, with sessions in Lab, gone once Baude has seen them (dead). Made once,
    for every scene that wants it."""
    if NET:
        return NET
    import threading
    from baudelib.server import Server

    class Server(Server):  # (another machine's: its own name, not this one's, so not listed as This Mac's)
        def _info(self):
            return {**super()._info(), "host": f"{self.me['name']}.lan"}
    net = baude.network()
    env = {"FAKE_CLAUDE_SESSION_IDS": "1", "FAKE_CLAUDE_TRANSCRIPTS": "1"}  # (its sessions' ids and transcripts)
    parser, site = (os.path.join(T.TMP, "net", name) for name in ("parser", "site"))
    for d in (parser, site):
        os.makedirs(d, exist_ok=True)
    servers = {}
    for name in ("lab-mac", "build-box"):  # (each on a socket of its own: reached as another host's is)
        s = Server(state_dir=os.path.join(T.TMP, "servers", name), group="Lab", name=name,
                   socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], f"{name}.sock"), log=lambda _text: None,
                   env=env)
        threading.Thread(target=s.serve_forever, daemon=True).start()
        servers[name] = (s, net.add({"via": "unix", "path": s.socket_path}))
    started = {}
    for name, params, answer in [
            ("build-box", {"prompt": "Run the nightly benchmarks", "cwd": parser}, True),
            ("build-box", {"prompt": "Bisect the flaky login test", "cwd": site}, True),
            ("lab-mac", {"prompt": "Plan the Q1 roadmap", "cwd": site, "group": "Planning"}, True),
            ("lab-mac", {"prompt": "Write the release notes for 2.4", "cwd": site}, True),
            ("lab-mac", {"prompt": "Speed up the tokenizer's hot loop", "cwd": parser, "model": "opus",
                         "effort": "high"}, True),
            ("lab-mac", {"prompt": "List the files in the build folder", "cwd": parser}, False)]:
        server = servers[name][0]
        s = server.start(params)
        started[params["prompt"]] = s.id
        T.wait_for(lambda: s.asks, f"{params['prompt']}: asking")
        if answer:
            with server.lock:
                rid, ask = next(iter(s.asks.items()))
                server.take_input(None, s, {"type": "control_response", "response": {
                    "subtype": "success", "request_id": rid,
                    "response": {"behavior": "allow", "updatedInput": ask["request"]["input"]}}})
            T.wait_for(lambda: s.state() == "idle", f"{params['prompt']}: done")
        time.sleep(0.05)  # (in order: each said a little after the one before)
    box, box_r = servers["build-box"]
    T.wait_for(lambda: len([x for x in net.sessions() if not x["server"].mine]) == 6 and all(  # (this machine's:
        # a draft an earlier scene's window left, say, not counted)
        x.get("size") for x in net.sessions() if x["server"] is box_r), "the network's sessions")
    for sid in box_r.sessions:
        box_r.sync(sid)  # (what Baude had of them, from before it went)
    box.shutdown()
    T.wait_for(lambda: box_r.state == "dead", "build-box gone", 20)
    NET.update(net=net, lab=servers["lab-mac"], box=servers["build-box"], ids=started, folders=(parser, site))
    return NET


def network_window(app, group="Lab", sid=None, host="lab"):
    """A window listing a group on the network (⋮ → Groups; None: every group), on a host (New session's: lab, lab-mac;
    None: this machine), in Planning, sid: the session waited for."""
    network_fixture()
    baude.save_settings(new_session_host=baude.host_key(NET[host][1]) if host else None,
                        sidebar_groups=[group] if group else None)
    win = app.window(opts(cwd=NET["folders"][0]))
    if sid is None and host == "lab":
        T.wait_for(lambda: sidebar_row(win, "Write the release notes for 2.4") is not None, "the network's sessions")
    elif sid is None:
        T.pump(0.5)
    else:
        T.wait_for(lambda: session_row(win, sid) is not None, "the session")
    return win


def session_row(win, sid):
    for i in range(200):
        row = win.sidebar.list.get_row_at_index(i)
        if row is None:
            return None
        if getattr(row, "info", {}).get("id") == sid:
            return row


def subagent_session():
    """A session on lab-mac, in Planning, that had a subagent count the tests in the background: the subagent's own
    transcript kept beside the session's, as claude keeps it."""
    if "agent" in NET:
        return NET["agent"]
    network_fixture()
    server = NET["lab"][0]
    s = server.start({"prompt": "Have a SUBAGENT count the test functions", "title": "Count the test functions",
                      "cwd": NET["folders"][0], "group": "Planning"})
    T.wait_for(lambda: s.transcript() and "subagent counted" in open(s.transcript()).read(), "its subagent done", 15)
    NET["agent"] = s.id
    return s.id


def open_network_session(win, prompt):
    win.sidebar.on_activate(win.sidebar.list, sidebar_row(win, prompt))
    T.wait_for(lambda: win.remote is not None and win.session_id == NET["ids"][prompt] and win.proc is not None,
               f"{prompt}: opened")
    T.pump(0.3)


def models_server():
    """A server that can run more than Claude's models, as this machine can't: gpu-mac, in a process of its own with
    stand-ins for apple-claude and pi-claude (the fake claude) and two of pi's models said to be downloaded; given to
    Baude by address. Its session: "Sketch the release checklist", on Claude's model."""
    if "gpu" in NET:
        return NET["gpu"]
    import subprocess
    network_fixture()
    d = os.path.join(T.TMP, "gpu-mac")
    hub = os.path.join(d, "hf")
    for repo in ("mlx-community--Qwen3-8B-4bit", "mlx-community--Qwen3-4B-Instruct-2507-4bit"):
        os.makedirs(os.path.join(hub, "models--" + repo), exist_ok=True)
    fake = os.path.join(T.HERE, "fake_claude.py")
    for name, body in (("apple", f"exec env -u FAKE_CLAUDE_TRANSCRIPTS {sys.executable} {fake} \"$@\""),
                       ("pi", f"exec env -u FAKE_CLAUDE_TRANSCRIPTS {sys.executable} {fake} \"$@\""), ("agent", "exit 0")):
        with open(os.path.join(d, name), "w") as f:
            f.write(f"#!/bin/sh\n{body}\n")
        os.chmod(os.path.join(d, name), 0o755)
    env = {**os.environ, "BAUDE_APPLE_CLAUDE": os.path.join(d, "apple"), "BAUDE_PI_CLAUDE": os.path.join(d, "pi"),
           "BAUDE_PI": os.path.join(d, "agent"), "HF_HUB_CACHE": hub, "FAKE_CLAUDE_SESSION_IDS": "1",
           "FAKE_CLAUDE_TRANSCRIPTS": "1"}
    proc = subprocess.Popen([sys.executable, os.path.join(os.path.dirname(T.HERE), "baude_headless.py"), "serve",
                             "--group", "Lab", "--name", "gpu-mac", "--state", os.path.join(d, "state"),
                             "--socket", os.path.join(os.environ["BAUDE_RUNTIME_DIR"], "gpu-mac.sock")],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, text=True)
    import atexit
    atexit.register(proc.terminate)  # (it goes with this run, its claudes with it)
    r = baude.network().add({"via": "unix", "path": json.loads(proc.stdout.readline())["socket"]})
    T.wait_for(lambda: r.state == "alive", "gpu-mac there")
    got = []
    r.request({"op": "start", "prompt": "Sketch the release checklist", "cwd": NET["folders"][1], "model": "opus"},
              got.append)
    T.wait_for(lambda: got and (r.sessions.get(got[0]["session"]["id"]) or {}).get("state") == "waiting", "its session")
    NET["gpu"] = (proc, r, got[0]["session"]["id"])
    return NET["gpu"]


def popup_choices(dropdown):
    """A ChoiceDropDown's list, open (a picture of what it offers)."""
    next(w for w in T.walk(dropdown) if isinstance(w, Gtk.Popover)).popup()


@scene("56-host-older", "This Mac's host process, which runs Baude's chats, older than Baude after an update: said, with "
                       "Restart Daemon (once nothing's at a turn there: its sessions resume as they're next written to)")
def _(app):
    win = app.window()
    r = baude.local_host()
    r.info = {**r.info, "commit": baude.update.git(baude.update.HERE, "rev-parse", "HEAD~1", timeout=5)}  # (as one
    # started before the update says)
    baude._HOST_APART.clear()
    baude.baudelib.client.APART_S = 0  # (said at once, not after an update's time to be picked up)
    win.check_host_version()
    T.wait_for(lambda: win.banner.get_revealed(), "said")
    T.pump(0.5)
    return win


def offer_update(app, result=("0123456789", None), busy=False):
    """A new version's there (or why it can't be restarted onto, or Update clicked and being checked), as a look at git
    with nothing applied finds it: in this app's updater."""
    u = app.app.updater
    if u is None:
        u = app.app.updater = baude.update.Updater("baude", app.app.idle, app.app.restart,
                                                   blocked=app.app.update_waiting)
    u.seen(result)
    u.busy = busy
    u.changed()


def update_scene(app, result, busy=False):
    sidebar_sessions(T.TMP)
    win = app.window()
    offer_update(app, result, busy)
    T.wait_for(lambda: win.sidebar.update_bar.get_visible(), "Update bar shown")
    T.pump(0.3)
    return win


@scene("56c-update-offered", "A newer version there, Auto restart on update off: Update at the foot of the sessions list, "
                            "restarted onto only when it's clicked")
def _(app):
    return update_scene(app, ("0123456789", None))


@scene("56d-update-second-window", "A newer version offered, then a second window opened: Update at the foot of its "
                                   "sessions list too")
def _(app):
    sidebar_sessions(T.TMP)
    first = app.window()
    offer_update(app)
    T.wait_for(lambda: first.sidebar.update_bar.get_visible(), "Update shown")
    second = app.window()
    T.wait_for(lambda: second.sidebar.update_bar.get_visible(), "Update shown in the second window")
    T.pump(0.3)
    return second


@scene("56e-update-checking", "Update clicked: a spinner on the button while the new version is fetched in and checked")
def _(app):
    return update_scene(app, ("0123456789", None), busy=True)


@scene("56f-update-dirty", "A newer version there, something tracked changed in the checkout: why, in place of Update")
def _(app):
    return update_scene(app, (None, "dirty"))


@scene("56g-update-diverged", "A newer version there that won't fast-forward: why, in place of Update")
def _(app):
    return update_scene(app, (None, "diverged"))


@scene("56h-update-broken", "A newer version that didn't start: why, in place of Update")
def _(app):
    return update_scene(app, (None, "broken"))


RESTART_BLOCKERS = [{"kind": "chat", "session": "11111111-0000-4000-8000-000000000001", "name": "Refactor settings",
                     "what": "npm test -- --watch=false"},
                    {"kind": "task", "session": "22222222-0000-4000-8000-000000000002", "task": "t1", "run": "r1",
                     "name": "Nightly deploy", "what": "a task's run"},
                    {"kind": "agent", "session": "33333333-0000-4000-8000-000000000003", "host": "lab-mac-id",
                     "name": "apple-foundation", "what": "Running apple-foundation for a chat on lab-mac"},
                    {"kind": "terminal", "terminal": "abc123", "name": "zsh", "what": "/bin/zsh -l"}]


def _restart_pending(app, paused, blockers=RESTART_BLOCKERS):
    """This Mac's host process (the run's own, in this process) keeping a restart that a chat running a command and a
    task's run hold up (blockers, as its blockers say them), and paused if paused: as the heads hear it."""
    sidebar_sessions(T.TMP)
    win = app.window()
    srv = baude.baudelib.hosts._HERE[0]
    srv.blockers = lambda: blockers
    if paused:
        srv.restart_holds.add("a head")
    srv.restart_when_free("head")
    baude.meshui._TOASTED.clear()  # (toasted in a scene before: this one's is new)
    win.get_application().show_update_bars()
    T.wait_for(lambda: win.sidebar.restart_toasts.shown, "the restart toasted")
    T.pump(0.3)
    return win


@scene("56d-daemon-restart-pending", "Restart Daemon with a chat running a command and a task running: the daemon "
                                     "keeps the restart, toasted with Details till they're done")
def _(app):
    return _restart_pending(app, False)


@scene("56e-daemon-restart-blockers", "Details on that toast: what the restart waits for, the restart paused meanwhile "
                                      "(every app says so), with Restart (once they're done) and Force Restart (now)")
def _(app):
    return _restart_details(_restart_pending(app, False))


def _restart_details(win):
    """Details on the pending restart's toast pressed: its Waiting For open."""
    toast = next(iter(win.sidebar.restart_toasts.shown.values()))
    toast.emit("button-clicked")
    T.wait_for(lambda: isinstance(win.get_visible_dialog(), baude.Adw.AlertDialog), "Waiting For")
    T.pump(0.5)
    return win


@scene("56e2-daemon-restart-one-blocker", "Waiting For with one thing in it: a single row")
def _(app):
    return _restart_details(_restart_pending(app, False, RESTART_BLOCKERS[:1]))


@scene("56e3-update-with-things-running", "Update clicked while this Mac's host process runs things and a Desktop chat "
                                         "runs a command: Waiting For lists them, with Restart and Force Restart")
def _(app):
    win = _restart_pending(app, False, RESTART_BLOCKERS[:2])
    srv = baude.baudelib.hosts._HERE[0]
    srv.set_update({"to": "f" * 40, "waiting": [{"session": b["session"], "what": b["what"]}
                                                for b in RESTART_BLOCKERS[:2]]})
    T.wait_for(lambda: baude.local_host() is not None and baude.local_host().info.get("update"), "the update held")
    win.restart_blockers = lambda: ["running: cargo build --release"]
    offer_update(app)
    win.get_application().update_now(win)
    T.wait_for(lambda: isinstance(win.get_visible_dialog(), baude.Adw.AlertDialog), "asked")
    T.pump(0.5)
    return win


@scene("55-network-group-menu", "All groups ▾ under the search: which groups are listed (each group the sessions are "
                                "in), then Group by and New Group… (BaudeInternal#541)")
def _(app):
    win = network_window(app)
    win.sidebar.view_btn.popup()
    return win


@scene("55b-network-group", "A group on lab-mac, New session's host: its sessions there, by folder")
def _(app):
    return network_window(app)


@scene("55c-network-session-asking", "A session on lab-mac, opened: its transcript, fetched; what it's asking, to "
                                     "answer here; written in at once, though it's at a turn there (a host's session "
                                     "takes several heads)")
def _(app):
    win = network_window(app)
    open_network_session(win, "List the files in the build folder")
    T.wait_for(lambda: T.button(win, "Allow"), "its question")
    return win


@scene("55d-network-session-steered", "Allowed, and written to: Baude takes it up on lab-mac, and what it does comes "
                                      "as it's done")
def _(app):
    win = network_window(app)
    open_network_session(win, "List the files in the build folder")
    if T.button(win, "Allow"):
        T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: (NET["lab"][1].sessions.get(win.session_id) or {}).get("state") == "idle", "its turn over")
    T.wait_for(lambda: not win.live_elsewhere(), "the banner gone")
    T.type_and_send(win, "Now count them")
    T.wait_for(lambda: T.button(win, "Allow"), "asked again")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    return win


def folder_plus_chat(app):
    """A window on lab-mac, a folder's + there pressed: the blank chat it opens on lab-mac, in that folder."""
    win = network_window(app)
    plus = T.find(win.sidebar, Gtk.Button, lambda b: (b.get_tooltip_text() or "").startswith("New session in "))
    plus[0].emit("clicked")
    T.wait_for(lambda: win.remote is not None and (win.remote.sessions.get(win.session_id) or {}).get("draft"),
               "the new chat")
    T.pump(0.5)
    return win


@scene("55f-network-folder-new-session", "A folder's + on lab-mac: a blank chat there, in that folder, opened at once "
                                         "with the top bar's model, effort and mode; not listed till it's written in")
def _(app):
    return folder_plus_chat(app)


def open_folder_step(app, typed=None, into=None, keys=()):
    """A window on lab-mac, Open folder pressed: "Open a folder on lab-mac" from the folder last used there, its
    folders listed; typed: a path typed instead; into: a folder in the list clicked; keys: then these pressed in the
    path (Gdk keyvals)."""
    win = network_window(app)
    r = NET["lab"][1]
    net = os.path.dirname(NET["folders"][0])
    for d in ("docs", "src", "tests"):
        os.makedirs(os.path.join(NET["folders"][0], d), exist_ok=True)
    baude.save_settings(remote_folders={**(baude.load_settings().get("remote_folders") or {}), r.key: net})
    win.sidebar.folder_btn.emit("clicked")
    T.wait_for(lambda: getattr(win, "folder_parts", None) and win.folder_parts[1].get_row_at_index(1), "its folders")
    entry, rows = win.folder_parts

    def listed(name):
        return next((row for i in range(50) if (row := rows.get_row_at_index(i)) is not None and
                     row.path.endswith("/" + name)), None)
    if typed is not None:
        entry.set_text(typed)
        T.wait_for(lambda: listed("parser") and not listed("site"), "the folders it begins")
    if into is not None:
        rows.emit("row-activated", listed(into))
        T.wait_for(lambda: listed("src"), "its folders")
    for keyval in keys:
        press = next(c for c in entry.observe_controllers() if isinstance(c, Gtk.EventControllerKey))
        press.emit("key-pressed", keyval, 0, 0)
        T.pump(0.4)
    T.pump(0.5)
    return win


@scene("55f3-network-open-folder", "Open folder with lab-mac picked: \"Open a folder on lab-mac\", from the folder "
                                   "last used there, its folders listed under the path")
def _(app):
    return open_folder_step(app)


@scene("55f4-network-open-folder-typed", "A path typed in it: the folders there that its last part begins")
def _(app):
    return open_folder_step(app, typed=os.path.join(os.path.dirname(NET["folders"][0]), "pa"))


@scene("55f5-network-open-folder-browsed", "A folder in the list clicked: it's the path, its folders listed")
def _(app):
    return open_folder_step(app, typed=os.path.join(os.path.dirname(NET["folders"][0]), "pa"), into="parser")


@scene("55f5b-network-open-folder-tab", "Tab with the path's last part beginning one folder: that folder, with a /, "
                                       "its folders listed")
def _(app):
    network_fixture()
    win = open_folder_step(app, typed=os.path.join(os.path.dirname(NET["folders"][0]), "pa"), keys=(Gdk.KEY_Tab,))
    T.wait_for(lambda: win.folder_parts[0].get_text().endswith("/parser/") and
               any((row := win.folder_parts[1].get_row_at_index(i)) is not None and row.path.endswith("/src")
                   for i in range(5)), "parser's folders")
    T.pump(0.3)
    return win


@scene("55f5c-network-open-folder-picked", "Down twice in the path: the second folder in the list picked, the path "
                                           "still being typed")
def _(app):
    return open_folder_step(app, into="parser", keys=(Gdk.KEY_Down, Gdk.KEY_Down))


@scene("55f6-network-open-folder-opened", "Open: a blank chat on lab-mac, in that folder")
def _(app):
    win = open_folder_step(app, into="parser")
    win.folder_dialog.emit("response", "open")
    win.folder_dialog.force_close()
    T.wait_for(lambda: win.remote is not None and (win.remote.sessions.get(win.session_id) or {}).get("draft"),
               "the new chat")
    T.pump(0.5)
    return win


@scene("55f7-network-slash-new", "/new in a chat on lab-mac: a blank chat on lab-mac, in that chat's folder")
def _(app):
    win = network_window(app)
    open_network_session(win, "Speed up the tokenizer's hot loop")
    was = win.session_id
    T.type_and_send(win, "/new")
    T.wait_for(lambda: win.remote is not None and win.session_id != was and
               (win.remote.sessions.get(win.session_id) or {}).get("draft"), "the new chat")
    T.pump(0.5)
    return win


@scene("55f2-network-folder-new-session-sent", "That chat's first message sent: lab-mac keeps it from then on, and it's "
                                              "listed under its folder")
def _(app):
    win = folder_plus_chat(app)
    T.type_and_send(win, "Tidy the changelog for 2.4")
    T.wait_for(lambda: not (win.remote.sessions.get(win.session_id) or {}).get("draft"), "kept", 20)
    T.wait_for(lambda: session_row(win, win.session_id) is not None, "listed", 20)
    T.wait_for(lambda: T.button(win, "Allow"), "its question")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end", 20)
    T.pump(0.5)
    return win


@scene("55h-network-models", "A network session's models are its server's: gpu-mac runs Apple's model and two of "
                             "its own, which this machine doesn't have")
def _(app):
    models_server()
    win = network_window(app, host=None)  # (gpu-mac is on this machine: its sessions are local's)
    T.wait_for(lambda: sidebar_row(win, "Sketch the release checklist") is not None, "gpu-mac's session")
    win.sidebar.on_activate(win.sidebar.list, sidebar_row(win, "Sketch the release checklist"))
    T.wait_for(lambda: win.remote is not None and win.proc is not None and "apple" in win.model_dd.values, "its models")
    popup_choices(win.model_dd)
    return win


@scene("55k-network-add-server", "New session's host right-clicked → Add Host: another machine's host, by where ssh goes (an "
                                 "alias, or user@host); kept from then on, reached or not")
def _(app):
    win = network_window(app)
    win.ask_add_host().set_text("lab@build-box.lan")
    return win


@scene("55l-network-hosts", "Every host's sessions listed under All hosts ▾ and All groups ▾ (as the Inbox's "
                            "filters), the groups' menu open (BaudeInternal#541)")
def _(app):
    win = network_window(app, None)
    win.sidebar.view_btn.popup()
    return win


@scene("55l2-network-host-picker", "New session's hosts: the one picked is the one whose chats are listed")
def _(app):
    win = network_window(app, None)
    popup_choices(win.sidebar.host_dd)
    return win


@scene("55m-network-all", "Every group, on this machine (New session's host, as at first): its own chats, with its "
                           "host process's sessions")
def _(app):
    network_fixture()
    for n, title in enumerate(("Tidy the changelog", "Fix the login redirect")):  # (this machine's own, in site)
        T.write_session(NET["folders"][1], f"5555555{n}-0000-4000-8000-000000000055", title=title)
    win = network_window(app, None, host=None)
    T.wait_for(lambda: sidebar_row(win, "Tidy the changelog") is not None, "this machine's chats")
    return win


def studio(win):
    """A host added by hand, over ssh (never reached: the tests' ssh is false): studio."""
    r = baude.network().add({"via": "ssh", "dest": "lab@studio.lan"}, by_hand=True)
    T.wait_for(lambda: r.state == "dead", "studio tried")
    win.sidebar.fill_filters()
    return r


def host_right_click(win):
    """New session's host right-clicked: its menu."""
    ok, rect = win.sidebar.host_dd.compute_bounds(win.sidebar.host_dd)
    win.sidebar.host_menu(rect.get_width() / 2, rect.get_height() / 2)


@scene("55r-network-host-gone", "build-box, gone, picked beside New session: said over its chats, as they were last "
                                "seen")
def _(app):
    win = network_window(app, None, host="box")
    T.wait_for(lambda: sidebar_row(win, "Run the nightly benchmarks") is not None, "build-box's chats")
    return win


@scene("55r2-network-host-unknown", "A host picked that isn't known now (forgotten, or a mesh member not listed yet): "
                                    "still picked, by the name it had")
def _(app):
    network_fixture()
    baude.save_settings(new_session_host="mesh:0123abcd", new_session_host_name="old-mini", sidebar_groups=None)
    win = app.window(opts(cwd=NET["folders"][0]))
    T.pump(1)
    return win


@scene("55s-network-host-menu", "Right-click New session's host, one reached over ssh: Deactivate, then Add Host")
def _(app):
    win = network_window(app, None, host=None)
    r = studio(win)
    win.sidebar.pick_host(baude.host_key(r))
    win.sidebar.fill_new_hosts()
    T.pump(0.2)
    host_right_click(win)
    return win


@scene("55t-network-host-deactivated", "lab-mac deactivated (its right-click → Deactivate): said over its chats, "
                                       "grayed; its right-click has Activate")
def _(app):
    win = network_window(app, None)
    win.connect("unrealize", lambda *_: baude.network().deactivate(NET["lab"][1], False))  # (as it was, for the next)
    win.sidebar.deactivate_host(baude.host_key(NET["lab"][1]), True)
    T.wait_for(lambda: win.sidebar.host_note.get_revealed(), "the host note")
    T.pump(0.3)
    host_right_click(win)
    return win


BOTS = {"Write the release notes for 2.4": "Juniper", "Plan the Q1 roadmap": "Fern"}


def lab_bots(win):
    """Two of lab-mac's chats made Bots (Juniper and Fern), as Promote makes them, and the sidebar showing them; made
    chats again as the window goes, for the next scene."""
    server = NET["lab"][0]

    def made(on):
        with server.lock:
            for prompt, name in BOTS.items():
                server.set_bot(server.sessions[NET["ids"][prompt]], {"name": name} if on else None)
    win.connect("unrealize", lambda *_: made(False))
    made(True)
    T.wait_for(lambda: sum(win.sidebar.list.get_row_at_index(i).has_css_class("bot-row") for i in range(40)
                           if win.sidebar.list.get_row_at_index(i) is not None) >= len(BOTS), "the Bots' rows", 30)


@scene("55v-network-bots", "Two of lab-mac's chats made Bots: listed first, each by its picture (its initials) and its "
                           "name; Juniper open, its name in the header")
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, NET["ids"]["Write the release notes for 2.4"]))
    T.wait_for(lambda: win.session_id == NET["ids"]["Write the release notes for 2.4"], "Juniper open")
    T.pump(0.5)
    return win


def sub_bot(win):
    """lab-mac's tokenizer chat started by Juniper and promoted to a Bot of its own (Release QA), a sub-Bot under
    Juniper; a chat of no one's again as the window goes."""
    server = NET["lab"][0]
    s = server.sessions[NET["ids"]["Speed up the tokenizer's hot loop"]]

    def made(on):
        with server.lock:
            if on:
                s.meta["spawned_by"] = NET["ids"]["Write the release notes for 2.4"]
            else:
                s.meta.pop("spawned_by", None)
            server.set_bot(s, {"name": "Release QA"} if on else None)
    win.connect("unrealize", lambda *_: made(False))
    made(True)
    def listed():
        rows = (win.sidebar.list.get_row_at_index(i) for i in range(80))
        return any((info := getattr(r, "info", None) or {}).get("bot") and info.get("bot_of") for r in rows if r)
    T.wait_for(listed, "the sub-Bot's row", 30)


@scene("55v2-network-sub-bot", "The sidebar: lab-mac's Bots first, Release QA a sub-Bot under Juniper, then the chats "
                               "by folder")
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    sub_bot(win)
    T.pump(0.5)
    return win


@scene("55v3-network-bot-memory", "Side panel, Memory: Juniper's memory, Juniper open", size=(1200 + SIDEBAR, H))
def _(app):
    from baudelib import docsreview, serverrun
    win = network_window(app, None)
    lab_bots(win)
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    with server.lock:
        folder = serverrun.bot_dir(server.state_dir, server.sessions[bot].meta)
        memory = ("# Juniper\n\nWrites the release notes for each version.\n\n## Keep in mind\n"
                  "- Notes go in docs/releases, one file a version\n- Ask before naming people\n")
        for path in (os.path.join(server.docs_folder(folder), docsreview.MEMORY), os.path.join(folder, "memory.seen.md")):
            with open(path, "w") as f:
                f.write(memory)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.memory_page.get_visible(), "Juniper open, its Memory")
    win.show_panel(True, "memory")
    T.pump(1.5)
    return win


MEMORY_SEEN = ("# Juniper\n\nWrites the release notes for each version.\n\n## Keep in mind\n"
               "- Notes go in docs/releases, one file a version\n- Ask before naming people\n")
MEMORY_NOW = ("# Juniper\n\nWrites the release notes for each version, and the changelog.\n\n## Keep in mind\n"
              "- Notes go in docs/releases, one file a version\n- Ask before naming people\n"
              "- Check [[Work:Plans]] before each release\n")
DOC_PAGES = {"Work.md": "# Work\n\nWhat's on now.\n", "Work/Plans.md": "# Plans\n\n- 2.4 notes by Friday\n- 2.5 in March\n",
             "Ideas/Later.md": "# Later\n\nA release checklist.\n"}


def bot_memory_docs(win, bot, seen=MEMORY_SEEN, now=MEMORY_NOW, pages=True):
    """lab-mac's Bot (bot) given its memory (what's accepted of it seen, the Bot's changes since: now) and docs pages
    (Work, Work:Plans, Ideas:Later, Ideas a folder with no page of its own), accepted; gone again as the window goes.
    The memtasks side panel shots (tests/side_panel_scenes/memtasks.py) make the same through the wire."""
    import shutil
    from baudelib import docsreview, serverrun
    server = NET["lab"][0]
    with server.lock:
        s = server.sessions[bot]
        folder = serverrun.bot_dir(server.state_dir, s.meta)
        win.connect("unrealize", lambda *_: shutil.rmtree(folder, ignore_errors=True))
        if pages:
            for path, text in DOC_PAGES.items():
                server.bot_docs(s, {"action": "write", "path": path, "text": text})
            review = docsreview.Review(os.path.join(folder, "docs"))
            review.seen = {**review.seen, **review.current}
            review.save()
        if now is not None:
            server.bot_memory(s, now, seen)


def bot_memory_open(win, bot, pages=False, pick=None):
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.memory_page.get_visible(), "the Bot open, its Memory")
    win.show_panel(True, "memory")
    mem = win.panel.memory
    T.wait_for(lambda: mem.editor is not None and mem.editor.get_sensitive(), "its memory read")
    if pages:
        T.wait_for(lambda: mem.bar.get_visible(), "its docs listed")
        mem.show_pages(True)
    if pick:
        mem.pick(pick)
        T.wait_for(lambda: mem.doc == pick and mem.editor.get_sensitive(), "the page read")
    T.pump(1.5)
    return mem


@scene("55v4-network-bot-memory-changes", "Side panel, Memory: what Juniper wrote in its memory since you last decided, "
                                          "red and green in the page, the grey review bar under it (P297, P729)",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    bot_memory_docs(win, bot, pages=False)
    bot_memory_open(win, bot)
    return win


@scene("55v5-network-bot-docs", "Side panel, Memory: Juniper's docs, its list of pages open beside the page (Record's "
                                "compact rows, Ideas a folder with no page: grey italic), Work:Plans shown under the "
                                "breadcrumb docs / Work / Plans (P646, P652, P653)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    bot_memory_docs(win, bot, now=MEMORY_SEEN)
    bot_memory_open(win, bot, pages=True, pick="Work:Plans")
    return win


@scene("55v6-network-bot-docs-menu", "Side panel, Memory: the breadcrumb's docs clicked, its menu of the pages at the "
                                     "top (P646, P649)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    bot_memory_docs(win, bot, now=MEMORY_SEEN)
    mem = bot_memory_open(win, bot)
    mem.crumbs.get_first_child().popup()
    T.pump(0.8)
    return win


@scene("55v7-network-bot-memory-empty", "Side panel, Memory: Fern's, nothing written in it yet: the page empty to write "
                                        "in, no line about it (P363)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot_memory_open(win, NET["ids"]["Plan the Q1 roadmap"])
    return win


@scene("55v8-network-bot-memory-hold", "Side panel, Memory: Juniper's changes under review, Accept held halfway: its "
                                       "fill over half the button, flush and clipped to its corners, the bar saying "
                                       "what letting it fill does (P729, P757)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    bot_memory_docs(win, bot, pages=False)
    mem = bot_memory_open(win, bot)
    accept = mem.review.actions[0]  # (held, and stopped partway: reviewbar.HoldAction's fill and its tick's holding)
    accept.fill = 0.5
    accept.holding(0.5)
    accept.progress.queue_draw()
    T.pump(0.5)
    return win


@scene("55v9-network-bot-memory-offline", "Side panel, Memory: Juniper's host out of reach after its memory was read: "
                                          "the line saying so above it, the page greyed as it was last read (P306)",
       size=(1200 + SIDEBAR, H))
def _(app):
    from baudelib.client import UNREACHED
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    bot_memory_docs(win, bot, now=MEMORY_SEEN, pages=False)
    mem = bot_memory_open(win, bot)
    mem.reached(False, UNREACHED[0])  # (a read's answer when its host wasn't reached: Remote.request's)
    T.pump(0.5)
    return win


@scene("55x-network-chat-refs", "@ in a chat's box: its list of chats, a Bot's with its picture and \"Bot\", and the "
                                "one picked lit where the left bar lists it (BaudeInternal#476)")
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    buf = win.input.get_buffer()
    buf.insert_at_cursor("Ask ")
    buf.insert_at_cursor("@")
    T.wait_for(lambda: win.refs.visible() and win.refs.shown, "@'s list")
    win.refs.picks.move(next(i for i, it in enumerate(win.refs.shown) if it["surface"] == "Juniper"))
    T.pump(0.8)
    return win


def refs_folder():
    """A small repository for the @ and ⌘K scenes' names: a few files and folders, two branches, a commit."""
    import subprocess
    folder = os.path.join(T.TMP, "net", "release-tools")
    if not os.path.isdir(os.path.join(folder, ".git")):
        for path, text in {"README.md": "# Release tools\n", "release/notes.py": "def notes():\n    pass\n",
                           "release/changelog.md": "# 2.4\n", "docs/releasing.md": "Steps\n",
                           "tokenizer/fast_loop.py": "LOOP = 1\n"}.items():
            os.makedirs(os.path.dirname(os.path.join(folder, path)), exist_ok=True)
            with open(os.path.join(folder, path), "w") as f:
                f.write(text)
        who = ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.com"]
        for args in (["init", "-q", "-b", "main"], [*who, "add", "."], [*who, "commit", "-qm", "Release notes tool"],
                     ["branch", "release/2.4"]):
            subprocess.run(["git", "-C", folder, *args], check=True, capture_output=True)
    return folder


def refs_window(app):
    """lab-mac's Bots (Juniper, Fern) and sub-Bot (Release QA), and a chat here in refs_folder: what the @ list and
    ⌘K both list."""
    network_fixture()
    baude.save_settings(new_session_host=None, sidebar_groups=None)
    win = app.window(opts(cwd=refs_folder()))
    T.wait_for(lambda: session_row(win, NET["ids"]["Write the release notes for 2.4"]) is not None,
               "the network's sessions", 30)
    lab_bots(win)
    sub_bot(win)
    T.pump(0.5)
    return win


def refs_at(win, typed, pick=None):
    """@ typed in the chat's box, then typed (a letter at a time), pick picked."""
    buf = win.input.get_buffer()
    for text in ("Ask ", "@", *typed):
        buf.insert_at_cursor(text)
        T.pump(0.05)
    names = win.panel.meta.names
    T.wait_for(lambda: win.refs.visible() and any(it.get("kind") != "chat" for it in win.refs.shown) and
               not names.busy, "@'s list, the folder's names in it", 30)
    T.pump(0.5)
    if pick is not None:
        win.refs.picks.move(next(i for i, it in enumerate(win.refs.shown) if it["surface"] == pick))
    T.pump(0.8)
    return win


def refs_palette(win, typed, pick=None):
    """⌘K over the window, typed in its search, pick picked."""
    from refpopovers import RefPalette
    palette = RefPalette(win)
    palette.present(win)
    T.wait_for(lambda: win.get_visible_dialog() is palette and not palette.space.busy and
               any(it.get("kind") != "chat" for it in palette.space.items()), "⌘K's list", 30)
    palette.entry.set_text(typed)
    T.pump(0.8)
    if pick is not None:
        palette.selection.set_selected(palette.shown().index(pick))
    T.pump(0.8)
    return win


@scene("55y1-refs-at", "@ in a chat's box, nothing typed: the chats (newest first), the Bots with their pictures, "
                       "the sub-Bot, then the folder's files and branches; Juniper picked")
def _(app):
    return refs_at(refs_window(app), "", "Juniper")


@scene("55y2-refs-palette", "⌘K in the same window, nothing typed: the same names as @ lists them; Juniper picked")
def _(app):
    return refs_palette(refs_window(app), "", "Juniper")


@scene("55y3-refs-at-typed", "@rel typed: the chats, Bots, files and branches that match, the typed letters lit")
def _(app):
    return refs_at(refs_window(app), "rel")


@scene("55y4-refs-palette-typed", "⌘K with rel typed: the same matches as @rel, the typed letters lit")
def _(app):
    return refs_palette(refs_window(app), "rel")


@scene("55w-network-make-bot", "Right-click a chat on lab-mac → Promote: its picture, Choose Picture, and the "
                               "Bot's name, the chat's title to keep or type over")
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    win.sidebar.ask_bot(sidebar_row(win, "Speed up the tokenizer's hot loop").info)
    T.pump(0.3)
    return win


@scene("55u-network-meta-host-button", "Meta's button:host for lab-mac, pressed, with this machine picked: lab-mac's "
                                       "chats listed, and New session on it")
def _(app):
    win = network_window(app, None, host=None)
    btn = win.panel.meta.button("host", ["lab-mac"])
    btn.emit("clicked")
    T.wait_for(lambda: sidebar_row(win, "Write the release notes for 2.4") is not None, "lab-mac's chats")
    return win


@scene("55g-network-session-menu", "Right-click a network session: Rename, Archive and Move to Trash, done on its "
                                   "host; one at a turn: Stop; one whose host is gone: Delete (it comes back when it's "
                                   "used again)")
def _(app):
    win = network_window(app)
    win.sidebar.show_menu(sidebar_row(win, "Write the release notes for 2.4"), 120, 14)
    return win


@scene("55i-network-subagent", "A network session's subagent in the side panel: its own transcript, fetched from its "
                               "server with the session's", size=(1200 + SIDEBAR, H))
def _(app):
    sid = subagent_session()
    win = network_window(app, "Planning", sid)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, sid))
    T.wait_for(lambda: win.remote is not None and win.session_id == sid and win.proc is not None, "opened")
    T.wait_for(lambda: "toolu_ag1" in win.panel.agent_rows, "its subagent")
    win.show_panel(True, "agents")
    win.panel.open_agent("toolu_ag1")
    end = time.monotonic() + 5  # (its details: what's mirrored of its transcript, read as it's there)
    while "28" not in T.labels_text(win.panel.agent_view("toolu_ag1")) and time.monotonic() < end:
        T.pump(0.1)
    return win


@scene("55j-network-renamed", "A network session renamed (Rename, or F2): its server renames it, and it's listed "
                              "and shown by its new name")
def _(app):
    network_fixture()
    sid = NET["ids"]["Plan the Q1 roadmap"]
    win = network_window(app, "Planning", sid)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, sid))
    T.wait_for(lambda: win.remote is not None and win.session_id == sid and win.proc is not None, "opened")
    win.sidebar.rename(session_row(win, sid).info, "Q1 roadmap: first draft")
    T.wait_for(lambda: (session_row(win, sid).info.get("title") or "").startswith("Q1 roadmap"), "renamed")
    T.pump(0.3)
    return win


@scene("53c-folder-collapse", "Folders collapse: the arrow appears beside the name when the pointer is near "
                              "(and stays while collapsed); archived sessions sit in a collapsed group at the end")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: sidebar_row(win, "App creation test") is not None, "rows")
    win.sidebar.archive(sidebar_row(win, "Refactor settings").info)
    win.sidebar.toggle_folder(os.path.join(T.TMP, "acme-app"))
    for i in range(60):  # the pointer near "No folder (Claude Desktop)"
        row = win.sidebar.list.get_row_at_index(i)
        if row is not None and getattr(row, "key", None) == "scratch":
            row.get_child().add_css_class("hover")
            break
    return win


DESKTOP = {"Plan the onboarding flow": "d5300000-0000-4000-8000-000000000001",
           "Onboarding, shorter": "d5300000-0000-4000-8000-000000000002",
           "Review the pricing page": "d5300000-0000-4000-8000-000000000003"}


def desktop_chats():
    """Claude Desktop's chats here, in its own list (its chats' files, as test_desktop_index writes them): two in
    desk-app, one of them forked from the other, and one in desk-site; with two terminal chats in desk-app beside them.
    Returns desk-app."""
    app_dir, site = (os.path.join(T.TMP, name) for name in ("desk-app", "desk-site"))
    for d in (app_dir, site):
        os.makedirs(d, exist_ok=True)
    now, entries = time.time(), []
    for n, (title, folder, ago, fork) in enumerate((
            ("Plan the onboarding flow", app_dir, 1800, None), ("Onboarding, shorter", app_dir, 2400, "local_0"),
            ("Review the pricing page", site, 90000, None))):
        age(T.write_session(folder, DESKTOP[title], title=title), ago)  # (DESKTOP's ids, the transcripts' too)
        entries.append({"sessionId": f"local_{n}", "cliSessionId": DESKTOP[title], "title": title, "cwd": folder,
                        "createdAt": (now - ago - 600) * 1000, "lastActivityAt": (now - ago) * 1000,
                        **({"forkedFromSessionId": fork} if fork else {})})
    for n, (title, ago) in enumerate((("Fix the login bug", 600), ("Tidy the changelog", 7200))):
        age(T.write_session(app_dir, f"d5310000-0000-4000-8000-00000000000{n}", title=title), ago)
    T.write_desktop_index(entries)
    return app_dir


@scene("53e-desktop-group", "Claude Desktop's chats in the Desktop group: apart from the folders, first, nested as "
                            "Desktop nests them")
def _(app):
    win = app.window(opts(cwd=desktop_chats()))
    T.wait_for(lambda: sidebar_row(win, "Review the pricing page") is not None, "Desktop's chats")
    return win


@scene("53e2-desktop-group-menu", "All groups ▾: Desktop first among the groups, while there are Desktop chats")
def _(app):
    win = app.window(opts(cwd=desktop_chats()))
    T.wait_for(lambda: sidebar_row(win, "Review the pricing page") is not None, "Desktop's chats")
    win.sidebar.view_btn.popup()
    return win


@scene("55x-network-desktop", "lab-mac picked: its Claude Desktop chats, which it lists, in the Desktop group, apart "
                              "and first")
def _(app):
    network_fixture()
    desktop_chats()
    win = network_window(app, None)
    T.wait_for(lambda: sidebar_row(win, "Review the pricing page") is not None, "lab-mac's Desktop chats", 20)
    return win


@scene("55x2-network-desktop-elsewhere", "One of lab-mac's Desktop chats open while Claude Desktop writes it: said, "
                                         "and no text box till it's done")
def _(app):
    network_fixture()
    desktop_chats()
    win = network_window(app, None)
    T.wait_for(lambda: sidebar_row(win, "Plan the onboarding flow") is not None, "lab-mac's Desktop chats", 20)
    win.sidebar.on_activate(win.sidebar.list, sidebar_row(win, "Plan the onboarding flow"))
    T.wait_for(lambda: win.remote is not None and win.session_id == DESKTOP["Plan the onboarding flow"], "opened")
    with open(T.baudelib.transcripts.find_session(DESKTOP["Plan the onboarding flow"])["path"], "a") as f:  # (Claude Desktop, writing it now)
        f.write(json.dumps({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "text", "text": "Splitting the flow into three screens."}]}}) + "\n")
    T.wait_for(lambda: getattr(win, "banner_kind", None) == "live", "said", 20)
    return win


@scene("53d-live-tail", "A session active elsewhere: new messages appear as they're written, a spinner while "
                        "it works, and the input is off until it goes quiet")
def _(app):
    proj = os.path.join(T.TMP, "tail-proj")
    os.makedirs(proj, exist_ok=True)
    path = T.write_session(proj, "44444444-0000-4000-8000-000000000004", title="Running in Claude Desktop")
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: sidebar_row(win, "Running in Claude Desktop") is not None, "rows")
    win.resume_session(sidebar_row(win, "Running in Claude Desktop").info)
    with open(path, "a") as f:
        f.write(json.dumps({"type": "user", "message": {"content": "now add a test for it"}}) + "\n")
        f.write(json.dumps({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "Adding a regression test for the login fix."},
            {"type": "tool_use", "id": "live1", "name": "Bash",
             "input": {"command": "pytest -q tests/test_auth.py", "description": "Run the auth tests"}}]}}) + "\n")
    T.wait_for(lambda: "Adding a regression test" in T.labels_text(win.transcript), "tailed")
    win.sidebar.set_state(win.session_state())
    return win


@scene("51b-resumed-after-writing", "Writing to a past session takes it up: '— resumed —' marks where, above "
                                    "your message")
def _(app):
    proj = os.path.join(T.TMP, "resume-write-proj")
    os.makedirs(proj, exist_ok=True)
    path = T.write_session(proj, "99999999-0000-4000-8000-00000000000b", title="Login bug")
    old = time.time() - 3600
    os.utime(path, (old, old))
    win = app.window(opts(cwd=proj))
    win.resume_session(baude.read_session_info(path))
    T.pump(0.3)
    T.type_and_send(win, "and the logout bug?")
    T.wait_for(lambda: T.button(win, "Allow"), "the reply's permission prompt")
    return win


@scene("51c-claude-events", "Claude Code's own events in a turn: a commit and a push (each with Show in Git), "
                           "a commit in another folder, background agents stopped, a notification, a warning; the "
                           "rest say nothing, never a raw name; then notes the chat makes itself")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "SYSTEM EVENTS")
    T.wait_for(lambda: not win.busy, "turn end")
    for note in (wording.say("chat_header.model_note", name="Opus 4.7"), wording.say("tool_calls.denied_tool", tool="Bash"),
                 wording.say("chat_notes.interrupted")):
        win.note(note)
    return win


@scene("54-task-notifications", "Background tasks that ended while Claude worked: one quiet line each, "
                                "✓ or ✗, the tool and its description (a link back to its card), not the raw "
                                "command or the XML they arrive in")
def _(app):
    proj = os.path.join(T.TMP, "tasknote-proj")
    os.makedirs(proj, exist_ok=True)
    path = T.write_session(proj, "99999999-0000-4000-8000-00000000000c", title="Build and test")

    def started(tool_id, cmd, description):
        return json.dumps({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": tool_id, "name": "Bash",
             "input": {"command": cmd, "description": description, "run_in_background": True}}]}}) + "\n" + \
            json.dumps({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": tool_id, "content":
                 f"Command running in background with ID: {tool_id}. Output is being written to: /tmp/{tool_id}"}]}}) + "\n"

    def note(status, summary, tool_id):
        return json.dumps({"type": "user", "message": {"role": "user", "content": (
            f"<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>{tool_id}</tool-use-id>\n"
            f"<output-file>/tmp/claude-501/tasks/b1.output</output-file>\n<status>{status}</status>\n"
            f"<summary>{summary}</summary>\n</task-notification>")}}) + "\n"
    with open(path, "a") as f:
        f.write(started("bg_dev", "cd web && npm run dev -- --port 5173 > /tmp/dev.log 2>&1", "Launch the dev server"))
        f.write(started("bg_e2e", "cd web && npx playwright test --reporter=line 2>&1 | tail -40", "Run the e2e suite"))
        f.write(note("completed", 'Background command "cd web &amp;&amp; npm run dev -- --port 5173 &gt; /tmp/dev.log '
                                  '2&gt;&amp;1" completed (exit code 0)', "bg_dev"))
        f.write(json.dumps({"type": "assistant", "message": {"stop_reason": "end_turn", "content": [
            {"type": "text", "text": "The dev server is up on port 5173."}]}}) + "\n")
        f.write(note("failed", 'Background command "Run the e2e suite" failed with exit code 1', "bg_e2e"))
        f.write(json.dumps({"type": "assistant", "message": {"stop_reason": "end_turn", "content": [
            {"type": "text", "text": "Two e2e tests failed; both time out waiting for the login form."}]}}) + "\n")
    old = time.time() - 3600
    os.utime(path, (old, old))
    win = app.window(opts(cwd=proj))
    win.resume_session(baude.read_session_info(path))
    return win


@scene("70-background-running", "A background command: card keeps spinning, status bar shows it running")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "toolu_bg1" in win.tool_cards and win.tool_cards["toolu_bg1"].state == "background", "bg")
    return win


@scene("71-background-finished", "It finished: ✓ with its output, then the turn the CLI started by itself")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND")
    T.wait_for(lambda: "The build finished" in T.labels_text(win.transcript) and not win.busy, "follow-up", 10)
    win.tool_cards["toolu_bg1"].output_toggle.set_expanded(True)
    return win


@scene("72-panel-processes", "Side panel, Processes: live output tail and a stop button", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "bg1" in win.panel.proc_rows, "row")
    win.show_panel(True, "processes")
    win.panel.proc_rows["bg1"].set_expanded(True)
    T.pump(1.2)  # one output poll
    return win


@scene("72c-panel-process-full", "Side panel, Processes: a process filling the page, its row its header, back out",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "bg1" in win.panel.proc_rows, "row")
    win.show_panel(True, "processes")
    win.panel.open_process(win.panel.proc_rows["bg1"])
    T.pump(1.2)  # one output poll
    return win


@scene("72b-panel-processes-long", "Side panel, Processes: commands without a description are one line of code "
                                   "(the whole command when opened, highlighted)", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    cmds = [
        ("J=gen_79fd3c530feb4fd29bbb9a; D=/home/naza/projects/demo-app/.local/widget-bench/v7-smoke-2/$J; while docker "
         "exec demo-app-runner-1 test -d /var/lib/runner/$J 2>/dev/null; do docker exec demo-app-runner-1 sh -c "
         "\"cd /var/lib/runner/$J && tar cf - --exclude=node_modules workspace\" > $D/snap.tar.tmp; sleep 30; done"),
        "until [ $(docker exec demo-postgres psql -tAc 'select count(*) from installs') -ge 8 ]; do sleep 10; done",
    ]
    for n, cmd in enumerate(cmds):
        tid = f"lp{n}"
        win.render_assistant([{"type": "tool_use", "id": f"toolu_{tid}", "name": "Bash",
                               "input": {"command": cmd, "run_in_background": True}}])
        win.on_msg(win.proc, {"type": "system", "subtype": "task_started", "task_id": tid, "tool_use_id": f"toolu_{tid}",
                              "description": cmd, "task_type": "local_bash"})
    win.render_assistant([{"type": "tool_use", "id": "toolu_lp9", "name": "Bash",
                           "input": {"command": "npm run dev", "description": "Start the dev server",
                                     "run_in_background": True}}])
    win.on_msg(win.proc, {"type": "system", "subtype": "task_started", "task_id": "lp9", "tool_use_id": "toolu_lp9",
                          "description": "Start the dev server", "task_type": "local_bash"})
    win.show_panel(True, "processes")
    win.panel.proc_rows["lp0"].set_expanded(True)
    return win


@scene("73-panel-subagents", "Side panel, Subagents: each run with status, tool uses, tokens, time", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "SUBAGENT")
    T.wait_for(lambda: "subagent counted" in T.labels_text(win.transcript) and not win.busy, "done", 10)
    win.show_panel(True, "agents")
    return win


@scene("74-panel-subagent-detail", "A subagent's own transcript: its prompt, tool calls and answer", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "SUBAGENT")
    T.wait_for(lambda: "subagent counted" in T.labels_text(win.transcript) and not win.busy, "done", 10)
    win.show_panel(True, "agents")
    win.panel.open_agent("toolu_ag1")
    return win


@scene("74b-panel-nested-subagents", "Nested subagents: an agent's own agents sit under it in the list "
                                    "(here the outer one is still running)", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "SUBAGENT")
    T.wait_for(lambda: "subagent counted" in T.labels_text(win.transcript) and not win.busy, "done", 10)
    T.type_and_send(win, "NESTED HOLD")
    T.wait_for(lambda: "toolu_ag2_inner" in win.panel.agent_rows
               and win.panel.agent_rows["toolu_ag2_inner"].status.state == "done", "inner done", 10)
    win.show_panel(True, "agents")
    return win


@scene("74d-panel-finished", "Subagents and processes that finished over five minutes ago folded into Finished "
                            "under the list (opened here); one that just finished greyed above it", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "SUBAGENT")
    T.wait_for(lambda: "subagent counted" in T.labels_text(win.transcript) and not win.busy, "done", 10)
    T.type_and_send(win, "NESTED HOLD")
    T.wait_for(lambda: "toolu_ag2_inner" in win.panel.agent_rows
               and win.panel.agent_rows["toolu_ag2_inner"].status.state == "done", "inner done", 10)
    done = win.panel.agent_done
    done.at[win.panel.agent_rows["toolu_ag1"]] -= done.FINISHED_S + 1  # (the first run: finished long ago)
    done.sweep()
    done.toggle()
    win.show_panel(True, "agents")
    return win


@scene("74c-panel-nested-detail", "The outer agent's transcript: the inner agent is one of its tool calls, "
                                  "linked to its own transcript", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "NESTED HOLD")
    T.wait_for(lambda: "toolu_ag1_inner" in win.panel.agent_rows
               and win.panel.agent_rows["toolu_ag1_inner"].status.state == "done", "inner done", 10)
    T.wait_for(lambda: "helper counted" in T.labels_text(win.panel.agent_view("toolu_ag1")), "outer reply")
    win.show_panel(True, "agents")
    win.panel.open_agent("toolu_ag1")
    for group in T.find(win.panel.agent_view("toolu_ag1"), baude.ToolGroup):
        group.toggle.set_expanded(True)
    win.tool_cards["toolu_ag1_inner"].output_toggle.set_expanded(True)
    return win


ARTIFACT_URL = "https://claude.ai/artifact/EXAMPLEart1fact2demo3x"


def publish_artifact(win, tool_id="art", title="Acme Fleet Ops", icon="chart", url=ARTIFACT_URL):
    page = os.path.join(T.TMP, f"{tool_id}.html")
    with open(page, "w") as f:
        f.write(f"<!doctype html><title>{title}</title><body>dashboard</body>")
    win.render_assistant([{"type": "tool_use", "id": tool_id, "name": "Artifact",
                           "input": {"file_path": page, "icon": icon, "description": "Day's jobs, runs and numbers"}}])
    win.render_tool_results([{"type": "tool_result", "tool_use_id": tool_id, "content":
                              f'Published {page} at {url} (Version 2, version id 1-a) Icon: "{icon}".'}])


@scene("75-side-questions", "/btw side questions: each its own forked, unsaved claude; answers here, the chat "
                             "carries on (two threads, one with a follow-up)", size=(1200 + SIDEBAR, H))
def _(app):
    proj = os.path.join(T.TMP, "btw-proj")
    os.makedirs(proj, exist_ok=True)
    win = app.window(opts(cwd=proj))
    # (its transcript, as claude would have it, so the side questions fork it: the host process's chat's id)
    T.write_session(proj, win.session_id, title="Main chat")
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "main turn")
    first = win.ask_side_question("what does make do here?")
    win.ask_side_question("is the build cached?")
    T.wait_for(lambda: all(not q.busy for q in win.panel.side_questions()), "answers")
    first.ask("and how long does it take?")
    T.wait_for(lambda: not first.busy, "follow-up")
    return win


@scene("75b-side-question-new", "Side questions' + (or the box over the list): a new one asked, and another "
                                "waiting for its question", size=(1200 + SIDEBAR, H))
def _(app):
    proj = os.path.join(T.TMP, "btw-new-proj")
    os.makedirs(proj, exist_ok=True)
    win = app.window(opts(cwd=proj))
    T.write_session(proj, win.session_id, title="Main chat")
    win.show_panel(True, "btw")
    ask = getattr(win.panel, "btw_ask", None)
    plus = getattr(win.panel, "btw_new", None)
    if ask is not None:  # (the box over the list: one asked in it, another typed and not yet sent)
        ask.input.get_buffer().set_text("what does make do here?")
        first = win.panel.ask_typed()
        T.wait_for(lambda: first.answer is not None and not first.busy, "answer")
        ask.input.get_buffer().set_text("is the build cached?")
    elif plus is not None:  # (before the +: the page as it was)
        plus.emit("clicked")
        first = win.panel.side_questions()[0]
        if hasattr(first, "composer"):
            first.composer.get_buffer().set_text("what does make do here?")
            first.submit()
        else:
            first.follow.set_text("what does make do here?")
            first.follow.emit("activate")
        T.wait_for(lambda: first.answer is not None and not first.busy, "answer")
        plus.emit("clicked")
    return win


def _side_questions_three(app, name):
    proj = os.path.join(T.TMP, name)
    os.makedirs(proj, exist_ok=True)
    win = app.window(opts(cwd=proj))
    T.write_session(proj, win.session_id, title="Main chat")
    for q in ("what does make do here?", "is the build cached?", "which tests are slow?"):
        win.ask_side_question(q)
    T.wait_for(lambda: all(not q.busy for q in win.panel.side_questions()), "answers")
    return win


@scene("75c-side-questions-rows", "Side questions as rows titled with their questions: one open under its line, two "
                                  "closed", size=(1200 + SIDEBAR, H))
def _(app):
    win = _side_questions_three(app, "btw-rows-proj")
    for q in win.panel.side_questions()[1:]:
        if hasattr(q, "set_expanded"):
            q.set_expanded(False)
    return win


@scene("75d-side-question-full", "A side question filling the Side questions page, a back button out",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = _side_questions_three(app, "btw-full-proj")
    q = win.panel.side_questions()[1]
    if hasattr(win.panel, "open_side_question"):
        win.panel.open_side_question(q)
    return win


@scene("75e-side-questions-empty", "The Side questions page with none asked yet", size=(1200 + SIDEBAR, H))
def _(app):
    proj = os.path.join(T.TMP, "btw-empty-proj")
    os.makedirs(proj, exist_ok=True)
    win = app.window(opts(cwd=proj))
    win.show_panel(True, "btw")
    return win


@scene("76-tail-background-tasks", "Viewing a session running elsewhere: its background command and subagent "
                                   "(with its own transcript) rebuilt from the files, in the side panel",
       size=(1200 + SIDEBAR, H))
def _(app):
    proj = os.path.join(T.TMP, "bg-tail-proj")
    os.makedirs(proj, exist_ok=True)
    T.write_bg_session(proj, "abababab-0000-4000-8000-0000000000aa", live=True)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: win.sidebar.find_info("abababab-0000-4000-8000-0000000000aa"), "listed")
    win.resume_session(win.sidebar.find_info("abababab-0000-4000-8000-0000000000aa"))
    T.pump(0.3)
    win.show_panel(True, "agents")
    win.panel.open_agent("ta1")
    return win


@scene("80-artifact-published", "Claude published an artifact: its card shows the page's title, version, Open and copy")
def _(app):
    win = app.window(opts())
    win.add(win.user_bubble("Build me an ops dashboard", []))
    publish_artifact(win)
    win.render_assistant([{"type": "text", "text": f"Your dashboard is live: {ARTIFACT_URL}"}])
    return win


@scene("81-artifact-links", "Artifact links in a reply become cards (known title, or 'Claude artifact'); links are clickable")
def _(app):
    win = app.window(opts())
    publish_artifact(win, "a1", "Ops Dashboard", "chart")
    win.render_assistant([{"type": "text", "text": "Two pages to compare:\n\n"
                           f"- the new one: {ARTIFACT_URL}\n- last month's: https://claude.ai/artifact/OLD123xyz\n\n"
                           "Docs: https://docs.gtk.org/gtk4/"}])
    return win


@scene("82-panel-artifacts", "Side panel, Artifacts: everything published or linked in this session", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    publish_artifact(win, "p1", "Ops Dashboard", "chart")
    publish_artifact(win, "p2", "Weekly Report", "doc", "https://claude.ai/artifact/WEEKLYrep0rt")
    publish_artifact(win, "p3", "Depot Map", "map", "https://claude.ai/artifact/DEPOTmap99")
    win.show_panel(True, "artifacts")
    return win


@scene("83-artifact-history", "A resumed Claude Desktop session: artifacts it published come back as cards")
def _(app):
    proj = os.path.join(T.TMP, "artifact-proj")
    os.makedirs(proj, exist_ok=True)
    page = os.path.join(proj, "quote-builder.html")
    with open(page, "w") as f:
        f.write("<title>Quote Builder</title>")
    sid = "77777777-0000-4000-8000-000000000007"
    d = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", proj.replace("/", "-"))
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, f"{sid}.jsonl")
    recs = [{"type": "user", "cwd": proj, "entrypoint": "claude-desktop", "message": {"content": "Make a quote builder"}},
            {"type": "assistant", "cwd": proj, "message": {"content": [{"type": "text", "text": "Done — it's published."}]}},
            {"type": "frame-link", "frameUrl": "https://claude.ai/artifact/QUOTEbuild3r", "path": page,
             "title": "Quote Builder", "artifactCount": 1},
            {"type": "custom-title", "customTitle": "Quote builder", "sessionId": sid}]
    with open(path, "w") as f:
        f.write("\n".join(json.dumps(r) for r in recs) + "\n")
    age(path)
    win = app.window(opts(cwd=proj))
    win.resume_session(baude.read_session_info(path))
    T.wait_for(lambda: win.session_id and win.proc, "resume")
    return win


def feedback_with_capture(win, regions=True):
    """A draft: text, and a capture of a chat with a reply (and two marked regions)."""
    win.render_assistant([{"type": "text", "text": "The background build is still running; I'll check it in a minute."},
                          {"type": "tool_use", "id": "fb1", "name": "Bash",
                           "input": {"command": "make -j8", "description": "Build everything"}}])
    win.render_tool_results([{"type": "tool_result", "tool_use_id": "fb1", "content": "ok"}])
    T.pump(0.4)
    draft = baude.FeedbackDraft()
    draft.text = "The process rows in the side panel wrap the whole command over dozens of lines."
    cap = baude.capture_window(win)
    if regions:
        for want in ("background build", "Build everything"):
            it = next(i for i in cap.items if want in i["text"])
            cap.regions.append((it["x"] - 6, it["y"] - 6, it["w"] + 12, it["h"] + 12))
    draft.captures.append(cap)
    win.feedback_draft = draft
    return cap


@scene("90-feedback-dialog", "Menu → Send Feedback: what's the issue or suggestion, and an empty box with + to "
                             "add a screen capture")
def _(app):
    win = app.window(opts())
    dlg = win.open_feedback()
    dlg.text.grab_focus()
    return win


@scene("91-feedback-capture-bar", "After +: the dialog steps aside and a bar at the bottom waits — go to what you "
                                  "want to show, then Capture")
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "Here's the table you asked for."}])
    dlg = win.open_feedback()
    T.pump(0.2)
    win.start_feedback_capture(dlg)
    T.pump(0.4)
    return win


@scene("92-feedback-with-capture", "Back in the dialog with a capture (the window as an image, plus its text on "
                                   "screen); click it to mark regions, + for another")
def _(app):
    win = app.window(opts())
    feedback_with_capture(win)
    win.open_feedback()
    return win


@scene("93-feedback-regions", "Marking regions on a capture: drag to outline what you mean, right-click one to "
                              "remove it; the text inside each is saved with it", size=(1200 + SIDEBAR, 860))
def _(app):
    win = app.window(opts())
    cap = feedback_with_capture(win)
    baude.RegionEditor(cap).present(win)
    return win


@scene("60m-models-any-case", "The same model on two hosts, named in different case (gpt-oss:20b here, gpt-oss:20B on "
                              "another host): listed once, as this machine names it")
def _(app):
    here = {"value": "ollama/gpt-oss:20b", "displayName": "gpt-oss:20b", "provider": "ollama"}
    there = {"value": "openai/mesh-other/gpt-oss:20B", "id": "gpt-oss:20B", "displayName": "gpt-oss:20B",
             "provider": "openai/mesh-other"}
    win = app.window(opts())
    T.wait_for(lambda: win.model_dd.values, "models")
    win.provider_choices = lambda: [("local|ollama", "This Mac", "Ollama", [here]),
                                    ("other|ollama", "other-host", "Ollama", [there])]
    win.sync_providers()
    popup_choices(win.model_dd)
    return win


@scene("60n-models-mesh", "The model picker open on a chat whose host has eight Ollama models and whose mesh has another "
                         "host with three more (one of them also here), an MLX model and Apple's: each listed once, under its "
                         "family, with its family's logo")
def _(app):
    def m(value, name, pid, **more):
        return {"value": value, "displayName": name, "provider": pid, **more}
    here = [m(f"ollama/{n}", n, "ollama", id=n, window=w) for n, w in (
        ("qwen3:8b", 40960), ("qwen3:30b", 40960), ("gemma3:4b", 32768), ("gemma3:12b", 32768),
        ("llama3.1:8b", 131072), ("deepseek-r1:8b", 131072), ("mistral:7b", 32768), ("phi4:14b", 16384))]
    there = "openai/mesh-studio-ollama"
    studio = [m(f"{there}/{n}", n, there, id=n, window=w) for n, w in (
        ("llama3.2:3b", 131072), ("gpt-oss:20b", 131072), ("qwen3:8b", 40960))]
    mlx = [m("agent/studio/mlx-community/Mistral-7B-Instruct-v0.3-4bit", "Mistral-7B-Instruct-v0.3-4bit", "agent/studio/mlx")]
    apple = [m("agent/studio/apple", "Apple Foundation Model", "agent/studio/apple")]
    win = app.window(opts())
    T.wait_for(lambda: win.model_dd.values, "models")
    win.provider_choices = lambda: [("local|ollama", "This Mac", "Ollama", here), ("studio|ollama", "studio", "Ollama", studio),
                                    ("studio|mlx", "studio", "MLX", mlx), ("studio|apple", "studio", "Apple", apple)]
    win.sync_providers()
    popup_choices(win.model_dd)
    return win


@scene("60p-models-antigravity", "The model picker open on a chat on Antigravity's Claude Opus 5.5, with Claude's, Codex's and "
                                "Antigravity's models: every Antigravity one under Antigravity with its logo, whatever it's called")
def _(app):
    win = app.window(opts())
    T.wait_for(lambda: win.model_dd.values, "models")
    win.model_dd.set_choices([
        ("default", "Default (recommended)"), ("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-4-6", "Sonnet 4.6"),
        ("claude-haiku-4-5", "Haiku 4.5"), ("codex/default", "Codex (default model)"),
        ("codex/gpt-5.4-codex", "GPT 5.4 Codex"), ("codex/gpt-5.4", "GPT 5.4"),
        ("antigravity/default", "Antigravity (default model)"), ("antigravity/gemini-4-hydrogen", "Gemini 4 Hydrogen"),
        ("antigravity/gemini-3.8-flash", "Gemini 3.8 Flash"), ("antigravity/gemini-pro-orchestrator", "Gemini Pro Orchestrator"),
        ("antigravity/claude-opus-5-5", "Claude Opus 5.5")])
    win.model_dd.select("antigravity/claude-opus-5-5")
    popup_choices(win.model_dd)
    return win


@scene("60-effort-unavailable", "A model without thinking effort: the effort picker is greyed out")
def _(app):
    win = app.window(opts())
    T.wait_for(lambda: win.model_dd.values, "models")
    win.model_dd.set_selected(win.model_dd.values.index("claude-haiku-4-5"))
    return win


@scene("61-context-high", "Context meter close to full (red), with a message to show it in use")
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "Long conversation…"}])
    win.show_context({"totalTokens": 181000, "maxTokens": 200000,
                      "categories": [{"name": "Messages", "tokens": 160000, "kind": "used"}]})
    return win


@scene("62-full-width", "Full-width text on a wide window", size=(1400 + SIDEBAR, 760))
def _(app):
    win = app.window(opts())
    win.lookup_action("fullwidth").change_state(GLib.Variant.new_boolean(True))
    win.render_assistant([{"type": "text", "text": "This paragraph stretches across the whole window "
                                                    "instead of stopping at 860 pixels. " * 4}])
    return win


@scene("63-zoomed", "Text zoomed to 140% (Ctrl +)")
def _(app):
    win = app.window(opts())
    win.set_zoom(1.4)
    win.render_assistant([{"type": "text", "text": "## Zoomed\nBigger text in the chat **and** the input box."}])
    win.input.get_buffer().set_text("typing at 140%")
    return win


# ---- the Feedback tab: a fake GitHub with feedback at every stage, the images of real windows (fixview.py)

def real_drag(win, labels, start, end):
    """A real mouse (tests/mouse.py) dragged from a character of a label to one of another, through those between."""
    import mouse
    hand = mouse.Mouse(win)

    def at(label, i):
        ox, oy = label.get_layout_offsets()
        pos = label.get_layout().index_to_pos(len(label.get_text()[:i].encode()))
        return label.compute_point(win, T.widgets.Graphene.Point().init(
            ox + pos.x / T.Pango.SCALE + 1, oy + (pos.y + pos.height / 2) / T.Pango.SCALE))[1]

    points = [at(labels[start[0]], start[1]), at(labels[start[0]], start[1] + 8),
              *(at(labels[i], 4) for i in range(start[0] + 1, end[0])), at(labels[end[0]], end[1])]
    hand.down(points[0].x, points[0].y)
    T.pump(0.05)
    for p in points[1:]:
        hand.drag(p.x, p.y)
        T.pump(0.05)
    hand.up(points[-1].x, points[-1].y)
    T.pump(0.1)


@scene("97-chat-selection", "A drag from one paragraph of a reply to another: what it passes is selected, and copied")
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text":
                           "The nightly job stopped at the export step, because the bucket's credentials had expired "
                           "an hour before it ran.\n\nThree things follow from that:\n\n"
                           "- the export is still queued, so nothing was lost\n"
                           "- the retry won't help until the credentials are renewed\n"
                           "- yesterday's numbers are the newest in the dashboard\n\n"
                           "Once they're renewed, run the job again by hand and it picks up where it stopped, with no "
                           "need to start the export from the beginning."}])
    T.pump(0.4)
    labels = [w for w in T.widgets.walk(win.transcript) if isinstance(w, Gtk.Label) and w.get_selectable()]
    real_drag(win, labels, (0, 20), (len(labels) - 1, 40))
    return win


def window_png(app, css=None):
    """A real window as a PNG, offscreen or not: the empty chat, with css added (what a fix might have changed)."""
    app.next_size = (900, 560)
    win = app.window(opts())
    provider = None
    if css:
        provider = Gtk.CssProvider()
        provider.load_from_string(css)
        Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_USER)
    T.pump(0.5)
    snap = Gtk.Snapshot()
    Gtk.WidgetPaintable.new(win).snapshot(snap, win.get_width(), win.get_height())
    png = win.get_native().get_renderer().render_texture(snap.to_node(), None).save_to_png_bytes().get_data()
    if provider:
        Gtk.StyleContext.remove_provider_for_display(Gdk.Display.get_default(), provider)
    T.close(win)
    return png


def saved_note(name, text, png, issue=None):
    """A note as Send Feedback leaves it, with a capture."""
    folder = os.path.join(baude.feedback_dir(), name)
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, "feedback.md"), "w") as f:
        f.write(f"# Feedback 2026-10-{name[6:8]} 14:20\n\n{text}\n\n## Context\n\n- session: s1 (Runner Dashboard)\n"
                f"- folder: {T.TMP}\n- Baude: x\n")
    with open(os.path.join(folder, "capture-1.png"), "wb") as f:
        f.write(png)
    if issue:
        with open(os.path.join(folder, "issue.json"), "w") as f:
            json.dump(issue, f)
    return folder


def fixes_tab(app, select=None, show_all=False, viewer="ADMIN", notes=False, private=False, shots=None):
    """A window with ☰ → Ongoing Feedback open, read from a fake GitHub: returned with the page ready. private: there's
    a private repository for feedback (fixes.PRIVATE_FEEDBACK) too, that it's shown. shots: {path: PNG} for the fix's
    images, in place of the window's own."""
    fake = os.path.join(T.TMP, "fake-gh")
    with open(fake, "w") as f:
        f.write(f'#!/bin/sh\nexec "{sys.executable}" "{os.path.join(HERE, "fake_gh.py")}" "$@"\n')
    os.chmod(fake, 0o755)
    for path, png in (shots or {"12/1/1-before.png": window_png(app),
                                "12/1/1-after.png": window_png(app, ".composer-box { box-shadow: 0 0 0 2px @accent_color; }")}).items():
        kept = os.path.join(T.fixes.fixes_home(), "shots", path)
        os.makedirs(os.path.dirname(kept), exist_ok=True)
        with open(kept, "wb") as f:
            f.write(png)
    state = fixes_fixture.state(viewer, private)
    path = os.path.join(T.TMP, "fake-gh.json")
    with open(path, "w") as f:
        json.dump(state, f)
    os.environ.update(BAUDE_GH=fake, FAKE_GH_STATE=path, FAKE_GH_SIGNED_IN="1")
    T.feedback._gh_seen.update(at=None, repo=None)
    T.fixes._can_write.clear()
    T.fixes._private_seen.clear()
    if notes:
        png = window_png(app)
        saved_note("20261020-142000", "The sessions sidebar jumps when a chat finishes\n\nIt scrolls back to the top, and I "
                                      "lose my place.", png)
        saved_note("20261021-142000", "The input box is hard to find when the chat is empty", png,
                   {"url": "https://github.com/nassir90/Baude/issues/12", "number": 12, "repo": T.feedback.code_repo()})
    app.next_size = (W, H)
    win = app.window(opts())
    win.activate_action("win.fixes")
    page = win.tabs.get(("fixes",))
    T.wait_for(lambda: page.read_at, "the feedback read")
    if show_all:
        page.all_btn.set_active(True)
    if select:
        page.rows.select_row(next(page.rows.get_row_at_index(n) for n in range(len(page.listed()))
                                  if page.rows.get_row_at_index(n).number == select))
    T.pump(0.6)
    return win, page


@scene("96-feedback-ready", "☰ → Ongoing Feedback: a fix ready for review, its images before and after, Merge or Discard")
def _(app):
    return fixes_tab(app)[0]


@scene("96b-feedback-open", "Feedback nobody's started on: Fix here starts a fix on this machine")
def _(app):
    return fixes_tab(app, select=10)[0]


@scene("96c-feedback-working", "A round running on someone's machine, seen by everyone")
def _(app):
    return fixes_tab(app, select=11)[0]


@scene("96d-feedback-all", "All of it: merged and rejected too, a rejected one reopened from here")
def _(app):
    return fixes_tab(app, select=7, show_all=True)[0]


@scene("96e-feedback-merge", "Merging a fix asks first: main reaches everyone")
def _(app):
    win, page = fixes_tab(app)
    page.merge()
    T.pump(0.4)
    return win


@scene("96g-feedback-offline-note", "A note saved on this machine and never filed: its own row, with its captures")
def _(app):
    return fixes_tab(app, select=os.path.join(baude.feedback_dir(), "20261020-142000"), notes=True)[0]


@scene("96h-feedback-note-on-issue", "A note filed as an issue: shown under that issue, with its captures")
def _(app):
    return fixes_tab(app, select=12, notes=True)[0]


@scene("96i-feedback-private", "Feedback kept on a private repository, beside Baude's: each says where it is, its fix "
                                "a PR on Baude")
def _(app):
    return fixes_tab(app, select="BaudeInternal-3", private=True, notes=True)[0]


@scene("96f-feedback-read-only", "Without write access to the repository: read only")
def _(app):
    return fixes_tab(app, viewer="READ")[0]


@scene("96j-feedback-loading", "Reading it again: the refresh icon, in its full colour, turning (here, part way round)")
def _(app):
    win, page = fixes_tab(app)
    page.refresh_btn.set_loading(True)
    page.refresh_btn.turning.at = lambda _now: (0.125, T.imageviews.Turning.SPEED)  # (a picture holds still)
    page.refresh_btn.queue_draw()
    return win


def held_read(seconds=5):
    """The feedback's read kept back a while, for a picture of the page as it opens; the read itself put back after."""
    import threading
    hold, repo = threading.Event(), T.feedback.issues_repo
    T.feedback.issues_repo = lambda: (hold.wait(seconds), repo())[1]
    GLib.timeout_add(int(seconds * 1000) + 500, lambda: setattr(T.feedback, "issues_repo", repo) or False)


@scene("96k-feedback-first-open", "Opened for the first time, reading: the page's there, the list says it's loading, nothing on the right")
def _(app):
    win = app.window(opts())
    if os.path.exists(T.fixes.fixes_home()):
        shutil.rmtree(T.fixes.fixes_home(), ignore_errors=True)
    held_read()
    win.open_fixes()
    T.pump(0.3)
    return win


@scene("96l-feedback-opened-again", "Opened again: what was read last time, at once, as it's read again")
def _(app):
    win, page = fixes_tab(app)
    win.tabs.close(("fixes",))
    T.pump(0.2)
    held_read()
    win.open_fixes()
    T.pump(0.3)
    return win


TASK_AGENTS = '''import baudetask as task
task.say("deploying", "site")
task.agent("The deploy of site failed at its upload. Find out why.", title="Why the deploy failed")
task.agent("EXPIRED: renew the upload key.", title="Renew the upload key")
task.agent("LINGER: check the release links", wait=False, title="Check the release links")
'''


def task_agents(win, chat="Write the release notes for 2.4"):
    """A Bot's (Juniper's, else the chat's: Fern's) task Deploy site run, falling back to three one-shot agents
    (task.agent): one finished and one failed (what each said told the Bot), one still working; all nested under the
    Bot and kept with the run. (the Bot, the run's id, its chats)."""
    server = NET["lab"][0]
    bot = NET["ids"][chat]
    os.environ["FAKE_LINGER_S"] = "120"  # (the last agent's turn: going on as it's drawn)
    os.environ["FAKE_ANSWERS"] = json.dumps({  # (the first agent's answer, and Juniper's to what each says)
        "Find out why.": "The bucket's key expired yesterday. Renew it, then run the task again.",
        "The bucket's key expired": "I'll renew the bucket's key, then run Deploy site again.",
        "Failed to authenticate": "That agent's sign-in has run out: I'll do the renewal myself."})
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, script = baude.baudelib.tasks.clean({"name": "Deploy site", "runtime": "python", "script": TASK_AGENTS})
        st.put_script(task, script)
        st.tasks.append(task)
        st.save()
        rid = server.tasks.start(s, task, None, "manual", {})["id"]
    T.wait_for(lambda: st.runs[rid]["status"] == "done" and len(st.runs[rid].get("chats") or ()) == 3, "the run", 30)
    T.wait_for(lambda: sum(x["kind"] == "agent" for x in st.read_log(rid)) == 2, "what the agents said, logged", 20)
    def gone(*_):  # (for the next scene: the task, and the chats it started archived)
        with server.lock:
            for c in st.runs[rid].get("chats") or ():
                server.sessions[c].meta["archived"] = True
                server.save(server.sessions[c])
            server.changed()
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    return bot, rid, st.runs[rid]["chats"]


@scene("57a-task-started-chats", "A Bot's task run that started three one-shot agents: nested under the Bot in the "
                                 "sessions list, and listed on the run's page as Started, each with its state "
                                 "(two done, one working); what the done ones said is in the log, and told the Bot",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, rid, _chats = task_agents(win)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.sid == bot, "Juniper open")
    win.show_panel(True, "tasks")
    win.panel.tasks.open_run({"id": rid, "name": "Deploy site", "status": "done"})
    T.wait_for(lambda: win.panel.tasks.chats_drawn and len(win.panel.tasks.chats_drawn) == 3, "the run's chats")
    T.pump(3)
    return win


@scene("57a2-task-started-open", "That run's first Started row clicked: the chat it started opened",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, rid, chats = task_agents(win)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.sid == bot, "Juniper open")
    win.show_panel(True, "tasks")
    tasks = win.panel.tasks
    tasks.open_run({"id": rid, "name": "Deploy site", "status": "done"})
    T.wait_for(lambda: tasks.chats_drawn and len(tasks.chats_drawn) == 3, "the run's chats")
    tasks.open_chat(tasks.chats_drawn[0][0])
    T.wait_for(lambda: win.session_id == tasks.chats_drawn[0][0], "the chat it started, open")
    T.pump(2)
    return win


@scene("57b-task-agent-chat", "A chat a Bot's task run started, open: its first message from the task, its line a "
                              "link to that run on the Bot's Tasks page", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    _bot, _rid, chats = task_agents(win)
    T.wait_for(lambda: session_row(win, chats[0]) is not None, "the agent's row")
    win.sidebar.on_activate(win.sidebar.list, session_row(win, chats[0]))
    T.wait_for(lambda: win.session_id == chats[0], "the agent's chat open")
    T.pump(1.5)
    return win


@scene("57c-task-agent-link", "That chat's first line clicked: the Bot's chat opened on its Tasks page, at the run "
                              "that started it", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, rid, chats = task_agents(win)
    T.wait_for(lambda: session_row(win, chats[0]) is not None, "the agent's row")
    win.sidebar.on_activate(win.sidebar.list, session_row(win, chats[0]))
    T.wait_for(lambda: win.session_id == chats[0], "the agent's chat open")
    def links():
        return T.find(win, Gtk.Label, lambda x: x.has_css_class("sender-from") and x.get_mapped())
    T.wait_for(lambda: links(), "the line it's from", 20)
    links()[0].emit("activate-link", "sender")
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.run and win.panel.tasks.run["id"] == rid and
               win.panel.tasks.chats_drawn, "the run, open")
    T.pump(2)
    return win


@scene("57d-task-bot-told", "A Bot's chat (Fern's) told what two chats its task's run started said: each bubble only the "
                            "chat's own words, its from line the chat (a link), the task's run (a link) and how its "
                            "turn ended (finished, failed)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    if "told" not in NET:  # (seeded once, on Fern, whose chat no other scene runs a task in: each pass, each theme,
        NET["told"] = task_agents(win, "Plan the Q1 roadmap")  # shows its two reports once)
    bot, _rid, chats = NET["told"]
    server = NET["lab"][0]

    def told():
        with server.lock:
            got = server.senders(server.sessions[bot]) or {}
        return sum(v.get("kind") == "subagent" and v.get("session") in chats for v in got.values()) == 2
    T.wait_for(told, "the Bot told", 30)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot, "Fern open")
    T.wait_for(lambda: len(T.find(win, Gtk.Label, lambda x: x.has_css_class("sender-from") and
                                  " run · " in x.get_text())) >= 2, "the two told bubbles", 20)
    T.pump(2)
    return win


@scene("57e-task-run-back", "A run opened from a chat's from line, then Back: the run's own task, Deploy site, with "
                            "its runs", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, rid, chats = task_agents(win)
    T.wait_for(lambda: session_row(win, chats[0]) is not None, "the agent's row")
    win.sidebar.on_activate(win.sidebar.list, session_row(win, chats[0]))
    T.wait_for(lambda: win.session_id == chats[0], "the agent's chat open")

    def links():
        return T.find(win, Gtk.Label, lambda x: x.has_css_class("sender-from") and x.get_mapped())
    T.wait_for(lambda: links(), "the line it's from", 20)
    links()[0].emit("activate-link", "sender")
    tasks = win.panel.tasks
    T.wait_for(lambda: win.session_id == bot and tasks.run and tasks.run["id"] == rid and tasks.chats_drawn,
               "the run, open")
    tasks.run_box.back.emit("clicked")
    T.wait_for(lambda: tasks.stack.get_visible_child_name() == "task" and (tasks.task or {}).get("name") ==
               "Deploy site" and tasks.runs, "its task, back")
    T.pump(1.5)
    return win


TASK_ASKS = '''import sys
import baudetask as task
task.say("deploying", "site")
got = task.ask("Which bucket does site go to?", form=[{"name": "bucket", "type": "choice",
                                                       "choices": ["staging", "production"]}])
task.say("bucket", got["bucket"])
print("the upload was refused: the bucket's key expired", file=sys.stderr)
sys.exit(3)
'''


@scene("57f-task-asks-bot", "A Bot's chat (Juniper's) asked by its task's run (a form to fill, answered with its "
                            "answer_task tool: an Answered card), then handed the run's "
                            "failure: each message heads with what the task did and a table of its run (its task and "
                            "run ids, times, version, the command it runs, exit code), then the script's words",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    os.environ["FAKE_ANSWERS"] = "{}"
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, script = baude.baudelib.tasks.clean({"name": "Deploy site", "runtime": "python", "script": TASK_ASKS})
        st.put_script(task, script)
        st.tasks.append(task)
        st.save()
        rid = server.tasks.start(s, task, None, "manual", {})["id"]
    T.wait_for(lambda: st.runs[rid]["status"] == "failed" and
               sum(x["kind"] == "answer" for x in st.read_log(rid)) == 2, "the run asked, failed, handed over", 30)

    def gone(*_):
        with server.lock:
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot, "Juniper open")
    T.wait_for(lambda: len(T.find(win, Gtk.Label, lambda x: x.has_css_class("sender-from") and
                                  x.get_mapped())) >= 2, "the two asks", 20)
    T.pump(2)
    return win


TASK_REMINDED = '''import baudetask as task
got = task.ask("Proceed with the deploy? SKIP THE TOOL", form=[{"name": "verdict", "type": "choice",
                                                              "choices": ["proceed", "override", "fail"]}])
task.say("verdict", got["verdict"])
'''


@scene("57g-task-reminded", "A Bot's chat (Juniper's) asked by its task's run, its turn ending without the answer_task "
                            "tool: reminded once, in one sentence, then answered with the tool",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    os.environ["FAKE_ANSWERS"] = "{}"
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, script = baude.baudelib.tasks.clean({"name": "Deploy site", "runtime": "python", "script": TASK_REMINDED})
        st.put_script(task, script)
        st.tasks.append(task)
        st.save()
        rid = server.tasks.start(s, task, None, "manual", {})["id"]
    T.wait_for(lambda: st.runs[rid]["status"] in ("done", "failed"), "the run, reminded and answered", 30)

    def gone(*_):
        with server.lock:
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot, "Juniper open")
    T.wait_for(lambda: len(T.find(win, Gtk.Label, lambda x: x.has_css_class("sender-from") and
                                  x.get_mapped())) >= 2, "the ask and its reminder", 20)
    T.pump(2)
    return win


TASK_VARS = '''import baudetask as task
model = task.vars.translation_model
task.say("translating with", model.label, model.effort)
worker = task.vars["Worker Agent Model"]
if worker is None or worker.warning:  # (its own fallback: the translation model)
    task.say("worker model:", worker.warning if worker is not None else "not bound", "- using", model.label)
    worker = model
said = task.agent("Translate the release notes into French.", model=worker, title="Translate the notes")
task.say("done:", said["text"])
'''


def task_variables(win):
    """Juniper's task Translate notes, its variables: Translation Model bound to Sonnet 5.5 (low), Worker Agent Model
    to a model this host doesn't serve (warned of), Terminal Host to lab-mac, Browser Host not bound, Glossary to text;
    run once, its script reading them and passing a model variable to agent(). (the Bot, the task, the run's id)."""
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    os.environ["FAKE_ANSWERS"] = json.dumps({"Translate the release notes": "Traduit: notes de version 2.4."})
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, script = baude.baudelib.tasks.clean({
            "name": "Translate notes", "runtime": "python", "script": TASK_VARS, "variables": [
                {"name": "Translation Model", "type": "model"}, {"name": "Worker Agent Model", "type": "model"},
                {"name": "Terminal Host", "type": "terminal_host"}, {"name": "Browser Host", "type": "browser_host"},
                {"name": "Glossary", "type": "text"}],
            "bindings": {"Translation Model": {"value": "sonnet", "label": "Sonnet 5.5", "effort": "low"},
                         "Worker Agent Model": {"value": "ollama/gpt-oss:20b", "label": "GPT OSS", "effort": "low",
                                                "host": "mac-mini"},
                         "Terminal Host": {"value": "lab-mac", "label": "lab-mac"}, "Glossary": "docs/glossary.md"}})
        st.put_script(task, script)
        st.tasks.append(task)
        st.save()
        rid = server.tasks.start(s, task, None, "manual", {})["id"]
    T.wait_for(lambda: st.runs[rid]["status"] == "done", "the run", 30)

    def gone(*_):
        with server.lock:
            for c in st.runs[rid].get("chats") or ():
                server.sessions[c].meta["archived"] = True
                server.save(server.sessions[c])
            server.changed()
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    return bot, task, rid


def tasks_open(win, bot):
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.sid == bot, "Juniper open")
    win.show_panel(True, "tasks")
    tasks = win.panel.tasks
    T.wait_for(lambda: any(t.get("warnings") for t in tasks.tasks), "the task, its warning")
    return tasks


@scene("57f-task-variables-list", "A Bot's tasks, one with a variable bound to a model its host doesn't serve: a warning "
                                  "on its row, its tooltip the variable and why", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, _task, _rid = task_variables(win)
    tasks_open(win, bot)
    T.pump(1)
    return win


@scene("57g-task-variables", "A task's page, its Variables: each one's name and what it's bound to (a model and its "
                             "effort, a host, text), one not bound, one warned of (its model not served here)",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, task, _rid = task_variables(win)
    tasks = tasks_open(win, bot)
    tasks.open_task(task["id"])
    T.wait_for(lambda: tasks.runs and (tasks.task or {}).get("warnings"), "the task's page")
    T.pump(1)
    return win


@scene("57h-task-bind", "Bind Translation Model: what's typed over the host's models (as ⌘K lists them), the effort "
                        "beside it", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, task, _rid = task_variables(win)
    tasks = tasks_open(win, bot)
    tasks.open_task(task["id"])
    T.wait_for(lambda: tasks.runs, "the task's page")
    dlg = tasks.bind(tasks.task, tasks.task["variables"][0])
    T.wait_for(lambda: T.find(dlg, T.Adw.ActionRow, lambda r: hasattr(r, "choice")), "its choices")
    T.pump(1)
    return win


@scene("57i-task-variables-run", "The run of that task: the warning noted first in its log, then the script's own "
                                 "fallback to the translation model, and the agent it started with it",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot, _task, rid = task_variables(win)
    tasks = tasks_open(win, bot)
    tasks.open_run({"id": rid, "name": "Translate notes", "status": "done"})
    T.wait_for(lambda: tasks.log, "the run's log")
    T.pump(2)
    return win


def feedback_disk_full(app, repo):
    """Send with the disk full (BaudeInternal#537): the note kept in memory; filed straight from there (repo), or the
    dialog kept open with what's written in it."""
    import errno
    import feedback as fb
    win = app.window(opts())
    dlg = win.open_feedback()
    dlg.text.get_buffer().set_text("The send button does nothing after a long paste")
    dlg.repo = repo
    real = os.replace

    def full(*a, **k):
        raise OSError(errno.ENOSPC, "No space left on device")
    os.replace = full
    was = fb.file_unsaved
    fb.file_unsaved = lambda note, repo: __import__("time").sleep(20)  # (filing: still going as it's drawn)
    try:
        dlg.sync() if hasattr(dlg, "sync") else None
        dlg.save()
    finally:
        os.replace = real
        T.GLib.timeout_add(100, lambda: setattr(fb, "file_unsaved", was) or False)
    T.pump(0.6)
    return win


@scene("94c-feedback-disk-full-kept", "Send with the disk full and nowhere to file it: said so, the note kept open "
                                      "with what's written in it")
def _(app):
    return feedback_disk_full(app, None)


@scene("94d-feedback-disk-full-filing", "Send with the disk full: not saved here, filed straight to the issues repo "
                                        "from memory")
def _(app):
    return feedback_disk_full(app, "example/notes")


@scene("57e-agent-messages", "A message between agents, the same bubble at both ends: the sender's message_chat drawn "
                             "\"to Fern\" at the left with Fern's picture, and the message Fern got \"from Juniper\" at "
                             "the right with Juniper's; a long one cut, Show more under it (BaudeInternal#427)",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    jun, fern = NET["ids"]["Write the release notes for 2.4"], NET["ids"]["Plan the Q1 roadmap"]
    win.sidebar.on_activate(win.sidebar.list, session_row(win, jun))
    T.wait_for(lambda: win.session_id == jun, "Juniper open")
    text = ("Can you re-run the nightly build with profiling on and send me the slowest five steps? "
            "Use the same flags as last week. ") * 12
    win.render_assistant([{"type": "tool_use", "id": "m1", "name": "mcp__mesh__message_chat",
                           "input": {"session": fern, "text": "Can you check the roadmap's Q1 dates against the "
                                     "release calendar?", "wait": False}}])
    win.render_tool_results([{"type": "tool_result", "tool_use_id": "m1",
                              "content": json.dumps({"session": fern, "sent": True})}])
    bubble = win.sender_bubble({"kind": "bot", "name": "Juniper", "session": jun, "host": NET["lab"][1].info.get("id")},
                               text)
    win.transcript.append(bubble)
    T.pump(1.0)
    return win


AGENT_REPORT = (
    "Build issue for the release scripts, found on the staging mirror on 2026-03-02.\n\n"
    "Symptom: the uploader refused the nightly bundle with \"The earlier bundle was read back, but storing it for the "
    "new build failed\" (503 upload_failed). The proxy's log: the upload got 413 Request Entity Too Large.\n\n"
    "Cause: on the mirror, builds reach the store through the mirror's public host "
    "(STORE_URL=http://<mirror>.example.test:8100/v2/files). That route has no body size set, so the proxy's 1 MiB "
    "default applies. The bundle's PUT /v2/files/{id}/content was 1,150,488 bytes, so 413. The main site is not "
    "affected: it routes uploads through the gateway, which has no body limit.\n\n"
    "Fix: example/site#3449 (branch fern/upload-body-size) gives the route its own `maxBodySize: 50m`, "
    "`request-buffering: \"off\"`, and read/send timeouts of \"300\", as the files host has.\n\n"
    "Until #3449 is in a mirror's build, mirrors still have the 1 MiB cap. Hand fix on a running mirror (applied to "
    "the staging mirror already):\n"
    "proxyctl --context mirror-<name> -n site annotate route uploads --overwrite proxy.example.test/body-size=50m "
    "proxy.example.test/request-buffering=off proxy.example.test/read-timeout=300 "
    "proxy.example.test/send-timeout=300\n\n"
    "It is lost on the next upgrade of the mirror. Worth considering: the release scripts applying it on `up` for "
    "builds before #3449, or noting it in the mirror docs.")


@scene("57e2-agent-message-from-chat", "A long report from another chat (no Bot: no picture), its from line as wide as "
                                       "the bubble's room on one line (the chat zoomed till it nearly wraps): the "
                                       "bubble in the chat's column, its from line at its top while it's cut, Show "
                                       "more under it (BaudeInternal#571)", size=(640 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    fern, other = NET["ids"]["Plan the Q1 roadmap"], NET["ids"]["Write the release notes for 2.4"]
    win.sidebar.on_activate(win.sidebar.list, session_row(win, fern))
    T.wait_for(lambda: win.session_id == fern, "Fern open")
    lab = NET["lab"][1].info
    sender = {"kind": "chat", "name": 'Check the "Nightly" bundle upload', "session": other,
              "host": lab.get("id"), "host_name": lab.get("name") or "lab-mac"}
    win.h_said({"uuid": "5e0d2c1a-7b3f-4a8e-9c61-0d2f4b7a9e15", "sender": sender,
                "message": {"role": "user", "content": baude.baudelib.wire.said_by(sender, AGENT_REPORT)}})
    T.pump(1.0)
    turn = T.find(win, Gtk.Widget, lambda x: type(x).__name__ == "SenderTurn")[0]
    who = turn.bubble.who
    line = who.get_height()
    for step in range(1, 21):  # (zoomed a step at a time till the from line wraps, then back a step)
        win.zoom = round(1 + step * 0.05, 2)
        win.apply_zoom()
        T.pump(0.4)
        if who.get_height() > line * 1.5 * win.zoom:
            win.zoom = round(win.zoom - 0.05, 2)
            win.apply_zoom()
            T.pump(0.6)
            break
    ok, pt = turn.compute_point(win.transcript, T.widgets.Graphene.Point())
    win.stick_bottom = False
    win.scroller.get_vadjustment().set_value(max(0, pt.y - 20))
    T.pump(1.0)
    return win


@scene("55y-network-pick-cut-paste", "Two chats picked with Ctrl (lit), right-clicked: the menu for both (Archive, Move "
                                     "to Trash, Cut); one cut and pasted under Fern: its host puts it under her "
                                     "(BaudeInternal#525)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    server = NET["lab"][0]
    a, b = NET["ids"]["List the files in the build folder"], NET["ids"]["Speed up the tokenizer's hot loop"]
    fern = NET["ids"]["Plan the Q1 roadmap"]
    sb = win.sidebar
    sb.cut = [a]
    sb.paste_cut(sb.find_info(fern))
    T.wait_for(lambda: server.sessions[a].meta.get("spawned_by") == fern, "pasted under Fern", 20)
    T.pump(1.0)
    sb.chosen = [b, a]
    sb.mark_picked()
    T.pump(0.3)
    row = sidebar_row(win, "Speed up the tokenizer's hot loop")
    sb.show_menu(row, 40, 10)
    T.pump(0.8)
    win.keep = sb.menu
    return win


REPORT_SCRIPT = '''import sys, baudetask
baudetask.say("Benchmarked **main @ 8f3c2a1** against last night's run.")
for i in range(40):
    print(f"bench tokenize: iteration {i} 2.1{i % 10} s")
print("warning: parse is 1.8% slower", file=sys.stderr)
baudetask.say("| Bench | Last night | Tonight |\\n|---|---|---|\\n| tokenize | 3.02 s | **2.14 s** |\\n| parse | 1.10 s | 1.12 s |")
baudetask.say("**tokenize is 29% faster** (the flat merge array). Nothing slower than 5%.")
'''
FAILED_SCRIPT = '''import baudetask
baudetask.say("Built **2.5**")
for i in range(12):
    print(f"upload: {i + 1}/48 files")
print("HTTP 403 Forbidden: the deploy token expired")
raise SystemExit(1)
'''


def task_run_of(win, name, script):
    """A task of Juniper's run once by hand (script: its Python): (the Bot, its run's id), gone with the window."""
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, kept = baude.baudelib.tasks.clean({"name": name, "runtime": "python", "script": script})
        st.put_script(task, kept)
        st.tasks.append(task)
        st.save()
        rid = server.tasks.start(s, task, None, "manual", {})["id"]
    T.wait_for(lambda: st.runs[rid]["status"] not in ("running", "asking"), "the run", 30)

    def gone(*_):
        with server.lock:
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    return bot, rid, st.runs[rid]["status"]


def task_run_scene(app, name, script):
    win = network_window(app, None)
    lab_bots(win)
    bot, rid, status = task_run_of(win, name, script)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.sid == bot, "Juniper open")
    win.show_panel(True, "tasks")
    tasks = win.panel.tasks
    T.wait_for(lambda: any(t.get("name") == name for t in tasks.tasks), "the task")
    tasks.open_run({"id": rid, "name": name, "status": status})
    T.wait_for(lambda: tasks.log, "the run's log")
    T.pump(2)
    return win


@scene("57j-task-run-report", "A run whose script says what it found (baudetask.say: Markdown, a table), in order, as "
                              "a subagent's messages are; its raw output and errors folded under Output (#529)",
       size=(1200 + SIDEBAR, H))
def _(app):
    return task_run_scene(app, "Nightly benchmarks", REPORT_SCRIPT)


@scene("57k-task-run-failed", "A run that failed: what it said, then Output opened by itself on its raw output (#529)",
       size=(1200 + SIDEBAR, H))
def _(app):
    return task_run_scene(app, "Deploy site", FAILED_SCRIPT)


@scene("72c-panel-dragged-over-busy-chat", "The side panel dragged as far left as it goes over a chat with three commands "
                                           "running: the bar along the bottom gives way (what's running cut short), "
                                           "the chat as narrow as it can be (BaudeInternal#516)", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "bg1" in win.panel.proc_rows, "row")
    win.show_panel(True, "processes")
    win.tasks_label.set_label("⚙ 3 background processes running")
    win.tasks_btn.set_visible(True)
    for _ in range(4):
        T.pump(0.4)
        win.split.set_position(0)
    T.pump(0.5)
    return win


@scene("72e-panel-closed", "The side panel shut over a chat with a command running: the chat the whole width, the "
                            "status bar's ⚙ button a click from the panel", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "bg1" in win.panel.proc_rows, "row")
    T.pump(0.5)
    return win


@scene("72f-panel-narrow", "The side panel dragged as narrow as it goes: its page switcher scrolled sideways, the page "
                            "shown (Signal, the last) kept in view (PR #748)", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: "bg1" in win.panel.proc_rows, "row")
    win.show_panel(True, "refs")
    for _ in range(4):
        T.pump(0.4)
        win.split.set_position(win.split.get_width())
    T.pump(0.5)
    return win


@scene("72d-panel-browser-not-started", "A Bot's Browser page while its browser isn't running and has no pages to open "
                                        "again: not started for a blank page, said quietly, its address there to start "
                                        "it (BaudeInternal#484)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot, "Juniper open")
    win.show_panel(True, "browser")
    T.pump(4)
    return win


@scene("72f-panel-browser-tabs", "A Bot's Browser page with three tabs open: Emission's tab strip under its bar, no "
                                 "lines between the tabs or round them (BaudeInternal#532)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot, "Juniper open")
    win.show_panel(True, "browser")
    T.pump(1)
    win.panel.browser.set_state({"tabs": [
        {"tab": "1", "title": "Release notes 2.4 - Docs", "url": "https://docs.example.com/2.4", "selected": True},
        {"tab": "2", "title": "Pull requests", "url": "https://example.com/pulls"},
        {"tab": "3", "title": "Changelog", "url": "https://example.com/changelog", "loading": True}]})
    T.pump(1)
    return win


@scene("72g-emission-tabs", "Emission's window bars with three tabs: its tab strip with no lines between the tabs "
                            "(BaudeInternal#532)", size=(1000, 520))
def _(app):
    import emissiongtk
    from gi.repository import Adw, Gtk
    win = app.window(opts())
    chrome = emissiongtk.Chrome("Juniper")
    view = Adw.TabView()
    for title in ("Release notes 2.4 - Docs", "Pull requests", "Changelog"):
        view.append(Gtk.Box(css_classes=["view"])).set_title(title)
    view.set_vexpand(True)
    chrome.tab_bar.set_view(view)
    box = Adw.ToolbarView(content=view, css_classes=["baude-frame"])  # (as Emission's window frames them)
    box.add_top_bar(chrome.head)
    box.add_top_bar(chrome.strip)
    win.main_stack.add_named(box, "mock-532")
    win.main_stack.set_visible_child_name("mock-532")
    T.pump(1.5)
    return win


@scene("72e-browser-address-history", "Emission's address bar, something typed: what the browser's been to that has it, "
                                      "under it (its site that begins with it first, then the most and most lately "
                                      "visited), Up and Down to pick, Enter to go (BaudeInternal#533)", size=(1000, 520))
def _(app):
    import tempfile
    import time
    import emissiongtk
    import emissionhistory
    from gi.repository import Gtk
    win = app.window(opts())
    h = emissionhistory.History(tempfile.mkdtemp(), "p")
    now = time.time()
    for url, title, n, ago in (("https://github.com/nassir90/Baude/pulls", "Pull requests · nassir90/Baude", 6, 1),
                               ("https://github.com/", "GitHub", 12, 0),
                               ("https://docs.github.com/en/actions", "GitHub Actions documentation", 2, 10),
                               ("https://news.ycombinator.com/item?id=4242", "Show HN: a gitless wiki", 1, 40)):
        for _ in range(n):
            h.note(url, title, now - ago * 86400)
    chrome = emissiongtk.Chrome("Juniper")
    chrome.suggest = h.suggest
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    box.append(chrome.head)
    box.append(Gtk.Box(vexpand=True, css_classes=["view"]))
    win.main_stack.add_named(box, "mock-533")
    win.main_stack.set_visible_child_name("mock-533")
    T.pump(0.5)
    chrome.entry.grab_focus()
    chrome.entry.set_text("git")
    chrome.entry.set_position(-1)
    T.pump(0.8)
    return win


@scene("57f-agent-message-failed", "A message to another chat that couldn't be sent: the same bubble, \"to Fern on "
                                   "lab-mac · couldn't send\", and why under it, once (BaudeInternal#572)",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    jun, fern = NET["ids"]["Write the release notes for 2.4"], NET["ids"]["Plan the Q1 roadmap"]
    win.sidebar.on_activate(win.sidebar.list, session_row(win, jun))
    T.wait_for(lambda: win.session_id == jun, "Juniper open")
    win.render_assistant([{"type": "tool_use", "id": "m2", "name": "mcp__mesh__message_chat",
                           "input": {"session": fern, "text": "Can you check the roadmap's Q1 dates against the "
                                     "release calendar?"}}])
    win.render_tool_results([{"type": "tool_result", "tool_use_id": "m2", "is_error": True,
                              "content": "lost the connection to the host before it answered"}])
    T.pump(1.0)
    return win


SHARED_PAGES = {  # (the Shared notebook, as its mockups had it: BaudeInternal#448)
    "Home.md": "# Shared\n\nWhat every agent on every host is told of, and reads when it needs it.\n\n- **Mesh**: the hosts, what each is for, how to reach "
               "them\n- **Deploying**: the site and the APK, and the lock\n- **House style**: plain words, no em dashes\n",
    "Deploying.md": "# Deploying\n",
    "House style.md": "# House style\n",
    "Mesh.md": "# Mesh\n",
    "Skills.md": "# Skills\n",
    "Skills/mesh-ops.md": "---\ndescription: Reach the mesh's hosts\n---\n# mesh-ops\n",
    "Skills/release-notes.md": "---\ndescription: Write the release notes\n---\n# release-notes\n",
}


def shared_notebook(win):
    """lab-mac's Shared notebook written with the Shared pages, accepted as the person's own; gone again as the window
    goes."""
    import shutil
    from baudelib import docsreview, shared
    from baudelib.serverstate import bot_dir
    server = NET["lab"][0]
    owner = shared.NOTEBOOK_OWNER
    folder = bot_dir(server.state_dir, owner.meta)
    win.connect("unrealize", lambda *_: shutil.rmtree(folder, ignore_errors=True))
    for path, text in SHARED_PAGES.items():
        if path == "Home.md":
            server.bot_memory(owner, text, text)
        else:
            server.bot_docs(owner, {"action": "write", "path": path, "text": text})
    review = docsreview.Review(os.path.join(folder, "docs"))
    review.seen = {**review.seen, **review.current}
    review.save()


def win_sessions():
    import sessionlist
    return sessionlist.network().sessions()


@scene("55z-shared", "The Shared row under Meta opened: the Shared notebook in the main area, its pages beside the "
                     "page (BaudeInternal#448)")
def _(app):
    win = network_window(app, None)
    shared_notebook(win)
    win.show_shared()
    T.pump(2.0)
    return win


@scene("55z-shared-empty", "The Shared row opened with nothing written yet: this machine's notebook, its Home empty to "
                           "write in (BaudeInternal#448)")
def _(app):
    win = network_window(app, None)
    win.show_shared()
    T.pump(1.0)
    return win


@scene("72h-agent-tab", "A Bot's Browser page with three tabs, the Bot at its tools in the first: that tab glowing "
                        "inside its edge in the accent, no underline (BaudeInternal#483)", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    bot = NET["ids"]["Write the release notes for 2.4"]
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot, "Juniper open")
    win.show_panel(True, "browser")
    T.pump(1)
    win.panel.browser.set_state({"tabs": [
        {"tab": "1", "title": "Release notes 2.4 - Docs", "url": "https://docs.example.com/2.4", "acting": True},
        {"tab": "2", "title": "Pull requests", "url": "https://example.com/pulls", "selected": True},
        {"tab": "3", "title": "Changelog", "url": "https://example.com/changelog"}]})
    T.pump(1)
    return win


# ---- the main area in panes, and Meta shell (BaudeInternal#574)
def _tiles_chat(win):
    win.render_assistant([{"type": "text", "text": "The gallery lays pictures out in rows of three on the desktop and "
                                                   "in two columns on the phone, from the same Pictures model."}])


@scene("98-tiles-terminal", "The main area in panes: the chat, and a Multiplex terminal on the right, its bar over "
                            "it; the pane with the keys outlined", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "terminal"}], "sizes": [3, 2]})
    T.pump(1.5)
    return win


@scene("98b-tiles-browser", "The chat and this machine's Emission side by side", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "browser"}]})
    T.pump(1.5)
    return win


@scene("98c-tiles-column", "Rows and columns: the chat on the left, two terminals one over the other on the right",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id},
                                  {"column": [{"kind": "terminal"}, {"kind": "terminal"}]}]})
    T.pump(1.5)
    return win


@scene("98d-meta-shell", "Ctrl+/: Meta shell, one line under the main area, as wide as it, a request typed",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.shell.open()
    win.panel.meta.composer.get_buffer().set_text("put a terminal on the right")
    T.pump(0.8)
    return win


@scene("98e-meta-shell-working", "Meta shell asked: what was asked stays, greyed, the bar along its top running while "
                                 "Meta works", size=(1200 + SIDEBAR, H))
def _(app):
    import baudemeta
    win = app.window(opts())
    _tiles_chat(win)
    win.shell.open()
    baudemeta.meta_store()["messages"].append({"role": "user", "text": "put a terminal on the right",
                                               "t": time.time()})
    win.panel.meta.render()
    win.panel.meta._busy(True)
    T.pump(0.8)
    return win


@scene("98f-meta-shell-done", "Meta acted: Meta shell's gone, the terminal on the right", size=(1200 + SIDEBAR, H))
def _(app):
    import baudemeta
    win = app.window(opts())
    _tiles_chat(win)
    win.shell.open()
    meta = win.panel.meta
    baudemeta.meta_store()["messages"].append({"role": "user", "text": "put a terminal on the right",
                                               "t": time.time()})
    meta._busy(True)
    turn = {"actions": [], "items": []}
    meta.set_layout(turn, {"layout": {"row": [{"pane": win.tiles.chat.id}, {"kind": "terminal"}], "sizes": [3, 2]}})
    baudemeta.meta_store()["messages"].append({"role": "meta", "text": "Opened a terminal on the right.",
                                               "actions": list(turn["actions"]), "t": time.time()})
    meta.render()
    meta._busy(False)
    T.pump(1.2)
    return win


@scene("98g-meta-shell-form", "Meta brought up a form (add a host): it's over Meta shell's box, to fill, or to change "
                              "by asking again", size=(1200 + SIDEBAR, H))
def _(app):
    import baudemeta
    win = app.window(opts())
    _tiles_chat(win)
    win.shell.open()
    meta = win.panel.meta
    baudemeta.meta_store()["messages"].append({"role": "user", "text": "add my build box as a host",
                                               "t": time.time()})
    meta._busy(True)
    item = {"kind": "tool", "id": "t1", "name": "open_form", "input": {"form": "add_host"}, "state": "done",
            "shown": [], "actions": []}
    turn = {"items": [item], "shown": [], "actions": [], "at": item}
    meta.open_form(turn, {"form": "add_host"})
    meta.form_slot(turn["shown"][-1])
    baudemeta.meta_store()["messages"].append({"role": "meta", "text": "Here's the form.", "t": time.time(),
                                               "items": [item]})
    meta.render()
    meta._busy(False)
    T.pump(1.2)
    return win


@scene("98h-tiles-undo-redo", "Meta's layout undone (the chat alone again), then done again (the two terminals "
                              "opened again on the right)", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    meta = win.panel.meta
    turn = {"actions": [], "items": []}
    meta.set_layout(turn, {"layout": {"row": [{"pane": win.tiles.chat.id},
                                              {"column": [{"kind": "terminal"}, {"kind": "terminal"}]}]}})
    T.pump(0.5)
    a = next(x for x in meta.actions() if x["id"] == turn["actions"][-1])
    meta.apply_app("layout", a["undo"])
    T.pump(0.3)
    assert len(win.tiles.tiles()) == 1, win.tiles.layout()
    meta.apply_app("layout", a["redo"])
    T.pump(1.2)
    assert len(win.tiles.tiles()) == 3, win.tiles.layout()
    return win


@scene("98i-meta-shell-answer", "Meta only answered (no change, no form): its answer in a line over Meta shell's box",
       size=(1200 + SIDEBAR, H))
def _(app):
    import baudemeta
    win = app.window(opts())
    _tiles_chat(win)
    win.shell.open()
    meta = win.panel.meta
    baudemeta.meta_store()["messages"].append({"role": "user", "text": "which hosts can a pane be on?",
                                               "t": time.time()})
    meta._busy(True)
    meta._busy(False)  # (as Meta's done: before the reply's kept)
    baudemeta.meta_store()["messages"].append({"role": "meta", "text": "Just this machine (local): no other host "
                                               "is added yet.", "t": time.time()})
    meta.render()
    T.pump(1)
    assert win.shell.echo.get_visible(), "no answer shown"
    return win


@scene("98j-tiles-bad-layout", "A layout Meta got wrong (sizes that don't match): refused, the panes as they were",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "terminal"}]})
    T.pump(0.5)
    for bad in ({"row": [{"pane": win.tiles.chat.id}, {"kind": "terminal"}], "sizes": [1]},
                {"row": []}, {"column": [{"pane": win.tiles.chat.id}, {"nope": 1}]}):
        try:
            win.tiles.set_layout(bad)
        except ValueError:
            pass
        else:
            raise AssertionError(f"took {bad}")
        assert len(win.tiles.tiles()) == 2 and win.tiles.chat.get_root() is win, win.tiles.layout()
    T.pump(0.8)
    return win


@scene("98k-tiles-chat-browser-chat", "Two full chats with Emission between them (chat | browser | chat): each chat "
                                      "its own conversation, box and status line", size=(1500 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "browser"}, {"kind": "chat"}],
                          "sizes": [3, 3, 3]})
    T.pump(1.5)
    first, second = win.chats
    assert second.transcript is not first.transcript and second.input is not first.input
    win.tiles.focused(next(t for t in win.tiles.chats() if t.info["view"] is second))
    T.type_and_send(second, "SUBAGENT")  # (its own claude: the first chat's untouched)
    T.wait_for(lambda: "subagent counted" in T.labels_text(second.transcript) and not second.busy, "done", 15)
    assert "subagent counted" not in T.labels_text(first.transcript)
    assert second.proc is not first.proc
    T.pump(0.5)
    return win


@scene("98l-tiles-chat-focus", "The second chat's pane clicked: it's the chat with the keys (outlined), the window's "
                               "bar shows its title and model", size=(1500 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "chat"}]})
    T.pump(1.2)
    first, second = win.chats
    second.title_label.set_text("Lightbox keyboard")
    second.render_assistant([{"type": "text", "text": "Done. Want a test that opens and closes it from the keyboard?"}])
    tile = next(t for t in win.tiles.chats() if t.info["view"] is second)
    win.tiles.focused(tile)
    T.pump(0.8)
    assert win.chat is second and win.header_bar.get_title_widget() is second.title_label
    assert win.transcript is second.transcript  # (what's asked of the window: the chat with the keys)
    win.tiles.focused(next(t for t in win.tiles.chats() if t.info["view"] is first))
    assert win.chat is first
    win.tiles.focused(tile)
    T.pump(0.5)
    return win


@scene("98m-tiles-chat-closed", "The second chat's pane closed: the first chat has the window again, the last chat's "
                                "pane can't be closed", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "chat"}]})
    T.pump(1.0)
    second = win.chats[1]
    tile = next(t for t in win.tiles.chats() if t.info["view"] is second)
    win.tiles.focused(tile)
    assert win.tiles.close(tile)
    T.pump(0.5)
    assert win.chats == [win.chat] and len(win.tiles.tiles()) == 1
    assert not win.tiles.close(win.tiles.chat)
    return win


@scene("98n-tiles-restored", "The panes as a restart keeps them, put back: the second chat opened again in its pane",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "chat"}]})
    T.pump(1.0)
    first, second = win.chats
    win.tiles.focused(next(t for t in win.tiles.chats() if t.info["view"] is second))
    T.type_and_send(second, "SUBAGENT")
    T.wait_for(lambda: "subagent counted" in T.labels_text(second.transcript) and not second.busy, "done", 15)
    sid = second.session_id
    win.tiles.focused(next(t for t in win.tiles.chats() if t.info["view"] is first))
    saved = win.tiles.saved()
    win.tiles.close(next(t for t in win.tiles.chats() if t.info["view"] is second))
    T.pump(0.5)
    T.wait_for(lambda: win.sidebar.find_info(sid) is not None, "listed", 10)
    win.tiles.restore(saved)
    T.pump(0.5)
    again = next(v for v in win.chats if v is not first)  # (its conversation read back as a chat's is opened: the
    T.wait_for(lambda: again.session_id == sid, "opened", 10)  # fake host writes no transcript to read)
    assert win.chat is first
    assert len(win.tiles.tiles()) == 2
    T.pump(0.5)
    return win


@scene("98o-tiles-panel-follows", "A subagent run in the chat without the keys stays out of the side panel; that chat "
                                  "focused, the panel shows its subagents", size=(1500 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    _tiles_chat(win)
    win.tiles.set_layout({"row": [{"pane": win.tiles.chat.id}, {"kind": "chat"}]})
    T.pump(1.0)
    first, second = win.chats
    assert win.chat is first
    T.type_and_send(second, "SUBAGENT")
    T.wait_for(lambda: "subagent counted" in T.labels_text(second.transcript) and not second.busy, "done", 15)
    assert not win.panel.agent_rows, "the other chat's subagents in the side panel"
    win.tiles.focused(next(t for t in win.tiles.chats() if t.info["view"] is second))
    T.pump(0.3)
    assert win.panel.agent_rows, "the focused chat's subagents not shown"
    win.show_panel(True, "agents")
    T.pump(0.8)


TASK_PAGE = {"name": "Deploy site", "runtime": "python",
             "script": "import baudetask as task\ntask.say('deployed', task.inputs.get('target'))\n",
             "form": [{"name": "target", "label": "Target", "type": "choice", "choices": ["staging", "production"],
                       "default": "staging"},
                      {"name": "retries", "label": "Retries", "type": "number", "default": 2},
                      {"name": "notes", "label": "Release notes", "type": "text"},
                      {"name": "dry", "label": "Check only", "type": "bool"}],
             "triggers": [{"kind": "schedule", "every": 120}, {"kind": "schedule", "at": "09:00", "days": [0, 1, 2, 3, 4]}]}


def juniper_task(win, spec, run=True):
    """A task of Juniper's as spec gives it, run once by hand (run), gone with the window: (the Bot, the task, its
    run's id). The memtasks shots (tests/side_panel_scenes/memtasks.py) make the same through the wire."""
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, kept = baude.baudelib.tasks.clean(dict(spec))
        st.put_script(task, kept)
        st.tasks.append(task)
        st.save()
        rid = server.tasks.start(s, task, None, "manual", {})["id"] if run else None
    if rid:
        T.wait_for(lambda: st.runs[rid]["status"] not in ("running", "asking"), "the run", 30)

    def gone(*_):
        with server.lock:
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    return bot, task, rid


def tasks_page_of(win, bot):
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.sid == bot, "Juniper open")
    win.show_panel(True, "tasks")
    tasks = win.panel.tasks
    tasks.refresh()
    return tasks


@scene("57l-tasks-empty", "A Bot's Tasks page with no tasks yet: the empty pill as wide as the panel's others (P601)",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    tasks_page_of(win, NET["ids"]["Write the release notes for 2.4"])
    T.pump(1.5)
    return win


def task_page_scene(app, then=None):
    win = network_window(app, None)
    lab_bots(win)
    bot, task, _rid = juniper_task(win, TASK_PAGE)
    tasks = tasks_page_of(win, bot)
    T.wait_for(lambda: any(t["id"] == task["id"] for t in tasks.tasks), "the task")
    tasks.open_task(task["id"])
    T.wait_for(lambda: tasks.runs and tasks.task, "the task's page")
    if then is not None:
        then(tasks, tasks.task)
    T.pump(1.5)
    return win


@scene("57m-task-page", "A task's page: Notify on failure and on graceful exit, its two schedules, its four Inputs and "
                        "its run (P471, P500, P510, P514)", size=(1200 + SIDEBAR, H))
def _(app):
    return task_page_scene(app)


@scene("57n-task-run-form", "Run Deploy site: its inputs as setting rows (a choice, a number, text, a check box), "
                            "Cancel and Run (P488, P499)", size=(1200 + SIDEBAR, H))
def _(app):
    return task_page_scene(app, lambda tasks, t: tasks.run_form(t))


@scene("57o-task-change", "Change Task: its name only (P471)", size=(1200 + SIDEBAR, H))
def _(app):
    return task_page_scene(app, lambda tasks, t: tasks.change(t))


@scene("57p-task-add-trigger", "Add Trigger: a schedule every so many hours, and which payload key fills each input",
       size=(1200 + SIDEBAR, H))
def _(app):
    return task_page_scene(app, lambda tasks, t: tasks.add_trigger(t))


@scene("57q-task-inputs", "Change Inputs: each input's name, type, choices and default, Add input", size=(1200 + SIDEBAR, H))
def _(app):
    return task_page_scene(app, lambda tasks, t: tasks.edit_form(t))


@scene("57r-task-delete", "Delete Deploy site?: Cancel and Delete", size=(1200 + SIDEBAR, H))
def _(app):
    return task_page_scene(app, lambda tasks, t: tasks.delete(t))


@scene("57e-tasks-inline", "A Bot's Tasks list with its task and the scripts it ran once (inline_task): one going, one "
                           "done, one failed, each with when it ran, after the task", size=(1200 + SIDEBAR, H))
def _(app):
    win = network_window(app, None)
    lab_bots(win)
    server = NET["lab"][0]
    bot = NET["ids"]["Write the release notes for 2.4"]
    with server.lock:
        s = server.sessions[bot]
        st = server.tasks.store(s)
        task, script = baude.baudelib.tasks.clean({"name": "Deploy site", "runtime": "python",
                                                   "script": "import baudetask as task\ntask.say('deployed')\n"})
        st.put_script(task, script)
        st.tasks.append(task)
        st.save()
        rids = [server.tasks.op(s, {"op": "run_task", "session": bot, "script": body, "name": name, "timeout_s": 60})[1]
                ["run"]["id"] for name, body in (
                    (None, "raise SystemExit(3)\n"),
                    ("Check the sign-in page", "import baudetask as task\ntask.say('signed in')\n"),
                    ("Wait for the release build", "import time\ntime.sleep(50)\n"))]
    T.wait_for(lambda: [st.runs[r]["status"] for r in rids] == ["failed", "done", "running"], "the runs", 30)

    def gone(*_):
        with server.lock:
            for r in rids:
                server.tasks.stop(r, "")
            st.tasks = [t for t in st.tasks if t["id"] != task["id"]]
            st.forget(task["id"])
            st.save()
    win.connect("unrealize", gone)
    win.sidebar.on_activate(win.sidebar.list, session_row(win, bot))
    T.wait_for(lambda: win.session_id == bot and win.panel.tasks.sid == bot, "Fern open")
    win.show_panel(True, "tasks")
    win.panel.tasks.refresh()
    T.pump(2)
    return win
