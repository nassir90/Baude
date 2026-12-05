"""A chat's browser tools: an MCP server on stdin and stdout (as baudelib.meshtools is), run on the chat's host. Every
chat has them (BaudeInternal#338): a Bot drives its own profile, a chat of a Bot's that Bot's, one started with a named
profile that, any other chat the chats' shared one (Session.browser_as; BAUDE_BROWSER_AS). Each
call drives the Bot's own Emission profile on a host of the mesh (this one if none's named): through that host's
process (wire's emission op), which starts Emission there for the Bot when it isn't running. A Bot only ever reaches
its own profile; the sites it's signed in to are the ones its owner signed in to there, or copied in. Each is called
by the agent as mcp__emission__<tool>."""
import json
import os
import threading

from baudelib import mcpserver, meshtools, toolnames, wire

NAME = "emission"
HOST_WAIT_S = 85  # (the host's wait on Emission's answer: a page's load is 30 s of it at most)
WAIT_S = 130  # (a request's answer waited for this long: the host's start of Emission and its wait, and then some)

S, N, B = {"type": "string"}, {"type": "number"}, {"type": "boolean"}
TAB = {"type": "string", "description": "tabs_context's; none: the one you last used"}  # (yours: another chat of
# the Bot's may be using the one in front, #553)
HOST = {"type": "string", "description": "A mesh host (mcp__mesh__hosts); none: this one"}
REF = {"type": "string", "description": "ref_12: from read_page, find or scroll"}
FRAME = {"type": "string", "description": "An iframe to work in: its ref, or a CSS selector; one inside another: "
         "outer >> inner. none: the page"}  # (a ref from inside a frame names its frame itself: ref_5.3)
SHOT = "x, y: the last screenshot's pixels, CSS ones before a tab's first"  # (said where a tool takes them)
SAYS = "Says what changed on screen, with refs. Several steps: one browser_batch."  # (an action's, said in its tool's
# description: no screenshot needed after it)

SCHEMAS = {
    "tabs_context": ("Your browser's tabs (started if need be) and recent downloads; sites: the sites it's signed in "
                     "to. A tab's id is the tabId the tools take (none: the tab you last used, else the front one; other chats "
                     "of the Bot use the same browser, each its own tabs). Each host has its own "
                     "browser and sign-ins.", {"host": HOST, "sites": B}, []),
    "tabs_create": ("Open a tab (on url: an address or a search) and wait for it to load.",
                    {"url": S, "host": HOST}, []),
    "navigate": ("Go to url (an address, a search, or back, forward, reload) and wait for it to load. Says the "
                 "new page's headings; read_page, find or get_page_text read it.",
                 {"url": S, "tabId": TAB, "host": HOST}, ["url"]),
    "tabs_close": ("Close a tab.", {"tabId": TAB, "host": HOST}, ["tabId"]),
    "screenshot": ("A picture of the page, for what text can't show: layout, images, a canvas, how it looks. "
                   "read_page, find and get_page_text read pages for less, and actions say what they changed. Its "
                   "pixels are click, hover, drag, scroll and zoom's x, y. width: the picture's width in pixels "
                   f"(none: {wire.CONSTANTS['SHOT_MAX']} on its longer side); zoom shows a region at full detail.",
                   {"width": N, "tabId": TAB, "host": HOST}, []),
    "zoom": ("The page as it is now, at full detail, in region [x0, y0, x1, y1] of the last screenshot's pixels "
             "(which x, y stay in).",
             {"region": {"type": "array", "items": N, "minItems": 4, "maxItems": 4}, "tabId": TAB, "host": HOST},
             ["region"]),
    "read_page": ("How to read a page: its elements on screen and a screen above and below (links, buttons, "
                  "fields, headings; filter all: the rest, text too), each with its role, name and ref; refs stay the "
                  "same between reads. ref_id: only that element's part.",
                  {"tabId": TAB, "host": HOST, "filter": {"type": "string", "enum": ["interactive", "all"]},
                   "ref_id": S, "max_chars": N, "frame": FRAME}, []),
    "find": ("Elements anywhere on the page best matching a description, in any order of words (its name, label, "
             "placeholder, id, link, and its role: textbox, field, button, link, checkbox, …), best first, with refs; "
             "the closest if none matches every word.",
             {"query": S, "tabId": TAB, "host": HOST, "frame": FRAME}, ["query"]),
    "get_page_text": ("The page's text (its main part's, if it has one).", {"tabId": TAB, "host": HOST,
                                                                            "max_chars": N, "frame": FRAME}, []),
    "click": (f"Click ref's element (its middle) or x, y, as a person would ({SHOT}); count 2: a double click. "
              f"{SAYS}",
              {"ref": REF, "x": N, "y": N, "tabId": TAB, "host": HOST,
               "button": {"type": "string", "enum": ["left", "right"]}, "count": N,
               "modifiers": {"type": "array", "items": {"type": "string", "enum": ["shift", "ctrl", "alt", "cmd"]}}},
              []),
    "drag": (f"Drag along path [[x, y], ...] ({SHOT}): select text, move a slider, drag into place.",
             {"path": {"type": "array", "items": {"type": "array", "items": N}}, "tabId": TAB, "host": HOST},
             ["path"]),
    "hover": (f"Move the mouse over ref's element or x, y ({SHOT}).",
              {"ref": REF, "x": N, "y": N, "tabId": TAB, "host": HOST}, []),
    "type": ("Type text, key by key, into ref's field, or the field best matching query (as find matches), focused "
             f"first; else the focused field, else the only one on screen. {SAYS}",
             {"text": S, "ref": REF, "query": S, "tabId": TAB, "host": HOST, "frame": FRAME}, ["text"]),
    "key": ("Press keys in turn, a space between: Enter, Tab, Escape, Backspace, Delete, Up, Down, Left, Right, Home, "
            f"End, PageUp, PageDown, a character, or a combination like cmd+a. {SAYS}",
            {"keys": S, "tabId": TAB, "host": HOST}, ["keys"]),
    "scroll": (f"Turn the mouse wheel over ref's element, x, y ({SHOT}) or the middle, by dy, dx CSS pixels (dy "
               "600 if none; up is negative). Says what came into view, with refs.",
               {"dy": N, "dx": N, "ref": REF, "x": N, "y": N, "tabId": TAB, "host": HOST, "frame": FRAME}, []),
    "form_input": ("Set ref's field: a select's option (value or text), a checkbox or radio (true, false), or a "
                   f"value. {SAYS}", {"ref": REF, "value": {}, "tabId": TAB, "host": HOST}, ["ref", "value"]),
    "wait": ("Wait seconds; or until text, a CSS selector's element or ref's shows on the page (gone: until it's "
             "gone), timeout seconds at most (10 if none, 30 at most). Says what changed meanwhile. In place of "
             "screenshots to see whether a page is ready.",
             {"seconds": N, "text": S, "selector": S, "ref": REF, "gone": B, "timeout": N, "tabId": TAB,
              "host": HOST, "frame": FRAME}, []),
    "javascript_tool": ("Run text in the page as a REPL does: top-level await works, and the last expression's value "
                        "comes back (no return needed). Its coordinates are CSS pixels, not the screenshot's.",
                        {"action": {"type": "string", "enum": ["javascript_exec"]}, "text": S, "tabId": TAB,
                         "host": HOST, "frame": FRAME}, ["text"]),
    "read_console_messages": ("The page's console messages and errors, newest last: pattern, a regex they match; "
                              "onlyErrors; clear: forget them after.",
                              {"tabId": TAB, "host": HOST, "pattern": S, "onlyErrors": B, "limit": N, "clear": B},
                              []),
    "read_network_requests": ("What the page loaded: each URL, its kind, status, time and size; urlPattern: words "
                              "in the URL; clear: forget them after.",
                              {"tabId": TAB, "host": HOST, "urlPattern": S, "limit": N, "clear": B}, []),
    "resize_window": ("Make the page's viewport width by height CSS pixels.",
                      {"width": N, "height": N, "tabId": TAB, "host": HOST}, ["width", "height"]),
    "save_pdf": ("Save the page as a PDF file on the browser's host (its text kept as text); says where. path: a "
                 "file or a folder there (none: Downloads, named after the page). An existing file isn't replaced.",
                 {"path": S, "tabId": TAB, "host": HOST}, []),
    "prompts": ("What pages wait on you to answer: an alert, confirm or prompt, a site's sign-in box, files to "
                "upload.", {"host": HOST}, []),
    "answer_prompt": ("Answer prompt id: accept (false: Cancel), text for a prompt, user and password for a sign-in, "
                      "files (paths on that host) for an upload.",
                      {"id": S, "accept": B, "text": S, "user": S, "password": S,
                       "files": {"type": "array", "items": S}, "host": HOST}, []),
    "browser_batch": ("Several of these tools in one call, one turn, in order, stopping at the first error: actions "
                      "[{name, input}], input as the tool takes it (not javascript_tool or browser_batch). Each one's "
                      "answer comes back. Use it for any run of steps you know ahead (click, type, key, wait), with "
                      "read_page or screenshot last if you need to look.",
                      {"actions": {"type": "array", "maxItems": 25, "items": {
                          "type": "object", "properties": {"name": S, "input": {"type": "object"}},
                          "required": ["name", "input"]}}}, ["actions"]),
}
OPS = {"tabs_context": "tabs", "tabs_create": "new_tab", "navigate": "navigate", "tabs_close": "close_tab",
       "screenshot": "screenshot", "zoom": "zoom", "read_page": "read_page", "find": "find",
       "get_page_text": "get_text", "click": "click", "hover": "hover", "drag": "drag", "type": "type", "key": "key",
       "scroll": "scroll", "form_input": "form_input", "javascript_tool": "javascript",
       "read_console_messages": "console", "read_network_requests": "network", "resize_window": "resize",
       "save_pdf": "save_pdf", "prompts": "prompts", "answer_prompt": "answer_prompt", "wait": "wait"}  # (each tool's op: the ops keep their own names)
ARGS = {"tabId": "tab", "ref_id": "ref"}  # (the tools' arguments, named as Claude in Chrome's: the ops' names for them)
NAMING_TABS = ("tabs", "prompts")  # (an answer's lists whose entries name a tab: tabId there, as at its top)
HOST_OPS = {*OPS.values(), "sites", "select_tab", "copy", "paste"}  # (what a host passes on to a Bot's Emission: its
# tools' requests, and a Browser page's copy and paste, nothing else)
PANE_OPS = {"tabs", "navigate", "new_tab", "close_tab", "select_tab", "click", "hover", "drag", "type", "key", "scroll",
            "answer_prompt", "copy", "paste", "save_pdf"}  # (what a Browser pane does with someone's own Emission window it watches: ☰ → Browser elsewhere)


class Browser:
    """The Bot's browser on each host (me: its chat's id; its name asked of its host, for its profile's)."""

    def __init__(self, me, socket=None):
        self.me = me
        self.mesh = meshtools.Mesh(me, socket)
        self.name = None
        self.tabs_lock = threading.Lock()
        self.said = {}  # (the tab description last given the agent: given again only as it changes, brief)
        self.tabs = {}  # (the tab this chat last used, by host: its calls with no tabId go to it, not to whichever
        # another chat of the Bot brought to the front, #553)
        try:  # (the profile its host said it drives: a Bot's own, a named one, the chats' shared one; BaudeInternal#338)
            self.as_ = json.loads(os.environ.get("BAUDE_BROWSER_AS") or "null")
        except ValueError:
            self.as_ = None
        if not (isinstance(self.as_, dict) and isinstance(self.as_.get("id"), str)):
            self.as_ = None

    def identity(self):
        """Whose profile it drives, as the emission op takes it ({id, name})."""
        if self.as_ is not None:
            return {"id": self.as_["id"], "name": self.as_.get("name") or "Chats"}
        return {"id": self.me, "name": self.bot_name()}

    def bot_name(self):
        if self.name is None:
            for s in self.mesh.sessions(self.mesh.local):
                if s["id"] == self.me:
                    self.name = (s.get("bot") or {}).get("name") or s.get("title") or "Bot"
                    break
        return self.name or "Bot"

    def call(self, tool, args):
        if not self.me and self.as_ is None:
            raise ValueError("these tools are a chat's (its chat's id wasn't given)")
        args = dict(args)
        where = self.mesh.where(args.pop("host", None))
        key = json.dumps(where, sort_keys=True)
        with self.tabs_lock:
            mine = self.tabs.get(key)
        injected = "tabId" in SCHEMAS[tool][1] and not args.get("tabId") and mine is not None and \
            tool not in ("tabs_close",)
        if injected:
            args["tabId"] = mine
        def ask():
            return self.mesh.request(where, {"op": "emission", "bot": self.identity(), "call": request(tool, args)},
                                     timeout=WAIT_S)
        try:
            got = ask()
            gone = injected and f"no tab {mine}" in str((got.get("result") or {}).get("error") or "")
        except ValueError as e:
            if not injected or f"no tab {mine}" not in str(e):
                raise
            gone = True
        if gone:  # (closed since, by another chat or by hand: the front one, as before)
            with self.tabs_lock:
                self.tabs.pop(key, None)
            args.pop("tabId")
            got = ask()
        result = answered(got.get("result") or {})
        with self.tabs_lock:
            if tool == "tabs_close":
                if args.get("tabId") == self.tabs.get(key):
                    self.tabs.pop(key, None)
            elif tool != "tabs_context" and isinstance(result, dict) and isinstance(result.get("tabId"), str):
                self.tabs[key] = result["tabId"]
        if tool == "tabs_context" and args.get("sites"):
            sites = self.mesh.request(where, {"op": "emission", "bot": self.identity(),
                                              "call": {"op": "sites"}}, timeout=WAIT_S).get("result") or {}
            result["sites"] = sites.get("sites", [])
        return result


def request(tool, args):
    """A tool's call as its op's request: only the arguments its schema has (none of the ops' own, the Browser page's,
    nor other names for them), named as the ops name them; its op the tool's."""
    props = SCHEMAS[tool][1]
    if tool == "javascript_tool" and args.get("action") not in (None, "javascript_exec"):
        raise ValueError("javascript_tool's action is javascript_exec")
    return {**{ARGS.get(k, k): v for k, v in args.items() if k in props and k not in ("host", "action")},
            "op": OPS[tool]}


def answered(result):
    """An op's answer in the tools' names: a tab's id as tabId, at its top and in its tabs and prompts (its page's own
    data, a script's result, left as it is)."""
    def named(d):
        return {("tabId" if k == "tab" else k): v for k, v in d.items()} if isinstance(d, dict) else d
    out = named(result)
    if not isinstance(out, dict):
        return out
    for key in NAMING_TABS:
        if isinstance(out.get(key), list):
            out[key] = [named(e) for e in out[key]]
            for e in out[key]:
                if isinstance(e, dict) and isinstance(e.get("prompts"), list):
                    e["prompts"] = [named(x) for x in e["prompts"]]
    return out


def content(tool, result):
    """An MCP tool result's content: a screenshot's or zoom's picture as an image, the rest as text (a page's, and
    what a scroll brought into view or an action changed, as text of their own)."""
    if tool in ("screenshot", "zoom") and result.get("image"):
        image = result.pop("image")
        return [mcpserver.image(image, result.pop("mime", "image/jpeg")),
                {"type": "text", "text": json.dumps(result, ensure_ascii=False)}]
    text = result.pop("page", None) or result.pop("text", None) if tool in ("read_page", "get_page_text") else None
    if tool == "scroll":
        text = result.pop("in_view", None)
    elif "changed" in result:
        text = result.pop("changed")
    out = [{"type": "text", "text": json.dumps(result, ensure_ascii=False)}]
    if text is not None:
        out.append({"type": "text", "text": meshtools.cut([text]) if len(text) > 60000 else text})
    return out


BATCH_MAX = wire.CONSTANTS["BATCH_MAX"]  # (a batch's actions at most)
BATCH_CHARS = wire.CONSTANTS["BATCH_CHARS"]  # (a batch's whole answer at most, its pictures counted as their tokens'
# worth: well under what an agent takes from a tool)
NOT_BATCHED = {"browser_batch", "javascript_tool"}  # (a batch is the tools only: no script in it, nor a batch)
SAID = ("tabId", "title", "url", "loading", "selected", "acted")  # (a tab's description: said only as it changes)


def brief(said, result):
    """result with its tab's description cut to what's changed since the last one given (said: kept up to date); all
    of it for another tab."""
    if isinstance(result, dict) and "tabId" in result:
        if said.get("tabId") != result["tabId"]:
            said.clear()
        now = {k: result[k] for k in SAID if k in result}
        for k in SAID:
            if k in result and said.get(k) == result[k]:
                del result[k]
        said.update(now)
    return result


class Cancelled(Exception):
    """The call was cancelled (notifications/cancelled): no answer's sent."""


def batch(browser, actions, cancelled=None):
    """browser_batch: each action ({name, input}) called as that tool would be, in order, until one fails (or the
    call's cancelled: between actions); (their answers in one content, whether one failed). Each one's tab, title and
    address are said only where they've changed (brief); past BATCH_CHARS, the rest's text is cut and its pictures left out."""
    if not isinstance(actions, list) or not actions:
        raise ValueError("browser_batch needs actions: a list of {name, input}")
    if len(actions) > BATCH_MAX:
        raise ValueError(f"a batch takes {BATCH_MAX} actions at most")
    steps = []
    for i, a in enumerate(actions, 1):
        name = a.get("name") if isinstance(a, dict) else None
        name = name.removeprefix(f"mcp__{NAME}__") if isinstance(name, str) else name
        if name in NOT_BATCHED:
            raise ValueError(f"action {i}: {name} isn't done in a batch: call it on its own")
        if name not in SCHEMAS:
            raise ValueError(f"action {i}: no tool {name!r} (the tools: "
                             f"{', '.join(n for n in SCHEMAS if n not in NOT_BATCHED)})")
        args = a.get("input", {})
        if not isinstance(args, dict):
            raise ValueError(f"action {i}: its input is an object of {name}'s arguments")
        steps.append((name, args))
    out, room, trimmed, failed = [], BATCH_CHARS, False, None
    done = 0
    for i, (name, args) in enumerate(steps, 1):
        if cancelled is not None and cancelled.is_set():
            raise Cancelled()
        if name in ("read_page", "get_page_text"):  # (cut to what fits by the page itself: what read_page says it
            cap = int(args.get("max_chars") or 30000)  # gave, for its unchanged note, is what's given)
            args = {**args, "max_chars": max(1, min(cap, room - 600))} if room - 600 < cap else args
        try:
            result = browser.call(name, args)
        except Exception as e:
            failed = f"{type(e).__name__}: {e}"
            out.append({"type": "text", "text": f"{i}. {name} failed: {failed}"})
            break
        done = i
        brief(browser.said, result)
        size = (result.get("width") or 0) * (result.get("height") or 0) // 750 * 4  # (a picture: its tokens' worth)
        got = content(name, result)
        texts = [c for c in got if c["type"] == "text"]
        texts[0]["text"] = f"{i}. {name}" + (": " + texts[0]["text"] if result else "")
        for j, c in enumerate(texts):
            if len(c["text"]) > room:
                c["text"] = c["text"][:room] if room > 0 else f"{i}. {name}" if j == 0 else ""
                if not trimmed:
                    c["text"] += "\n(… the rest trimmed: the batch's answer is at its limit)"
                trimmed = True
            room -= len(c["text"])
        texts = [c for c in texts if c["text"]]
        pictures = [c for c in got if c["type"] == "image"]
        if pictures and size > room:
            if not trimmed:
                texts.append({"type": "text", "text": "(… the rest trimmed: the batch's answer is at its limit)"})
            pictures, trimmed = [], True
        room -= size if pictures else 0
        out += texts[:1] + pictures + texts[1:]  # (each picture after the line naming it)
    names = [n for n, _ in steps]
    summary = f"Done {done} of {len(steps)}" + (f"; {names[done]} failed" if failed else "") + (
        f"; not done: {', '.join(names[done + 1:])}" if failed and done + 1 < len(names) else "") + (
        "; later answers trimmed" if trimmed else "") + "."
    out.append({"type": "text", "text": summary})
    return out, failed is not None


def serve(me=None, rfile=None, wfile=None, socket=None):
    """The MCP server (as meshtools.serve: a message a line, each call on a thread of its own; a cancelled call is
    answered with nothing, a batch stopped before its next action)."""
    browser = Browser(me, socket)

    def call(name, args, cancelled):
        if name not in SCHEMAS:
            raise ValueError(f"no tool {name}")
        if name == "browser_batch":
            got, failed = batch(browser, args.get("actions"), cancelled)
            return {"content": got, **({"isError": True} if failed else {})}
        if cancelled.is_set():
            raise Cancelled()
        result = browser.call(name, args)
        failed = isinstance(result, dict) and bool(result.get("error"))
        return {"content": content(name, brief(browser.said, result)), **({"isError": True} if failed else {})}
    listed = [{"name": n, **({"title": t} if (t := toolnames.TITLES[NAME].get(n)) else {}), "description": d,
               "inputSchema": {"type": "object", "properties": props, **({"required": req} if req else {})}}
              for n, (d, props, req) in SCHEMAS.items()]
    mcpserver.serve(NAME, toolnames.SERVERS[NAME], lambda: listed, call, rfile, wfile, threads=True)


if __name__ == "__main__":
    serve(os.environ.get("BAUDE_SESSION"))
