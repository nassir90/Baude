package dev.baude.android

import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import org.json.JSONObject

/** Whether a chat's listing says its agent still runs a background task, a subagent's or a command's (client-core's
 * told.rs, runs). */
fun runs(task: String, agent: Boolean, listed: Msg.Session): Boolean {
    if (listed.state == "stopped") return false
    val running = listed.runningTasks
    // (an older host, without them: at least a command missing from its commands has ended)
        ?: return agent || listed.commands.orEmpty().any { it.id == task }
    return task in running
}

/** A subagent's status as its chat's host settles it: one said to be running that its agent isn't was interrupted. One
 * the turn waits for has no task's id here till it ends: its call's looked for. */
fun agentStatus(chat: Chat, a: Subagent): String {
    val said = a.status.value
    if (said != "running") return said
    val listed = Mesh.session(chat.hostId, chat.sid) ?: return said
    val calls = listed.runningSubagents
    val on = runs(a.agentId.value.orEmpty(), true, listed) || listed.state != "stopped" &&
        (if (calls != null) calls.any { it.id == a.toolUseId } else a.agentId.value == null) || ofTurn(chat, a.toolUseId)
    return if (on) said else "interrupted"
}

/** Per-request cap for subagent transcript fetches (1 MiB, matching daemon-core's default chunk limit). */
internal const val SUBAGENT_CHUNK_LIMIT = 1 shl 20
/** Cap while looking for which file is its own (its host sends only the small meta.json files: as many as most chats have). */
internal const val SUBAGENT_METAS_LIMIT = 64 shl 10
/** The same, asked of a host too old to leave the transcripts out: little of each comes before it's said to be had whole. */
internal const val SUBAGENT_OLD_HOST_LIMIT = 4096

/** The files beside a chat's transcript as they're held here: its subagents' own transcripts, and a small one
 * (agent-<id>.meta.json) that says what each is. Those come alone (metas), or one transcript by its name. An older host
 * refuses these (asked again without them) or ignores them (what comes of transcripts not asked for is said to be had
 * whole, so no more of them is sent). */
internal class AgentFiles {
    val held = HashMap<String, Pair<Long, Long>>() // (a file's: its next offset and mtime)
    private var useName = true
    private var useMetas = true // (a host can know name and not metas)
    private var oldHost = false // (it's sent transcripts not asked for)

    /** The next request: target's transcript, else the small files. */
    fun request(session: String, target: String? = null, limit: Int = SUBAGENT_CHUNK_LIMIT): JSONObject {
        val have = JSONObject()
        for ((n, at) in held) have.put(n, org.json.JSONArray(listOf(at.first, at.second)))
        val upTo = when {
            target != null -> limit
            oldHost || !useMetas -> SUBAGENT_OLD_HOST_LIMIT
            else -> SUBAGENT_METAS_LIMIT
        }
        return Msg.Subagents(session = session, name = target.takeIf { useName }, metas = true.takeIf { useMetas && target == null },
            have = have, limit = upTo).json()
    }

    /** Whether an older host refused the field asked with as unknown: it's asked with no more, at once. */
    fun refused(reply: JSONObject, target: String? = null): Boolean {
        if (!(if (target != null) useName else useMetas) || reply.optString("op") != Op.ERROR) return false
        if (Msg.Error.from(reply).code != WireCheck.INVALID) return false
        if (target != null) useName = false else useMetas = false
        return true
    }

    fun next(f: Msg.SubagentFile) = (f.next ?: f.size)?.toLong() ?: 0L

    fun took(f: Msg.SubagentFile, target: String? = null) {
        val n = f.name.orEmpty()
        val others = n != target && n.endsWith(".jsonl")
        if (others) oldHost = true
        held[n] = (if (others) f.size?.toLong() ?: next(f) else next(f)) to (f.mtime?.toLong() ?: 0L)
    }
}

/** What a subagent's small file says of it. */
internal class AgentMeta(val id: String, o: JSONObject) {
    private val text = { k: String -> (o.opt(k) as? String)?.ifBlank { null } }
    val call = text("toolUseId")
    val parent = text("parentAgentId") // (the agent it was started in, if it was one)
    val kind = text("agentType")
    val description = text("description")
    val finished = o.optBoolean("finished")
}

internal fun agentMeta(f: Msg.SubagentFile): AgentMeta? {
    val id = f.name.orEmpty().takeIf { it.endsWith(".meta.json") && !f.data.isNullOrEmpty() }
        ?.removePrefix("agent-")?.removeSuffix(".meta.json")?.ifBlank { null } ?: return null
    return try { AgentMeta(id, JSONObject(String(bytesOf(f.data!!), Charsets.UTF_8))) } catch (_: Exception) { null }
}

/** The subagents a chat's own subagents started: its transcript has none of them, so they're read from the small files
 * beside it (client-core's work.rs, take_subagents). */
internal class AgentMetas {
    private val metas = LinkedHashMap<String, AgentMeta>() // (by agent's id)
    val files = AgentFiles()

    /** A reply's files taken into the chat's subagents; whether there are more to ask for. */
    fun take(chat: Chat, reply: Msg.SubagentsReply): Boolean {
        for (f in reply.files.orEmpty()) {
            agentMeta(f)?.let { metas[it.id] = it }
            files.took(f)
        }
        // (those that have finished in the order they did, then those that haven't: the newest last)
        for (m in metas.values.sortedWith(compareBy({ !it.finished }, { files.held["agent-${it.id}.meta.json"]?.second }))) {
            val parent = m.parent?.let { metas[it]?.call } ?: continue
            val call = m.call ?: continue
            val a = chat.agents.firstOrNull { it.toolUseId == call || it.agentId.value == m.id }
                ?: Subagent(call, m.description ?: Wording.SidePanel.subagent, m.kind.orEmpty(), "").also { chat.agents.add(0, it) }
            a.parent.value = parent
            if (a.agentId.value == null) a.agentId.value = m.id
            if (m.finished && a.status.value == "running") a.status.value = "completed"
        }
        return reply.more == true
    }
}

/** The chat's subagents' own subagents, read as its page shows and again as its host says their files have changed. */
@Composable
private fun NestedReader(chat: Chat) {
    LaunchedEffect(chat, chat.hostId) {
        snapshotFlow { Mesh.session(chat.hostId, chat.sid)?.subagents?.toDouble() }.conflate().collect { at ->
            if (at == null || at == 0.0) return@collect // (none)
            readNested(chat.agentMetas, { asked(chat.hostId, chat.agentMetas.files.request(chat.sid)) }) { chat.agentMetas.take(chat, it) }
            delay(1000) // (their transcripts are written to all the while: no more than one read a second)
        }
    }
}

/** Asked till there's no more to come: again in a while if it couldn't be (its host away), not if it's refused. */
internal suspend fun readNested(metas: AgentMetas, ask: suspend () -> JSONObject, take: (Msg.SubagentsReply) -> Boolean) {
    while (true) {
        val r = ask()
        when {
            metas.files.refused(r) -> continue
            r.optString("op") == Op.SUBAGENTS -> if (!take(Msg.SubagentsReply.from(r))) return
            Msg.Error.from(r).code == WireCheck.INVALID -> return
            else -> delay(5000)
        }
    }
}

/** Where a row stands in a list's tree: how far it's nested, the levels whose line runs on past it (through), and
 * whether it has rows of its own under it. */
class Nest(val depth: Int, val through: Set<Int>, val starts: Boolean)

class AgentRow(val agent: Subagent, val nest: Nest)

/** The chat's subagents as they're listed: newest first, each with those it started right under it (rows.rs,
 * tree_order). */
fun agentRows(agents: List<Subagent>): List<AgentRow> {
    val ids = agents.mapTo(HashSet()) { it.toolUseId }
    val by = agents.groupBy { a -> a.parent.value?.takeIf { it in ids && it != a.toolUseId } }
    val out = ArrayList<Pair<Subagent, Int>>()
    fun walk(parent: String?, depth: Int) {
        for (a in by[parent].orEmpty()) {
            out.add(a to depth)
            walk(a.toolUseId, depth + 1)
        }
    }
    walk(null, 0)
    val through = through(out.map { it.second })
    return out.mapIndexed { i, (a, depth) -> AgentRow(a, Nest(depth, through[i], out.getOrNull(i + 1)?.let { it.second > depth } == true)) }
}

/** The subagents page's list. */
@Composable
internal fun AgentList(chat: Chat, open: (Subagent) -> Unit) {
    Mesh.tick.value
    NestedReader(chat)
    Scrolled {
        FinishedLists(chat, "agents", agentRows(chat.agents.toList()), Wording.SidePanel.noSubagents, { it.agent.toolUseId },
            { agentStatus(chat, it.agent) != "running" }, depth = { it.nest.depth }) { row ->
            val status = agentStatus(chat, row.agent)
            ActionRow(row.agent.description, rowLine(row.agent, status).ifEmpty { null }, onClick = { open(row.agent) },
                prefix = { AgentStatus(status) }, nest = row.nest,
                suffix = { Icon(Adwaita.GoNext, null, tint = LocalBaude.current.dim, modifier = Modifier.size(16.dp.icon)) })
        }
    }
}
