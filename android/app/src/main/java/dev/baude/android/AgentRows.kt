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
    val listed = Mesh.session(chat.hostId, chat.sid)
    if (said != "running" || listed == null) return said
    val calls = listed.runningSubagents
    val on = runs(a.agentId.value.orEmpty(), true, listed) || listed.state != "stopped" &&
        (if (calls != null) calls.any { it.id == a.toolUseId } else a.agentId.value == null)
    return if (on) said else "interrupted"
}

/** What a subagent's meta.json says of it (Claude Code keeps one beside each one's transcript). */
private class AgentMeta(o: JSONObject) {
    private val text = { k: String -> (o.opt(k) as? String)?.ifBlank { null } }
    val call = text("toolUseId")
    val parent = text("parentAgentId") // (the agent it was started in, if it was one)
    val kind = text("agentType")
    val description = text("description")
    val finished = o.optBoolean("finished")
}

/** The subagents a chat's own subagents started: its transcript has none of them, so they're read from the small files
 * beside it that say what each is (client-core's work.rs, take_subagents). */
internal class AgentMetas(private val chat: Chat) {
    private val metas = LinkedHashMap<String, AgentMeta>() // (by agent's id)
    private val held = HashMap<String, Pair<Long, Long>>() // (a file's: its next offset and mtime, as held here)

    fun request() = Msg.Subagents(session = chat.sid, metas = true, limit = SUBAGENT_METAS_LIMIT,
        have = JSONObject().also { o -> for ((n, at) in held) o.put(n, org.json.JSONArray(listOf(at.first, at.second))) }).json()

    /** A reply's files taken in; whether there are more to ask for. (A host too old to know metas refuses it, or sends
     * whole transcripts: not asked on.) */
    fun take(reply: Msg.SubagentsReply): Boolean {
        val files = reply.files.orEmpty()
        for (f in files) {
            val name = f.name.orEmpty()
            if (!name.endsWith(".meta.json") || f.data.isNullOrEmpty()) continue
            val o = try { JSONObject(String(bytesOf(f.data), Charsets.UTF_8)) } catch (_: Exception) { continue }
            metas[name.removePrefix("agent-").removeSuffix(".meta.json")] = AgentMeta(o)
            held[name] = ((f.next ?: f.size)?.toLong() ?: 0L) to (f.mtime?.toLong() ?: 0L)
        }
        // (those that have finished in the order they did, then those that haven't: the newest last)
        for ((id, m) in metas.entries.sortedWith(compareBy({ !it.value.finished }, { held["agent-${it.key}.meta.json"]?.second }))) {
            val parent = m.parent?.let { metas[it]?.call } ?: continue
            val call = m.call ?: continue
            val a = chat.agents.firstOrNull { it.toolUseId == call || it.agentId.value == id }
                ?: Subagent(call, m.description ?: Wording.SidePanel.subagent, m.kind.orEmpty(), "").also { chat.agents.add(0, it) }
            a.parent.value = parent
            if (a.agentId.value == null) a.agentId.value = id
            if (m.finished && a.status.value == "running") a.status.value = "completed"
        }
        return reply.more == true && files.none { it.name.orEmpty().endsWith(".jsonl") }
    }
}

private val agentMetas = java.util.WeakHashMap<Chat, AgentMetas>()

/** The chat's subagents' own subagents, read as its page shows and again as its host says their files have changed. */
@Composable
private fun NestedReader(chat: Chat) {
    LaunchedEffect(chat, chat.hostId) {
        val metas = agentMetas.getOrPut(chat) { AgentMetas(chat) }
        snapshotFlow { Mesh.tick.value; Mesh.session(chat.hostId, chat.sid)?.subagents?.toDouble() }.conflate().collect { at ->
            if (at == null || at == 0.0) return@collect // (none)
            while (true) {
                val r = asked(chat.hostId, metas.request())
                if (r.optString("op") != Op.SUBAGENTS || !metas.take(Msg.SubagentsReply.from(r))) break
            }
            delay(1000) // (their transcripts are written to all the while: no more than one read a second)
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
