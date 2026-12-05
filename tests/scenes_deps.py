"""scenes_deps — tests/screenshots.py's scenes of a dependency that isn't there (schema/deps): what Kubernetes, Database
Schemas and ☰ → Terminal show in its place, and Settings → Dependencies. Each is made missing with BAUDE_HIDE_DEPS
(baudelib.deps' fault injection), whatever this machine has, and the program it names pointed nowhere besides.
"""
import os

import test_baude as T  # noqa: E402  (sets up the throwaway env: fake claude, temp config dirs)

from scenelib import H, SIDEBAR, opts, scene


def hide(app, names, waits=True, **env):
    """A window, names (schema/deps keys) missing while it's open (from before it's made: its new chat's start too):
    BAUDE_HIDE_DEPS, and env (a program's path, nowhere). waits: for its chat's claude, as the tests' windows do."""
    saved = {k: os.environ.get(k) for k in ("BAUDE_HIDE_DEPS", *env)}
    os.environ.update(BAUDE_HIDE_DEPS=",".join(names), **env)
    if waits:
        win = app.window(opts())
    else:
        win = T.baude.BaudeWindow(app.app, opts())
        if getattr(app, "next_size", None):
            win.set_default_size(*app.next_size)
        win.present()
        T.pump(1.5)

    def put_back(*_):
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
    win.connect("destroy", put_back)
    return win


@scene("39a-missing-kubectl", "Kubernetes (☰ → Kubernetes) on a host without kubectl: what's missing, the command "
                              "that installs it there with Copy, and Try Again", size=(1200 + SIDEBAR, H))
def _(app):
    import kube_fixture as kf
    win = hide(app, ["kubectl"], BAUDE_KUBECTL=os.path.join(T.TMP, "no-kubectl"),
               KUBECONFIG=kf.make_kubeconfig(os.path.join(T.TMP, "shot-kubeconfig")))
    win.kube.open()
    T.pump(2.0)
    return win


@scene("39b-missing-docker", "Databases (☰ → Databases) on a host without Docker and no server found: "
                             "what's missing, the command that installs it there with Copy, and Try Again",
       size=(1200 + SIDEBAR, H))
def _(app):
    win = hide(app, ["docker"], BAUDE_KUBECTL=os.path.join(T.TMP, "no-kubectl"),
               KUBECONFIG=os.path.join(T.TMP, "no-kubeconfig"))
    import lookupkube
    lookupkube.PG_LISTS.clear()
    win.schema.open()
    T.pump(3.0)
    return win


@scene("39c-missing-vte", "☰ → Terminal without VTE (the app's own library): what's missing, the command that "
                          "installs it with Copy, and Restart", size=(1200 + SIDEBAR, H))
def _(app):
    import multiplexterm
    win = hide(app, ["vte"])
    vte, multiplexterm.Vte = multiplexterm.Vte, None
    win.connect("destroy", lambda *_: setattr(multiplexterm, "Vte", vte))
    win.terminal.open()
    T.pump(1.0)
    return win


@scene("39d-dependencies", "Settings → Dependencies: the host picked beside New session (this machine's here), then "
                           "what its features and its machine's apps need under what needs each (Providers, Git and "
                           "GitHub, Kubernetes, …): Installed, Running with Ollama's models, or the command that "
                           "installs or readies it with Copy (gh signed out), else its status only (a kubeconfig with no "
                           "context)", size=(1200 + SIDEBAR, H))
def _(app):
    return dependencies(app)[0]


@scene("39i-antigravity-subscriptions", "Settings → Subscriptions with Antigravity's CLI default and a named account, "
                                          "the account's quotas as bars and its reported cost, no latest context",
       size=(1200 + SIDEBAR, H))
def _(app):
    return antigravity_subscriptions(app)[0]


def antigravity_subscriptions(app):
    from baudelib import accounts
    from gi.repository import Gtk
    from widgets import walk
    import subscriptionpage
    home = os.path.join(T.TMP, "antigravity-shot-account")
    os.makedirs(home, exist_ok=True)
    profile = next((a["id"] for a in accounts.listing() if a["provider"] == "antigravity" and
                    a["name"] == "Work Google account"), None) or \
        accounts.add("antigravity", "Work Google account", home)
    accounts.note_antigravity_usage(profile, "antigravity-shot-session", 43820, 200000, 0.0142, "USD")
    fake_agy = os.path.join(T.TMP, "fake-agy-signed-in")
    with open(fake_agy, "w", encoding="utf-8") as f:
        f.write('#!/usr/bin/env python3\nimport json, sys\nfor line in sys.stdin:\n'
                '    m = json.loads(line); method, rid = m.get("method"), m.get("id")\n'
                '    if method == "initialize":\n'
                '        print(json.dumps({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":1,"agentCapabilities":{}}}), flush=True)\n'
                '    elif method == "session/new":\n'
                '        print(json.dumps({"jsonrpc":"2.0","id":rid,"result":{"sessionId":"ag-1","configOptions":'
                '[{"id":"model","type":"select","options":[{"value":"gemini-3","name":"Gemini 3"}]}]}}), flush=True)\n')
    os.chmod(fake_agy, 0o700)
    win = hide(app, [], BAUDE_ANTIGRAVITY=fake_agy)
    dialog = win.open_settings()
    outer = next(p for p in T.find(dialog, subscriptionpage.Page))
    dialog.set_visible_page(outer)
    page = outer.sections[0]  # (this machine's: the one shown, by default)
    T.wait_for(lambda: page.accounts and page.shown is not None and not page.ag_pending, "Antigravity accounts", 20)
    T.pump(0.5)
    scroller = next(w for w in walk(outer) if isinstance(w, Gtk.ScrolledWindow))
    scroller.get_vadjustment().set_value(scroller.get_vadjustment().get_upper())
    T.pump(0.5)
    return win, page


@scene("39j-antigravity-add-account", "Add Antigravity account, with an isolated login or an existing Gemini folder",
       size=(1200 + SIDEBAR, H))
def _(app):
    import subscriptionpage
    win, page = antigravity_subscriptions(app)
    subscriptionpage.add_antigravity(page)
    T.pump(0.5)
    return win


@scene("39g-dependencies-end", "Settings → Dependencies scrolled to its end: Kubernetes, Databases, Multiplex, "
                               "Emission and Signal", size=(1200 + SIDEBAR, H))
def _(app):
    win, page = dependencies(app)
    from widgets import walk
    from gi.repository import Gtk
    scroller = next(w for w in walk(page) if isinstance(w, Gtk.ScrolledWindow))
    adj = scroller.get_vadjustment()
    adj.set_value(adj.get_upper())
    T.pump(0.5)
    return win


@scene("39h-docker-off-path", "Settings → Dependencies scrolled to Databases on a host whose PATH is only /usr/bin:/bin "
                              "and whose Docker is in ~/.docker/bin: Docker Installed", size=(1200 + SIDEBAR, H))
def _(app):
    from widgets import walk
    from gi.repository import Gtk
    home = os.path.expanduser("~")
    exe = os.path.join(home, ".docker", "bin", "docker")
    os.makedirs(os.path.dirname(exe), exist_ok=True)
    with open(exe, "w") as f:
        f.write(f'#!/bin/sh\nexec {T.sys.executable} {os.path.join(T.HERE, "fake_docker.py")} "$@"\n')
    os.chmod(exe, 0o755)
    path = os.environ.get("PATH", "")
    os.environ["PATH"] = "/usr/bin:/bin:/usr/sbin"  # (screencapture)
    win, page = dependencies(app, ["codex"])
    win.connect("destroy", lambda *_: os.environ.update(PATH=path))
    T.wait_for(lambda: page.groups, "the host's dependencies", 20)
    scroller = next(w for w in walk(page) if isinstance(w, Gtk.ScrolledWindow))
    adj = scroller.get_vadjustment()
    adj.set_value(adj.get_upper() * 0.55)
    T.pump(0.5)
    return win


def dependencies(app, hidden=("docker", "codex"), **extra):
    """39d's: Settings → Dependencies open, the host answered: (the window, the page)."""
    import json
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class Ollama(BaseHTTPRequestHandler):  # (a stand-in Ollama with two models)
        def do_GET(self):
            body = json.dumps({"version": "0.12.0"} if self.path == "/api/version" else
                              {"models": [{"name": "qwen3:4b"}, {"name": "gemma3:4b"}]}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass
    server = ThreadingHTTPServer(("127.0.0.1", 0), Ollama)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    empty = os.path.join(T.TMP, "empty-kubeconfig")
    with open(empty, "w") as f:
        f.write("apiVersion: v1\nkind: Config\ncontexts: []\nclusters: []\nusers: []\n")
    gh = os.path.join(T.TMP, "fake-gh-signed-out")
    with open(gh, "w") as f:
        f.write(f'#!/bin/sh\nexec {T.sys.executable} {os.path.join(T.HERE, "fake_gh.py")} "$@"\n')
    os.chmod(gh, 0o755)
    with open(gh + ".json", "w") as f:
        json.dump({"viewer": "ADMIN", "issues": [], "prs": []}, f)
    win = hide(app, list(hidden), BAUDE_GH=gh, FAKE_GH_STATE=gh + ".json", FAKE_GH_SIGNED_IN="0", KUBECONFIG=empty,
               BAUDE_KUBECTL=os.path.join(T.HERE, "fake_kubectl.py"), OLLAMA_HOST=f"127.0.0.1:{server.server_port}", **extra)
    win.connect("destroy", lambda *_: server.shutdown())
    dialog = win.open_settings()
    import depsview
    page = next(p for p in T.find(dialog, depsview.Page))
    dialog.set_visible_page(page)
    T.wait_for(lambda: page.groups, "the host's dependencies", 20)
    T.pump(0.5)
    return win, page


@scene("39e-missing-claude", "A Claude chat on a host without Claude Code: what's missing and the command that "
                             "installs it there, said where the message was sent", size=(1200 + SIDEBAR, H))
def _(app):
    win = hide(app, ["claude"], waits=False, BAUDE_CLAUDE=os.path.join(T.TMP, "no-claude"))
    T.type_and_send(win, "Tidy the README")
    T.pump(3.0)
    return win


@scene("39f-kubectl-installed", "Kubernetes (☰ → Kubernetes) after kubectl appears on the host and Try Again is "
                                "pressed: the table is back, the missing state gone", size=(1200 + SIDEBAR, H))
def _(app):
    import kube_fixture as kf
    win = hide(app, ["kubectl"], BAUDE_KUBECTL=os.path.join(T.TMP, "no-kubectl"),
               KUBECONFIG=kf.make_kubeconfig(os.path.join(T.TMP, "shot-kubeconfig")),
               FAKE_KUBECTL_LOG=os.path.join(T.TMP, "fake-kubectl.log"))
    win.kube.open()
    T.pump(2.0)
    os.environ.update(BAUDE_HIDE_DEPS="", BAUDE_KUBECTL=os.path.join(T.HERE, "fake_kubectl.py"))
    win.kube.missing.button.emit("clicked")
    T.pump(3.0)
    return win


@scene("39c2-broken-vte", "☰ → Terminal with VTE installed but not loading (a library it links to upgraded under it, "
                          "#563): said as missing, its repair (an upgrade, a reinstall) in place of its install",
       size=(1200 + SIDEBAR, H))
def _(app):
    import multiplexterm
    from baudelib import deps
    loads, deps.gi_loads = deps.gi_loads, lambda ns, v, t: ns != "Vte" and loads(ns, v, t)
    win = app.window(opts())
    vte, multiplexterm.Vte = multiplexterm.Vte, None

    def put_back(*_):
        deps.gi_loads, multiplexterm.Vte = loads, vte
    win.connect("destroy", put_back)
    win.terminal.open()
    T.pump(1.0)
    return win
