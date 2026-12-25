package dev.baude.android

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.draw.alpha
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject

// ------------------------------------------------------------------------------------------------- boxed lists --

/** A boxed list (libadwaita's: a card rounded 12, rows ruled apart), 10 in from the page's edges (or inset: a dialog's,
 * flush with its sides), drawn as libadwaita's card (adwCard), wherever it is. */
@Composable
fun <T> BoxedList(rows: List<T>, empty: String, inset: Dp = 10.dp, row: @Composable (T) -> Unit) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxWidth().padding(inset)
        .adwCard(c)) { // (every boxed list's card: adwCard, the one look, side panel's and Settings' alike)
        if (rows.isEmpty()) Empty(empty)
        rows.forEachIndexed { i, r ->
            if (i > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(c.rule))
            row(r)
        }
    }
}

/** A dense list's row: the Fixes list's, and a task's inputs, triggers and runs (as Baude's navigation lists). */
val DENSE_ROW = 38.dp

/** A row of a boxed list (Adw.ActionRow): what's before it, its title and subtitle, what's after. compact: a dense
 * list's row, as high as the Fixes list's (DENSE_ROW), its text a little in from its edges. nest: where it stands in a
 * list whose rows start others: in from the edge, its tree lines from under its starter's mark, as a file's in Files. */
@Composable
fun ActionRow(title: String, subtitle: String?, onClick: (() -> Unit)? = null, prefix: (@Composable () -> Unit)? = null,
              suffix: (@Composable () -> Unit)? = null, titleLines: Int = 1, compact: Boolean = false, bold: Boolean = false,
              nest: Nest? = null) {
    val c = LocalBaude.current
    val line = c.fg.copy(alpha = 0.3f)
    Row(Modifier.fillMaxWidth().heightIn(min = if (compact) DENSE_ROW else 50.dp)
        .then(if (onClick != null) Modifier.clickable(onClick = onClick.tapping(title)) else Modifier)
        .then(if (nest == null) Modifier else Modifier.treeLines(nest.depth, nest.through, line, start = 12.dp, lineX = 8.dp.icon)
            .then(if (nest.starts) Modifier.treeStem(12.dp + Tokens.Rows.indent * nest.depth + 8.dp.icon, line) {
                size.height / 2 + 8.dp.icon.toPx() } else Modifier))
        .padding(start = 12.dp + Tokens.Rows.indent * (nest?.depth ?: 0), end = 12.dp)
        .padding(vertical = if (compact) 0.dp else 8.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        prefix?.invoke()
        Column(Modifier.weight(1f).padding(vertical = if (compact) 4.dp else 0.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, style = if (bold) Type.body.copy(fontWeight = FontWeight.Bold) else Type.body, color = c.fg, maxLines = titleLines,
                overflow = TextOverflow.Ellipsis)
            if (!subtitle.isNullOrBlank()) Text(subtitle, style = Type.caption, color = c.dim, maxLines = 2,
                overflow = TextOverflow.Ellipsis)
        }
        suffix?.invoke()
    }
}

/** A page that scrolls, its list at the top. */
@Composable
fun Scrolled(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), content = content)
}

/** When each finished row of a chat's pages (subagents', processes') was seen to finish, by "page/id". */
private val finishedAt = java.util.WeakHashMap<Chat, MutableMap<String, Long>>()
private val finishedOpen = java.util.WeakHashMap<Chat, MutableMap<String, androidx.compose.runtime.MutableState<Boolean>>>()
private const val FINISHED_MS = 300_000L

/** Rows as Finished folds them at now, ended saying when each finished, if it has: the list's, Finished's, and when the
 * next goes from one to the other. */
internal fun <T> folded(rows: List<T>, depth: (T) -> Int, ended: (T) -> Long?, now: Long): Triple<List<T>, List<T>, Long?> {
    val trees = ArrayList<MutableList<T>>()
    for (r in rows) if (depth(r) == 0 || trees.isEmpty()) trees.add(mutableListOf(r)) else trees.last().add(r)
    val folds = trees.map { t -> t.map(ended).takeIf { null !in it }?.maxOf { it!! }?.plus(FINISHED_MS) }
    val (past, on) = trees.zip(folds).partition { (_, at) -> at != null && at <= now }
    return Triple(on.flatMap { it.first }, past.sortedByDescending { it.second }.flatMap { it.first },
        folds.filterNotNull().filter { it > now }.minOrNull())
}

/** A page's rows as they're laid out: the running and lately finished in a boxed list (a finished one
 * greyed), those finished FINISHED_MS ago under it in Finished, folded till it's opened (its caret, as the Inbox's
 * Dismissed), the last to finish first; one running again back in the list. depth: how far in a row's nested under those
 * before it: it goes with the row it's under, once all of that one's have finished (rows.rs, fold). */
@Composable
fun <T> FinishedLists(chat: Chat, page: String, rows: List<T>, empty: String, id: (T) -> String,
                      finished: (T) -> Boolean, depth: (T) -> Int = { 0 }, row: @Composable (T) -> Unit) {
    val at = finishedAt.getOrPut(chat) { mutableMapOf() }
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
    val seen = System.currentTimeMillis() // (one time for all: those that finished before this in the order they're in)
    rows.forEach { r -> val k = "$page/${id(r)}"; if (finished(r)) at.putIfAbsent(k, seen) else at.remove(k) }
    val (live, old, due) = folded(rows, depth, { at["$page/${id(it)}"] }, now)
    LaunchedEffect(due) { if (due != null) { delay(due - System.currentTimeMillis()); now = System.currentTimeMillis() } }
    val greyed: @Composable (T) -> Unit = { r -> Box(Modifier.alpha(if (finished(r)) 0.55f else 1f)) { row(r) } }
    if (live.isNotEmpty() || old.isEmpty()) BoxedList(live, empty) { greyed(it) }
    if (old.isNotEmpty()) {
        val open = finishedOpen.getOrPut(chat) { mutableMapOf() }.getOrPut(page) { mutableStateOf(false) }
        GroupHead(Wording.Meta.finished, folded = !open.value) { open.value = !open.value }
        if (open.value) BoxedList(old, empty) { greyed(it) }
    }
}

// -------------------------------------------------------------------------------------------------- subagents --

/** How a subagent stands, as Baude's StatusSlot: working (a spinner), done, interrupted (grey), or gone wrong. */
@Composable
fun AgentStatus(status: String) {
    val c = LocalBaude.current
    when (status) {
        "running" -> CircularProgressIndicator(Modifier.size(16.dp.icon), color = c.fg.copy(alpha = 0.55f), strokeWidth = 2.dp)
        "completed" -> Icon(Adwaita.ObjectSelect, null, tint = c.success, modifier = Modifier.size(16.dp.icon))
        "interrupted" -> Icon(Adwaita.ProcessStop, null, tint = c.dim, modifier = Modifier.size(16.dp.icon))
        else -> Icon(Adwaita.DialogError, null, tint = c.destructive, modifier = Modifier.size(16.dp.icon))
    }
}

/** A count of tokens: 950, 12.3k, 1M. */
fun fmtTokens(n: Int): String = fmtTokens(n.toLong())

/** A count of tokens, past an Int's (a year's). */
fun fmtTokens(n: Long): String {
    fun one(x: Double) = String.format(java.util.Locale.ROOT, "%.1f", x).removeSuffix(".0")
    return if (n >= 1_000_000) Wording.Tokens.millions(n = one(n / 1_000_000.0))
        else if (n >= 1000) Wording.Tokens.thousands(n = one(n / 1000.0)) else "$n"
}

/** A subagent's line under its title, as Baude's describe(): its kind, how it ended if it went wrong, what it's
 * used, and what it's doing while it runs. */
fun describe(a: Subagent, status: String): String {
    val u = a.usage.value
    return listOfNotNull(a.kind.ifBlank { null }, status.takeIf { it == "failed" || it == "killed" },
        u?.optInt("tool_uses", 0)?.takeIf { it > 0 }?.let { Wording.SidePanel.toolUses(n = it) },
        u?.optInt("total_tokens", 0)?.takeIf { it > 0 }?.let { n -> Wording.SidePanel.tokens(n = fmtTokens(n)) },
        u?.optLong("duration_ms", 0)?.takeIf { it > 0 }?.let {
            Wording.Time.seconds(seconds = String.format(java.util.Locale.ROOT, "%.1f", it / 1000.0)) },
        a.activity.value.takeIf { status == "running" }).joinToString(" · ")
}

/** A subagent's line on its list row, as Baude's row_line(): what it's doing while it runs; once ended, nothing,
 * unless it failed or was killed (its ✓, ✕ or spinner says the rest; describe() is its page's). */
fun rowLine(a: Subagent, status: String): String = when (status) {
    "running" -> a.activity.value.orEmpty()
    "completed", "interrupted" -> ""
    else -> status
}

/** The subagents the chat's started (newest first), each opening into its own chat, read from its transcript on
 * the host (the subagents op), as Baude's Subagents page. */
@Composable
fun SubagentsPage(chat: Chat) {
    val held = shownAgents.getOrPut(chat) { mutableStateOf(null) } // (kept while other pages show)
    var shown by held
    LaunchedEffect(chat.showAgent.value) { // (View on a call's card: its subagent opened here)
        val id = chat.showAgent.value ?: return@LaunchedEffect
        chat.agents.firstOrNull { it.toolUseId == id }?.let { shown = it }
    }
    val a = shown
    if (a == null) {
        AgentList(chat) { shown = it }
        return
    }
    AgentDetail(chat, a, open = { shown = it }) { shown = null }
}

private val shownAgents = java.util.WeakHashMap<Chat, androidx.compose.runtime.MutableState<Subagent?>>()

/** What page (a subagent's transcript, Mesh.agentPage) can't be read as a chat's is for, by its host's subagents op: its
 *  agentId where the chat doesn't say it, and all of it, from its start, from a host too old to send its end (Info's
 *  agent_pages): only its own file by name once its agentId is known; till then the small files (AgentFiles), whose
 *  toolUseId says which is its own. */
internal class SubagentFeed(val agent: Subagent, val page: Chat = Chat("", "", agent)) {
    private val files = AgentFiles()
    val held get() = files.held
    private val parsedUpTo = HashMap<String, Long>() // (for our target file: bytes actually parsed into lines/calls)

    /** The filename of this subagent's transcript, or null until its agentId is known. */
    fun targetName(): String? = page.agentFile

    /** Next `subagents` request to send to the host. */
    fun request(session: String, limit: Int = SUBAGENT_CHUNK_LIMIT): JSONObject {
        val target = targetName()
        if (target != null && page.offset >= 0 && page.offset != parsedUpTo[target]) parsedUpTo.remove(target) // (read as
            // a chat's is since, its host an older one now: read anew)
        if (target != null && (parsedUpTo[target] ?: 0L) == 0L) held.remove(target)
        return files.request(session, target, limit)
    }

    fun refused(reply: JSONObject) = files.refused(reply, targetName())

    /** Take one `subagents` reply. Returns true if another request should be sent immediately (more chunks remain,
     *  or agentId was just discovered via `.meta.json` and the target file still needs to be read from offset 0). */
    suspend fun take(reply: Msg.SubagentsReply,
                     parseBytes: suspend (ByteArray) -> List<Line> = { parse(it, sidechain = true) }): Boolean {
        val came = reply.files.orEmpty()
        // Scan *.meta.json first: `.jsonl` sorts alphabetically before `.meta.json`, so matching meta first lets us
        // parse the target `.jsonl` in the same reply when both arrive together.
        var discoveredNow = false
        if (targetName() == null && agent.toolUseId.isNotBlank()) {
            came.firstNotNullOfOrNull { f -> agentMeta(f)?.takeIf { it.call == agent.toolUseId } }?.let {
                agent.agentId.value = it.id
                discoveredNow = true
            }
        }
        val name = targetName()
        var parsedTarget = false
        var needTargetFromZero = false
        for (f in came) {
            val n = f.name.orEmpty()
            if (n == name && !f.data.isNullOrEmpty()) {
                val offset = f.offset?.toLong() ?: 0L
                val haveParsed = parsedUpTo[n] ?: 0L
                if (offset == 0L || offset == haveParsed) {
                    applyChunk(offset, parseBytes(bytesOf(f.data)))
                    val next = files.next(f)
                    parsedUpTo[n] = next
                    page.offset = next // (read on from there as a chat's is, its host updated meanwhile)
                    parsedTarget = true
                } else if (haveParsed == 0L && offset > 0L) {
                    needTargetFromZero = true
                }
            }
            files.took(f, name)
        }
        // If agentId was just discovered via `.meta.json` after we had already skipped bytes of its `.jsonl`,
        // drop its `held` entry so the next request fetches it cleanly from offset 0.
        if (name != null && (needTargetFromZero || (discoveredNow && !parsedTarget && (parsedUpTo[name] ?: 0L) == 0L))) {
            held.remove(name)
            return true
        }
        val more = reply.more == true
        if (!more && name != null && (parsedUpTo[name] ?: 0L) > 0L && agentStatus(page, agent) != "running")
            settle(page.calls, "idle")
        return more || (discoveredNow && !parsedTarget)
    }

    private fun applyChunk(offset: Long, parsed: List<Line>) {
        val calls = page.calls
        val open = if (offset == 0L) calls.byId.mapValues { it.value.inputOpen to it.value.outputOpen } else emptyMap()
        if (offset == 0L) { // (read anew; else it's whole lines more of it, put after those read)
            page.empty()
            page.start = 0
            page.earlier.value = false
            page.readingEarlier = false
        }
        Mesh.take(page, parsed)
        for ((id, o) in open) calls.byId[id]?.let { it.inputOpen = o.first; it.outputOpen = o.second }
    }
}

/** A subagent's lines to display: its prompt first (in place of its file's first user record, the same), once they're read
 * back to its start, or there's none of them yet. */
fun agentLines(page: Chat): List<Line> {
    val parsed = page.lines.toList()
    val prompt = page.agent?.prompt.orEmpty()
    if (prompt.isBlank() || page.start > 0 || page.start < 0 && !page.loaded.value) return parsed
    val first = parsed.indexOfFirst { it.kind == "you" }
    val told = page.told?.takeIf { it.text == prompt } ?: Line("you", prompt).also { page.told = it } // (one row as it's drawn again)
    return listOf(told) +
        if (first >= 0 && parsed.take(first).none { it.kind == "bot" || it.kind == "call" || it.kind == "thinking" })
            parsed.filterIndexed { i, _ -> i != first } else parsed
}

/** A subagent said to be over waited for, till it goes on after all (its host's agent back). */
private suspend fun goesOn(chat: Chat, a: Subagent) = snapshotFlow { agentStatus(chat, a) == "running" }.first { it }

/** page read, and read on while its subagent goes on. */
private suspend fun follow(chat: Chat, page: Chat, a: Subagent) {
    val feed = SubagentFeed(a, page)
    while (true) { // (one request at a time)
        val info = Mesh.conn(page.hostId)?.info
        if (info == null) { // (its host not heard from yet: how it's read isn't known)
            if (withTimeoutOrNull(1_000) { snapshotFlow { Mesh.tick.value; Mesh.conn(page.hostId)?.info }.first { it != null } } == null)
                page.loaded.value = true
            continue
        }
        val over = agentStatus(chat, a) != "running" // (before it's read: what it wrote last is read then)
        if (page.agentFile != null && info.agentPages == true) {
            Mesh.read(page)
            snapshotFlow { page.reading }.first { !it }
            if (page.came && over) goesOn(chat, a)
            delay(if (page.came) 2_000 else 5_000)
            continue
        }
        val r = asked(chat.hostId, feed.request(chat.sid))
        if (feed.refused(r)) continue
        if (r.optString("op") != Op.SUBAGENTS) {
            page.loaded.value = true
            delay(5_000)
            continue
        }
        val again = feed.take(Msg.SubagentsReply.from(r)) { bytes -> withContext(Dispatchers.Default) { parse(bytes, sidechain = true) } }
        if (!again || page.lines.isNotEmpty()) page.loaded.value = true // (shown as it comes)
        if (again) continue
        if (over) goesOn(chat, a)
        if (a.agentId.value == null) withTimeoutOrNull(2_000) { snapshotFlow { a.agentId.value }.first { it != null } }
        else delay(2_000)
    }
}

@Composable
private fun AgentDetail(chat: Chat, a: Subagent, open: (Subagent) -> Unit, back: () -> Unit) {
    val c = LocalBaude.current
    Mesh.tick.value
    val status = agentStatus(chat, a)
    androidx.activity.compose.BackHandler(onBack = back)
    val page = remember(a) { Mesh.agentPage(chat, a) }
    DisposableEffect(page) { onDispose { Mesh.leaveAgentPage(page) } }
    LaunchedEffect(page, chat.hostId, chat.sid) { // (its host can be reached another way since, its chat with it)
        page.hostId = chat.hostId
        page.sid = chat.sid
    }
    LaunchedEffect(page) { follow(chat, page, a) }
    Column(Modifier.fillMaxSize()) {
        // its row, as its header: its status, its title and under it what it's done, back at the end
        Row(Modifier.fillMaxWidth().padding(start = 15.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            AgentStatus(status)
            Column(Modifier.weight(1f).padding(start = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(a.description, style = Type.title, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val d = describe(a, status)
                if (d.isNotBlank()) Text(d, style = Type.caption, color = c.dim)
            }
            IconButton(Adwaita.GoPrevious, Wording.SidePanel.allSubagents, onClick = back)
        }
        Box(Modifier.fillMaxSize().padding(top = 6.dp).inside(c)) {
            val view = { call: Call ->
                open(chat.agents.firstOrNull { it.toolUseId == call.id } ?: (page.agents.firstOrNull { it.toolUseId == call.id } ?: Subagent(call.id,
                    call.input.optString("description").ifBlank { Wording.SidePanel.subagent },
                    call.input.optString("subagent_type"), call.input.optString("prompt"))).also { s ->
                    s.status.value = when (call.state) {
                        "running", "background" -> "running"
                        "error" -> "failed"
                        "interrupted" -> "interrupted"
                        else -> "completed"
                    }
                })
            }
            AgentTalk(page, agentLines(page), Modifier.fillMaxSize(), view)
        }
    }
}

/** Mesh.ask, waited for. */
suspend fun asked(hostId: String, msg: JSONObject): JSONObject = kotlinx.coroutines.suspendCancellableCoroutine { k ->
    Mesh.ask(hostId, msg) { r -> if (k.isActive) k.resumeWith(Result.success(r)) }
}

// -------------------------------------------------------------------------------------------------- artifacts --

/** An artifact's icon, as Baude's ArtifactChip maps the one it's given (a globe for the rest). */
private fun artifactIcon(name: String?): ImageVector = when (name?.lowercase()) {
    "chart", "dashboard", "table" -> Adwaita.XOfficeSpreadsheet
    "calendar" -> Adwaita.XOfficeCalendar
    "map" -> Adwaita.Map
    "code" -> Adwaita.UtilitiesTerminal
    "doc", "document" -> Adwaita.XOfficeDocument
    "slides", "deck" -> Adwaita.XOfficePresentation
    "image" -> Adwaita.ImageXGeneric
    "music" -> Adwaita.AudioXGeneric
    "game" -> Adwaita.ApplicationsGames
    "mail" -> Adwaita.MailUnread
    else -> Adwaita.WebBrowser
}

/** What the chat published (or linked to), newest first: each opened in the browser, or its link copied, as Baude's
 * Artifacts page lists them. */
@Composable
fun ArtifactsPage(chat: Chat) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    fun open(url: String) = try {
        ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (_: Exception) {
        toast(Wording.Artifacts.noBrowser, ctx = ctx)
    }
    Scrolled {
        BoxedList(chat.artifacts.toList(), Wording.SidePanel.noArtifacts) { a ->
            // (its link is what Open and Copy act on; the line says only which version, once there's more than one)
            ActionRow(a.title, a.version?.toString()?.toIntOrNull()?.takeIf { it > 1 }?.let { Wording.Artifacts.linkVersion(version = it.toString()) },
                onClick = { open(a.url) },
                prefix = { Icon(artifactIcon(a.icon), null, tint = c.accent, modifier = Modifier.size(16.dp.icon)) },
                suffix = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Button(Wording.Common.open) { open(a.url) }
                        IconButton(Adwaita.EditCopy, Wording.Artifacts.copyLink) {
                            ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Artifact", a.url))
                            toast(Wording.Tabs.linkCopied, ctx = ctx)
                        }
                    }
                })
        }
    }
}
