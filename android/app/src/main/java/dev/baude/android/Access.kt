package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** A host's access as a page shows it (and a chat's, sid): its rules, its changes, and the change being tried, with
 * what the host says it would do. The host decides all of it; nothing's changed till Apply. */
class AccessModel(val conn: String, val sid: String? = null) {
    /** Somebody on the page: person null, a machine's or everyone's name only. */
    class Entry(val who: String, val name: String, val person: Person?, val level: String?)
    /** A change picked but not made: who it's to ("" for the only-shared switch), what they'd have, and what it'd do in
     * words (null: asked). */
    class Trying(val who: String, val set: Msg.AccessSet, val said: List<String>?)

    var state by mutableStateOf<Msg.AccessState?>(null)
    var chat by mutableStateOf<Msg.AccessChat?>(null)
    var log by mutableStateOf<List<Msg.AccessChange>>(emptyList())
    var why by mutableStateOf<String?>(null) // (why the host didn't say)
    var trying by mutableStateOf<Trying?>(null)

    val known: List<Msg.Operator> get() = state?.operators.orEmpty()
    val editable: Boolean get() = state?.editable == true || sid != null
    private fun grant(who: String) = state?.grants.orEmpty().firstOrNull { it.who == who }?.level

    fun load() = Mesh.ask(conn, Msg.Access(session = sid, log = true).json()) { r ->
        if (r.optString("op") == Op.ERROR) { why = Msg.Error.from(r).said.orEmpty(); return@ask }
        val a = Msg.AccessReply.from(r)
        why = null
        state = a.state
        chat = a.chat
        log = a.log.orEmpty()
    }

    fun nameOf(who: String): String = when {
        who == PhoneAccess.EVERY -> Wording.Access.everyOperator
        who.startsWith("operator:") -> People.of(who.substringAfter(":"), known = known).name
        else -> state?.machines.orEmpty().firstOrNull { it.id == who.substringAfter(":") }?.name ?: People.machine(who.substringAfter(":"))
    }

    private fun person(id: String) = People.of(id, known = known)
    private fun entry(id: String, level: String?) = person(id).let { Entry(PhoneAccess.operator(id), it.named, it, level) }

    val owner: Entry? get() = state?.owner?.let { entry(it, Level.HOST_WRITE.wire) }

    /** The operators with a level set here, by name; then what every operator invited here has. */
    val operators: List<Entry> get() = state?.grants.orEmpty().mapNotNull { g -> g.who?.takeIf { it.startsWith("operator:") }
        ?.substringAfter(":")?.takeIf { it != state?.owner }?.let { entry(it, g.level) } }.sortedBy { it.name.lowercase() } +
        Entry(PhoneAccess.EVERY, Wording.Access.everyOperator, null, grant(PhoneAccess.EVERY))

    /** Those known here with no level set: who Add an Operator offers. */
    val addable: List<Entry> get() = known.mapNotNull { it.id }.filter { it != state?.owner && grant(PhoneAccess.operator(it)) == null }
        .map { entry(it, null) }.sortedBy { it.name.lowercase() }

    val machines: List<Entry> get() = state?.machines.orEmpty().map { m -> PhoneAccess.machine(m.id.orEmpty()).let {
        Entry(it, m.name.orEmpty(), null, grant(it)) } }.sortedBy { it.name.lowercase() }

    /** Those a chat's shared with or could be, by name: every operator known but its host's own, and each machine it's
     * shared with. */
    val sharers: List<Entry> get() {
        val shares = chat?.shares.orEmpty().associate { it.who.orEmpty() to it.level }
        val ids = (known.mapNotNull { it.id } + shares.keys.filter { it.startsWith("operator:") }.map { it.substringAfter(":") }).distinct()
        return ids.filter { it != state?.owner && !Operators.isMe(it, conn) }.map { entry(it, shares[PhoneAccess.operator(it)]) }.sortedBy { it.name.lowercase() } +
            shares.filter { it.key == PhoneAccess.EVERY || it.key.startsWith("machine:") }.map { Entry(it.key, nameOf(it.key), null, it.value) }
    }

    /** A change picked: the host asked what it'd do. lends: what else to say of it here. */
    fun pick(set: Msg.AccessSet, lends: String? = null) {
        val t = Trying(set.who.orEmpty(), set, null)
        trying = t
        val ask = Msg.AccessExplain(session = sid, set = Msg.AccessTry(session = sid, who = set.who, level = set.level, share = set.share, only = set.only)).json()
        Mesh.ask(conn, ask) { r ->
            if (trying !== t) return@ask
            val said = if (r.optString("op") == Op.ERROR) listOf(Msg.Error.from(r).said.orEmpty())
                else does(Msg.AccessExplained.from(r), lends)
            trying = Trying(t.who, set, said)
        }
    }

    /** What a change would do: a line for each person it gives something or takes something from, then what else to
     * know (what it lends, in place of the host's own word of the same). */
    private fun does(a: Msg.AccessExplained, lends: String?): List<String> {
        val changes = a.changes.orEmpty().flatMap { d -> listOfNotNull(
            d.gains.orEmpty().takeIf { it.isNotEmpty() }?.let { Wording.Access.gains(name = d.name.orEmpty(), what = it.joinToString(", ")) },
            d.loses.orEmpty().takeIf { it.isNotEmpty() }?.let { Wording.Access.loses(name = d.name.orEmpty(), what = it.joinToString(", ")) }) }
        return changes.ifEmpty { listOf(Wording.Access.noChange) } + (lends?.let(::listOf) ?: a.warnings.orEmpty())
    }

    fun apply() = trying?.let { send(it.set) } ?: Unit
    fun undo(change: Msg.AccessChange) = send(Msg.AccessSet(undo = change.id))

    private fun send(set: Msg.AccessSet) {
        Mesh.ask(conn, set.json()) { r ->
            if (r.optString("op") == Op.ERROR) return@ask toast(Wording.Access.failed(why = Msg.Error.from(r).said.orEmpty()))
            val a = Msg.AccessSetReply.from(r)
            trying = null
            a.state?.let { state = it }
            if (sid != null) chat = a.chat
            if (a.change != null) log = listOf(a.change) + log
        }
    }

    /** A change as its row says it, and whether it can be undone: not one that undid another, or has been. */
    fun changeSaid(x: Msg.AccessChange): String {
        val by = x.by?.let { person(it).name } ?: Wording.Operators.noOperator
        if (x.only == true) return if (x.now != null) Wording.Access.changedOnly(by = by) else Wording.Access.changedOpen(by = by)
        val who = nameOf(x.who.orEmpty())
        fun level(l: String?) = if (l == null) Wording.Access.levelNone else Level.of(l)?.said ?: ShareLevel.of(l)?.said ?: l
        return if (x.was == null) Wording.Access.changed(by = by, who = who, level = level(x.now))
            else Wording.Access.changedFrom(by = by, who = who, was = level(x.was), level = level(x.now))
    }
    fun undone(x: Msg.AccessChange) = log.any { it.undoes == x.id }
}

/** What somebody may be given: its wire word (null: taken away), its name, and what it lets them do. */
private class Rung(val wire: String?, val name: String, val means: String?)

private val RUNGS get() = Level.entries.map { Rung(it.wire, it.said, it.means) }
private val SHARES get() = listOf(Rung(null, Wording.Access.notShared, null)) + ShareLevel.entries.map { Rung(it.wire, it.said, it.means) }

/** Somebody's row: their face and name, and their level, a list of the levels with what each means under it. A level
 * picked isn't given yet: what it'd do shows under the row, with Apply. */
@Composable
private fun LevelRow(m: AccessModel, e: AccessModel.Entry, rungs: List<Rung>, owner: Boolean = false, pick: (Rung) -> Unit) {
    val c = LocalBaude.current
    val trying = m.trying?.takeIf { it.who == e.who }
    val now = if (trying != null) (trying.set.level ?: trying.set.share) as? String else e.level
    val rung = rungs.firstOrNull { it.wire == now } ?: rungs.first()
    var open by remember(e.who) { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth()) {
        ActionRow(e.name, null, titleLines = 2, onClick = if (owner || !m.editable) null else ({ open = true }), prefix = { Mark(e) }, suffix = {
            if (owner) Text(Wording.Access.owner, style = Type.body, color = c.dim, maxLines = 1)
            else Box {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(rung.name, style = Type.body, color = if (trying != null) c.accent else if (rung.wire == null || rung.wire == Level.NONE.wire) c.dim else c.fg,
                        maxLines = 1)
                    if (m.editable) Icon(Adwaita.PanDown, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
                }
                Popover(open, { open = false }, ticks = Ticks.END, width = 300.dp) {
                    for (r in rungs) MenuLine(label = r.name, onClick = { open = false; pick(r) }) {
                        Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                            Text(r.name, style = Type.body, color = c.fg)
                            r.means?.let { Text(it, style = Type.caption, color = c.dim) }
                        }
                        Tick(r.wire == rung.wire, true)
                    }
                }
            }
        })
        if (trying != null) Tried(m, trying)
    }
}

@Composable
private fun Mark(e: AccessModel.Entry) {
    val c = LocalBaude.current
    if (e.person != null) Face(e.person, 28.dp)
    else Box(Modifier.size(28.dp), contentAlignment = Alignment.Center) {
        Icon(if (e.who == PhoneAccess.EVERY) Adwaita.SystemUsers else Adwaita.NetworkServer, null, tint = c.dim, modifier = Modifier.size(18.dp.icon))
    }
}

/** What a change picked would do, as the host says, with Cancel and Apply. */
@Composable
private fun Tried(m: AccessModel, t: AccessModel.Trying) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxWidth().padding(start = 52.dp, end = 12.dp, bottom = 10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (t.said == null) Text(Wording.Access.asking(host = Mesh.label(m.conn)), style = Type.caption, color = c.dim) else for (line in t.said) Text(line, style = Type.caption, color = c.dim)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
            Button(Wording.Common.cancel) { m.trying = null }
            Button(Wording.Access.apply, suggested = true, enabled = t.said != null) { m.apply() }
        }
    }
}

/** Settings → Access: each host picked, with who may do what on it. */
@Composable
fun AccessPage() {
    val c = LocalBaude.current
    Mesh.tick.value
    val all = listOf("phone") + subscriptionHosts() // (the phone's own too: it's a host)
    Column(Modifier.fillMaxSize().background(c.frame).verticalScroll(rememberScrollState())) {
        val shown = HostsFilter("access_hosts", all, picked() ?: "phone")
        for (h in shown) androidx.compose.runtime.key(h) { HostAccess(h, named = shown.size > 1) }
    }
}

/** A host's access: its owner, each operator's level, the machines with no operator, and every change with Undo.
 * brief: the levels only (Meta's, under a reply). */
@Composable
fun HostAccess(hostId: String, named: Boolean, brief: Boolean = false) {
    val c = LocalBaude.current
    val m = remember(hostId) { AccessModel(hostId) }
    LaunchedEffect(hostId, Mesh.conn(hostId)?.state == "up") { m.load() }
    if (named) Text(Mesh.label(hostId), style = Type.title, color = c.fg,
        modifier = Modifier.padding(start = 14.dp, end = 10.dp, top = 14.dp, bottom = 2.dp))
    m.why?.let { why -> BoxedList(listOf(why), "") { ActionRow(it, null, titleLines = 3) }; return }
    if (m.state == null) return
    fun level(e: AccessModel.Entry, r: Rung) {
        val was = e.level ?: Level.NONE.wire
        if (r.wire == was) m.trying = null
        else m.pick(Msg.AccessSet(who = e.who, level = r.wire?.takeIf { it != Level.NONE.wire } ?: NULL))
    }
    // (somebody added, not given a level yet: a row of their own till it's applied)
    val adding = m.trying?.who?.let { w -> m.addable.firstOrNull { it.who == w } }
    BoxedList<@Composable () -> Unit>(listOfNotNull(
        m.owner?.let { e -> { LevelRow(m, e, RUNGS, owner = true) {} } },
        *(m.operators.dropLast(1) + listOfNotNull(adding) + m.operators.takeLast(1)).map<AccessModel.Entry, @Composable () -> Unit> { e ->
            { LevelRow(m, e, RUNGS) { level(e, it) } } }.toTypedArray(),
        if (brief || !m.editable || m.addable.isEmpty()) null else ({ AddRow(m) }),
    ), "") { it() }
    if (m.machines.isNotEmpty()) {
        Heading(Wording.Access.unclaimed)
        BoxedList(m.machines, "") { e -> LevelRow(m, e, RUNGS) { level(e, it) } }
    }
    if (!brief) Changes(m)
}

/** Add an Operator: those the host knows with no level, to pick one of. */
@Composable
private fun AddRow(m: AccessModel) {
    val c = LocalBaude.current
    var open by remember { mutableStateOf(false) }
    Box {
        ActionRow(Wording.Access.addOperator, null, onClick = { open = true }, prefix = {
            Box(Modifier.size(28.dp), contentAlignment = Alignment.Center) { Icon(Adwaita.ListAdd, null, tint = c.fg, modifier = Modifier.size(16.dp.icon)) } })
        Popover(open, { open = false }) {
            for (e in m.addable) MenuLine(label = e.name, onClick = {
                open = false
                m.pick(Msg.AccessSet(who = e.who, level = Level.BAUDE_READ.wire))
            }) {
                Mark(e)
                Text(e.name, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** Every change made, the latest first, each with Undo. */
@Composable
private fun Changes(m: AccessModel, inset: Dp = 10.dp) {
    if (m.log.isEmpty()) return
    val c = LocalBaude.current
    var all by remember { mutableStateOf(false) }
    Heading(Wording.Meta.toolChanges)
    BoxedList(if (all) m.log else m.log.take(CHANGES), "", inset = inset) { x ->
        ActionRow(m.changeSaid(x), listOfNotNull(x.title?.ifBlank { null }?.takeIf { m.sid == null }, x.at?.let { ago(it.toLong()) }).joinToString(" · "),
            titleLines = 2, suffix = {
                if (m.undone(x)) Text(Wording.Access.undone, style = Type.caption, color = c.dim)
                else if (x.undoes == null && m.editable) Button(Wording.Common.undo) { m.undo(x) }
            })
    }
    if (!all && m.log.size > CHANGES) Box(Modifier.fillMaxWidth().padding(bottom = 10.dp), contentAlignment = Alignment.Center) {
        Button(Wording.Git.showMore) { all = true }
    }
}

private const val CHANGES = 8
private val NULL get() = org.json.JSONObject.NULL // (a level or a share taken away: null on the wire, not left out)

/** A chat's or a Bot's Share…: how far it's shared with each operator, and whether anyone else on its host may read it. */
@Composable
fun ChatAccess(item: Item, done: () -> Unit) {
    val c = LocalBaude.current
    val m = remember(item.hostId, item.s.id) { AccessModel(item.hostId, item.s.id.orEmpty()) }
    LaunchedEffect(m) { m.load() }
    val lends = if (item.s.sandbox?.on == true) Wording.Access.lendsSandbox else Wording.Access.lendsHost(host = Mesh.label(item.hostId))
    AlertDialog(
        onDismissRequest = done,
        title = { Text(Wording.FileView.share) },
        text = {
            Column(Modifier.widthIn(min = 280.dp).verticalScroll(rememberScrollState())) {
                Text(item.s.bot?.name ?: chatName(item.s) ?: Wording.Common.untitled, style = Type.body, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(bottom = 10.dp))
                m.why?.let { Text(it, style = Type.body, color = c.fg) }
                if (m.why == null && m.state != null) {
                    BoxedList(m.sharers, Wording.Access.notShared, inset = 0.dp) { e ->
                        LevelRow(m, e, SHARES) { r ->
                            if (r.wire == e.level) m.trying = null
                            else m.pick(Msg.AccessSet(session = m.sid, who = e.who, share = r.wire ?: NULL), lends.takeIf { r.wire == ShareLevel.WRITE.wire })
                        }
                    }
                    val only = m.trying?.set?.only ?: (m.chat?.only == true)
                    Box(Modifier.padding(top = 10.dp)) { BoxedList(listOf(Unit), "", inset = 0.dp) {
                        Column {
                            SwitchRow(Wording.Access.onlyShared, Wording.Access.onlySharedNote, only, titleLines = 2) { on ->
                                if (on == (m.chat?.only == true)) m.trying = null
                                else m.pick(Msg.AccessSet(session = m.sid, only = on))
                            }
                            m.trying?.takeIf { it.set.only != null }?.let { Tried(m, it) }
                        }
                    } }
                    Changes(m, inset = 0.dp)
                }
            }
        },
        confirmButton = { Button(Wording.Common.close, onClick = done) },
        containerColor = c.dialog,
    )
}
