"""Files and Signal: the chat's folder as a tree and as a gallery (schema/ui/Files.panel.json), and Signal's page, its
header popover, its links in a reply and their popovers (Signal.panel.json, SignalMenu.menu.json,
SignalLink.menu.json).

The Python scenes pair with tests/scenes_chat.py's 37-signal and 38-signal-popover (a small repository whose reply
names a file, a constant, a route, an env var, commits and a branch, things not there and a line since gone); the
Rust apps get the same repository (its commits are the same: fixed dates) and the same reply, from the fake claude
(FAKE_ANSWERS), and look its names up themselves. The Files scenes and Signal's off, menu and link-kinds states have
Python windows built here.

The Rust apps' --scene asks: files-open:PATH (the tree opened down to it), files-gallery[:PATH], signal-on (the chat's
Activate Signal on), signal-links:off, signal-stale:NAME (a name marked stale once found, as the Python scene's
mark_stale), signal-card:NAME (its card open), signal-pop:NAME (its link's popover open), signal-menu (the header's
popover open), signal-reader:on|off and signal-lsp:on (the page's toggles), signal-reader-open (the reader's page),
signal-hover:NAME (the pointer on its link: a commit's Git row lit, a table's database looked for), signal-git:NAME
(a click on a commit's or branch's link: the Git page at it), panel:WIDTH.

The database scene sets a local cluster with Postgres in a pod (tests/fake_kubectl.py) and Docker the fake's, in the
environment the host and both apps start with; the LSP scene sets BAUDE_LSP_PYTHON to tests/fake_lsp.py.
"""
import json
import os
import shutil
import sqlite3
import tempfile
import time

from side_panel_shots import PROJ, Scene, T  # noqa: F401
from scenelib import SIDEBAR, H, opts

FILES = os.path.join(T.TMP, "files-proj")
REPO = os.path.join(T.TMP, "rust-ref-proj")
KINDS = os.path.join(T.TMP, "rust-link-kinds")


def _repo_reply():
    """The 37-signal reply, with the repository's commits as test_baude's _git_repo makes them (the same each time:
    its dates are fixed)."""
    tmp = tempfile.mkdtemp(prefix="sig-hashes-")
    try:
        git, rewritten, _ = T._git_repo(tmp)
        start = git("rev-parse", "--short", "HEAD~1")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    text = (f"The runner loop is in `loop.py:11`: `tick()` waits `STALE_AFTER` seconds, then calls "
            f"`POST /v1/private/jobs/claim` with the key from `SVC_RUNNER_KEY`.\n\n"
            f"- It started in `{start}` and moved to `feature/x`; the old `{rewritten[:9]}` was amended away.\n"
            f"- The settings live in `settings.py:3`, and the compose file sets SVC_RUNNER_KEY for local runs.\n"
            f"- Not here (yet): `SVC_PREVIEW_PORT` and `preview_routes.py`.\n\n"
            f"The tick used to be at `loop.py:13`.")
    return text, start


REPLY, START = _repo_reply()
LINK_KINDS = None  # (read from scenes_chat as the scenes run)


def _answer(key, text):
    """The fake claude's answer to a message with key in it (FAKE_ANSWERS: read by every claude the host starts)."""
    answers = json.loads(os.environ.get("FAKE_ANSWERS") or "{}")
    answers[key] = text
    os.environ["FAKE_ANSWERS"] = json.dumps(answers)


_answer("SIGNAL SCENE REPLY", REPLY)
_answer("FILES SCENE", "The project's files are on the Files page.")


def _link_kinds_reply():
    import scenes_chat
    return scenes_chat.LINK_KINDS_REPLY


try:
    _answer("SIGNAL LINK KINDS", _link_kinds_reply())
except Exception:  # noqa: BLE001 (no GTK here: the Rust apps' scene only)
    pass


# ---------------------------------------------------------------------------------------------------------- Files --

def _files_folder():
    """A project: folders with files in them, pictures of several shapes, a file git ignores, a folder of pictures."""
    from PIL import Image
    shutil.rmtree(FILES, ignore_errors=True)
    for rel, text in {"src/app/main.py": "print('hi')\n", "src/app/util.py": "x = 1\n", "src/lib/core.rs": "fn main() {}\n",
                      "docs/guide.md": "# Guide\n", "README.md": "# Files\n", "notes.txt": "notes\n",
                      ".gitignore": "build/\n*.log\n", "build/out.bin": "x", "debug.log": "log\n",
                      "photos/trips/readme.txt": "trips\n"}.items():
        os.makedirs(os.path.dirname(os.path.join(FILES, rel)) or FILES, exist_ok=True)
        with open(os.path.join(FILES, rel), "w") as f:
            f.write(text)
    colours = [(214, 96, 77), (86, 156, 214), (106, 168, 79), (230, 180, 60), (150, 110, 200), (60, 170, 170)]
    for i, (w, h) in enumerate([(400, 300), (300, 400), (500, 250), (300, 300), (420, 280), (260, 390)]):
        img = Image.new("RGB", (w, h), colours[i])
        for y in range(0, h, 20):
            for x in range(0, w, 20):
                if (x // 20 + y // 20) % 2:
                    img.putpixel((x, y), (255, 255, 255))
        img.save(os.path.join(FILES, "photos", f"shot-{i + 1}.png"))
    img = Image.new("RGB", (320, 200), (90, 90, 140))
    img.save(os.path.join(FILES, "logo.png"))
    import subprocess
    subprocess.run(["git", "-C", FILES, "init", "-q"], check=True)


def _files_window(app, gallery=None, open_=()):
    win = app.window(opts(cwd=FILES))
    win.show_panel(True, "files")
    win.panel.set_size_request(430, -1)
    page = win.panel.files_page
    page.set_root(FILES)
    for rel in open_:
        page.reveal(os.path.join(FILES, rel))
    if gallery is not None:
        page.show_gallery(True, os.path.join(FILES, gallery) if gallery else None, save=False)
    T.pump(1.0)  # (thumbnails and git's ignores, made off the main loop)
    return win


def files_tree_py(app):
    _files_folder()
    return _files_window(app, open_=("src/app", "src/lib"))


def files_tree(host):
    _files_folder()
    sid = host.start("FILES SCENE", cwd=FILES)
    return {"session": sid, "scene": ["files-open:src/app", "files-open:src/lib", "panel:430"]}


def files_gallery_py(app):
    _files_folder()
    return _files_window(app, gallery="photos")


def files_gallery(host):
    _files_folder()
    sid = host.start("FILES SCENE", cwd=FILES)
    return {"session": sid, "scene": ["files-gallery:photos", "panel:430"]}


# --------------------------------------------------------------------------------------------------------- Signal --

def signal_repo(host):
    """37-signal's repository, a chat in it whose reply names its things, Signal on for it, loop.py:13 stale."""
    shutil.rmtree(REPO, ignore_errors=True)
    os.makedirs(REPO)
    T._git_repo(REPO)
    sid = host.start("SIGNAL SCENE REPLY", cwd=REPO)
    return sid


def signal_page(host):
    sid = signal_repo(host)
    return {"session": sid, "scene": ["signal-reader:off", "signal-on", "signal-stale:loop.py:13", "panel:430"]}


def signal_popover(host):
    sid = signal_repo(host)
    return {"session": sid, "scene": ["signal-reader:off", "signal-on", "signal-stale:loop.py:13", "panel:430",
                                      f"signal-card:{START}", "signal-pop:SVC_RUNNER_KEY"]}


def signal_reader(host):
    """The reader (the fake claude's) reading 37-signal's reply: its row on the page."""
    sid = signal_repo(host)
    return {"session": sid, "scene": ["signal-reader:on", "signal-on", "panel:430"]}


def signal_reader_page(host):
    """The reader's page: its chat (the part given, its lookups as tool cards, what the checks kept, done)."""
    sid = signal_repo(host)
    return {"session": sid, "scene": ["signal-reader:on", "signal-on", "panel:430", "signal-reader-open"]}


# ---- a commit's link lighting its Git row (hover) and opening the Git page at it (click)

def _signal_git_py(app, hover):
    import scenes_chat
    from refkinds import REF_SCHEME
    win, _names, start = scenes_chat.signal_window(app, "ref-git-proj" + ("-h" if hover else "-c"))
    win.panel.set_size_request(430, -1)
    ref = win.signal.refs[start]
    win.show_git_ref(ref)  # (the click's: the Git page at the commit)
    if hover:
        T.wait_for(lambda: win.panel.git_page.commits, "the log", 20)
        win.hover_link(REF_SCHEME + start)
    T.pump(0.5)
    return win


def signal_git_hover(host):
    sid = signal_repo(host)
    return {"session": sid, "scene": ["signal-reader:off", "signal-on", "panel:430", f"signal-git:{START}",
                                      f"signal-hover:{START}"]}


def signal_git_click(host):
    sid = signal_repo(host)
    return {"session": sid, "scene": ["signal-reader:off", "signal-on", "panel:430", f"signal-git:{START}"]}


# ---- a running database's table named in a reply: linked (its database's logo), hovered, its popover

DB_PROJ = os.path.join(T.TMP, "signal-db-proj")
DB_REPLY = "The jobs land in `relay_gen_job`; its `preview` column holds the rendered image."
_answer("SIGNAL DB REPLY", DB_REPLY)


def _db_env():
    """A local cluster with Postgres in a pod (tests/fake_kubectl.py's k3d-dev at 0.0.0.0: relay, its relay_gen_job
    table), and Docker the fake's (no real container read), for the host's databases and Signal's (set before the
    host starts: it reads them as it runs), as test_baude's database tests have them."""
    if os.environ.get("FAKE_KUBECTL_PG"):
        return
    kubeconfig = os.path.join(T.TMP, "signal-kubeconfig")
    with open(kubeconfig, "w") as f:
        f.write("apiVersion: v1\nkind: Config\nclusters:\n- cluster:\n    server: https://0.0.0.0:6443\n  name: k3d-dev\n"
                "contexts:\n- context:\n    cluster: k3d-dev\n    user: dev\n  name: k3d-dev\ncurrent-context: k3d-dev\n"
                "users:\n- name: dev\n")
    os.chmod(kubeconfig, 0o600)
    os.environ.update(KUBECONFIG=kubeconfig, BAUDE_KUBECTL=os.path.join(T.HERE, "fake_kubectl.py"), FAKE_KUBECTL_PG="1",
                      BAUDE_DOCKER=os.path.join(T.HERE, "fake_docker.py"))


_db_env()


def signal_db_py(app):
    os.makedirs(DB_PROJ, exist_ok=True)
    win = app.window(opts(cwd=DB_PROJ))
    win.signal_run.set_active(True)
    getattr(win.toasts, "dismiss_all", lambda: None)()
    win.render_assistant([{"type": "text", "text": DB_REPLY}])
    T.wait_for(lambda: "relay_gen_job" in win.signal.refs and win.signal.refs["relay_gen_job"].status != "pending",
               "looked up", 40)
    win.show_panel(True, "refs")
    win.panel.set_size_request(430, -1)
    win.panel.signal_page.rebuild()
    return win


def signal_db(host):
    os.makedirs(DB_PROJ, exist_ok=True)
    sid = host.start("SIGNAL DB REPLY", cwd=DB_PROJ)
    return {"session": sid, "scene": ["signal-reader:off", "signal-on", "panel:430", "signal-hover:relay_gen_job",
                                      "signal-pop:relay_gen_job"]}


# ---- a tool's card: its inputs (the Agent SDK's types, cached), its calls in this chat, the subagent types

TOOL_PROJ = os.path.join(T.TMP, "signal-tool-proj")
_answer("SIGNAL TOOL REPLY", "The Widget itself goes to the Agent tool with `widget-builder` as its subagent type, so "
                             "it runs on Sonnet in its own context and only its summary comes back here.")


def _tool_cache():
    from baudelib import paths
    os.makedirs(os.path.join(TOOL_PROJ, ".claude", "agents"), exist_ok=True)
    with open(os.path.join(TOOL_PROJ, ".claude", "agents", "widget-builder.md"), "w") as f:
        f.write("---\nname: widget-builder\ndescription: Builds a Widget from a spec\nmodel: sonnet\n---\n")
    cache = paths.data_dir("baude", "tool-schemas", "2.1.300")
    os.makedirs(cache, exist_ok=True)
    for name, text in (("sdk-tools.d.ts", T.TOOL_SDK_SAMPLE), ("tools-reference.md", T.TOOL_DOCS_SAMPLE),
                       ("sdk-version", "0.3.300")):
        with open(os.path.join(cache, name), "w") as f:
            f.write(text)


def signal_tool_card(host):
    _tool_cache()
    sid = host.start("SUBAGENT", cwd=TOOL_PROJ)  # (an Agent call: its card's "Called")
    host.send(sid, "SIGNAL TOOL REPLY")
    return {"session": sid, "scene": ["signal-reader:off", "signal-on", "panel:430", "signal-card:Agent tool"]}


# ---- a code name through a language server (tests/fake_lsp.py, as pyright): obj.attr's field, by obj's type

LSP_PROJ = os.path.join(T.TMP, "signal-lsp-proj")
_answer("SIGNAL LSP REPLY", "It reads `previous.job_id` before it claims the next one.")
os.environ.setdefault("BAUDE_LSP_PYTHON", f"{__import__('sys').executable} {os.path.join(T.HERE, 'fake_lsp.py')} python")


def _lsp_repo():
    shutil.rmtree(LSP_PROJ, ignore_errors=True)
    os.makedirs(LSP_PROJ)
    for rel, text in {"models.py": "class Job:\n    job_id: str\n    status: str = \"queued\"\n",
                      "runner.py": "from models import Job\n\nprevious: Job = Job()\nprint(previous.job_id)\n"}.items():
        with open(os.path.join(LSP_PROJ, rel), "w") as f:
            f.write(text)
    import subprocess
    subprocess.run(["git", "-C", LSP_PROJ, "init", "-q"], check=True)


def signal_lsp_py(app):
    from widgets import save_settings
    _lsp_repo()
    save_settings(signal_lsp=True)
    win = app.window(opts(cwd=LSP_PROJ))
    win.connect("destroy", lambda *_: save_settings(signal_lsp=None))
    win.signal_run.set_active(True)
    getattr(win.toasts, "dismiss_all", lambda: None)()
    win.render_assistant([{"type": "text", "text": "It reads `previous.job_id` before it claims the next one."}])
    T.wait_for(lambda: "previous.job_id" in win.signal.refs and win.signal.refs["previous.job_id"].status != "pending",
               "looked up", 40)
    win.show_ref("previous.job_id")
    win.panel.set_size_request(430, -1)
    return win


def signal_lsp(host):
    _lsp_repo()
    sid = host.start("SIGNAL LSP REPLY", cwd=LSP_PROJ)
    return {"session": sid, "scene": ["signal-reader:off", "signal-lsp:on", "signal-on", "panel:430",
                                      "signal-card:previous.job_id"]}


# ---- the language servers' two other ways (signalcode._lsp_chain, _lsp_bare): Class.member.member through each
# member's type, and a name only the project's symbols have (a class attribute no pattern takes for a definition)

LSP_CASES = {
    "chain": ("SIGNAL LSP CHAIN", "It hands the call to `ShellRelay.tools.invoke`, which runs it.", "ShellRelay.tools.invoke",
              {"relay.py": "from consumer import ToolConsumer\n\n\nclass ShellRelay:\n    def __init__(self):\n"
                           "        self.tools = ToolConsumer()\n",
               "consumer.py": "class ToolConsumer:\n    def invoke(self):\n        return 1\n"}),
    # (a setting in generated code git ignores: no search of the repository sees it, the language server's project does)
    "symbols": ("SIGNAL LSP SYMBOLS", "It gives up once `retry_budget` runs out.", "retry_budget",
                {".gitignore": "gen/\n", "gen/__init__.py": "", "gen/settings_gen.py": "retry_budget = 3\n",
                 "queue.py": "from gen.settings_gen import retry_budget\n\n\ndef claim():\n    return retry_budget\n"}),
}
for _key, (_ask, _reply, _name, _files) in LSP_CASES.items():
    _answer(_ask, _reply)


def _lsp_case_repo(key):
    folder = os.path.join(T.TMP, f"signal-lsp-{key}")
    shutil.rmtree(folder, ignore_errors=True)
    os.makedirs(folder)
    for rel, text in LSP_CASES[key][3].items():
        os.makedirs(os.path.dirname(os.path.join(folder, rel)), exist_ok=True)
        with open(os.path.join(folder, rel), "w") as f:
            f.write(text)
    import subprocess
    subprocess.run(["git", "-C", folder, "init", "-q"], check=True)
    return folder


def _lsp_case_py(key):
    def build(app):
        from widgets import save_settings
        folder = _lsp_case_repo(key)
        _ask, reply, name, _files = LSP_CASES[key]
        save_settings(signal_lsp=True)
        win = app.window(opts(cwd=folder))
        win.connect("destroy", lambda *_: save_settings(signal_lsp=None))
        win.signal_run.set_active(True)
        getattr(win.toasts, "dismiss_all", lambda: None)()
        win.render_assistant([{"type": "text", "text": reply}])
        T.wait_for(lambda: name in win.signal.refs and win.signal.refs[name].status != "pending", "looked up", 40)
        win.show_ref(name)
        win.panel.set_size_request(430, -1)
        return win
    return build


def _lsp_case(key):
    def setup(host):
        folder = _lsp_case_repo(key)
        ask, _reply, name, _files = LSP_CASES[key]
        sid = host.start(ask, cwd=folder)
        return {"session": sid, "scene": ["signal-reader:off", "signal-lsp:on", "signal-on", "panel:430",
                                          f"signal-card:{name}"]}
    return setup


# ---- the reader given the chat as the Python's part has it: your message, Claude's calls and results, its reply

def signal_reader_input(host):
    """A chat with your messages, a call and its result (the fake claude's Agent call), and replies: the reader reads
    it all. The fake claude's log (FAKE_CLAUDE_LOG) says what the reader's part had: READER part 1 tools=True
    you=True."""
    sid = signal_repo(host)
    host.send(sid, "SUBAGENT")
    return {"session": sid, "scene": ["signal-reader:on", "signal-on", "panel:430", "signal-reader-open"]}


def signal_off_py(app):
    win = app.window(opts(cwd=T.TMP))
    win.show_panel(True, "refs")
    win.panel.set_size_request(430, -1)
    win.signal_show.set_active(False)
    win.panel.signal_page.rebuild()
    return win


def signal_off(host):
    sid = host.start("FILES SCENE", cwd=FILES if os.path.isdir(FILES) else PROJ)
    return {"session": sid, "scene": ["signal-links:off", "panel:430"]}


def signal_menu_py(app):
    win = app.window(opts(cwd=T.TMP))
    win.signal_btn.popup() if hasattr(win.signal_btn, "popup") else win.signal_btn.activate()
    T.pump(0.4)
    return win


def signal_menu(host):
    sid = host.start("FILES SCENE", cwd=PROJ)
    return {"session": sid, "scene": ["signal-menu"]}


def _kinds_glossary(folder):
    """37b's names as a glossary the Rust apps read with Show links alone (the Python scene's StandInSignal, kept)."""
    import scenes_chat
    stand_in = scenes_chat.StandInSignal()
    store = os.path.join(folder, ".baude")
    os.makedirs(store, exist_ok=True)
    import lookup
    db = sqlite3.connect(os.path.join(store, "signal.db"))
    db.executescript(lookup.REF_SCHEMA)
    for r in stand_in.refs.values():
        eid = db.execute("INSERT INTO entity (checkout, scope, kind, canonical, status, reason, data, updated_at) "
                         "VALUES ('', '', ?, ?, ?, ?, ?, ?)", (r.kind, r.canonical, r.status, r.reason,
                                                              json.dumps(r.data), time.time())).lastrowid
        for loc in r.locations:
            db.execute("INSERT INTO location (entity_id, role, path, line, note) VALUES (?, ?, ?, ?, ?)",
                       (eid, loc["role"], loc["path"], loc.get("line"), loc.get("note") or ""))
        db.execute("INSERT INTO alias (checkout, scope, surface, entity_id) VALUES ('', '', ?, ?)", (r.surface, eid))
    db.commit()
    db.close()


def signal_link_kinds(host):
    shutil.rmtree(KINDS, ignore_errors=True)
    os.makedirs(KINDS)
    _kinds_glossary(KINDS)
    sid = host.start("SIGNAL LINK KINDS", cwd=KINDS)
    return {"session": sid, "scene": []}


SCENES = [
    Scene("files-tree", "files", files_tree, py_build=files_tree_py),
    Scene("files-gallery", "files", files_gallery, py_build=files_gallery_py),
    Scene("signal-page", "refs", signal_page, python="37-signal", size=(1250 + SIDEBAR, H), settle=4),
    Scene("signal-popover", "refs", signal_popover, python="38-signal-popover", size=(1250 + SIDEBAR, H), settle=4),
    # (the reader's: the Python scene's window has no transcript for its reader to read, so its page shows none)
    Scene("signal-reader", "refs", signal_reader, python="37-signal", size=(1250 + SIDEBAR, H), settle=6),
    Scene("signal-reader-page", "refs", signal_reader_page, python="37-signal", size=(1250 + SIDEBAR, H), settle=6),
    Scene("signal-git-click", "git", signal_git_click, py_build=lambda app: _signal_git_py(app, False),
          size=(1250 + SIDEBAR, H), settle=4),
    Scene("signal-git-hover", "git", signal_git_hover, py_build=lambda app: _signal_git_py(app, True),
          size=(1250 + SIDEBAR, H), settle=4),
    Scene("signal-db", "refs", signal_db, py_build=signal_db_py, size=(1250 + SIDEBAR, H), settle=5),
    Scene("signal-tool-card", "refs", signal_tool_card, python="38d-tool-card", size=(1250 + SIDEBAR, H), settle=4),
    Scene("signal-lsp", "refs", signal_lsp, py_build=signal_lsp_py, size=(1250 + SIDEBAR, H), settle=5),
    Scene("signal-lsp-chain", "refs", _lsp_case("chain"), py_build=_lsp_case_py("chain"), size=(1250 + SIDEBAR, H),
          settle=5),
    Scene("signal-lsp-symbols", "refs", _lsp_case("symbols"), py_build=_lsp_case_py("symbols"),
          size=(1250 + SIDEBAR, H), settle=5),
    Scene("signal-reader-input", "refs", signal_reader_input, python="37-signal", size=(1250 + SIDEBAR, H), settle=6),
    Scene("signal-off", "refs", signal_off, py_build=signal_off_py),
    Scene("signal-menu", "refs", signal_menu, py_build=signal_menu_py),
    Scene("signal-link-kinds", "refs", signal_link_kinds, python="37b-signal-link-kinds", settle=3),
]
