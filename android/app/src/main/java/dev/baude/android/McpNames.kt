package dev.baude.android

import org.json.JSONObject
import org.json.JSONTokener

/** A tool's name as every app says it (baudelib/toolnames.py): an MCP server's tool (mcp__<server>__<tool>) as
 * "Server / Tool", its server's title and its tool's as the hosts say them (each host's info's tool_names: Baude's
 * own servers' titles, and the servers its claude says it has, by their configured names), else its name in words. */
object McpNames {
    private val uuid = Regex("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
    private val from = Regex("^(claude_ai_|plugin_[^_]+_)")
    private val webSearchTitle = Regex("""\A("(?:[^"\\]|\\.)*")\s+on\s+(\S+)\Z""", RegexOption.DOT_MATCHES_ALL)
    private val webSearchDomain = Regex("""(?:https?://)?[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+""")
    private val escapeChar = Regex("""\\(.)""")

    private fun servers(): Map<String, String> = Mesh.infos.values.fold(HashMap()) { m, i -> i.toolNames?.servers?.let(m::putAll); m }
    private fun tools(): Map<String, String> = Mesh.infos.values.fold(HashMap()) { m, i -> i.toolNames?.tools?.let(m::putAll); m }

    /** (its server's key, its tool's name) for an MCP server's tool, the server the longest known key it starts with. */
    fun split(name: String): Pair<String, String>? {
        if (!name.startsWith("mcp__") || name.split("__").size < 3) return null
        val rest = name.removePrefix("mcp__")
        servers().keys.sortedByDescending { it.length }.firstOrNull { rest.startsWith("${it}__") && rest.length > it.length + 2 }
            ?.let { return it to rest.substring(it.length + 2) }
        return rest.substringBefore("__") to rest.substringAfter("__")
    }

    /** (its server's title, null for one known only by an id; its tool's title), or null for a tool not an MCP server's. */
    fun describe(name: String): Pair<String?, String>? {
        val (server, rawTool) = split(name) ?: return null
        val bare = server.replace(from, "")
        val title = tools()[name] ?: run {
            val tool = if (rawTool.lowercase().startsWith(bare.lowercase() + "_")) rawTool.substring(bare.length + 1) else rawTool
            humanize(tool).replaceFirstChar(Char::uppercase).ifBlank { rawTool }
        }
        val source = servers()[server] ?: if (uuid.matches(bare)) null
            else BRANDS[bare.lowercase()] ?: humanize(bare).split(" ").joinToString(" ") { it.replaceFirstChar(Char::uppercase) }
        return source to title
    }

    private fun unquote(quoted: String): String {
        try {
            val value = JSONTokener(quoted).nextValue()
            if (value is String) return value
        } catch (_: Exception) {}
        return escapeChar.replace(quoted.substring(1, quoted.length - 1)) { m ->
            when (m.groupValues[1]) {
                "n" -> "\n"
                "r" -> "\r"
                "t" -> "\t"
                else -> m.groupValues[1]
            }
        }
    }

    /** An Antigravity ACP web-search title ('"<quoted query>" on Web' or 'on <domain>'):
     * (unescaped query, domain or null), or null for any other tool name. */
    fun webSearch(name: String): Pair<String, String?>? {
        val m = webSearchTitle.matchEntire(name.trim()) ?: return null
        val target = m.groupValues[2].trim()
        if (target.equals("web", ignoreCase = true)) return unquote(m.groupValues[1]) to null
        if (webSearchDomain.matches(target)) return unquote(m.groupValues[1]) to target
        return null
    }

    /** Antigravity's own tools, as agy's ACP calls give their arguments (rawInput): the tool Claude Code calls for the
     * same thing, the keys that say it's that one, and each argument as that tool names it; any other kept as it came. */
    private class AgTool(val tool: String, val needs: Set<String>, val keys: Map<String, String>)
    private val antigravityTools = listOf(
        AgTool("Bash", setOf("CommandLine"), mapOf("CommandLine" to "command", "toolSummary" to "description", "Cwd" to "cwd")),
        AgTool("Edit", setOf("Path", "Target", "Replacement"),
            mapOf("Path" to "file_path", "Target" to "old_string", "Replacement" to "new_string")),
        AgTool("Write", setOf("Path", "Content"), mapOf("Path" to "file_path", "Content" to "content")),
        AgTool("Agent", setOf("Prompt", "TypeName"), mapOf("Prompt" to "prompt", "Role" to "description", "TypeName" to "subagent_type")),
        AgTool("Read", setOf("Path"), mapOf("Path" to "file_path")),
    )
    /** An ACP tool call's kind, when its arguments don't say which tool it is: the name its card goes by. */
    private val kindNames = mapOf("read" to "Read", "edit" to "Edit", "delete" to "Delete", "move" to "Move",
        "search" to "Search", "execute" to "Bash", "think" to "Think", "fetch" to "WebFetch", "switch_mode" to "Mode")
    private val notWebSearch = setOf("path", "file_path", "pattern", "directory", "dir", "url", "SearchPath", "Directory",
        "TargetFile", "AbsolutePath")
    private val toolName = Regex("[A-Za-z0-9_-]{1,64}")
    /** A title that names a call nothing else names: at most this long. */
    const val TITLE_MOST = 40

    /** Whether a call's name is a sentence about it rather than a tool's name: ACP's title, which says what the call
     * does ("ls -la && echo done", "File notes.txt", "notes.txt"), where a tool's name is one word of letters, digits, _
     * and - (Bash, mcp__mesh__tasks); or one of its own arguments (a command "pwd", its title). */
    fun isTitle(name: String, input: JSONObject? = null): Boolean {
        if (!toolName.matches(name)) return true
        if (input == null || name.startsWith("mcp__")) return false
        return input.keys().asSequence().any { (input.opt(it) as? String)?.trim() == name.trim() }
    }

    /** A title's first line, at most TITLE_MOST characters (… where cut). */
    private fun cutTitle(title: String): String {
        val first = title.trim().lines().firstOrNull()?.trim().orEmpty()
        return if (first.length <= TITLE_MOST) first else first.take(TITLE_MOST - 1).trimEnd() + "…"
    }

    private val stepStatus = mapOf("completed" to "completed", "complete" to "completed", "done" to "completed",
        "finished" to "completed", "in_progress" to "in_progress", "in-progress" to "in_progress",
        "running" to "in_progress", "active" to "in_progress", "current" to "in_progress")

    /** agy's update_steps list ([{status, title}]) as TodoWrite's todos (toolnames._steps_todos), or null. */
    private fun stepsTodos(steps: Any?): org.json.JSONArray? {
        if (steps !is org.json.JSONArray || steps.length() == 0) return null
        val out = org.json.JSONArray()
        for (i in 0 until steps.length()) {
            val s = steps.opt(i) as? JSONObject ?: return null
            val title = s.opt("title") as? String ?: return null
            val status = stepStatus[(s.opt("status")?.toString() ?: "").trim().lowercase()] ?: "pending"
            out.put(JSONObject().put("content", title).put("status", status))
        }
        return out
    }

    private fun antigravityInput(input: JSONObject, kind: String?): Pair<String, JSONObject>? {
        val keys = input.keys().asSequence().toSet()
        if (keys == setOf("steps")) stepsTodos(input.opt("steps"))?.let { return "TodoWrite" to JSONObject().put("todos", it) }
        val t = antigravityTools.firstOrNull { keys.containsAll(it.needs) && (it.tool != "Read" || kind == null || kind == "read") }
            ?: return null
        val out = JSONObject()
        for (k in keys) out.put(t.keys[k] ?: k, input.opt(k))
        val start = input.opt("StartLine")
        if (t.tool == "Read" && start is Int) { // (its lines, as Read's offset and limit)
            out.remove("StartLine")
            out.put("offset", start)
            val end = input.opt("EndLine")
            if (end is Int && end >= start) {
                out.remove("EndLine")
                out.put("limit", end - start + 1)
            }
        }
        return t.tool to out
    }

    /** An MCP tool an Antigravity chat called as its host kept it before BaudeInternal#699 (client-core's
     * mcp_kept_as_command): Bash, or its ACP title "MCP Tool <name>", with {ServerName, ToolName, Arguments} and no
     * command; as mcp__<server>__<tool> with its arguments (an object, or its JSON as text), as the host names one now.
     * Null for any other call. */
    private fun mcpKeptAsCommand(name: String, input: JSONObject): Pair<String, JSONObject>? {
        if (name != "Bash" && !name.trim().startsWith("MCP Tool")) return null
        fun text(k: String) = (input.opt(k) as? String)?.trim()?.ifEmpty { null }
        val server = text("ServerName") ?: return null
        val tool = text("ToolName") ?: return null
        if (input.has("command")) return null
        val args = when (val a = input.opt("Arguments")) {
            is JSONObject -> JSONObject(a.toString())
            is String -> try { JSONTokener(a).nextValue() as? JSONObject } catch (_: Exception) { null } ?: JSONObject()
            else -> JSONObject()
        }
        return "mcp__${key(server)}__$tool" to args
    }

    /** A server's name as Claude Code puts it in its tools' names (toolnames::key): any but letters, digits, _ and -
     * as _. */
    private fun key(server: String) = server.map { if (it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '_' || it == '-') it else '_' }
        .joinToString("")

    /** Canonical (name, input) for a tool call (baudelib/toolnames.normalize_call). A call named by a title (isTitle:
     * an ACP agent's, as Antigravity sends them, or one a chat kept from before) gets a tool's name: the tool Claude
     * Code calls for what its arguments say (Antigravity's run_command → Bash, its command as Bash's), else its ACP
     * kind's; the title is kept as its description, when it has none. titled: whether name is a title, else
     * isTitle's guess. An Antigravity web-search title ('"<quoted query>" on Web' or 'on <domain>') becomes WebSearch
     * with the unescaped query (and domain). Any other call is unchanged. */
    fun normalizeCall(name: String, input: JSONObject?, kind: String? = null, titled: Boolean? = null): Pair<String, JSONObject> {
        val base = input ?: JSONObject()
        input?.let { mcpKeptAsCommand(name, it) }?.let { return it }
        webSearch(name)?.let { (query, domain) ->
            val out = JSONObject(base.toString())
            if ((out.opt("query") as? String).isNullOrBlank() && query.isNotEmpty()) out.put("query", query)
            if (!domain.isNullOrBlank() && (out.opt("domain") as? String).isNullOrBlank()) out.put("domain", domain)
            return "WebSearch" to out
        }
        if (input == null || !(titled ?: isTitle(name, input))) return name to base
        antigravityInput(input, kind)?.let { return it }
        if (titled == null && toolName.matches(name)) return name to input // (a tool's name after all: one of its arguments by chance)
        val keys = input.keys().asSequence().toSet()
        if ((input.opt("query") as? String)?.isNotBlank() == true && kind in setOf("search", "fetch", null) &&
            keys.none { it in notWebSearch } && (kind != null || (keys - setOf("query", "domain")).isEmpty()))
            return "WebSearch" to JSONObject(input.toString())
        if (kind !in kindNames && toolName.matches(name)) return name to input // (an ACP call titled with a tool's name: kept)
        val out = JSONObject(input.toString())
        val title = name.trim()
        val tool = kindNames[kind] ?: cutTitle(title) // (nothing says which tool: its title's first line, cut)
        if (title.isNotEmpty() && title != tool && (out.opt("description") as? String).isNullOrBlank()) out.put("description", title)
        return tool to out
    }

    /** "Server / Tool" for an MCP server's tool, "WebSearch" for an Antigravity web search title, a title (isTitle: a
     * call kept by its ACP title, a whole command) cut to its first line and TITLE_MOST characters, any other as it is. */
    fun label(name: String): String {
        if (webSearch(name) != null) return "WebSearch"
        if (isTitle(name)) return cutTitle(name)
        return describe(name)?.let { (source, title) -> "${source ?: Wording.ToolCalls.mcp} / $title" } ?: name
    }

    /** A permission's call title, falling back to its tool name. */
    fun permissionTitle(name: String, input: JSONObject?): String {
        val (tool, args) = normalizeCall(name, input)
        val title = ((args.opt("description") as? String)?.takeIf { it.isNotBlank() }
            ?: args.opt("title") as? String)?.trim()?.split(Regex("\\s+"))?.joinToString(" ").orEmpty()
        return title.ifBlank { label(tool) }
    }

    /** ToolSearch's "select:a,b" query: the tools it names; null for a search. */
    fun selected(query: String): List<String>? =
        if (!query.startsWith("select:")) null else query.removePrefix("select:").split(",").map { it.trim() }.filter { it.isNotEmpty() }

    private val BRANDS = mapOf("github" to "GitHub", "gitlab" to "GitLab", "gmail" to "Gmail", "gdrive" to "Google Drive",
        "google_drive" to "Google Drive", "gcal" to "Google Calendar", "slack" to "Slack", "notion" to "Notion",
        "linear" to "Linear", "jira" to "Jira", "figma" to "Figma", "postgres" to "Postgres", "sqlite" to "SQLite",
        "playwright" to "Playwright", "sentry" to "Sentry")
}
