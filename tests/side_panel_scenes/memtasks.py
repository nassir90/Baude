"""A Bot's Memory and Tasks pages (schema/ui/Memory.panel.json, Tasks.panel.json): each scene the Rust side of a Python
one in tests/scenes_panels.py, made through the sandboxed host's wire (memory, bot_docs, tasks, run_task) as those make
it on lab-mac's in-process host.

What the pages are asked (--scene):
  pages            the Memory page's list of pages opened
  pick:PAGE        a doc page shown (Work:Plans)
  crumb-menu:N     the Nth breadcrumb's menu opened (0: docs)
  task:NAME        a task's page opened
  run:NAME         a task's latest run opened (its page)
  bind:VARIABLE    the Bind dialog of the open task's variable
  dialog:KIND      a task dialog: change, inputs, trigger, run, delete
"""
import os
import sys

from side_panel_shots import Scene

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import scenes_panels as P  # noqa: E402  (its pages' words, as the Python scenes write them)

BOTS = {}


def bot(host, name):
    """A Bot on the sandboxed host, its chat started as lab-mac's was (Juniper: the release notes; Fern: the roadmap)."""
    if name not in BOTS:
        prompt = {"Juniper": "Write the release notes for 2.4", "Fern": "Plan the Q1 roadmap"}[name]
        sid = host.start(prompt, wait=False)
        host.request({"op": "bot", "session": sid, "bot": {"name": name}})  # (made a Bot, as frame.py's is)
        BOTS[name] = sid
    return BOTS[name]


def accept_docs(host, sid, pages):
    """Each page written, and taken as the person's own (its change accepted), as the Python scene marks them seen."""
    for path, text in pages.items():
        host.request({"op": "bot_docs", "session": sid, "action": "write", "path": path, "text": text})
        got = host.request({"op": "bot_docs", "session": sid, "action": "read", "path": path, "review": True})
        if got.get("revision") and (got.get("change") or got.get("seen") != text):
            host.request({"op": "bot_docs", "session": sid, "action": "review", "path": path, "text": text,
                          "seen": text, "revision": got["revision"], "decision": True})


def memory(host, sid, now, seen):
    host.request({"op": "memory", "session": sid, "text": now, "seen": seen})


def memory_shown(host):
    sid = bot(host, "Juniper")
    memory(host, sid, P.MEMORY_SEEN, P.MEMORY_SEEN)
    return {"session": sid}


def memory_changes(host):
    sid = bot(host, "Juniper")
    memory(host, sid, P.MEMORY_NOW, P.MEMORY_SEEN)
    return {"session": sid}


def docs(host):
    sid = bot(host, "Juniper")
    accept_docs(host, sid, P.DOC_PAGES)
    memory(host, sid, P.MEMORY_SEEN, P.MEMORY_SEEN)
    return {"session": sid, "scene": ["pages", "pick:Work:Plans"]}


def docs_menu(host):
    sid = bot(host, "Juniper")
    accept_docs(host, sid, P.DOC_PAGES)
    memory(host, sid, P.MEMORY_SEEN, P.MEMORY_SEEN)
    return {"session": sid, "scene": ["crumb-menu:0"]}


def memory_empty(host):
    return {"session": bot(host, "Fern")}


SCENES = [
    Scene("memory", "memory", memory_shown, python="55v3-network-bot-memory"),
    Scene("memory-changes", "memory", memory_changes, python="55v4-network-bot-memory-changes"),
    Scene("memory-docs", "memory", docs, python="55v5-network-bot-docs"),
    Scene("memory-docs-menu", "memory", docs_menu, python="55v6-network-bot-docs-menu"),
    Scene("memory-empty", "memory", memory_empty, python="55v7-network-bot-memory-empty"),
]
