package dev.baude.android

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject

/** An artifact a chat published (its Artifact call and what it answered), or linked to, as Baude's Artifacts page
 * lists it (ArtifactChip): its link, title, version and icon. */
data class Artifact(
    val url: String,
    val title: String,
    val version: String? = null,
    val icon: String? = null,
    val description: String? = null,
    val path: String? = null,
)

/** A subagent a chat started (its Agent call): what it's for, its kind, what it was told, how it stands, and the id
 * its own transcript's named by (subagents/agent-<id>.jsonl), once known. */
class Subagent(val toolUseId: String, description: String, kind: String, prompt: String) {
    var description by mutableStateOf(description)
    var kind by mutableStateOf(kind)
    var prompt by mutableStateOf(prompt)
    val status = mutableStateOf("running") // (running, completed, failed, killed, interrupted)
    val agentId = mutableStateOf<String?>(null)
    val parent = mutableStateOf<String?>(null) // (the Agent call of the subagent that started it, if one did)
    val activity = mutableStateOf<String?>(null)
    val usage = mutableStateOf<JSONObject?>(null)
}

/** Is it claude's subagent tool (Agent, or Task as it was)? */
fun isAgent(name: String) = name == "Agent" || name == "Task"

private val AGENT_ID = Regex("""agentId:\s*([A-Za-z0-9_-]+)""")

/** An agent's id as Claude Code writes it in an Agent call's result ("agentId: <id>"), or null. */
fun findAgentId(text: String): String? = AGENT_ID.find(text)?.groupValues?.get(1)

/** A Claude artifact's address, or a ChatGPT Site's: its host's alone, whichever of its pages is linked (a Site is one
 * artifact), and no other site's that only starts as one (client-core's artifacts.rs has the same). */
val ARTIFACT_URL = Regex("""https://(?:claude\.ai/(?:code/)?artifact/[A-Za-z0-9_-]+|""" +
    """(?:[a-z0-9-]+\.)+chatgpt(?:-team)?\.site(?=[/?#]|[.:!_]*(?:$|[^A-Za-z0-9.:!_@&=+$%~\\-])))""")

private fun isSite(url: String) = !url.startsWith("https://claude.ai/")

/** The artifact url is the address of, whole: null for a page within a Site. */
fun artifactAddress(url: String): String? = (if (isSite(url)) url.removeSuffix("/") else url).takeIf(ARTIFACT_URL::matches)

/** What a link to an artifact whose title isn't known reads as. */
fun unnamedArtifact(url: String): String = if (isSite(url)) Wording.References.chatgptSite else Wording.References.claudeArtifact

/** What a call to Codex's Sites app does (create_site, get_deployment_status…); null for any other tool. */
private fun siteAction(tool: String): String? = tool.removePrefix("mcp__codex_apps__sites.").takeIf { it != tool }

/** Whether a call's noted for the Artifacts page: Claude's Artifact, or one of Sites' that makes a Site (its title) or
 * deploys it, or tells how that stands. */
fun publishes(tool: String): Boolean = siteAction(tool)?.let { it == "create_site" || "deploy" in it }
    ?: (tool.substringAfterLast("__") == "Artifact")

/** The slug (the first part of its address) and title of the Site a call makes, if it makes one. */
fun siteMade(use: JSONObject): Pair<String, String>? {
    if (siteAction(use.optString("name")) != "create_site") return null
    val input = use.optJSONObject("input") ?: return null
    return input.optString("slug").ifBlank { return null } to input.optString("title").ifBlank { return null }
}

/** A Site's title by those of the ones the chat made (by slug); null for a Claude artifact. */
fun siteTitle(titles: Map<String, String>, url: String): String? =
    if (isSite(url)) titles[url.removePrefix("https://").substringBefore('.')] else null

/** The Site a Sites call says is up ("Site URL: <address>", its title under it where its host passed it on). */
private fun site(text: String): Artifact? {
    fun says(what: String) = text.lineSequence().firstOrNull { it.startsWith(what) }?.removePrefix(what)?.trim()
    val url = says("Site URL: ")?.let(::artifactAddress) ?: return null
    return Artifact(url, says("Site title: ")?.ifBlank { null } ?: unnamedArtifact(url))
}

private val PUBLISHED = Regex("""Published (\S+) at (https://claude\.ai/(?:code/)?artifact/[A-Za-z0-9_-]+)""")

/** What an Artifact call, or a Sites one, published, from its result, as Baude reads it (artifact_from_call): nothing if it didn't. */
fun artifact(use: JSONObject, text: String): Artifact? {
    if (siteAction(use.optString("name")) != null) return site(text)
    val input = use.optJSONObject("input") ?: JSONObject()
    val m = PUBLISHED.find(text)
    val url = if (input.optString("type_url").isNotBlank()) ARTIFACT_URL.find(text)?.value else m?.groupValues?.get(2)
    url ?: return null
    val path = m?.groupValues?.get(1) ?: input.optString("file_path").ifBlank { null }
    val file = path?.substringAfterLast('/')?.substringBeforeLast('.')
    val title = input.optString("title").ifBlank { null }
        ?: file?.replace(Regex("[-_]+"), " ")?.trim()?.replaceFirstChar(Char::uppercase)?.ifBlank { null } ?: Wording.Artifacts.untitled
    return Artifact(url, title, Regex("""\(Version (\d+)""").find(text)?.groupValues?.get(1),
        Regex("""Icon: "([\w-]+)"""").find(text)?.groupValues?.get(1) ?: input.optString("icon").ifBlank { null },
        input.optString("description").ifBlank { null }, path)
}

/** A tag's text in a <task-notification>, trimmed: null if it isn't there. */
private fun taskTag(t: String, name: String) =
    Regex("<$name>(.*?)</$name>", RegexOption.DOT_MATCHES_ALL).find(t)?.groupValues?.get(1)?.trim()

/** A background task's end, as claude tells it (<task-notification>): its task's id, its call's, how it ended, what
 * it says of it, and a subagent's report. */
fun taskNote(t: String): JSONObject = JSONObject().put("task_id", taskTag(t, "task-id"))
    .put("tool_use_id", taskTag(t, "tool-use-id")).put("status", taskTag(t, "status"))
    .put("summary", taskTag(t, "summary").orEmpty().ifBlank { Wording.TranscriptNotes.taskFinished })
    .put("result", taskTag(t, "result").orEmpty()).put("output_file", taskTag(t, "output-file").orEmpty())

/** What a background task's end line says: what it was, which one, how it ended; failed:
 * it went wrong. */
class TaskSaid(val what: String, val desc: String, val ending: String, val failed: Boolean) {
    override fun toString() = "$what · $desc — $ending"
}

fun taskSaid(note: JSONObject): TaskSaid {
    val status = note.optString("status").ifBlank { "completed" }
    val summary = unescape(note.optString("summary").ifBlank { Wording.TranscriptNotes.taskFinished })
    val what = if (summary.startsWith("Agent") || summary.startsWith("Subagent")) Wording.Common.agent
        else Wording.TaskNotes.backgroundCommand
    val quoted = Regex("^[^\"]*\"(.*)\"", RegexOption.DOT_MATCHES_ALL).find(summary)?.groupValues?.get(1)
    var desc = (quoted ?: summary).trim().lines().first().ifEmpty { Wording.TaskNotes.unnamed }
    if (desc.length > 80) desc = desc.take(79) + "…"
    var ending = when (status) {
        "completed" -> Wording.TaskNotes.finished
        "failed", "error" -> Wording.TaskNotes.failed
        "killed" -> Wording.TaskNotes.stopped
        else -> status
    }
    Regex("exit code (\\d+)").find(summary)?.let { ending = Wording.TaskNotes.endingExit(ending = ending, code = it.groupValues[1]) }
    return TaskSaid(what, desc, ending, status in setOf("failed", "killed", "error"))
}

/** Text with its HTML character references read (html.unescape's, for the ones claude's notes have): named ones and
 * numbered ones, in one pass. */
private fun unescape(s: String): String = Regex("&(amp|lt|gt|quot|apos|#[0-9]+|#[xX][0-9a-fA-F]+);").replace(s) { m ->
    when (val e = m.groupValues[1]) {
        "amp" -> "&"
        "lt" -> "<"
        "gt" -> ">"
        "quot" -> "\""
        "apos" -> "'"
        else -> (if (e[1] == 'x' || e[1] == 'X') e.substring(2).toIntOrNull(16) else e.substring(1).toIntOrNull())
            ?.takeIf { Character.isValidCodePoint(it) }?.let { String(Character.toChars(it)) } ?: m.value
    }
}

/** A tool result's text: a string, or its text blocks'. */
fun resultText(content: Any?): String = when (content) {
    is String -> content
    is JSONArray -> content.list().filter { it.optString("type") == "text" }.joinToString("\n") { it.optString("text") }
    else -> ""
}
