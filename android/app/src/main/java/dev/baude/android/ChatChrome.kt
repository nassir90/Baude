package dev.baude.android

import android.os.SystemClock
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/** What a chat's status bar, banner and stop button keep: what it's spent, its last turn, its context's usage, its
 * background tasks, whether its host still has it, the API retrying, an interrupt waiting. Compose state, changed on
 * the main thread. */
class Chrome {
    val waitingMode = mutableStateOf<String?>(null) // An unanswered pick, cleared by a confirming listing.
    internal var modePick: ModePick? = null
    internal val modeRefusal = mutableStateOf<ModeRefusal?>(null)
    val cost = mutableStateOf(0.0)
    var costSeen = 0.0                              // (the last total claude gave: spent_since)
    val lastTurn = mutableStateOf("")
    val categories = mutableStateOf<org.json.JSONArray?>(null)   // (what the tokens of its context are: askCategories)
    val usage = mutableStateOf<JSONObject?>(null)   // (what Meta's session said of its context: a chat's is listed)
    val outgrown = mutableStateOf(false)            // (a turn ended saying the prompt's too long)
    val retrying = mutableStateOf<JSONObject?>(null) // (an api_retry, till what it says next)
    val tasks = mutableStateMapOf<String, JSONObject>() // (a task's id: its fields, replaced whole as they change)
    val taskOrder = mutableStateListOf<String>()    // (the tasks' ids, in the order each was first heard)
    val missing = mutableStateOf(false)             // (its host answered the attach: no such session)
    val writes = mutableStateOf(true)               // (its host answered the attach: false, this phone only reads it)
    var interrupting = 0L                           // (an interrupt waiting: its token)
    var turnSent: Pair<String, List<Picked>>? = null // (what this phone sent for the turn going, text and files: Send again's)
    var restartAfterTurn = false                    // (signed in while it ran: its claude started again once it's over)
    var loginStandsIn = false                       // (its card's in for the error the transcript has yet to give)
    var keepsLogin = true                           // (its host keeps its sign-in, attach's answer says: else its card's
    var loginAsked = false                          // worked out here, once a turn (loginAsked), as older hosts' heads did)
    var loginTurns = 0L                             // (its turns that failed so, counted here: Logins.ask)
}

/** What claude's retrying, and what a host said as it stopped, per host: what it said and when (elapsed ms), kept
 * from the first of its words till it's back. */
object Stopping {
    val said = mutableStateMapOf<String, Pair<Msg.Stopping, Long>>()
    const val SAID_MS = 60_000L // (how long a host's last word as it stopped is said while it isn't back)
    private var listening = false

    fun listen() {
        if (listening) return
        listening = true
        Mesh.listeners.add { at, msg ->
            when (msg.optString("op")) {
                Op.STOPPING -> said[at] = Msg.Stopping.from(msg) to (said[at]?.second ?: SystemClock.elapsedRealtime())
                "connected" -> said.remove(at)
            }
        }
    }

    /** Milliseconds it's still said for, or 0 (nothing said, or said long ago). */
    fun left(at: String): Long = said[at]?.let { (SAID_MS - (SystemClock.elapsedRealtime() - it.second)).coerceAtLeast(0) } ?: 0

    /** What it said as it stopped, as a banner says it, or null. */
    fun line(at: String): String? {
        if (left(at) <= 0) return null
        val q = said[at]!!.first
        val name = Mesh.label(at)
        val restart = q.restart == true
        val left = q.left?.toInt()
        val total = q.procs?.toInt() ?: 0
        return when {
            left != null && left > 0 -> if (restart) Wording.HostStatus.restartingLeft(host = name, left = left, total = total)
                else Wording.HostStatus.stoppingLeft(host = name, left = left, total = total)
            left != null && total > 0 -> if (restart) Wording.HostStatus.restartingAllStopped(host = name)
                else Wording.HostStatus.stoppingAllStopped(host = name)
            else -> if (restart) Wording.HostStatus.restarting(host = name) else Wording.HostStatus.stopping(host = name)
        }
    }
}

/** Whether the chat is at a turn: its session lists it working or waiting, or it's Meta's, thinking. */
fun isWorking(chat: Chat): Boolean {
    val state = Mesh.session(chat.hostId, chat.sid)?.state
    return state == "working" || state == "waiting" || chat.thinking.value
}

/** A turn's error that says the window was outgrown. */
private val OVERFLOW = Regex("prompt is too long|context (window|length|size)|exceed\\w*[^.]{0,40}\\b(context|tokens)\\b|" +
    "too many tokens|maximum context", RegexOption.IGNORE_CASE)

/** What a result adds to what's been spent: its total is the session's so far; one lower than
 * the last seen is a count started again. */
fun spentSince(chrome: Chrome, m: JSONObject): Double {
    val spent = m.optDouble("total_cost_usd", 0.0).let { if (it.isNaN()) 0.0 else it }
    val seen = chrome.costSeen
    chrome.costSeen = spent
    return if (spent >= seen) spent - seen else spent
}

/** (the chat open) What its host says of it as it's heard: results, tasks, usage, retries; and its host back. */
fun chrome(chat: Chat): (String, JSONObject) -> Unit = l@{ at, msg ->
    if (at != chat.hostId) return@l
    if (msg.optString("op") == Op.CLAUDE) {
        val said = Msg.Claude.from(msg)
        if (said.session.orEmpty() == chat.sid) said.msg?.let { heard(chat, it) }
    }
}

private fun heard(chat: Chat, m: JSONObject) {
    val c = chat.chrome
    val type = m.optString("type")
    val top = m.str("parent_tool_use_id") == null
    when (type) {
        "_stderr" -> if (m.optString("subtype") == "mode_cancelled") chat.said.value = Wording.ChatHeader.modeCancelled
        "result" -> if (top) result(chat, m)
        "system" -> when (val sub = m.optString("subtype")) {
            "task_started", "task_progress", "task_updated", "task_notification" -> taskEvent(c, sub, m)
            "background_tasks_changed" -> for (t in m.optJSONArray("tasks").list()) {
                val id = t.str("task_id") ?: continue
                put(c, id, merge(c.tasks[id] ?: JSONObject().put("status", "running"), t))
            }
            "codex_context", "baude_context" -> {} // (its host lists it: Session's context)
            "compact_boundary" -> if (top) CompactMarks.heard(chat, m)
            "status" -> if (top) CompactMarks.heard(chat, m)
            "commands_changed" -> SlashCommands.changed(chat, m.optJSONArray("commands"))
            "api_retry" -> if (top) c.retrying.value = m
            "vcs_state_changed" -> repositoryChanged(chat, m)
            else -> Wording.ClaudeEvents.said(event = sub, level = m.str("level").orEmpty(),
                text = listOf(m.opt("content"), m.opt("text")).firstNotNullOfOrNull { (it as? String)?.ifBlank { null } }.orEmpty())
                .takeIf { it.isNotEmpty() }?.let { chat.lines.add(Line("note", it)) } // (claude_events: nothing, for the rest)
        }
        "assistant" -> if (!c.keepsLogin && !c.loginAsked) loginAsk(chat, m)?.let { c.loginAsked = true; Logins.ask(chat, it) }
    }
    if (top && type in setOf("stream_event", "assistant")) c.retrying.value = null
}

/** Claude committed, pushed, merged or rebased (vcs_state_changed, WindowDrafts.repository_changed): said in the
 * chat, with Show in Git (the branch, if it said one; the folder it was in, if not the chat's); the Git page reads the
 * history again as the chat goes on. */
private fun repositoryChanged(chat: Chat, m: JSONObject) {
    val branch = m.str("branch").orEmpty()
    val said = Wording.ClaudeEvents.repository(kind = m.optString("kind"), branch = branch)
    val folder = (m.opt("cwd") as? String)?.trimEnd('/')?.ifBlank { null }
        ?.takeIf { it != Mesh.session(chat.hostId, chat.sid)?.cwd?.trimEnd('/') }
    chat.lines.add(Line("gitnote", JSONObject().put("text", said).put("branch", branch).put("folder", folder ?: "").toString()))
}

private fun merge(into: JSONObject, from: JSONObject, skip: Set<String> = emptySet()): JSONObject {
    val o = JSONObject(into.toString())
    for (k in from.keys()) if (k !in skip) o.put(k, from.get(k))
    return o
}

/** A message of claude's saying its sign-in ran out (loginError), if the chat's a Claude Code one: another program's
 * isn't `claude auth login`'s to fix. */
private fun loginAsk(chat: Chat, m: JSONObject): String? =
    loginError(m)?.takeIf { program(Mesh.session(chat.hostId, chat.sid)?.model?.ifBlank { null }) == "claude" }

/** A turn's result (h_result): what it spent, its summary, whether the window's outgrown; what waited on it let go
 * of; the context asked again. */
private fun result(chat: Chat, m: JSONObject) {
    val c = chat.chrome
    c.cost.value += spentSince(c, m)
    val u = m.optJSONObject("usage") ?: JSONObject()
    val used = u.optInt("input_tokens") + u.optInt("cache_read_input_tokens") + u.optInt("cache_creation_input_tokens")
    c.lastTurn.value = Wording.StatusBar.lastTurn(turns = m.optInt("num_turns", 0),
        seconds = String.format(Locale.ROOT, "%.1f", m.optDouble("duration_ms", 0.0) / 1000), used = fmtTokens(used),
        written = fmtTokens(u.optInt("output_tokens")))
    if (m.optBoolean("is_error") && OVERFLOW.containsMatchIn(m.optString("result"))) c.outgrown.value = true
    val login = loginAsk(chat, m)
    if (!c.keepsLogin && !c.loginAsked) login?.let { Logins.ask(chat, it) } // (in place of the error)
    if (login == null && m.optBoolean("is_error")) // (why it failed: said once its transcript's read to here)
        chat.turnEnds.add(FailedTurn(m, chat.endedAt?.takeIf { it.uuid == m.str("uuid") }?.size?.toLong()))
    c.loginAsked = false
    c.turnSent = null
    if (c.restartAfterTurn) { // (signed in while it ran: its claude there started again on it now)
        c.restartAfterTurn = false
        Mesh.ask(chat.hostId, Msg.Stop(session = chat.sid, restart = true).json()) {}
    }
    c.interrupting = 0
    c.retrying.value = null
    CompactMarks.turnEnded(chat)
}

/** A turn that failed: its result, and its transcript's size as it ended (null: its host doesn't say, as for a chat
 * another started). */
internal class FailedTurn(val result: JSONObject, val size: Long?)

/** (its transcript taken up to [upTo]) Why each turn that had ended by there failed, after what it said. last: nothing
 * more of it to read for now, so also one whose end isn't known. */
internal fun sayTurnsFailed(chat: Chat, upTo: Long, last: Boolean = false) {
    if (chat.turnEnds.isEmpty()) return
    for (end in chat.turnEnds.toList()) {
        if (if (end.size == null) !last else end.size > upTo) continue
        chat.turnEnds.remove(end)
        turnFailed(end.result, chat.lines, chat.stopped)?.let { chat.lines.add(Line("note", it)) }
    }
}

/** What a turn that failed says of why, in a quiet line (history.rs's, as the desktop says it): the error its result
 * has, or its kind where it has none; nothing for one stopped, or whose error is already what the chat ends on. */
internal fun turnFailed(m: JSONObject, lines: List<Line>, stopped: Boolean): String? {
    if (stopped || !m.optBoolean("is_error") || m.optString("subtype") == "error_during_execution") return null
    val why = m.str("result")?.ifBlank { null } ?: m.str("subtype")?.ifBlank { null } ?: return null
    val last = lines.lastOrNull()
    if (last?.kind == "error" || last?.kind == "bot" && last.text.trim() == why.trim().trimStart('\u26a0').trim()) return null
    return if ("already has an active writer" in why) Wording.ChatNotes.codexThreadBusy else Wording.ChatNotes.turnError(why = why)
}

/** A background task's event (on_task_event): its fields kept, its status as the event says. */
fun taskEvent(c: Chrome, kind: String, m: JSONObject) {
    val id = m.str("task_id") ?: return
    var t = c.tasks[id] ?: JSONObject().put("task_id", id).put("status", "running")
    val skip = setOf("type", "subtype", "uuid", "session_id")
    t = when (kind) {
        "task_updated" -> m.optJSONObject("patch")?.let { merge(t, it) } ?: t
        "task_progress" -> merge(t, JSONObject().also { f ->
            for (k in m.keys()) if (k !in skip && k != "description") f.put(k, m.get(k))
            f.put("activity", m.opt("description") ?: JSONObject.NULL)
        })
        else -> merge(t, m, skip)
    }
    if (kind == "task_notification") t = merge(t, JSONObject().put("status", m.str("status") ?: "completed"))
    put(c, id, t)
}

private fun put(c: Chrome, id: String, t: JSONObject) {
    if (id !in c.tasks) c.taskOrder.add(id)
    c.tasks[id] = t
}

/** A task known already, its start read since: the call that started it, and where it writes. */
fun startedAs(c: Chrome, id: String, start: JSONObject) {
    val known = c.tasks[id] ?: return
    val more = listOf("tool_use_id", "output_file").filter { known.optString(it).isBlank() && start.optString(it).isNotBlank() }
    if (more.isNotEmpty()) c.tasks[id] = JSONObject(known.toString()).also { t -> for (k in more) t.put(k, start.getString(k)) }
}

/** What chat's host lists as running that nothing read of the chat has told of (started before what's read, or by a
 * subagent): on its pages, and counted, too. */
fun runningListed(chat: Chat, listed: Msg.Session?) {
    if (listed == null || listed.state == "stopped") return
    val later = chat.loaded.value // (else it's just been read to its end: older than what's read)
    var at = if (later) 0 else chat.agents.size
    for (s in listed.runningSubagents.orEmpty()) { // (oldest first; the page's the other way round)
        val i = chat.agents.indexOfFirst { it.toolUseId == s.id || s.task != null && it.agentId.value == s.task }
        if (i >= 0) at = i
        else chat.agents.add(at, Subagent(s.id.orEmpty(), s.what?.ifBlank { null } ?: Wording.SidePanel.subagent, s.kind.orEmpty(), ""))
        val a = chat.agents[at]
        if (a.agentId.value == null) a.agentId.value = s.task
        if (a.parent.value == null) a.parent.value = s.parent
    }
    val c = chat.chrome
    val unheard = listed.commands.orEmpty().filter { it.background == true && it.id != null && it.id !in c.tasks }
    for (t in unheard) taskEvent(c, "task_started", JSONObject().put("task_id", t.id).put("task_type", "local_bash")
        .put("description", t.what.orEmpty()).put("is_backgrounded", true))
    if (!later && unheard.isNotEmpty()) {
        val ids = unheard.map { it.id!! }
        c.taskOrder.removeAll(ids)
        c.taskOrder.addAll(0, ids)
    }
}

// ---- context

/** Meta's context's usage asked of its session (unlisted: ephemeral); a chat's is its listing's (contextShown). */
fun refreshContext(chat: Chat, model: String? = null) {
    val at = chat.hostId
    if (!takes(at, "control")) return
    val asked = model ?: Mesh.session(at, chat.sid)?.model?.ifBlank { null }
    controlAnswer(at, chat.sid, JSONObject().put("subtype", "get_context_usage")) { r, _ ->
        if (r != null && r.length() > 0) showUsage(chat, r, asked)
    }
}

/** What the tokens of a chat's context are, asked of its host (a session's listing has its count only). */
fun askCategories(chat: Chat) {
    val at = chat.hostId
    if (!takes(at, "control")) return
    controlAnswer(at, chat.sid, JSONObject().put("subtype", "get_context_usage")) { r, _ ->
        r?.optJSONArray("categories")?.let { chat.chrome.categories.value = it }
    }
}

/** A usage the session said: its window kept for the next session of the model's, and shown (set_usage: one with
 * neither a window nor a wish to be shown without one changes nothing). */
fun showUsage(chat: Chat, usage: JSONObject, model: String? = null) {
    val total = usage.optInt("maxTokens", 0)
    if (total <= 0 && !usage.optBoolean("showWithoutLimit")) return
    val m = model ?: Mesh.session(chat.hostId, chat.sid)?.model?.ifBlank { null }
    if (total > 0) rememberWindow(chat.hostId, m, total)
    chat.chrome.usage.value = usage
}

// ---- interrupt

/** The turn interrupted (BaudeWindow.interrupt): asked of its claude once; stopped outright if it doesn't end within
 * five seconds, or at once if its host says nothing's running. */
fun interrupt(chat: Chat) {
    val c = chat.chrome
    chat.stopAsked = true
    Mesh.queueUptoHost(chat) // (↑'s, on one its host has: its host sends them as the turn ends)
    if (c.interrupting != 0L) return
    val token = SystemClock.elapsedRealtime()
    c.interrupting = token
    controlAnswer(chat.hostId, chat.sid, JSONObject().put("subtype", "interrupt")) { r, _ ->
        if (r != null && r.has("running") && !r.optBoolean("running") && c.interrupting == token) stopStuck(chat, false)
    }
    Mesh.later(5000) { if (c.interrupting == token) stopStuck(chat, true) }
}

/** An interrupted turn not over in time (ran) or with nothing running to end it: said, and its session stopped. */
private fun stopStuck(chat: Chat, ran: Boolean) {
    chat.chrome.interrupting = 0
    if (!isWorking(chat)) return
    val model = Mesh.session(chat.hostId, chat.sid)?.model?.ifBlank { null }
    val program = when (program(model)) {
        "pi" -> Wording.Programs.pi
        "apple" -> Wording.Programs.apple
        "codex" -> Wording.Programs.codex
        else -> Wording.Report.claude
    }
    chat.said.value = if (ran) Wording.Interrupt.notStopped(program = program, seconds = 5) else Wording.Interrupt.notRunning(program = program)
    if (ran) Mesh.conn(chat.hostId)?.send(Msg.Stop(session = chat.sid).json())
}

/** A new chat on the host of one it no longer has (new_session_on): its folder the last used there, its model the
 * chat's if claude runs it, under the agent it's under; opened once the host has started it, with what's written and
 * attached in it if it's in its place (carry). */
fun newChatOn(chat: Chat, open: (String, String) -> Unit, cwd: String? = null, carry: Boolean = false) {
    val at = chat.hostId
    val s = Mesh.session(at, chat.sid)
    val model = s?.model?.ifBlank { null }?.takeIf { program(it) == "claude" }
    val msg = Msg.Start(prompt = "", cwd = cwd ?: HomePrefs.folder(Mesh.app, at) ?: "~", model = model,
        effort = if (model != null) s?.effort?.ifBlank { null } else null, mode = Levels.mode(at), draft = true,
        group = s?.group, spawnedBy = s?.spawnedBy?.ifBlank { null }).json()
    if (carry) return Mesh.startInstead(at, chat.sid, msg, open) { why ->
        if (why != null) chat.said.value = Wording.NewSession.hostRefused(host = Mesh.label(at), why = why)
    }
    Mesh.ask(at, msg) { r ->
        val id = Msg.Started.from(r).session?.id
        if (r.optString("op") == Op.STARTED && id != null) open(at, id)
        else chat.said.value = Wording.NewSession.hostRefused(host = Mesh.label(at), why = Msg.Error.from(r).said.orEmpty())
    }
}
