package dev.baude.android

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import java.util.Base64

/** What the Operator page asks of hosts: the profile's edits and the cards, where the operator's key is. A host with
 * the key can only be told by asking: each of yours is, one after another, till one does it. */
private object Owners {
    /** Your hosts (reached over ssh, so by your own account) that know of operators. */
    fun hosts(): List<Connection> = Mesh.states.values.filter { it.state == "up" && it.place is Place.Direct && takes(it.info, Op.OPERATOR_SET) }

    /** Asked of each of your operator's machines in turn; refused(why): the last one's reason. */
    fun ask(msg: org.json.JSONObject, refused: (String) -> Unit, done: (Msg.OperatorReply) -> Unit) {
        val me = Operators.me()
        val to = hosts().filter { me == null || it.info?.operator == me }
        fun next(i: Int, why: String) {
            val c = to.getOrNull(i) ?: return refused(why)
            Mesh.ask(c.id, msg) { r -> if (r.optString("op") == Op.ERROR) next(i + 1, Msg.Error.from(r).said.orEmpty()) else done(Msg.OperatorReply.from(r)) }
        }
        next(0, Wording.Operators.keyElsewhere)
    }

    /** A machine made yours: its card signed where your key is, then taken by it (this phone: by itself). */
    fun claim(member: String) {
        fun not(why: String) = toast(Wording.Operators.claimFailed(why = why))
        ask(Msg.OperatorClaim(member = member).json(), ::not) { r ->
            if (member == PhoneHost.id) { if (!PhoneHost.claim(r.card)) not(Wording.Operators.badCard); return@ask }
            val conn = Mesh.connOfHost(member) ?: return@ask not(Wording.Operators.unknownMachine)
            Mesh.ask(conn, Msg.OperatorClaim(card = r.card).json()) { a -> if (a.optString("op") == Op.ERROR) not(Msg.Error.from(a).said.orEmpty()) }
        }
    }
}

/** Settings → Operator: you, as others see you (edited where your key is), your machines, everyone else known, and
 * invitations. */
@Composable
fun OperatorPage() {
    val c = LocalBaude.current
    Mesh.tick.value
    val me = Operators.me()
    val hosts = Owners.hosts()
    var editing by remember { mutableStateOf(false) }
    var inviting by remember { mutableStateOf<String?>(null) }
    var joining by remember { mutableStateOf(false) }
    val everyone = Operators.everyone()
    val mine = everyone.firstOrNull { it.id == me }
    Column(Modifier.fillMaxSize().background(c.frame).verticalScroll(rememberScrollState())) {
        if (me != null) Column(Modifier.fillMaxWidth().padding(top = 18.dp, bottom = 6.dp), horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp)) {
            val p = People.of(me)
            Face(p, 72.dp)
            Text(p.name, style = Type.title, color = c.fg)
            if (hosts.isNotEmpty()) Button(Wording.BotMemory.edit) { editing = true }
        } else BoxedList(listOf(Unit), "") {
            ActionRow(Wording.Operators.noOperator, null, suffix = {
                Button(Wording.Operators.setUp, suggested = true, enabled = hosts.isNotEmpty()) { editing = true } })
        }
        // (your machines, this phone with them; then those nobody's claimed, which you may)
        val yours = (mine?.machines.orEmpty() + listOfNotNull(PhoneHost.id.takeIf { Operators.mine.value?.id == me })).distinct()
        if (me != null) {
            val nobodys = (listOf(PhoneHost.id).filter { Operators.mine.value == null } + Mesh.states.values.filter { it.state == "up" &&
                it.place !is Place.Phone && it.info?.operator == null && takes(it.info, Op.OPERATOR_CLAIM) && Levels.has(it.id, Level.HOST_WRITE) }
                .mapNotNull { Mesh.hostIdOf(it.id) }).distinct() - yours.toSet()
            Heading(Wording.Operators.yourMachines)
            BoxedList(yours + nobodys, Wording.Operators.noOperator) { m ->
                ActionRow(if (m == PhoneHost.id) PhoneHost.name else People.machine(m), null, suffix = {
                    if (m in nobodys) Button(Wording.Operators.claim) { Owners.claim(m) } })
            }
        }
        val others = everyone.filter { it.id != me }
        if (others.isNotEmpty()) {
            Heading(Wording.Operators.others)
            BoxedList(others, "") { o -> People.of(o.id.orEmpty()).let { p ->
                ActionRow(p.name, o.machines.orEmpty().mapNotNull { People.machineNamed(it) }.joinToString(", "), prefix = { Face(p, 32.dp) }) } }
        }
        val inviters = inviters()
        val doing = listOfNotNull<Pair<String, () -> Unit>>(
            if (inviters.isEmpty()) null else Wording.Operators.invite to { inviting = (inviters.firstOrNull { it.id == picked() } ?: inviters[0]).id },
            if (hosts.none { takes(it.info, Op.OPERATOR_JOIN) }) null else Wording.Operators.join to { joining = true })
        if (doing.isNotEmpty()) BoxedList(doing, "") { (label, go) -> ButtonRow(label, Adwaita.GoNext, onClick = go) }
    }
    if (editing) EditOperator(me?.let { People.of(it) }) { editing = false }
    inviting?.let { InviteDialog(it, inviters().map { c -> c.id }) { inviting = null } }
    if (joining) JoinDialog(hosts.filter { takes(it.info, Op.OPERATOR_JOIN) }.map { it.id }) { joining = false }
}

private fun inviters() = Owners.hosts().filter { it.info?.operator != null && takes(it.info, Op.OPERATOR_INVITE) }

/** Your name, colour and picture (p null: set up, the key made on the host picked). */
@Composable
private fun EditOperator(p: Person?, done: () -> Unit) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    var name by remember { mutableStateOf(p?.name.orEmpty()) }
    var color by remember { mutableStateOf(p?.operator?.color) }
    var pick by remember { mutableStateOf<ByteArray?>(null) }
    var cleared by remember { mutableStateOf(false) }
    var why by remember { mutableStateOf<String?>(null) }
    val chosen = remember(pick) { pick?.let { pictureAt(it, 256, ::maxOf) } }
    val shown = if (cleared) null else chosen ?: Operators.picture(p?.operator)
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) pictureOr(ctx, uri).let { (png, no) -> if (png == null) toast(Wording.BotSettings.unreadable(why = no)) else { pick = png; cleared = false } }
    }
    fun go() {
        val n = tidy(name)
        if (n.isBlank()) return
        val msg = Msg.OperatorSet(name = n, color = color, picture = pick?.let { Base64.getEncoder().encodeToString(it) } ?: "".takeIf { cleared }).json()
        if (p != null) Owners.ask(msg, { why = it }) { done() }
        else Mesh.ask((Owners.hosts().firstOrNull { it.id == picked() } ?: Owners.hosts().firstOrNull() ?: return).id, msg) { r ->
            if (r.optString("op") == Op.ERROR) why = Msg.Error.from(r).said.orEmpty() else done()
        }
    }
    AlertDialog(
        onDismissRequest = done,
        title = { Text(Wording.Operators.title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Avatar(name.ifBlank { "?" }, shown, 72.dp, People.colorOf(p?.id.orEmpty(), color))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally)) {
                    Button(Wording.Operators.choosePicture) { launcher.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
                    if (shown != null) Button(Wording.BotSettings.removePicture) { pick = null; cleared = true }
                }
                NameField(name, { name = it }, Wording.Common.name, ::go)
                Text(Wording.Operators.color, style = Type.folder, color = c.dim)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    for (hex in People.COLORS) Box(Modifier.size(28.dp).clip(CircleShape)
                        .then(if (hex.equals(color, true)) Modifier.border(2.dp, c.fg, CircleShape) else Modifier)
                        .clickable { color = hex }.semantics { contentDescription = hex }.padding(4.dp).clip(CircleShape).background(hexColor(hex)!!))
                }
                why?.let { Text(it, style = Type.caption, color = c.dim) }
            }
        },
        confirmButton = { Button(if (p == null) Wording.Operators.setUp else Wording.Common.save, suggested = true, enabled = name.isNotBlank(), onClick = ::go) },
        dismissButton = { Button(Wording.Common.cancel, onClick = done) },
        containerColor = c.dialog,
    )
}

/** Invite an Operator…: the host, their level on it, then the invitation to give them. */
@Composable
private fun InviteDialog(first: String, hosts: List<String>, done: () -> Unit) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    var host by remember { mutableStateOf(first) }
    var level by remember { mutableStateOf(Level.BAUDE_READ) }
    var made by remember { mutableStateOf<Msg.OperatorInvited?>(null) }
    var why by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = done,
        title = { Text(if (made == null) Wording.Operators.invite.removeSuffix("…") else Wording.Operators.inviteCode) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val m = made
                if (m != null) {
                    SelectionContainer { Text(m.code.orEmpty(), style = Type.mono, color = c.fg) }
                    m.until?.let { Text(Wording.Operators.inviteUntil(time = formatNoticeWhen(it.toLong() * 1000)), style = Type.caption, color = c.dim) }
                } else {
                    if (hosts.size > 1) Choice(Wording.NewSession.host, hosts, host, { Mesh.label(it) }) { host = it }
                    Text(Wording.Operators.inviteLevel(host = Mesh.label(host)), style = Type.folder, color = c.dim)
                    for (l in Level.entries.drop(1)) Row(Modifier.fillMaxWidth().clickable { level = l }.padding(vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(l.said, style = Type.body, color = c.fg)
                            Text(l.means, style = Type.caption, color = c.dim)
                        }
                        Tick(l == level)
                    }
                }
                why?.let { Text(it, style = Type.caption, color = c.dim) }
            }
        },
        confirmButton = { made?.let { m -> Button(Wording.Common.copy, suggested = true) { ctx.getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText(Wording.Operators.inviteCode, m.code.orEmpty())) } }
            ?: Button(Wording.Common.create, suggested = true) {
                Mesh.ask(host, Msg.OperatorInvite(level = level.wire).json()) { r ->
                    if (r.optString("op") == Op.ERROR) why = Msg.Error.from(r).said.orEmpty() else made = Msg.OperatorInvited.from(r)
                }
            } },
        dismissButton = { Button(if (made == null) Wording.Common.cancel else Wording.Common.close, onClick = done) },
        containerColor = c.dialog,
    )
}

/** Use an Invitation…: the code somebody gave you, used by one of your machines (it's what joins theirs). */
@Composable
private fun JoinDialog(hosts: List<String>, done: () -> Unit) {
    val c = LocalBaude.current
    var host by remember { mutableStateOf(hosts.firstOrNull { it == picked() } ?: hosts.first()) }
    var code by remember { mutableStateOf("") }
    var why by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = done,
        title = { Text(Wording.Operators.join.removeSuffix("…")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (hosts.size > 1) Choice(Wording.NewSession.host, hosts, host, { Mesh.label(it) }) { host = it }
                Field(code, { code = it }, Wording.Operators.inviteCode)
                why?.let { Text(it, style = Type.caption, color = c.dim) }
            }
        },
        confirmButton = { Button(Wording.Operators.joinDo, suggested = true, enabled = code.isNotBlank()) {
            Mesh.ask(host, Msg.OperatorJoin(code = code.trim()).json()) { r ->
                if (r.optString("op") == Op.ERROR) why = Wording.Operators.joinFailed(why = Msg.Error.from(r).said.orEmpty()) else done()
            }
        } },
        dismissButton = { Button(Wording.Common.cancel, onClick = done) },
        containerColor = c.dialog,
    )
}
