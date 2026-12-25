package dev.baude.android

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject

/** One piece of what a call returned: its text (as code, tagged tag; a Read's lines numbered), or a subagent's report
 * (markdown). */
class Out(val text: String, val tag: String = "", val markdown: Boolean = false, val numbered: Boolean = false)

/** A tool call as its card has it: its input, how it stands (running, background, done, error,
 * interrupted), what came back, the permission answered for it, and the background task it became. */
class Call(val id: String, val name: String, input: JSONObject = JSONObject()) {
    val base = name.substringAfterLast("__")
    var input by mutableStateOf(input)
    var state by mutableStateOf("running")
    /** Of a turn that's over: its chat was listed idle since it was read, or it's marked as stopped. */
    var over = false
    /** Interrupted while it ran, by nothing but a listing that may be from before its turn (settle): listed may set it
     * going again. */
    var guessed = false
    var decision by mutableStateOf<String?>(null)
    val outputs = mutableStateListOf<Out>()
    val images = mutableStateListOf<HeldPicture>()
    var subagent by mutableStateOf(false)
    var inputOpen by mutableStateOf(false)
    var outputOpen by mutableStateOf(false)
    /** An answer_task call's, once it's taken: {task, run, values or text}. */
    var answer by mutableStateOf<JSONObject?>(null)
    /** An ask_user or revise_ask call's ask: shown in the chat as the Inbox shows it. */
    var askId by mutableStateOf<String?>(null)
    /** Asked to move to the background (moveToBackground): its Background hidden meanwhile. */
    var moving by mutableStateOf(false)
    private var report: String? = null
    private var taskId: String? = null
    private var taskType: String? = null
    private var taskStatus: String? = null

    /** (its chat closed) What it was given and gave let go of. */
    fun empty() {
        input = JSONObject()
        outputs.clear()
        images.clear()
        answer = null
        report = null
    }

    /** Its result, as ToolCard.set_result takes it. */
    fun result(text: String, isError: Boolean, pictures: List<HeldPicture>) {
        if (taskId == null) boundBy(text)
        if (isAgent(base) && text.isNotEmpty() && !text.startsWith("Async agent launched")) {
            if (text.trim() != report) {
                report = text.trim()
                outputs.add(Out(text, markdown = true))
            }
            if (taskId != null) taskStatus = "completed" // (its report: over, its own word of that heard or not)
        } else if (name == ANSWER_TASK && !isError && answerResult(text)?.also { answer = it } != null) {
            // (it went through: the card says what was answered, no Output to open)
        } else if (name in ASKS_PERSON && !isError && askMade(text)?.also { askId = it } != null) {
            // (the ask as the Inbox shows it, in the chat: AskInChat)
        } else if (text.isNotEmpty() && !isError && base == "WebSearch" && !text.trimStart().let { it.startsWith("{") || it.startsWith("[") }) {
            outputs.add(Out(cut(text), markdown = true))
        } else if (text.isNotEmpty() && !saidNothing(base, text, isError)) {
            outputs.add(Out(cut(text), numbered = base == "Read" && input.optString("file_path").isNotBlank()))
        }
        pictures.forEach { it.away() }
        images.addAll(pictures)
        state = if (isError) "error" else if (taskId != null && taskStatus == "running") "background" else "done"
    }

    /** A result that only says it's a task started (task_from_result). */
    private fun boundBy(text: String) {
        BACKGROUND_COMMAND.find(text)?.let { bind(it.groupValues[1], "local_bash"); return }
        if ("Async agent launched" in text) findAgentId(text)?.let { bind(it, "local_agent") }
    }

    /** It became a background task (a command or a subagent). */
    fun bind(id: String, type: String) {
        taskId = id
        taskType = type
        taskStatus = "running"
        if (type == "local_agent") subagent = true
        if (state == "done") state = "background"
    }

    /** Its task's state, by its chat's listing (settleTasks); fresh: started too lately for that to have it, maybe. */
    fun settle(listed: Msg.Session, fresh: Boolean) {
        val id = taskId.takeIf { taskStatus == "running" && (state == "background" || state == "interrupted") } ?: return
        state = if (fresh || runs(id, taskType == "local_agent", listed)) "background" else "interrupted"
    }

    /** The task ended (ToolCard.finish_task): its report, or a command's summary, and how it ended. */
    fun finish(status: String?, summary: String?, type: String?) {
        if (taskId != null && state != "running" && state != "background" && state != "interrupted") return
        val how = status?.ifBlank { null } ?: "completed"
        val kind = type ?: taskType ?: if (isAgent(base)) "local_agent" else "local_bash"
        if (kind == "local_agent") subagent = true
        if (!summary.isNullOrBlank() && kind != "local_bash" && summary.trim() != report) {
            report = summary.trim()
            outputs.add(Out(summary, markdown = true))
        } else if (kind == "local_bash" && !summary.isNullOrBlank()) outputs.add(Out(cut(summary), tag = how))
        taskStatus = how
        state = if (how == "completed") "done" else "error"
    }

    /** A server tool's result (a web search): only how it went. */
    fun served(isError: Boolean) {
        state = if (isError) "error" else "done"
    }
}

/** A chat's calls by id, and which groups of them are opened (by the first call's id). */
class ChatCalls {
    val byId = mutableStateMapOf<String, Call>()
    val opened = mutableStateMapOf<String, Boolean>()
    val autoOpened = HashMap<String, String>() // (a group: what it was last opened by itself for)
}

private val BACKGROUND_COMMAND = Regex("""Command (?:running in background|was manually backgrounded by user) with ID: (\S+?)\.?\s+Output is being written to: (\S+)""")

/** What Claude Code moves to the background as it runs. */
val BACKGROUNDABLE = setOf("Bash", "PowerShell", "Agent", "Task")

private fun cut(text: String) = if (text.length < 200_000) text
    else text.take(200_000) + "\n" + Wording.ToolCalls.cutChars(n = text.length)

private val FILE_WRITTEN = Regex("""(?:The file (?:(?! \()[^\n])+ has been updated successfully\.|File created successfully at: (?:(?! \()[^\n])+|The file was (?:edited|created|written|updated)\.?)(?:\s+\(file state is current in your context[^()\n]*\))?""")
private val SKILL_LAUNCHED = Regex("""Launching skill: [^\n]+""")

/** Is a call's whole result only that it went through (said_nothing): no Output to open. */
fun saidNothing(base: String, text: String, isError: Boolean): Boolean {
    if (isError) return false
    val t = text.trim()
    return base in setOf("Edit", "MultiEdit", "Write") && FILE_WRITTEN.matches(t) || base == "Skill" && SKILL_LAUNCHED.matches(t) ||
        base == "Codex file changes" && t == "completed" // (its status: its diffs are its Input, BaudeInternal#321)
}

/** An ask of the person: shown in the chat as the Inbox shows it. */
val ASKS_PERSON = setOf("mcp__chat__ask_user", "mcp__chat__revise_ask")

/** The ask an ask_user or revise_ask call made or put anew, or null. */
fun askMade(text: String): String? = toolReply(text)?.optString("ask")?.ifBlank { null }

/** A Bot's answer to its task's ask: drawn as "Answered <task>". */
const val ANSWER_TASK = "mcp__mesh__answer_task"

/** An answer_task call's answer in a line of at most 120 characters: each field = value (its
 * first line), · between (text as it is, the rest as JSON), or its text's first line. */
fun answerLine(input: JSONObject): String {
    fun first(v: String) = v.trim().lines().firstOrNull().orEmpty().take(120)
    val fields = input.optJSONObject("answer") ?: (input.opt("answer") as? String)?.let { runCatching { JSONObject(it) }.getOrNull() }
    if (fields != null) return first(fields.keys().asSequence().joinToString(" · ") { k ->
        val v = fields.opt(k)
        "$k = ${first(if (v is String) v else JSONObject.wrap(v).let { w -> if (w == null || w === JSONObject.NULL) "null" else w.toString() })}"
    })
    return first((input.opt("text") as? String).orEmpty())
}

/** What an answer_task call came back with, or null. */
fun answerResult(text: String): JSONObject? = toolReply(text)?.takeIf { it.opt("task") is String }

/** The mesh's tools that start a subagent on a host or message a chat there, which Baude draws as cards of their own. */
val MESH_CHAT_TOOLS = setOf("mcp__mesh__start_session", "mcp__mesh__start_subagent", "mcp__mesh__message_chat")  // (start_subagent: its name before)

/** A call's input line, as Baude's summarize_tool makes it: Claude's description, or what it touches. */
fun summary(rawName: String, rawInput: JSONObject?): String {
    val (name, input) = McpNames.normalizeCall(rawName, rawInput)
    if (rawInput == null && name == rawName) return ""
    fun first(v: String) = v.trim().lines().firstOrNull().orEmpty().take(120)
    val qs = input.optJSONArray("questions")
    if (name == "AskUserQuestion" && qs != null && qs.length() > 0 && qs.optJSONObject(0) != null) {
        val answers = input.optJSONObject("answers")
        if (answers != null && answers.length() > 0) return (0 until qs.length()).mapNotNull { qs.optJSONObject(it) }.filter { answers.has(it.optString("question")) }
            .joinToString(" · ") { q -> "${(q.opt("header") as? String)?.ifEmpty { null } ?: q.optString("question")}: ${answers.opt(q.optString("question"))}" }
        return first(qs.optJSONObject(0)!!.optString("question")) + if (qs.length() > 1) " (+${qs.length() - 1} more)" else ""
    }
    if (name == ANSWER_TASK) return answerLine(input)
    fun text(k: String) = input.opt(k) as? String
    if (name == "ToolSearch") McpNames.selected(text("query").orEmpty())?.let { picked -> return picked.joinToString(", ") { toolTitle(it) } }
    if (text("command") != null && text("description").orEmpty().isBlank()) return ""
    for (k in listOf("description", "command", "file_path", "notebook_path", "pattern", "url", "query", "prompt", "path", "skill"))
        text(k)?.takeIf { it.isNotBlank() }?.let { return first(it) }
    return ""
}

/** Text's lines, split at the breaks that matter. */
fun splitLines(s: String): List<String> {
    if (s.isEmpty()) return emptyList()
    val out = ArrayList<String>()
    var start = 0
    var i = 0
    while (i < s.length) {
        val ch = s[i]
        if (ch == '\n' || ch == '\r') {
            out.add(s.substring(start, i))
            if (ch == '\r' && i + 1 < s.length && s[i + 1] == '\n') i++
            start = i + 1
        }
        i++
    }
    if (start < s.length) out.add(s.substring(start))
    return out
}

val LANG_BY_EXT = mapOf(".py" to "python", ".js" to "javascript", ".ts" to "typescript", ".sh" to "bash", ".rs" to "rust",
    ".go" to "go", ".json" to "json", ".md" to "markdown", ".html" to "html", ".css" to "css", ".c" to "c", ".h" to "c",
    ".cpp" to "cpp", ".java" to "java", ".rb" to "ruby", ".toml" to "toml", ".yaml" to "yaml", ".yml" to "yaml",
    ".sql" to "sql", ".tsx" to "tsx", ".jsx" to "jsx")

/** A line of a call, a result, a task's end or a stop taken into the chat's lines and calls (the kinds parse gives). */
fun took(calls: ChatCalls, lines: MutableList<Line>, line: Line) {
    when (line.kind) {
        "call" -> {
            val o = line.said ?: return
            val id = o.optString("id")
            val (name, input) = McpNames.normalizeCall(o.optString("name"), o.optJSONObject("input"))
            calls.byId[id] = Call(id, name, input)
            lines.add(Line("call", id, line.uuid))
        }
        "result" -> {
            val o = line.said ?: return
            val call = calls.byId[o.optString("id")] ?: return
            if (o.optBoolean("server")) call.served(o.optBoolean("is_error"))
            else call.result(o.optString("text"), o.optBoolean("is_error"), line.pictures)
        }
        "task" -> {
            val o = line.said ?: return
            val call = calls.byId[o.optString("tool_use_id")]
            if (call != null) call.finish(o.optString("status"), o.optString("result").ifBlank { o.optString("summary") }, null)
            else lines.add(Line("tasknote", o.toString(), line.uuid))
        }
        "stopped" -> {
            val since = lines.takeLastWhile { it.kind != "you" }
            val cut = since.any { l -> l.kind == "call" && calls.byId[l.text]?.state.let { it == "running" || it == "interrupted" } }
            if (!cut) lines.add(Line("note", Wording.ChatNotes.interrupted, line.uuid))
            for (l in since) if (l.kind == "call") calls.byId[l.text]?.over = true
        }
    }
}

/** The calls a chat's host says aren't going on settled: with its session idle or stopped, those running never
 * will be. */
fun settle(calls: ChatCalls, state: String?) {
    if (state != "idle" && state != "stopped") return
    for (call in calls.byId.values) {
        if (call.state == "running") call.guessed = !call.over
        if (call.state == "running") call.state = "interrupted"
    }
}

/** The background tasks calls started, as their chat's host lists them now: one never said to have ended goes on while
 * its agent runs it, and was cut off if it doesn't. turn: the lines of a chat at a turn, whose own may not be listed yet
 * (history.rs, cut_tasks). */
fun settleTasks(calls: ChatCalls, turn: List<Line>, listed: Msg.Session?) {
    if (listed == null) return
    val fresh = sinceYou(calls, turn).toSet()
    for (call in calls.byId.values) call.settle(listed, call in fresh)
}

/** Whether a chat is at the turn that made this call: what it started may not be listed yet. */
fun ofTurn(chat: Chat, call: String) = isWorking(chat) && sinceYou(chat.calls, chat.lines).any { it.id == call }

/** (its host lists its session, at work or not) At work: the calls since you last wrote that settle took for over by a
 * listing from before their turn (a chat opened as the app comes back, a call read before its turn's listed) going on
 * again. Not: every call there is, over. */
fun listed(calls: ChatCalls, lines: List<Line>, working: Boolean) {
    if (!working) return calls.byId.values.forEach { it.over = true }
    for (call in sinceYou(calls, lines)) if (call.guessed && !call.over && call.state == "interrupted") call.state = "running"
}

/** (a message of yours read after these lines) Their calls are of a turn that's over: one with no result by then was cut
 * off, its host gone in it, and says so whatever its chat's at now. (Its result, if it comes after all, is taken as any
 * is.) */
fun overtaken(calls: ChatCalls, lines: List<Line>) {
    for (call in sinceYou(calls, lines)) if (call.state == "running") call.state = "interrupted"
}

private fun sinceYou(calls: ChatCalls, lines: List<Line>) =
    lines.takeLastWhile { it.kind != "you" }.mapNotNull { if (it.kind == "call") calls.byId[it.text] else null }
