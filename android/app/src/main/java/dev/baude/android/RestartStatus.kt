package dev.baude.android

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue

/** What a host said of its restart, last asked (the wire's restart_status), as the desktop's restart_status keeps it. */
internal sealed interface RestartKnown {
    class Told(val status: Msg.RestartStatusReply) : RestartKnown
    /** Its code is older than the question: whether anything's waiting or running there isn't known. */
    object Older : RestartKnown
    /** It didn't answer, and why. */
    class Unanswered(val why: String) : RestartKnown
}

/** How often what's shown is asked for again (the desktop's LOOK_S). */
private const val RESTART_LOOK_MS = 2_000L

private fun restartKnown(r: org.json.JSONObject): RestartKnown {
    if (r.optString("op") != Op.ERROR) return RestartKnown.Told(Msg.RestartStatusReply.from(r))
    val e = Msg.Error.from(r)
    return if (e.code == "unsupported_operation" || e.error == "unsupported operation") RestartKnown.Older
        else RestartKnown.Unanswered(e.said.orEmpty())
}

/** The host asked where its restart stands, now and every RESTART_LOOK_MS while it's shown; null: not asked yet on the
 * connection there is, or not reached. */
@Composable
internal fun restartOf(hostId: String): RestartKnown? = restartsOf(listOf(hostId))[hostId]

/** restartOf, of each of these hosts (their connections' ids). */
@Composable
internal fun restartsOf(hostIds: List<String>): Map<String, RestartKnown> {
    Mesh.tick.value
    val known = remember { mutableStateMapOf<String, RestartKnown>() }
    val up = hostIds.filter { Mesh.conn(it)?.state == "up" }
    LaunchedEffect(up) {
        known.keys.retainAll(up.toSet())
        while (up.isNotEmpty()) {
            for (id in up) Mesh.ask(id, Msg.RestartStatus().json()) { r -> if (Mesh.conn(id)?.state == "up") known[id] = restartKnown(r) }
            kotlinx.coroutines.delay(RESTART_LOOK_MS)
        }
    }
    return known
}

/** What it said, as a status; one on code older than the question by what its info says of a restart waiting there
 * (null: none does). */
private fun RestartKnown.status(info: Msg.RestartState?): Msg.RestartStatusReply? = when (this) {
    is RestartKnown.Told -> status
    // (whether it lets this phone is its own to say, as it's asked)
    RestartKnown.Older -> info?.let { Msg.RestartStatusReply(to = it.to, pending = true, paused = it.paused, blockers = it.blockers, mayRestart = true) }
    is RestartKnown.Unanswered -> null
}

/** What a host's pending restart is onto, and what it waits for; null with none pending. */
private fun waitingLine(status: Msg.RestartStatusReply): String? {
    if (status.pending != true) return null
    val n = status.blockers.orEmpty().size
    val to = status.to?.ifBlank { null } // (none: one only an app asked for, onto the code it runs)
        ?: return if (status.paused == true) Wording.Hosts.restartPaused else Wording.Hosts.restartWaiting(n = n)
    // (a commit, short as the rows have it; one without a name says its version code)
    val version = if (to.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) to.take(7) else to
    return when {
        status.paused == true -> Wording.MeshVersions.updateHeld(version = version)
        n == 0 -> Wording.MeshVersions.updateReady(version = version)
        else -> Wording.MeshVersions.updateWaiting(version = version, n = n)
    }
}

/** How many of what holds a restart ⋮ → Mesh names. */
private const val NAMED = 3

/** The Mesh page's lines under a host, dim: its update waiting and for what, by name; or that it can't say. */
internal fun restartLines(known: RestartKnown?, info: Msg.RestartState?, host: String, title: (Msg.RestartBlocker) -> String): List<String> {
    if (known is RestartKnown.Unanswered) return listOf(Wording.Hosts.restartUnanswered(host = host, why = known.why))
    val status = (known ?: return emptyList()).status(info) ?: return listOf(Wording.Hosts.restartOlder(host = host))
    val line = waitingLine(status) ?: return emptyList()
    val names = status.blockers.orEmpty().map(title)
    val named = names.take(NAMED).joinToString(", ")
    return listOfNotNull(line, when {
        names.isEmpty() -> null
        names.size > NAMED -> Wording.MeshVersions.holdingMore(names = named, n = names.size - NAMED)
        else -> named
    })
}

/** The restart dialog's: its lines, its rows (null: what's running isn't known), and whether Restart and Force Restart
 * are offered. */
internal class RestartSaid(val lines: List<String>, val rows: List<Msg.RestartBlocker>?, val can: Boolean)

internal fun restartSaid(known: RestartKnown?, info: Msg.RestartState?, host: String, up: Boolean): RestartSaid {
    if (!up) return RestartSaid(listOf(Wording.Hosts.down(host = host)), null, false)
    if (known == null) return RestartSaid(listOf(Wording.Hosts.restartAsking(host = host)), null, false)
    if (known is RestartKnown.Unanswered) return RestartSaid(listOf(Wording.Hosts.restartUnanswered(host = host, why = known.why)), null, false)
    // (an older one takes a restart as it always has)
    val status = known.status(info) ?: return RestartSaid(listOf(Wording.Hosts.restartOlder(host = host)), null, true)
    val blockers = status.blockers.orEmpty()
    val left = status.left.orEmpty()
    val can = status.mayRestart == true
    val cuts = status.cuts?.toInt() ?: 0
    return RestartSaid(listOfNotNull(waitingLine(status)) + if (!can) listOf(Wording.Hosts.restartRefused(host = host)) else listOfNotNull(
        Wording.Hosts.forceStops.takeIf { blockers.isNotEmpty() },
        if (left.isNotEmpty()) Wording.Hosts.restartLeft(n = left.size) else null,
        if (cuts > 0) Wording.Hosts.forceCuts(n = cuts) else null,
        if (known == RestartKnown.Older) Wording.Hosts.restartOlderLists(host = host) else null), blockers + left, can)
}

/** The connection the chat of what holds hostId's restart is on: an agent run's is on the host it says, by its own id
 * (null: that isn't one reached from here). */
internal fun blockerConn(hostId: String, b: Msg.RestartBlocker): String? = b.host?.ifBlank { null }.let { if (it == null) hostId else Mesh.connOfHost(it) }

/** See Thread, of what holds hostId's restart: its chat, run page or terminal opened, the restart held while it's
 * looked at (home's snackbar says so, till it's dismissed). */
internal fun seeBlocker(hostId: String, b: Msg.RestartBlocker, open: (String, String) -> Unit, tool: (String, String) -> Unit) {
    if (hostId !in RestartSnack.held) RestartSnack.held.add(hostId)
    RestartSnack.showing = hostId
    when (b.kind) {
        "terminal" -> { Terms.wanted[hostId] = b.terminal.orEmpty(); tool("terminal", hostId) }
        "task" -> { TaskLinks.pending = listOf(hostId, b.session.orEmpty(), b.task.orEmpty(), b.run.orEmpty()); open(hostId, b.session.orEmpty()) }
        else -> open(blockerConn(hostId, b) ?: return, b.session.orEmpty())
    }
}

/** What holds a restart, by name: a Bot's chat by the Bot's; one this phone may not see, that it is. */
internal fun blockerTitle(hostId: String, b: Msg.RestartBlocker): String {
    val s = b.session?.let { id -> blockerConn(hostId, b)?.let { Mesh.session(it, id) } }
    return (if (s?.bot != null && b.kind == "chat") chatName(s) else null) ?: b.name?.ifBlank { null }
        ?: b.what?.ifBlank { null } ?: Wording.Hosts.restartHidden
}
