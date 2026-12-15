package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.layout.IntrinsicMeasurable
import androidx.compose.ui.layout.IntrinsicMeasureScope
import androidx.compose.ui.layout.LayoutModifier
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

/** The accounts a host keeps, as its accounts answer last said them (hostaccounts):
 * Compose state. */
class HostAccounts(val hostId: String) {
    val accounts = mutableStateOf<List<Msg.Account>>(emptyList())
    val defaults = mutableStateOf<Map<String, String>>(emptyMap()) // (the account a new chat takes, by provider: accounts.selected)
    val error = mutableStateOf<String?>(null)
    val loaded = mutableStateOf(false)
    val usage = mutableStateMapOf<String, Usage>() // (each subscription's, by usage key: an account's id, "" Claude's CLI's own sign-in, CODEX_CLI Codex's, ANTIGRAVITY_CLI Antigravity's)
    val last = mutableStateOf<Map<String, List<Limit>>>(emptyMap()) // (what the host last read of each, shown greyed till usage has it)
    val tracked = mutableStateOf<Map<String, Tracked>>(emptyMap()) // (each Antigravity subscription's tracked usage, as the host's list says it)
    val codexUsage = mutableStateOf(false) // (whether the host reads Codex usage: an older host's reads of Codex's CLI default are Claude's)
    val claudeCli = mutableStateOf(true) // (whether the host has claude: without it, a Claude account is a token)
    val antigravityCli = mutableStateOf(false) // (whether the host's Antigravity CLI default is signed in)
    val antigravityCliPending = mutableStateOf(false) // (whether the host is still probing Antigravity's CLI default)
    val missing = mutableStateOf<Map<String, Msg.Dep>>(emptyMap()) // (a provider's program the host lacks, by provider)
    val disabled = mutableStateOf<Set<String>>(emptySet()) // (subscriptions disabled on the host, by usage key)
    val auto = mutableStateOf<Set<String>>(emptySet()) // (those disabled as they're exhausted, by usage key)
    val resumes = mutableStateOf<Set<String>>(emptySet()) // (those resuming their chats a usage limit stopped, by usage key)
    private val reading = HashSet<String>()

    /** A subscription's usage as last read: its limits (name, percent), or what to say instead; asOf, where they're as
     * its chats' turns last said them (a setup token's): when (seconds since 1970). */
    class Usage(val limits: List<Limit>?, val said: String?, val asOf: Long? = null, val tracked: Tracked? = null)

    /** An Antigravity subscription's tracked usage (accounts.antigravity_usage): the context its most recently active
     * chat last reported (used, of its window's size), and the cost its chats reported in USD, where said. */
    class Tracked(val used: Long?, val size: Long?, val cost: Double?) {
        companion object {
            fun from(o: JSONObject): Tracked {
                fun whole(k: String) = (o.opt(k) as? Number)?.takeIf { it is Int || it is Long }?.toLong()
                return Tracked(whole("context_used"), whole("context_size"), (o.opt("cost_usd") as? Number)?.toDouble())
            }
        }
    }

    /** One limit: its key (five_hour…), name, percent used, and when it resets (seconds since 1970), if said. */
    class Limit(val key: String, val name: String, val percent: Double, val resets: Double?)

    /** The subscriptions whose usage is read, by usage key: Claude's CLI's own sign-in (where the host has claude),
     * each Claude account, Codex's CLI's own sign-in (where the host has codex), each Codex account, Antigravity's
     * CLI's own sign-in (where the host has agy), each Antigravity account. */
    fun usageIds(): List<String> =
        (if (claudeCli.value) listOf("") else emptyList()) + accounts.value.filter { it.provider == "claude" }.map { it.id.orEmpty() } +
            (if (cliCard("codex")) listOf(CODEX_CLI) else emptyList()) +
            accounts.value.filter { it.provider == "codex" && codexUsage.value }.map { it.id.orEmpty() } +
            (if (cliCard("antigravity")) listOf(ANTIGRAVITY_CLI) else emptyList()) +
            accounts.value.filter { it.provider == "antigravity" }.map { it.id.orEmpty() }

    /** Whether a provider's CLI's own sign-in has a card: the host has its program (Codex's: and reads its usage;
     * Antigravity's: and its CLI default is signed in). */
    fun cliCard(provider: String) = when (provider) {
        "claude" -> claudeCli.value
        "antigravity" -> provider !in missing.value && antigravityCli.value
        else -> provider !in missing.value && codexUsage.value
    }

    /** Whether a usage key is an Antigravity subscription's. */
    fun antigravity(key: String) = key == ANTIGRAVITY_CLI || accounts.value.any { it.provider == "antigravity" && it.id == key }

    /** (on the main thread) Each subscription's (id's) usage asked of the host, one ask at a time each. */
    fun readUsage(ids: List<String>) {
        for (id in ids) {
            if (!reading.add(id)) continue
            Mesh.ask(hostId, (if (id == CODEX_CLI) Msg.Accounts(what = "usage", provider = "codex", id = "")
                else if (id == ANTIGRAVITY_CLI) Msg.Accounts(what = "usage", provider = "antigravity", id = "")
                else Msg.Accounts(what = "usage", id = id)).json()) { r ->
                reading.remove(id)
                val error = took(r)
                val reply = Msg.AccountsReply.from(r)
                val limits = reply.usage?.takeIf { it.isNotEmpty() }?.let { limits(it) }
                val tracked = reply.tracked?.takeIf { it.length() > 0 }?.let { Tracked.from(it) }
                usage[id] = when {
                    error != null -> Usage(null, error)
                    r.has("tracked") -> if (limits != null || tracked?.cost != null)
                        Usage(limits, null, reply.asOf?.toLong(), tracked)
                        else Usage(null, Wording.Subscriptions.usageUnavailable)
                    limits != null -> Usage(limits, null, reply.asOf?.toLong())
                    reply.apiKey == true -> Usage(null, Wording.Subscriptions.noLimits)
                    reply.afterTurn == true -> Usage(null, Wording.Subscriptions.afterTurn)
                    else -> Usage(null, Wording.Subscriptions.usageUnavailable)
                }
            }
        }
    }

    /** An accounts request (what, and its fields): the page filled again from what it answers; then(error or null). */
    fun ask(msg: Msg.Accounts, then: (String?) -> Unit = { e -> if (e != null) toast(e) }) {
        Mesh.ask(hostId, msg.json()) { r -> then(took(r)) }
    }

    /** (on the main thread) An accounts answer, or an error: its accounts kept; its error, if it has one. */
    fun took(r: JSONObject): String? {
        if (r.optString("op") == Op.ERROR) return Msg.Error.from(r).said.orEmpty().also { if (!loaded.value) error.value = it }
        val g = Msg.AccountsReply.from(r)
        HostSubscriptions.took(hostId, g)
        g.accounts?.let { accounts.value = it }
        g.defaults?.let { d -> defaults.value = d.keys().asSequence().associateWith { d.optString(it) } }
        g.claudeCli?.let { claudeCli.value = it }
        antigravityCli.value = g.antigravityCli == true
        antigravityCliPending.value = g.antigravityCliPending == true
        codexUsage.value = g.codexUsage == true
        missing.value = g.missing.orEmpty()
        disabled.value = g.disabled.orEmpty().toSet()
        auto.value = g.autoDisable.orEmpty().toSet()
        resumes.value = g.autoResume.orEmpty().toSet()
        g.lastUsage?.let { l -> last.value = l.mapValues { limits(it.value.usage.orEmpty()) } }
        tracked.value = g.antigravityUsage?.let { t -> t.keys().asSequence().mapNotNull { k -> t.optJSONObject(k)?.let { k to Tracked.from(it) } }.toMap() }.orEmpty()
        loaded.value = true
        error.value = null
        return g.error?.ifBlank { null }
    }

    /** A subscription's (usage key's) switch turned on or off on the host (what: disable, auto_disable). */
    fun switch(what: String, provider: String, key: String, on: Boolean) =
        ask(if (key == CODEX_CLI || key == ANTIGRAVITY_CLI) Msg.Accounts(what = what, provider = provider, id = "", on = on)
            else Msg.Accounts(what = what, provider = provider, id = key, on = on))

    private fun limits(u: List<Msg.UsageLimit>) =
        u.map { Limit(it.key.orEmpty(), it.name.orEmpty(), it.percent?.toDouble() ?: 0.0, it.resets?.toDouble()) }

    companion object {
        const val USAGE_S = 30 // (how often a shown page reads its subscriptions' usage again)
        const val CODEX_CLI = "codex" // (Codex's CLI's own sign-in's usage key, as its host says it: accounts.CODEX_CLI)
        const val ANTIGRAVITY_CLI = "antigravity" // (Antigravity's CLI's own sign-in's: accounts.ANTIGRAVITY_CLI)
        val PROVIDERS = listOf("claude" to Wording.Report.claude, "codex" to Wording.Programs.codex,
            "antigravity" to Wording.Programs.antigravity)

        /** A provider's CLI's own sign-in's usage key. */
        fun cliKey(provider: String) = when (provider) { "claude" -> ""; "antigravity" -> ANTIGRAVITY_CLI; else -> CODEX_CLI }
    }
}

/** The hosts whose subscriptions can be shown: every computer host known (the phone keeps none). */
fun subscriptionHosts(): List<String> =
    (Mesh.hosts.map { it.id } + Mesh.sessions.keys + Mesh.members.keys.map { "mesh:$it" }).distinct().filter { it != "phone" }

/** Subscriptions' Hosts filter, Group By and Sort By, kept (subscriptionpage.Page's settings: subscription_hosts,
 * subscription_view, subscription_sort):
 * hosts null, the host picked beside New session; "all", every one; else those picked. */
object SubscriptionPrefs {
    private fun prefs(ctx: android.content.Context) = ctx.getSharedPreferences("subscriptions", android.content.Context.MODE_PRIVATE)
    fun hosts(ctx: android.content.Context): Set<String>? = prefs(ctx).getString("hosts", null)?.let { v ->
        if (v.isEmpty()) emptySet() else v.split("\n").toSet() }
    fun setHosts(ctx: android.content.Context, v: Set<String>?) = prefs(ctx).edit().apply {
        if (v == null) remove("hosts") else putString("hosts", v.joinToString("\n")) }.apply()
    /** How the rows are grouped (subscription_view): "host", "provider", or "none" (one list). */
    fun view(ctx: android.content.Context) = prefs(ctx).getString("view", "host").takeIf { it == "provider" || it == "none" } ?: "host"
    fun setView(ctx: android.content.Context, v: String) = prefs(ctx).edit().putString("view", v).apply()
    /** How the rows are sorted (subscription_sort): "usage" or "reset", "-" before it descending; else null: by name. */
    fun sort(ctx: android.content.Context) = prefs(ctx).getString("sort", null)?.takeIf { it.trimStart('-') in listOf("usage", "reset") }
    fun setSort(ctx: android.content.Context, v: String?) = prefs(ctx).edit().apply { if (v == null) remove("sort") else putString("sort", v) }.apply()
}

/** A host's subscriptions read, and its usage while the page's shown (as the page used to for its one host). */
@Composable
private fun HostLoad(h: HostAccounts) {
    LaunchedEffect(h.hostId) { Mesh.ask(h.hostId, Msg.Accounts(what = "list").json()) { r -> h.took(r)?.let { e -> h.error.value = e } } }
    val ids = h.usageIds()
    val agPending = h.antigravityCliPending.value
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(h.hostId, agPending, lifecycle) {
        if (!agPending) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (h.antigravityCliPending.value) {
                delay(1_000L)
                Mesh.ask(h.hostId, Msg.Accounts(what = "list").json()) { r -> h.took(r) }
            }
        }
    }
    LaunchedEffect(h.hostId, ids, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { // (the app in front: read at once, then every USAGE_S)
            while (true) {
                h.readUsage(ids)
                delay(HostAccounts.USAGE_S * 1000L)
            }
        }
    }
}

/** Settings → Subscriptions (subscriptionpage.Page), Settings' second page: Group By (Host / Provider) with the Hosts
 * filter (All hosts and a tick for each host; the host picked beside New session till others are picked: kept), Sort By
 * (Most Left / Resets Soonest; the one on tapped again, neither: by name), Add Subscription… (its kind and its host
 * picked next); then the shown hosts' subscriptions as a ledger (Ledger): a row each, its limits as context bars with
 * when they reset, read as the page is shown and every USAGE_S while it is; the exhausted last. A provider a host has
 * none of isn't drawn (#381). */
@Composable
fun SubscriptionsPage() {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    Mesh.tick.value
    val all = subscriptionHosts()
    var picks by remember { mutableStateOf(SubscriptionPrefs.hosts(ctx)) }
    var view by remember { mutableStateOf(SubscriptionPrefs.view(ctx)) }
    val default = picked()?.takeIf { it != "phone" } ?: all.firstOrNull()
    val shown = picks.let { p -> when { p == null -> listOfNotNull(default); "all" in p -> all; else -> all.filter { it in p } } }
    val accounts = remember { mutableStateMapOf<String, HostAccounts>() }
    fun of(h: String) = accounts.getOrPut(h) { HostAccounts(h) }
    var dialog by remember { mutableStateOf<Triple<String, Any?, String>?>(null) } // (which dialog, its provider or account, its host)
    for (h in shown) key(h) { HostLoad(of(h)) }
    fun pick(p: Set<String>?) { picks = p; SubscriptionPrefs.setHosts(ctx, p) }
    var sort by remember { mutableStateOf(SubscriptionPrefs.sort(ctx)) }
    Column(Modifier.fillMaxSize().background(c.frame)) {
        Row(Modifier.fillMaxWidth().padding(start = 10.dp, end = 10.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(Wording.Subscriptions.groupBy, style = Type.body, color = c.dim, modifier = Modifier.widthIn(min = 64.dp))
            Segments(listOf(Wording.NewSession.host, Wording.MetaSettings.provider), listOf("host", "provider").indexOf(view)) {
                val v = listOf("host", "provider")[it] // (the one on tapped again: off, not grouped)
                view = if (view == v) "none" else v; SubscriptionPrefs.setView(ctx, view)
            }
            Spacer(Modifier.weight(1f))
            var filter by remember { mutableStateOf(false) }
            Box {
                Text(if (picks?.contains("all") == true) Wording.Subscriptions.allHosts
                    else shown.joinToString(", ") { Mesh.label(it) }.ifBlank { Wording.Subscriptions.noHosts },
                    style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 140.dp).clip(RoundedCornerShape(6.dp)).clickable { filter = true }
                        .padding(horizontal = 8.dp, vertical = 8.dp))
                Popover(filter, { filter = false }) { // (the one host list: a tap, that host alone; a long-press adds one)
                    val lit = if (picks?.contains("all") == true) emptySet() else shown.toSet()
                    HostList(all.map { hostItem(it) }, lit, several = true) { h, more ->
                        val next = pickHost(lit, h, more)
                        pick(if (next.isEmpty() || next.containsAll(all)) setOf("all") else next)
                        if (!more) filter = false
                    }
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(Wording.Subscriptions.sortBy, style = Type.body, color = c.dim, modifier = Modifier.widthIn(min = 64.dp))
            val sorts = listOf("usage" to Wording.Subscriptions.sortUsage, "reset" to Wording.Subscriptions.sortReset)
            val on = sorts.indexOfFirst { it.first == sort?.trimStart('-') }
            Segments(sorts.map { (k, name) -> when (sort) { // (each tapped: ascending, descending, then neither: by name)
                k -> Wording.Subscriptions.sortedUp(name = name)
                "-$k" -> Wording.Subscriptions.sortedDown(name = name)
                else -> name
            } }, on) {
                val k = sorts[it].first
                sort = when (sort) { k -> "-$k"; "-$k" -> null; else -> k }; SubscriptionPrefs.setSort(ctx, sort)
            }
        }
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            if (all.isNotEmpty()) BoxedList(listOf(Unit), "") { // (one Add for every host and kind: #328, #384)
                ButtonRow(Wording.Subscriptions.addSubscription, Adwaita.ListAdd) {
                    dialog = Triple("pick", null, shown.firstOrNull() ?: default ?: all.first())
                }
            }
            Ledger(shown.map { of(it) }, view, sort) { k, a, h -> dialog = Triple(k, a, h) }
        }
    }
    val (kind, thing, at) = dialog ?: return
    val close = { dialog = null }
    val host = of(at)
    val a = thing as? Msg.Account
    when {
        kind == "pick" -> PickKind(host, all, { dialog = Triple("pick", null, it) }, close) { dialog = Triple("add", it, at) }
        kind == "add" -> AddAccount(host, thing as String, close)
        a == null -> close()
        kind == "rename" -> RenameAccount(host, a, close)
        kind == "again" && a.kind == "token" -> ReplaceToken(host, a, close)
        kind == "again" && a.provider == "claude" -> ClaudeSignIn(host, a.id.orEmpty(), close)
        kind == "again" && a.provider == "antigravity" -> ClaudeSignIn(host, a.id.orEmpty(), close, "antigravity")
        kind == "again" && a.provider == "codex" && host.missing.value["codex"] != null ->
            host.missing.value.getValue("codex").let { SignInLacks(it, depTitle(it, Wording.Programs.codex), a, close) }
        kind == "again" -> CodexSignIn(host, a.id.orEmpty(), null, close)
        kind == "remove" -> RemoveAccount(host, a, close)
    }
}

/** A provider's subscriptions on a host: its heading (heading), then a card for each (CLI default first); nothing at
 * all where the host has none of them (#381); its error, if it couldn't be read. */
private fun HostAccounts.has(provider: String) =
    error.value != null || accounts.value.any { it.provider == provider } || cliCard(provider)

/** A provider's heading: its logo and name. */
@Composable
private fun ProviderHeading(provider: String, heading: String) {
    val c = LocalBaude.current
    val title = HostAccounts.PROVIDERS.first { it.first == provider }.second
    Row(Modifier.padding(start = 14.dp, end = 10.dp, top = 6.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        modelLogo(when (provider) { "claude" -> "claude"; "codex" -> "gpt"; else -> "gemini" }, title)?.let {
            Icon(it, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        }
        Text(heading, style = Type.bold, color = c.fg, modifier = Modifier.weight(1f))
    }
}

/** ⋮'s Disable (Enable), Auto Disable on Exhaustion or Auto Resume on Reset picked (kind: "disable", "auto", "resume")
 * on a subscription's row (key). */
private fun HostAccounts.switchPicked(kind: String, provider: String, key: String) = when (kind) {
    "disable" -> switch("disable", provider, key, key !in disabled.value)
    "resume" -> switch("auto_resume", provider, key, key !in resumes.value)
    else -> switch("auto_disable", provider, key, key !in auto.value)
}

/** A segmented choice (By Host / By Provider's look): names, the one picked (-1: none) shaded; every segment as high
 * as the others, whatever its text. */
@Composable
private fun Segments(names: List<String>, picked: Int, pick: (Int) -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.height(androidx.compose.foundation.layout.IntrinsicSize.Min).clip(RoundedCornerShape(8.dp))
        .background(c.fg.copy(alpha = 0.08f))) {
        names.forEachIndexed { i, name ->
            Box(Modifier.fillMaxHeight().background(if (i == picked) c.fg.copy(alpha = 0.15f) else androidx.compose.ui.graphics.Color.Transparent)
                .clickable { pick(i) }.padding(horizontal = 12.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
                Text(name, style = Type.bold, color = c.fg, maxLines = 1)
            }
        }
    }
}

/** A subscription as the ledger lays it out: its host's accounts, provider, usage key, name, account (null: the CLI's
 * own sign-in's). */
private class Entry(val host: HostAccounts, val provider: String, val key: String, val name: String, val account: Msg.Account?) {
    val limits get() = host.usage[key]?.limits ?: host.last.value[key]
    fun mostUsed() = limits?.maxOfOrNull { it.percent } ?: 0.0
    /** Its week's use (Sort By Usage's: the week says how much it's really been used); its most used where it has none. */
    fun weeklyUsed() = limits?.filter { "seven_day" in it.key || "week" in it.key }?.maxOfOrNull { it.percent } ?: mostUsed()
    fun nextReset(): Double? { val now = System.currentTimeMillis() / 1000.0; return limits?.mapNotNull { it.resets }?.filter { it > now }?.minOrNull() }
    fun exhausted() = exhausted(limits, provider)
}

/** The subscriptions of the hosts shown as a ledger (subscriptionpage.Page.groups): each host's (byProvider false,
 * named when there's more than one), each provider's, or one list (view "none"), a row each, sorted (sort: "usage" by its week's use,
 * "reset" by its first reset, "-" before it descending; else by name); the exhausted last, under Exhausted; a host's error at its place. */
@Composable
private fun Ledger(hosts: List<HostAccounts>, view: String, sort: String?, open: (String, Any?, String) -> Unit) {
    val c = LocalBaude.current
    val many = hosts.size > 1
    val entries = hosts.filter { it.error.value == null }.flatMap { h ->
        HostAccounts.PROVIDERS.flatMap { (p, _) ->
            (if (h.cliCard(p)) listOf(Entry(h, p, HostAccounts.cliKey(p), Wording.Subscriptions.cliDefault, null)) else emptyList()) +
                h.accounts.value.filter { it.provider == p }.map { Entry(h, p, it.id.orEmpty(), it.name.orEmpty(), it) }
        }
    }
    val byName = compareBy<Entry>({ it.name.lowercase() }, { Mesh.label(it.host.hostId) })
    val order: Comparator<Entry> = when (val k = sort?.trimStart('-')) {
        null -> byName
        else -> { // (unread, or no reset said: last either way)
            val down = sort.startsWith("-")
            fun value(e: Entry): Double? = if (k == "usage") e.limits?.let { e.weeklyUsed() } else e.nextReset()
            compareBy<Entry> { if (value(it) == null) 1 else 0 }
                .thenBy { value(it)?.let { v -> if (down) -v else v } ?: 0.0 }.then(byName)
        }
    }
    val live = entries.filter { !it.exhausted() }
    for (h in hosts) h.error.value?.let { e ->
        if (many) Text(Mesh.label(h.hostId), style = Type.title, color = c.fg, modifier = Modifier.padding(start = 14.dp, end = 10.dp, top = 14.dp, bottom = 2.dp))
        BoxedList(listOf(Unit), "") { ActionRow(e, null) }
    }
    if (view == "none") { // (not grouped: one list, every host's)
        val mine = live.sortedWith(order)
        if (mine.isNotEmpty()) BoxedList(mine, "") { LedgerRow(it, tagged = many, open = open) }
    } else if (view == "provider") for ((provider, title) in HostAccounts.PROVIDERS) {
        val mine = live.filter { it.provider == provider }.sortedWith(order)
        if (mine.isEmpty()) continue
        ProviderHeading(provider, title)
        BoxedList(mine, "") { LedgerRow(it, tagged = many, open = open) }
    }
    else for (h in hosts) {
        val mine = live.filter { it.host === h }.sortedWith(order)
        if (mine.isEmpty()) continue
        if (many) Text(Mesh.label(h.hostId), style = Type.title, color = c.fg,
            modifier = Modifier.padding(start = 14.dp, end = 10.dp, top = 14.dp, bottom = 2.dp))
        BoxedList(mine, "") { LedgerRow(it, tagged = false, open = open) }
    }
    val spent = entries.filter { it.exhausted() }.sortedWith(order)
    if (spent.isNotEmpty()) {
        Text(Wording.Subscriptions.exhausted, style = Type.bold, color = c.fg, modifier = Modifier.padding(start = 14.dp, end = 10.dp, top = 10.dp))
        BoxedList(spent, "") { LedgerRow(it, tagged = many, open = open) }
    }
}

/** A subscription's ledger row (subscriptionpage.HostSubscriptions.card): its provider's logo, its name, its host's tag
 * (tagged: where the row isn't under its host's heading) and Disabled where it is, ⋮ (an account's "rename", "again",
 * "remove"; every row's "disable", "auto", "resume"); its limits under them, two to a line (LimitLines). */
@Composable
private fun LedgerRow(e: Entry, tagged: Boolean, open: (String, Any?, String) -> Unit) {
    val c = LocalBaude.current
    val h = e.host
    val off = e.key in h.disabled.value
    Column(Modifier.fillMaxWidth().padding(start = 12.dp, end = 6.dp, top = 2.dp, bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            modelLogo(when (e.provider) { "claude" -> "claude"; "codex" -> "gpt"; else -> "gemini" },
                HostAccounts.PROVIDERS.first { it.first == e.provider }.second)?.let {
                Icon(it, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
            }
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(e.name, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (tagged) HostTag(Mesh.label(h.hostId), c.dim)
                if (off) Text(Wording.Subscriptions.disabled, style = Type.body, color = c.dim, maxLines = 1)
            }
            AccountMenu(e.account, off, e.key in h.auto.value, e.key in h.resumes.value, true) { kind ->
                if (kind in listOf("disable", "auto", "resume")) h.switchPicked(kind, e.provider, e.key) else open(kind, e.account, h.hostId)
            }
        }
        if (e.provider != "codex" || h.codexUsage.value)
            LimitLines(h.usage[e.key], h.last.value[e.key], Modifier.padding(end = 8.dp),
                lastTracked = if (e.provider == "antigravity") h.tracked.value[e.key] else null)
    }
}

/** Whose usage ⋮'s usage row shows (subscriptionpage.usage_account): (host, provider, account id, "" for the CLI's own
 * sign-in; null for the one a new chat there takes): the chat's (host, sid), on a Claude, Codex or Antigravity model, the account
 * it actually runs under, its model's provider's, on its host; else, with no such chat, the account a new chat on the
 * default model (Claude's) takes on the host picked beside New session; null with no computer host. */
fun usageAccount(chat: Pair<String, String>?): Triple<String, String, String?>? {
    if (chat != null && chat.first != "phone") {
        val (hostId, sid) = chat
        val s = if (sid.isEmpty()) null else Mesh.session(hostId, sid)
        val prog = program(s?.model?.ifBlank { null } ?: defaultModel(hostId))
        if (prog in listOf("claude", "codex", "antigravity")) return Triple(hostId, prog, s?.let { it.account?.id.orEmpty() })
    }
    val hostId = picked()?.takeIf { it != "phone" } ?: Mesh.hosts.firstOrNull()?.id ?: return null
    return Triple(hostId, "claude", null)
}

/** ⋮'s usage row (subscriptionpage.MenuUsage): the subscription the chat (host, sid) runs under (usageAccount), its
 * name, then its limits one to a line as its Subscriptions row has them (LimitLines), read as ⋮ opens (again once USAGE_S has passed, after an
 * answer or an error); the host's last reading greyed till then; till the host's first answer, Checking… over two
 * empty limits. Always as wide to the menu as the longest limit line a host can say needs at the phone's clock and
 * text size (menuUsageWidth; a longer name cut with …), so ⋮ opens at its final width and keeps it; where the screen's
 * narrower than that, ⋮ is as wide as it can be and a limit's line wraps.
 * Nothing where the host has no such subscription, its rule above it (the menu's, between sections) left out with
 * it: decided as ⋮ opens where the host's said so before; found while it's open, an empty line as wide, so ⋮ keeps its
 * width. Tapped, go: Settings → Subscriptions. */
@Composable
fun MenuUsage(chat: Pair<String, String>?, go: () -> Unit) {
    val c = LocalBaude.current
    Mesh.tick.value
    val (hostId, provider, want) = usageAccount(chat) ?: return
    val host = MenuUsageHosts.of(hostId)
    LaunchedEffect(hostId, provider, want) {
        val now = System.currentTimeMillis()
        if (host.error.value != null && now - (MenuUsageHosts.listedAt[hostId] ?: 0L) < HostAccounts.USAGE_S * 1000L) return@LaunchedEffect
        MenuUsageHosts.listedAt[hostId] = now
        Mesh.ask(hostId, Msg.Accounts(what = "list").json()) { r ->
            host.took(r)?.let { e -> host.error.value = e }
            val id = MenuUsageHosts.profile(host, provider, want) ?: return@ask
            if (System.currentTimeMillis() - (MenuUsageHosts.readAt["$hostId/$id"] ?: 0L) >= HostAccounts.USAGE_S * 1000L) {
                MenuUsageHosts.readAt["$hostId/$id"] = System.currentTimeMillis()
                host.usage.remove(id)
                host.readUsage(listOf(id))
            }
        }
    }
    val width = menuUsageWidth()
    val loading = !host.loaded.value && host.error.value == null
    val id = if (loading) null else MenuUsageHosts.profile(host, provider, want)
    var drawn by remember { mutableStateOf(false) } // (shown in this opening of ⋮)
    if (!loading && host.error.value == null && id == null) {
        if (drawn) Box(Modifier.fillMaxWidth().widthAsked(width))
        return
    }
    drawn = true
    val name = when {
        loading -> Wording.Subscriptions.checking
        else -> host.accounts.value.firstOrNull { it.provider == provider && it.id.orEmpty() == id }?.name ?: Wording.Subscriptions.cliDefault
    }
    MenuDivider()
    Column(Modifier.fillMaxWidth().widthAsked(width).clickable(onClick = go)
        .padding(start = menuTextStart(), end = Popups.inset, top = 8.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp)) {
        val error = host.error.value
        if (error != null) Text(error, style = Type.body, color = c.dim)
        else {
            Text(name, style = Type.bold, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (loading) LimitLines(null, List(2) { HostAccounts.Limit("", " ", 0.0, null) }, columns = 1)
            else LimitLines(host.usage[id], host.last.value[id], columns = 1,
                lastTracked = if (provider == "antigravity") host.tracked.value[id] else null)
        }
    }
}

/** ⋮'s usage row's width: room for the longest limit line a host can say, Week and resets in 2h 59m as LimitLines draws
 * it, beside the row's insets; menu-usage-width (in Baude's px, at the text size) at least. */
@Composable
private fun menuUsageWidth(): Dp {
    val measure = androidx.compose.ui.text.rememberTextMeasurer()
    val density = androidx.compose.ui.platform.LocalDensity.current
    val start = menuTextStart()
    return remember(measure, density, start, Settings.textScale.value) {
        fun w(text: String) = measure.measure(text, Type.caption).size.width
        val line = w(Wording.Subscriptions.week) + w(Wording.Subscriptions.resetsIn(time = Wording.Time.hoursMinutes(hours = "2", minutes = "59")))
        val need = with(density) { line.toDp() } + 6.dp + start + Popups.inset
        maxOf(Tokens.Subscriptions.menuUsageWidth.value.toFloat().dp.text, need)
    }
}

/** As wide as width to a menu working out its width (its intrinsic width), whatever is in it; laid out as it's given. */
private fun Modifier.widthAsked(width: Dp): Modifier = this.then(object : LayoutModifier {
    override fun MeasureScope.measure(measurable: Measurable, constraints: Constraints): MeasureResult {
        val placeable = measurable.measure(constraints)
        return layout(placeable.width, placeable.height) { placeable.place(0, 0) }
    }
    override fun IntrinsicMeasureScope.minIntrinsicWidth(measurable: IntrinsicMeasurable, height: Int) = width.roundToPx()
    override fun IntrinsicMeasureScope.maxIntrinsicWidth(measurable: IntrinsicMeasurable, height: Int) = width.roundToPx()
})

/** ⋮'s usage row's hosts' accounts, kept between its openings (as the desktop's row keeps its reading), and when each
 * subscription was last read (by "host/usage key"). */
object MenuUsageHosts {
    private val hosts = HashMap<String, HostAccounts>()
    val readAt = HashMap<String, Long>()
    val listedAt = HashMap<String, Long>() // (when each host's list was last asked: after an error, not again till USAGE_S)
    fun of(id: String) = hosts.getOrPut(id) { HostAccounts(id) }

    /** The usage key (HostAccounts.usage's) of provider's subscription want (null: the one a new chat takes): an
     * account's id, "" Claude's CLI's own sign-in, CODEX_CLI Codex's, ANTIGRAVITY_CLI Antigravity's; null where the
     * host has none. */
    fun profile(h: HostAccounts, provider: String, want: String?): String? {
        val id = want ?: h.defaults.value[provider].orEmpty()
        val account = id != "" && h.accounts.value.any { it.provider == provider && it.id.orEmpty() == id }
        return if (account) id else if (!h.cliCard(provider)) null else HostAccounts.cliKey(provider)
    }
}

/** A subscription's ⋮ with what can be done to it (pick): an account's (a) "rename" and "again"; every one's
 * "disable" (Enable, where it's disabled: off), and where its provider has limits (limited) "auto" (Auto Disable on
 * Exhaustion) and "resume" (Auto Resume on Reset), each ticked where it's on; an
 * account's "remove". */
@Composable
private fun AccountMenu(a: Msg.Account?, off: Boolean, auto: Boolean, resume: Boolean, limited: Boolean, pick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(Adwaita.ViewMore, Wording.Subscriptions.moreTip) { open = true }
        Popover(open, { open = false }, ticks = Ticks.START) {
            if (a != null) {
                MenuChoice(Wording.Common.rename, false) { open = false; pick("rename") }
                MenuChoice(if (a.kind == "token") Wording.Subscriptions.replaceToken else Wording.Subscriptions.signInAgain, false) {
                    open = false
                    pick("again")
                }
                MenuDivider()
            }
            MenuChoice(if (off) Wording.Subscriptions.enable else Wording.Subscriptions.disable, false) { open = false; pick("disable") }
            if (limited) {
                MenuChoice(Wording.Subscriptions.autoDisable, auto) { open = false; pick("auto") }
                MenuChoice(Wording.Subscriptions.autoResume, resume) { open = false; pick("resume") }
            }
            if (a != null) {
                MenuDivider()
                MenuChoice(Wording.Common.remove, false) { open = false; pick("remove") }
            }
        }
    }
}

/** A dialog's form that stays till what it sends is done: its fields, why it wasn't, and its button (submit; none
 * while a card in it says what can be done). */
@Composable
private fun Form(heading: String, submit: String?, done: () -> Unit, said: String?, busy: Boolean, go: () -> Unit,
                 ready: Boolean = true, fields: @Composable () -> Unit) {
    val c = LocalBaude.current
    AlertDialog(
        onDismissRequest = done,
        title = { Text(heading) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                fields()
                said?.let { SelectionContainer { Text(it, style = Type.body, color = c.fg) } }
            }
        },
        confirmButton = { if (submit != null) Button(submit, suggested = true, enabled = !busy && ready, onClick = go) },
        dismissButton = { Button(Wording.Common.close, onClick = done) },
        containerColor = c.dialog,
    )
}

/** An account's Sign In Again… where its provider's program isn't on the host: the heading and, in place of the sign-in
 * button, the Dependencies row (dep, titled title). */
@Composable
private fun SignInLacks(dep: Msg.Dep, title: String, a: Msg.Account, done: () -> Unit) {
    val c = LocalBaude.current
    AlertDialog(
        onDismissRequest = done,
        title = { Text(Wording.Subscriptions.signInHeading(name = a.name.orEmpty())) },
        text = { BoxedList(listOf(Unit), "") { DepRow(dep, title) } },
        confirmButton = { Button(Wording.Common.close, onClick = done) },
        containerColor = c.dialog,
    )
}

/** msg sent from a form: done once it's done, else why not (said). */
private fun send(host: HostAccounts, msg: Msg.Accounts, busy: (Boolean) -> Unit, said: (String?) -> Unit, done: () -> Unit) {
    busy(true)
    host.ask(msg) { e ->
        busy(false)
        if (e != null) said(e) else done()
    }
}

/** Add Subscription…: which kind, each by its logo and name (one whose program isn't on the host greyed, said so),
 * then that kind's own Add (subscriptionpage.Page.pick_kind). */
@Composable
private fun PickKind(host: HostAccounts, hosts: List<String>, moved: (String) -> Unit, done: () -> Unit, picked: (String) -> Unit) {
    val c = LocalBaude.current
    LaunchedEffect(host.hostId) { if (!host.loaded.value) Mesh.ask(host.hostId, Msg.Accounts(what = "list").json()) { r -> host.took(r) } }
    val hostName = Mesh.label(host.hostId)
    var choosing by remember { mutableStateOf(false) }
    AlertDialog(done, confirmButton = { Button(Wording.Common.cancel) { done() } },
        title = { Text(Wording.Subscriptions.addHeading) }, text = {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Box { // (the host it's added on: #384)
                    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { choosing = true }
                        .padding(horizontal = 8.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(Wording.NewSession.host, style = Type.body, color = c.fg, modifier = Modifier.weight(1f))
                        Text(hostName, style = Type.body, color = c.dim)
                        Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(16.dp.icon))
                    }
                    Popover(choosing, { choosing = false }) { // (the one host list, as every host's picked)
                        HostList(hosts.map { hostItem(it) }, setOf(host.hostId), several = false) { h, _ -> choosing = false; moved(h) }
                    }
                }
                for ((provider, title) in HostAccounts.PROVIDERS) {
                    val missing = host.missing.value[provider] != null
                    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).alpha(if (missing) 0.5f else 1f)
                        .then(if (missing) Modifier else Modifier.clickable { picked(provider) })
                        .padding(horizontal = 8.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        modelLogo(when (provider) { "claude" -> "claude"; "codex" -> "gpt"; else -> "gemini" }, title)?.let {
                            Icon(it, null, tint = c.fg, modifier = Modifier.size(18.dp.icon))
                        }
                        Column(Modifier.weight(1f)) {
                            Text(title, style = Type.body, color = c.fg)
                            if (missing) Text(Wording.Subscriptions.notInstalled(host = hostName), style = Type.body, color = c.dim)
                        }
                    }
                }
                // (OpenRouter, BaudeInternal#655: an OpenAI-compatible endpoint its key's added with, its models pi's)
                val added = openRouterOn(host.hostId)
                if (takes(host.hostId, Op.ENDPOINT_ADD)) Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { picked(OPENROUTER) }
                    .padding(horizontal = 8.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Icon(Adwaita.WebBrowser, null, tint = c.fg, modifier = Modifier.size(18.dp.icon))
                    Column(Modifier.weight(1f)) {
                        Text(Wording.Subscriptions.openrouter, style = Type.body, color = c.fg)
                        Text(if (added) Wording.Subscriptions.openrouterAdded(host = hostName) else Wording.Subscriptions.openrouterTip,
                            style = Type.body, color = c.dim)
                    }
                }
            }
        })
}

private const val OPENROUTER = "openrouter"

/** Whether host has OpenRouter (its models listed, openai/openrouter/…). */
private fun openRouterOn(hostId: String) = models(hostId).any { it.value.startsWith("openai/$OPENROUTER/") }

/** Add OpenRouter (BaudeInternal#655): its key (or $NAME, one in the host's environment), sent as endpoint_add with
 * OpenRouter's URL; where it's there already, its key replaced or it removed (endpoint_remove). The host lists its
 * models again at once. */
@Composable
private fun AddOpenRouter(host: HostAccounts, done: () -> Unit) {
    val hostName = Mesh.label(host.hostId)
    val added = openRouterOn(host.hostId)
    var key by remember { mutableStateOf("") }
    var said by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    fun answered(r: org.json.JSONObject) {
        busy = false
        if (r.optString("op") == Op.ERROR) said = Msg.Error.from(r).said.orEmpty() else done()
    }
    val go = {
        if (key.isNotBlank() && !busy) {
            busy = true
            Mesh.ask(host.hostId, Msg.EndpointAdd(id = OPENROUTER, url = "https://openrouter.ai/api/v1",
                name = Wording.Subscriptions.openrouter, key = key.trim()).json(), ::answered)
        }
    }
    Form(Wording.Subscriptions.openrouterHeading(host = hostName),
        if (added) Wording.Subscriptions.openrouterReplace else Wording.Subscriptions.openrouterAdd, { if (!busy) done() }, said, busy, go,
        ready = key.isNotBlank()) {
        SecretField(key, { key = it }, Wording.Subscriptions.openrouterKeyHint, go)
        if (added) Button(Wording.Subscriptions.openrouterRemove, destructive = true, enabled = !busy) {
            busy = true
            Mesh.ask(host.hostId, Msg.EndpointRemove(id = OPENROUTER).json(), ::answered)
        }
    }
}

@Composable
private fun AddAccount(host: HostAccounts, provider: String, done: () -> Unit) {
    if (provider == OPENROUTER) return AddOpenRouter(host, done)
    if (provider == "codex") return CodexSignIn(host, null, "", done)
    if (provider == "antigravity") return ClaudeSignIn(host, null, done, "antigravity")
    if (host.claudeCli.value) return ClaudeSignIn(host, null, done)
    var name by remember { mutableStateOf("") }
    var token by remember { mutableStateOf("") }
    var said by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val go = {
        if (name.isNotBlank() && token.isNotBlank()) send(host, Msg.Accounts(what = "add", provider = "claude", name = name.trim(),
            token = token.trim()), { busy = it }, { said = it }, done)
    }
    Form(Wording.Subscriptions.addClaude, Wording.Subscriptions.addAccount, done, said, busy, go, ready = token.isNotBlank()) {
        NameField(name, { name = it }, Wording.Subscriptions.nameHint, go)
        SecretField(token, { token = it }, Wording.Subscriptions.tokenHint, go)
    }
}

@Composable
private fun RenameAccount(host: HostAccounts, a: Msg.Account, done: () -> Unit) {
    var name by remember { mutableStateOf(a.name.orEmpty()) }
    var said by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val go = {
        if (name.isNotBlank()) send(host, Msg.Accounts(what = "rename", id = a.id.orEmpty(), name = name.trim()),
            { busy = it }, { said = it }, done)
    }
    Form(Wording.Subscriptions.renameHeading(name = a.name.orEmpty()), Wording.Common.rename, done, said, busy, go) {
        NameField(name, { name = it }, Wording.Subscriptions.nameHint, go)
    }
}

@Composable
private fun ReplaceToken(host: HostAccounts, a: Msg.Account, done: () -> Unit) {
    var token by remember { mutableStateOf("") }
    var said by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val go = { send(host, Msg.Accounts(what = "token", id = a.id.orEmpty(), token = token.trim()), { busy = it }, { said = it }, done) }
    Form(Wording.Subscriptions.replaceHeading(name = a.name.orEmpty()), Wording.Common.save, done, said, busy, go) {
        SecretField(token, { token = it }, Wording.Subscriptions.tokenHint, go)
    }
}

@Composable
private fun RemoveAccount(host: HostAccounts, a: Msg.Account, done: () -> Unit) {
    val c = LocalBaude.current
    AlertDialog(
        onDismissRequest = done,
        title = { Text(Wording.Subscriptions.removeHeading(name = a.name.orEmpty())) },
        confirmButton = {
            Button(Wording.Common.remove, destructive = true) {
                done()
                host.ask(Msg.Accounts(what = "remove", id = a.id.orEmpty()))
            }
        },
        dismissButton = { Button(Wording.Common.cancel, onClick = done) },
        containerColor = c.dialog,
    )
}

/** Codex's sign-in run on a host (codex login, by hostaccounts' sign_in), on a connection of its own: a new account's
 * (id null: named name, added once it's signed in) or an account's (id); the browser's (method browser, the default)
 * or the device code's (device). Its state as the host says it (login, a ChatLogin: signing in, with the page to open,
 * and the device code's code to enter there, once codex has said them; signed in, as who; failed, with why); null till
 * one's started, and once it's cancelled. The browser's page sends the browser back to the host's own 127.0.0.1, which
 * the phone's isn't: the address it ends on is pasted (address) and passed to the host (paste: callback), and what
 * became of it said (note). stop() lets go of the connection, which stops it there. Compose state, changed on the main
 * thread. */
class CodexLogin(val host: HostAccounts, val id: String?) {
    val name = mutableStateOf("")
    val home = mutableStateOf("")
    val existing = mutableStateOf(false) // (Folder picked over Login)
    val keyed = mutableStateOf(false) // (Token picked over Login)
    val token = mutableStateOf("")
    val login = mutableStateOf<Msg.ChatLogin?>(null)
    val said = mutableStateOf<String?>(null) // (a signed-in CODEX_HOME's add: why it wasn't)
    val busy = mutableStateOf(false)
    val copied = mutableStateOf(false)
    val address = mutableStateOf("")
    val note = mutableStateOf<String?>(null)
    private var conn: Connection? = null

    fun start(method: String = "browser") {
        conn?.stop()
        said.value = null
        copied.value = false
        address.value = ""
        note.value = null
        login.value = Msg.ChatLogin(state = "signing_in", method = method)
        val fresh = id == null
        conn = Mesh.watch(host.hostId, { w, m ->
            if (m.optInt("req", -1) != REQ) return@watch
            Mesh.post {
                if (w !== conn) return@post
                val g = Msg.AccountsReply.from(m)
                if (m.optString("op") == Op.ACCOUNTS && g.what == "callback") { // (a pasted address: codex's end follows, else why not)
                    val page = g.page
                    note.value = g.error ?: page?.body?.takeIf { (page.status?.toInt() ?: 0) >= 400 && page.type.orEmpty().startsWith("text/plain") }
                    if (note.value == null) address.value = ""
                    return@post
                }
                if (m.optString("op") == Op.ACCOUNTS && g.login != null && g.accounts == null) {
                    login.value = g.login
                    return@post
                }
                if (m.optString("op") == Op.ACCOUNTS && g.line != null && g.accounts == null) return@post // (an older host's lines: not an end)
                conn = null
                w.stop()
                val e = host.took(m)
                login.value = g.login ?: if (e == null) Msg.ChatLogin(state = "signed_in", who = g.who)
                    else Msg.ChatLogin(state = "failed", reason = e, method = method)
            }
        }) { w ->
            if (w !== conn) return@watch
            if (w.state == "up") w.send(Msg.Accounts(req = REQ, what = "sign_in", id = id, name = name.value.trim().takeIf { fresh },
                method = method).json())
            else if (w.state == "down") end(Wording.HostStatus.connectionDropped)
        }
        if (conn == null) end(Wording.HostStatus.hostAbsent)
    }

    private fun end(why: String) {
        conn = null
        login.value = Msg.ChatLogin(state = "failed", reason = why)
    }

    fun paste() {
        val w = conn ?: return
        if (note.value == Wording.Subscriptions.checkingAddress) return // (one address checked at a time)
        if (address.value.isNotBlank() && w.send(Msg.Accounts(req = REQ, what = "callback", url = address.value.trim()).json()))
            note.value = Wording.Subscriptions.checkingAddress
    }

    fun cancel() {
        stop()
        login.value = null
    }

    fun stop() {
        conn?.stop()
        conn = null
    }
}

/** Add account (Codex) and Sign In Again… (a Codex account, id): an OpenAI API key pasted or an existing signed-in
 * CODEX_HOME on the host (a new account's only), or Codex's device-code sign-in run there (CodexLogin), as a card (CodexCard); Close lets go of it,
 * which stops it there. name: a new account's ("" to start), null for one signed in to again. */
@Composable
internal fun CodexSignIn(host: HostAccounts, id: String?, name: String?, done: () -> Unit,
                         login: CodexLogin = remember { CodexLogin(host, id).apply { this.name.value = name.orEmpty() } }) {
    DisposableEffect(login) { onDispose { login.stop() } }
    val fresh = id == null
    var label by login.name
    var home by login.home
    var existing by login.existing
    var keyed by login.keyed
    var token by login.token
    var empty by remember { mutableStateOf(0) } // (Existing folder's box, focused again each time it's found empty)
    val account = host.accounts.value.firstOrNull { it.id == id }?.name.orEmpty()
    val state = login.login.value
    val go = {
        when {
            fresh && label.isBlank() -> Unit
            fresh && keyed -> if (token.isNotBlank()) { login.cancel(); send(host, Msg.Accounts(what = "add", provider = "codex",
                name = label.trim(), token = token.trim()), { login.busy.value = it }, { login.said.value = it }, done) }
            fresh && existing && home.isBlank() -> { empty += 1 }
            fresh && existing -> if (home.isNotBlank()) { login.cancel(); send(host, Msg.Accounts(what = "add", provider = "codex",
                name = label.trim(), home = home.trim()), { login.busy.value = it }, { login.said.value = it }, done) }
            else -> login.start()
        }
    }
    val heading = if (fresh) Wording.Subscriptions.addCodex else Wording.Subscriptions.signInHeading(name = account)
    Form(heading, if (state != null) null else if (fresh && keyed) Wording.Subscriptions.addAccount
        else if (fresh && existing) Wording.Subscriptions.useProfile else Wording.SignIn.signIn, { login.stop(); done() },
        login.said.value, login.busy.value, go, ready = !(fresh && keyed) || token.isNotBlank()) {
        if (fresh) {
            val open = state == null || state.state == "failed"
            NameField(label, { label = it }, Wording.Subscriptions.nameHint, go, enabled = open)
            SignInTabs(if (keyed) 1 else if (existing) 2 else 0, open) {
                keyed = it == 1
                existing = it == 2
                if (state?.state == "failed") login.cancel() // (the dialog's own button back in place of Try Again)
            }
            if (keyed) SecretField(token, { token = it }, Wording.Subscriptions.openaiKeyHint, go)
            if (existing) key(empty) { NameField(home, { home = it }, Wording.Subscriptions.codexHomeHint, go, enabled = open) }
        }
        if (state != null) CodexCard(login, if (fresh) label.trim() else account, go)
    }
}

/** An Add account dialog's choice of how the account signs in, as three segments: Login (first), Token (a token or API
 * key's box under it, the button Add account, usable once something's typed) and Folder (an existing signed-in folder
 * on the host: its box under it) (subscriptionpage._Source); Antigravity's (token false) Login and Folder only
 * (add_antigravity's). tab: 0, 1 or 2. */
@Composable
private fun SignInTabs(tab: Int, enabled: Boolean, token: Boolean = true, pick: (Int) -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().alpha(if (enabled) 1f else 0.5f).clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))) {
        for ((on, label) in listOf(Wording.Subscriptions.newLogin, Wording.Subscriptions.tokenTab, Wording.Common.folder).withIndex()
            .filter { token || it.index != 1 })
            Box(Modifier.weight(1f).background(if (tab == on) c.fg.copy(alpha = 0.15f) else androidx.compose.ui.graphics.Color.Transparent)
                .focusProperties { canFocus = false } // (Tab: the account name straight to the box under it; picked by touch)
                .clickable(enabled = enabled) { pick(on) }.padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                Text(label, style = Type.bold, color = c.fg)
            }
    }
}

/** A Codex sign-in as a card, the way a chat's Sign in card is (LoginCard's look: the warning-bordered box, its title
 * bold, then a line, then what can be done now): signing in, then its page's link (opened here: the host's browser
 * isn't the phone's); the browser's with a box for the address the browser ends on (Send), and "Use a device code
 * instead"; the device code's with the code to enter there, large, with Copy; and Cancel. Signed in, as who (else the
 * account's name); failed, why, and Try Again (again; and the device code's way, where the browser's failed). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun CodexCard(login: CodexLogin, name: String, again: () -> Unit) {
    val c = LocalBaude.current
    val l = login.login.value ?: return
    val dim = c.fg.copy(alpha = c.fg.alpha * 0.6f)
    val clip = LocalClipboardManager.current
    val browser = l.method != "device"
    Column(Modifier.fillMaxWidth().border(1.dp, c.warning, RoundedCornerShape(Gap.cardRadius))
        .padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        val title = when (l.state) {
            "signed_in" -> Wording.Subscriptions.codexSignedIn
            "failed" -> Wording.SignIn.failed
            else -> Wording.Subscriptions.codexSigningIn
        }
        SelectionContainer { Text(title, style = Type.bold, color = c.fg) }
        val url = l.url
        val code = l.code
        when {
            l.state == "signing_in" && url == null ->
                Text(if (browser) Wording.SignIn.starting else Wording.Subscriptions.requestingCode, style = Type.body, color = dim)
            l.state == "signing_in" && url != null -> {
                Text(buildAnnotatedString {
                    val (before, after) = Wording.SignIn.pageThere(link = "\u0000").split("\u0000", limit = 2).let {
                        it[0] to it.getOrElse(1) { "" }
                    }
                    append(before)
                    withLink(LinkAnnotation.Url(url, TextLinkStyles(SpanStyle(color = c.accent,
                        textDecoration = TextDecoration.Underline)))) { append(Wording.SignIn.openPageThere) }
                    append(after)
                }, style = Type.body, color = c.fg)
                if (browser) {
                    var address by login.address
                    NameField(address, { address = it }, Wording.Subscriptions.addressHint, login::paste, focus = false)
                    Button(Wording.Common.`continue`, suggested = true,
                        enabled = address.isNotBlank() && login.note.value != Wording.Subscriptions.checkingAddress, onClick = login::paste)
                    login.note.value?.let { SelectionContainer { Text(it, style = Type.body, color = dim) } }
                }
                // (the code a line of its own, its buttons under it: beside them, a phone's width breaks it)
                else if (code != null) SelectionContainer { Text(code, style = Type.deviceCode, color = c.fg, softWrap = false) }
            }
            l.state == "signed_in" -> SelectionContainer {
                Text(l.who?.let { Wording.SignIn.asWho(who = it) } ?: name, style = Type.body, color = c.fg)
            }
            else -> SelectionContainer { Text(l.reason ?: Wording.Subscriptions.codexFailed, style = Type.body, color = dim) }
        }
        // (a phone's width wraps "Use a device code instead" onto a line of its own)
        when (l.state) {
            "signing_in" -> FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                l.code?.takeIf { l.url != null && !browser }?.let { code ->
                    Button(if (login.copied.value) Wording.Subscriptions.codeCopied else Wording.Common.copy, suggested = true) {
                        clip.setText(AnnotatedString(code))
                        login.copied.value = true
                    }
                }
                if (browser) Button(Wording.Subscriptions.deviceInstead) { login.start("device") }
                Button(Wording.Common.cancel) { login.cancel() }
            }
            "failed" -> FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Button(Wording.Common.tryAgain, suggested = true, onClick = again)
                if (browser) Button(Wording.Subscriptions.deviceInstead) { login.start("device") }
            }
        }
    }
}

/** claude auth login run on a host with a Claude account's own folder (hostaccounts' sign_in), on a connection of its
 * own: a new account's (id null: named name, added once it's signed in) or an account's (id); agy's Google sign-in the
 * same way for an Antigravity account (provider antigravity: _antigravity_sign_in). Signing in (active): the
 * page to open (url) as the host passes it on, a code that page shows sent to it on the same connection (paste), and
 * what claude says of it (note); its end: done, else why not (failed). stop() lets go of the connection, which stops it
 * there. Compose state, changed on the main thread. */
class ClaudeLogin(val host: HostAccounts, val id: String?, val provider: String = "claude") {
    val name = mutableStateOf("")
    val folder = mutableStateOf("")
    val existing = mutableStateOf(false) // (Folder picked over Login)
    val keyed = mutableStateOf(false) // (Token picked over Login)
    val token = mutableStateOf("")
    val code = mutableStateOf("")
    val url = mutableStateOf<String?>(null)
    val active = mutableStateOf(false)
    val failed = mutableStateOf<String?>(null)
    val note = mutableStateOf<String?>(null)
    val said = mutableStateOf<String?>(null) // (a signed-in folder's add: why it wasn't)
    val busy = mutableStateOf(false)
    private var conn: Connection? = null
    private var checking = false

    fun start(done: () -> Unit) {
        checking = false
        active.value = true
        failed.value = null
        note.value = null
        said.value = null
        code.value = ""
        url.value = null
        conn?.stop()
        val fresh = id == null
        conn = Mesh.watch(host.hostId, { w, m ->
            if (m.optInt("req", -1) != REQ) return@watch
            Mesh.post {
                if (w !== conn) return@post
                val g = Msg.AccountsReply.from(m)
                if (m.optString("op") == Op.ACCOUNTS && g.line != null && g.accounts == null) {
                    val found = Regex("https://\\S+").find(g.line)
                    if (found != null) url.value = found.value.trimEnd('.', ',', ')')
                    else if (!g.line.startsWith("Opening browser") && checking) {
                        checking = false // (what claude says of a pasted code: "Invalid code…", and it asks again)
                        note.value = g.line
                    }
                    return@post
                }
                conn = null
                w.stop()
                val e = host.took(m)
                if (e != null) end(e) else { active.value = false; done() }
            }
        }) { w ->
            if (w !== conn) return@watch
            if (w.state == "up") w.send(Msg.Accounts(req = REQ, what = "sign_in", provider = provider.takeIf { fresh }, id = id,
                name = name.value.trim().takeIf { fresh }).json())
            else if (w.state == "down") end(Wording.HostStatus.connectionDropped)
        }
        if (conn == null) end(Wording.HostStatus.hostAbsent)
    }

    private fun end(why: String) {
        conn = null
        active.value = false
        url.value = null
        note.value = null
        failed.value = why
    }

    fun paste() {
        val w = conn ?: return
        if (code.value.isNotBlank() && w.send(Msg.Accounts(req = REQ, what = "code", code = code.value.trim()).json())) {
            code.value = ""
            checking = true
            note.value = Wording.SignIn.checkingCode
        }
    }

    fun cancel() {
        stop()
        active.value = false
        failed.value = null
        url.value = null
        note.value = null
    }

    fun stop() {
        conn?.stop()
        conn = null
    }
}

/** Add account (Claude, on a host with claude) and Sign In Again… (a folder account, id): Login (claude auth login
 * run there with the account's own folder: ClaudeLogin, as a card, ClaudeCard) or, a new account's only, Token (a setup
 * token or API key pasted) or Folder (a signed-in Claude folder on the host); Close stops it. Antigravity's (provider
 * antigravity: add_antigravity, sign_in_again's): Login (agy's Google sign-in) or Folder (an existing Gemini
 * directory on the host), no Token. */
@Composable
internal fun ClaudeSignIn(host: HostAccounts, id: String?, done: () -> Unit, provider: String = "claude",
                          login: ClaudeLogin = remember { ClaudeLogin(host, id, provider) }) {
    DisposableEffect(login) { onDispose { login.stop() } }
    val fresh = id == null
    val antigravity = login.provider == "antigravity"
    var name by login.name
    var folder by login.folder
    var existing by login.existing
    var keyed by login.keyed
    var token by login.token
    var empty by remember { mutableStateOf(0) } // (Existing folder's box, focused again each time it's found empty)
    val carded = login.active.value || login.failed.value != null
    val go = {
        when {
            fresh && name.isBlank() -> Unit
            fresh && keyed -> if (token.isNotBlank()) { login.cancel(); send(host, Msg.Accounts(what = "add", provider = "claude",
                name = name.trim(), token = token.trim()), { login.busy.value = it }, { login.said.value = it }, done) }
            fresh && existing && folder.isBlank() -> { empty += 1 }
            fresh && existing -> if (folder.isNotBlank()) { login.cancel(); send(host, if (antigravity) Msg.Accounts(what = "add",
                provider = "antigravity", name = name.trim(), home = folder.trim()) else Msg.Accounts(what = "add", provider = "claude",
                name = name.trim(), folder = folder.trim()), { login.busy.value = it }, { login.said.value = it }, done) }
            else -> login.start(done)
        }
    }
    val heading = if (fresh && antigravity) Wording.Subscriptions.addAntigravity else if (fresh) Wording.Subscriptions.addClaude
        else Wording.Subscriptions.signInHeading(name = host.accounts.value.firstOrNull { it.id == id }?.name.orEmpty())
    Form(heading, if (carded) null else if (fresh && keyed) Wording.Subscriptions.addAccount
        else if (fresh && existing) Wording.Subscriptions.useFolder else Wording.SignIn.signIn,
        { login.stop(); done() }, login.said.value, login.busy.value, go, ready = !(fresh && keyed) || token.isNotBlank()) {
        if (fresh) {
            val open = !login.active.value
            NameField(name, { name = it }, Wording.Subscriptions.nameHint, go, enabled = open)
            SignInTabs(if (keyed) 1 else if (existing) 2 else 0, open, token = !antigravity) {
                keyed = it == 1
                existing = it == 2
                if (login.failed.value != null) login.cancel() // (the dialog's own button back in place of Try Again)
            }
            if (keyed) SecretField(token, { token = it }, Wording.Subscriptions.tokenHint, go)
            if (existing) key(empty) { NameField(folder, { folder = it }, if (antigravity) Wording.Subscriptions.antigravityFolderHint
                else Wording.Subscriptions.claudeFolderHint, go, enabled = open) }
        }
        if (carded) ClaudeCard(login, go)
    }
}

/** A Claude or Antigravity sign-in as a card, the way Codex's is (CodexCard): signing in, starting; then the page's
 * link and the box for the code it may show with Continue, the one button that moves it on, and what the CLI said of
 * it; Cancel. Failed: why, and Try Again (again). */
@Composable
private fun ClaudeCard(login: ClaudeLogin, again: () -> Unit) {
    val c = LocalBaude.current
    val dim = c.fg.copy(alpha = c.fg.alpha * 0.6f)
    val failed = login.failed.value
    val signingIn = if (login.provider == "antigravity") Wording.Subscriptions.antigravitySigningIn else Wording.SignIn.signingIn
    Column(Modifier.fillMaxWidth().border(1.dp, c.warning, RoundedCornerShape(Gap.cardRadius))
        .padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        SelectionContainer { Text(if (failed != null) Wording.SignIn.failed else signingIn, style = Type.bold, color = c.fg) }
        val link = login.url.value
        when {
            failed != null -> SelectionContainer { Text(failed, style = Type.body, color = dim) }
            link == null -> Text(Wording.SignIn.starting, style = Type.body, color = dim)
            else -> {
                Text(buildAnnotatedString {
                    val (before, after) = Wording.SignIn.pageThere(link = "\u0000").split("\u0000", limit = 2).let {
                        it[0] to it.getOrElse(1) { "" }
                    }
                    append(before)
                    withLink(LinkAnnotation.Url(link, TextLinkStyles(SpanStyle(color = c.accent,
                        textDecoration = TextDecoration.Underline)))) { append(Wording.SignIn.openPageThere) }
                    append(after)
                }, style = Type.body, color = c.fg)
                var code by login.code
                NameField(code, { code = it }, Wording.SignIn.codeHint, login::paste, focus = false)
                Button(Wording.Common.`continue`, suggested = true, enabled = code.isNotBlank(), onClick = login::paste)
                login.note.value?.let { SelectionContainer { Text(it, style = Type.body, color = dim) } }
            }
        }
        if (failed != null) Button(Wording.Common.tryAgain, suggested = true, onClick = again)
        else Button(Wording.Common.cancel) { login.cancel() }
    }
}

private const val REQ = 1 // (a sign-in's own connection: its one request)

/** NameField for a secret: what's typed shown as dots. */
@Composable
fun SecretField(value: String, set: (String) -> Unit, hint: String, onDone: () -> Unit) {
    NameField(value, set, hint, onDone, focus = false, secret = true)
}
