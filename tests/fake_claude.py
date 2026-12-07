#!/usr/bin/env python3
"""Stand-in for `claude -p --input-format stream-json ...` used by the tests.

Speaks just enough of the stream-json protocol: answers `initialize` with
commands, models and the permission mode, and replays one scripted turn per user message (thinking,
streamed markdown, a Bash tool call that needs permission, the tool result,
a closing message and a `result`). Every line it receives is appended to
$FAKE_CLAUDE_LOG, plus a START line with its cwd and argv. Its stdin is read as it
comes (INBOX), so a turn can take a message sent while it runs, as claude does (steps).
"""
import json
import queue
import re
import os
import subprocess
import sys
import tempfile
import threading
import time
import uuid

SESSION = "fake-session-0001"
COMMANDS = [
    {"name": "debug", "description": "Enable debug logging", "argumentHint": "[issue]", "builtin": True},
    {"name": "deep-research", "description": "Fan-out web research", "argumentHint": "", "builtin": True},
    {"name": "design", "description": "Make a new Design artifact", "argumentHint": "[what]", "builtin": True},
    {"name": "clear", "description": "Clear conversation", "argumentHint": "", "builtin": True},
    {"name": "compact", "description": "Compact conversation", "argumentHint": "", "builtin": True},
    {"name": "code-review", "description": "Review the current diff", "argumentHint": "", "builtin": False},
]

LEVELS = ["low", "medium", "high", "xhigh", "max"]
MODELS = [
    {"value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)",
     "supportsEffort": True, "supportedEffortLevels": LEVELS, "supportsFastMode": True},
    {"value": "opus", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5",
     "supportsEffort": True, "supportedEffortLevels": LEVELS, "supportsFastMode": True},
    {"value": "sonnet", "resolvedModel": "claude-sonnet-5-5", "displayName": "Sonnet 5.5",
     "supportsEffort": True, "supportedEffortLevels": LEVELS[:4]},
    {"value": "claude-haiku-4-5", "resolvedModel": "claude-haiku-4-5", "displayName": "Haiku 4.5"},
]
NO_EFFORT = {"claude-haiku-4-5"}

state = {"model": "opus", "effort": None, "messages": 0}


def arg(flag):
    return sys.argv[sys.argv.index(flag) + 1] if flag in sys.argv else None


if os.environ.get("FAKE_CLAUDE_SESSION_IDS"):  # (opt in: the id it's given, as claude has it; baude-server's)
    SESSION = arg("--session-id") or arg("--resume") or SESSION
    if "--fork-session" in sys.argv and arg("--resume"):  # (a fork: an id of its own, the conversation copied into it)
        SESSION = str(uuid.uuid4())
        FORKED_FROM = arg("--resume")
SAID = {"text": "", "thinking": ""}  # (streamed since the last message: keep() writes it with the next)


def fork_transcript():
    """A fork's transcript begins as a copy of the one it was forked from, as claude's does (FAKE_CLAUDE_TRANSCRIPTS)."""
    folder = kept_in()
    source = os.path.join(folder or "", f"{globals().get('FORKED_FROM')}.jsonl")
    if folder and globals().get("FORKED_FROM") and os.path.exists(source):
        with open(source) as f, open(os.path.join(folder, f"{SESSION}.jsonl"), "a") as out:
            out.write(f.read())


def kept_in():
    """FAKE_CLAUDE_TRANSCRIPTS=1: where transcripts are kept as claude keeps them, in $CLAUDE_CONFIG_DIR (only there:
    never the real ~/.claude); None if they aren't."""
    root = os.environ.get("CLAUDE_CONFIG_DIR")
    if not (os.environ.get("FAKE_CLAUDE_TRANSCRIPTS") and root):
        return None
    return os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", os.getcwd()))


AGENTS = {}  # an Agent call's tool_use_id -> its agent's id (what its own transcript's named by)


def stamp(at):
    """A transcript record's timestamp, as claude writes them (milliseconds, UTC)."""
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(at)) + f".{int(at * 1000) % 1000:03d}Z"


AGENT_START = {}  # an Agent call's tool_use_id -> when its agent was started (its prompt kept)


def agent_said(tool, usage):
    """What an agent's last reply is kept with, as claude keeps it: its usage (total_tokens, split as the API reports
    them) in the message, and the time its report says it took after its start: {"usage", "_keep"}."""
    total = usage["total_tokens"]
    split = {"input_tokens": total // 2, "output_tokens": total // 20}
    split["cache_read_input_tokens"] = total - split["input_tokens"] - split["output_tokens"]
    at = AGENT_START.get(tool, time.time()) + usage["duration_ms"] / 1000
    return {"usage": split, "_keep": {"timestamp": stamp(at)}}


def keep(kind, message, agent=None, **extra):
    """A message kept in the transcript (kept_in); a subagent's in its own, beside it (agent: the Agent call's id)."""
    folder = kept_in()
    if folder is None:
        return
    if kind == "assistant" and agent is None:  # (what was streamed is the main chat's)
        content = list(message.get("content") or [])
        if SAID["text"] and not any(c.get("type") == "text" for c in content):
            content.insert(0, {"type": "text", "text": SAID["text"]})
        if SAID["thinking"] and not any(c.get("type") == "thinking" for c in content):
            content.insert(0, {"type": "thinking", "thinking": SAID["thinking"], "signature": ""})
        message = {**message, "content": content}
        SAID.update(text="", thinking="")
    path = os.path.join(folder, f"{SESSION}.jsonl")
    if agent is not None:
        path = os.path.join(folder, SESSION, "subagents", f"agent-{AGENTS.get(agent, agent)}.jsonl")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    rec = {"parentUuid": None, "isSidechain": agent is not None, "type": kind, "uuid": str(uuid.uuid4()),
           "timestamp": stamp(time.time()), "sessionId": SESSION,
           "cwd": os.getcwd(), "entrypoint": "sdk-cli", **extra, "message": message}
    with open(path, "a") as f:
        f.write(json.dumps(rec) + "\n")


def keep_agent(tool, tid, kind, prompt):
    """An agent started (kept_in): its meta.json, naming the call that started it, and its prompt, first in its
    transcript."""
    AGENTS[tool] = tid
    AGENT_START[tool] = time.time()
    folder = kept_in()
    if folder is None:
        return
    folder = os.path.join(folder, SESSION, "subagents")
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, f"agent-{tid}.meta.json"), "w") as f:
        json.dump({"agentType": kind, "toolUseId": tool}, f)
    keep("user", {"role": "user", "content": prompt}, agent=tool)


def launched(tid):
    """What an Agent call run in the background returns (claude names the agent, when it keeps its transcript)."""
    return "Async agent launched successfully." + (f"\nagentId: {tid} (internal ID)" if kept_in() else "")


def system_prompt():
    """--system-prompt, or the prompt of the agent --agent names (from --agents)."""
    if arg("--agent") and arg("--agents"):
        return (json.loads(arg("--agents")).get(arg("--agent")) or {}).get("prompt") or ""
    return arg("--system-prompt") or ""


def context_usage():
    used = 24000 + 1500 * state["messages"]
    return {"categories": [{"name": "System prompt", "tokens": 3000, "kind": "used"},
                           {"name": "System tools", "tokens": 17000, "kind": "used"},
                           {"name": "Messages", "tokens": used - 20000, "kind": "used"},
                           {"name": "Free space", "tokens": 200000 - used, "kind": "free"}],
            "totalTokens": used, "maxTokens": 200000, "percentage": round(100 * used / 200000)}


def control_reply(req):
    sub = req.get("subtype")
    if sub == "initialize":
        return {"commands": COMMANDS, "models": MODELS, "current_permission_mode": start_mode()}
    if sub == "set_model":
        state["model"] = req.get("model") or "opus"
        if state["model"] in NO_EFFORT:
            state["effort"] = None
    if sub == "apply_flag_settings" and "effortLevel" in (req.get("settings") or {}):
        state["effort"] = req["settings"]["effortLevel"]
    if sub == "get_settings":
        return {"applied": {"model": state["model"], "effort": state["effort"]}}
    if sub == "get_context_usage":
        return context_usage()
    if sub == "background_tasks":
        return move_to_background(req.get("tool_use_id"))
    if sub == "rename_session" and (folder := kept_in()) is not None:  # (written in the transcript, then answered)
        with open(os.path.join(folder, f"{SESSION}.jsonl"), "a") as f:
            f.write(json.dumps({"type": "custom-title", "customTitle": req.get("title"), "sessionId": SESSION}) + "\n")
    return {}

log = open(os.environ.get("FAKE_CLAUDE_LOG", os.devnull), "a")


def start_mode():
    a = sys.argv
    m = a[a.index("--permission-mode") + 1] if "--permission-mode" in a else "default"
    return "default" if m == "manual" else m


def can_bypass():
    """As claude: Bypass permissions is switched to later only if it was started in it, or with it on offer."""
    return start_mode() == "bypassPermissions" or any(
        f in sys.argv for f in ("--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"))


def record(line):
    log.write(line.rstrip("\n") + "\n")
    log.flush()


OUT_LOCK = threading.Lock()  # background tasks write from timer threads


def limited():
    """When the five-hour limit refusing every turn resets (FAKE_CLAUDE_RESETS_AT, seconds since 1970, with
    FAKE_CLAUDE_FIVE_HOUR 1 or more), while it's still to come; else None."""
    at = float(os.environ.get("FAKE_CLAUDE_RESETS_AT") or 0)
    return int(at) if float(os.environ.get("FAKE_CLAUDE_FIVE_HOUR") or 0) >= 1 and time.time() < at else None


def rate_limit_event():
    """What claude says of its account's limits as a request's answer's headers say them (once per turn here, before
    its result): utilization a fraction, resetsAt in seconds since 1970; FAKE_CLAUDE_FIVE_HOUR, the five-hour
    window's (1 or more: used up, extra usage billed; with FAKE_CLAUDE_RESETS_AT, refused till then, and fresh after)."""
    now = int(time.time())
    used = float(os.environ.get("FAKE_CLAUDE_FIVE_HOUR") or 0.42)
    if os.environ.get("FAKE_CLAUDE_RESETS_AT"):
        refused = limited()
        resets, used = (refused, used) if refused else (now + 5 * 3600, 0.01)
        return {"type": "rate_limit_event", "rate_limit_info": {
            "status": "rejected" if refused else "allowed", "resetsAt": resets, "rateLimitType": "five_hour",
            "utilization": used, "overageStatus": "rejected", "overageDisabledReason": "org_level_disabled",
            "isUsingOverage": False}, "uuid": str(uuid.uuid4()), "session_id": SESSION}
    return {"type": "rate_limit_event", "rate_limit_info": {
        "status": "allowed", "resetsAt": now + 3 * 3600, "rateLimitType": "five_hour", "utilization": used,
        "unifiedWindows": {"five_hour": {"utilization": used, "resetsAt": now + 3 * 3600, "status": "allowed"},
                           "seven_day": {"utilization": 0.17, "resetsAt": now + 4 * 86400, "status": "allowed"}},
        "overageStatus": "allowed" if used >= 1 else "rejected", "isUsingOverage": used >= 1}, "uuid": str(uuid.uuid4()), "session_id": SESSION}


def out(obj, delay=0.005):
    kept = obj.pop("_keep", {})  # (what its transcript record has besides: agent_said's timestamp)
    with OUT_LOCK:
        if obj.get("type") == "result":
            print(json.dumps(rate_limit_event()), flush=True)
        print(json.dumps(obj), flush=True)
        kind, ev = obj.get("type"), obj.get("event") or {}
        if kind == "stream_event" and ev.get("type") == "content_block_delta":
            d = ev.get("delta") or {}
            SAID["text"] += d.get("text") or ""
            SAID["thinking"] += d.get("thinking") or ""
        elif kind in ("assistant", "user"):
            keep(kind, obj["message"], agent=obj.get("parent_tool_use_id"), **kept)
        elif kind == "result" and SAID["text"]:
            keep("assistant", {"role": "assistant", "model": "fake", "content": []})
    time.sleep(delay)


def stream(ev):
    out({"type": "stream_event", "event": ev, "parent_tool_use_id": None, "session_id": SESSION})


def turn(n):
    mid = f"msg{n}a"
    stream({"type": "message_start", "message": {"id": mid}})
    stream({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}})
    stream({"type": "content_block_delta", "index": 0,
            "delta": {"type": "thinking_delta", "thinking": "The user wants a file listing."}})
    stream({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}})
    for chunk in ["## Plan\n", "I'll **list** the files ", "with `ls`:\n", "```bash\nls -la\n```\n"]:
        stream({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": chunk}})
    tid = f"tool{n}"
    stream({"type": "content_block_start", "index": 2,
            "content_block": {"type": "tool_use", "id": tid, "name": "Bash", "input": {}}})
    for c in ['{"comm', 'and": "ls -la"}']:
        stream({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": c}})
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION,
         "message": {"id": mid, "model": "fake", "role": "assistant",
                     "content": [{"type": "tool_use", "id": tid, "name": "Bash", "input": {"command": "ls -la"}}]}})
    out({"type": "control_request", "request_id": f"perm{n}",
         "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls -la"},
                     "tool_use_id": tid}})
    while True:  # wait for the permission answer (ignore anything else)
        line = next_line()
        if not line:
            sys.exit(0)
        record(line)
        msg = json.loads(line)
        if msg.get("type") == "control_response" and msg["response"].get("request_id") == f"perm{n}":
            break
    allowed = msg["response"]["response"].get("behavior") == "allow"
    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "is_error": not allowed,
         "content": "total 8\nbaude.py" if allowed else "Permission denied by user"}]}})
    stream({"type": "message_start", "message": {"id": f"msg{n}b"}})
    stream({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})
    stream({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": "Done, one file." if allowed else "OK, skipped it."}})
    out({"type": "result", "subtype": "success", "is_error": False, "session_id": SESSION,
         "result": "Done, one file." if allowed else "OK, skipped it.",
         "total_cost_usd": 0.0125, "num_turns": 2, "duration_ms": 1500,
         "usage": {"input_tokens": 1000, "output_tokens": 50}})


TASKS = {}  # task_id -> {"timer": Timer, "tool_use_id": ...}


QUESTIONS = [
    {"question": "Where should each app's category be stored?", "header": "Store", "multiSelect": False, "options": [
        {"label": "Org setting (Recommended)", "description": "Next to the org's default dock; admins assign them."},
        {"label": "Client only", "description": "A constant for built-in apps; everything else under Other."},
        {"label": "Inferred at install", "description": "A model call picks one from the name and description."}]},
    {"question": "Which sections should fold?", "header": "Folding", "multiSelect": True, "options": [
        {"label": "Docked", "description": "The apps pinned to the dock."},
        {"label": "Uncategorised", "description": "Apps with no category."}]}]


def ask_question(n):
    """QUESTION: claude's AskUserQuestion, asked as a permission; the answers it's sent back, said."""
    tid, rid = f"ask{n}", f"perm{n}"
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION,
         "message": {"id": f"msg{n}", "model": "fake", "role": "assistant", "content": [
             {"type": "tool_use", "id": tid, "name": "AskUserQuestion", "input": {"questions": QUESTIONS}}]}})
    out({"type": "control_request", "request_id": rid, "request": {
        "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": QUESTIONS},
        "tool_use_id": tid}})
    while True:
        line = next_line()
        if not line:
            sys.exit(0)
        record(line)
        msg = json.loads(line)
        if msg.get("type") == "control_response" and msg["response"].get("request_id") == rid:
            break
    r = msg["response"]["response"]
    answers = (r.get("updatedInput") or {}).get("answers") or {}
    said = "User has answered your questions: " + ", ".join(f'"{q}"="{a}"' for q, a in answers.items()) + \
        ". You can now continue with the user's answers in mind." if r.get("behavior") == "allow" else r.get("message")
    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "is_error": r.get("behavior") != "allow", "content": said}]}})
    say("Going with " + "; ".join(answers.values()) + "." if answers else "Carrying on without answers.", f"msg{n}b")
    result("asked")


def system(subtype, **kw):
    out({"type": "system", "subtype": subtype, "session_id": SESSION, **kw})


def say(text, mid):
    """A complete streamed assistant text message."""
    stream({"type": "message_start", "message": {"id": mid}})
    stream({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})
    stream({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}})
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION,
         "message": {"id": mid, "model": "fake", "role": "assistant", "content": [{"type": "text", "text": text}]}})


def result(text):
    out({"type": "result", "subtype": "success", "is_error": False, "session_id": SESSION, "result": text,
         "total_cost_usd": 0.001, "num_turns": 1, "duration_ms": 300, "usage": {"input_tokens": 10, "output_tokens": 5}})


def task_answer(n, text):
    """A task's script asking its Bot (baudelib/tasks.py), answered with mcp__mesh__answer_task: a form's fields
    filled (the last of a choice's choices, 7, true, "filled"), or, with no form, a line saying it looked; an ask that
    says SKIP THE TOOL answered in text only, till it's reminded (answered FAKE_REMINDED_S seconds after). A failure handed over by the host whose log says
    HEAL ME, healed: the task's script set to one that asks the Bot once and ends well (mcp__mesh__set_task), and run
    again (mcp__mesh__run_task, not waited for); any other a line saying it looked."""
    healing = re.search(r"^\| task \| ([A-Za-z0-9_-]+) \|$", text, re.M) if "HEAL ME" in text else None
    run = re.search(r"^\| run \| ([A-Za-z0-9_-]+) \|$", text, re.M) or re.search(r"answered run ([A-Za-z0-9_-]+)", text)
    asked = os.path.join(tempfile.gettempdir(), f"fake-claude-ask-{run[1]}") if run else None
    if run and "answer_task tool" in text and "You haven't answered" not in text:
        with open(asked, "w") as f:
            f.write(text)
    if healing:
        tid = healing[1]
        mcp_tool("mesh", "set_task", {"id": tid, "script": 'import baudetask as task\n'
                                                           'task.say("healed:", task.ask("Healed. Fine now?"))\n'})
        mcp_tool("mesh", "run_task", {"id": tid})
        answer = "Healed: fixed its script and ran it again."
    elif "answer_task tool" in text and run and ("SKIP THE TOOL" not in text or "You haven't answered" in text):
        if "You haven't answered" in text:  # (FAKE_REMINDED_S: a while before it answers a reminder, as a scene wants)
            time.sleep(float(os.environ.get("FAKE_REMINDED_S") or 0))
        if "You haven't answered" in text and os.path.exists(asked):  # (a reminder's fields: its ask's)
            with open(asked) as f:
                text = f.read()
        values = {}
        for m in re.finditer(r"^- ([A-Za-z_][A-Za-z0-9_]*): (.*)$", text, re.M):
            kind = m[2]
            values[m[1]] = json.loads(re.findall(r'"(?:[^"\\]|\\.)*"', kind)[-1]) if kind.startswith("one of") \
                else 7 if kind.startswith("a number") else True if kind.startswith("true") else "filled"
        args = {"run": run[1], **({"answer": values} if values else
                                  {"text": "Looked into it: the script's fine, the input wasn't."})}
        tid = f"toolu_answer{n}"
        out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
            "id": f"msg{n}t", "model": "fake", "role": "assistant", "content": [
                {"type": "tool_use", "id": tid, "name": "mcp__mesh__answer_task", "input": args}]}})
        said = mcp_tool("mesh", "answer_task", args)
        out({"type": "user", "parent_tool_use_id": None, "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "content": said}]}})
        answer = "Answered it with the tool."
    elif "answer_task tool" in text:
        answer = "Here's my answer, in words only."
    elif "task finished" in text:
        answer = "Noted."
    else:
        answer = "Looked into it: the script's fine, the input wasn't."
    say(answer, f"task{n}")
    result(answer)


def linger(n, slow):
    """"LINGER": a turn that takes a while (FAKE_LINGER_S seconds, 6 by default), and its session's plain messages
    after it each answered at once in a line."""
    state["linger"] = True
    if slow:
        say("Going through the notes now.", f"linger{n}a")
        time.sleep(float(os.environ.get("FAKE_LINGER_S", "6")))
    say("Done." if slow else "On it: done.", f"linger{n}")
    result("done")


EXPIRED = ("Failed to authenticate: this login reached its time limit and cannot be renewed. Run `claude auth login` "
           "to sign in again, or use `claude setup-token` and set CLAUDE_CODE_OAUTH_TOKEN for unattended jobs")


def refused(n):
    """A turn the five-hour limit refuses, as claude says it (limited): its rate_limit_event rejected, the message
    it writes in place of a reply, and the turn's error."""
    at = time.localtime(limited())
    said = f"You've hit your 5-hour limit · resets {time.strftime('%I:%M', at).lstrip('0')}" \
           f"{time.strftime('%p', at).lower()} (Europe/Dublin)"
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "error": "rate_limit",
         "message": {"id": f"limit{n}", "model": "<synthetic>", "role": "assistant",
                     "content": [{"type": "text", "text": said}]}})
    out({"type": "result", "subtype": "success", "is_error": True, "session_id": SESSION, "result": said,
         "total_cost_usd": 0, "num_turns": 1, "duration_ms": 90, "usage": {"input_tokens": 0, "output_tokens": 0}})


def expired(n):
    """A turn whose sign-in has run out, as claude says it (the message it writes in place of a reply, and the turn's
    error), unless `claude auth login` (auth) has signed in since: then a short answer."""
    if os.path.exists(os.path.join(tempfile.gettempdir(), f"fake-claude-auth-{os.getuid()}")):
        say("Signed in again: carrying on.", f"expired{n}")
        return result("Signed in again: carrying on.")
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "error": "authentication_failed",
         "message": {"id": f"expired{n}", "model": "<synthetic>", "role": "assistant",
                     "content": [{"type": "text", "text": EXPIRED}]}})
    out({"type": "result", "subtype": "success", "is_error": True, "session_id": SESSION, "result": EXPIRED,
         "total_cost_usd": 0, "num_turns": 1, "duration_ms": 120, "usage": {"input_tokens": 0, "output_tokens": 0}})


def finish_task(tid, status="completed", summary=None):
    t = TASKS.pop(tid, None)
    if t is None:
        return
    system("task_updated", task_id=tid, patch={"status": status})
    system("task_notification", task_id=tid, tool_use_id=t["tool_use_id"], status=status,
           output_file=t["output_file"], summary=summary or t["summary"], message=summary or t["summary"],
           usage=t.get("usage"))
    keep("user", {"role": "user", "content": f"<task-notification>\n<task-id>{tid}</task-id>\n<tool-use-id>"
                  f"{t['tool_use_id']}</tool-use-id>\n<output-file>{t['output_file']}</output-file>\n<status>{status}"
                  f"</status>\n<summary>{summary or t['summary']}</summary>\n</task-notification>"},
         origin={"kind": "task-notification"})
    system("background_tasks_changed", tasks=[{"task_id": k, "task_type": v["type"]} for k, v in TASKS.items()])
    if status == "completed":  # like the real CLI: a new turn starts by itself
        system("status", status="requesting")
        say(t["followup"], f"follow-{tid}")
        result(t["followup"])


def background_command(n, delay):
    """Bash with run_in_background: the result only says it started; it finishes later."""
    tid, tool = f"bg{n}", f"toolu_bg{n}"
    out_file = os.path.join(tempfile.gettempdir(), f"fake-claude-{os.getpid()}-{tid}.output")
    with open(out_file, "w") as f:
        f.write("building…\n")
    cmd = {"command": "sleep 2; make build", "description": "Build in the background", "run_in_background": True}
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"m{tid}", "model": "fake", "role": "assistant",
        "content": [{"type": "tool_use", "id": tool, "name": "Bash", "input": cmd}]}})
    TASKS[tid] = {"tool_use_id": tool, "type": "local_bash", "output_file": out_file,
                  "summary": 'Background command "Build in the background" completed (exit code 0)',
                  "followup": "The build finished: **BUILD OK**."}
    system("task_started", task_id=tid, tool_use_id=tool, description=cmd["description"],
           task_type="local_bash", is_backgrounded=True)
    system("background_tasks_changed", tasks=[{"task_id": tid, "task_type": "local_bash"}])
    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tool, "content":
         f"Command running in background with ID: {tid}. Output is being written to: {out_file}"}]}})
    say("Started the build in the background.", f"s{tid}")
    result("started")

    def done():
        with open(out_file, "a") as f:
            f.write("compiling 12 files\nBUILD OK\n")
        finish_task(tid)
    if delay is not None:
        TASKS[tid]["timer"] = threading.Timer(delay, done)
        TASKS[tid]["timer"].start()


def long_command(n):
    """"LONGRUN": a Bash call that runs (task_started, in the foreground) until it's moved to the background
    (background_tasks) or the turn's interrupted."""
    tid, tool = f"fg{n}", f"toolu_fg{n}"
    out_file = os.path.join(tempfile.gettempdir(), f"fake-claude-{os.getpid()}-{tid}.output")
    with open(out_file, "w") as f:
        f.write("running the test suite…\n")
    cmd = {"command": "pytest tests/ -x", "description": "Run the test suite"}
    say("Running the whole test suite.", f"pre{tid}")
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"m{tid}", "model": "fake", "role": "assistant",
        "content": [{"type": "tool_use", "id": tool, "name": "Bash", "input": cmd}]}})
    TASKS[tid] = {"tool_use_id": tool, "type": "local_bash", "output_file": out_file, "foreground": True,
                  "summary": 'Background command "Run the test suite" completed (exit code 0)',
                  "followup": "The test suite finished: **412 passed**."}
    system("task_started", task_id=tid, tool_use_id=tool, description=cmd["description"], task_type="local_bash",
           is_backgrounded=False)
    state["open_turn"] = n


def move_to_background(tool_use_id):
    """background_tasks, as claude 2.1 answers it: each foreground call (or the one tool_use_id names) moved to the
    background, its result saying so, and the turn going on; {backgrounded} only when one was named."""
    moved = [tid for tid, t in TASKS.items() if t.get("foreground") and tool_use_id in (None, t["tool_use_id"])]

    def go():
        for tid in moved:
            t = TASKS[tid]
            t["foreground"] = False
            system("task_updated", task_id=tid, patch={"is_backgrounded": True})
            out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": t["tool_use_id"], "content":
                 f"Command was manually backgrounded by user with ID: {tid}. Output is being written to: "
                 f"{t['output_file']}"}]}})
            t["timer"] = threading.Timer(float(os.environ.get("FAKE_MOVED_S") or 1.5), finish_task, (tid,))
            t["timer"].start()
        if state.get("took"):  # (sent while it ran: taken in now the turn goes on)
            say(f"Also doing what you sent: {state.pop('took')[-1]}", f"took{moved[0]}")
        say("The suite's running in the background; I'll pick it up when it ends.", f"moved{moved[0]}")
        state.pop("open_turn", None)
        result("moved")
    if moved:
        threading.Timer(0.05, go).start()
    return {} if tool_use_id is None else {"backgrounded": bool(moved) or tool_use_id in state.get("fg_calls", ())}


def interrupted():
    """An interrupt, as claude 2.1's takes it: a turn still open ends, stopped (error_during_execution); and its
    background subagents are swept (killed, agents_killed) unless initialize declared perTaskStopAffordance."""
    if not state.get("spares_tasks"):
        swept = [tid for tid, t in TASKS.items() if t["type"] == "local_agent"]
        for tid in swept:
            if TASKS[tid].get("timer"):
                TASKS[tid]["timer"].cancel()
            finish_task(tid, "killed", "Stopped by the interrupt")
        if swept:
            system("agents_killed")
    state.pop("took", None)
    if state.pop("open_turn", None) is not None:
        out({"type": "result", "subtype": "error_during_execution", "is_error": True, "session_id": SESSION,
             "total_cost_usd": 0.001, "num_turns": 1, "duration_ms": 300, "usage": {"input_tokens": 10,
                                                                                    "output_tokens": 5}})


def events(n):
    """Claude Code's own events in a turn, as claude 2.1 sends them: a commit and a push it saw (vcs_state_changed), a
    commit in another folder, background agents stopped, a notification, a warning, and events a chat says nothing of
    (a warning with no message, an info, one no app knows)."""
    system("vcs_state_changed", kind="commit", branch="fix/login-timeout", cwd=os.getcwd())
    system("vcs_state_changed", kind="push", branch="fix/login-timeout", cwd=os.getcwd())
    system("vcs_state_changed", kind="commit", branch="docs/readme", cwd=os.path.join(os.getcwd(), "docs-tree"))
    system("agents_killed")
    system("notification", key="fast-mode", text="Fast mode is off until 5pm", priority="high", color="warning")
    system("permission_retry", content="Retrying Bash with the permission you gave", level="warning")
    system("instruction_size_warning", content="", level="warning")
    system("hook_progress", content="Running the pre-commit hook", level="info")
    system("made_up_event")
    say("Committed the fix and pushed the branch.", f"ev{n}")
    result("events")


def subagent(n, delay, open_turn=False):
    """An Agent call: runs as a background task, forwards its own messages, then reports. open_turn ("OPEN"): the
    turn goes on after it (no result) until it's interrupted."""
    tid, tool = f"ag{n}", f"toolu_ag{n}"
    inp = {"description": "Survey the tests", "subagent_type": "Explore",
           "prompt": "Count the test functions in `tests/test_baude.py`."}
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"m{tid}", "model": "fake", "role": "assistant",
        "content": [{"type": "tool_use", "id": tool, "name": "Agent", "input": inp}]}})
    TASKS[tid] = {"tool_use_id": tool, "type": "local_agent", "output_file": "/dev/null",
                  "summary": "There are **28** test functions.", "followup": "The subagent counted 28 tests.",
                  "usage": {"total_tokens": 18000, "tool_uses": 1, "duration_ms": 900}}
    keep_agent(tool, tid, "Explore", inp["prompt"])
    system("task_started", task_id=tid, tool_use_id=tool, description=inp["description"],
           subagent_type="Explore", task_type="local_agent", is_backgrounded=True, prompt=inp["prompt"])
    system("background_tasks_changed", tasks=[{"task_id": tid, "task_type": "local_agent"}])
    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tool, "content": [{"type": "text", "text": launched(tid)}]}]}})
    say("A subagent is surveying the tests.", f"s{tid}")
    if open_turn:
        state["open_turn"] = n
    else:
        result("launched")

    def work():
        def sub(content, last=False):
            msg = {"id": f"sub{tid}{len(content)}", "model": "fake", "role": "assistant", "content": content}
            kept = agent_said(tool, TASKS[tid]["usage"]) if last else {}
            if kept:
                msg["usage"] = kept["usage"]
            out({"type": "assistant", "parent_tool_use_id": tool, "session_id": SESSION, "message": msg,
                 **({"_keep": kept["_keep"]} if kept else {})})
        sub([{"type": "tool_use", "id": f"{tool}_g", "name": "Grep",
              "input": {"pattern": "^def test_", "path": "tests/test_baude.py", "output_mode": "count"}}])
        system("task_progress", task_id=tid, tool_use_id=tool, description="Running Grep",
               subagent_type="Explore", usage={"total_tokens": 9000, "tool_uses": 1, "duration_ms": 400},
               last_tool_name="Grep")
        out({"type": "user", "parent_tool_use_id": tool, "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": f"{tool}_g", "content": "28"}]}})
        sub([{"type": "text", "text": "There are **28** test functions."}], last=True)
        finish_task(tid)
    if delay is not None:
        TASKS[tid]["timer"] = threading.Timer(delay, work)
        TASKS[tid]["timer"].start()


def nested_subagent(n, hold):
    """An agent that starts its own agent: the inner one's messages carry the inner Agent call's id,
    its task_started arrives like any other. HOLD leaves the outer one running once the inner is done."""
    tid, tool = f"ag{n}", f"toolu_ag{n}"
    itid, itool = f"ag{n}i", f"toolu_ag{n}_inner"
    inp = {"description": "Audit the app", "subagent_type": "general-purpose",
           "prompt": "Audit `baude.py` for dead code; have a helper check the tests."}
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"m{tid}", "model": "fake", "role": "assistant",
        "content": [{"type": "tool_use", "id": tool, "name": "Agent", "input": inp}]}})
    TASKS[tid] = {"tool_use_id": tool, "type": "local_agent", "output_file": "/dev/null",
                  "summary": "No dead code; the helper counted **28** tests.",
                  "followup": "The audit found no dead code.",
                  "usage": {"total_tokens": 41000, "tool_uses": 3, "duration_ms": 2100}}
    keep_agent(tool, tid, "general-purpose", inp["prompt"])
    system("task_started", task_id=tid, tool_use_id=tool, description=inp["description"],
           subagent_type="general-purpose", task_type="local_agent", is_backgrounded=True, prompt=inp["prompt"])
    system("background_tasks_changed", tasks=[{"task_id": tid, "task_type": "local_agent"}])
    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tool, "content": [{"type": "text", "text": launched(tid)}]}]}})
    say("An agent is auditing the app.", f"s{tid}")
    result("launched")

    def said(parent, content, key, usage=None):
        msg = {"id": f"sub{key}", "model": "fake", "role": "assistant", "content": content}
        kept = agent_said(parent, usage) if usage else {}
        if kept:
            msg["usage"] = kept["usage"]
        out({"type": "assistant", "parent_tool_use_id": parent, "session_id": SESSION, "message": msg,
             **({"_keep": kept["_keep"]} if kept else {})})

    def returned(parent, tool_id, content):
        out({"type": "user", "parent_tool_use_id": parent, "session_id": SESSION, "message": {"role": "user",
             "content": [{"type": "tool_result", "tool_use_id": tool_id, "content": content}]}})

    def work():
        said(tool, [{"type": "tool_use", "id": f"{tool}_r", "name": "Read", "input": {"file_path": "baude.py"}}], "o1")
        returned(tool, f"{tool}_r", "#!/usr/bin/env python3\n\"\"\"baude\"\"\"\n")
        iinp = {"description": "Check the tests", "subagent_type": "Explore",
                "prompt": "Count the test functions in `tests/test_baude.py`."}
        said(tool, [{"type": "tool_use", "id": itool, "name": "Agent", "input": iinp}], "o2")
        TASKS[itid] = {"tool_use_id": itool, "type": "local_agent", "output_file": "/dev/null",
                       "summary": "There are **28** test functions.", "followup": None,
                       "usage": {"total_tokens": 12000, "tool_uses": 1, "duration_ms": 700}}
        keep_agent(itool, itid, "Explore", iinp["prompt"])
        system("task_started", task_id=itid, tool_use_id=itool, description=iinp["description"],
               subagent_type="Explore", task_type="local_agent", prompt=iinp["prompt"])
        said(itool, [{"type": "tool_use", "id": f"{itool}_g", "name": "Grep",
                      "input": {"pattern": "^def test_", "path": "tests/test_baude.py", "output_mode": "count"}}], "i1")
        returned(itool, f"{itool}_g", "28")
        said(itool, [{"type": "text", "text": "There are **28** test functions."}], "i2", TASKS[itid]["usage"])
        t = TASKS.pop(itid)
        system("task_notification", task_id=itid, tool_use_id=itool, status="completed",
               output_file="/dev/null", summary=t["summary"], usage=t["usage"])
        returned(tool, itool, [{"type": "text", "text": t["summary"]}])
        said(tool, [{"type": "text", "text": "Nothing unused, and the helper counted **28** tests."}], "o3",
             TASKS[tid]["usage"])
        system("task_progress", task_id=tid, tool_use_id=tool, description="Writing the report",
               subagent_type="general-purpose", usage={"total_tokens": 38000, "tool_uses": 3, "duration_ms": 1900})
        if not hold:
            finish_task(tid)
    TASKS[tid]["timer"] = threading.Timer(0.3, work)
    TASKS[tid]["timer"].start()


READER = {"proc": None, "n": 0}
# what the fake reader decides for names it finds in a part's replies (only where a reply writes the name)
READER_SCRIPT = [
    ("the job runner", {"verdict": "link", "path": "svc/app", "role": "folder", "kind": "service",
                        "note": "runs queued jobs"}),
    ("routes.py", {"verdict": "link", "path": "svc/app/routes.py", "role": "file", "kind": "file"}),
    ("Settings", {"verdict": "link", "path": "svc/app/settings.py", "line": 1, "kind": "class"}),
    ("SVC_NEW_FLAG", {"lookup": True, "verdict": "not_in_code", "why": "proposed", "note": "suggested above"}),
    ("Karpenter", {"verdict": "not_in_code", "why": "external", "note": "Kubernetes node autoscaler"}),
    ("ghost_helper", {"verdict": "link", "path": "svc/app/loop.py", "line": 3, "kind": "function"}),
    ("graph", {"verdict": "plain"}),
    ("max_step", {"verdict": "link", "path": "svc/zz/prefs.py", "line": 2, "kind": "field"}),
    ("unit", {"lookup": True, "verdict": "link", "path": "svc/zz/prefs.py", "line": 3, "kind": "field"}),
    ("nodes", {"verdict": "not_in_code", "why": "elsewhere", "note": "another service's", "search_after": True}),
    ("zz", {"verdict": "plain"}),
    ("preview", {"verdict": "link", "path": "svc/zz/db.py", "line": 4, "role": "column", "kind": "field"}),
    ("svc.helpers.trim", {"verdict": "plain"}),
    # (Kubernetes: a prose name placed through the kube tool; a values key placed where the reply says, not the rules')
    ("runner ingress", {"kube": {"name": "runner-ingress"}, "verdict": "link", "kind": "k8s", "role": "Ingress",
                        "note": "the runner's Ingress"}),
    ("prod overlay", {"verdict": "link", "path": "deploy/k8s/overlays/prod", "role": "folder", "kind": "config",
                      "note": "the kustomize overlay for prod"}),
    ("image.tag", {"lookup": True, "verdict": "link", "path": "charts/app/values-production.yaml", "line": 2,
                   "role": "value", "kind": "config", "note": "prod's image tag"}),
]


def mcp(method, params=None):
    """A call to Signal's tools, through the relay --mcp-config names (as Claude Code would)."""
    if READER["proc"] is None:
        with open(arg("--mcp-config")) as f:
            server = json.load(f)["mcpServers"]["signal"]
        READER["proc"] = subprocess.Popen([server["command"], *server["args"]], stdin=subprocess.PIPE,
                                          stdout=subprocess.PIPE, text=True)
        READER["id"] = 0
        mcp("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}})
    READER["id"] += 1
    p = READER["proc"]
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": READER["id"], "method": method, "params": params or {}}) + "\n")
    p.stdin.flush()
    msg = json.loads(p.stdout.readline())
    result = msg.get("result") or {}
    if method == "tools/call":
        return json.loads(result["content"][0]["text"])
    return result


def chat_tool(name, args):
    """A call to the chat's own tools (baudelib.chattools), through the server --mcp-config names (inline JSON, as the
    host gives it), started for the call, as Claude Code would."""
    return mcp_tool("chat", name, args)


def mcp_tool(which, name, args):
    """A call to one of the servers --mcp-config names (which: chat, mesh, ...), started for the call."""
    cfg = arg("--mcp-config") or "{}"
    server = json.loads(cfg if cfg.lstrip().startswith("{") else open(cfg).read())["mcpServers"][which]
    p = subprocess.Popen([server["command"], *server["args"]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                         env={**os.environ, **(server.get("env") or {})})
    calls = [("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}}),
             ("tools/call", {"name": name, "arguments": args})]
    for i, (method, params) in enumerate(calls, 1):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
        p.stdin.flush()
        got = json.loads(p.stdout.readline())
    p.stdin.close()
    p.wait(10)
    return got["result"]["content"][0]["text"]


def chat_tool_interruptible(name, args, how=None):
    """A call to the chat's own tools that an interrupt cuts short: its tools told the call's cancelled (as claude
    tells an MCP server), or, how "kill", their process killed; None then. Else what it gave."""
    cfg = arg("--mcp-config") or "{}"
    server = json.loads(cfg if cfg.lstrip().startswith("{") else open(cfg).read())["mcpServers"]["chat"]
    p = subprocess.Popen([server["command"], *server["args"]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                         env={**os.environ, **(server.get("env") or {})})
    got = []
    for i, (method, params) in enumerate((("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}}),
                                          ("tools/call", {"name": name, "arguments": args})), 1):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
        p.stdin.flush()
        if i == 1:
            p.stdout.readline()
    reader = threading.Thread(target=lambda: got.append(p.stdout.readline()), daemon=True)
    reader.start()
    while reader.is_alive():
        line = next_line(0.2)
        if line == "":
            sys.exit(0)
        if not line:
            continue
        record(line)
        msg = json.loads(line)
        if msg.get("type") == "control_request":
            control(msg)
            if msg["request"].get("subtype") == "interrupt":
                if how == "kill":
                    p.kill()
                else:
                    p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/cancelled",
                                              "params": {"requestId": 2, "reason": "interrupted"}}) + "\n")
                    p.stdin.flush()
                    reader.join(2)  # (a call cancelled isn't answered: it's let go of)
                    p.stdin.close()
                record("CHAT TOOL cancelled" + (" and answered" if got and got[0] else ""))
                return None
        elif msg.get("type") == "user":
            keep_queued(msg)
    p.stdin.close()
    p.wait(10)
    return json.loads(got[0])["result"]["content"][0]["text"]


def chat_tool_turn(n, text):
    """"CHAT TOOL <name> <json>": one of the chat's own tools (baudelib.chattools) called with those arguments, as an
    agent calls it (mcp__chat__<name>), what it gave said back."""
    name, _, args = text.split("CHAT TOOL ", 1)[1].partition(" ")
    args = json.loads(args or "{}")
    tid = f"toolu_chat{n}"
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"msg{n}t", "model": "fake", "role": "assistant", "content": [
            {"type": "tool_use", "id": tid, "name": f"mcp__chat__{name}", "input": args}]}})
    how = args.pop("_fake", None)  # ("kill": the tools' process killed by an interrupt, not told it's cancelled)
    said = chat_tool_interruptible(name, args, how)
    if said is None:  # (an interrupt took the turn: stopped, as claude 2.1's is)
        out({"type": "result", "subtype": "error_during_execution", "is_error": True, "session_id": SESSION,
             "total_cost_usd": 0.001, "num_turns": 1, "duration_ms": 300,
             "usage": {"input_tokens": 10, "output_tokens": 5}})
        return
    record(f"CHAT TOOL {name} {' '.join(said.split())}")
    out({"type": "user", "parent_tool_use_id": None, "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "content": said}]}})
    say(f"{name}: {said}", f"msg{n}b")
    result(said)


def autofix(n, text):
    """"AUTOFIX ON" / "AUTOFIX OFF": Auto-fix turned on or off with the chat's tool (mcp__chat__autofix); a message
    from Auto-fix (a pull request that "needs fixing"): fixed as an agent would: a commit pushed and a comment on the
    pull request (gh: $BAUDE_GH, a stand-in)."""
    tid = f"toolu_autofix{n}"
    if "needs fixing" not in text:
        on = "AUTOFIX ON" in text
        out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
            "id": f"msg{n}t", "model": "fake", "role": "assistant", "content": [
                {"type": "tool_use", "id": tid, "name": "mcp__chat__autofix", "input": {"on": on}}]}})
        said = chat_tool("autofix", {"on": on})
        record(f"AUTOFIX tool {said}")
        out({"type": "user", "parent_tool_use_id": None, "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "content": said}]}})
        say("Auto-fix is on for this branch's pull request." if on else "Auto-fix is off.", f"msg{n}b")
        result("autofix")
        return
    number = re.search(r"#(\d+)", text).group(1)
    with open("fix.txt", "a") as f:
        f.write(f"fix {n}\n")
    command = "git add fix.txt && git commit -qm 'Fix the failing check' && git push -q origin HEAD"
    who = {"GIT_AUTHOR_NAME": "Ada", "GIT_AUTHOR_EMAIL": "ada@example.com", "GIT_COMMITTER_NAME": "Ada",
           "GIT_COMMITTER_EMAIL": "ada@example.com"}  # (a fixture's name, never the machine's)
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"msg{n}t", "model": "fake", "role": "assistant", "content": [
            {"type": "tool_use", "id": tid, "name": "Bash", "input": {"command": command,
                                                                       "description": "Commit and push the fix"}}]}})
    done = subprocess.run(command, shell=True, capture_output=True, text=True, env={**os.environ, **who})
    gh = os.environ.get("BAUDE_GH")
    if gh:
        subprocess.run([gh, "pr", "comment", number, "--body", "Fixed the failing check."], capture_output=True)
    record(f"AUTOFIX fixed #{number} push={done.returncode} {done.stderr.strip()}")
    out({"type": "user", "parent_tool_use_id": None, "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "content": (done.stdout + done.stderr).strip() or "(no output)"}]}})
    say(f"Fixed it and pushed: #{number}'s check should pass now.", f"msg{n}b")
    result("fixed")


def git_said(n, text):
    """"GIT SAID {json}": a Bash call of command whose output was output (a commit's "[branch sha] subject", a push's
    lines), then reply: what a chat whose commands made commits has in its transcript, for the Git page. Nothing's
    run."""
    said = json.loads(text.split("GIT SAID", 1)[1])
    tid = f"toolu_git{n}"
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"msg{n}t", "model": "fake", "role": "assistant", "content": [
            {"type": "tool_use", "id": tid, "name": "Bash", "input": {"command": said["command"],
                                                                       "description": said.get("description", "")}}]}})
    out({"type": "user", "parent_tool_use_id": None, "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "content": said["output"]}]}})
    say(said.get("reply", "Done."), f"msg{n}b")
    result("git said")


def reader(text):
    """Signal's reader: what it was given (logged), the tools it calls, the decisions it makes."""
    READER["n"] += 1
    k = READER["n"]
    earlier = text.split("Decided in earlier replies", 1)[1] if "Decided in earlier replies" in text else ""
    intro = "Signal reader" in text or "Signal reader" in system_prompt()
    record(f"READER part {k} tools={'[Claude →' in text} you={'[you]' in text} intro={intro} "
           f"builtin={arg('--tools')} agent={arg('--agent')} sources={arg('--setting-sources')} "
           f"memory={'off' if os.environ.get('CLAUDE_CODE_DISABLE_AUTO_MEMORY') == '1' else 'on'} "
           f"connectors={os.environ.get('ENABLE_CLAUDEAI_MCP_SERVERS', 'default')} "
           f"saw={'Claude saw it at' in text} rules={'rules found' in text} "
           f"toolsearch={os.environ.get('ENABLE_TOOL_SEARCH', 'default')} "
           f"earlier={json.dumps(re.findall(r'^- `([^`]+)` [(]reply (\d+)[)]: ([^\n]*)', earlier, re.M))}")
    if "HOLD" in text:
        time.sleep(3)
    tools = [t["name"] for t in mcp("tools/list").get("tools", [])]
    record(f"READER tools {tools}")
    replies = dict(re.findall(r"\[reply (\d+)\]\n(.*?)(?=\n\[(?:reply \d+|you|Claude)|\nThe backticked names|\nBaude's rules found|"
                              r"\nDecide every name|\Z)", text, re.S))
    kubeconfig = (os.environ.get("KUBECONFIG") or "~/.kube/config").split(os.pathsep)[0]
    for i, (tool, inp) in enumerate((("Bash", {"command": "git log --oneline -3"}), ("Bash", {"command": "rm -rf svc"}),
                                     ("Read", {"file_path": kubeconfig}))):  # (a kubeconfig: never)
        out({"type": "control_request", "request_id": f"ref-perm-{k}-{i}",
             "request": {"subtype": "can_use_tool", "tool_name": tool, "input": inp,
                         "tool_use_id": f"ref-tool-{k}-{i}"}})
    found = [(int(n), name, d) for n, body in replies.items() for name, d in READER_SCRIPT
             if re.search(r"(?<![\w])" + re.escape(name) + r"(?![\w])", body, re.I)]
    known = mcp("tools/call", {"name": "known", "arguments": {"names": [f[1] for f in found], "reply": 1}})
    record(f"READER known {json.dumps(known)[:2000]}")
    decisions, later = [], []
    for n, name, d in found:
        if d.get("lookup"):
            record(f"READER lookup {name} {json.dumps(mcp('tools/call', {'name': 'lookup', 'arguments': {'name': name}}))}")
        place = {}
        if d.get("kube"):  # (the object it means, from Signal's Kubernetes catalogue)
            res = mcp("tools/call", {"name": "kube", "arguments": d["kube"]})
            record(f"READER kube {json.dumps(res)}")
            if res.get("objects"):
                path, _, line = res["objects"][0]["place"].rpartition(":")
                place = {"path": path, "line": int(line)}
        decisions.append({"reply": n, "name": name, **place,
                          **{k2: v for k2, v in d.items() if k2 not in ("lookup", "search_after", "kube")}})
        if d.get("search_after"):
            later.append((n, name, d))
    res = mcp("tools/call", {"name": "decide", "arguments": {"decisions": decisions}})
    record(f"READER decide {json.dumps(res)}")
    for n, name, d in later:  # (rejected without a search: search, then decide again)
        mcp("tools/call", {"name": "lookup", "arguments": {"name": name}})
        res = mcp("tools/call", {"name": "decide", "arguments": {"decisions": [
            {"reply": n, "name": name, **{k2: v for k2, v in d.items() if k2 not in ("lookup", "search_after")}}]}})
        record(f"READER decide again {json.dumps(res)}")
    answer = f"Part {k} decided."
    say(answer, f"reader{k}")
    out({"type": "result", "subtype": "success", "is_error": False, "session_id": SESSION, "result": answer,
         "total_cost_usd": 0.002 * k, "num_turns": 3, "duration_ms": 900, "usage": {"input_tokens": 50, "output_tokens": 40}})


INBOX = queue.Queue()  # (stdin's lines as they come, "" once it's closed: read by a thread of its own, main)


def next_line(timeout=None):
    """stdin's next line ("" once it's closed); None if none came within timeout."""
    try:
        return INBOX.get(timeout=timeout)
    except queue.Empty:
        return None


def control(msg):
    """A control request answered, and done."""
    sub = msg["request"].get("subtype")
    if sub == "set_permission_mode" and msg["request"].get("mode") == "bypassPermissions" and not can_bypass():
        out({"type": "control_response", "response": {
            "subtype": "error", "request_id": msg["request_id"], "error": "Cannot set permission mode to "
            "bypassPermissions because the session was not launched with --dangerously-skip-permissions"}})
        return
    resp = control_reply(msg["request"])
    out({"type": "control_response",
         "response": {"subtype": "success", "request_id": msg["request_id"], "response": resp}})
    if sub == "set_permission_mode":
        out({"type": "system", "subtype": "status", "status": None,
             "permissionMode": msg["request"]["mode"], "session_id": SESSION})
    if sub == "stop_task" and msg["request"].get("task_id") in TASKS:
        t = TASKS[msg["request"]["task_id"]]
        if t.get("timer"):
            t["timer"].cancel()
        finish_task(msg["request"]["task_id"], "killed", "Stopped by the user")
    if sub == "interrupt":
        interrupted()
    if sub == "initialize":
        state["spares_tasks"] = msg["request"].get("perTaskStopAffordance") is True
    if sub == "rename_session":
        system("session_title_changed", title=msg["request"].get("title"))
    if sub == "initialize":
        out({"type": "system", "subtype": "init", "session_id": SESSION, "cwd": os.getcwd(),
             "model": "fake-model", "tools": ["Bash", "Read"]})


def keep_queued(msg):
    """A message sent while a turn runs, kept as claude 2.1 keeps one it takes into the turn: an attachment
    (queued_command) by the message's uuid, not a user record."""
    folder = kept_in()
    if folder is None:
        return
    rec = {"parentUuid": None, "isSidechain": False, "type": "attachment", "uuid": str(uuid.uuid4()),
           "timestamp": stamp(time.time()), "sessionId": SESSION,
           "cwd": os.getcwd(), "attachment": {"type": "queued_command", "prompt": msg["message"]["content"],
                                              "commandMode": "prompt", "source_uuid": msg.get("uuid"),
                                              "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime())}}
    with open(os.path.join(folder, f"{SESSION}.jsonl"), "a") as f:
        f.write(json.dumps(rec) + "\n")


def steps(n):
    """"STEPS": a turn of FAKE_STEPS Bash calls (4), each FAKE_STEP_S seconds (2), that takes in a message sent while
    it runs, as claude 2.1 does: between its steps, after a tool's result, said in its next message, and goes on; an
    interrupt meanwhile stops it (error_during_execution)."""
    took = []
    count = int(os.environ.get("FAKE_STEPS") or 4)
    for i in range(1, count + 1):
        tid = f"step{n}_{i}"
        say(f"Step {i} of {count}." + (f" Also doing what you sent: {took[-1]}" if took and i > 1 and
                                        state.pop("fresh", False) else ""), f"steps{n}_{i}")
        out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION,
             "message": {"id": f"steps{n}_{i}t", "model": "fake", "role": "assistant", "content": [
                 {"type": "tool_use", "id": tid, "name": "Bash",
                  "input": {"command": f"./build.sh --part {i}", "description": f"Build part {i}"}}]}})
        end = time.time() + float(os.environ.get("FAKE_STEP_S") or 2)
        while (left := end - time.time()) > 0:
            line = next_line(left)
            if line is None:
                break
            if not line:
                sys.exit(0)
            record(line)
            msg = json.loads(line)
            if msg.get("type") == "user":  # (taken into the turn, after this step: kept as claude keeps it)
                keep_queued(msg)
                content = msg["message"]["content"]
                took.append(content if isinstance(content, str) else " ".join(
                    b.get("text", "") for b in content if isinstance(b, dict)))
                state["fresh"] = True
            elif msg.get("type") == "control_request" and msg["request"].get("subtype") == "interrupt":
                control(msg)
                out({"type": "result", "subtype": "error_during_execution", "is_error": True, "session_id": SESSION,
                     "total_cost_usd": 0.001, "num_turns": i, "duration_ms": 300,
                     "usage": {"input_tokens": 10, "output_tokens": 5}})
                return
            elif msg.get("type") == "control_request":
                control(msg)
        out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "is_error": False, "content": f"part {i} built"}]}})
    done = f"All {count} steps done" + (f", and {len(took)} message(s) you sent taken in." if took else ".")
    say(done, f"steps{n}_end")
    result(done)


def foreground_agent(n):
    """"FOREGROUND": an Agent call run in the foreground, as claude 2.1 runs one: the turn waits on it while its
    subagent works (FAKE_AGENT_STEPS steps, 4, each FAKE_AGENT_STEP_S seconds, 2), and a message sent meanwhile waits
    too, taken in only once the call's returned. background_tasks moves it to the background: its call returns at
    once (launched), the subagent goes on there and ends as a task does (task_notification), and the turn takes the
    message in now and goes on. A background subagent runs its own Bash (pytest) meanwhile, which only a
    background_tasks naming no call would move (as claude does, whoever's it is). An interrupt stops the turn and the subagent with it, as a foreground one is stopped."""
    tid, tool = f"fg{n}", f"toolu_fg{n}"
    inp = {"description": "Audit each module", "subagent_type": "general-purpose",
           "prompt": "Read each module under `baudelib/` and list the functions nothing calls."}
    count = int(os.environ.get("FAKE_AGENT_STEPS") or 4)
    step_s = float(os.environ.get("FAKE_AGENT_STEP_S") or 2)
    say("I'll have a subagent audit each module.", f"pre{tid}")
    side, side_bash = f"toolu_bg{n}", f"toolu_bgsh{n}"
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"mbg{n}", "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": side, "name": "Agent",
        "input": {"description": "Run the tests", "subagent_type": "general-purpose", "run_in_background": True,
                  "prompt": "Run the test suite and report what fails."}}]}})
    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": side, "content": [{"type": "text", "text": launched(f"bg{n}")}]}]}})
    out({"type": "assistant", "parent_tool_use_id": side, "session_id": SESSION, "message": {
        "id": f"mbgsh{n}", "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": side_bash,
        "name": "Bash", "input": {"command": "pytest tests/ -q", "description": "Run the tests"}}]}})
    state["fg_calls"] = {tool}
    out({"type": "assistant", "parent_tool_use_id": None, "session_id": SESSION, "message": {
        "id": f"m{tid}", "model": "fake", "role": "assistant",
        "content": [{"type": "tool_use", "id": tool, "name": "Agent", "input": inp}]}})
    TASKS[tid] = {"tool_use_id": tool, "type": "local_agent", "output_file": "/dev/null",
                  "summary": f"Audited {count} modules: **3** functions nothing calls.",
                  "followup": "The audit's done: 3 functions nothing calls.",
                  "usage": {"total_tokens": 30000, "tool_uses": count, "duration_ms": int(count * step_s * 1000)}}
    keep_agent(tool, tid, "general-purpose", inp["prompt"])
    system("task_started", task_id=tid, tool_use_id=tool, description=inp["description"],
           subagent_type="general-purpose", task_type="local_agent", is_backgrounded=False, prompt=inp["prompt"])

    def step(i):
        part = f"{tool}_r{i}"
        out({"type": "assistant", "parent_tool_use_id": tool, "session_id": SESSION, "message": {
            "id": f"sub{tid}{i}", "model": "fake", "role": "assistant",
            "content": [{"type": "tool_use", "id": part, "name": "Read", "input": {"file_path": f"baudelib/part{i}.py"}}]}})
        out({"type": "user", "parent_tool_use_id": tool, "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": part, "content": f"def part{i}():\n    pass\n"}]}})
        system("task_progress", task_id=tid, tool_use_id=tool, description=f"Reading part {i}",
               subagent_type="general-purpose", last_tool_name="Read",
               usage={"total_tokens": 7000 * i, "tool_uses": i, "duration_ms": int(i * step_s * 1000)})

    took, moved, i = [], False, 0
    while i < count and not moved:
        i += 1
        step(i)
        end = time.time() + step_s
        while not moved and (left := end - time.time()) > 0:
            line = next_line(left)
            if line is None:
                break
            if not line:
                sys.exit(0)
            record(line)
            msg = json.loads(line)
            if msg.get("type") == "user":  # (waits for the call to return: taken in at the turn's next step)
                keep_queued(msg)
                content = msg["message"]["content"]
                took.append(content if isinstance(content, str) else " ".join(
                    b.get("text", "") for b in content if isinstance(b, dict)))
            elif msg.get("type") == "control_request":
                sub = msg["request"].get("subtype")
                control(msg)
                if sub == "interrupt":  # (the foreground subagent stopped with the turn)
                    TASKS.pop(tid, None)
                    system("task_notification", task_id=tid, tool_use_id=tool, status="killed",
                           output_file="/dev/null", summary="Stopped by the interrupt")
                    out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": tool, "is_error": True,
                         "content": "[Request interrupted by user for tool use]"}]}})
                    out({"type": "result", "subtype": "error_during_execution", "is_error": True,
                         "session_id": SESSION, "total_cost_usd": 0.001, "num_turns": 1, "duration_ms": 300,
                         "usage": {"input_tokens": 10, "output_tokens": 5}})
                    return
                if sub == "background_tasks" and msg["request"].get("tool_use_id") in (None, tool):
                    moved = True
                    if msg["request"].get("tool_use_id") is None:  # (moves the background subagent's Bash too)
                        out({"type": "user", "parent_tool_use_id": side, "session_id": SESSION, "message": {
                            "role": "user", "content": [{"type": "tool_result", "tool_use_id": side_bash, "content":
                            "Command was manually backgrounded by user with ID: bgsh. Output is being written to: "
                            "/dev/null"}]}})
    state.pop("fg_calls", None)
    if moved:
        system("task_updated", task_id=tid, patch={"is_backgrounded": True})
        system("background_tasks_changed", tasks=[{"task_id": tid, "task_type": "local_agent"}])
        out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tool, "content": [{"type": "text", "text": launched(tid)}]}]}})

        stopped = threading.Event()  # (stop_task's: the timer cancelled)

        def rest():
            for j in range(i + 1, count + 1):
                if stopped.wait(step_s):
                    return
                step(j)
            if not stopped.wait(step_s):
                finish_task(tid)
        TASKS[tid]["timer"] = threading.Thread(target=rest, daemon=True)
        TASKS[tid]["timer"].cancel = stopped.set
        TASKS[tid]["timer"].start()
    else:
        t = TASKS.pop(tid)
        system("task_notification", task_id=tid, tool_use_id=tool, status="completed", output_file="/dev/null",
               summary=t["summary"], usage=t["usage"])
        out({"type": "user", "session_id": SESSION, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tool, "content": [{"type": "text", "text": t["summary"]}]}]}})
    if took:
        say(f"Also doing what you sent: {took[-1]}", f"took{tid}")
    done = ("The audit goes on in the background; I'll pick it up when it ends." if moved else
            f"The audit's done: {TASKS.get(tid, {}).get('summary') or '3 functions nothing calls.'}")
    say(done, f"end{tid}")
    result(done)


def replay(n, text):
    """REPLAY <name>: the turn $FAKE_REPLAY (a JSON file: {name: [message, ...]}) scripts for it, each message sent as
    claude sends it (its session filled in) and kept in the transcript as claude keeps it (a message's "_extra": what
    its record has beside it, isCompactSummary or isApiErrorMessage; "_record": a record written as it is, a system one,
    and sent too only if the message has a type). A turn's result ends it, unless it has its own."""
    name = text.split("REPLAY", 1)[1].split()[0]
    script = json.load(open(os.environ["FAKE_REPLAY"])).get(name) or []
    for msg in script:
        msg = {**msg, "session_id": SESSION}
        extra, record_ = msg.pop("_extra", None), msg.pop("_record", None)
        if record_ is not None:  # (a record as claude writes it, not sent: a system one, a compaction's boundary)
            folder = kept_in()
            if folder is not None:
                os.makedirs(folder, exist_ok=True)
                with open(os.path.join(folder, f"{SESSION}.jsonl"), "a") as f:
                    f.write(json.dumps({"parentUuid": None, "isSidechain": False, "uuid": str(uuid.uuid4()),
                                        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime()),
                                        "sessionId": SESSION, "cwd": os.getcwd(), **record_}) + "\n")
            if msg.get("type") is None:
                continue
        if extra and msg.get("type") in ("assistant", "user"):
            with OUT_LOCK:
                print(json.dumps(msg), flush=True)
                keep(msg["type"], msg["message"], **extra)
        else:
            out(msg)
    if not any(m.get("type") == "result" for m in script):
        result(f"replayed {name}")


def main():
    record(f"START cwd={os.getcwd()} argv={json.dumps(sys.argv[1:])}")
    fork_transcript()
    state["model"] = arg("--model") or "opus"
    state["effort"] = arg("--effort") or ("medium" if state["model"] not in NO_EFFORT else None)

    def read():
        for got in sys.stdin:
            INBOX.put(got)
        INBOX.put("")
    threading.Thread(target=read, daemon=True).start()
    turns = 0
    for line in iter(next_line, ""):
        record(line)
        msg = json.loads(line)
        if msg.get("type") == "control_request":
            control(msg)
        elif msg.get("type") == "user" and state.get("open_turn") is not None:  # (a turn still open: the message
            keep_queued(msg)  # waits for its next step, as claude keeps one it'll take into the turn)
            content = msg["message"]["content"]
            state.setdefault("took", []).append(content if isinstance(content, str) else " ".join(
                b.get("text", "") for b in content if isinstance(b, dict)))
        elif msg.get("type") == "user":
            keep("user", msg["message"], **({"uuid": msg["uuid"]} if msg.get("uuid") else {}))  # (as claude: its uuid)
            turns += 1
            state["messages"] += 1
            content = msg["message"]["content"]  # (blocks, an image's beside the words: the words read, as claude does)
            text = content if isinstance(content, str) else " ".join(
                b.get("text", "") for b in content if isinstance(b, dict) and b.get("type") == "text")
            # "BACKGROUND" / "SUBAGENT" scripts; "...HOLD" keeps the task running until stopped; "SUBAGENT OPEN" keeps
            # the turn going after the subagent starts, until an interrupt
            delay = None if "HOLD" in text else 0.6
            if "You are Baude's Signal reader" in text or re.match(r"Part \d+: replies", text) or \
                    "Signal reader" in system_prompt():
                reader(text)
                continue
            if "--no-session-persistence" in sys.argv:  # a /btw side question: a short answer, no tools
                question = text.split("\n\n")[-1]
                say(f"Side answer ({'forked from ' + arg('--resume') if '--fork-session' in sys.argv else 'no context'})"
                    f" to: {question}", f"btw{turns}")
                result("side answer")
                continue
            answer = next((a for k, a in json.loads(os.environ.get("FAKE_ANSWERS") or "{}").items() if k in text), None)
            if limited() is not None:  # (the five-hour limit used up: every turn refused till it resets)
                refused(turns)
            elif answer is not None:  # (FAKE_ANSWERS: {words in the message: the answer to it}, as a scene wants it)
                say(answer, f"answer{turns}")
                result(answer)
            elif re.search(r"An instance of the '.*' task (failed|finished|asks:)|You haven't answered run", text):
                task_answer(turns, text)
            elif "REPLAY " in text and os.environ.get("FAKE_REPLAY"):
                replay(turns, text)
            elif "CHAT TOOL " in text:
                chat_tool_turn(turns, text)
            elif '<baude-sender name="Inbox"' in text:  # (an ask's answer, from the Inbox: taken up, no tools)
                say("On it: going with that.", f"inbox{turns}")
                result("inbox answer")
            elif "GIT SAID" in text:
                git_said(turns, text)
            elif "AUTOFIX" in text or "needs fixing" in text:
                autofix(turns, text)
            elif "EXPIRED" in text:
                expired(turns)
            elif "LONGRUN" in text:
                long_command(turns)
            elif "BACKGROUND" in text:
                background_command(turns, delay)
            elif "QUESTION" in text or "QUESTION" in json.dumps(msg["message"]["content"]):
                ask_question(turns)
            elif "SYSTEM EVENTS" in text:
                events(turns)
            elif "NESTED" in text:
                nested_subagent(turns, "HOLD" in text)
            elif "SUBAGENT" in text:
                subagent(turns, delay, "OPEN" in text)
            elif "STEPS" in text:
                steps(turns)
            elif "FOREGROUND" in text:
                foreground_agent(turns)
            elif "LINGER" in text or state.get("linger"):
                linger(turns, "LINGER" in text)
            else:
                turn(turns)


def auth(args):
    """`claude auth login|status|logout`, as claude 2.1.309's prints them (no terminal needed): login says where to
    sign in (the address as a terminal link), then reads a pasted code#state line: "good#..." signs in, anything else
    fails; FAKE_AUTH=wait waits to be stopped. status --json says who's signed in (no one after logout)."""
    signed = os.path.join(tempfile.gettempdir(), f"fake-claude-auth-{os.getuid()}")
    if args[:1] == ["login"]:
        record(f"AUTH LOGIN {json.dumps(args[1:])}")
        url = "https://claude.ai/oauth/authorize?code=true&state=abc"
        sys.stdout.write("Opening browser to sign in\u2026\n")
        sys.stdout.write(f"If the browser didn't open, visit: \x1b]8;;{url}\x07{url}\x1b]8;;\x07\n")
        sys.stdout.write("Paste code here if prompted > ")
        sys.stdout.flush()
        if os.environ.get("FAKE_AUTH") == "wait":
            time.sleep(60)
        line = sys.stdin.readline().strip()
        if line.startswith("good#"):
            open(signed, "w").close()
            sys.stdout.write("Login successful.\n")
            sys.exit(0)
        sys.stderr.write("Login failed: Invalid code. Please make sure the full code was copied\n")
        sys.exit(1)
    if args[:1] == ["status"]:
        print(json.dumps({"loggedIn": os.path.exists(signed), "authMethod": "claude.ai", "email": "fake@example.com",
                          "orgName": "Fake Org", "subscriptionType": "team"}))
        sys.exit(0)
    if args[:1] == ["logout"]:
        record("AUTH LOGOUT")
        if os.path.exists(signed):
            os.remove(signed)
        print("Successfully logged out from your Anthropic account.")
        sys.exit(0)
    sys.exit(2)


if __name__ == "__main__":
    if sys.argv[1:2] == ["auth"]:
        auth(sys.argv[2:])
    main()
