"""The mesh's tools, for a Bot's agent and Meta's: an MCP server on stdin and stdout (a JSON-RPC message a
line), run on the chat's host. Through that host's process it reaches every member of the mesh, as a head does
(wire.reach: this machine's socket, or through the mesh), so its agent can see the hosts and their models, start a
session (a chat of its own, in Baude's left bar) on any of them with any of their models, and read and write to the other chats there, Bots too. Each is
called by the agent as mcp__mesh__<tool>."""
import base64
import json
import os
import socket
import threading
import time
import uuid

from baudelib import mcpserver, toolnames, transcripts, wire, wording

NAME = "mesh"  # (its tools are mcp__mesh__hosts, ...)
META = "Meta"  # (a head's Meta, which is no chat on a host: what its messages are from, as a phone's Meta chat is)
SUBAGENT_MODES = ("auto", "acceptEdits", "default", "plan")  # (a subagent's: Auto at most; its host holds it to these)
WAIT_S, WAIT_MAX_S = 600, 3600  # (a subagent's or a chat's reply waited for this long, by default and at most)
NOTIFY_S = 86400  # (a reply not waited for, followed by this chat's host this long to send it this chat: notify)
ASK_S = wire.CONSTANTS["ASK_S"]  # (no longer a subagent's: its asks wait for its user, BaudeInternal#323)
TEXT_MAX = 20000  # (characters of a reply, or of what a chat said, given back)
BACK_S = 120  # (a host gone from the mesh, restarting say, as a subagent's started or its answer's waited for: waited
# for this long to come back, and tried again)
AGAIN_S = 2  # (tried again this often meanwhile)

BOT = {"type": "string", "description": "A Bot's session id or name (yours if none's given): another Bot's, wherever "
                                       "in the mesh it is"}  # (BaudeInternal#435: Bots read each other's)
BOT_HOST = {"type": "string", "description": "The Bot's host's id or name; looked for on every host if none"}
SEARCH_LIMIT, SEARCH_MAX = 20, 200  # (search_chats' hits: by default, at most)
STOP_ON = {"type": ["string", "array"], "items": {"type": "string"},
           "description": "A text, or a list of them: a line of the run's output (printed, or said) with one in it "
                          "(as given, case and all) stops the run at once, that line given as why, and the run's "
                          "record says so (stopped_on). For what you'd otherwise poll the log for: an error page, a "
                          "refusal"}
SDK_SAID = ("A Python script imports baudetask: its inputs, payload and variables, say, ask (you), inbox (a person), "
            "agent, decide, secret, and everything your own tools reach (emission, terminal, kube, docker, db, hosts, "
            "sessions); task_sdk gives the whole reference.")
NOTIFY = "With wait false: its answer sent to you as a message from it once its turn ends (default true)"
NOTIFIED = (" With wait false, its answer comes to you as a message from it once its turn ends (or what stopped it, or "
            "the permission it waits on).")  # (a chat's agent's: baude-mcp's has no chat to send it to, unnotified)
SCHEMAS = {
    "hosts": ("The mesh's hosts (this one first): each one's id, name, whether it's reachable now, and the models it "
              "can run (their values are what start_session's model takes).", {}, []),
    "subscriptions": ("The Claude and Codex subscriptions a host's chats run on (every reachable host's if none's "
                      "given): each one's id (what start_session's account takes; \"\" for its CLI's own sign-in), "
                      "provider, name, kind, whether it's the one a new chat on that provider's models takes "
                      "(default), whether it's disabled (a session started on it is refused), the models of that host "
                      "it runs, and how much of each of its limits is used (usage: each window, five_hour or seven_day, "
                      "its percent used and when it resets, as last read): before starting sessions or subagents, "
                      "prefer a subscription with room over one near its limits. A model in no subscription's models runs on none (Ollama's, Apple's, an endpoint's).",
                      {"host": {"type": "string", "description": "A host's id or name (hosts)"}}, []),
    "start_session": ("Start a new session on a host: a chat of its own in Baude's left bar, not one of your native "
                      "subagents (Claude Code's Agent tool, Codex's agents). Do the work in this chat by default. Use "
                      "a session only when the user asked for one, or for a separate line of work, a cheaper model, "
                      "another subscription, or a host that stays up longer. To run a command or read a file on "
                      "another machine, use ssh instead. Give it a prompt (it doesn't see this chat) and, unless wait "
                      "is false, wait for its answer." + NOTIFIED + " It runs in cwd on that host (its home if "
                      "none), in Auto mode "
                      "unless you pick a lower one; permissions it needs wait for its user. Its id and host come back "
                      "for message_chat. subscriptions shows which account has room (account).",
                       {"prompt": {"type": "string", "description": "The task, said in full: it doesn't see this chat"},
                        "host": {"type": "string", "description": "A host's id or name (hosts); this one if none"},
                        "model": {"type": "string", "description": "A model's value on that host (hosts)"},
                        "browser_profile": {"type": "string",
                                            "description": "The browser profile its browser tools drive, by name "
                                                           "(one of yours for another account, say); none: yours, "
                                                           "a Bot's, or the chats' shared one"},
                        "account": {"type": "string",
                                    "description": "The subscription it runs on, of those that host has for its "
                                                   "model's provider (subscriptions: an id or a name; \"\" for the "
                                                   "CLI's own sign-in), in place of the one it'd take (yours, on "
                                                   "this host; else that host's default)"},
                        "cwd": {"type": "string", "description": "The folder on that host it works in"},
                        "title": {"type": "string", "description": "Its title in the list"},
                        "mode": {"type": "string", "enum": list(SUBAGENT_MODES),
                                 "description": "Its permission mode: auto (default), or a lower one. Never above "
                                                "auto; a model with no modes runs in default"},
                        "wait": {"type": "boolean", "description": "Wait for its answer (default true)"},
                        "notify": {"type": "boolean", "description": NOTIFY},
                        "timeout_s": {"type": "integer",
                                      "description": f"Seconds to wait (default {WAIT_S}, at most {WAIT_MAX_S}). If "
                                                     "it runs out the session keeps working: read_chat shows it"},
                        "asked": {"type": "boolean",
                                  "description": "true only when the user, in their own words, asked for a new "
                                                 "session for this. Never set it yourself to skip the question. "
                                                 "Otherwise, with someone there to answer, they're asked first; if "
                                                 "they pick Do Here, do the work in this chat"}},
                       ["prompt"]),
    "chats": ("The chats on a host (this one if none's given), newest first: each one's id, title, state, and its "
              "Bot's name if it's a Bot.",
              {"host": {"type": "string", "description": "A host's id or name"},
               "bots": {"type": "boolean", "description": "Only Bots"}}, []),
    "bot_docs": ("List your Bot's docs, read one document (path relative to docs/), or write one. Pass session (id "
                 "or name) to use another Bot's, to learn from it or to merge two Bots. Your memory is Home.md.",
                 {"session": BOT, "host": BOT_HOST, "action": {"type": "string", "enum": ["list", "read", "write"]},
                  "path": {"type": "string", "description": "A path relative to the Bot's docs/"},
                  "text": {"type": "string", "description": "The document's new text for write"}}, ["action"]),
    "read_chat": ("The last messages of a chat (default 6), or those from a search_chats hit on: who said each, and "
                  "the text.",
                  {"session": {"type": "string", "description": "The chat's id (chats, start_session)"},
                   "host": {"type": "string", "description": "Its host's id or name; looked for on every host if none"},
                   "last": {"type": "integer", "description": "How many messages (default 6)"},
                   "offset": {"type": "integer", "description": "A search_chats hit's offset: the messages from it on, "
                                                                "in place of the last ones"}}, ["session"]),
    "search_chats": ("Search the chats' transcripts, on one host or on every host in the mesh (as chats lists them, "
                     "archived ones too): the messages that match, the newest first, each with its chat, its host, "
                     "when, who said it and the text around the match. read_chat with a hit's offset reads on from "
                     "it.",
                     {"query": {"type": "string", "description": "The text to look for (any case), or a regular "
                                                                 "expression if regex is true"},
                      "regex": {"type": "boolean", "description": "Other hosts than this chat's own refuse it (listed "
                                                                   "in missed): search them for text"},
                      "host": {"type": "string", "description": "A host's id or name; every host if none"},
                      "bots": {"type": "boolean", "description": "Only Bots' chats"},
                      "days": {"type": "number", "description": "Only messages from the last this many days"},
                      "limit": {"type": "integer", "description": f"How many hits at most (default {SEARCH_LIMIT})"}},
                     ["query"]),
    "message_chat": ("Send a message to another chat or Bot. It sees it marked as from you, not from its user. Waits "
                     "for its answer unless wait is false; if the wait runs out, it keeps working and read_chat shows "
                     "it." + NOTIFIED + " Only when the user asked for this.",
                     {"session": {"type": "string", "description": "The chat's or Bot's session id, or a Bot's name "
                                                                   "(chats lists them)"},
                      "text": {"type": "string", "description": "What to say, in full: it doesn't see this chat"},
                      "host": {"type": "string", "description": "Its host's id or name; looked for if none"},
                      "wait": {"type": "boolean", "description": "Wait for its answer (default true)"},
                      "notify": {"type": "boolean", "description": NOTIFY},
                      "timeout_s": {"type": "integer",
                                    "description": f"Seconds to wait (default {WAIT_S}, at most {WAIT_MAX_S})"}},
                     ["session", "text"]),
    "tasks": ("Your tasks (a Bot's; another Bot's, by its session): scripts your host runs, by hand or as a trigger "
              "fires (a schedule; a git push to a branch of a repo on the host), each one's triggers, form, last run "
              "and version. Their scripts call you mid-run (import baudetask: ask, fallback) when they can't decide "
              "or fail: see task for one's script, task_sdk for what a script can call.", {"session": BOT, "host": BOT_HOST}, []),
    "task": ("One of your tasks: its script, triggers, form and variables (what each's bound to, and a warning for "
             "one bound to what isn't there now), and its latest runs (when, what started each, how long, how it "
             "ended, the version it ran).", {"session": BOT, "host": BOT_HOST, "id": {"type": "string"}}, ["id"]),
    "set_task": ("Make one of your tasks, or change one (by its id; a field left out kept as it was, but triggers and "
                 "form, given, are given whole; variables and bindings too). " + SDK_SAID + " A shell script gets "
                 "its inputs as $BAUDE_IN_<FIELD>. A trigger's payload "
                 "fills a field of the same name, or the one fills maps it to. Saving a new script makes a new "
                 "version.",
                 {"session": BOT, "host": BOT_HOST,
                  "id": {"type": "string", "description": "A task's id, to change it"},
                  "name": {"type": "string"},
                  "runtime": {"type": "string", "enum": ["python", "shell", "bot"],
                              "description": "bot: the script is a prompt you're given as a turn"},
                  "script": {"type": "string"},
                  "form": {"type": "array", "description": "Fields: {name, label?, type: text|number|bool|choice, "
                                                           "choices?, default?, required?}: what running it needs, "
                                                           "never a free-text note", "items": {"type": "object"}},
                  "triggers": {"type": "array", "description": "{kind: schedule, every (minutes) or at (HH:MM) and "
                                                               "days (0 Monday … 6 Sunday)} or {kind: git_push, repo (a "
                                                               "folder on the host), branch, poll_s}; each may have "
                                                               "fills: {field: payload key}. A git push's payload: repo, "
                                                               "branch, before, after, commit, message, author",
                               "items": {"type": "object"}},
                  "variables": {"type": "array", "description": "Variables, each bound once for the task (not per run, "
                                                               "as the form is): {name, type: model|decider|host|"
                                                               "browser_host|terminal_host|kube_context|pod|container|"
                                                               "database|text, description?}",
                                "items": {"type": "object"}},
                  "bindings": {"type": "object", "description": "A variable's name: what it's bound to, {value, "
                                                                "effort? (a model's), host? (the host serving a model), "
                                                                "model? (a decider's), context?, namespace? (a pod's), "
                                                                "container? (a database's)}, or just its value as text; "
                                                                "given, given whole. A model's value is as hosts lists "
                                                                "it; anything else is taken too. One bound to what "
                                                                "isn't there is warned of, and the run starts anyway"},
                  "notify_failure": {"type": "boolean", "description": "A failed run is sent to you (default true)"},
                  "notify_exit": {"type": "boolean", "description": "A run that finishes with exit 0 is told to you, for your information (default false)"},
                  "timeout_s": {"type": "integer"}, "paused": {"type": "boolean"},
                  "stop_on": STOP_ON,
                  "delete": {"type": "boolean", "description": "Delete the task (id)"}}, []),
    "run_task": ("Run one of your tasks now, its form filled from inputs (the rest by default). Your own task's run "
                 "comes back at once, unless wait is true: then it waits until it ends or asks you (you answer once "
                 "this turn's over). Another Bot's task waits until it ends, unless wait is false. Gives its record "
                 "and log; task_run reads it again.",
                 {"session": BOT, "host": BOT_HOST, "id": {"type": "string"}, "inputs": {"type": "object"},
                  "stop_on": STOP_ON,
                  "wait": {"type": "boolean", "description": "Wait for the run to end. Default: false for your own "
                                                             "task, true for another Bot's"}}, ["id"]),
    "inline_task": ("Run a script now, once, as one of your tasks runs, with no task saved (set_task saves one). "
                    + SDK_SAID + " Its asks are put to you; what say(text, pictures=) shows comes back to you as "
                    "images. For waits and fixed sequences, not "
                    "where you'd look between steps. It waits until the run ends or asks you (you answer once this "
                    "turn's over), unless wait is false: then you're told as it ends. Gives its record, log and the "
                    "latest pictures it said; task_run reads it again. Kept in your runs as the task \"inline\".",
                    {"session": BOT, "host": BOT_HOST, "script": {"type": "string"},
                     "runtime": {"type": "string", "enum": ["python", "shell", "bot"],
                                 "description": "python if none; bot: the script is a prompt you're given as a turn"},
                     "name": {"type": "string", "description": "What its run is called"},
                     "inputs": {"type": "object"}, "timeout_s": {"type": "integer"}, "stop_on": STOP_ON,
                     "wait": {"type": "boolean", "description": "Wait for the run to end. Default: true"}},
                    ["script"]),
    "task_sdk": ("The reference of what a task's Python script can call (import baudetask), as site/docs/tasks.md "
                 "has it: with no topic, how calls work, the run's own calls (inputs, say, ask, inbox, agent, decide, "
                 "secret...) and a list of the rest; with a topic (a word of a section's heading, or a call's name: "
                 "emission, terminal, kube, docker, db, sessions, inbox, decide...), those sections whole.",
                 {"topic": {"type": "string", "description": "A word of a section's heading, or a call's name"}}, []),
    "task_run": ("One run of one of your tasks, and its log.",
                 {"session": BOT, "host": BOT_HOST, "run": {"type": "string"}}, ["run"]),
    "answer_task": ("Answer an ask of one of your tasks' runs whose message says to answer with this tool "
                    "(mcp__mesh__answer_task); the run's id is in its table. With a form, answer is an object of its "
                    "fields (the ask lists them); with none, text. Its run goes on as soon as you've answered: what "
                    "you say besides is only commentary. A wrong answer is refused with what's wrong: call it again. "
                    "A message from a task that doesn't say to use this tool is answered in your reply, not with it.",
                    {"session": BOT, "host": BOT_HOST,
                     "run": {"type": "string", "description": "The asking run's id (its table's run)"},
                     "answer": {"type": "object", "description": "The form's fields, by name: each a text, number, "
                                                                 "true or false, or one of a choice's choices"},
                     "text": {"type": "string", "description": "The answer to an ask with no form"}}, ["run"]),
    "answer_ask": ("Answer an ask in a person's Inbox whose message says to answer with this tool "
                   "(mcp__mesh__answer_ask): press one of its buttons, by its index, with its form's values. An ask "
                   "sent to you is answered at once: its task is told, and the ask leaves every Inbox. One of your own "
                   "task's is only proposed: the person sees your answer and confirms it. A wrong answer is refused "
                   "with what's wrong: call it again.",
                   {"ask": {"type": "string", "description": "The ask's id (its message says it)"},
                    "host": {"type": "string", "description": "The ask's host, if its message names one (an ask "
                                                              "forwarded to you from another host); this one if none"},
                    "button": {"type": "integer", "description": "The button's index (its message lists them)"},
                    "values": {"type": "object", "description": "The form's fields, by name: each a text, number, "
                                                                "true or false, or one of a choice's choices"}},
                   ["ask", "button"]),
    "revise_ask": ("Put a new version of an ask your task raised in a person's Inbox (its message says its id): what "
                   "it says, its buttons, its form. A field left out stays as it was. The person sees it at once.",
                   {"ask": {"type": "string", "description": "The ask's id"},
                    "title": {"type": "string", "description": "What it's called in the Inbox's list"},
                    "body": {"type": "string", "description": "What it says, in Markdown; ![alt](name) shows one of "
                                                              "its pictures"},
                    "buttons": {"type": "array", "description": "Its buttons, each {label, style?: primary|secondary|"
                                                                "blue|teal|green|yellow|orange|red|pink|purple|slate, "
                                                                "picture?: a picture's name}",
                                "items": {"type": "object"}},
                    "form": {"type": "array", "description": "Its form's fields, each {name, type: text|number|bool|"
                                                             "choice, label?, choices?, default?, required?}",
                             "items": {"type": "object"}}}, ["ask"]),
    "call_op": ("Call one of a host's wire operations (schema/types: one no other tool of these covers), with its "
                "arguments: never through Bash. Shown as the operation with its arguments as a table. The host judges "
                "it as it would any request of yours (its access rules).",
                {"op": {"type": "string", "description": "The operation's name, as the wire has it (e.g. "
                                                         "\"accounts\", \"deps\", \"kube\")"},
                 "args": {"type": "object", "description": "Its arguments, by name (op, req and the like are the "
                                                           "tool's)"},
                 "host": {"type": "string", "description": "A host's id or name (hosts); this one if none"},
                 "timeout_s": {"type": "integer", "description": "How long to wait for its answer (default 30)"}},
                ["op"]),
}
ASKED = ("set_task", "run_task", "inline_task", "call_op", "start_session")  # (run code on the host, or anything:
# asked about as Bash is, by the chat's permission mode; a session the person didn't ask for, asked about always: Do
# Here or New Session, BaudeInternal#453)
NEW_SESSION = f"mcp__{NAME}__start_session"
IMAGES = "_images"  # (a tool's answer's pictures ({name, mime, data}): given as images after its JSON, not in it)
OWN_FIELDS = ("op", "req", "as", "as_meta", "as_agent")  # (what call_op sets itself, never its args)


def _channel(where, timeout=10, as_=None, meta=False, agent=None):
    ch, info = wire.reach(where, timeout=timeout, as_=as_, meta=meta, agent=agent)
    return ch, info or {}


CALL = threading.local()  # (the tool call a thread's running: .cancel, the event its cancel sets)


class Mesh:
    """The mesh as this host's process has it (this chat's: me, its session id, or meta: a head's Meta's, in no chat;
    socket: that host process's, if it isn't this user's usual one; agent: an agent outside the apps', by its name:
    baude-mcp's)."""

    def __init__(self, me=None, socket=None, meta=False, agent=None):
        self.me, self.meta, self.agent = me, meta, agent
        if socket is None and not me and os.environ.get("BAUDE_TASK_RUN"):  # (inside a task's run: its host's)
            socket = os.environ.get("BAUDE_SOCKET") or None
        self.local = {"via": "unix", "path": socket} if socket else {"via": "local"}
        self.relay = {"path": socket} if socket else {}  # (a member reached through that host process)

    def here(self):
        ch, info = self.channel(self.local)
        ch.close()
        return info

    def hosts(self):
        here = self.here()
        out = [{"id": here.get("id"), "name": here.get("name"), "here": True, "reachable": True,
                "models": [m.get("value") for m in here.get("models") or []]}]
        members = (here.get("mesh") or {}).get("members") or []
        found = [{"id": m.get("id"), "name": m.get("name"), "here": False, "reachable": False, "models": []}
                 for m in members]
        gone = [{"id": m.get("id"), "name": m.get("name"), "here": False, "reachable": False, "models": [],
                 "error": "out of reach now (restarting, say)"} for m in (here.get("mesh") or {}).get("gone") or []]

        def look(entry):  # (each at once: one that's down takes its time without holding up the rest)
            try:
                ch, info = self.channel({"via": "mesh", "host": entry["id"], **self.relay})
                ch.close()
                entry.update(reachable=True, models=[x.get("value") for x in info.get("models") or []])
            except (OSError, KeyError, ValueError) as e:
                entry["error"] = str(e)
        threads = [threading.Thread(target=look, args=(e,), daemon=True) for e in found if e["id"]]
        for t in threads:
            t.start()
        for t in threads:
            t.join(30)
        return out + found + gone

    def subscriptions(self, a):
        """Each host's subscriptions (a host's, by its id or name, if a says one; else every reachable host's), with
        the models of the host each runs: [{host, host_name, subscriptions: [{id, provider, name, kind, default,
        disabled, models}]}], a host that couldn't be asked with error instead."""
        places = self.places(a.get("host"))
        out = [{"host": i, "host_name": n} for i, n, _w in places]

        def look(entry, where):
            try:
                ch, info = self.channel(where)
                ch.close()
                entry.update(host=info.get("id"), host_name=info.get("name"),
                             subscriptions=subscriptions_of(info, self.request(where, {"op": "accounts",
                                                                                       "what": "list"})))
            except (OSError, ValueError, KeyError) as e:
                entry["error"] = str(e)
        threads = [threading.Thread(target=look, args=(e, p[2]), daemon=True) for e, p in zip(out, places)]
        for t in threads:
            t.start()
        for t in threads:
            t.join(30)
        return out

    def places(self, host=None):
        """[(its id, its name, where it is)] for a host (by its id or name), or for every reachable one, this one
        first."""
        if host:
            where = self.where(host)
            return [(where.get("host"), host, where)]
        listed = self.hosts()
        here = next((h for h in listed if h["here"]), {})
        return [(here.get("id"), here.get("name"), self.local)] + [
            (h["id"], h.get("name"), {"via": "mesh", "host": h["id"], **self.relay})
            for h in listed if not h["here"] and h["reachable"]]

    def where(self, host):
        """Where a host is (wire.reach's), by its id or name; this one for none."""
        if not host:
            return self.local
        here = self.here()
        if host in (here.get("id"), here.get("name")):
            return self.local
        view = here.get("mesh") or {}
        for m in (view.get("members") or []) + (view.get("gone") or []) + (view.get("links") or []):
            if host in (m.get("id"), m.get("name")) and m.get("id") and m["id"] not in (view.get("inactive") or []):
                # (one out of reach now: reached once it's back; one deactivated here: not at all)
                return {"via": "mesh", "host": m["id"], **self.relay}
        raise ValueError(f"no host {host!r} in the mesh: hosts lists them")

    def again(self, where, end):
        """(channel, info) for where, tried every AGAIN_S till end (monotonic): a host restarting is back in a while.
        OSError, the last one's, once it's not been reached by then."""
        while True:
            try:
                return self.channel(where)
            except (OSError, ValueError) as e:
                if time.monotonic() + AGAIN_S > end:
                    raise OSError(str(e)) from None
            time.sleep(AGAIN_S)

    def named(self, where):
        """The host where is, as a reply names it: {host: its id, host_name}; as much as is known, never an error
        (asked before the call, not after: a reply's never lost to this host process restarting meanwhile)."""
        try:
            here = self.here()
        except (OSError, ValueError):
            return {"host": where.get("host"), "host_name": None}
        if where.get("host") is None:
            return {"host": here.get("id"), "host_name": here.get("name")}
        view = here.get("mesh") or {}
        m = next((m for m in (view.get("members") or []) + (view.get("gone") or []) if m.get("id") == where["host"]),
                 {})
        return {"host": where["host"], "host_name": m.get("name")}

    def call_op(self, a):
        """call_op: one of a host's wire operations, with its arguments (BaudeInternal#327): its answer, as it
        gave it (an error's said)."""
        op = a.get("op")
        if not isinstance(op, str) or not op.strip():
            raise ValueError("call_op needs an op")
        args = a.get("args") if isinstance(a.get("args"), dict) else {}
        msg = {"op": op.strip(), **{k: v for k, v in args.items() if k not in OWN_FIELDS}}
        timeout = a.get("timeout_s") if isinstance(a.get("timeout_s"), int) and 0 < a["timeout_s"] <= 600 else 30
        got = self.request(self.where(a.get("host")), msg, timeout=timeout)
        if got.get("op") == "error":
            raise ValueError(wire.said(got) or "the host said no")
        return {k: v for k, v in got.items() if k != "req"}

    def request(self, where, msg, timeout=30):
        ch, _info = self.channel(where)
        cancel, done = getattr(CALL, "cancel", None), threading.Event()
        if cancel is not None:  # (the model's call cancelled: this connection closed, its host told)
            def watch():
                while not done.is_set():
                    if cancel.wait(0.2):
                        try:
                            ch.sock.shutdown(socket.SHUT_RDWR)
                        except OSError:
                            pass
                        return
            threading.Thread(target=watch, daemon=True).start()
        try:
            ch.sock.settimeout(timeout)
            ch.send({**msg, "req": 1})
            while (r := ch.reply()) is not None:
                if r.get("req") == 1:
                    if r.get("op") == "error":
                        raise ValueError(wire.said(r))
                    return r
            raise OSError("lost the connection to the host before it answered")
        finally:
            done.set()
            ch.close()

    def sessions(self, where):
        """A host's chats, archived ones too."""
        return self.request(where, {"op": "subscribe", "archived": True})["sessions"]

    def find(self, session, host=None, bots=False):
        """(where, its listing) for a session, on host or wherever in the mesh it is (bots: a Bot's name too, as
        chats lists it, its case aside)."""
        named, key = [], str(session).strip().casefold()
        for _id, _name, where in self.places(host):
            try:
                listed = self.sessions(where)
            except (OSError, ValueError):  # (one that's gone meanwhile: the others looked in still)
                if host:
                    raise
                continue
            for s in listed:
                if s["id"] == session:  # (an id first, wherever it is: a name never takes its place)
                    return where, s
                if bots and s.get("bot") and (s["bot"].get("name") or "").strip().casefold() == key:
                    named.append((where, s))
        if len(named) == 1:
            return named[0]
        if named:
            raise ValueError(f"{len(named)} Bots are called {session}: give its session id, or its host "
                             f"(chats lists them, bots: true)")
        raise ValueError(f"no {'Bot' if bots else 'chat'} {session} {'on ' + host if host else 'in the mesh'}: "
                         f"chats lists them{' (bots: true)' if bots else ''}")

    def channel(self, where, timeout=10):
        """(channel, info) for where, as from this chat (relay's as, or on its host's socket hello's): what's sent on
        it is from this chat, and its host judges it as the member that started the chat, if one did (access)."""
        return _channel(where, timeout, self.me, self.meta, self.agent)

    def ask(self, where, session, text, wait=True, timeout_s=WAIT_S, title=None, notify=True):
        """text sent to a session, from this chat (input's as); its answer (the turn's result) waited for, unless not
        wait (then sent this chat once it's there, unless not notify: _answer)."""
        ch, _info = self.channel(where)
        try:
            ch.send({"op": "attach", "session": session, "live": True, "answers": False, "req": 1})
            got = ch.reply()
            if not got or got.get("op") != "attached":
                raise ValueError(wire.said(got) or "the host didn't answer")
            ch.keep_alive()
            busy = (got.get("session") or {}).get("state") == "working"  # (it's at a turn: this one's answer's next)
            offset = self.request(where, {"op": "transcript", "session": session, "offset": 0, "limit": 1})["size"] \
                if wait or notify else 0  # (its chat as far as it's written before this: what's said to it is after)
            sent = said_to(session, text, self.me, self.meta, self.agent)
            ch.send(sent)
        except BaseException:
            ch.close()
            raise
        return self._answer(ch, where, session, wait, timeout_s, skip=1 if busy else 0, req=sent, text=text,
                            kind="chat", offset=offset, title=title, notify=notify)

    def _answer(self, ch, where, session, wait, timeout_s, skip=0, req=None, text=None, kind="subagent", offset=0,
                end=None, title=None, notify=False, asks=False, skip_first=None, kept=False):
        """The turn's answer, read off ch (attached, live; closed by the end), or as far as it got. skip: the answers
        of turns before it, to pass by; req: the input sent, its error the answer at once; text: what the turn was
        asked, what its answer comes after in the chat, past offset (its transcript's size as it was asked); end:
        when the wait's over (monotonic), if not timeout_s from now. Its host gone meanwhile (restarting, say; ch
        None: from the start): reached again (BACK_S) and the session looked at (_chat). Its turn going on: followed
        again, the turns before it passed by. Done meanwhile: its answer read from the chat. Cut short at the turn
        (its claude stopped by that restart): said so, interrupted. Cut before its claude had what it was asked:
        sent again (req, or text, from this chat). This chat's host is told what it waits on meanwhile (waiting;
        title: the chat's, for what it's held as). Not waited for (not wait), but notify: this chat's host told to
        follow it, and send this chat its answer as a message from it once there's one (waiting's notify); kept: this
        chat's host following it for that, which keeps its wait itself. asks: a permission or a question it waits on
        its user for, at the turn followed, ends it too (asking: the tool's name). skip_first: the turns before it as
        it was sent (skip's), for the first look at a chat that doesn't show it yet: its turn going on is its own, not
        another's, if it was idle as it was sent."""
        host = where.get("host") if where.get("via") == "mesh" else None

        def sent(**more):
            notified = notify and self.waiting(host, session, kind, text, offset, time.monotonic() + NOTIFY_S,
                                               title=title, notify=True, key=str(uuid.uuid4()), skip=skip)
            return {"session": session, "sent": True, **more, **({"notify": True} if notified else {})}
        if not wait and req is None:
            if ch is not None:
                ch.close()
            return sent()
        if end is None:
            end = time.monotonic() + max(5, min(int(timeout_s or WAIT_S), WAIT_MAX_S))
        said, told = [], wait and not kept and self.waiting(host, session, kind, text, offset, end, title=title)
        again = req  # (sent again as it was; else what it was asked, from this chat)
        try:
            while True:
                if ch is None:
                    if not wait:  # (sent and not waited for: not followed here, nor matched to what's said in it)
                        return sent(lost=True)
                    ch, got = self.reattach(where, session, min(end, time.monotonic() + BACK_S))
                    if ch is None:
                        return {"session": session, "answer": None, "lost": True, "said_so_far": cut(said),
                                "error": got}
                    s = got.get("session") or {}
                    stopped = bool(s.get("cut"))
                    working = s.get("state") in ("working", "waiting") and not stopped
                    chat = self._chat(where, session, text, offset)
                    if chat["asked"]:  # (taken: its turn's going on, or over)
                        req = None
                        if stopped and not chat["next"]:
                            return {"session": session, "host": host, "answer": None,
                                    "said_so_far": cut([chat["said"]]),
                                    "interrupted": "Its host process restarted as it worked, which stopped it at this "
                                                   "turn. To carry it on, message_chat it (this session); read_chat "
                                                   "shows how far it got."}
                        if chat["next"] or not working:  # (its turn ended while its host was out of reach)
                            return {"session": session, "answer": cut([chat["answer"]]), "error": False}
                        if asks and (tool := asked_tool(got.get("asks"))) is not None:  # (asking at it already)
                            return {"session": session, "answer": None, "asking": tool,
                                    "said_so_far": cut([chat["said"]])}
                        skip, said = 0, []
                    elif stopped and text is not None:  # (its host stopped before its claude had it: sent again)
                        req, skip, said = again or said_to(session, text, self.me, self.meta, self.agent), 0, []
                        ch.send(req)
                    else:  # (not written yet: the turn it's at is another's, or it's next)
                        skip, said = (skip_first if skip_first is not None else 1 if working else 0), []
                    skip_first = None
                ch.sock.settimeout(wire.SILENT_S)
                for msg in ch:
                    if time.monotonic() > end:
                        return {"session": session, "answer": None, "still_working": True, "said_so_far": cut(said)}
                    if msg.get("op") == "exited" and msg.get("session") == session:
                        return {"session": session, "answer": None, "exited": msg.get("code"), "said_so_far": cut(said)}
                    if req is not None and msg.get("req") == req["req"]:  # (what was sent: taken, or not)
                        if msg.get("op") == "error":
                            raise ValueError(wire.said(msg) or "the host didn't take it")
                        req = None
                        if not wait:
                            return sent()
                        continue
                    if msg.get("op") != "claude" or msg.get("session") != session:
                        continue
                    m = msg.get("msg") or {}
                    if asks and not skip and (tool := asked_tool([m])) is not None:
                        return {"session": session, "answer": None, "asking": tool, "said_so_far": cut(said)}
                    if m.get("type") == "assistant":
                        said += [b.get("text") for b in (m.get("message") or {}).get("content") or []
                                 if isinstance(b, dict) and b.get("type") == "text" and b.get("text")]
                    elif m.get("type") == "result" and skip:  # (the turn it was at when this was sent: not its answer)
                        skip, said = skip - 1, []
                    elif m.get("type") == "result":
                        answer = m.get("result") if isinstance(m.get("result"), str) else "\n".join(said)
                        return {"session": session, "answer": cut([answer]), "error": bool(m.get("is_error"))}
                ch.close()
                ch = None
        finally:
            if ch is not None:
                ch.close()
            if told:
                self.waiting(host, session, kind, text, offset, end, done=True, title=title)

    def reattach(self, where, session, end):
        """(channel, attached) for a session whose host went, once it's back (till end, monotonic; one stopping,
        waited for too): attached live again (the channel's info, its host's hello's: its version or ops). (None, what's wrong) if it isn't, or
        the session's not there."""
        while True:
            try:
                ch, info = self.again(where, end)
                ch.info = info
                ch.sock.settimeout(30)
                ch.send({"op": "attach", "session": session, "live": True, "answers": False, "req": 1})
                got = ch.reply()
            except OSError as e:
                return None, f"lost the connection to its host, and it didn't come back in time: {e}"
            if got and got.get("op") == "attached":
                ch.keep_alive()
                return ch, got
            ch.close()
            error = wire.said(got)
            if error and "host process is stopping" not in error:
                return None, error
            if time.monotonic() + AGAIN_S > end:
                return None, "lost the connection to its host, and it didn't come back in time"
            time.sleep(AGAIN_S)

    def waiting(self, host, session, kind, text, offset, end, done=False, title=None, notify=False, key=None,
                skip=None):
        """This chat's host told what its agent waits on (waits_on: session, on host, None for that one), or that it's
        done: kept there, so if it restarts meanwhile, which stops this, the answer's sent to this chat once there's
        one. notify: one it doesn't wait on, which its host follows at once, and sends this chat as a message from it
        (key: its own, among others on that chat; skip: the turns before it as it was sent). Told: True."""
        if not self.me:
            return False
        try:
            self.request(self.local, {"op": "waits_on", "session": self.me, "done": done, "on": {
                "host": host, "session": session, "kind": kind, "text": text, "offset": offset,
                **({"title": title} if title is not None else {}), **({"notify": True} if notify else {}),
                **({"key": key} if key else {}), **({"skip": skip} if skip is not None else {}),
                "until": time.time() + end - time.monotonic()}},
                timeout=10)
            return True
        except (OSError, ValueError):  # (a host before waits_on keeps none: a restart of it ends the wait)
            return False

    def follow(self, wait, asks=False):
        """What a wait (waits_on's) that its chat's host restarted in would have given, once there's an answer (by
        its end, until): for that host, started again; or, a notify one's, followed for it from the start (asks:
        till a permission it waits on, too)."""
        where = {"via": "mesh", "host": wait["host"], **self.relay} if wait.get("host") else self.local
        named, left = self.named(where), float(wait.get("until") or 0) - time.time()
        if left <= 0:
            return {"session": wait["session"], "answer": None, **named,
                    "expired": "The wait ran out as this chat's host restarted: read_chat shows whether it's answered "
                               "since."}
        return {**self._answer(None, where, wait["session"], True, left, text=wait.get("text"), kind=wait.get("kind"),
                               offset=int(wait.get("offset") or 0), end=time.monotonic() + left,
                               title=wait.get("title"), asks=asks,
                               skip_first=wait.get("skip"), kept=bool(wait.get("notify"))), **named}

    def start_session(self, a):
        """A chat started on a host with the task, attached to as it starts (nothing it says missed), its answer
        waited for. Its host out of reach, or gone as it's started (restarting, say): reached again and started again
        (BACK_S), unless it took it before it went (_started: the start's own start_key)."""
        params = {"op": "start", "prompt": a["prompt"], "title": a.get("title") or " ".join(a["prompt"].split())[:60],
                  "mode": a.get("mode") or "auto",
                  "attach": True, "answers": False, "start_key": str(uuid.uuid4()), "req": 1}
        for k in ("model", "cwd", "browser_profile"):
            if a.get(k):
                params[k] = a[k]
        if (bot_of := bot_lineage()) is not None:  # (a Bot's chat's, or its subchat's: the Bot's still, BaudeInternal#339)
            params["bot_of"] = bot_of
        if a.get("account") is not None:
            params["account"] = a["account"]
        where, wait, timeout_s = self.where(a.get("host")), a.get("wait", True), a.get("timeout_s") or WAIT_S
        notify = a.get("notify", True) is not False
        if self.me:
            params["spawned_by"] = params["as"] = self.me  # (its task's from this chat: its host says so)
        elif self.meta:
            params["as_meta"] = True  # (from Meta: held to Auto at most too)
        else:  # (baude-mcp's, inside a Bot's task's run: under that Bot, and the run's on its own host)
            params.update(wire.from_task(here=where == self.local))
        named = self.named(where)
        end, dropped = time.monotonic() + BACK_S, False
        while True:
            try:
                ch, _info = self.again(where, end)
            except OSError as e:
                raise OSError(f"{a.get('host') or 'this host'} wasn't reached within {BACK_S} s: {e}") from None
            if dropped:
                if (sid := self._started(where, params["start_key"])) is not None:  # (taken before it went)
                    ch.close()
                    return {**self._answer(None, where, sid, wait, timeout_s, text=a["prompt"], title=params["title"],
                                           notify=notify), **named}
            try:
                ch.sock.settimeout(60)
                ch.send(params)
                while (r := ch.reply()) is not None and r.get("req") != 1:
                    pass
            except OSError:
                r = None
            if r is not None and r.get("op") != "error":
                ch.keep_alive()
                return {**self._answer(ch, where, r["session"]["id"], wait, timeout_s, text=a["prompt"],
                                       title=params["title"], notify=notify), **named}
            ch.close()
            if r is not None and "host process is stopping" not in (r.get("error") or ""):
                raise ValueError(wire.said(r) or "the host didn't take it")
            dropped |= r is None  # (gone before it answered: started there, or not)
            if time.monotonic() + AGAIN_S > end:
                raise OSError(f"lost the connection to its host while the subagent was starting, and it didn't come back within {BACK_S} s")
            time.sleep(AGAIN_S)

    def _started(self, where, key):
        """The id of the session a start made before its host went, if it did: the one with its start_key."""
        try:
            listed = self.sessions(where)
        except (OSError, ValueError):
            return None
        return next((s["id"] for s in listed if s.get("start_key") == key), None)

    def _bot_at(self, a):
        """(where, session id) of the Bot a tool's for: a's session (an id or a Bot's name, on a's host or wherever in
        the mesh it is), else yours (your Bot's, from its subchat: on the Bot's host)."""
        lineage, sid = bot_lineage(), a.get("session")
        if lineage and (not sid or sid == lineage["id"]):
            return self.where(lineage.get("host")), lineage["id"]
        if not sid or sid == self.me:
            if not self.me:
                raise ValueError("which Bot's? (session)")
            return self.local, self.me
        where, found = self.find(sid, a.get("host"), bots=True)
        return where, found["id"]

    def bot_docs(self, a):
        where, sid = self._bot_at(a)
        msg = {"op": "bot_docs", "session": sid, "action": a["action"]}
        for key in ("path", "text"):
            if key in a:
                msg[key] = a[key]
        got = self.request(where, msg)
        return {k: got[k] for k in ("entries", "path", "text") if k in got}

    def tasks(self, a):
        where, sid = self._bot_at(a)
        return self.request(where, {"op": "tasks", "session": sid})["tasks"]

    def task(self, a):
        where, sid = self._bot_at(a)
        got = self.request(where, {"op": "task", "session": sid, "id": a["id"], "script": True})
        return {"task": got["task"], "runs": got.get("runs") or []}

    def set_task(self, a):
        where, sid = self._bot_at(a)
        if a.get("delete"):
            self.request(where, {"op": "tasks", "session": sid, "delete": a.get("id") or ""})
            return {"deleted": a.get("id")}
        task = {k: a[k] for k in ("id", "name", "runtime", "script", "form", "triggers", "variables", "bindings",
                                  "notify_failure", "notify_exit", "timeout_s", "paused", "stop_on") if k in a}
        if a.get("id"):  # (fields left out: as they were)
            old = self.request(where, {"op": "task", "session": sid, "id": a["id"]})["task"]
            task = {**{k: old.get(k) for k in ("name", "runtime", "form", "triggers", "variables", "bindings",
                                               "notify_failure", "notify_exit", "timeout_s", "paused", "stop_on")},
                    **task}
        got = self.request(where, {"op": "tasks", "session": sid, "set": task})
        return next(t for t in got["tasks"] if t["id"] == got.get("saved"))

    def run_task(self, a, once=None):
        """once: inline_task's script and what goes with it, run in place of a task."""
        where, sid = self._bot_at(a)
        own = sid == self.me or (bot_lineage() or {}).get("id") == sid
        wait = a.get("wait", not own or once is not None) is True
        run = self.request(where, {"op": "run_task", "session": sid, **(once or {"id": a["id"]}),
                                   **({"stop_on": a["stop_on"]} if a.get("stop_on") and not once else {}),
                                   "inputs": a.get("inputs") or {}, "waited": own and wait})["run"]
        end = time.monotonic() + WAIT_MAX_S
        while wait and time.monotonic() < end:
            got = self._task_run(where, sid, run["id"], pictures=False)
            if got["run"]["status"] not in ("running", "asking") or own and got["run"]["status"] == "asking":
                break
            time.sleep(1)
        return self._task_run(where, sid, run["id"])

    def inline_task(self, a):
        return self.run_task(a, {k: a[k] for k in ("script", "runtime", "name", "timeout_s", "stop_on")
                                 if a.get(k) is not None})

    def task_sdk(self, a):
        from baudelib import tasksdk
        return tasksdk.reference(a.get("topic"))

    def task_run(self, a):
        return self._task_run(*self._bot_at(a), a["run"])

    def _task_run(self, where, sid, run, pictures=True):
        """A run of a Bot's task as its host has it now (where: as _bot_at found it, once: run_task's waits too), and
        the latest pictures its script said (pictures: not while it's only watched)."""
        got = self.request(where, {"op": "task_run", "session": sid, "run": run, "pictures": pictures})
        return {"run": got["run"], "log": got.get("log") or [], IMAGES: got.get("pictures") or []}

    def answer_task(self, a):
        where, sid = self._bot_at(a)
        msg = {"op": "answer_task", "session": sid, "run": a["run"], **{k: a[k] for k in ("answer", "text") if k in a}}
        got = self.request(where, msg)
        return {k: got[k] for k in ("task", "run", "values", "text") if k in got}

    def answer_ask(self, a):
        self.request(self.where(a.get("host")), {"op": "inbox_press", "ask": a["ask"], "button": a["button"],
                                                 "values": a.get("values") or {}, "as": self.me})
        return {"ask": a["ask"]}

    def revise_ask(self, a):
        got = self.request(self.local, {"op": "inbox_revise", "ask": a["ask"],
                                        **{k: a[k] for k in ("title", "body", "buttons", "form") if k in a}})
        return {"ask": got["ask"], "version": got["version"]}

    def chats(self, a):
        out = []
        for s in self.sessions(self.where(a.get("host"))):
            if not s.get("bot") and (a.get("bots") or s.get("draft")):  # (a draft: a new chat not written in yet)
                continue
            out.append({"id": s["id"], "title": s.get("title"), "state": s.get("state"),
                        "bot": (s.get("bot") or {}).get("name"), "cwd": s.get("cwd"), "model": s.get("model")})
        return sorted(out, key=lambda s: s["id"] != self.me)[:200]

    def read_chat(self, a):
        where, _s = self.find(a["session"], a.get("host"))
        said, offset = [], a.get("offset")
        offset = offset if isinstance(offset, int) and not isinstance(offset, bool) and offset >= 0 else None
        for who, text, _tool in self._records(where, a["session"], offset):
            if not text.strip():
                continue
            if said and said[-1]["who"] == who:  # (a reply in pieces, as claude writes one: one message)
                said[-1]["text"] += "\n" + text
            else:
                said.append({"who": who, "text": text})
        n = max(1, int(a.get("last") or 6))
        return {"session": a["session"], "messages": [{**m, "text": cut([m["text"]])}
                                                      for m in (said[:n] if offset is not None else said[-n:])]}

    def search_chats(self, a):
        """search_chats: each host's own search (its op), together, the newest first."""
        query = a.get("query")
        if not isinstance(query, str) or not query.strip():
            raise ValueError("query: the text to look for")
        limit = max(1, min(int(a.get("limit") or SEARCH_LIMIT), SEARCH_MAX))
        msg = {"op": "search_chats", "query": query, "regex": a.get("regex") is True, "bots": a.get("bots") is True,
               "limit": limit}
        if isinstance(a.get("days"), (int, float)) and not isinstance(a.get("days"), bool) and a["days"] > 0:
            msg["since"] = time.time() - a["days"] * 86400
        hits, missed = [], []

        def one(_id, name, where):
            try:
                got = self.request(where, msg, timeout=120)
            except (OSError, ValueError) as e:
                missed.append({"host": name, "error": str(e)})
                return
            hits.extend({"host": name, **h} for h in got.get("hits") or [])
        threads = [threading.Thread(target=one, args=p, daemon=True) for p in self.places(a.get("host"))]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        hits.sort(key=lambda h: transcripts.ref_epoch(h.get("at")) or 0, reverse=True)
        return {"hits": hits[:limit], **({"missed": missed} if missed else {})}

    def _records(self, where, session, offset=None):
        """A chat's messages, in order: [(who, text, tool)] (tool: a call of a tool's, or its result, is in it). From
        offset in its transcript to its end, if it's given; else from the last 2 MiB."""
        size = self.request(where, {"op": "transcript", "session": session, "offset": 0, "limit": 1})["size"]
        at = max(0, size - (2 << 20)) if offset is None else min(int(offset), size)
        data = b""
        while True:
            got = self.request(where, {"op": "transcript", "session": session, "offset": at, "limit": 4 << 20})
            data += base64.b64decode(got.get("data") or "")
            if got.get("next", at) <= at or got["next"] >= got.get("size", 0) or len(data) > 64 << 20:
                break
            at = got["next"]
        out = []
        for line in data.decode("utf-8", "replace").splitlines():
            try:
                got = transcripts.said(json.loads(line))
            except ValueError:
                continue
            if got is not None:
                out.append(got[:3])
        return out

    def _chat(self, where, session, text=None, offset=0):
        """How far a chat's got with what it was asked (text, the first message of yours that's it past offset; its
        last message of yours, if None): {asked: it's there, answer: what it said last after it (after its last
        tool's), said: all it said after it, next: another message of yours came after it (its turn's over)}."""
        try:
            records = self._records(where, session, offset)
        except (OSError, ValueError, KeyError):
            records = []
        at = None
        for i, (who, said, tool) in enumerate(records):
            if who == "user" and not tool and said.strip() and \
                    (text is None or wire.unsaid(said).strip() == text.strip()):  # (as from this chat, too)
                at = i
                if text is not None:
                    break
        if at is None:
            return {"asked": False, "answer": None, "said": "", "next": False}
        said, last, after = [], [], False
        for who, words, tool in records[at + 1:]:
            if who == "user" and not tool and words.strip():  # (another message of yours: another turn)
                after = True
                break
            if who == "assistant":
                said += [words] if words.strip() else []
                last = [] if tool else last + ([words] if words.strip() else [])
        return {"asked": True, "answer": "\n".join(last), "said": "\n".join(said), "next": after}

    def message_chat(self, a):
        if a["session"] == self.me:
            raise ValueError("that's this chat")
        where, s = self.find(a["session"], a.get("host"), bots=True)  # (a Bot by its name too, as the Bot tools: #481)
        if s["id"] == self.me:
            raise ValueError("that's this chat")
        named = self.named(where)
        return {**self.ask(where, s["id"], a["text"], a.get("wait", True), a.get("timeout_s") or WAIT_S,
                           title=(s.get("bot") or {}).get("name") or s.get("title"),
                           notify=a.get("notify", True) is not False), **named}


PROVIDERS = ("claude", "codex", "antigravity")  # (accounts.PROVIDERS: the providers a subscription is of)
CODEX = "codex/"  # (a Codex model's value's start: models.model_program's)
ANTIGRAVITY = "antigravity/"


def subscriptions_of(info, got):
    """A host's subscriptions (its hello's info; got: its accounts list's answer), each with the models of the host's
    it runs: its CLI's own sign-in (id "") for each provider whose program the host has (Antigravity's only when
    signed in), then its accounts. An error the answer says, ValueError."""
    if got.get("error"):
        raise ValueError(got["error"])
    other = {m.get("value") for p in info.get("providers") or [] for m in p.get("models") or []}
    runs = {p: [] for p in PROVIDERS}
    for m in info.get("models") or []:
        v = m.get("value")
        if isinstance(v, str) and v not in other and not v.startswith("agent/"):  # (a provider's, another member's)
            runs["codex" if v.startswith(CODEX) else "antigravity" if v.startswith(ANTIGRAVITY) else "claude"].append(v)
    defaults, off = got.get("defaults") or {}, set(got.get("disabled") or ())
    missing = got.get("missing") or {}
    has = {"claude": bool(got.get("claude_cli")) or bool(runs["claude"]),
           "codex": "codex" not in missing,
           "antigravity": "antigravity" not in missing and bool(got.get("antigravity_cli"))}
    cli = [{"id": "", "provider": p, "name": wording.say("subscriptions.cli_default"), "kind": "cli"}
           for p in PROVIDERS if has[p]]
    from baudelib.accounts import usage_key
    last = got.get("last_usage") or {}

    def usage(a):
        """Its limits as last read ([{window, percent, resets?, read}]): a Bot spawning work can steer clear of one
        near its limit (BaudeInternal#538). [] where none's been read."""
        read = last.get(usage_key(a["provider"], a["id"])) or {}
        return [{"window": u.get("key") or u.get("name"), "percent": u.get("percent"),
                 **({"resets": u["resets"]} if u.get("resets") is not None else {}), "read": read.get("read")}
                for u in read.get("usage") or [] if isinstance(u, dict) and u.get("percent") is not None]
    return [{**{k: a.get(k) for k in ("id", "provider", "name", "kind")},
             "default": defaults.get(a["provider"], "") == a["id"],
             "disabled": (a["id"] or ("codex" if a["provider"] == "codex" else
                                      "antigravity" if a["provider"] == "antigravity" else "")) in off,
             "models": runs.get(a["provider"]) or [], "usage": usage(a)}
            for a in cli + [a for a in got.get("accounts") or [] if a.get("provider") in PROVIDERS]]


def said_to(session, text, me=None, meta=False, agent=None):
    """The input that says text to a session: from chat me (input's as), if it's a chat's, from Meta (as_meta), or from
    an agent outside the apps, by its name (as_agent)."""
    return {"op": "input", "session": session, "req": 2, **({"as": me} if me else {}),
            **({"as_meta": True} if meta else {}), **({"as_agent": agent} if agent and not me and not meta else {}),
            "msg": {
        "type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}}


def unnotified(schemas):
    """schemas as an agent outside the apps has them (baude-mcp's): no chat of its to send an answer to (notify)."""
    return {n: (d.replace(NOTIFIED, ""), {k: v for k, v in props.items() if k != "notify"}, req)
            for n, (d, props, req) in schemas.items()}


def asked_tool(msgs):
    """The tool a permission (or question) among msgs (control requests) asks its user for, or None."""
    for m in msgs or ():
        r = (m or {}).get("request") or {} if isinstance(m, dict) and m.get("type") == "control_request" else {}
        if r.get("subtype") == "can_use_tool":
            return str(r.get("tool_name") or "")
    return None


def told(wait, got):
    """What a chat's told once a wait of its agent's (waits_on's), cut short by its host's restart, is over: what the
    call would have given."""
    call = "message_chat" if wait.get("kind") == "chat" else "start_session"
    return (f"(Your mcp__{NAME}__{call} call, waiting on chat {wait.get('session')}, was cut short as this chat's host "
            f"process restarted. It was followed up once the host was back: this is what the call would have "
            f"given.)\n\n"
            + json.dumps(got, indent=1, ensure_ascii=False))


def shown(got):
    """What a person's shown of a wait cut short as told says it (a held answer's, beside what its agent's sent): the
    answer (an error result's said so), or what became of it in a line, as Baude's card for the call says it."""
    if isinstance(got.get("answer"), str) and got["answer"].strip():
        return wording.say("held_answer.error", answer=got["answer"]) if got.get("error") is True else got["answer"]
    if got.get("interrupted"):
        return wording.say("held_answer.interrupted")
    if got.get("expired"):
        return wording.say("held_answer.expired")
    if got.get("still_working"):
        return wording.say("held_answer.still_working")
    if "exited" in got:
        return wording.say("held_answer.exited", code=got["exited"]) if got["exited"] is not None else \
            wording.say("held_answer.exited_plain")
    if isinstance(got.get("error"), str) and got["error"].strip():  # (a lost one's too: why)
        return got["error"]
    if got.get("lost"):
        return wording.say("held_answer.lost")
    return wording.say("held_answer.nothing")


def shown_of_told(text):
    """shown for what told said (a held answer kept before heads were shown anything else: its result, after the
    note), or None if it isn't that."""
    try:
        got = json.loads(text.split("\n\n", 1)[1])
    except (IndexError, ValueError):
        return None
    return shown(got) if isinstance(got, dict) else None


def cut(parts):
    text = "\n".join(p for p in parts if p)
    return text if len(text) <= TEXT_MAX else text[:TEXT_MAX] + f"\n(… {len(text) - TEXT_MAX} more characters)"


def listed(schemas=None, server=NAME):
    return [{"name": n, **({"title": t} if (t := toolnames.TITLES.get(server, {}).get(n)) else {}), "description": d,
             "inputSchema": {"type": "object", "properties": props, "required": req}}
            for n, (d, props, req) in (schemas or SCHEMAS).items()]


def serve(me=None, rfile=None, wfile=None, socket=None, meta=False, only=None):
    """The MCP server: a message a line on rfile (stdin), its answers on wfile (stdout), till rfile ends; each call on
    a thread of its own (a subagent's answer can take a while: another call meanwhile is answered). only: the tools
    it has, by name (None: all)."""
    mesh = Mesh(me, socket, meta)
    serve_tools(NAME, {n: v for n, v in SCHEMAS.items() if only is None or n in only}, lambda name, args: mesh.hosts() if name == "hosts" else getattr(mesh, name)(args),
                rfile, wfile)


def serve_tools(name, schemas, call, rfile=None, wfile=None, started=None):
    """An MCP server of tools (schemas: {name: (description, properties, required)}, each called as call(name, args),
    its answer given as JSON, or as it is if it's text): a message a line on rfile (stdin), its answers on wfile (stdout), till rfile ends; each
    call on a thread of its own. started(params): initialize's params (the client's clientInfo), as it's asked."""
    def run(tool, args, cancel):
        CALL.cancel = cancel
        if tool not in schemas:
            raise ValueError(f"no tool {tool}")
        got = call(tool, args)
        images = got.pop(IMAGES, None) if isinstance(got, dict) else None
        text = got if isinstance(got, str) else json.dumps(got, indent=1, ensure_ascii=False)  # (a text: as it is)
        return {"content": [{"type": "text", "text": text},
                            *(mcpserver.image(p["data"], p.get("mime") or "image/png") for p in images or ())]}
    mcpserver.serve(name, toolnames.SERVERS.get(name, name), lambda: listed(schemas, name), run, rfile, wfile,
                    threads=True, started=started)


if __name__ == "__main__":
    serve(os.environ.get("BAUDE_SESSION"))


def bot_lineage():
    """The Bot this agent's chat is of, as its host said as it started it (BAUDE_BOT_OF: {id, name, host}): the
    Bot's own chat, or a chat it (or one of its) started, on any host; None for a chat of no Bot's."""
    try:
        got = json.loads(os.environ.get("BAUDE_BOT_OF") or "null")
    except ValueError:
        return None
    return got if isinstance(got, dict) and isinstance(got.get("id"), str) else None
