"""scenes_chat — tests/screenshots.py's scenes of a chat: turns, permissions and questions, tool cards and their
output, images, markdown and tables, links and Signal, code, schemas, Kubernetes and Git, the box and its lists, and
the sessions sidebar.
"""
import base64
import json
import os
import shutil
import subprocess
import sys
import time

import test_baude as T  # noqa: E402  (sets up the throwaway env: fake claude, temp config dirs)
from test_baude import Gdk, Gtk, baude  # noqa: E402
import imageviews  # noqa: E402

from scenelib import (
    H, HERE, SIDEBAR, age, ask_permission, opts, png_bytes, scene, sidebar_row, sidebar_sessions, tool_with_output,
)


# --------------------------------------------------------------- scenes --

@scene("01-empty", "A fresh window: header controls, empty chat, input box, status bar")
def _(app):
    return app.window(opts())


@scene("02-turn-complete", "A finished turn: thinking, markdown reply, a tool call (collapsed), cost/context")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    return win


@scene("03-working", "Mid-turn: spinner on the tool card, red stop button, 'working…' status")
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "Checking the tests…"}])
    win.render_assistant([{"type": "tool_use", "id": "w1", "name": "Bash",
                           "input": {"command": "pytest -q", "description": "Run the test suite"}}])
    win.set_busy(True)
    return win


@scene("10-permission-bash", "Manual mode: a Bash call asking, in its own card (description + command, no raw JSON); no spinner")
def _(app):
    win = app.window(opts())
    ask_permission(win, "Bash", {
        "command": 'for d in /sys/class/backlight/*; do echo "$d: $(cat $d/brightness)/$(cat $d/max_brightness)"; '
                   'done 2>&1; command -v brightnessctl && brightnessctl 2>&1',
        "description": "Read screen backlight brightness"}, "p1")
    return win


@scene("15c-new-session-asked", "An agent starting a session the person didn't ask for: one line, what and on which "
                               "model and host, Do Here or New Session (BaudeInternal#453)", size=(1000 + SIDEBAR, 360))
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "I'll start by profiling the build."}])
    ask_permission(win, "mcp__mesh__start_session", {
        "prompt": "Profile the nightly build and report the slowest steps", "title": "Profile the nightly build",
        "model": "claude-sonnet-5-5", "host": "studio"}, "s1")
    T.pump(0.6)
    return win


@scene("15-question-asking", "claude's AskUserQuestion: its questions and options, one picked, Other typed")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "QUESTION where to keep categories")
    T.wait_for(lambda: T.button(win, "Answer") or T.button(win, "Allow"), "the question")
    form = next(iter(win.waiting_cards)).asking if T.button(win, "Answer") else None
    if form is not None:
        q = form.get_first_child()
        q.picks[0][1][0][1].set_active(True)
        q.picks[1][2].set_active(True)
        q.picks[1][3].set_text("Games")
    return win


@scene("16-question-answered", "claude's AskUserQuestion answered: the card folds, its answers sent and said back")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "QUESTION where to keep categories")
    T.wait_for(lambda: T.button(win, "Answer"), "the question")
    q = next(iter(win.waiting_cards)).asking.get_first_child()
    q.picks[0][1][0][1].set_active(True)
    q.picks[1][1][1][1].set_active(True)
    T.button(win, "Answer").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    card = next(c for c in win.tool_cards.values() if c.name == "AskUserQuestion")
    card.output_toggle.set_expanded(True)
    return win


@scene("11-permission-edit", "Manual mode: an Edit asking (path + red/green diff)")
def _(app):
    win = app.window(opts())
    ask_permission(win, "Edit", {"file_path": "/home/naza/projects/Baude/baude.py",
                                 "old_string": "ZOOM_MIN, ZOOM_MAX = 0.6, 2.5\nZOOM_STEP = 0.1",
                                 "new_string": "ZOOM_MIN, ZOOM_MAX = 0.5, 3.0\nZOOM_STEP = 0.1"}, "p2")
    return win


@scene("12-permission-write", "Manual mode: a Write asking (path, line count, contents)")
def _(app):
    win = app.window(opts())
    ask_permission(win, "Write", {"file_path": "/home/naza/projects/Baude/hello.py",
                                  "content": "def main():\n    print('hello')\n\n\nif __name__ == '__main__':\n    main()\n"},
                   "p3")
    return win


@scene("13-permission-web", "Manual mode: a WebFetch asking (link + prompt)")
def _(app):
    win = app.window(opts())
    ask_permission(win, "WebFetch", {"url": "https://docs.gtk.org/gtk4/class.TextView.html",
                                     "prompt": "Find how paragraph-level tag properties are resolved."}, "p4")
    return win


@scene("14-permission-mcp", "Manual mode: an MCP tool with arbitrary fields (labelled rows)")
def _(app):
    win = app.window(opts())
    ask_permission(win, "mcp__github__create_issue", {
        "owner": "naza", "repo": "baude", "title": "Jitter when typing in a code block",
        "labels": ["bug", "ui"], "draft": False, "assignees": [{"login": "naza"}]}, "p5")
    return win


@scene("14b-mcp-names", "MCP tools by name: ToolSearch selecting the mesh's tools (input open), a mesh tool, a Slack tool asking")
def _(app):
    win = app.window(opts())
    win.h_system({"type": "system", "subtype": "init", "session_id": "s1", "tools": [],
                  "mcp_servers": [{"name": "mesh", "status": "connected"}, {"name": "claude.ai Slack", "status": "connected"}]})
    tool_with_output(win, "ToolSearch", {"query": "select:mcp__mesh__tasks,mcp__mesh__task_run", "max_results": 2}, "q1",
                     "Loaded 2 tools")
    win.tool_cards["q1"].output_toggle.set_expanded(False)
    tool_with_output(win, "mcp__mesh__tasks", {"bot": "a1b2c3"}, "q2", "[]", open_input=False)
    win.tool_cards["q2"].output_toggle.set_expanded(False)
    ask_permission(win, "mcp__claude_ai_Slack__slack_send_message",
                   {"channel_id": "C024BE91L", "message": "Two tasks ran today: nightly tests and the weekly report."}, "q3")
    return win


@scene("20-tool-views", "Readable tool inputs: Read, Grep, Glob, TodoWrite, Task (expanded)")
def _(app):
    win = app.window(opts())
    for i, (name, inp) in enumerate([
            ("Read", {"file_path": "/home/naza/projects/Baude/baude.py", "offset": 120, "limit": 40}),
            ("Grep", {"pattern": r"def (on|h)_\w+", "path": "baude.py", "output_mode": "content", "-n": True}),
            ("Glob", {"pattern": "tests/**/*.py"}),
            ("TodoWrite", {"todos": [{"content": "Fix fence jitter", "status": "completed"},
                                     {"content": "Split command / output", "status": "in_progress"},
                                     {"content": "Screenshot matrix", "status": "pending"}]}),
            ("Task", {"description": "Survey session files", "subagent_type": "Explore",
                      "prompt": "List the record types in `~/.claude/projects/*.jsonl` and **count** them."})]):
        win.render_assistant([{"type": "tool_use", "id": f"v{i}", "name": name, "input": inp}])
        win.tool_cards[f"v{i}"].input_toggle.set_expanded(True)
    return win


@scene("21-output-text", "Command output: separate 'command' and 'output' sections, both open")
def _(app):
    win = app.window(opts())
    tool_with_output(win, "Bash", {"command": "ls -la tests", "description": "List the tests folder"},
                     "o1", "total 48\ndrwxrwxr-x 2 naza naza  4096 .\n-rwxrwxr-x 1 naza naza  5831 fake_claude.py\n"
                           "-rwxrwxr-x 1 naza naza   625 run.sh\n-rw-rw-r-- 1 naza naza 33834 test_baude.py")
    return win


@scene("21b-output-long", "Long command output: a sub-pane at most 2/3 of the chat's height that scrolls by "
                         "itself, instead of pages of chat")
def _(app):
    win = app.window(opts())
    out = "\n".join(f"tests/test_baude.py::test_{i:03d} PASSED" for i in range(1, 400))
    tool_with_output(win, "Bash", {"command": "pytest -v", "description": "Run the whole test suite"}, "ol", out)
    return win


@scene("21c-write-long", "A long file (Write): the whole file in a scrolling sub-pane")
def _(app):
    win = app.window(opts())
    body = "\n".join(f"def handler_{i}(request):\n    return respond(request, {i})\n" for i in range(120))
    win.render_assistant([{"type": "tool_use", "id": "wl", "name": "Write",
                           "input": {"file_path": "/home/naza/projects/demo/handlers.py", "content": body}}])
    win.render_tool_results([{"type": "tool_result", "tool_use_id": "wl", "content": "File created"}])
    win.tool_cards["wl"].input_toggle.set_expanded(True)
    return win


@scene("21d-command-no-description", "A command run without a description: nothing after the tool name (a "
                                     "description there is always Claude's); the command is in its own section, and "
                                     "the copy button's corner covers the code it sits on")
def _(app):
    win = app.window(opts())
    cmd = ("D=/home/naza/projects/demo-app/.local/bench/v7-smoke; mkdir -p $D; cp ~/.claude/projects/demo/*.jsonl $D/; "
           "cd $D && uv sync -q 2>&1 | tail -2")
    card = tool_with_output(win, "Bash", {"command": cmd, "timeout": 540000}, "nd", "Resolved 42 packages in 120ms")
    return win


@scene("22-output-error", "Command output: a failing command (✗, 'error' section)")
def _(app):
    win = app.window(opts())
    tool_with_output(win, "Bash", {"command": "python3 -c 'import nope'", "description": "Import a missing module"},
                     "o2", "Traceback (most recent call last):\n  File \"<string>\", line 1, in <module>\n"
                           "ModuleNotFoundError: No module named 'nope'", is_error=True)
    return win


@scene("23-output-image", "Tool output with an image (e.g. Read of a PNG) — opens automatically")
def _(app):
    win = app.window(opts())
    tool_with_output(win, "Read", {"file_path": "/tmp/screenshot.png"}, "o3",
                     [{"type": "image", "source": {"type": "base64", "media_type": "image/png",
                                                   "data": base64.b64encode(png_bytes(640, 360, 0x3584E4FF)).decode()}}],
                     open_input=False)
    return win


def read_image_card(win, tool_id="ri"):
    path = os.path.join(T.TMP, "mockup.png")
    with open(path, "wb") as f:
        f.write(png_bytes(1280, 720, 0x26A269FF))
    with open(path, "rb") as f:
        data = f.read()
    card = tool_with_output(win, "Read", {"file_path": path}, tool_id,
                            [{"type": "image", "source": {"type": "base64", "media_type": "image/png",
                                                          "data": base64.b64encode(data).decode()}}],
                            open_input=False)
    T.pump(0.3)
    return T.find(card.media_box, Gtk.Picture)[0]


@scene("25-image-read", "Read of an image file: the card is just the image (click to view, right-click for more)")
def _(app):
    win = app.window(opts())
    read_image_card(win)
    return win


@scene("26-image-viewer", "Clicking an image opens it over the whole window: ←/→ step through the chat's images, "
                           "a click outside the image (or Esc) closes it")
def _(app):
    win = app.window(opts())
    first = os.path.join(T.TMP, "before.png")
    with open(first, "wb") as f:
        f.write(png_bytes(1280, 720, 0x9141ACFF))
    win.render_assistant([{"type": "text", "text": f"Before:\n\n![before]({first})"}])
    pic = read_image_card(win)
    win.render_assistant([{"type": "text", "text": "After the fix, see the second screenshot."}])
    pic.image_actions.view()
    return win


@scene("27-image-menu", "Right-clicking an image: View, Copy image, Open with default app, Open in folder")
def _(app):
    win = app.window(opts())
    pic = read_image_card(win)
    rect = Gdk.Rectangle()
    rect.x, rect.y, rect.width, rect.height = 120, 80, 1, 1
    imageviews.image_menu(pic).set_pointing_to(rect)
    imageviews.image_menu(pic).popup()
    return win


@scene("24-output-collapsed", "Several finished tool calls, a line each: the name, its Command and Output buttons, a failed one red")
def _(app):
    win = app.window(opts())
    for i, (cmd, out, err) in enumerate([("git status --short", " M baude.py", False),
                                         ("make lint", "baude.py:12: E501 line too long", True),
                                         ("tests/run.sh", "26/26 passed", False)]):
        tool_with_output(win, "Bash", {"command": cmd}, f"c{i}", out, err)
        win.tool_cards[f"c{i}"].input_toggle.set_expanded(False)
        win.tool_cards[f"c{i}"].output_toggle.set_expanded(False)
    T.find(win.transcript, baude.ToolGroup)[0].toggle.set_expanded(True)  # (three in a row: their group, opened)
    return win


MARKDOWN = """# Heading 1
## Heading 2
### Heading 3

Body text with **bold**, *italic*, ~~struck~~, `inline code` and a [link](https://example.com) (links are never fetched).

- A bullet
- Another bullet
  - Nested bullet
1. Numbered
2. Items

> A quoted line
> spanning two lines

```python
def greet(name: str) -> str:
    return f"hello {name}"  # long lines scroll sideways instead of wrapping ………………………………
```

| Feature | Status |
|---|---|
| Tables | ✓ |
| Images | ✓ |

---
"""


@scene("28-tool-group", "Consecutive tool calls folded into one line, N tool calls; Claude's narration between "
                       "steps (summarized thinking) stays visible, dimmed, above it")
def _(app):
    win = app.window(opts())
    tool_group(win)
    return win


@scene("29-tool-group-open", "The same group opened: each call one line, its Command and Output buttons after the name; no indent")
def _(app):
    win = app.window(opts())
    tool_group(win).toggle.set_expanded(True)
    return win


def tool_group(win):
    win.render_assistant([{"type": "text", "text": "Let me fix the failing test."},
                          {"type": "thinking", "thinking": "Read the test first, then patch and re-run."},
                          {"type": "tool_use", "id": "q1", "name": "Read", "input": {"file_path": "tests/test_baude.py"}},
                          {"type": "tool_use", "id": "q2", "name": "Edit", "input": {
                              "file_path": "baude.py", "old_string": "x = 1", "new_string": "x = 2"}},
                          {"type": "tool_use", "id": "q3", "name": "Bash", "input": {
                              "command": "tests/run.sh -k composer", "description": "Run the composer tests"}},
                          {"type": "tool_use", "id": "q4", "name": "Grep", "input": {"pattern": "def test_"}},
                          {"type": "tool_use", "id": "q5", "name": "Bash", "input": {"command": "git diff --stat"}}])
    for i, out in enumerate(["…", "ok", "PASS  test_composer_markdown", "35", " baude.py | 2 +-"], 1):
        win.render_tool_results([{"type": "tool_result", "tool_use_id": f"q{i}", "content": out}])
    win.render_assistant([{"type": "text", "text": "Fixed: the composer test passes again."}])
    return T.find(win.transcript, baude.ToolGroup)[0]


@scene("30-markdown-gallery", "Assistant markdown: headings, emphasis, lists, quote, code, table, rule")
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": MARKDOWN}])
    return win


def table_md(rows, cols, cell=lambda r, c: f"r{r}c{c}", header=None):
    head = header or [f"Column {c + 1}" for c in range(cols)]
    lines = ["| " + " | ".join(head) + " |", "|" + "---|" * cols]
    lines += ["| " + " | ".join(cell(r, c) for c in range(cols)) + " |" for r in range(rows)]
    return "\n".join(lines)


@scene("33-table-small", "A small table inline with the text")
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "The context windows:\n\n| Model | Window |\n|---|---|\n| Opus 5.5 | 1M |\n| Haiku 5.5 | 200k |\n\nBoth support effort."}])
    return win


@scene("34-table-tall", "A table taller than the window: every row is there; the chat scrolls")
def _(app):
    win = app.window(opts())
    md = table_md(60, 4, lambda r, c: [f"tests/test_{r:02}.py", "PASS" if r % 7 else "FAIL", f"{r * 13 % 97}ms",
                                       "flaky" if r % 11 == 0 else ""][c],
                  ["File", "Result", "Time", "Notes"])
    win.render_assistant([{"type": "text", "text": "All 60 test files:\n\n" + md + "\n\nThat's the lot."}])
    win.scroller.get_vadjustment().set_value(0)
    return win


@scene("35-table-wide", "A table wider than the window: it scrolls sideways instead of squashing the cells")
def _(app):
    win = app.window(opts())
    md = table_md(6, 14, lambda r, c: f"value {r}.{c} with some words", [f"Metric {c + 1} (units)" for c in range(14)])
    win.render_assistant([{"type": "text", "text": "Every metric, side by side:\n\n" + md + "\n\nScroll right for more."}])
    return win


@scene("36-auto-links", "Links: http(s) addresses, artifacts (by title), and paths that exist — "
                        "clicking a path opens it in your editor (at the line, if given)")
def _(app):
    proj = os.path.join(T.TMP, "links-proj")
    os.makedirs(os.path.join(proj, "src"), exist_ok=True)
    for name in ("src/app.py", "README.md"):
        with open(os.path.join(proj, name), "w") as f:
            f.write("x\n")
    win = app.window(opts(cwd=proj))
    win.register_artifact({"url": "https://claude.ai/artifact/LINKSdemo", "title": "Release Notes"})
    win.render_assistant([{"type": "text", "text":
        "I changed `src/app.py:42` and src/app.py:88, updated README.md, and left the folder "
        f"{proj}/src/ alone.\n\nDocs: https://docs.gtk.org/gtk4/ and http://localhost:8765/ · "
        "summary: https://claude.ai/artifact/LINKSdemo\n\nNot links: missing.py, version 2.1.296, e.g."}])
    return win


def signal_window(app, name):
    """A small git repository with Signal on and a reply naming a file, an env var, a constant, a
    route, a commit, a branch, things that aren't there, and a line that has since gone (stale)."""
    proj = os.path.join(T.TMP, name)
    shutil.rmtree(proj, ignore_errors=True)  # a fresh repository for each theme
    os.makedirs(proj)
    git, rewritten, _ = T._git_repo(proj)
    start = git("rev-parse", "--short", "HEAD~1")
    win = app.window(opts(cwd=proj))
    win.signal_run.set_active(True)
    getattr(win.toasts, "dismiss_all", lambda: None)()  # (its "on" toast)
    win.render_assistant([{"type": "text", "text":
        f"The runner loop is in `loop.py:11`: `tick()` waits `STALE_AFTER` seconds, then calls "
        f"`POST /v1/private/jobs/claim` with the key from `SVC_RUNNER_KEY`.\n\n"
        f"- It started in `{start}` and moved to `feature/x`; the old `{rewritten[:9]}` was amended away.\n"
        f"- The settings live in `settings.py:3`, and the compose file sets SVC_RUNNER_KEY for local runs.\n"
        f"- Not here (yet): `SVC_PREVIEW_PORT` and `preview_routes.py`.\n\n"
        f"The tick used to be at `loop.py:13`."}])
    names = ["loop.py:11", "tick()", "STALE_AFTER", "POST /v1/private/jobs/claim", "SVC_RUNNER_KEY", start, "feature/x",
             rewritten[:9], "settings.py:3", "SVC_PREVIEW_PORT", "preview_routes.py", "loop.py:13"]
    refs = win.signal.refs
    T.wait_for(lambda: all(n in refs and refs[n].status != "pending" for n in names), "names looked up", 40)
    win.signal.mark_stale("loop.py:13")
    T.wait_for(lambda: refs["loop.py:13"].status == "stale", "stale")
    return win, names, start


@scene("37-signal", "Signal: the files, env vars, constants, routes, commits and branches a reply names "
                        "become links (grey: not found, amber: the code moved away); References lists them",
       size=(1250 + SIDEBAR, H))
def _(app):
    win, _names, _start = signal_window(app, "ref-proj")
    win.show_panel(True, "refs")
    win.panel.set_size_request(430, -1)
    win.panel.signal_page.rebuild()
    win.connect("destroy", lambda *_: baude.save_settings(signal=False))
    return win


LINK_KINDS_REPLY = """Every kind of thing Signal links, each with its logo:

- **File**: the retry lives in `services/runner/queue.py`, next to the rest of `services/runner/`.
- **Commit**, **branch** and **pull request**: it's commit `a1b2c3d` on `feature/runner-retry`, up for review as PR #482.
- **Code**: `JobQueue.claim()` now gives up after `STALE_AFTER` seconds.
- **Env var** and **config key**: `RUNNER_TIMEOUT` overrides it, and the chart sets `runner.timeout`.
- **HTTP route** and **command**: runners call `POST /v1/runner/claim`; rebuild with `npm run build`.
- **Package** and **service**: the UI comes from `@acme/ui`; the compose `worker` service runs the queue.
- **Kubernetes**: the `orders-api` Deployment runs in the `k3d-dev` context.
- **Databases**: it writes the `invoice_line` table (Postgres) and the `e_Customer` collection (ArangoDB).
- **Claude Code**: I used the `Read` tool, an `Explore` subagent and the `pdf` skill.
- **Outside tools**: `terraform` isn't in the code.

A name still being looked up (`retry_budget`) or not there (`RUNNER_RETRIES`) has no logo: it claims no kind yet."""


class StandInSignal:
    """Signal's answers, fixed (no lookups), for a picture of every kind of link."""
    phrase_re, catalogue, _by_surface = None, {}, {}

    def __init__(self):
        R = baude.Ref
        loc = lambda role, path, line=None: {"role": role, "path": path, "line": line}  # noqa: E731
        self.refs = {r.surface: r for r in (
            R("services/runner/queue.py", "file", "resolved", locations=[loc("file", "services/runner/queue.py")]),
            R("services/runner/", "file", "resolved", locations=[loc("folder", "services/runner")]),
            R("a1b2c3d", "commit", "resolved"), R("feature/runner-retry", "branch", "resolved"),
            R("PR #482", "pr", "resolved"),
            R("JobQueue.claim()", "symbol", "resolved", locations=[loc("method", "services/runner/queue.py", 21)]),
            R("STALE_AFTER", "constant", "resolved", locations=[loc("constant", "services/runner/queue.py", 17)]),
            R("RUNNER_TIMEOUT", "env", "resolved", locations=[loc("read", "services/runner/settings.py", 8)]),
            R("runner.timeout", "config", "resolved", locations=[loc("key", "charts/runner/values.yaml", 12)]),
            R("POST /v1/runner/claim", "route", "resolved", locations=[loc("handler", "services/runner/api.py", 30)]),
            R("npm run build", "cli", "resolved", locations=[loc("script", "package.json", 6)]),
            R("@acme/ui", "package", "resolved", locations=[loc("package", "packages/ui/package.json", 2)]),
            R("worker", "service", "resolved", locations=[loc("compose service", "compose.yaml", 14)]),
            R("orders-api", "k8s", "resolved", data={"kind": "Deployment", "name": "orders-api"},
              locations=[loc("Deployment", "charts/orders/templates/deployment.yaml", 4)]),
            R("k3d-dev", "k8s", "resolved", data={"context": "k3d-dev"}),
            R("invoice_line", "symbol", "resolved", data={"db": {"table": "invoice_line", "engine": "Postgres"}}),
            R("e_Customer", "symbol", "resolved", data={"db": {"table": "e_Customer", "engine": "ArangoDB"}}),
            R("Read", "tool", "resolved"), R("Explore", "subagent", "resolved"), R("pdf", "skill", "resolved"),
            R("terraform", "external", "resolved"), R("retry_budget", "symbol", "pending"),
            R("RUNNER_RETRIES", "env", "not_found", reason="no file reads it"))}
        self.strong = set(self.refs)

    def decision(self, *_a):
        return None

    def message_phrases(self, *_a):
        return None

    def reading(self):
        return False


@scene("37b-signal-link-kinds", "Signal: every kind of link, in a reply, each with its logo (git, Kubernetes, the "
                                "databases, files, code, env vars, routes, commands, packages, Claude Code's tools)")
def _(app):
    win = app.window()
    saved, baude.SIGNAL = baude.SIGNAL, StandInSignal()
    try:
        view = baude.MarkdownView(LINK_KINDS_REPLY)  # (drawn now, with these answers: no Signal runs)
    finally:
        baude.SIGNAL = saved
    win.transcript.append(view)
    return win


@scene("38-signal-popover","Signal: an env var's popover lists where it's set and read (here through "
                                "a settings class's env_prefix); a commit's card shows its branches and size",
       size=(1250 + SIDEBAR, H))
def _(app):
    win, _names, start = signal_window(app, "ref-pop-proj")
    win.connect("destroy", lambda *_: baude.save_settings(signal=False))
    win.show_ref(start)
    win.panel.set_size_request(430, -1)
    label = [l for l in T.find(win.transcript, Gtk.Label) if "baude-ref:SVC_RUNNER_KEY" in l.get_label()][0]
    T.pump(0.3)
    text = label.get_text()
    index = len(text[:text.index("SVC_RUNNER_KEY") + 7].encode())
    pos = label.get_layout().index_to_pos(index)
    ox, oy = label.get_layout_offsets()
    from gi.repository import Graphene
    ok, pt = label.compute_point(win, Graphene.Point().init(ox + pos.x / 1024, oy + (pos.y + pos.height) / 1024))
    win.pointer = (pt.x, pt.y)
    win.open_ref("SVC_RUNNER_KEY", label)
    return win


CODE_SCENE_SOURCE = '''"""The build queue: jobs a runner claims, works on and finishes."""
import dataclasses
import time


@dataclasses.dataclass
class Job:
    job_id: str
    org_id: str
    status: str = "queued"
    runner_id: str | None = None


class JobQueue:
    """Jobs waiting for a runner. A runner claims one at a time and reports progress
    until it finishes; a job without progress for STALE_AFTER seconds fails."""

    STALE_AFTER = 600

    def __init__(self, db):
        self.db = db
        self.claimed = {}

    def claim(self, runner_id: str) -> Job | None:
        """The oldest queued job, now this runner's (or None)."""
        job = self.db.oldest("queued")
        if job is None:
            return None
        job.status, job.runner_id = "running", runner_id
        self.claimed[job.job_id] = time.monotonic()
        return job

    def progress(self, job_id: str) -> None:
        self.claimed[job_id] = time.monotonic()

    def expire_stale(self) -> list[str]:
        now = time.monotonic()
        stale = [j for j, t in self.claimed.items() if now - t > self.STALE_AFTER]
        for job_id in stale:
            self.db.fail(job_id, "no progress")
        return stale
'''


@scene("38b-code-view", "Code in Baude: a function opens beside the chat, highlighted, with the class it belongs to "
                        "(its members jump to their lines) and the line marked", size=(1300 + SIDEBAR, H))
def _(app):
    import subprocess
    proj = os.path.join(T.TMP, "code-proj")
    shutil.rmtree(proj, ignore_errors=True)
    os.makedirs(os.path.join(proj, "svc"))
    with open(os.path.join(proj, "svc", "queue.py"), "w") as f:
        f.write(CODE_SCENE_SOURCE)
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=proj, check=True)
    win = app.window(opts(cwd=proj))
    win.signal_run.set_active(True)
    getattr(win.toasts, "dismiss_all", lambda: None)()  # (its "on" toast)
    win.connect("destroy", lambda *_: baude.save_settings(signal=False))
    win.render_assistant([{"type": "text", "text":
        "Runners take work through `queue.claim()`: it hands out the oldest queued job and stamps the time, "
        "and `JobQueue.expire_stale` fails any job that stops reporting `progress()`."}])
    refs = win.signal.refs
    T.wait_for(lambda: "queue.claim()" in refs and refs["queue.claim()"].status == "resolved", "looked up", 30)
    win.open_ref("queue.claim()", T.find(win.transcript, Gtk.Label)[0])
    T.wait_for(lambda: win.panel.code_page.code.highlighted > 0, "highlighted", 10)
    return win


def schema_sample():
    """A small app's schema (the shape PG_SCHEMA_SQL returns: tests/parity/fixtures/databases.json's), for the diagram
    scene: no database needed."""
    with open(os.path.join(HERE, "parity", "fixtures", "databases.json")) as f:
        return baude.pg_normalize(json.load(f)["raw"])


@scene("38c-schema-diagram", "Database schemas (☰ → Databases…, or a table name in a reply): every reachable "
                             "Postgres, its tables and foreign keys, like Supabase's visualizer; the selected table's "
                             "links light up", size=(1300 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    sv = win.schema
    sv.set_visible(True)
    sv.schema, sv.database, sv.focus_column = schema_sample(), "builds", None
    sv.servers, sv.dbs = [{"container": "builds-postgres-1", "user": "postgres", "version": "18"}], \
        {"builds-postgres-1": ["builds"]}
    sv.syncing = True  # (drawn from the sample, not read from a server)
    sv.server_dd.set_model(Gtk.StringList.new(["builds-postgres-1 (Postgres 18)"]))
    sv.db_dd.set_model(Gtk.StringList.new(["builds"]))
    sv.syncing = False
    sv.show_namespace("public")
    T.wait_for(lambda: sv.canvas.get_width() > 0 and sv.canvas.cards, "laid out")
    T.pump(0.3)
    sv.canvas.fit()
    sv.canvas.select(next(i for i, c in enumerate(sv.canvas.cards) if c["table"]["name"] == "jobs"))
    return win


def kube_window(app):
    """The Kubernetes view on tests/fake_kubectl.py's k3d-dev, its pods read, by CPU."""
    import kube_fixture as kf
    os.environ.update(KUBECONFIG=kf.make_kubeconfig(os.path.join(T.TMP, "shot-kubeconfig")),
                      BAUDE_KUBECTL=os.path.join(HERE, "fake_kubectl.py"), BAUDE_HELM=os.path.join(HERE, "fake_kubectl.py"))
    for k in ("FAKE_KUBECTL_PG", "FAKE_KUBECTL_FOLLOW", "FAKE_KUBECTL_STATE"):
        os.environ.pop(k, None)
    baude.save_settings(kube_context=None, kube_log_wrap=None)
    win = app.window(opts())
    kv = win.kube
    kv.open(page=baude.KUBE_PODS)
    T.wait_for(lambda: kv.store is not None and kv.store.get_n_items() == 7 and not kv.loading, "the pods")
    kv.table.sort_by_column(next(c for c in kv.columns if c.get_title() == "CPU"), Gtk.SortType.DESCENDING)
    return win, kv


@scene("38e-kubernetes", "Kubernetes (☰ → Kubernetes…): a cluster laid out like Freelens: its categories, pods "
                         "with their CPU and memory (the metrics API), a square per container (green ready, orange "
                         "getting ready, outlined restarted lately, red failed, grey done), restarts, status and age, "
                         "sorted by any column; any set of namespaces at once; at a pod row's end, its logs, a shell and ⋮ "
                         "(Delete, Force delete, each asked first)",
       size=(1200 + SIDEBAR, H))  # (it fits a 13" MacBook Air's 1470-point screen, where it's made too)
def _(app):
    win, kv = kube_window(app)
    kv.show_namespaces(["shop", "jobs"])
    T.pump(0.3)
    kv.ns_btn.popup()
    return win


def kube_home(app, context="k3d-dev"):
    """The Kubernetes view's Home on tests/fake_kubectl.py's context, as if it had been open half an hour."""
    import kube_fixture as kf
    os.environ.update(KUBECONFIG=kf.make_kubeconfig(os.path.join(T.TMP, "shot-kubeconfig"), context == "crowded"),
                      BAUDE_KUBECTL=os.path.join(HERE, "fake_kubectl.py"), BAUDE_HELM=os.path.join(HERE, "fake_kubectl.py"))
    for k in ("FAKE_KUBECTL_PG", "FAKE_KUBECTL_FOLLOW", "FAKE_KUBECTL_STATE"):
        os.environ.pop(k, None)
    baude.save_settings(kube_context=None, kube_log_wrap=None)
    kf.seed_home_history(context)
    win = app.window(opts())
    kv = win.kube
    kv.open(context=context, page=baude.KUBE_HOME)
    T.wait_for(lambda: kv.table_stack.get_visible_child_name() == "home" and not kv.loading, "Home")
    return win, kv


@scene("38e-kubernetes-home", "Kubernetes' Home: the whole stack's CPU and memory, requested, used and limits, each a "
                              "bar against what the nodes can give pods, how they went over the last half hour; by "
                              "namespace (and by node, on a cluster of more than one)", size=(1200 + SIDEBAR, H))
def _(app):
    return kube_home(app)[0]


@scene("38e-kubernetes-home-prod", "Kubernetes' Home on a cluster with no metrics API and three nodes: what's used "
                                   "is N/A, requested and limits still added up, by namespace and by node",
       size=(1200 + SIDEBAR, H))
def _(app):
    return kube_home(app, "prod")[0]


@scene("38e-kubernetes-home-crowded", "Kubernetes' Home on a cluster of fifteen namespaces and twelve nodes whose "
                                      "limits are 2.3 times what the nodes can give pods: each bar past allocatable "
                                      "its own orange segment, a tick at allocatable; the ten namespaces and nodes "
                                      "using the most CPU, the rest an Other row", size=(1200 + SIDEBAR, H))
def _(app):
    return kube_home(app, "crowded")[0]


@scene("38e-kubernetes-logs", "Kubernetes: a pod's logs under the table, followed (kubectl logs -f), its containers "
                              "to pick from (init containers marked), its previous run's, wrapped, Ctrl+F to find; "
                              "kubectl stops when they close", size=(1200 + SIDEBAR, H))
def _(app):
    win, kv = kube_window(app)
    T.pump(0.3)
    kv.show_logs("shop/api-6f7c-mnopq")
    T.wait_for(lambda: "GET /healthz 200 0.9ms" in kv.logs.buffer.get_property("text"), "its log")
    win.connect("destroy", lambda *_: kv.hide_logs())
    return win


@scene("38e-kubernetes-shell", "Kubernetes: a shell in a pod under the table (kubectl exec -it, in Multiplex's "
                               "terminal), its containers to pick from; a Bot at its terminal tools there makes its "
                               "edges glow", size=(1200 + SIDEBAR, H))
def _(app):
    win, kv = kube_window(app)
    T.pump(0.3)
    kv.show_shell("shop/api-6f7c-mnopq")
    T.wait_for(lambda: kv.shell_term is not None and "/app#" in kv.shell_term.screen()["screen"], "its prompt")
    kv.shell_term.type("ls\n")
    T.pump(0.5)
    kv.shell_term.glow.on(hold=30)
    T.pump(0.8)
    win.connect("destroy", lambda *_: kv.hide_shell())
    return win


@scene("38e-kubernetes-dock", "Kubernetes: the dock under the table, a tab each (on the frame's grey strip) for two "
                              "pods' logs and a shell in one, the picked tab's controls at the strip's end",
       size=(1200 + SIDEBAR, H))
def _(app):
    win, kv = kube_window(app)
    T.pump(0.3)
    kv.show_logs("jobs/worker-5c4b-klmno")
    kv.show_shell("shop/api-6f7c-mnopq")
    T.wait_for(lambda: kv.shell_term is not None and "/app#" in kv.shell_term.screen()["screen"], "its prompt")
    kv.show_logs("shop/api-6f7c-mnopq")
    T.wait_for(lambda: "GET /healthz 200 0.9ms" in kv.logs.buffer.get_property("text"), "its log")
    win.connect("destroy", lambda *_: kv.dock.close_all())
    return win


def docker_window(app, page=None):
    """The Docker view on tests/fake_docker.py's colima (a Compose project, shop, and a redis), its running containers
    read (or page's, picked in the sidebar)."""
    before = os.environ.get("BAUDE_DOCKER")
    os.environ.update(BAUDE_DOCKER=os.path.join(HERE, "fake_docker.py"))
    for k in ("FAKE_DOCKER_FOLLOW", "FAKE_DOCKER_STATE"):
        os.environ.pop(k, None)
    baude.save_settings(docker_context=None, docker_inspect=None, kube_log_wrap=None)
    win = app.window(opts())
    win.connect("destroy", lambda *_: os.environ.update(BAUDE_DOCKER=before) if before else os.environ.pop("BAUDE_DOCKER", None))
    dv = win.docker
    dv.open()
    T.wait_for(lambda: dv.store is not None and dv.store.get_n_items() and not dv.loading, "the containers")
    if page is not None:
        row = dv.side.get_first_child()
        while row is not None and getattr(row, "page", {}).get("key") != page:
            row = row.get_next_sibling()
        dv.side.select_row(row)
        T.wait_for(lambda: dv.table_page is dv.page and not dv.loading, "the page")
    return win, dv


@scene("38f-docker", "Docker (☰ → Docker): the host's Docker laid out as the Kubernetes view is: its categories "
                     "(Containers, running and all; Images; Volumes; Networks; Compose Projects), a page's objects "
                     "sorted by any column, a status tone each; at a row's end its log, a shell and ⋮ (Start, Stop, "
                     "Restart, Remove, as it is); a row selected, inspected beside the table",
       size=(1200 + SIDEBAR, H))
def _(app):
    win, dv = docker_window(app, "containers")
    dv.selection.set_selected(0)
    T.wait_for(lambda: "Config" in dv.details.buffer.get_property("text"), "its inspect")
    return win


@scene("38f-docker-dock", "Docker: a container's log followed and a shell in it (docker exec -it, run by the host), "
                          "a tab each in the dock under the table", size=(1200 + SIDEBAR, H))
def _(app):
    win, dv = docker_window(app)
    T.pump(0.3)
    shop = next(dv.store.get_item(i).obj for i in range(dv.store.get_n_items())
                if dv.store.get_item(i).obj["name"] == "shop-api-1")
    dv.show_logs(shop["id"])
    T.wait_for(lambda: dv.logs is not None and "GET /healthz" in dv.logs.buffer.get_property("text"), "its log")
    dv.show_shell(shop["id"])
    T.wait_for(lambda: dv.shell_term is not None and "/app #" in dv.shell_term.screen()["screen"], "its prompt")
    dv.shell_term.type("ls\n")
    T.pump(0.5)
    win.connect("destroy", lambda *_: dv.dock.close_all())
    return win


@scene("38f-docker-out", "Docker moved out to a window of its own: its bar that window's header bar",
       size=(1200 + SIDEBAR, H))
def _(app):
    win, dv = docker_window(app, "images")
    dv.out.out()
    T.pump(0.5)
    win.connect("destroy", lambda *_: dv.out.window is not None and dv.out.window.close())
    return dv.out.window


@scene("38f-docker-not-running", "Docker on a context whose daemon isn't running: why, the command that starts it with "
                                 "Copy, Try Again, and docker's output folded away", size=(1200 + SIDEBAR, H))
def _(app):
    win, dv = docker_window(app, "compose")
    dv.syncing = True
    dv.context_dd.set_selected(1)
    dv.syncing = False
    dv.switch_context("default")
    T.wait_for(lambda: dv.table_stack.get_visible_child_name() == "error", "why")
    return win


@scene("38f-docker-remove", "Docker: Remove on a running container, asked first: what it is, the context, and what "
                            "goes with it", size=(1200 + SIDEBAR, H))
def _(app):
    win, dv = docker_window(app)
    dv.act(dv.selection.get_item(0).obj["id"], "remove")
    T.pump(0.5)
    return win


class HostThere:
    """Another host, picked in the window's host dropdown, for the Kubernetes and database views: the tests' own host
    process (in this one, so the fakes here are its too), reached by its socket, under a fixture name."""
    NAME = "build-box"

    def __init__(self):
        from baudelib import hosts, wire
        assert hosts.start_here()
        self.where = {"via": "unix", "path": wire.socket_path()}

    def request(self, msg, done):
        import threading
        from gi.repository import GLib
        from baudelib import wire

        def ask():
            ch, _info = wire.reach(self.where, timeout=10)
            ch.send({**msg, "req": 7})
            for r in ch:
                if r.get("req") == 7:
                    GLib.idle_add(lambda: done(r) and False)
                    break
            ch.close()
        threading.Thread(target=ask, daemon=True).start()

    def pick(self, win):
        win.view_remote = lambda: self
        win.terminal_host = lambda: (self.where, self.NAME)
        return win


@scene("38e-kubernetes-host", "Kubernetes on the host picked in the window's host dropdown (another host, named in "
                              "the bar): its kubeconfig's clusters read by its host process, a pod's logs followed "
                              "there", size=(1200 + SIDEBAR, H))
def _(app):
    import kube_fixture as kf
    os.environ.update(KUBECONFIG=kf.make_kubeconfig(os.path.join(T.TMP, "shot-kubeconfig")),
                      BAUDE_KUBECTL=os.path.join(HERE, "fake_kubectl.py"), BAUDE_HELM=os.path.join(HERE, "fake_kubectl.py"))
    for k in ("FAKE_KUBECTL_PG", "FAKE_KUBECTL_FOLLOW", "FAKE_KUBECTL_STATE"):
        os.environ.pop(k, None)
    win = HostThere().pick(app.window(opts()))
    kv = win.kube
    kv.open(page=baude.KUBE_PODS)
    T.wait_for(lambda: kv.store is not None and kv.store.get_n_items() == 7 and not kv.loading, "the pods", 30)
    kv.show_logs("shop/api-6f7c-mnopq")
    T.wait_for(lambda: kv.logs is not None and "GET /healthz 200 0.9ms" in kv.logs.buffer.get_property("text"),
               "its log", 30)
    win.connect("destroy", lambda *_: kv.close())
    return win


@scene("38e-kubernetes-window", "Kubernetes moved out to a window of its own (the window button in its bar), its "
                                "cluster, its logs and shells as they were: closed, it's put back over the window",
       size=(1200, 700))
def _(app):
    win, kv = kube_window(app)
    T.pump(0.3)
    kv.show_logs("shop/api-6f7c-mnopq")
    T.wait_for(lambda: "GET /healthz 200 0.9ms" in kv.logs.buffer.get_property("text"), "its log")
    kv.out.out()
    out = kv.out.window
    out.set_default_size(1200, 700)
    T.pump(0.5)
    win.connect("destroy", lambda *_: kv.close())
    return out


@scene("38c-schema-host", "Database schemas on the host picked in the window's host dropdown (another host, named "
                          "in the bar), read by its host process, moved out to a window of its own",
       size=(1200, 700))
def _(app):
    import importlib.util
    spec = importlib.util.spec_from_file_location("parity_host", os.path.join(HERE, "parity", "host.py"))
    ph = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(ph)
    ph.databases({"what": "servers"})  # (its fakes, the host's: the fixture database)
    win = HostThere().pick(app.window(opts()))
    sv = win.schema
    sv.open()
    T.wait_for(lambda: sv.canvas.cards and sv.canvas.get_width() > 0, "the diagram", 30)
    sv.out.out()
    out = sv.out.window
    out.set_default_size(1200, 700)
    T.pump(0.5)
    sv.canvas.fit()
    sv.canvas.select(next(i for i, c in enumerate(sv.canvas.cards) if c["table"]["name"] == "jobs"))
    return out


def terminal_home():
    """A HOME of fixtures for a scene's terminals (the shell's prompt and folder: nobody's real ones)."""
    home = os.path.join(T.TMP, "terminal-home", "shop")
    os.makedirs(home, exist_ok=True)
    for name in ("cart.py", "pay.py", "README.md", "tests"):
        open(os.path.join(home, name), "a").close()
    os.environ.update(SHELL="/bin/sh", HOME=home, PS1="demo@box ~/shop $ ", ENV="")
    return home


def settled_terminal(term):
    T.wait_for(lambda: term.host_id is not None and term.screen()["screen"].strip(), "the host's terminal")
    term.type("PS1='demo@box ~/shop $ '; cd ~; clear\n")
    T.wait_for(lambda: term.screen()["screen"].startswith("demo@box"), "its prompt")


@scene("38f-terminal", "☰ → Terminal: over the window as the Kubernetes view is, a terminal on the host picked in the "
                      "sidebar (this machine's here), run by its host process; its bar names the host; a Bot at it "
                      "makes its edges glow; the window button moves it out", size=(1200 + SIDEBAR, H))
def _(app):
    win = app.window(opts())
    terminal_home()
    win.terminal.open()
    term = win.terminal.pane.current()
    settled_terminal(term)
    term.type("git log --oneline -3 2>/dev/null || printf 'a1b2c3d Cart totals\\n9f8e7d6 Pay retries\\n'\n")
    T.pump(0.8)
    term.glow.on(hold=30)
    T.pump(0.8)
    win.connect("destroy", lambda *_: win.terminal.pane.close_all())
    return win


@scene("38f-terminal-window", "☰ → Terminal, moved out to a window of its own (Multiplex's look, two tabs): "
                             "closed, it's put back over the window", size=(900, 580))
def _(app):
    win = app.window(opts())
    terminal_home()
    win.terminal.open()
    settled_terminal(win.terminal.pane.current())
    term = win.terminal.pane.open()
    settled_terminal(term)
    term.type("ls\n")
    win.terminal.put_out()
    T.pump(0.8)
    out = win.terminal.window
    out.set_default_size(900, 580)
    win.connect("destroy", lambda *_: win.terminal.pane.close_all())
    return out


@scene("38d-tool-card", "Tool schemas: a tool a reply talks about (the Agent tool, TodoWrite, an MCP server's tool) "
                       "links to its card: what it does, whether it asks permission, its inputs from Anthropic's "
                       "Agent SDK types, and the subagent types defined here", size=(1250 + SIDEBAR, H))
def _(app):
    proj = os.path.join(T.TMP, "tool-proj")
    shutil.rmtree(proj, ignore_errors=True)
    os.makedirs(os.path.join(proj, ".claude", "agents"))
    with open(os.path.join(proj, ".claude", "agents", "widget-builder.md"), "w") as f:
        f.write("---\nname: widget-builder\ndescription: Builds a Widget from a spec\nmodel: sonnet\n---\n")
    cache = os.path.join(baude.tool_dir(), "2.1.300")  # (a cached fetch, and fetching off: no network)
    os.makedirs(cache, exist_ok=True)
    for name, text in (("sdk-tools.d.ts", T.TOOL_SDK_SAMPLE), ("tools-reference.md", T.TOOL_DOCS_SAMPLE),
                       ("sdk-version", "0.3.300")):
        with open(os.path.join(cache, name), "w") as f:
            f.write(text)
    baude._CLAUDE_VERSION[baude.claudelib.claude_path()] = "2.1.300"
    baude.TOOLS.__init__()
    baude.save_settings(signal_tool_schemas=False, signal_mcp_schemas=False)
    win = app.window(opts(cwd=proj))
    win.signal_run.set_active(True)
    getattr(win.toasts, "dismiss_all", lambda: None)()  # (its "on" toast)
    win.connect("destroy", lambda *_: baude.save_settings(signal=False, signal_tool_schemas=None,
                                                          signal_mcp_schemas=None))
    win.render_assistant([{"type": "tool_use", "id": "toolu_scene1", "name": "TodoWrite", "input": {"todos": [
        {"content": "Write the Widget", "status": "in_progress", "activeForm": "Writing the Widget"}]}}])
    win.render_assistant([{"type": "text", "text":
        "I've put the steps in `TodoWrite`. The Widget itself goes to the Agent tool with `widget-builder` as its "
        "subagent type, so it runs on Sonnet in its own context and only its summary comes back here."}])
    refs = win.signal.refs
    T.wait_for(lambda: all(n in refs and refs[n].status == "resolved" for n in ("TodoWrite", "Agent tool", "widget-builder")),
               "looked up", 30)
    win.panel.set_size_request(430, -1)
    win.open_ref("Agent tool", T.find(win.transcript, Gtk.Label)[0])
    T.pump(0.5)
    return win


def git_window(app, name):
    """A chat working in a worktree's branch (test_baude's repository for the Git page), with the commit it made, and
    the Git page open on the side."""
    import kube_fixture as kf
    shutil.rmtree(os.path.join(T.TMP, name), ignore_errors=True)  # (made again for each theme)
    r = T._git_view_repo(name)
    sid = f"6a7e0000-0000-4000-8000-0000000000{len(name):02d}"
    projects = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", "".join(c if c.isalnum() else "-" for c in r["wt"]))
    kf.write_session(os.path.join(projects, f"{sid}.jsonl"), r["wt"], sid, [
        ("you", "Commit the second part of the feature."),
        ("bash", "git commit -am 'Feature: second'", f"[feature {r['f2'][:7]}] Feature: second\n 1 file changed",
         "Commit the second part"),
        ("reply", "Committed it: `feature.py` now sets `g` too.")])
    age(os.path.join(projects, f"{sid}.jsonl"))
    win = app.window(opts(cwd=r["wt"]))
    T.wait_for(lambda: win.sidebar.find_info(sid), "listed")
    win.resume_session(win.sidebar.find_info(sid))
    T.wait_for(lambda: "Committed it" in T.labels_text(win.transcript), "the chat")
    win.panel.set_size_request(470, -1)
    win.show_panel(True, "git")
    T.wait_for(lambda: win.panel.git_page.commits, "the log", 20)
    return win, r


@scene("38f-git", "Git (side panel): the branch the chat works in (a worktree's, picked first), what it tracks and "
                  "came from, commits per hour (off-peak in amber), and the log with its lanes, clock times and lines "
                  "changed; the commit this chat made is a violet dot", size=(1150 + SIDEBAR, H))
def _(app):
    win, _r = git_window(app, "git-scene")
    T.pump(0.4)
    return win


@scene("38g-git-commit", "Git: a commit's card: when it was made, the lines it changed in all and per file (each "
                         "opens its diff), the branches that have it, and the command of this chat's that made it",
       size=(1150 + SIDEBAR, H))
def _(app):
    win, r = git_window(app, "git-commit-scene")
    win.panel.git_page.show_commit(r["f2"])
    T.wait_for(lambda: "feature.py" in T.labels_text(win.panel.git_page.detail_body), "the card")
    return win


def git_github(app, name, signed_in):
    """The Git page on a GitHub repository, with a faked gh: signed in (the branch's pull request shows) or signed
    out (nothing about GitHub shows)."""
    import gitview
    orig = gitview.gh_state, gitview._gh_json
    pr = {"number": 7, "title": "The feature", "state": "OPEN", "url": "https://github.com/acme/widgets/pull/7"}
    gitview.gh_state = lambda refresh=False: ("signed_in", "ada") if signed_in else ("signed_out", None)
    gitview._gh_json = lambda *a, timeout=20: ([pr] if a[:2] == ("pr", "list") else [
        {"number": 7, "title": "The feature", "state": "open", "html_url": pr["url"]}]
        if a[0] == "api" and a[1].endswith("/pulls") else None) if signed_in else None
    win, r = git_window(app, name)
    win.connect("destroy", lambda *_: (setattr(gitview, "gh_state", orig[0]), setattr(gitview, "_gh_json", orig[1])))
    r["git"]("remote", "set-url", "origin", "https://github.com/acme/widgets.git")
    page = win.panel.git_page
    page.follow, page.revs = False, ["feature"]  # (the chat's branch alone: its pull request is the branch's)
    page.load()
    T.wait_for(lambda: page.state.get("repo") == "acme/widgets", "GitHub")
    T.wait_for(lambda: not signed_in or "Pull request #7" in page.info.get_text(), "the pull request")
    return win


@scene("38h-git-signed-in", "Git with gh signed in: the branch's pull request under where the branch stands",
       size=(1150 + SIDEBAR, H))
def _(app):
    return git_github(app, "git-signed-in", True)


@scene("38i-git-signed-out", "Git with gh signed out: no pull request, and nothing said about signing in",
       size=(1150 + SIDEBAR, H))
def _(app):
    return git_github(app, "git-signed-out", False)


@scene("38j-git-autofix", "Auto-fix, end to end with a stand-in gh: the chat's agent turns it on with its tool, the "
                         "host finds the pull request's check failing and sends the chat a message from Auto-fix after "
                         "the turn, and the agent fixes it; the Git page's toggle is on", size=(1150 + SIDEBAR, H))
def _(app):
    state = os.path.join(T.TMP, "autofix-gh.json")
    with open(state, "w") as f:
        json.dump({"login": "ada", "issues": [], "line_comments": {}, "prs": [{
            "number": 7, "title": "The feature", "state": "OPEN", "headRefName": "feature", "baseRefName": "main",
            "url": "https://github.com/acme/widgets/pull/7", "mergeable": "MERGEABLE", "comments": [], "reviews": [],
            "statusCheckRollup": [{"name": "tests", "status": "COMPLETED", "conclusion": "FAILURE",
                                   "detailsUrl": "https://github.com/acme/widgets/actions/runs/1"}]}]}, f)
    gh = os.path.join(T.TMP, "autofix-gh")
    with open(gh, "w") as f:
        f.write(f"#!/bin/sh\nexec {sys.executable} {os.path.join(T.HERE, 'fake_gh.py')} \"$@\"\n")
    os.chmod(gh, 0o755)
    os.environ.update(BAUDE_GH=gh, FAKE_GH_STATE=state, GIT_ALLOW_PROTOCOL="file")  # (the host's gh: never GitHub)
    win = git_github(app, "git-autofix", True)
    wt = win.panel.git_page.top
    origin = os.path.join(os.path.dirname(wt), "origin.git")
    subprocess.run(["git", "-C", wt, "config", f"url.{origin}.pushInsteadOf", "https://github.com/acme/widgets.git"],
                   check=True)
    T.type_and_send(win, "AUTOFIX ON")
    T.wait_for(lambda: "Fixed it and pushed" in T.labels_text(win.transcript), "Auto-fix's message, fixed", 40)
    page = win.panel.git_page
    T.wait_for(lambda: page.autofix.get_visible() and page.autofix_switch.get_active(), "the toggle on", 10)
    T.pump(0.5)
    return win


# (the Git page's states the scenes above don't show; the Rust frontends' pairs are tests/side_panel_scenes/git.py's)
GIT_GH = os.path.join(T.TMP, "git-gh.json")  # (a stand-in gh's state: acme/widgets' pull requests)


def git_gh_prs():
    """acme/widgets' pull requests, all from feature (the Git page's list of the chat's: every colour, more than eight
    rows, so it scrolls)."""
    states = [("OPEN", False, None), ("MERGED", False, None), ("CLOSED", False, None), ("OPEN", True, None),
              ("OPEN", False, "CHANGES_REQUESTED")]
    prs = []
    for n in range(1, 11):
        state, draft, review = states[n % len(states)]
        prs.append({"number": n, "title": f"Feature part {n}: carts and their totals across every currency we take",
                    "state": state, "isDraft": draft, "reviewDecision": review, "headRefName": "feature",
                    "url": f"https://github.com/acme/widgets/pull/{n}", "isCrossRepository": False})
    return prs[::-1]  # (the latest first, as gh lists them: the branch's own, gh pr list --head's first)


def git_gh():
    """The stand-in gh, as the Git page's GitHub scenes have it (the host's: tests/side_panel_scenes/git.py)."""
    if not os.path.exists(GIT_GH):
        with open(GIT_GH, "w") as f:
            json.dump({"login": "ada", "issues": [], "line_comments": {}, "prs": git_gh_prs()}, f)
    gh = os.path.join(T.TMP, "git-gh")
    with open(gh, "w") as f:
        f.write(f"#!/bin/sh\nexec {sys.executable} {os.path.join(T.HERE, 'fake_gh.py')} \"$@\"\n")
    os.chmod(gh, 0o755)
    return gh


@scene("38k-git-merge", "Git: a merge in the branch's own history opened (its ▾), the commits it merged under it",
       size=(1150 + SIDEBAR, H))
def _(app):
    win, r = git_window(app, "git-merge-scene")
    page = win.panel.git_page
    page.open_merge(next(c for c in page.commits if c["sha"] == r["merge"]))
    T.wait_for(lambda: page.opened.get(r["merge"]), "the merged commits")
    T.pump(0.4)
    return win


@scene("38l-git-branches", "Git: the branch list open: this chat's branches, a rule, then the rest; the ones shown "
                           "ticked", size=(1150 + SIDEBAR, H))
def _(app):
    win, _r = git_window(app, "git-branches-scene")
    win.panel.git_page.picker.popup()
    T.pump(0.6)
    return win


@scene("38m-git-every", "Git: every branch, remote branch and tag in one log (the list toggle on)",
       size=(1150 + SIDEBAR, H))
def _(app):
    win, _r = git_window(app, "git-every-scene")
    page = win.panel.git_page
    page.all_btn.set_active(True)
    T.wait_for(lambda: page.state.get("every") and page.commits, "every branch")
    T.pump(0.4)
    return win


@scene("38n-git-pulls", "Git with gh signed in: the chat's pull requests listed (eight rows, then it scrolls), each "
                        "pill in the colour of where it stands, and the branch tip's pill in the log",
       size=(1150 + SIDEBAR, H))
def _(app):
    import lookupgit
    os.environ.update(BAUDE_GH=git_gh(), FAKE_GH_STATE=GIT_GH, FAKE_GH_SIGNED_IN="1")
    lookupgit.PULLS.forget()
    win = git_github(app, "git-pulls", True)
    import gitview
    latest = git_gh_prs()[0]  # (the branch's own, as the host's gh pr list --head says it)
    gitview._gh_json = lambda *a, timeout=20: [{**latest, "state": "OPEN"}] if a[:2] == ("pr", "list") else None
    page = win.panel.git_page
    page.load(gh=True)
    T.wait_for(lambda: page.pulls_scroll.get_visible(), "the pull requests", 20)
    T.pump(0.6)
    return win


@scene("38o-git-not-repo", "Git in a folder that isn't a repository: the folder, and that it isn't one",
       size=(1150 + SIDEBAR, H))
def _(app):
    folder = os.path.join(T.TMP, "git-not-repo")
    os.makedirs(folder, exist_ok=True)
    win = app.window(opts(cwd=folder))
    win.panel.set_size_request(470, -1)
    win.show_panel(True, "git")
    T.wait_for(lambda: win.panel.git_page.info.get_text(), "the page", 20)
    T.pump(0.4)
    return win


@scene("31-markdown-image", "Markdown images: a local file (file button) and a web image (globe button); "
                             "both open on click, right-click for more")
def _(app):
    path = os.path.join(T.TMP, "diagram.png")
    with open(path, "wb") as f:
        f.write(png_bytes(420, 200, 0xE66100FF))
    server = T._ImageServer()
    base = server.__enter__()  # a local server stands in for the web: screenshots never use the network
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": f"Here is the diagram:\n\n![diagram]({path})\n\n"
                                                    f"And the chart from the web:\n\n![chart]({base}/pic.png)"}])
    T.wait_for(lambda: len(T.find(win.transcript, Gtk.Picture)) == 2, "web image")
    win.connect("destroy", lambda *_: server.__exit__())
    return win


@scene("32-user-bubble", "A sent message with markdown and attachments")
def _(app):
    win = app.window(opts())
    atts = [baude.Attachment("shot.png", "image", "image/png", png_bytes(300, 200, 0x2EC27EFF)),
            baude.Attachment("spec.pdf", "pdf", "application/pdf", b"%PDF-1.4"),
            baude.Attachment("notes.txt", "file", "text/plain", None, "/tmp/notes.txt")]
    win.add(win.user_bubble("## Please review\n- the screenshot\n- the **spec**\n\n`make test` fails", atts))
    return win


@scene("40-composer-markdown", "Input box live preview: headings, bullets, emphasis, code block")
def _(app):
    win = app.window(opts())
    buf = win.input.get_buffer()
    buf.set_text("# Plan\n## Steps\nUse **bold**, *italic* and `code`\n- first\n  - nested\n1. numbered\n\n"
                 "```bash\nls -la\n```\nlast line")
    buf.place_cursor(buf.get_end_iter())
    return win


@scene("41-composer-code-fence", "Input box right after ``` + Enter: closing fence added, cursor inside")
def _(app):
    win = app.window(opts())
    buf = win.input.get_buffer()
    buf.set_text("```")
    buf.place_cursor(buf.get_end_iter())
    win.on_key(None, Gdk.KEY_Return, 0, Gdk.ModifierType(0))
    return win


@scene("42-composer-attachments", "Attachments waiting to be sent (images, PDF, other file)")
def _(app):
    win = app.window(opts())
    folder = os.path.join(T.TMP, "attach")
    os.makedirs(folder, exist_ok=True)
    paths = []
    for name, data in (("photo.png", png_bytes(400, 300, 0x9141ACFF)), ("chart.png", png_bytes(300, 300, 0x1C71D8FF)),
                       ("report.pdf", T.MINI_PDF), ("data.csv", b"a,b\n1,2\n")):
        paths.append(os.path.join(folder, name))
        with open(paths[-1], "wb") as f:
            f.write(data)
    win.attach_paths(paths)
    win.input.get_buffer().set_text("What do these show?")
    return win


@scene("43-slash-completer", "Typing / opens the command and skill dropdown")
def _(app):
    win = app.window(opts())
    T.wait_for(lambda: len(win.completer.commands) > len(baude.LOCAL_COMMANDS), "commands")
    win.input.get_buffer().set_text("/d")
    win.completer.handle_key(Gdk.KEY_Down)
    return win


@scene("44-completer-filter", "The / dropdown narrowing as you type: '/diff' finds /code-review by its description")
def _(app):
    win = app.window(opts())
    T.wait_for(lambda: len(win.completer.commands) > len(baude.LOCAL_COMMANDS), "commands")
    win.input.get_buffer().set_text("/diff")
    return win


@scene("45-completer-picked", "After Tab / Enter in the dropdown: the command is filled in, ready for arguments")
def _(app):
    win = app.window(opts())
    T.wait_for(lambda: len(win.completer.commands) > len(baude.LOCAL_COMMANDS), "commands")
    win.input.get_buffer().set_text("/dee")
    win.completer.handle_key(Gdk.KEY_Tab)
    win.input.get_buffer().insert_at_cursor("GTK4 text view performance")
    return win


@scene("50-sessions-sidebar", "The sessions sidebar: new session / open folder, search, sessions grouped by "
                              "folder (this one first, with the open session highlighted); + starts one in a folder")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: win.sidebar.list.get_row_at_index(6) is not None, "rows")
    return win


@scene("50b-sidebar-search", "Searching the sidebar filters every folder's sessions by title and folder")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: win.sidebar.list.get_row_at_index(6) is not None, "rows")
    win.sidebar.search.set_text("app")
    return win


@scene("50c-dot-working", "Sidebar dot, working: grey and pulsing while Claude works (or background tasks run)")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.type_and_send(win, "BACKGROUND HOLD")
    T.wait_for(lambda: not win.busy and win.running_tasks(), "task running")
    return win


@scene("50d-dot-waiting", "Sidebar dot, waiting: yellow while a prompt (here: allow Bash?) needs your answer")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    return win


@scene("50e-dot-done", "Sidebar dot, done: blue when the turn has finished and Claude waits for your next message")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    return win


@scene("50f-fork-tree", "Forks sit under the session they came from, like files in a folder: just what the "
                      "fork's name adds ('fork', 'Slug collision'), or its own name if renamed; one joined line per "
                      "parent, down to its last fork; inactive chats have no dot")
def _(app):
    proj = os.path.join(T.TMP, "forks-proj")
    os.makedirs(proj, exist_ok=True)
    now, base = time.time(), list(range(0, 40))
    T.write_chain(proj, "f0000000-0000-4000-8000-000000000000", "Refactor settings", list(range(700, 720)), now - 900)
    T.write_chain(proj, "f1000000-0000-4000-8000-000000000001", "Recipe box web app", base, now - 600)
    T.write_chain(proj, "f2000000-0000-4000-8000-000000000002", "Recipe box web app (fork)",
                  base[:30] + list(range(500, 520)), now - 300, born="2026-10-14T08:29:10Z")
    T.write_chain(proj, "f3000000-0000-4000-8000-000000000003", "Recipe box web app (Slug collision)",
                  base[:25] + list(range(600, 640)), now - 200)
    T.write_chain(proj, "f4000000-0000-4000-8000-000000000004", "Search tuning",
                  base[:30] + list(range(500, 515)) + list(range(800, 820)), now - 100, born="2026-10-14T17:05:54Z")
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: win.sidebar.list.get_row_at_index(5) is not None, "rows")
    return win


@scene("51-resumed-session", "A past session, opened: history redrawn, title in the header; no banner and no "
                              "'resumed' mark until you write")
def _(app):
    proj = os.path.join(T.TMP, "resume-proj")
    os.makedirs(proj, exist_ok=True)
    path = T.write_session(proj, "99999999-0000-4000-8000-000000000009", title="Login bug")
    old = time.time() - 3600
    os.utime(path, (old, old))  # nobody else is writing it
    win = app.window(opts(cwd=proj))
    win.resume_session(baude.read_session_info(path))
    T.wait_for(lambda: win.session_id and win.proc, "resume")
    return win


@scene("52-resumed-image-read", "A resumed session whose history has an image Read: shown as the image "
                                "(this used to come back as an empty 'output')")
def _(app):
    proj = os.path.join(T.TMP, "resume-image-proj")
    os.makedirs(proj, exist_ok=True)
    shot = os.path.join(proj, "header.png")
    with open(shot, "wb") as f:
        f.write(png_bytes(888, 790, 0x3584E4FF))
    with open(shot, "rb") as f:
        data = base64.b64encode(f.read()).decode()
    sid = "88888888-0000-4000-8000-000000000008"
    d = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", proj.replace("/", "-"))
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, f"{sid}.jsonl")
    recs = [
        {"type": "user", "cwd": proj, "message": {"content": "Check the header screenshot"}},
        {"type": "assistant", "cwd": proj, "message": {"content": [
            {"type": "text", "text": "Let me look at it."},
            {"type": "tool_use", "id": "r1", "name": "Read", "input": {"file_path": shot}}]}},
        {"type": "user", "cwd": proj, "message": {"content": [{"type": "tool_result", "tool_use_id": "r1", "content": [
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}}]}]}},
        {"type": "assistant", "cwd": proj, "message": {"content": [
            {"type": "text", "text": "The header shows **Opus 5.5 · Manual**."}]}},
        {"type": "custom-title", "customTitle": "Header screenshot", "sessionId": sid},
    ]
    with open(path, "w") as f:
        f.write("\n".join(json.dumps(r) for r in recs) + "\n")
    age(path)
    win = app.window(opts(cwd=proj))
    win.resume_session(baude.read_session_info(path))
    T.wait_for(lambda: win.session_id and win.proc, "resume")
    return win


@scene("53-rename-session", "Rename: F2 on a session in the sidebar (or right-click → Rename)")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: sidebar_row(win, "Login bug") is not None, "rows")
    win.sidebar.ask_rename(sidebar_row(win, "Login bug").info)
    return win


@scene("53b-sidebar-menu", "Right-click a session: Rename, Archive, Move to Trash")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: sidebar_row(win, "Login bug") is not None, "rows")
    win.sidebar.show_menu(sidebar_row(win, "Login bug"), 120, 14)
    return win


@scene("53c-archived-read-only", "An archived chat opened: no text box, and ☰ → Read-only session checked and greyed")
def _(app):
    proj = os.path.join(T.TMP, "sessions-proj")
    sidebar_sessions(proj)
    win = app.window(opts(cwd=proj))
    T.wait_for(lambda: sidebar_row(win, "Login bug") is not None, "rows")
    info = sidebar_row(win, "Login bug").info
    win.sidebar.archive(info)
    win.resume_session(info)
    T.wait_for(lambda: win.session_id == info["id"], "the chat")
    T.pump(1)
    T.find(win, Gtk.MenuButton, lambda b: b.get_icon_name() == "open-menu-symbolic")[0].popup()
    return win


def queued_then_left(app):
    """A chat at a long turn (the fake's LINGER) with two messages queued under it, then another chat opened: the
    window, and the left chat's id. Its transcript's kept as claude keeps it (FAKE_CLAUDE_TRANSCRIPTS), to be drawn as
    it's opened again."""
    os.environ["FAKE_CLAUDE_TRANSCRIPTS"] = "1"
    win = app.window(opts())
    T.type_and_send(win, "LINGER: tidy the release notes for 0.9.")
    T.wait_for(lambda: win.busy and win.session_id, "the turn")
    T.type_and_send(win, "Then tag the release as v0.9.0.")
    T.type_and_send(win, "And push the tag to origin.")
    sid = win.session_id
    T.wait_for(lambda: win.sidebar.find_info(sid), "listed")
    win.new_session()
    T.pump(0.5)
    return win, sid


@scene("46-queue-kept", "A chat left with two messages queued mid-turn and opened again: its queue is under it as it was")
def _(app):
    win, sid = queued_then_left(app)
    win.resume_session(win.sidebar.find_info(sid))
    T.wait_for(lambda: win.session_id == sid, "the chat")
    T.pump(1.5)
    return win


@scene("46b-queue-sent-elsewhere", "A chat's turn ends while another chat is open: what was queued in it is sent to "
                                   "it then, and is there as it's opened")
def _(app):
    win, sid = queued_then_left(app)
    try:  # (sent, in the left chat's transcript at its host)
        T.wait_for(lambda: any("Then tag the release" in json.dumps(m) for m in T.user_messages()), "the queue sent", 15)
    except AssertionError:
        pass
    T.pump(1.5)
    win.resume_session(win.sidebar.find_info(sid))
    T.wait_for(lambda: win.session_id == sid, "the chat")
    T.pump(1.5)
    return win


@scene("46c-queue-while-opening", "A chat at a turn opened from an idle one, a message queued while what it's written "
                                  "is still being fetched: under it, queued in it, not sent to the chat before")
def _(app):
    os.environ["FAKE_CLAUDE_TRANSCRIPTS"] = "1"
    os.environ["FAKE_LINGER_S"] = "30"
    os.environ["FAKE_ANSWERS"] = json.dumps({"changelog": "Three fixes and a faster start."})
    win = app.window(opts())
    T.type_and_send(win, "Summarise the changelog.")
    T.wait_for(lambda: win.session_id and not win.busy, "the first turn")
    first = win.session_id
    T.wait_for(lambda: win.sidebar.find_info(first), "listed")
    win.new_session()
    T.pump(0.5)
    T.type_and_send(win, "LINGER: tidy the release notes for 0.9.")
    T.wait_for(lambda: win.busy and win.session_id not in (None, first), "the turn")
    sid = win.session_id
    T.wait_for(lambda: win.sidebar.find_info(sid), "listed")
    win.resume_session(win.sidebar.find_info(first))
    T.wait_for(lambda: win.session_id == first and win.proc is not None, "the idle chat attached")
    T.pump(0.5)
    info = win.sidebar.find_info(sid)
    fetch = win.remote_syncing[(info["remote"].key, sid)] = {"again": False, "then": []}  # (its fetch in flight)
    win.resume_session(info)
    T.wait_for(lambda: win.session_id == sid and win.busy, "the chat at its turn")
    T.type_and_send(win, "Then tag the release as v0.9.0.")
    T.pump(1.0)
    win.remote_syncing.pop((info["remote"].key, sid), None)
    for fn in fetch["then"]:  # (fetched: attached live, as the turn goes on)
        fn()
    T.wait_for(lambda: win.proc is not None and getattr(win.proc, "session", None) == sid, "attached")
    T.pump(1.5)
    os.environ["FAKE_ANSWERS"] = "{}"
    return win


def health_window(app, open_list):
    """The light at the top left: this machine's host short of memory, low on disk and OOM killed at 14:02 (its info's
    health, as the host would say it), and three notices shown lately, one with its Open button."""
    import time as _t
    from gi.repository import Adw
    from sessionlist import local_host
    win = app.window(opts())
    T.wait_for(lambda: local_host() is not None, "this machine's host")
    r = local_host()
    killed = _t.mktime(_t.localtime()[:3] + (14, 2, 0, 0, 0, -1))
    said = {"items": [{"kind": "memory", "level": "warning"}, {"kind": "disk", "free": 820 << 20},
                      {"kind": "oom", "at": killed}],
            "memory": {"total": 16 << 30, "host": 1288 << 20, "agents": 3650 << 20}}
    win.health_light.health = lambda: said  # (as the host would say it: this machine's is well)
    r.request = lambda msg, done=None: None  # (health_seen: not sent to the scene's real host)
    win.health_light.look()
    for text in ("Copied the chat's link", "Daemon restarted"):
        baude.toast(win.sidebar, text)
    filed = Adw.Toast(title="Feedback filed: BaudeInternal#561", button_label="Open", timeout=3)
    win.toasts.add_toast(filed)
    T.pump(0.8)
    getattr(win.toasts, "dismiss_all", lambda: None)()  # (the notices gone from the window: kept in Recent)
    T.pump(0.6)
    if open_list:
        win.health_light.popup()
        win.keep = win.health_light.get_popover()
    T.pump(0.8)
    return win


@scene("58-health-light", "The light at the top left: this machine's host's health (Memory pressure, Disk pressure, "
                         "OOM Killed with its time), quiet in the header's colour", size=(1000 + SIDEBAR, 360))
def _(app):
    return health_window(app, False)


@scene("58b-health-light-open", "The light clicked: the host's health, its memory, and Recent, the notices shown "
                                "lately, each with its button", size=(1000 + SIDEBAR, 620))
def _(app):
    return health_window(app, True)


@scene("59-subscription-out-queues", "A chat whose subscription is disabled: the banner says so (#562), and a "
                                     "message sent is queued, sent once it's back", size=(1000 + SIDEBAR, 460))
def _(app):
    from baudelib import serverstate
    was = serverstate.Session.subscription_off
    win = app.window(opts())
    T.type_and_send(win, "hello")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    serverstate.Session.subscription_off = lambda self: True  # (its host's: the subscription disabled)
    win.connect("destroy", lambda *_: setattr(serverstate.Session, "subscription_off", was))
    win.subscription_off = lambda: True
    win.update_banner()
    win.input.get_buffer().set_text("Then tidy the README and push it")
    win.on_send()
    T.pump(1.5)
    return win


@scene("61-bot-child-persist", "A Bot's finished chat on its archive clock: greyed (Persist, to keep it, in its menu: #566)",
       size=(320, 120))
def _(app):
    import time as _t
    from sessionlist import local_host
    win = app.window(opts())
    T.wait_for(lambda: local_host() is not None, "this machine's host")
    r = local_host()
    r.request = lambda msg, done=None: None  # (not sent to the scene's real host)
    rows = Gtk.ListBox(css_classes=["navigation-sidebar"], selection_mode=Gtk.SelectionMode.NONE, width_request=300)
    for i, (title, done) in enumerate((("Summarise yesterday's logs", True), ("Check the deploy", False))):
        info = {"id": f"c{i}", "title": title, "cwd": win.cwd, "remote": r,
                "bot_child_archive_at": _t.time() + 600 if done else None}
        rows.append(win.sidebar.session_row(info, depth=1, last=i == 1))
    box = Gtk.Box(css_classes=["session-sidebar", "baude-sidebar"], margin_top=12, margin_bottom=12)
    box.append(rows)
    shown = Gtk.Window(child=box, application=win.get_application(), default_width=320, default_height=120)
    shown.present()
    T.pump(0.6)
    win.close()
    return shown


@scene("61b-sub-bot", "A Bot's chat promoted to a sub-Bot, under its Bot: its picture (shaded, its initials till "
                     "it has one) and its name, a chat row's height; its own chats under it (BaudeInternal#451)",
       size=(320, 240))
def _(app):
    from sessionlist import local_host
    win = app.window(opts())
    T.wait_for(lambda: local_host() is not None, "this machine's host")
    r = local_host()
    r.request = lambda msg, done=None: None  # (not sent to the scene's real host)
    rows = Gtk.ListBox(css_classes=["navigation-sidebar"], selection_mode=Gtk.SelectionMode.NONE, width_request=300)
    for i, (info, depth, last) in enumerate(((
            {"id": "b0", "title": "Plan the release", "bot": {"name": "Juniper"}}, 0, False),
            ({"id": "c1", "title": "Summarise yesterday's logs"}, 1, False),
            ({"id": "b1", "title": "Check the installs", "bot": {"name": "Release QA"}}, 1, False),
            ({"id": "c2", "title": "Check 2.5's install on the Pi"}, 2, False),
            ({"id": "c3", "title": "Re-run the smoke tests"}, 2, True),
            ({"id": "c4", "title": "Tidy the changelog"}, 1, True))):
        rows.append(win.sidebar.session_row({**info, "cwd": win.cwd, "remote": r}, depth=depth, last=last))
    box = Gtk.Box(css_classes=["session-sidebar", "baude-sidebar"], margin_top=12, margin_bottom=12)
    box.append(rows)
    shown = Gtk.Window(child=box, application=win.get_application(), default_width=320, default_height=240)
    shown.present()
    T.pump(0.6)
    win.close()
    return shown


@scene("62-reading-place-panel", "Reading partway up a chat, the bottom bar's running processes clicked: the side panel "
                                 "opens beside it and what was being read stays at the top", size=(760 + SIDEBAR, 560))
def _(app):
    win = app.window(opts())
    text = "\n\n".join(f"**Step {i}.** Checked the {w} module and its tests; nothing changed there, so it's left as it "
                       f"was and the next one's looked at." for i, w in enumerate(
                           ["parser", "lexer", "router", "store", "cache", "auth", "billing", "search", "ui", "api",
                            "cli", "jobs", "mail", "export", "import", "sync", "audit", "metrics", "queue", "admin"], 1))
    for part in ("A", "B", "C"):  # (each its own: which one's at the top shows whether the place was kept)
        win.render_assistant([{"type": "text", "text": text.replace("**Step ", f"**Part {part}, step ")}])
    T.pump(1.0)
    adj = win.scroller.get_vadjustment()
    adj.set_value(adj.get_upper() / 3)
    T.pump(0.6)
    win.on_tasks_changed([{"task_id": "t1", "task_type": "local_bash", "description": "npm test", "status": "running"}])
    T.pump(0.3)
    win.tasks_btn.emit("clicked")
    T.pump(1.2)
    return win


@scene("63-file-uri-links", "file:// links in a reply, in code and in prose, link to the file they name",
       size=(1000 + SIDEBAR, 300))
def _(app):
    folder = os.path.join(T.TMP, "mockups")
    os.makedirs(folder, exist_ok=True)
    page = os.path.join(folder, "index.html")
    with open(page, "w") as f:
        f.write("<h1>Mockups</h1>\n")
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": f"The mockups are at `file://{page}`, and the stylesheet's beside "
                                                   f"it: file://{folder}/index.html#L1."}])
    T.pump(0.8)
    return win


@scene("64-chat-maximised", "Ctrl+Shift+Enter (☰ → Maximise): the chat alone, both bars slid away; again, "
                            "back as it was", size=(1100 + SIDEBAR, 460))
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "The tokenizer's hot loop is 2.4× faster; the table and the chart "
                                                   "are in bench/."}])
    win.show_panel(True)
    T.pump(0.8)
    win.toggle_maximised()
    T.pump(0.8)
    return win


@scene("65-untrusted-folder", "Claude ignoring a folder's permission rules as it isn't trusted: said plainly, with "
                              "Trust This Folder", size=(1000 + SIDEBAR, 300))
def _(app):
    win = app.window(opts())
    win.render_assistant([{"type": "text", "text": "I'll list the build folder."}])
    win.h_stderr({"type": "_stderr", "text": 'Ignoring 1 permissions.allow entry from .claude/settings.json: this '
                  'workspace has not been trusted. Run Claude Code interactively here once and accept the trust '
                  'dialog, or set projects["/Users/you/projects/app"].hasTrustDialogAccepted: true in '
                  '/Users/you/.config/baude/accounts/claude-0b10/.claude.json.'})
    T.pump(0.6)
    return win


@scene("66-meta-main-area", "Meta from its row under the Inbox (Ctrl+M): in the main area as the Inbox is, its row lit; "
                            "Rotate under its box (BaudeInternal#428)")
def _(app):
    import baudemeta
    win = app.window(opts())
    now = time.time()
    baudemeta.meta_store()["messages"][:] = [
        {"role": "user", "text": "Which of my chats are still running on lab-mac?", "t": now - 120},
        {"role": "meta", "text": "Two: **Speed up the tokenizer's hot loop** and **List the files in the build "
         "folder**. Both are on Opus 5.5.", "t": now - 110}]
    win.panel.meta.render()
    win.show_meta()
    T.pump(0.8)
    return win


@scene("38z-bubble-wide-code", "A short message with a wide code block under it: the bubble as wide as the code needs, "
                             "to the width there is, then scrolled sideways (BaudeInternal#434)")
def _(app):
    win = app.window(opts())
    T.type_and_send(win, "Look:\n```\nkubectl -n shop rollout restart deployment/orders-api && kubectl -n shop rollout status deployment/orders-api --timeout=120s\n```")
    T.pump(1.5)
    return win


def over_scene(app, open_view):
    """A view over the window (☰ → Kubernetes, Databases) under the sample theme package, its scene behind the window:
    drawn whole, not see-through to the scene and the window under it (BaudeInternal#422)."""
    import themelook
    from baudelib import themes
    from scenes_themes import LANTERNS
    themelook.pick(themes.install_package(LANTERNS))
    win = open_view(app)
    win.connect("unrealize", lambda *_: themelook.pick(None))  # (the scenes after it: Baude's own look)
    T.wait_for(lambda: getattr(win, "scene_backdrop", None) is not None, "the scene")
    T.pump(1.0)
    return win


@scene("38e-kubernetes-theme-package", "Kubernetes over the window under a theme package with a scene (Lanterns): "
                                       "drawn whole, the scene and the chat not showing through it (#422)",
       size=(1200 + SIDEBAR, H))
def _(app):
    def open_view(app):
        win, kv = kube_window(app)
        kv.show_namespaces(["shop", "jobs"])
        return win
    return over_scene(app, open_view)


@scene("38c-schema-theme-package", "Database schemas over the window under a theme package with a scene (Lanterns): "
                                   "drawn whole (#422)", size=(1300 + SIDEBAR, H))
def _(app):
    def open_view(app):
        win = app.window(opts())
        sv = win.schema
        sv.set_visible(True)
        sv.schema, sv.database, sv.focus_column = schema_sample(), "builds", None
        sv.servers, sv.dbs = [{"container": "builds-postgres-1", "user": "postgres", "version": "18"}], \
            {"builds-postgres-1": ["builds"]}
        sv.syncing = True
        sv.server_dd.set_model(Gtk.StringList.new(["builds-postgres-1 (Postgres 18)"]))
        sv.db_dd.set_model(Gtk.StringList.new(["builds"]))
        sv.syncing = False
        sv.show_namespace("public")
        T.wait_for(lambda: sv.canvas.get_width() > 0 and sv.canvas.cards, "laid out")
        T.pump(0.3)
        sv.canvas.fit()
        return win
    return over_scene(app, open_view)
