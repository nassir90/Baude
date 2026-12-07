#!/usr/bin/env python3
"""The transcript scenes' scripted turns (transcript.sh): the fake claude's REPLAY turns (tests/fake_claude.py), each a
list of messages as claude sends them, with every kind of turn element in it: thoughts, a run of tool calls (a file
read, an edit, a failed command, a search), a reply with headings, lists, a table, code, a file link and a pull
request's pill; a compaction and its summary, a message from a Bot, a picture a call gave back, an MCP call, a long
table, mesh calls (a chat started, one messaged), a background task's end, an API error. Fixture names only.

    transcript_tour.py PROJECT_FOLDER OUT.json   (also writes the project's files the replies link to)
"""
import base64
import json
import os
import struct
import sys
import zlib

proj, out = sys.argv[1:3]


def png(w, h):
    """A small picture: a soft two-colour gradient, as PNG bytes."""
    rows = b""
    for y in range(h):
        rows += b"\x00" + b"".join(bytes((40 + 150 * x // w, 110 + 90 * y // h, 200 - 120 * x // w)) for x in range(w))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


loader = os.path.join(proj, "settings", "loader.py")
os.makedirs(os.path.dirname(loader), exist_ok=True)
LOADER = '''import json
import os

DEFAULTS = {"zoom": 1.0, "sidebar": True}


def load_settings(path):
    try:
        with open(path) as f:
            return {**DEFAULTS, **json.load(f)}
    except FileNotFoundError:
        return dict(DEFAULTS)
'''
with open(loader, "w") as f:
    f.write(LOADER)
os.makedirs(os.path.join(proj, "docs"), exist_ok=True)
with open(os.path.join(proj, "docs", "diagram.png"), "wb") as f:
    f.write(png(360, 200))
shot = os.path.join(proj, "docs", "window.png")
with open(shot, "wb") as f:
    f.write(png(320, 180))


def assistant(*content, mid="m"):
    return {"type": "assistant", "parent_tool_use_id": None,
            "message": {"id": mid, "model": "claude-opus-5-5", "role": "assistant", "content": list(content)}}


def call(tid, name, inp):
    return assistant({"type": "tool_use", "id": tid, "name": name, "input": inp}, mid=f"m{tid}")


def result(tid, content, error=False):
    return {"type": "user", "parent_tool_use_id": None, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "is_error": error, "content": content}]}}


def text(t, mid="mt"):
    return assistant({"type": "text", "text": t}, mid=mid)


numbered = "".join(f"{n:>6}\t{line}\n" for n, line in enumerate(LOADER.splitlines(), 1))
REPLY = """## What changed

The loader now treats a **broken** file as missing, so the app starts with its defaults:

- `load_settings()` in settings/loader.py:7 catches `json.JSONDecodeError` too
- the broken file is *kept*, not overwritten
- one test still fails: it expects the file ~~deleted~~ set aside

| Setting | Default | What it does |
|---|---|---|
| `zoom` | `1.0` | The chat's text size |
| `sidebar` | `true` | Whether the sessions list shows |

```python
def load_settings(path):
    try:
        with open(path) as f:
            return {**DEFAULTS, **json.load(f)}
    except (FileNotFoundError, json.JSONDecodeError):
        return dict(DEFAULTS)
```

The fix is in [#42](https://github.com/example/settings-app/pull/42), next to the migration in [#38](https://github.com/example/settings-app/pull/38)."""

LONG_TABLE = """| Step | What it checks | Status |
|---|---|---|
| Load | The settings file is read once and kept, and read again when another app writes it to disk | done |
| Migrate | Old keys are renamed to the new ones before anything reads them, and the file is written back | to do |
| Validate | Each value is checked against its default's type; a wrong one falls back to the default | done |

![The settings flow](docs/diagram.png)

> A broken file is set aside as `settings.json.broken`, never deleted."""

WIDE_TABLE = """## Build matrix

| Target | Architecture | Compiler | Cache key | Binary size | Artifact path | Status |
|---|---|---|---|---|---|---|
| macOS Apple Silicon | aarch64-apple-darwin | rustc 1.99.0 | darwin-arm64-v14-release | 24.8 MB | dist/baude-macos-arm64.tar.gz | ready |
| Linux Desktop GTK4 | x86_64-unknown-linux-gnu | rustc 1.99.0 | linux-x64-gtk4-v14-release | 19.2 MB | dist/baude-linux-x64-gtk.tar.gz | ready |
| Linux Desktop GPUI | x86_64-unknown-linux-gnu | rustc 1.99.0 | linux-x64-gpui-v14-release | 28.4 MB | dist/baude-linux-x64-gpui.tar.gz | ready |
| Windows Desktop | x86_64-pc-windows-msvc | rustc 1.99.0 | win-x64-gpui-v14-release | 26.1 MB | dist/baude-win-x64.zip | pending |"""

script = {
    "cards": [
        assistant({"type": "thinking", "thinking": "**Reading the loader**\n\nThe settings loader is in "
                   "settings/loader.py; I'll read it, make the change, then run the tests.", "signature": ""},
                  {"type": "text", "text": "I'll read the loader first."}, mid="m0"),
        call("t1", "Read", {"file_path": loader}),
        result("t1", numbered),
        call("t2", "Edit", {"file_path": loader,
                            "old_string": "    except FileNotFoundError:\n        return dict(DEFAULTS)",
                            "new_string": "    except (FileNotFoundError, json.JSONDecodeError):\n"
                                          "        return dict(DEFAULTS)"}),
        result("t2", f"The file {loader} has been updated successfully."),
        call("t3", "Bash", {"command": "python -m pytest -q tests/test_settings.py",
                            "description": "Run the settings tests"}),
        result("t3", "....F\n=================================== FAILURES ===================================\n"
               "______________________________ test_broken_file _______________________________\n"
               "E   AssertionError: expected the broken file set aside\n1 failed, 4 passed in 0.31s", error=True),
        call("t4", "Grep", {"pattern": "set_aside\\(", "path": "settings", "output_mode": "content"}),
        result("t4", "settings/loader.py:21:def set_aside(path):"),
        text(REPLY, mid="m5"),
    ],
    "more": [
        {"_record": {"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted",
                     "compactMetadata": {"trigger": "auto", "preTokens": 167000, "postTokens": 18400,
                                         "durationMs": 41000}, "level": "info"}},
        {"_record": {"type": "user", "isCompactSummary": True, "message": {"role": "user", "content":
            "This session is being continued from a previous conversation.\n\n**Summary:** the settings loader "
            "now treats a broken file as missing; one test still expects it set aside."
            "\n<tools-used-before-summary>Read, Edit, Bash, Grep</tools-used-before-summary>"}}},
        {"_record": {"type": "user", "message": {"role": "user", "content":
            '<baude-sender name="Juniper" kind="bot" host="studio" host_name="studio">A message from Juniper'
            '</baude-sender>\nThe release checklist has two items left: the migration note and the changelog.'}}},
        call("t6", "Read", {"file_path": shot}),
        {"type": "user", "parent_tool_use_id": None, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t6", "content": [{"type": "image", "source": {
                "type": "base64", "media_type": "image/png", "data": base64.b64encode(png(320, 180)).decode()}}]}]}},
        call("t7", "mcp__github__create_pull_request", {"title": "Treat a broken settings file as missing",
                                                        "head": "fix/broken-settings", "base": "main"}),
        result("t7", "Created pull request #42"),
        call("t10", "mcp__mesh__start_session", {"title": "Write the migration note", "host": "studio",
                                                  "model": "claude-opus-5-5",
                                                  "prompt": "Write the migration note for the settings change."}),
        result("t10", json.dumps({"session": "00000000-0000-4000-8000-0000000000a1", "host_name": "studio",
                                  "answer": "The note is in docs/migration.md."})),
        call("t11", "mcp__mesh__message_chat", {"session": "00000000-0000-4000-8000-0000000000b2",
                                                "text": "Is the changelog done?"}),
        result("t11", json.dumps({"still_working": True, "said_so_far": "Two of the three entries are written."})),
        text(LONG_TABLE, mid="m8"),
        {"_record": {"type": "user", "message": {"role": "user", "content":
            "<task-notification><task-id>b7</task-id><status>completed</status><summary>Background command "
            "\"npm run build\" completed (exit code 0)</summary></task-notification>"}}},
        {"_extra": {"isApiErrorMessage": True}, **assistant({"type": "text", "text":
            'API Error: 529 {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}'},
            mid="m9")},
    ],
    # Extra transcript items (wide table, artifact, user code block, subagent, skill, system/resumed/stopped,
    # failed message_chat, non-Bot sender): covers B-25, B-119, B-129, B-130, P97-2, P126-1, P132-1, P178-1,
    # P241-1, P248-1, P273-1, P438-1, P552-1, P602-1, P862-1, P872-1, P879-1.
    "extra": [
        {"_record": {"type": "user", "message": {"role": "user", "content":
            "Check this snippet before we publish:\n```python\nfor row in matrix:\n    assert row['status'] == 'ready'\n```"}}},
        {"_record": {"type": "system", "subtype": "informational", "content": "Resumed session from previous host", "level": "info"}},
        call("te1", "Agent", {"description": "Audit release artifacts", "subagent_type": "Explore",
                              "prompt": "Check every release artifact checksum against the manifest."}),
        result("te1", "All three desktop checksums match the signed manifest."),
        call("te2", "Skill", {"skill": "release-notes"}),
        result("te2", ""),
        call("te3", "Bash", {"command": "cargo test --workspace", "description": "Run workspace tests"}),
        result("te3", "[Request interrupted by user for tool use]", error=True),
        {"_extra": {"isApiErrorMessage": True}, **assistant({"type": "text", "text": "Request was aborted."}, mid="me_stop")},
        call("te4", "mcp__mesh__message_chat", {"session": "00000000-0000-4000-8000-0000000000c3",
                                                "text": "Are the Windows builds uploaded?"}),
        result("te4", json.dumps({"error": "Host not reachable"}), error=True),
        {"_record": {"type": "frame-link", "frameUrl": "https://claude.ai/artifacts/settings-matrix-01",
                     "title": "Settings Release Matrix"}},
        text(WIDE_TABLE + "\n\nPublished summary at https://claude.ai/artifacts/settings-matrix-01.", mid="me_wide"),
    ],
}
script["more"][-1]["message"]["model"] = "<synthetic>"
script["extra"][8]["message"]["model"] = "<synthetic>"
with open(out, "w") as f:
    json.dump(script, f)
