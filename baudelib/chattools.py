"""A chat's own tools: an MCP server on stdin and stdout every chat's agent has (Claude Code's, pi's and Codex's,
Bots' too), run on the chat's host, for what's the chat's alone; the mesh's tools (baudelib.meshtools) stay a Bot's
and Meta's. Each call is a request of the chat's host process (the wire's), which does the work: a thin client, but
for an ask's pictures given as files, read here (on the chat's host, as its agent would). Each is called by the agent
as mcp__chat__<tool>. The Inbox's (ask_user, revise_ask, reply_ask, withdraw_ask, read_ask): the asks a task raises
(baudelib/inbox.py), raised by the chat's model itself, answered back into the chat."""
import base64
import os
import stat

from baudelib import meshtools, wire

NAME = "chat"  # (not baude: baude-mcp's, which an agent may have too)

SCHEMAS = {
    "autofix": ("Auto-fix for this chat's pull request (the open one of the branch checked out in this chat's folder): "
                "on, this chat's host reads it every five minutes and sends you a message from Auto-fix when a check "
                "fails, it conflicts with its base, or someone comments on it or reviews it, between your turns; it "
                "goes off by itself once the pull request is merged or closed. on: true to turn it on, false to turn "
                "it off, left out to say whether it's on. Answers with the pull request it follows (null: it's off).",
                {"on": {"type": "boolean", "description": "On or off; left out: as it is"}}, []),
}
WAIT_MAX_S = 600  # (an ask's answer waited for in one call, at most: baudelib/inbox.py's)
PICTURE_MAX = 20_000_000  # (the host checks the kind: images 3.75 MB, MP4 20 MB)
_TITLE = {"type": "string",  # (a task's raise says it so too: one rule, the wire's, BaudeInternal#494)
          "description": wire.DEFS["InboxRaise"]["properties"]["title"]["description"]}
_BODY = {"type": "string", "description": "What it says, in Markdown, as a message is written: headings, bold, lists, "
                                         "tables, code, and links ([its PR](https://…), a bare address), which open "
                                         "where they lead: link what it's about rather than describe where to find "
                                         "it. ![alt](name) on a line of its own, or alone in a table's cell, shows one "
                                         "of its pictures there, by its name"}
_BUTTONS = {"type": "array", "description": "What the person may press, one at least: each a label, or {label, "
                                            "style?: primary|secondary|blue|teal|green|yellow|orange|red|pink|purple|"
                                            "slate, picture?: a picture's name, shown over its label}",
            "items": {"type": ["object", "string"]}}
_FORM = {"type": "array", "description": "Fields for the person to fill, their values sent with the button pressed, "
                                         "drawn above the buttons: each {name, type: text|number|bool|choice, label?, "
                                         "choices? (a choice's), default?, required?}. Only for input the decision "
                                         "needs (checks to tick, a value to give): never a free-text field for notes, "
                                         "advice, \"how\" or \"anything else\": the buttons are the decision, and "
                                         "their own words go in the Inbox's reply box (a text field beside buttons "
                                         "makes the ask incoherent)",
          "items": {"type": "object"}}
_PICTURES = {"type": "array", "description": "Its pictures, for the body and buttons to show by name: each {name, "
                                             "path} (a picture file on this chat's host: one you made, say; relative "
                                             "to this chat's folder) or {name, data} (its bytes, base64). PNG, JPEG, "
                                             "GIF or WebP (3.75 MB each), or MP4 (20 MB each)",
             "items": {"type": "object"}}
_ASK = {"type": "string", "description": "The ask's id (ask_user gave it)"}
_SAME = {"type": "string", "description": "As in ask_user. Left out: unchanged"}  # (revise_ask's: not said twice, #481)
_SAME_LIST = {"type": "array", "items": {"type": ["object", "string"]},
              "description": "As in ask_user. Left out: unchanged"}
_SAME_FORM = {"type": "array", "items": {"type": "object"}, "description": "As in ask_user. Left out: unchanged"}
_WAIT = {"type": "integer", "description": f"Seconds to wait for the answer ({WAIT_MAX_S} at most; 0 or left out: "
                                          f"not at all)"}
SCHEMAS |= {
    "ask_user": ("Ask the person something in their Inbox: a title, a Markdown body (tables, pictures you made "
                 "between paragraphs and in table cells), buttons (in styles or with pictures) and an optional form. "
                 "It shows on all their devices. By default end your turn: their answer comes as your next turn, a "
                 "<baude-inbox ask=… title=…> block with <pressed> (the button) and a <field> per form value, or "
                 "<wrote> (their own words, which answer it as a button would). Use wait_s only for a quick ask: it "
                 "waits here instead, and the answer isn't also sent as a message. Answers with the ask's id. Ask "
                 "only what's theirs to decide, never what you could do yourself (a command, a deploy, a check), and "
                 "never make it sound small (\"just one\", \"quick\"). Don't add a button or field for their own "
                 "words: the Inbox's reply box covers it. For a plain question in conversation, just reply in the "
                 "chat.",
                 {"title": _TITLE, "body": _BODY, "buttons": _BUTTONS, "form": _FORM, "pictures": _PICTURES,
                  "wait_s": _WAIT}, ["body", "buttons"]),
    "revise_ask": ("Put a new version of one of this chat's asks (ask_user's). Fields left out stay as they were. "
                   "The person sees it at once, with earlier versions under History. One already answered opens "
                   "again; if its answer hadn't reached you yet, it's given to you as answered.",
                   {"ask": _ASK, "title": _SAME, "body": _SAME, "buttons": _SAME_LIST, "form": _SAME_FORM,
                    "pictures": {"type": "array", "items": {"type": "object"},
                                 "description": "As in ask_user. Given: they replace all of them"}}, ["ask"]),
    "reply_ask": ("Answer, in one of this chat's asks' thread, what the person wrote under it, when they asked "
                  "something (a clarification) and the proposal itself stays as it is: short text, no pictures, "
                  "buttons or forms. The ask then waits on their press again. When their words change what's "
                  "proposed, revise_ask instead. Only ever in reply to their words: never to start a thread.",
                  {"ask": _ASK, "text": {"type": "string", "description": "Your reply, in Markdown: short"}},
                  ["ask", "text"]),
    "withdraw_ask": ("Take back one of this chat's asks that's still waiting: it leaves the person's Inbox.",
                     {"ask": _ASK}, ["ask"]),
    "read_ask": ("One of this chat's asks as it is: its status (waiting, answered, withdrawn, stopped), its answer "
                 "(the button pressed, its label, the form's values, by whom if not the person), how many versions it "
                 "has. wait_s waits for an answer first (its answer then isn't sent you as a message as well).",
                 {"ask": _ASK, "wait_s": _WAIT}, ["ask"]),
}


SCHEMAS |= {
    "shared_docs": ("The Shared docs: what every agent on every host is told of, a notebook the person keeps. list: "
                    "its pages; read: one page (its path, as list gives it); write: a page's new text, proposed to the "
                    "person, who accepts or rejects it.",
                    {"action": {"type": "string", "enum": ["list", "read", "write"]},
                     "path": {"type": "string", "description": "A page's path, as list gives it (read's, write's)"},
                     "text": {"type": "string", "description": "The page's new text (write's)"}},
                    ["action"]),
}


class Chat:
    """The chat's reach into its own host process (me: its id)."""

    def __init__(self, me, socket=None):
        self.me = me
        self.mesh = meshtools.Mesh(me, socket)

    def autofix(self, args):
        if not self.me:
            raise ValueError("these tools are a chat's (its id wasn't given)")
        on = args.get("on")
        msg = {"op": "autofix", "session": self.me, **({"on": bool(on)} if isinstance(on, bool) else {})}
        got = self.mesh.request(self.mesh.local, msg, timeout=90)
        return {"autofix": got.get("autofix")}

    def _keeper(self):
        """Where the Shared notebook's kept, as the host's Shared finds it: this host if its own has pages, else the
        first other that has; none has: this host (a write there starts it)."""
        from baudelib import shared
        for _id, _name, where in self.mesh.places():
            try:
                listed = self.mesh.request(where, {"op": "bot_docs", "session": shared.SESSION, "action": "list"})
                home = self.mesh.request(where, {"op": "bot_docs", "session": shared.SESSION, "action": "read",
                                                 "path": "Home.md"})
            except (OSError, ValueError):
                continue
            if shared.has_pages(listed.get("entries") or [], home.get("text") or ""):
                return where
        return self.mesh.local

    def shared_docs(self, args):
        """The Shared notebook's pages, read (or a page's change proposed) where it's kept (baudelib.shared, #448)."""
        from baudelib import shared
        action = args.get("action")
        if action not in ("list", "read", "write"):
            raise ValueError("action is list, read or write")
        msg = {"op": "bot_docs", "session": shared.SESSION, "action": action}
        if action in ("read", "write"):
            if not args.get("path"):
                raise ValueError("which page? (path)")
            msg["path"] = args["path"]
        if action == "write":
            msg["text"] = args.get("text") or ""
        got = self.mesh.request(self._keeper(), msg)
        if action == "list":
            return {"pages": [e["path"] for e in got.get("entries") or []
                              if not e.get("directory") and e["path"].endswith(".md")]}
        if action == "write":
            return {"path": got.get("path"), "proposed": True}
        return {"path": got.get("path"), "text": got.get("text")}

    # ---- the Inbox's
    def _mine(self):
        if not self.me:
            raise ValueError("these tools are a chat's (its id wasn't given)")
        return self.me

    def _wait(self, aid, wait_s):
        try:
            wait_s = max(0, min(WAIT_MAX_S, int(wait_s or 0)))
        except (TypeError, ValueError):
            wait_s = 0
        got = self.mesh.request(self.mesh.local, {"op": "inbox_wait", "session": self.me, "ask": aid,
                                                  "timeout": wait_s}, timeout=wait_s + 30)
        return {k: got.get(k) for k in ("ask", "status", "answer", "version")}

    def folder(self):
        """This chat's folder on its host, as its host lists it now (a picture's relative path is from it)."""
        return next((s.get("cwd") for s in self.mesh.sessions(self.mesh.local) if s.get("id") == self.me), None)

    def ask_user(self, args):
        msg = {"op": "inbox_raise", "session": self._mine(), **_ask_fields(args, self.folder)}
        got = self.mesh.request(self.mesh.local, msg, timeout=60)
        out = {"ask": got["ask"], "version": got.get("version"), "status": "waiting"}
        if args.get("wait_s"):
            out |= self._wait(got["ask"], args["wait_s"])
        return out

    def revise_ask(self, args):
        self._mine()
        msg = {"op": "inbox_revise", "ask": args.get("ask"), **_ask_fields(args, self.folder)}
        got = self.mesh.request(self.mesh.local, msg, timeout=60)
        return {"ask": got["ask"], "version": got.get("version"),
                **({"answered": got["answered"]} if got.get("answered") else {})}

    def reply_ask(self, args):
        self._mine()
        got = self.mesh.request(self.mesh.local, {"op": "inbox_thread_reply", "ask": args.get("ask"),
                                                  "text": args.get("text") or ""}, timeout=30)
        return {"ask": got["ask"], "status": "waiting"}

    def withdraw_ask(self, args):
        got = self.mesh.request(self.mesh.local, {"op": "inbox_withdraw", "session": self._mine(),
                                                  "ask": args.get("ask")}, timeout=30)
        return {"ask": got["ask"], "status": "withdrawn"}

    def read_ask(self, args):
        self._mine()
        return self._wait(args.get("ask"), args.get("wait_s"))


def _ask_fields(args, folder):
    """An ask's fields as the tools give them, as inbox_raise and inbox_revise take them: its pictures' files read
    (folder(): where a relative path is from)."""
    out = {k: args[k] for k in ("title", "body", "buttons", "form") if args.get(k) is not None}
    if isinstance(out.get("buttons"), list):  # (a label alone: a plain button)
        out["buttons"] = [{"label": b} if isinstance(b, str) else b for b in out["buttons"]]
    if args.get("pictures") is not None:
        if not isinstance(args["pictures"], list):
            raise ValueError("pictures is a list: each {name, path} or {name, data}")
        here = []

        def base():
            if not here:
                here.append(folder() or os.getcwd())
            return here[0]
        out["pictures"] = [_picture(p, base) for p in args["pictures"]]
    return out


def _picture(p, base):
    """A picture as the tools give it ({name, path} or {name, data}; a path alone named by its file's name) as the
    host takes it ({name, data}). ValueError for a file that can't be read, or one too big."""
    if isinstance(p, str):
        p = {"path": p}
    if not isinstance(p, dict):
        raise ValueError("a picture is {name, path} or {name, data}")
    name = p.get("name") or os.path.basename(str(p.get("path") or ""))
    if isinstance(p.get("data"), str) and p["data"]:
        data = p["data"]
        if data.startswith("data:") and "," in data:  # (a data: URL's)
            data = data.split(",", 1)[1]
        return {"name": name, "data": "".join(data.split())}
    path = p.get("path")
    if not isinstance(path, str) or not path:
        raise ValueError(f"{name or 'a picture'}: give its path or its data")
    path = os.path.expanduser(path)
    path = path if os.path.isabs(path) else os.path.join(base(), path)
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)  # (a FIFO's open doesn't wait for a writer)
        with os.fdopen(fd, "rb") as f:
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                raise ValueError(f"{name}: not a regular file")
            data = f.read(PICTURE_MAX + 1)
        if len(data) > PICTURE_MAX:
            raise ValueError(f"{name}: larger than {PICTURE_MAX} bytes")
        return {"name": name, "data": base64.b64encode(data).decode()}
    except OSError as e:
        raise ValueError(f"{name}: {e.strerror or e}") from None


def serve(me=None, rfile=None, wfile=None, socket=None):
    """The MCP server (meshtools.serve_tools: a message a line, each call on a thread of its own)."""
    chat = Chat(me, socket)
    meshtools.serve_tools(NAME, SCHEMAS, lambda name, args: getattr(chat, name)(args), rfile, wfile)


def server(session, socket_path, python, headless):
    """Its entry in an agent's --mcp-config: run by the host's own Python, on its socket."""
    return {"command": python, "args": [headless, "chat-tools", "--socket", os.path.abspath(socket_path)],
            "env": {"BAUDE_SESSION": session}}
