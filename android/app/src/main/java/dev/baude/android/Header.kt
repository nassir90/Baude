package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.input.pointer.pointerInput
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicInteger

/** A model a host offers: its value, its name, the efforts it takes (none: it has no effort setting). */
data class ModelChoice(val value: String, val name: String, val efforts: List<String>, val resolved: String? = null,
                       val defaultEffort: String? = null)

/** Thinking effort's levels as Baude says them. */
val EFFORT_LABELS = mapOf("off" to Wording.ModeEffort.effortOff, "low" to Wording.ModeEffort.effortLow,
    "medium" to Wording.ModeEffort.effortMedium, "high" to Wording.ModeEffort.effortHigh,
    "xhigh" to Wording.ModeEffort.effortXhigh, "max" to Wording.ModeEffort.effortMax)

/** Permission modes, Claude's, Codex's and Antigravity's. */
val MODES = listOf("default" to Wording.ModeEffort.manual, "acceptEdits" to Wording.ModeEffort.acceptEdits,
    "plan" to Wording.ModeEffort.plan, "auto" to Wording.ModeEffort.auto, "dontAsk" to Wording.ModeEffort.dontAsk,
    "bypassPermissions" to Wording.ModeEffort.bypass)
val CODEX_MODES = listOf("default" to Wording.ModeEffort.manual, "auto" to Wording.ModeEffort.auto,
    "bypassPermissions" to Wording.ModeEffort.codexBypass)
val ANTIGRAVITY_MODES = listOf("default" to Wording.ModeEffort.manual, "acceptEdits" to Wording.ModeEffort.acceptEdits,
    "plan" to Wording.ModeEffort.plan, "auto" to Wording.ModeEffort.auto, "bypassPermissions" to Wording.ModeEffort.bypass)

/** The permission modes a chat on prog can be set to. */
fun programModes(prog: String) = when (prog) { "codex" -> CODEX_MODES; "antigravity" -> ANTIGRAVITY_MODES; else -> MODES }

/** mode, as prog offers it: one it doesn't offer as Manual. */
fun programMode(prog: String, mode: String) =
    if (prog in setOf("codex", "antigravity") && programModes(prog).none { it.first == mode }) "default" else mode

/** The host lists a saved choice separately from the permission mode in force. */
internal fun nextModeLine(session: Msg.Session?): String? {
    val next = session?.nextPermissionMode?.takeIf { it.isNotBlank() } ?: return null
    val prog = program(session.model)
    val active = programMode(prog, session.mode?.ifBlank { null } ?: "default")
    if (active == next) return null
    fun label(value: String) = programModes(prog).firstOrNull { it.first == value }?.second ?: value
    return Wording.ChatHeader.modeNextLaunch(was = label(active), mode = label(next))
}

internal data class ModeRefusal(val active: String, val text: String) {
    fun forListing(session: Msg.Session?) = text.takeIf { session?.mode == null || session.mode == active }
}

internal data class ModeStatus(val lines: List<String>, val waiting: String?)

internal fun modeStatus(session: Msg.Session?, said: String?, waiting: String?): ModeStatus {
    val unresolved = waiting?.takeUnless { it == session?.mode || it == session?.nextPermissionMode }
    val slow = unresolved?.let { mode ->
        val label = programModes(program(session?.model)).firstOrNull { it.first == mode }?.second ?: mode
        Wording.ChatHeader.modeWaiting(mode = label)
    }
    return ModeStatus(listOfNotNull(said, session?.deliveryHold, nextModeLine(session), slow), unresolved)
}

/** The program a model runs on: claude, codex, antigravity, apple or pi. */
fun program(model: String?): String = when {
    model == null -> "claude"
    model.startsWith("agent/") -> if (model.endsWith("/apple")) "apple" else "pi"
    model.startsWith("codex/") -> "codex"
    model.startsWith("antigravity/") -> "antigravity"
    model == "apple" -> "apple"
    model.startsWith("ollama/") || model.startsWith("openai/") || model.startsWith("mlx-") -> "pi"
    else -> "claude"
}

/** The models a host offers: what its claude said it has (initialize's, with their efforts), and the others it can
 * run (its info's); "default" left out, as Baude leaves it. */
fun models(hostId: String): List<ModelChoice> {
    val info = Mesh.conn(hostId)?.info ?: return emptyList()
    val out = LinkedHashMap<String, ModelChoice>()
    for (m in info.init?.optJSONArray("models").list()) {
        val v = m.optString("value")
        if (v.isBlank() || v == "default") continue
        val efforts = if (m.optBoolean("supportsEffort")) m.optJSONArray("supportedEffortLevels").strings() else emptyList()
        out[v] = ModelChoice(v, m.optString("displayName").ifBlank { idName(v) ?: v }, efforts, m.optString("resolvedModel").ifBlank { null },
            m.str("defaultEffort"))
    }
    for (m in info.models.orEmpty()) {
        val v = m.value.orEmpty()
        if (v.isBlank() || v == "default" || v in out) continue
        val efforts = m.supportedEffortLevels.orEmpty()
        out[v] = ModelChoice(v, m.displayName.orEmpty().ifBlank { idName(v) ?: v }, efforts, m.resolvedModel?.ifBlank { null }, m.defaultEffort?.ifBlank { null })
    }
    return out.values.toList()
}

/** A model's id as it reads as a name where no host lists it (schema/icons/models/families.json's
 * names): claude-opus-4-7 is "Opus 4.7", gpt-5.4-codex "GPT 5.4 codex"; null where none says. */
fun idName(value: String): String? {
    for (f in ModelFamilies.all) for ((match, said) in f.names) {
        val hit = match.matchEntire(value) ?: continue
        return Regex("\\{(\\d+)\\}").replace(said) { g ->
            val part = hit.groups[g.groupValues[1].toInt()]?.value.orEmpty().replace(Regex("[-_]"), " ")
            part.take(1).uppercase() + part.drop(1)
        }
    }
    return null
}

/** A model's name, the same in every app whatever runs it and wherever: as listed names it, by
 * its value or what it resolves to (claude-opus-5-5 is opus, "Opus 5.5"); else as its id reads (idName); else its name
 * to what serves it ("qwen3:4b" for "ollama/qwen3:4b"). Its slug (modelSlug) is shown only on a long-press. */
fun modelName(value: String?, listed: List<ModelChoice>): String? {
    value ?: return null
    (listed.firstOrNull { it.value == value } ?: listed.firstOrNull { it.resolved == value })?.let { return it.name }
    if (value.startsWith("agent/")) value.removePrefix("agent/").substringAfter("/", "").takeIf { it.isNotEmpty() }
        ?.let { return modelName(it, listed) } // (another host's, run there: agent/<member>/<its value>)
    return idName(value) ?: when {
        value.startsWith("ollama/") -> value.removePrefix("ollama/")
        value.startsWith("openai/") && value.count { it == '/' } >= 2 -> value.split("/", limit = 3)[2]
        else -> value
    }
}

/** A model's slug, what its server or claude calls it: what listed says it resolves to, else
 * its value. */
fun modelSlug(value: String, listed: List<ModelChoice>): String = listed.firstOrNull { it.value == value }?.resolved ?: value

/** Shows a model's slug for a moment, as a long-press on its name does (a hover's tooltip on the desktop). */
fun showSlug(ctx: android.content.Context, slug: String) = toast(slug, long = true, log = false, ctx = ctx)

/** A field's string, or null where it's null or missing (org.json says "null" for one). */
fun JSONObject.str(k: String): String? = if (isNull(k)) null else optString(k).ifBlank { null }

/** The model a host's claude runs when none's said: its "default"'s (what Baude selects for it). */
fun defaultModel(hostId: String): String? = Mesh.conn(hostId)?.info?.init?.optJSONArray("models").list()
    .firstOrNull { it.optString("value") == "default" }?.str("resolvedModel")

/** The one of choices that's model (by its value, or what it resolves to). */
fun chosen(choices: List<ModelChoice>, model: String?): ModelChoice? =
    choices.firstOrNull { it.value == model } ?: choices.firstOrNull { it.resolved != null && it.resolved == model }

/** The family a model (its value, its name) is of (schema/icons/models/families.json): its
 * program's (Antigravity's: whatever its models are called), else the first that matches a word of its name, else its
 * value's last part (not what serves it otherwise: ollama/…'s "llama"); null: none. */
fun modelFamily(value: String, name: String): ModelFamilies.Family? {
    // (antigravity: its models' values are antigravity/<id>)
    ModelFamilies.programs.entries.firstOrNull { value.startsWith("${it.key}/") }?.let { return it.value }
    for (said in listOf(name.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }, listOf(value.lowercase().substringAfterLast('/'))))
        ModelFamilies.all.firstOrNull { f -> said.any { f.match.containsMatchIn(it) } }?.let { return it }
    return null
}

/** A model's family's name, as Baude's model picker heads them ("Other": none). */
fun family(m: ModelChoice): String = modelFamily(m.value, m.name)?.name ?: Wording.Common.other

/** A copy of a model somewhere in the mesh, as Baude's provider picker lists it (provider_choices): its value as a
 * chat on this host runs it, the host it's on, its provider there, what it says of itself, and the provider it's run
 * by here (pid). */
data class Copy(val value: String, val host: String, val provider: String, val m: Msg.ProviderModel, val pid: String?)

/** The provider a value names: apple, mlx, ollama, openai/<endpoint>, agent/<member>/…;
 * null for Claude's. */
fun providerOf(v: String): String? = when {
    v == "apple" -> "apple"
    v.startsWith("mlx-") -> "mlx"
    v.startsWith("ollama/") -> "ollama"
    v.startsWith("openai/") -> "openai/" + v.removePrefix("openai/").substringBefore("/")
    v.startsWith("agent/") -> v.split("/").let { p -> "agent/${p.getOrNull(1)}/" + if (p.lastOrNull() == "apple") "apple" else "mlx" }
    else -> null
}

private fun hasRuntime(pid: String?) = pid != null && pid != "apple" && !(pid.startsWith("agent/") && pid.endsWith("/apple"))

/** What it's served as, any case, or null. */
private fun kindOf(c: Copy): String? {
    if (!hasRuntime(c.pid?.ifBlank { null } ?: providerOf(c.value))) return null
    return c.m.id?.ifBlank { null }?.lowercase()
}

/** Whether two copies are the same model: what they're served as (else their names), their version
 * and digest where both say one, their window where both do and neither has a digest. */
fun sameModel(a: Copy, b: Copy): Boolean {
    val ka = kindOf(a)
    val kb = kindOf(b)
    if (ka != null && kb != null) { if (ka != kb) return false }
    else if ((a.m.displayName?.ifBlank { null } ?: a.value).lowercase() !=
        (b.m.displayName?.ifBlank { null } ?: b.value).lowercase()) return false
    fun differ(x: Any?, y: Any?) = x != null && y != null && x.toString() != y.toString()
    return !(differ(a.m.version, b.m.version) || differ(a.m.digest, b.m.digest) ||
        differ(a.m.window, b.m.window) && !(a.m.digest != null || b.m.digest != null))
}

private fun slug(p: String): String {
    var s = p.lowercase().replace(Regex("[^a-z0-9_-]"), "-")
    if (s.length > 17) s = s.take(10) + "-" + java.security.MessageDigest.getInstance("SHA-1").digest(p.toByteArray())
        .joinToString("") { "%02x".format(it) }.take(6)
    return s
}

/** Every copy of a model a chat on hostId can run: its host's own providers', then each
 * other member's of its mesh, as that host runs them (an endpoint's through the mesh's proxy,
 * openai/mesh-<id>-<provider>/…, else run there as an agent, agent/<member>/…). */
fun copies(hostId: String): List<Copy> {
    val info = Mesh.conn(hostId)?.info ?: return emptyList()
    val out = ArrayList<Copy>()
    val here = Mesh.label(hostId)
    for (p in info.providers.orEmpty()) for (m in p.models.orEmpty()) {
        val v = m.value?.ifBlank { null } ?: continue
        out.add(Copy(v, here, p.name?.ifBlank { null } ?: p.id.orEmpty(), m, providerOf(v)))
    }
    val me = info.id?.ifBlank { null }
    for (member in info.mesh?.members.orEmpty()) {
        val id = member.id?.ifBlank { null } ?: continue
        if (id == me) continue
        val name = member.name?.ifBlank { null } ?: id.take(8)
        for (p in member.providers.orEmpty()) for (m in p.models.orEmpty()) {
            val inner = m.id?.ifBlank { null } ?: m.value?.ifBlank { null } ?: continue
            val (pid, v) = if (p.http == true) {
                val ep = "openai/mesh-${id.lowercase().replace(Regex("[^a-z0-9]"), "").take(8)}-${slug(p.id.orEmpty())}"
                ep to "$ep/$inner"
            } else "agent/$id/${p.id.orEmpty()}" to "agent/$id/${m.value.orEmpty()}"
            out.add(Copy(v, name, p.name?.ifBlank { null } ?: p.id.orEmpty(), m, pid))
        }
    }
    return out
}

/** Every model a chat on h can run, as Baude's model picker lists them (sync_providers; Meta's Intelligence too:
 * meta.listed_models): h's own (Claude's first), then each other model in the mesh, one of each kind (the same model
 * on two hosts, or served two ways, is one entry: shown's copy where it's of that kind, else the first that has it),
 * a provider's told apart where two of a name aren't the same. */
fun meshModels(h: String?, shown: String? = null): List<ModelChoice> {
    h ?: return emptyList()
    val out = ArrayList(models(h))
    val all = copies(h)
    val listed = all.filter { c -> out.any { it.value == c.value } }.toMutableList()
    val own = all.firstOrNull { it.value == shown }
    if (own != null && out.none { it.value == own.value }) { // (shown's copy stands for its kind's host copy)
        val at = listed.indexOfFirst { sameModel(it, own) }
        if (at >= 0) {
            val i = out.indexOfFirst { it.value == listed[at].value }
            out[i] = out[i].copy(value = own.value, name = nameOf(own))
            listed[at] = own
        }
    }
    for (c in all) {
        if (out.any { it.value == c.value } || listed.any { sameModel(it, c) }) continue
        val lead = own?.takeIf { sameModel(it, c) } ?: c
        listed.add(lead)
        out.add(ModelChoice(lead.value, nameOf(lead), if (lead.m.thinking == true) listOf("off", "low", "medium", "high") else emptyList(),
            lead.m.id?.ifBlank { null }))
    }
    return out.map { m -> listed.firstOrNull { it.value == m.value }?.let { m.copy(name = toldApart(it, listed)) } ?: m }
}

private fun nameOf(c: Copy) = c.m.displayName?.ifBlank { null } ?: c.value

/** A copy's name, with what tells it from another of listed with its name after it: its
 * window or version where they differ, else its digest; just its name where none other has its name. */
fun toldApart(m: Copy, listed: List<Copy>): String {
    val name = nameOf(m)
    val same = listed.filter { nameOf(it).equals(name, true) && it.value != m.value }
    if (same.isEmpty()) return name
    val window = same.any { it.m.window?.toLong() != m.m.window?.toLong() }
    val version = same.any { it.m.version != m.m.version }
    val tags = listOfNotNull(m.m.window?.toLong()?.takeIf { window }?.let { "${it / 1024}k" },
        m.m.version?.ifBlank { null }?.takeIf { version }?.let { "v$it" },
        m.m.digest?.ifBlank { null }?.takeIf { !window && !version }?.removePrefix("sha256:")?.take(7))
    return if (tags.isEmpty()) name else "$name (${tags.joinToString(", ")})"
}

/** The copies of the model a chat runs (none: it's Claude's, or nothing else has it). */
fun copiesOf(hostId: String, model: String?): List<Copy> {
    model ?: return emptyList()
    if (providerOf(model) == null) return emptyList()
    val all = copies(hostId)
    val now = all.firstOrNull { it.value == model } ?: return emptyList()
    return all.filter { sameModel(it, now) }
}

private const val GONE_ACCOUNT = "\u0000gone" // (the provider picker's value for an account since removed the chat's on)

/** Each host's subscription accounts as it last listed them (accounts list), listed
 * again once they're ACCOUNTS_MS old: what a chat's provider picker lists for a Claude, Codex or Antigravity model. */
object HostSubscriptions {
    const val ACCOUNTS_MS = 30_000L
    const val PENDING_MS = 1_000L
    val listed = mutableStateMapOf<String, List<Msg.Account>>()
    val disabled = mutableStateMapOf<String, Set<String>>()
    val antigravityCli = mutableStateMapOf<String, Boolean>()
    val antigravityCliPending = mutableStateMapOf<String, Boolean>()
    private val asked = HashMap<String, Long>()

    fun ask(hostId: String, force: Boolean = false) {
        val now = System.currentTimeMillis()
        val ttl = if (antigravityCliPending[hostId] == true) PENDING_MS else ACCOUNTS_MS
        if (!force && now - (asked[hostId] ?: 0L) < ttl) return
        asked[hostId] = now
        Mesh.ask(hostId, Msg.Accounts(what = "list").json()) { r ->
            if (r.optString("op") == Op.ACCOUNTS) took(hostId, Msg.AccountsReply.from(r))
        }
    }

    fun took(hostId: String, reply: Msg.AccountsReply) {
        reply.accounts?.let { listed[hostId] = it }
        reply.disabled?.let { disabled[hostId] = it.toSet() }
        if (reply.antigravityCli != null) antigravityCli[hostId] = reply.antigravityCli
        antigravityCliPending[hostId] = reply.antigravityCliPending == true
    }
}

/** The programs a host keeps subscription accounts for: a chat on one picks its account. */
val SUBSCRIBED = listOf("claude", "codex", "antigravity")

/** Model changes waiting for a turn's end (Baude's move_after_turn): (host, session) -> the value to move to, and
 * how that chat moves (its own). Made once its turn ends, or, its host back after a drop, at once if it's not at one. */
object Moves {
    private val waiting = HashMap<String, Pair<String, (String) -> Unit>>()
    private var listening = false

    fun cancel(hostId: String, sid: String) = waiting.remove("$hostId/$sid")

    fun later(hostId: String, sid: String, value: String, apply: (String) -> Unit) {
        waiting["$hostId/$sid"] = value to apply
        if (listening) return
        listening = true
        Mesh.listeners.add { at, msg ->
            when (msg.optString("op")) {
                Op.TURN_ENDED -> waiting.remove("$at/${Msg.TurnEnded.from(msg).session.orEmpty()}")?.let { (v, go) -> go(v) }
                "connected" -> for (k in waiting.keys.filter { it.startsWith("$at/") }) { // (its turn may have ended
                    val s = Mesh.session(at, k.substringAfter("/"))                    // while it was away)
                    if (s == null || s.state.orEmpty() !in setOf("working", "waiting")) waiting.remove(k)?.let { (v, go) -> go(v) }
                }
            }
        }
    }
}

private val nextControl = AtomicInteger(1)

/** One outstanding pick per chat. Its ordinary agent stream receives late answers
 * even after the 30 second wait, without leaving a listener on the whole mesh. */
internal class ModePick(private val mode: String, private val previous: String, private val prog: String) {
    val id = "android_${nextControl.getAndIncrement()}"

    fun slow(chrome: Chrome) {
        if (chrome.modePick === this) chrome.waitingMode.value = mode
    }

    fun answer(chrome: Chrome, reply: JSONObject, session: Msg.Session?): String? {
        if (reply.optString("request_id") != id) return null
        val error = if (reply.optString("subtype") == "error") reply.optString("error")
            .ifBlank { Wording.ChatHeader.agentDeclined } else null
        return finish(chrome, session, error, reply.optString("next_permission_mode"))
    }

    fun finish(chrome: Chrome, session: Msg.Session?, error: String?, saved: String? = null): String? {
        if (chrome.modePick !== this) return null
        chrome.modePick = null
        chrome.waitingMode.value = null
        val active = session?.mode ?: previous
        fun label(value: String) = programModes(prog).firstOrNull { it.first == value }?.second ?: value
        // A safer choice can be saved before the live agent refuses it.
        // Only an explicit launch-only reply replaces that refusal.
        if (saved == mode || error != null && active == mode) return null
        if (error == null) return Wording.ChatHeader.modeNote(mode = label(mode))
        val why = error.trim().trimEnd('.').replace("bypassPermissions", label("bypassPermissions"))
        chrome.modeRefusal.value = ModeRefusal(active,
            Wording.ChatHeader.modeRefusedStill(mode = label(mode), why = why, was = label(active)))
        return null
    }

    fun send(chrome: Chrome, hostId: String, sid: String, said: (String) -> Unit) {
        chrome.modePick = this
        chrome.modeRefusal.value = null
        chrome.waitingMode.value = null
        Mesh.later(30_000) { slow(chrome) }
        val request = JSONObject().put("subtype", "set_permission_mode").put("mode", mode)
            .put("save_for_next_launch", true)
        sendControl(hostId, sid, id, request) { r ->
            if (r.optString("op") == Op.ERROR)
                finish(chrome, Mesh.session(hostId, sid), Msg.Error.from(r).said ?: Wording.ChatHeader.agentDeclined)?.let(said)
        }
    }
}

private fun sendControl(hostId: String, sid: String, rid: String, request: JSONObject, answered: (JSONObject) -> Unit) {
    val msg = JSONObject().put("type", "control_request").put("request_id", rid).put("request", request)
    Mesh.ask(hostId, Msg.Input(session = sid, msg = msg).json(), answered)
}

/** A control request to a session's claude, sent as its input (as Baude's RemoteProc sends one): its answer (an
 * error's text, or null) once claude's said. */
fun control(hostId: String, sid: String, request: JSONObject, then: (String?) -> Unit) =
    controlAnswer(hostId, sid, request) { _, why -> then(why) }

/** The same, with claude's whole answer (its response's body) too, when it gave one. */
fun controlAnswer(hostId: String, sid: String, request: JSONObject, then: (JSONObject?, String?) -> Unit) {
    val rid = "android_${nextControl.getAndIncrement()}"
    var heard: ((String, JSONObject) -> Unit)? = null
    var done = false
    heard = { at, msg ->
        val said = if (msg.optString("op") == Op.CLAUDE) Msg.Claude.from(msg) else null
        val r = said?.msg?.optJSONObject("response")
        if (at == hostId && said != null && said.session.orEmpty() == sid &&
            said.msg?.optString("type") == "control_response" && r?.optString("request_id") == rid) {
            Mesh.listeners.remove(heard!!)
            done = true
            then(r.optJSONObject("response"), if (r.optString("subtype") == "error") r.optString("error")
                .ifBlank { Wording.ChatHeader.agentDeclined } else null)
        }
    }
    Mesh.listeners.add(heard)
    Mesh.later(30_000) { // (no answer: not waited for any longer)
        if (done || !Mesh.listeners.remove(heard)) return@later
        then(null, Wording.HostStatus.noAnswer)
    }
    sendControl(hostId, sid, rid, request) { r ->
        if (r.optString("op") == Op.ERROR && Mesh.listeners.remove(heard)) {
            done = true
            then(null, Msg.Error.from(r).said.orEmpty())
        }
    }
}

/** Where a page's pickers go: a row under the bar, the phone held upright (it's too narrow for them beside the
 * title), else in the bar, as Baude's header bar has them. */
@Composable
fun ControlsRow(inBar: Boolean, content: @Composable () -> Unit) {
    val c = LocalBaude.current
    Row(if (inBar) Modifier.horizontalScroll(rememberScrollState()) else Modifier.fillMaxWidth().background(c.frame)
        .horizontalScroll(rememberScrollState()).padding(start = 6.dp, end = 6.dp, bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically) { content() }
}

/** Baude's header bar's controls for a chat (ControlsRow): where its model runs (another's only), its model, its
 * effort, its permission mode. A model another program runs starts a new chat with it, as Baude does (another kind of
 * model can't carry the conversation on). */
@Composable
fun ChatControls(hostId: String, sid: String, said: (String) -> Unit, open: (String, String) -> Unit,
                 modelSet: (String) -> Unit = {}, inBar: Boolean = false, chrome: Chrome = remember { Chrome() }) {
    Mesh.tick.value
    val s = Mesh.session(hostId, sid) ?: return
    val asked = remember(hostId, sid) { mutableStateMapOf<String, String>() } // (what's been picked, till it's listed)
    fun listed(k: String) = when (k) { // (what its host lists of it)
        "model" -> s.model
        "effort" -> s.effort
        "mode" -> s.mode
        "account" -> s.account?.id.orEmpty()
        else -> null
    }?.ifBlank { if (k == "account") "" else null }
    val model = asked["model"] ?: listed("model")
    val choices = meshModels(hostId, model)
    val now = chosen(choices, model ?: defaultModel(hostId))
    val prog = program(now?.value ?: model)
    val listedAccount = listed("account").orEmpty()
    val liveOff = s.accountDisabled
    val agPending = prog == "antigravity" && HostSubscriptions.antigravityCliPending[hostId] == true
    androidx.compose.runtime.LaunchedEffect(hostId, prog, agPending) { // (listed again as they age, as Baude's host_accounts does)
        while (prog in SUBSCRIBED) {
            HostSubscriptions.ask(hostId)
            kotlinx.coroutines.delay(if (agPending) HostSubscriptions.PENDING_MS + 100 else HostSubscriptions.ACCOUNTS_MS + 500)
        }
    }
    var seenOff by remember(hostId, sid, prog, listedAccount) { mutableStateOf<Boolean?>(null) }
    androidx.compose.runtime.LaunchedEffect(hostId, sid, prog, listedAccount, liveOff) {
        if (prog in SUBSCRIBED && liveOff != null) {
            val stale = s.accountGone != true && program(s.model) == prog && HostSubscriptions.disabled[hostId]?.let {
                ((if (listedAccount.isEmpty()) HostAccounts.cliKey(prog) else listedAccount) in it) != liveOff
            } == true
            if (seenOff != null && seenOff != liveOff || seenOff == null && stale) HostSubscriptions.ask(hostId, force = true)
            seenOff = liveOff
        }
    }
    ControlsRow(inBar) {
        val copies = copiesOf(hostId, model)
        val mine = HostSubscriptions.listed[hostId].orEmpty().filter { it.provider == prog }
        val cli = prog != "antigravity" || HostSubscriptions.antigravityCli[hostId] == true
        val gone = asked["account"] == null && s.accountGone == true // (on an account since removed: said so)
        val subs = (if (cli) listOf(Wording.Subscriptions.cliDefault to "") else emptyList()) +
            mine.map { it.name.orEmpty() to it.id.orEmpty() } +
            if (gone) listOf(Wording.Subscriptions.removedAccount to GONE_ACCOUNT) else emptyList()
        if (copies.isEmpty() && prog in SUBSCRIBED && subs.size > 1 && s.takenUp != false) { // (its
            // host's subscriptions for its model's provider, the CLI's own sign-in first where available: each a
            // provider, by its name alone, as Baude's sync_accounts lists them; not for a Claude Desktop chat its host
            // only lists: nothing of it runs there)
            val on = if (gone) GONE_ACCOUNT else asked["account"] ?: listedAccount
            val off = HostSubscriptions.disabled[hostId].orEmpty()
            val muted = buildSet {
                if (cli && HostAccounts.cliKey(prog) in off) add("")
                for (a in mine) if (a.id.orEmpty() in off) add(a.id.orEmpty())
                if (s.accountGone != true && program(s.model) == prog && liveOff != null) {
                    if (liveOff) add(listedAccount) else remove(listedAccount)
                }
            }
            fun named(id: String) = subs.firstOrNull { it.second == id }?.first
                ?: if (cli) Wording.Subscriptions.cliDefault else Wording.Subscriptions.account
            Picker(middleCut(named(on)), Wording.Subscriptions.accountTip, subs, on, muted = muted) { v ->
                if (v == on || v == GONE_ACCOUNT) return@Picker
                asked["account"] = v
                Mesh.ask(hostId, Msg.Accounts(what = "use", session = sid, id = v).json()) { r ->
                    if (r.optString("op") == Op.ACCOUNTS) HostSubscriptions.took(hostId, Msg.AccountsReply.from(r))
                    val e = if (r.optString("op") == Op.ERROR) Msg.Error.from(r).said else Msg.AccountsReply.from(r).error
                    if (!e.isNullOrBlank()) { asked.remove("account"); said(e) }
                    else said(Wording.Subscriptions.accountNote(name = named(v)))
                }
            }
        }
        if (copies.isNotEmpty()) { // (where the chat's model runs: each copy of it in the mesh, by host and provider)
            val face = copies.firstOrNull { it.value == model }?.let { "${it.host} / ${it.provider}" }?.let(::middleCut)
                ?: Wording.MetaSettings.provider
            Picker(face, if (copies.size > 1) Wording.ChatHeader.providerTip else Wording.ChatHeader.providerTipOnly,
                copies.map { "${it.host} / ${it.provider}" to it.value }, model, enabled = copies.size > 1) { v ->
                Moves.cancel(hostId, sid)
                if (v == listed("model")) { asked.remove("model"); return@Picker } // (the one it's on: no move)
                if (s.state.orEmpty() in setOf("working", "waiting")) { // (at a turn: moved once it's over)
                    asked["model"] = v
                    Moves.later(hostId, sid, v) { value ->
                        Mesh.session(hostId, sid)?.let { pickModel(hostId, sid, it, value, meshModels(hostId, value), HashMap(), said, open, modelSet) }
                    }
                } else pickModel(hostId, sid, s, v, choices, asked, said, open, modelSet)
            }
        }
        ModelPicker((now?.name ?: modelName(model, choices) ?: Wording.Common.model).let { if (it.length > 30) it.take(29) + "…" else it },
            choices, now?.value ?: model) { v ->
            pickModel(hostId, sid, s, v, choices, asked, said, open, modelSet)
        }
        val efforts = now?.efforts.orEmpty()
        val effort = asked["effort"] ?: listed("effort")
        if (efforts.isEmpty()) { if (prog == "claude") Picker(Wording.MetaSettings.effort,
            Wording.MetaSettings.noEffort(model = now?.name ?: Wording.ChatHeader.thisModel), emptyList(), null,
            enabled = false) {}
        } else Picker(EFFORT_LABELS[effort?.takeIf { it in efforts } ?: now?.defaultEffort?.takeIf { it in efforts }]
            ?: Wording.MetaSettings.effort, Wording.ChatHeader.effortTip, efforts.map { (EFFORT_LABELS[it] ?: it) to it },
            effort) { v ->
            asked["effort"] = v
            said(Wording.ChatHeader.effortNote(label = EFFORT_LABELS[v] ?: v))
            control(hostId, sid, JSONObject().put("subtype", "apply_flag_settings")
                .put("settings", JSONObject().put("effortLevel", v))) { e ->
                if (e != null) { asked.remove("effort"); said("Couldn't change the effort: $e") }
            }
        }
        if (prog in SUBSCRIBED || lists(hostId, "set_permission_mode")) { // (a host that keeps
            // claude's modes whatever the program: a phone's agents)
            val modes = programModes(prog)
            val mode = programMode(prog, listed("mode") ?: "default")
            Picker(modes.firstOrNull { it.first == mode }?.second ?: mode, Wording.ChatHeader.modeTip, modes.map { it.second to it.first },
                mode) { v ->
                ModePick(v, mode, prog).send(chrome, hostId, sid, said)
            }
        }
        if (takes(hostId, "signal_names")) SignalButton(hostId, sid)
    }
    // (what's listed now is what was picked: no longer held here)
    androidx.compose.runtime.SideEffect { for (k in asked.keys.toList()) if (listed(k) == asked[k]) asked.remove(k) }
}

internal fun pickModel(hostId: String, sid: String, s: Msg.Session, v: String, choices: List<ModelChoice>,
                      asked: MutableMap<String, String>, said: (String) -> Unit, open: (String, String) -> Unit,
                      modelSet: (String) -> Unit) {
    val was = s.model?.ifBlank { null } ?: defaultModel(hostId)
    if (program(v) != program(chosen(choices, was)?.value ?: was) && s.bot != null && takes(hostId, "rotate")) {
        // (a Bot: its conversation rotated, and it goes on afresh on the one picked; once its turn's over, as Baude's)
        val effort = asked["effort"] ?: s.effort?.ifBlank { null }
        fun rotate(value: String) = Mesh.ask(hostId, Msg.Rotate(session = sid, model = value, effort = effort).json()) { r ->
            if (r.optString("op") == "rotated") {
                said(Wording.ChatHeader.modelNoteNew(name = chosen(choices, value)?.name ?: value))
                modelSet(value)
            } else {
                asked.remove("model")
                said(Wording.Trash.hostRefused(host = Mesh.label(hostId), op = "rotate", why = Msg.Error.from(r).said.orEmpty()))
            }
        }
        Moves.cancel(hostId, sid)
        if (s.state.orEmpty() in setOf("working", "waiting")) {
            asked["model"] = v
            Moves.later(hostId, sid, v) { value -> rotate(value) }
        } else rotate(v)
        return
    }
    if (program(v) != program(chosen(choices, was)?.value ?: was)) { // (another program: a new chat with it, under
        // the same Bot if it's a Bot's new chat, at its effort if the one picked takes it)
        val effort = (asked["effort"] ?: s.effort?.ifBlank { null })?.takeIf { it in chosen(choices, v)?.efforts.orEmpty() }
        val msg = Msg.Start(prompt = "", cwd = s.cwd.orEmpty().ifBlank { "~" }, model = v, effort = effort,
            mode = if (program(v) == "codex") "default" else "auto", draft = true, group = s.group,
            spawnedBy = s.spawnedBy?.ifBlank { null }).json()
        asked["model"] = v
        Mesh.ask(hostId, msg) { r ->
            if (asked["model"] != v) return@ask // (another picked since: that one's)
            asked.remove("model")
            val id = Msg.Started.from(r).session?.id
            if (r.optString("op") == Op.STARTED && id != null) openInstead(hostId, sid, id, open)
            else said(Wording.NewSession.hostRefused(host = Mesh.label(hostId), why = Msg.Error.from(r).said.orEmpty()))
        }
        return
    }
    asked["model"] = v
    said(Wording.ChatHeader.modelNote(name = chosen(choices, v)?.name ?: v))
    control(hostId, sid, JSONObject().put("subtype", "set_model").put("model", v)) { e ->
        if (e != null) { asked.remove("model"); said("Couldn't change the model: $e") } else modelSet(v)
    }
}

/** A chat opened in the place of another on its host, with what's written and attached there; one shared to from
 * another app still goes back to it. */
internal fun openInstead(hostId: String, from: String, to: String, open: (String, String) -> Unit) {
    val returns = Shares.returns
    Mesh.carryBox(hostId, from, to)
    open(hostId, to)
    Shares.returns = returns
}

/** A label cut in the middle with … past 24 characters (the provider picker's). */
fun middleCut(s: String) = if (s.length > 24) s.take(11) + "…" + s.takeLast(12) else s

/** A dropdown as the header bar's (a flat button, its choice and ▾): its choices (label, value), the one picked
 * checked, those dimmed greyed and not to be picked, those muted greyed and still there to pick. */
@Composable
fun Picker(face: String, tip: String, choices: List<Pair<String, String>>, picked: String?, enabled: Boolean = true,
           dimmed: Set<String> = emptySet(), muted: Set<String> = emptySet(), pick: (String) -> Unit) {
    val c = LocalBaude.current
    var open by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.clip(RoundedCornerShape(6.dp)).clickable(enabled = enabled) { open = true }
            .padding(start = 8.dp, end = 4.dp, top = 6.dp, bottom = 6.dp).alpha(if (enabled) 1f else 0.5f),
            verticalAlignment = Alignment.CenterVertically) {
            Text(face, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 180.dp))
            Icon(Adwaita.PanDown, tip, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        }
        Popover(open, { open = false }, ticks = Ticks.END) {
            for ((label, value) in choices) MenuChoice(label, value == picked, enabled = value !in dimmed,
                textColor = if (value in muted) c.dim else null) { open = false; pick(value) }
        }
    }
}

/** A page's pane for a picker's list (ChatShell's: MenuPaneLayer), drawn over the page under the picker's button and
 * down to the page's bottom bar at most; the list it shows, the button it's under (in the window, px), how it's closed,
 * and the bottom bar's top (px; none while there's no bar). */
class MenuPane {
    var content by mutableStateOf<(@Composable (Modifier) -> Unit)?>(null)
    var anchor by mutableStateOf(androidx.compose.ui.geometry.Rect.Zero)
    var floor by mutableStateOf<Float?>(null)
    var close: () -> Unit = {}
    var owner: Any? = null
}

val LocalMenuPane = androidx.compose.runtime.compositionLocalOf<MenuPane?> { null }

/** A pane's list over the page (in a Box filling it): from under its button, kept on the screen, down to the bottom
 * bar (or the keyboard's top); a tap elsewhere or Back closes it. */
@Composable
fun MenuPaneLayer(pane: MenuPane) {
    val content = pane.content ?: return
    val density = androidx.compose.ui.platform.LocalDensity.current
    var box by remember { mutableStateOf(androidx.compose.ui.geometry.Rect.Zero) }
    // (over or under its button: decided as it opens, never flipped as the list grows while it's read in)
    var placed by remember(pane.owner) { mutableStateOf<Boolean?>(null) }
    androidx.activity.compose.BackHandler { pane.close() }
    Box(Modifier.fillMaxSize().imePadding().onGloballyPositioned { box = it.boundsInWindow() }
        .pointerInput(Unit) { detectTapGestures { pane.close() } }) {
        val margin = with(density) { 8.dp.toPx() }
        val width = with(density) { MODEL_LIST_WIDTH.toPx() }
        val top = pane.anchor.bottom - box.top
        val bottom = minOf(pane.floor ?: box.bottom, box.bottom) - margin - box.top
        val above = pane.anchor.top - box.top - margin // (the room over the button, where there's little under it)
        val up = placed ?: (bottom - top < with(density) { 200.dp.toPx() } && above > bottom - top).also { if (box != androidx.compose.ui.geometry.Rect.Zero) placed = it }
        val room = if (up) above else bottom - top
        val x = (pane.anchor.left - box.left).coerceAtMost(box.width - width - margin).coerceAtLeast(0f)
        content(Modifier.layout { m, cs ->
                val p = m.measure(cs)
                layout(p.width, p.height) { p.place(x.toInt(), if (up) (above - p.height).toInt() else top.toInt()) }
            }
            .heightIn(max = with(density) { room.coerceAtLeast(0f).toDp() }.coerceAtMost(MODEL_LIST_MOST))
            .pointerInput(Unit) { detectTapGestures { } }) // (a tap on the list's own: not one elsewhere)
    }
}

/** A model's logo (its family's, as the desktop draws it beside it), or null. */
fun modelLogo(value: String, name: String): ImageVector? = modelFamily(value, name)?.logo

private val MODEL_LIST_WIDTH = 280.dp
/** Its list at most this tall (GPUI's model palette's 420), then scrolled: a long list never fills the screen. */
private val MODEL_LIST_MOST = 420.dp

/** The model picker: its face the model's logo and name; a search over the models, each with its
 * family's logo, under their families' heads. On a page with a pane (a chat's, Meta's) its list opens there, under the
 * button and down to the bottom bar at most, scrolling; elsewhere (a dialog, Settings) in a menu under it. */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun ModelPicker(face: String, choices: List<ModelChoice>, picked: String?, pick: (String) -> Unit) {
    val c = LocalBaude.current
    var open by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var anchor by remember { mutableStateOf(androidx.compose.ui.geometry.Rect.Zero) }
    val now = choices.firstOrNull { it.value == picked }
    val logo = picked?.let { modelLogo(it, now?.name ?: face) }
    Box(Modifier.onGloballyPositioned { anchor = it.boundsInWindow() }) {
        val ctx = androidx.compose.ui.platform.LocalContext.current
        Row(Modifier.clip(RoundedCornerShape(6.dp)).combinedClickable(enabled = choices.isNotEmpty(),
            onLongClick = picked?.let { v -> { showSlug(ctx, now?.resolved ?: v) } }) { open = true; query = "" }
            .padding(start = 8.dp, end = 4.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            if (logo != null) Icon(logo, null, tint = c.fg, modifier = Modifier.padding(end = 6.dp).size(16.dp.icon))
            Text(face, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 180.dp))
            Icon(Adwaita.PanDown, Wording.Common.model, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        }
        ModelMenu(open, anchor, query, { query = it }, choices, picked, close = { open = false }) { v -> open = false; pick(v) }
    }
}

/** The model picker's list, open (ModelPicker's, and Circumvent's): in the page's pane where it has one (a chat's,
 * Meta's), under its button (anchor: in the window, px) and down to the bottom bar at most, scrolling; elsewhere (a
 * dialog, Settings) in a menu under it. */
@Composable
fun ModelMenu(open: Boolean, anchor: androidx.compose.ui.geometry.Rect, query: String, setQuery: (String) -> Unit,
              choices: List<ModelChoice>, picked: String?, close: () -> Unit, pick: (String) -> Unit) {
    val pane = LocalMenuPane.current
    // (the tallest it's been, kept across openings: as the models are read in, or read again, it fills in place,
    // never growing under the finger or shrinking back)
    var tallest by remember { mutableStateOf(0) }
    val density = androidx.compose.ui.platform.LocalDensity.current
    val list = @Composable { m: Modifier ->
        ModelList(query, setQuery, choices, picked,
            m.heightIn(min = with(density) { tallest.toDp() }).onSizeChanged { if (query.isEmpty() && it.height > tallest) tallest = it.height }, pick)
    }
    if (open && pane != null) {
        val me = remember { Any() }
        androidx.compose.runtime.SideEffect {
            pane.owner = me
            pane.anchor = anchor
            pane.content = list
            pane.close = close
        }
        androidx.compose.runtime.DisposableEffect(pane) {
            onDispose { if (pane.owner === me) { pane.owner = null; pane.content = null } }
        }
    } else if (open) PopupAt(DpOffset.Zero, close) { most -> list(Modifier.heightIn(max = most.height.coerceAtMost(MODEL_LIST_MOST))) }
}

/** The model picker's list: the search field, then the models it finds (every word typed in a model's name, its
 * value or its family's name) under their families' heads; "No models match" where it finds none. */
@Composable
private fun ModelList(query: String, setQuery: (String) -> Unit, choices: List<ModelChoice>, picked: String?,
                      modifier: Modifier, pick: (String) -> Unit) {
    val c = LocalBaude.current
    Column(modifier.width(MODEL_LIST_WIDTH).shadow(8.dp, RoundedCornerShape(Popups.radius)).clip(RoundedCornerShape(Popups.radius))
        .background(c.dialog).padding(vertical = Popups.pad)) {
        // (its icon over the rows' logos: the field's own 8 in from its box)
        SearchField(query, setQuery, Wording.ModelPicker.search, Modifier.fillMaxWidth().padding(horizontal = Popups.inset - 8.dp)
            .height(Popups.row))
        val words = query.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        val shown = choices.filter { m -> "${m.value} ${m.name} ${family(m)}".lowercase().let { said -> words.all { it in said } } }
        Column(Modifier.weight(1f, fill = false).padding(top = 4.dp).verticalScroll(rememberScrollState())) {
            if (shown.isEmpty()) Text(Wording.ModelPicker.none, style = Type.body, color = c.dim,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp))
            for ((fam, ms) in shown.groupBy(::family)) {
                MenuHeading(fam)
                for (m in ms) ModelRow(m, m.value == picked) { pick(m.value) }
            }
        }
    }
}

/** A model's row: its family's logo (the room of one where it has none), its name on one
 * line, the tick on the one picked. */
@Composable
private fun ModelRow(m: ModelChoice, on: Boolean, onClick: () -> Unit) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    ModelOption(m.name, modelLogo(m.value, m.name), on, { showSlug(ctx, m.resolved ?: m.value) }, onClick)
}

@Composable
internal fun ModelOption(name: String, logo: ImageVector?, on: Boolean, hold: (() -> Unit)? = null, onClick: () -> Unit) {
    val c = LocalBaude.current
    MenuLine(onLongClick = hold, label = name, onClick = onClick) {
        if (logo != null) Icon(logo, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        else androidx.compose.foundation.layout.Spacer(Modifier.size(16.dp.icon))
        Text(name, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        Icon(Adwaita.ObjectSelect, null, tint = c.accent, modifier = Modifier.size(16.dp.icon).alpha(if (on) 1f else 0f))
    }
}

/** A short line of what a session runs with, for the New session dialog's pickers' defaults. */
@Composable
fun StartPickers(hostId: String?, model: String?, effort: String?, mode: String, set: (String?, String?, String) -> Unit) {
    val choices = meshModels(hostId, model)
    val now = chosen(choices, model ?: hostId?.let { defaultModel(it) })
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(Modifier.heightIn(min = 34.dp), verticalAlignment = Alignment.CenterVertically) {
            ModelPicker(now?.name ?: "Its default model", choices, now?.value) { v ->
                val m = chosen(choices, v)
                set(v, effort?.takeIf { m != null && it in m.efforts }, if (program(v) == "codex") "default" else programMode(program(v), mode))
            }
            val efforts = now?.efforts.orEmpty()
            if (efforts.isNotEmpty()) Picker(EFFORT_LABELS[effort] ?: Wording.MetaSettings.effort, Wording.ChatHeader.effortTip,
                efforts.map { (EFFORT_LABELS[it] ?: it) to it }, effort) { set(model, it, mode) }
        }
        val prog = program(now?.value ?: model)
        val modes = programModes(prog)
        val shown = programMode(prog, mode)
        Picker(modes.firstOrNull { it.first == shown }?.second ?: shown, Wording.ChatHeader.modeTip, modes.map { it.second to it.first },
            shown) { set(model, effort, it) }
    }
}
