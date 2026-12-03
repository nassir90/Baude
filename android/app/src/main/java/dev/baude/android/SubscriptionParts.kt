package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlin.math.floor

/* A subscription's usage as Baude draws it (subscriptionparts.py): Settings → Subscriptions' rows and ⋮'s usage row;
 * each limit its short name (5h, Week), when it resets, and the context bar with its percentage at its start;
 * Antigravity's under a heading for each kind of model. */

/** Antigravity's limits' kinds of model, by key prefix: their headings (subscriptionparts.FAMILIES). */
private val FAMILIES = listOf("gemini_" to Wording.Subscriptions.neon, "claude_gpt_" to Wording.Report.claude)

/** A limit as the context bar (ContextMeter): used fraction of it, its percentage (text) at its start, over the fill in
 * the window's colour and after it in the text's; the accent's fill; as wide as it's given. */
@Composable
fun UsageMeter(fraction: Double, text: String) {
    val c = LocalBaude.current
    val value = fraction.toFloat().coerceIn(0f, 1f)
    val fill = c.accentBg // (the accent, however full: no amber or red)
    val small = Type.caption.copy(fontSize = Type.caption.fontSize * 0.8f, fontFeatureSettings = "tnum")
    fun androidx.compose.ui.graphics.drawscope.DrawScope.edge() = floor(size.width * value)
    fun androidx.compose.ui.graphics.drawscope.DrawScope.fillFrom() = if (layoutDirection == LayoutDirection.Rtl) size.width - edge() else 0f
    Box(Modifier.fillMaxWidth().height(Tokens.Gap.contextMeterH).clip(RoundedCornerShape(Tokens.Radius.contextMeter))
        .background(c.fg.copy(alpha = 0.10f)).drawBehind { drawRect(fill, Offset(fillFrom(), 0f), Size(edge(), size.height)) },
        contentAlignment = Alignment.CenterStart) {
        for (onFill in listOf(true, false)) Text(text, style = small, color = if (onFill) c.window else c.fg, maxLines = 1,
            modifier = Modifier.fillMaxWidth().drawWithContent {
                val from = fillFrom()
                val to = from + edge()
                if (onFill) clipRect(left = from, right = to) { this@drawWithContent.drawContent() }
                else {
                    clipRect(right = from) { this@drawWithContent.drawContent() }
                    clipRect(left = to) { this@drawWithContent.drawContent() }
                }
            }.padding(horizontal = 5.dp))
    }
}

/** How long till a limit resets (seconds since 1970) said short: resets in 40m, 1h 12m, 4h, 3d; null where it's past
 * or not known. */
fun resetsIn(resets: Double?): String? {
    val secs = ((resets ?: return null) - System.currentTimeMillis() / 1000.0).toLong()
    if (secs <= 0) return null
    val span = when {
        secs >= 86_400 -> Wording.Time.days(n = (secs / 86_400).toString())
        secs >= 3 * 3_600 -> Wording.Time.hours(n = (secs / 3_600).toString())
        secs >= 3_600 -> Wording.Time.hoursMinutes(hours = (secs / 3_600).toString(), minutes = (secs % 3_600 / 60).toString())
        else -> Wording.Time.minutes(n = maxOf(1, secs / 60).toString())
    }
    return Wording.Subscriptions.resetsIn(time = span)
}

/** A limit's order in its group (subscriptionparts.slot): 5h's first, Week's second; null for another (after them). */
fun slot(key: String) = if ("five_hour" in key || "5_hour" in key) 0 else if ("seven_day" in key || "7_day" in key) 1 else null

/** A limit's place among its subscription's (subscriptionparts.family): its order and heading (null: none); the whole
 * subscription's first, unheaded; a Claude model's own (seven_day_opus) under its name (Opus); Antigravity's kinds of
 * model (FAMILIES); extra usage, billed, last. */
fun family(key: String): Pair<Int, String?> {
    if ("overage" in key) return 9 to Wording.Subscriptions.extraUsage
    FAMILIES.forEachIndexed { i, (prefix, said) -> if (key.startsWith(prefix)) return 5 + i to said }
    for (window in listOf("five_hour", "seven_day")) if (key.startsWith(window + "_"))
        return 2 to key.removePrefix(window + "_").split('_').joinToString(" ") { w -> w.replaceFirstChar { it.uppercase() } }
    return 0 to null
}

/** A limit's name in a row: 5h, Week (whoever's windows they are: its heading says whose), else its own. */
fun shortName(l: HostAccounts.Limit) = when (slot(l.key)) {
    0 -> Wording.Subscriptions.fiveHour
    1 -> Wording.Subscriptions.week
    else -> l.name
}

/** Whether a subscription's limits say one that stops it is used up (accounts.limits_exhausted): Claude's whole
 * subscription's (five_hour, seven_day), not a model's; for Antigravity, all reported model families (gemini,
 * claude_gpt) exhausted; any of Codex's. */
fun exhausted(limits: List<HostAccounts.Limit>?, provider: String): Boolean {
    val rows = limits.orEmpty().filter { "overage" !in it.key }
    if (provider == "claude") return rows.any { it.percent >= 100 && (it.key == "five_hour" || it.key == "seven_day") }
    if (provider == "antigravity") {
        val present = listOf("gemini_", "claude_gpt_").map { p -> rows.filter { it.key.startsWith(p) } }.filter { it.isNotEmpty() }
        if (present.isNotEmpty()) return present.all { fam -> fam.any { it.percent >= 100 } }
    }
    return rows.any { it.percent >= 100 }
}

/** A limit: its short name, when it resets at the end, the context bar under them with its percentage. */
@Composable
private fun LimitCell(l: HostAccounts.Limit, modifier: Modifier) {
    val c = LocalBaude.current
    Column(modifier, verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(if (l.name.isBlank()) " " else shortName(l), style = Type.caption, color = c.fg, maxLines = 1,
                overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            resetsIn(l.resets)?.let { Text(it, style = Type.caption, color = c.dim, maxLines = 1) }
        }
        UsageMeter(l.percent / 100, if (l.name.isBlank()) "" // (blank: a placeholder's, its height only)
            else Wording.Subscriptions.usagePercent(percent = "%.4g".format(java.util.Locale.ROOT, l.percent).trimEnd('0').trimEnd('.')))
    }
}

/** A subscription's usage (a Subscriptions row's, two to a line; ⋮'s usage row's, one: columns): its limits as
 * LimitCells (Antigravity's under a heading for each kind of model), then its reported cost dim, and where they're as
 * its chats' turns last said them, Last update <how long ago> dim; else what was said instead. Till it's read, what the
 * host last read (last, or an Antigravity subscription's lastTracked) greyed (Checking… where it has none). */
@Composable
fun LimitLines(usage: HostAccounts.Usage?, last: List<HostAccounts.Limit>?, modifier: Modifier = Modifier, columns: Int = 2,
               lastTracked: HostAccounts.Tracked? = null) {
    val c = LocalBaude.current
    val stale = usage == null && (last != null || lastTracked?.cost != null)
    Column(modifier.alpha(if (stale) Tokens.Subscriptions.staleOpacity.toFloat() else 1f),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val tracked = if (stale) lastTracked else usage?.tracked
        val limits = if (stale) last else usage?.limits
        // (Antigravity's latest context isn't shown: it says nothing of the subscription, BaudeInternal#343)
        val cost = tracked?.cost?.let { Wording.Subscriptions.antigravityCost(cost = "%.4f".format(java.util.Locale.ROOT, it)) }
        if (limits == null && cost == null) Text(usage?.said ?: Wording.Subscriptions.checking, style = Type.body, color = c.dim)
        if (limits != null) for ((head, mine) in limits.groupBy { family(it.key) }.entries
                .sortedWith(compareBy({ it.key.first }, { it.key.second.orEmpty() }))) {
            val said = head.second
            if (said != null) Text(said, style = Type.caption.copy(fontWeight = Tokens.Font.bold), color = c.fg)
            // (Week, 5h, the rest; one alone on its line as wide as the row)
            for (line in mine.sortedBy { when (slot(it.key)) { 1 -> 0; 0 -> 1; else -> 2 } }.chunked(columns)) Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                for (l in line) LimitCell(l, Modifier.weight(1f))
            }
        }
        if (cost != null) Text(cost, style = Type.caption, color = c.dim)
        val asOf = if (stale) null else usage?.asOf
        if (limits != null && asOf != null) Text(Wording.Subscriptions.lastUpdate(ago = ago(asOf)), style = Type.caption, color = c.dim)
    }
}
