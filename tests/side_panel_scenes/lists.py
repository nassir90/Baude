"""Subagents, Processes, Side questions and Artifacts (schema/ui/Subagents.panel.json, Processes.panel.json,
SideQuestions.panel.json, Artifacts.panel.json): each page's states, made through the sandboxed host with the fake
claude's prompts (tests/fake_claude.py), or a transcript written as claude keeps one and taken up by the host (adopt).

The pages' --scene asks: open:ID (a subagent's page; a process open under its line), full:ID (a process filling the
page), age:ID (finished long ago: folded into Finished), finished (Finished opened), ask:TEXT (a side question asked),
type:TEXT (typed in the ask box), collapse (every side question but the newest closed), full:N (the Nth side question,
from the top, filling the page), followup:TEXT (asked of the first side question once all are answered).
"""
import json
import os
import re

import test_baude as T
from side_panel_shots import PROJ, Scene


def settle(host, seconds):
    """seconds let go by, the host read all the while (one that stops reading is dropped)."""
    try:
        host.pump(lambda m: False, seconds, "nothing")
    except RuntimeError as e:
        if "timed out" not in str(e):
            raise


def notified(host, sid, task_id, timeout=30):
    host.seen(lambda m: m.get("op") == "claude" and m.get("session") == sid
              and (m.get("msg") or {}).get("subtype") == "task_notification"
              and (m.get("msg") or {}).get("task_id") == task_id, timeout, f"{task_id}'s end")


def answered(host, sid, timeout=60):
    """sid's turn ended (its result)."""
    host.seen(lambda m: m.get("op") == "claude" and m.get("session") == sid
              and (m.get("msg") or {}).get("type") == "result", timeout, f"{sid}'s answer")


def subagent_run(host):
    sid = host.start("SUBAGENT", wait=False)
    notified(host, sid, "ag1")
    settle(host, 1.5)  # (the turn the CLI starts itself on its end)
    return sid


def nested_run(host):
    sid = subagent_run(host)
    host.send(sid, "NESTED HOLD", wait=False)
    notified(host, sid, "ag2i")
    settle(host, 1)
    return sid


def subagents(host):
    return {"session": subagent_run(host)}


def subagent_detail(host):
    return {"session": subagent_run(host), "scene": ["open:toolu_ag1"]}


def nested(host):
    return {"session": nested_run(host)}


def finished(host):
    return {"session": nested_run(host), "scene": ["age:toolu_ag1", "finished"]}


def background_full(host):
    sid = host.start("BACKGROUND HOLD", wait=False)
    host.seen(lambda m: m.get("op") == "claude" and m.get("session") == sid
              and (m.get("msg") or {}).get("subtype") == "task_started", what="its background task")
    settle(host, 1)
    return {"session": sid, "scene": ["full:bg1"]}


def adopt(host, sid, cwd):
    """A conversation claude keeps on this machine (written as it writes them) taken up by the host: its id."""
    reply = host.request({"op": "start", "adopt": sid, "cwd": cwd, "attach": True, "answers": True})
    return reply["session"]["id"]


def projects_dir(cwd):
    d = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
    os.makedirs(d, exist_ok=True)
    return d


def write(cwd, sid, recs):
    with open(os.path.join(projects_dir(cwd), f"{sid}.jsonl"), "w") as f:
        for r in recs:
            f.write(json.dumps({"cwd": cwd, "sessionId": sid, **r}) + "\n")


LONG = [
    ("J=gen_79fd3c530feb4fd29bbb9a; D=/home/naza/projects/demo-app/.local/widget-bench/v7-smoke-2/$J; while docker "
     "exec demo-app-runner-1 test -d /var/lib/runner/$J 2>/dev/null; do docker exec demo-app-runner-1 sh -c "
     "\"cd /var/lib/runner/$J && tar cf - --exclude=node_modules workspace\" > $D/snap.tar.tmp; sleep 30; done"),
    "until [ $(docker exec demo-postgres psql -tAc 'select count(*) from installs') -ge 8 ]; do sleep 10; done",
]


def processes_long(host):
    cwd = os.path.join(PROJ, "long-procs")
    os.makedirs(cwd, exist_ok=True)
    sid = "72b72b72-0000-4000-8000-000000000072"
    recs = [{"type": "user", "uuid": "u0", "message": {"role": "user", "content": "watch the runners"}}]
    calls = [(f"lp{n}", {"command": cmd, "run_in_background": True}) for n, cmd in enumerate(LONG)]
    calls.append(("lp9", {"command": "npm run dev", "description": "Start the dev server", "run_in_background": True}))
    for n, (tid, inp) in enumerate(calls):
        out = os.path.join(T.TMP, f"{tid}.output")
        open(out, "w").close()
        recs.append({"type": "assistant", "uuid": f"a{n}", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": f"toolu_{tid}", "name": "Bash", "input": inp}]}})
        recs.append({"type": "user", "uuid": f"r{n}", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": f"toolu_{tid}",
             "content": f"Command running in background with ID: {tid}. Output is being written to: {out}"}]}})
    write(cwd, sid, recs)
    return {"session": adopt(host, sid, cwd), "scene": ["open:lp0"]}


ARTIFACTS = [("p1", "Ops Dashboard", "chart", "https://claude.ai/artifact/EXAMPLEart1fact2demo3x"),
             ("p2", "Weekly Report", "doc", "https://claude.ai/artifact/WEEKLYrep0rt"),
             ("p3", "Depot Map", "map", "https://claude.ai/artifact/DEPOTmap99")]


def artifacts(host):
    cwd = os.path.join(PROJ, "artifacts")
    os.makedirs(cwd, exist_ok=True)
    sid = "82828282-0000-4000-8000-000000000082"
    recs = [{"type": "user", "uuid": "u0", "message": {"role": "user", "content": "publish the pages"}}]
    for n, (tool, title, icon, url) in enumerate(ARTIFACTS):
        page = os.path.join(T.TMP, f"{tool}.html")
        with open(page, "w") as f:
            f.write(f"<!doctype html><title>{title}</title><body>dashboard</body>")
        recs.append({"type": "assistant", "uuid": f"a{n}", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": tool, "name": "Artifact",
             "input": {"file_path": page, "icon": icon, "description": "Day's jobs, runs and numbers"}}]}})
        recs.append({"type": "user", "uuid": f"r{n}", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tool,
             "content": f'Published {page} at {url} (Version 2, version id 1-a) Icon: "{icon}".'}]}})
    write(cwd, sid, recs)
    return {"session": adopt(host, sid, cwd)}


def background_tail(host):
    cwd = os.path.join(PROJ, "bg-tail")
    os.makedirs(cwd, exist_ok=True)
    sid = "abababab-0000-4000-8000-0000000000aa"
    T.write_bg_session(cwd, sid, live=True)
    return {"session": adopt(host, sid, cwd), "scene": ["open:ta1"]}


def chat(host):
    sid = host.start("SUBAGENT", wait=False)
    answered(host, sid)
    settle(host, 1)
    return sid


def btw_two(host):
    return {"session": chat(host), "scene": ["ask:what does make do here?", "ask:is the build cached?",
                                             "followup:and how long does it take?"], "args": []}


def btw_new(host):
    return {"session": chat(host), "scene": ["ask:what does make do here?", "type:is the build cached?"]}


THREE = ["ask:what does make do here?", "ask:is the build cached?", "ask:which tests are slow?"]


def btw_rows(host):
    return {"session": chat(host), "scene": THREE + ["collapse"]}


def btw_full(host):
    return {"session": chat(host), "scene": THREE + ["full:1"]}


def btw_empty(host):
    return {"session": chat(host)}


SCENES = [
    Scene("subagents", "agents", subagents, python="73-panel-subagents"),
    Scene("subagent-detail", "agents", subagent_detail, python="74-panel-subagent-detail", settle=2.5),
    Scene("subagents-nested", "agents", nested, python="74b-panel-nested-subagents"),
    Scene("subagents-finished", "agents", finished, python="74d-panel-finished"),
    Scene("subagent-tail", "agents", background_tail, python="76-tail-background-tasks", settle=2.5),
    Scene("processes-long", "processes", processes_long, python="72b-panel-processes-long"),
    Scene("process-full", "processes", background_full, python="72c-panel-process-full"),
    Scene("btw-two", "btw", btw_two, python="75-side-questions", settle=4),
    Scene("btw-new", "btw", btw_new, python="75b-side-question-new", settle=3),
    Scene("btw-rows", "btw", btw_rows, python="75c-side-questions-rows", settle=3),
    Scene("btw-full", "btw", btw_full, python="75d-side-question-full", settle=3),
    Scene("btw-empty", "btw", btw_empty, python="75e-side-questions-empty"),
    Scene("artifacts", "artifacts", artifacts, python="82-panel-artifacts"),
]
