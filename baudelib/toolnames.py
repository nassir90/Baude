"""A tool's name as every app says it. Claude Code names an MCP server's tool mcp__<server>__<tool>, its server's name
made safe (each character not a letter, digit, _ or - made _): "Mesh / Tasks" is what's shown, the server's name as
it says it and the tool's title. Where they come from, best first: Baude's own servers' (SERVERS, TITLES: each says
them in its initialize and tools/list, as MCP's title); the servers a host's claude said it has (its system init's
mcp_servers, by their names as configured: "claude.ai Slack"), which the host keeps and says in its info's tool_names
for its heads; and only then the name itself made words. No GTK."""
import json
import os
import re

# (Baude's own MCP servers, by the name each is configured as: its title)
SERVERS = {"mesh": "Mesh", "chat": "Chat", "host": "Host", "emission": "Emission", "multiplex": "Multiplex",
           "baude": "Baude", "meta": "Meta", "signal": "Signal"}
# (a tool of theirs whose name, made words, doesn't say it: its title)
TITLES = {"emission": {"tabs_context": "Tabs", "javascript_tool": "Run JavaScript", "save_pdf": "Save as PDF"},
          "mesh": {"call_op": "Call operation"}}
# (a well-known server whose configured name is all lower case: as its makers write it)
BRANDS = {"github": "GitHub", "gitlab": "GitLab", "gmail": "Gmail", "gdrive": "Google Drive",
          "google_drive": "Google Drive", "gcal": "Google Calendar", "slack": "Slack", "notion": "Notion",
          "linear": "Linear", "jira": "Jira", "figma": "Figma", "postgres": "Postgres", "sqlite": "SQLite",
          "playwright": "Playwright", "sentry": "Sentry"}
UUID = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")

_servers = {}  # (key: its title, as a host or claude said it)
_tools = {}  # (mcp__<server>__<tool>: its title, as a host said it)


def key(server):
    """A server's name as Claude Code puts it in its tools' names."""
    return re.sub(r"[^a-zA-Z0-9_-]", "_", server)


def humanize(identifier):
    """snake_case / camelCase / kebab-case -> 'words like this'."""
    words = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", identifier).replace("_", " ").replace("-", " ")
    return " ".join(words.split()).lower()


def server_title(name):
    """A server's title from the name it's configured as: a claude.ai connector's ("claude.ai Slack") and a plugin's
    ("plugin:github:github") without what says where it's from; one written all in lower case, in words."""
    name = re.sub(r"^claude\.ai\s+", "", name)
    if name.startswith("plugin:"):
        name = name.rpartition(":")[2]
    if name in SERVERS:
        return SERVERS[name]
    if name.lower() in BRANDS:
        return BRANDS[name.lower()]
    if name == name.lower():
        return " ".join(w[:1].upper() + w[1:] for w in humanize(name).split()) or name
    return name


def learn(table):
    """A host's tool_names (its info's): {"servers": {key: title}, "tools": {name: title}}."""
    if isinstance(table, dict):
        _servers.update({k: v for k, v in (table.get("servers") or {}).items() if isinstance(v, str) and v})
        _tools.update({k: v for k, v in (table.get("tools") or {}).items() if isinstance(v, str) and v})


def learn_servers(servers):
    """The servers a claude said it has (its system init's mcp_servers: [{name, status}])."""
    for s in servers or ():
        name = s.get("name") if isinstance(s, dict) else s
        if isinstance(name, str) and name:
            _servers.setdefault(key(name), server_title(name))


def table(servers=()):
    """What a host says of the tools' names (its info's tool_names): Baude's own servers' and their tools' titles,
    and the servers its claude has said it has (names as configured)."""
    out = {key(n): server_title(n) for n in servers if isinstance(n, str) and n}
    return {"servers": {**out, **SERVERS},
            "tools": {f"mcp__{s}__{t}": title for s, titles in TITLES.items() for t, title in titles.items()}}


def split(name):
    """mcp__<server>__<tool>: (its server's key, its tool's name); None for a tool not an MCP server's. The server's
    the longest known key it starts with (a key can have __ in it), else what's before the next __."""
    if not isinstance(name, str) or not name.startswith("mcp__") or name.count("__") < 2:
        return None
    rest = name[5:]
    for k in sorted({**SERVERS, **_servers}, key=len, reverse=True):
        if rest.startswith(k + "__") and len(rest) > len(k) + 2:
            return k, rest[len(k) + 2:]
    server, _, tool = rest.partition("__")
    return server, tool


def describe(name):
    """(the server's title, the tool's title) for an MCP server's tool; None for any other."""
    got = split(name)
    if got is None:
        return None
    server, tool = got
    if name in _tools:
        title = _tools[name]
    elif tool in TITLES.get(server, {}):
        title = TITLES[server][tool]
    else:
        bare = re.sub(r"^(claude_ai_|plugin_[^_]+_)", "", server)
        if tool.lower().startswith(bare.lower() + "_"):  # (slack_send_message on the Slack server)
            tool = tool[len(bare) + 1:]
        title = humanize(tool)
        title = title[:1].upper() + title[1:] or tool
    if server in _servers or server in SERVERS:
        source = _servers.get(server) or SERVERS[server]
    else:
        bare = re.sub(r"^(claude_ai_|plugin_[^_]+_)", "", server)
        source = None if UUID.fullmatch(bare) else BRANDS.get(bare.lower()) or \
            " ".join(w[:1].upper() + w[1:] for w in humanize(bare).split())
    return source, title


_WEB_SEARCH_TITLE = re.compile(r'\A("(?:[^"\\]|\\.)*")\s+on\s+(\S+)\Z', re.S)
_WEB_SEARCH_DOMAIN = re.compile(r"(?:https?://)?[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+")


def _unquote(quoted):
    """Undo JSON or Go %q double-quoting around a string."""
    try:
        value = json.loads(quoted)
        if isinstance(value, str):
            return value
    except ValueError:
        pass
    return re.sub(r"\\(.)", lambda m: {"n": "\n", "r": "\r", "t": "\t"}.get(m.group(1), m.group(1)), quoted[1:-1])


def web_search(name):
    """An Antigravity ACP web-search title ('"<quoted query>" on Web' or 'on <domain>'):
    (unescaped query, domain or None), or None for any other tool name."""
    if not isinstance(name, str):
        return None
    m = _WEB_SEARCH_TITLE.fullmatch(name.strip())
    if not m:
        return None
    target = m.group(2).strip()
    if target.lower() == "web":
        return _unquote(m.group(1)), None
    if _WEB_SEARCH_DOMAIN.fullmatch(target):
        return _unquote(m.group(1)), target
    return None


# (Antigravity's own tools, as agy's ACP calls give their arguments (rawInput): the tool Claude Code calls for the same
# thing, the keys that say it's that one, and each argument as that tool names it; any other argument kept as it came)
_ANTIGRAVITY_TOOLS = (
    ("Bash", {"CommandLine"}, {"CommandLine": "command", "toolSummary": "description", "Cwd": "cwd"}),
    ("Edit", {"Path", "Target", "Replacement"}, {"Path": "file_path", "Target": "old_string",
                                                 "Replacement": "new_string"}),
    ("Write", {"Path", "Content"}, {"Path": "file_path", "Content": "content"}),
    ("Agent", {"Prompt", "TypeName"}, {"Prompt": "prompt", "Role": "description", "TypeName": "subagent_type"}),
    ("Read", {"Path"}, {"Path": "file_path"}),
)
# (an ACP tool call's kind, when its arguments don't say which tool it is: the name its card goes by)
_KIND_NAMES = {"read": "Read", "edit": "Edit", "delete": "Delete", "move": "Move", "search": "Search",
               "execute": "Bash", "think": "Think", "fetch": "WebFetch", "switch_mode": "Mode"}
_NAME = re.compile(r"[A-Za-z0-9_-]{1,64}")
_NOT_WEB_SEARCH = frozenset({"path", "file_path", "pattern", "directory", "dir", "url", "SearchPath", "Directory",
                             "TargetFile", "AbsolutePath"})  # (a search of files, not the web)
TITLE_MOST = 40  # (a title that names a call nothing else names: at most this long)


def is_title(name, inp=None):
    """Whether a call's name is a sentence about it rather than a tool's name: ACP's title, which says what the call
    does ("ls -la && echo done", "File notes.txt", "notes.txt"), where a tool's name is one word of letters, digits, _
    and - (Bash, mcp__mesh__tasks); or one of its own arguments (a command "pwd", its title)."""
    if not isinstance(name, str):
        return False
    return _NAME.fullmatch(name) is None or isinstance(inp, dict) and not name.startswith("mcp__") and \
        any(isinstance(v, str) and v.strip() == name.strip() for v in inp.values())


def _cut_title(title):
    """A title's first line, at most TITLE_MOST characters (… where cut)."""
    first = title.strip().splitlines()[0].strip() if title.strip() else ""
    return first if len(first) <= TITLE_MOST else first[:TITLE_MOST - 1].rstrip() + "…"


_STEP_STATUS = {"completed": "completed", "complete": "completed", "done": "completed", "finished": "completed",
                "in_progress": "in_progress", "in-progress": "in_progress", "running": "in_progress",
                "active": "in_progress", "current": "in_progress"}


def _steps_todos(steps):
    """agy's update_steps list ([{status, title}]) as TodoWrite's todos, or None for anything else."""
    if not isinstance(steps, list) or not steps or not all(isinstance(s, dict) and isinstance(s.get("title"), str)
                                                          for s in steps):
        return None
    return [{"content": s["title"], "status": _STEP_STATUS.get(str(s.get("status") or "").strip().lower(), "pending")}
            for s in steps]


def _antigravity_input(inp, kind=None):
    """(the tool Claude Code calls for it, its input in that tool's words) for an Antigravity tool's arguments, or
    None for arguments no Antigravity tool of the known ones takes. agy's own step list (update_steps: steps) is
    TodoWrite's, as its card shows one."""
    if inp.keys() == {"steps"} and (todos := _steps_todos(inp["steps"])) is not None:
        return "TodoWrite", {"todos": todos}
    for tool, needs, keys in _ANTIGRAVITY_TOOLS:
        if needs <= inp.keys() and (tool != "Read" or kind in (None, "read")):
            out = {keys.get(k, k): v for k, v in inp.items()}
            if tool == "Read" and isinstance(inp.get("StartLine"), int):  # (its lines, as Read's offset and limit)
                out["offset"] = out.pop("StartLine")
                if isinstance(inp.get("EndLine"), int) and inp["EndLine"] >= inp["StartLine"]:
                    out["limit"] = inp["EndLine"] - inp["StartLine"] + 1
                    out.pop("EndLine")
            return tool, out
    return None


def normalize_call(name, inp=None, kind=None, titled=None):
    """Canonical (name, input) for a tool call. A call named by a title (is_title: an ACP agent's, as Antigravity
    sends them, or one a chat kept from before) gets a tool's name: the tool Claude Code calls for what its arguments
    say (Antigravity's run_command → Bash, its command as Bash's), else its ACP kind's (kind, when known); the
    title is kept as its description, when it has none. titled: whether name is a title (an ACP call's always is),
    else is_title's guess. An Antigravity web-search title ('"<quoted query>" on Web' or 'on <domain>') becomes
    WebSearch with the unescaped query (and domain). Any other call is unchanged."""
    parsed = web_search(name)
    if parsed is not None:
        query, domain = parsed
        out = dict(inp) if isinstance(inp, dict) else {}
        if not (isinstance(out.get("query"), str) and out["query"].strip()) and query:
            out["query"] = query
        if domain and not (isinstance(out.get("domain"), str) and out["domain"].strip()):
            out["domain"] = domain
        return "WebSearch", out
    if not isinstance(inp, dict) or not (is_title(name, inp) if titled is None else titled):
        return name, inp if isinstance(inp, dict) else ({} if inp is None else inp)
    got = _antigravity_input(inp, kind)
    if got is not None:
        return got
    if titled is None and _NAME.fullmatch(name):  # (a tool's name after all: one of its arguments by chance)
        return name, inp
    if isinstance(inp.get("query"), str) and inp["query"].strip() and kind in ("search", "fetch", None) \
            and not (_NOT_WEB_SEARCH & inp.keys()) \
            and (kind is not None or not inp.keys() - {"query", "domain"}):
        return "WebSearch", dict(inp)
    if kind not in _KIND_NAMES and _NAME.fullmatch(name):  # (an ACP call titled with a tool's name: kept)
        return name, inp
    out = dict(inp)
    title = name.strip()
    tool = _KIND_NAMES.get(kind)
    if tool is None:  # (nothing says which tool: its title's first line, cut, the whole of it the description)
        tool = _cut_title(title)
    if title and title != tool and not (isinstance(out.get("description"), str) and out["description"].strip()):
        out["description"] = title
    return tool, out


def permission_title(name, inp=None):
    """A permission's call title, or its tool name when the call has no title."""
    tool, args = normalize_call(name, inp)
    description = (args.get("description") or args.get("title")) if isinstance(args, dict) else None
    title = " ".join(description.split()) if isinstance(description, str) else ""
    return title or label(tool, "MCP") if tool else title


def label(name, unnamed="MCP"):
    """A tool's name as it's shown: an MCP server's as "Server / Tool" (unnamed: what a server known only by an id is
    called), an Antigravity web search title as "WebSearch", a title (is_title: a call kept by its ACP title, a whole
    command) cut to its first line and TITLE_MOST characters, any other as it is."""
    if web_search(name) is not None:
        return "WebSearch"
    if is_title(name):
        return _cut_title(name)
    got = describe(name)
    if got is None:
        return name
    return f"{got[0] or unnamed} / {got[1]}"


def selected(query):
    """ToolSearch's "select:a,b" query: the tools it names, each as a name to show; None for a search."""
    if not isinstance(query, str) or not query.startswith("select:"):
        return None
    return [n.strip() for n in query[len("select:"):].split(",") if n.strip()]


def call_summary(name, inp):
    """What a call of a tool was for, in a line (a tool card's header, Running's lines): the file read or changed, the
    pattern, the command's first line, the page, the search; any other tool's arguments, joined."""
    inp = inp if isinstance(inp, dict) else {}
    short = lambda v: ", ".join(map(str, v)) if isinstance(v, list) else str(v)  # noqa: E731
    first = lambda text: next((line for line in str(text or "").splitlines() if line.strip()), "")  # noqa: E731
    if name in ("Read", "Edit", "Write", "MultiEdit", "NotebookEdit"):
        return os.path.basename(str(inp.get("file_path") or inp.get("notebook_path") or "").rstrip(os.sep))
    if name in ("Grep", "Glob"):
        return str(inp.get("pattern") or "")
    if name in ("Bash", "PowerShell"):
        return first(inp.get("command"))
    if name == "WebFetch":
        return str(inp.get("url") or "")
    if name == "WebSearch":
        return str(inp.get("query") or "")
    return " · ".join(short(v) for v in inp.values() if v not in (None, "", [], {}))[:200]


def doing(name, inp):
    """A call of a tool in plain words, as Running says what a chat's doing (BaudeInternal#492): its own description
    if it has one (a command's), else its tool's name and what it was for."""
    name, inp = normalize_call(name, inp)
    inp = inp if isinstance(inp, dict) else {}
    if isinstance(inp.get("description"), str) and inp["description"].strip():
        return " ".join(inp["description"].split())[:200]
    what = " ".join(call_summary(name, inp).split())
    return f"{label(name)} {what}".strip()[:200]
