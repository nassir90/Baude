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

    /** Canonical (name, input) for a tool call: an Antigravity ACP web-search title becomes
     * ("WebSearch", input with unescaped query and optional domain); any other call is unchanged. */
    fun normalizeCall(name: String, input: JSONObject?): Pair<String, JSONObject> {
        val base = input ?: JSONObject()
        val parsed = webSearch(name) ?: return name to base
        val out = JSONObject(base.toString())
        val (query, domain) = parsed
        if ((out.opt("query") as? String).isNullOrBlank() && query.isNotEmpty()) out.put("query", query)
        if (!domain.isNullOrBlank() && (out.opt("domain") as? String).isNullOrBlank()) out.put("domain", domain)
        return "WebSearch" to out
    }

    /** "Server / Tool" for an MCP server's tool, "WebSearch" for an Antigravity web search title, any other as it is. */
    fun label(name: String): String {
        if (webSearch(name) != null) return "WebSearch"
        return describe(name)?.let { (source, title) -> "${source ?: Wording.ToolCalls.mcp} / $title" } ?: name
    }

    /** ToolSearch's "select:a,b" query: the tools it names; null for a search. */
    fun selected(query: String): List<String>? =
        if (!query.startsWith("select:")) null else query.removePrefix("select:").split(",").map { it.trim() }.filter { it.isNotEmpty() }

    private val BRANDS = mapOf("github" to "GitHub", "gitlab" to "GitLab", "gmail" to "Gmail", "gdrive" to "Google Drive",
        "google_drive" to "Google Drive", "gcal" to "Google Calendar", "slack" to "Slack", "notion" to "Notion",
        "linear" to "Linear", "jira" to "Jira", "figma" to "Figma", "postgres" to "Postgres", "sqlite" to "SQLite",
        "playwright" to "Playwright", "sentry" to "Sentry")
}
