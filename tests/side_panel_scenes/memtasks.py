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
  hold:accept:F    the review bar's Accept (or reject) held, stopped at F of its fill
  host:gone        the Memory page's host put out of reach (deactivated, read again), then back
  open-started:N   the open run's Nth Started row clicked: the chat it started opened
"""
import os
import sys
import time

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


def memory_hold(host):
    return dict(memory_changes(host), scene=["hold:accept:0.5"])


def memory_offline(host):
    return dict(memory_shown(host), scene=["host:gone"])


def memory_empty(host):
    return {"session": bot(host, "Fern")}


# ---- tasks

def clear_tasks(host, sid):
    """Juniper's tasks taken away, for a scene to set its own (the Python scenes' go with their windows)."""
    for t in host.request({"op": "tasks", "session": sid}).get("tasks") or []:
        host.request({"op": "tasks", "session": sid, "delete": t["id"]})


def set_task(host, sid, spec, run=True):
    """A task set as spec gives it (its script with it), run once by hand and waited on: (its id, its run's id)."""
    got = host.request({"op": "tasks", "session": sid, "set": spec})
    tid = got["saved"]
    rid = None
    if run:
        rid = host.request({"op": "run_task", "session": sid, "id": tid})["run"]["id"]
        wait_run(host, sid, rid)
    return tid, rid


def wait_run(host, sid, rid, until=("done", "failed", "stopped", "skipped"), timeout=40):
    end = time.time() + timeout
    while time.time() < end:
        run = host.request({"op": "task_run", "session": sid, "run": rid})["run"]
        if run["status"] in until:
            return run
        time.sleep(0.5)
    raise RuntimeError(f"run {rid} still {run['status']}")


def tasks_scene(spec=None, asks=(), script=None):
    def setup(host):
        sid = bot(host, "Juniper")
        clear_tasks(host, sid)
        if spec is not None:
            set_task(host, sid, dict(spec, **({"script": script} if script else {})))
        return {"session": sid, "scene": list(asks)}
    return setup


VARIABLES = {"name": "Translate notes", "runtime": "python", "script": P.TASK_VARS, "variables": [
    {"name": "Translation Model", "type": "model"}, {"name": "Worker Agent Model", "type": "model"},
    {"name": "Terminal Host", "type": "terminal_host"}, {"name": "Browser Host", "type": "browser_host"},
    {"name": "Glossary", "type": "text"}],
    "bindings": {"Translation Model": {"value": "sonnet", "label": "Sonnet 5.5", "effort": "low"},
                 "Worker Agent Model": {"value": "ollama/gpt-oss:20b", "label": "GPT OSS", "effort": "low",
                                        "host": "mac-mini"},
                 "Terminal Host": {"value": "lab-mac", "label": "lab-mac"}, "Glossary": "docs/glossary.md"}}


def inline_runs(host):
    sid = bot(host, "Juniper")
    clear_tasks(host, sid)
    set_task(host, sid, {"name": "Deploy site", "runtime": "python",
                         "script": "import baudetask as task\ntask.say('deployed')\n"}, run=False)
    rids = [host.request({"op": "run_task", "session": sid, "script": body, "timeout_s": 60,
                          **({"name": name} if name else {})})["run"]["id"]
            for name, body in ((None, "raise SystemExit(3)\n"),
                               ("Check the sign-in page", "import baudetask as task\ntask.say('signed in')\n"),
                               ("Wait for the release build", "import time\ntime.sleep(50)\n"))]
    wait_run(host, sid, rids[0])
    wait_run(host, sid, rids[1])
    return {"session": sid}


SCENES = [
    Scene("memory", "memory", memory_shown, python="55v3-network-bot-memory"),
    Scene("memory-changes", "memory", memory_changes, python="55v4-network-bot-memory-changes"),
    Scene("memory-docs", "memory", docs, python="55v5-network-bot-docs"),
    Scene("memory-docs-menu", "memory", docs_menu, python="55v6-network-bot-docs-menu"),
    Scene("memory-empty", "memory", memory_empty, python="55v7-network-bot-memory-empty"),
    Scene("memory-hold", "memory", memory_hold, python="55v8-network-bot-memory-hold"),
    Scene("memory-offline", "memory", memory_offline, python="55v9-network-bot-memory-offline"),
    Scene("tasks-empty", "tasks", tasks_scene(), python="57l-tasks-empty"),
    Scene("tasks-variables-list", "tasks", tasks_scene(VARIABLES), python="57f-task-variables-list"),
    Scene("tasks-variables", "tasks", tasks_scene(VARIABLES, ["task:Translate notes"]), python="57g-task-variables"),
    Scene("tasks-bind", "tasks", tasks_scene(VARIABLES, ["task:Translate notes", "bind:Translation Model"]),
          python="57h-task-bind"),
    Scene("tasks-run-variables", "tasks", tasks_scene(VARIABLES, ["run:Translate notes"]),
          python="57i-task-variables-run"),
    Scene("tasks-run-report", "tasks", tasks_scene({"name": "Nightly benchmarks", "runtime": "python"},
                                                   ["run:Nightly benchmarks"], P.REPORT_SCRIPT),
          python="57j-task-run-report"),
    Scene("tasks-run-failed", "tasks", tasks_scene({"name": "Deploy site", "runtime": "python"},
                                                   ["run:Deploy site"], P.FAILED_SCRIPT),
          python="57k-task-run-failed"),
    Scene("tasks-page", "tasks", tasks_scene(P.TASK_PAGE, ["task:Deploy site"]), python="57m-task-page"),
    Scene("tasks-run-form", "tasks", tasks_scene(P.TASK_PAGE, ["task:Deploy site", "dialog:run"]),
          python="57n-task-run-form"),
    Scene("tasks-change", "tasks", tasks_scene(P.TASK_PAGE, ["task:Deploy site", "dialog:change"]),
          python="57o-task-change"),
    Scene("tasks-add-trigger", "tasks", tasks_scene(P.TASK_PAGE, ["task:Deploy site", "dialog:trigger"]),
          python="57p-task-add-trigger"),
    Scene("tasks-inputs", "tasks", tasks_scene(P.TASK_PAGE, ["task:Deploy site", "dialog:inputs"]),
          python="57q-task-inputs"),
    Scene("tasks-delete", "tasks", tasks_scene(P.TASK_PAGE, ["task:Deploy site", "dialog:delete"]),
          python="57r-task-delete"),
    Scene("tasks-inline", "tasks", inline_runs, python="57e-tasks-inline"),
    Scene("tasks-started", "tasks", tasks_scene({"name": "Deploy site", "runtime": "python"}, ["run:Deploy site"],
                                                P.TASK_AGENTS), python="57a-task-started-chats", settle=4),
    Scene("tasks-started-open", "tasks", tasks_scene({"name": "Deploy site", "runtime": "python"},
                                                     ["run:Deploy site", "open-started:0"], P.TASK_AGENTS),
          python="57a2-task-started-open", settle=4),
]
