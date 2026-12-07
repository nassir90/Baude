#!/usr/bin/env python3
"""Python-vs-Rust pairs: the same scenes drawn by the Python app and by a Rust frontend, against one sandboxed host.

Run headless (tests/rust_shots.sh, inside Xvfb):

    tests/rust_shots.sh --rust rust/target/debug/frontend-gpui [--rust rust/target/debug/frontend-gtk] --out DIR
        [--theme PKG.baudetheme ...] [-k NAME]

A host process (baude_headless.py serve) is started in the test sandbox (test_baude's: temp config, data and runtime
dirs, the fake claude, BAUDE_SSH=false; HOME is the caller's temp dir) and both apps reach it on its socket. Chats are
fixture transcripts written where claude keeps them, so each pair shows the same chat. Writes
<scene>-<theme>-<scheme>-python.png and -gpui.png / -gtk.png (by the binary's name), and pairs.html.

The views' scenes (VIEW_SCENES: Kubernetes, Docker, Databases, the health light, the host menu) are scenes_chat.py's
38c/38e/38f ones: the host reads tests/fake_kubectl.py and tests/fake_docker.py, and the Rust frontends are told what to
show by BAUDE_SHOT_* (client_core::shots), each driving the view as the Python scene does.
"""
import argparse
import html
import json
import os
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_baude as T  # noqa: E402  (the sandbox: fake claude, temp config dirs)
from test_baude import Adw, baude  # noqa: E402
from baudelib import wire  # noqa: E402
from PIL import ImageGrab  # noqa: E402
import screenshots as S  # noqa: E402
from scenelib import SIDEBAR, sidebar_sessions  # noqa: E402

SIZE = (1000 + SIDEBAR, 760)
PROJ = os.path.join(T.TMP, "baude-app")


def record(kind, sid, cwd, message, **extra):
    return {"type": kind, "uuid": f"{sid[:8]}-{abs(hash(json.dumps(message))) % 10**12:012d}", "sessionId": sid,
            "cwd": cwd, "isSidechain": False, "timestamp": "2026-12-06T10:00:00.000Z", "message": message, **extra}


def write_chat(sid, title, records):
    folder = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", "".join(
        c if c.isalnum() else "-" for c in PROJ))
    os.makedirs(folder, exist_ok=True)
    path = os.path.join(folder, f"{sid}.jsonl")
    with open(path, "w") as f:
        for rec in records + [{"type": "custom-title", "customTitle": title, "sessionId": sid}]:
            f.write(json.dumps(rec) + "\n")
    old = time.time() - 120
    os.utime(path, (old, old))


TURN = "aaaaaaaa-0000-4000-8000-000000000001"
LONG = "aaaaaaaa-0000-4000-8000-000000000002"


def fixtures():
    os.makedirs(PROJ, exist_ok=True)
    sidebar_sessions(PROJ)
    u = lambda text: record("user", TURN, PROJ, {"role": "user", "content": text})  # noqa: E731
    a = lambda *content: record("assistant", TURN, PROJ, {"role": "assistant", "model": "fake",  # noqa: E731
                                                            "content": list(content)})
    write_chat(TURN, "List the files", [
        u("list the files"),
        a({"type": "thinking", "thinking": "The user wants a file listing.", "signature": ""},
          {"type": "text", "text": "## Plan\nI'll **list** the files with `ls`:\n```bash\nls -la\n```\n"},
          {"type": "tool_use", "id": "tool1", "name": "Bash", "input": {"command": "ls -la"}}),
        record("user", TURN, PROJ, {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "tool1", "is_error": False, "content": "total 8\nbaude.py"}]}),
        a({"type": "text", "text": "Done, one file."}),
    ])
    text = "\n\n".join(f"**Step {i}.** Checked the {w} module and its tests; nothing changed there, so it's left as it "
                       f"was and the next one's looked at." for i, w in enumerate(
                           ["parser", "lexer", "router", "store", "cache", "auth", "billing", "search", "ui", "api",
                            "cli", "jobs", "mail", "export", "import", "sync", "audit", "metrics", "queue", "admin"], 1))
    recs = [record("user", LONG, PROJ, {"role": "user", "content": "Go through every module and check it"})]
    for part in "ABC":
        recs.append(record("assistant", LONG, PROJ, {"role": "assistant", "model": "fake", "content": [
            {"type": "text", "text": text.replace("**Step ", f"**Part {part}, step ")}]}))
    write_chat(LONG, "Check every module", recs)


HOSTED = {}  # (the host's own chats, host_chats': "bot" (Juniper's), "archived")


def host_chats():
    """The sidebar's host chats: one made a Bot (Juniper), as Promote makes it, and one archived (opened, the
    archived-open scene: listed where it was, greyed)."""
    ch, _ = wire.connect_local(wire.socket_path())
    req = [0]

    def ask(msg):
        req[0] += 1
        ch.sock.settimeout(30)
        ch.send({**msg, "req": req[0]})
        while (r := ch.reply()) is not None:
            if r.get("req") == req[0]:
                return r
        raise AssertionError(f"no answer to {msg['op']}")
    for key, title in (("bot", "Write the release notes"), ("archived", "Old release notes")):
        HOSTED[key] = ask({"op": "start", "prompt": title, "cwd": PROJ, "title": title})["session"]["id"]
    assert ask({"op": "bot", "session": HOSTED["bot"], "bot": {"name": "Juniper"}})["op"] == "bot_set"
    ask({"op": "archive", "session": HOSTED["archived"]})


def py_groups(win):
    win.sidebar.groups_menu.popup()


def py_move_out(win):
    """38e's Kubernetes view moved out to its own window (its ⧉), that window the scene's."""
    kv = kube_pods(win)
    kv.out.out()
    kv.out.window.set_default_size(*VIEW_SIZE)
    T.wait_for(lambda: kv.out.window.get_mapped(), "its window")
    return kv.out.window


# scene: (name, chat to open or None for a new one, side panel shown, settings.json set for it, BAUDE_SHOT_*, the
# Python window's steps). The sidebar's: Juniper among the chats, listed first with no heading (folder grouping),
# the open archived chat greyed where it was, the Groups menu's Group by and New Group…, grouped by when last used.
SCENES = [("chat", TURN, True, None, None, None), ("empty", None, False, None, None, None),
          ("long", LONG, False, None, None, None),
          ("archived-open", "archived", False, None, None, None),
          ("sidebar-groups", None, False, None, {"POPUP": "groups"}, py_groups),
          ("sidebar-updated", None, False, {"sidebar_group": "updated"}, None, None)]
VIEW_SIZE = (1200 + SIDEBAR, 760)
SCHEMA = os.path.join(T.TMP, "shot-schema.json")


def fake_tools():
    """The host's kubectl, helm and docker: tests/fake_kubectl.py's clusters, tests/fake_docker.py's colima (set before
    the host starts: it's the one that runs them)."""
    import kube_fixture as kf
    os.environ.update(KUBECONFIG=kf.make_kubeconfig(os.path.join(T.TMP, "shot-kubeconfig")),
                      BAUDE_KUBECTL=os.path.join(T.HERE, "fake_kubectl.py"),
                      BAUDE_HELM=os.path.join(T.HERE, "fake_kubectl.py"),
                      BAUDE_DOCKER=os.path.join(T.HERE, "fake_docker.py"))
    for k in ("FAKE_KUBECTL_PG", "FAKE_KUBECTL_FOLLOW", "FAKE_KUBECTL_STATE", "FAKE_DOCKER_FOLLOW",
              "FAKE_DOCKER_STATE"):
        os.environ.pop(k, None)
    import scenes_chat
    schema = scenes_chat.schema_sample()  # (as the host sends it: hostdb's schema answer)
    wire_schema = {
        "tables": [{"schema": t["schema"], "name": t["name"], "kind": t["kind"], "rows": int(t["rows"] or 0),
                    "columns": [{k: c[k] for k in ("name", "type", "null", "pk", "fk")} for c in t["columns"]]}
                   for _key, t in sorted(schema["tables"].items())],
        "links": [{"from_schema": a[0], "from_table": a[1], "from_column": ac, "to_schema": b[0], "to_table": b[1],
                   "to_column": bc} for a, ac, b, bc in schema["links"]]}
    servers = [{"container": "builds-postgres-1", "user": "postgres", "version": "18"}]
    with open(SCHEMA, "w") as f:
        json.dump({"servers": servers, "databases": {"builds-postgres-1": ["builds"]}, "schema": wire_schema}, f)


def kube_pods(win):
    """38e-kubernetes's: the pods, by CPU, most first."""
    from gi.repository import Gtk
    import kubedata
    baude.save_settings(kube_context=None, kube_log_wrap=None)
    kv = win.kube
    kv.open(page=kubedata.KUBE_PODS)
    T.wait_for(lambda: kv.store is not None and kv.store.get_n_items() == 7 and not kv.loading, "the pods")
    kv.table.sort_by_column(next(c for c in kv.columns if c.get_title() == "CPU"), Gtk.SortType.DESCENDING)
    return kv


def py_kube_namespaces(win):
    kv = kube_pods(win)
    kv.show_namespaces(["shop", "jobs"])
    T.pump(0.3)
    kv.ns_btn.popup()


def py_kube_delete(win):
    kv = kube_pods(win)
    T.pump(0.3)
    obj = kv.table.get_model().get_item(0).obj
    kv.ask_delete(f"{obj['namespace']}/{obj['name']}", False)


def py_kube_home(win):
    import kubedata
    baude.save_settings(kube_context=None, kube_log_wrap=None)
    kv = win.kube
    kv.open(context="k3d-dev", page=kubedata.KUBE_HOME)
    T.wait_for(lambda: kv.table_stack.get_visible_child_name() == "home" and not kv.loading, "Home")


def py_docker(win):
    """38f-docker's: running containers, the first inspected beside the table."""
    baude.save_settings(docker_context=None, docker_inspect=None, kube_log_wrap=None)
    dv = win.docker
    dv.open()
    T.wait_for(lambda: dv.store is not None and dv.store.get_n_items() and not dv.loading, "the containers")
    row = dv.side.get_first_child()
    while row is not None and getattr(row, "page", {}).get("key") != "containers":
        row = row.get_next_sibling()
    dv.side.select_row(row)
    T.wait_for(lambda: dv.table_page is dv.page and not dv.loading, "the page")
    dv.selection.set_selected(0)
    T.wait_for(lambda: "Config" in dv.details.buffer.get_property("text"), "its inspect")


def py_schema(win):
    """38c-schema-diagram's: the sample's diagram, jobs selected."""
    from gi.repository import Gtk
    import scenes_chat
    with open(SCHEMA) as f:
        sample = json.load(f)
    sv = win.schema
    sv.set_visible(True)
    sv.schema, sv.database, sv.focus_column = scenes_chat.schema_sample(), "builds", None
    sv.servers, sv.dbs = sample["servers"], sample["databases"]
    sv.syncing = True  # (drawn from the sample, not read from a server)
    sv.server_dd.set_model(Gtk.StringList.new(["builds-postgres-1 (Postgres 18)"]))
    sv.db_dd.set_model(Gtk.StringList.new(["builds"]))
    sv.syncing = False
    sv.show_namespace("public")
    T.wait_for(lambda: sv.canvas.get_width() > 0 and sv.canvas.cards, "laid out")
    T.pump(0.3)
    sv.canvas.fit()
    sv.canvas.select(next(i for i, c in enumerate(sv.canvas.cards) if c["table"]["name"] == "jobs"))


def py_health(win):
    win.health_light.popup()
    win.keep = win.health_light.get_popover()


def py_host_menu(win):
    ok, rect = win.sidebar.host_dd.compute_bounds(win.sidebar.host_dd)
    win.sidebar.host_menu(rect.get_width() / 2, rect.get_height() / 2)


# view scene: (name, size, the Python window's steps, the Rust frontends' BAUDE_SHOT_*)
VIEW_SCENES = [
    ("kube-pods", VIEW_SIZE, py_kube_namespaces,
     {"VIEW": "kube", "PAGE": "pods", "SORT": "-CPU", "NAMESPACES": "shop,jobs", "POPUP": "namespaces"}),
    ("kube-delete", VIEW_SIZE, py_kube_delete, {"VIEW": "kube", "PAGE": "pods", "SORT": "-CPU", "POPUP": "delete"}),
    ("kube-home", VIEW_SIZE, py_kube_home, {"VIEW": "kube", "PAGE": "home"}),
    ("docker", VIEW_SIZE, py_docker, {"VIEW": "docker", "PAGE": "containers", "SELECT": "0"}),
    ("databases", VIEW_SIZE, py_schema, {"VIEW": "dbschema", "SCHEMA": SCHEMA, "TABLE": "jobs"}),
    ("health", SIZE, py_health, {"POPUP": "health"}),
    ("host-menu", SIZE, py_host_menu, {"POPUP": "hostmenu"}),
    ("kube-moved-out", VIEW_SIZE, py_move_out, {"VIEW": "kube", "PAGE": "pods", "SORT": "-CPU", "POPUP": "out"}),
]


def python_shot(app, chat, panel, scheme, theme, path, size=SIZE, then=None):
    import themelook
    from baudelib import themes

    def build(app):
        if theme:
            themelook.pick(themes.install_package(theme))
        o = argparse.Namespace(cwd=PROJ, model=None, resume=chat)
        if chat is None:
            win = app.window(o)
            win.set_default_size(*size)
        else:  # (a chat listed, viewed: its claude isn't started till it's written in)
            win = baude.BaudeWindow(app.app, o)
            win.set_default_size(*size)
            win.present()
            T.wait_for(lambda: win.session_id == chat, "the chat")
        if theme:
            win.connect("unrealize", lambda *_: themelook.pick(None))
        T.wait_for(lambda: win.sidebar.list.get_row_at_index(3) is not None, "rows")
        if panel:
            win.show_panel(True)
        if then:
            win = then(win) or win
        T.pump(1.5 if theme else 0.8)
        return win
    return S.shoot(app, build, size, path, scheme)


def nudge():
    """An event for the Rust window: gpui reads X events when its socket is readable, and those x11rb already read
    while the window was made (MapNotify, Expose) wait until another comes; on an idle Xvfb none does, so it never
    draws. Xvfb's own pointer is moved in and out (this display's, not anyone's mouse)."""
    points = ((SIZE[0] // 2, 8), (VIEW_SIZE[0] + 200, VIEW_SIZE[1] + 100))
    if shutil.which("xdotool"):
        for x, y in points:
            subprocess.run(["xdotool", "mousemove", str(x), str(y)], check=False)
        return
    from Xlib import display  # (python-xlib, where there's no xdotool: the core protocol's pointer warp)
    d = display.Display(os.environ["DISPLAY"])
    try:
        for x, y in points:
            d.screen().root.warp_pointer(x, y)
            d.sync()
    finally:
        d.close()


def rust_shot(binary, chat, panel, scheme, theme, path, size=SIZE, shot=None):
    gtk = "gtk" in os.path.basename(binary)
    dark = scheme == Adw.ColorScheme.FORCE_DARK
    args = [binary, "--size", f"{size[0]}x{size[1]}", "--cwd", PROJ]
    if dark or not gtk:  # (the GTK one's light unless told)
        args.append("--dark" if dark else "--light")
    if chat:
        args += ["--session" if gtk else "--chat", chat]
    if panel:
        args.append("--panel")
    if theme:
        args += ["--theme", theme]
    ready = path + ".ready"
    env = dict(os.environ, BAUDE_READY_FILE=ready, **{f"BAUDE_SHOT_{k}": v for k, v in (shot or {}).items()})
    proc = subprocess.Popen(args, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try:
        deadline, nudged = time.time() + 60, 0.0
        while not os.path.exists(ready):
            if time.time() - nudged > 0.5:  # (see nudge)
                nudge()
                nudged = time.time()
            if proc.poll() is not None or time.time() > deadline:
                code = proc.poll()
                proc.kill()
                out = proc.stdout.read().decode(errors="replace")
                return f"no frame (exit {code}): {out[-2000:]}"
            time.sleep(0.1)
        time.sleep(float(os.environ.get("SHOT_SETTLE", "1.5")))  # (transcripts and images in)
        ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0, 0, *size)).save(path)
        return None
    finally:
        proc.kill()  # (only the one started here)
        proc.wait()
        if os.path.exists(ready):
            os.remove(ready)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rust", action="append", default=[],
                    help="a Rust frontend's binary, frontend-gpui or frontend-gtk (none: the Python pictures only)")
    ap.add_argument("--theme", action="append", default=[], help="a .baudetheme package, as well as the default look")
    ap.add_argument("-k", default="")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)

    fake_tools()
    log = open(os.path.join(T.TMP, "host.log"), "wb")
    host = subprocess.Popen([sys.executable, os.path.join(os.path.dirname(T.HERE), "baude_headless.py"), "serve"],
                            stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
    rusts = [(os.path.basename(r).replace("frontend-", ""), os.path.abspath(r)) for r in args.rust]
    try:
        assert wire.wait_for_socket(wire.socket_path(), 30), "the sandboxed host didn't start"
        fixtures()
        host_chats()
        app = T.App()
        rows, failed = [], 0
        scenes = [(name, HOSTED.get(chat, chat), panel, SIZE, then, shot, settings)
                  for name, chat, panel, settings, shot, then in SCENES] + \
                 [(name, None, False, size, then, shot, None) for name, size, then, shot in VIEW_SCENES]
        for theme in [None, *map(os.path.abspath, args.theme)]:
            label = os.path.basename(theme).split("-")[0].lower() if theme else "default"
            for name, chat, panel, size, then, shot, settings in scenes:
                for scheme_name, scheme in (("light", Adw.ColorScheme.FORCE_LIGHT),
                                            ("dark", Adw.ColorScheme.FORCE_DARK)):
                    stem = f"{name}-{label}-{scheme_name}"
                    if args.k not in stem:
                        continue
                    if settings:  # (settings.json, which both apps read: as it was after)
                        baude.save_settings(**settings)
                    try:
                        why = python_shot(app, chat, panel, scheme, theme, os.path.join(out, stem + "-python.png"),
                                          size, then)
                    except Exception as e:  # (one scene's failing isn't the others')
                        why = repr(e)
                    if why:
                        failed += 1
                        print(f"FAIL  python {stem}: {why}")
                    for kind, binary in rusts:
                        why = rust_shot(binary, chat, panel, scheme, theme, os.path.join(out, f"{stem}-{kind}.png"),
                                        size, shot)
                        if why:
                            failed += 1
                            print(f"FAIL  {kind} {stem}: {why}")
                            if os.environ.get("SHOTS_HOST_LOG"):
                                log.flush()
                                print(open(os.path.join(T.TMP, "host.log"), errors="replace").read()[-4000:])
                    if settings:
                        baude.save_settings(**dict.fromkeys(settings))
                    rows.append(stem)
                    print(f"done  {stem}", flush=True)
        with open(os.path.join(out, "pairs.html"), "w") as f:
            width = 99 // (1 + len(rusts))
            f.write(f"<!doctype html><meta charset=utf-8><style>img{{width:{width}%}}</style>" + "".join(
                f"<h3>{html.escape(s)}</h3><img src='{s}-python.png'>" + "".join(
                    f"<img src='{s}-{kind}.png'>" for kind, _ in rusts) for s in rows))
        print(f"{len(rows)} pairs, {failed} failures -> {out}")
        return 1 if failed else 0
    finally:
        import signal
        try:  # (only the host started here, and what it started: its own process group)
            os.killpg(host.pid, signal.SIGTERM)
            host.wait(10)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            os.killpg(host.pid, signal.SIGKILL)


if __name__ == "__main__":
    sys.exit(main())
