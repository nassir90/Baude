package dev.baude.android

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.temporal.TemporalAdjusters

/** What every operator's agents spend, added up over the hosts whose usage you may read. A token counted is one written
 * or sent that wasn't read from a cache, in every figure, so they can be told against each other (client-core's usage). */
class Usage(private val hosts: Map<String, Msg.TelemetryUsage>) {
    enum class Period { WEEK, MONTH, YEAR;
        val said get() = when (this) { WEEK -> Wording.Operators.thisWeek; MONTH -> Wording.Operators.thisMonth; YEAR -> Wording.Operators.thisYear }
        fun from(today: LocalDate): LocalDate = when (this) {
            WEEK -> today.with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY))
            MONTH -> today.withDayOfMonth(1)
            YEAR -> today.withDayOfYear(1)
        }
    }
    /** An operator on the leaderboard (whose null: not recorded): their tokens, and those as a part of the first one's. */
    class Place(val whose: String?, val tokens: Long, val share: Float)

    /** Who spent the most over a period, the most first; what's not recorded last. */
    fun leaders(period: Period, today: LocalDate): List<Place> {
        val from = period.from(today).toString()
        val to = today.toString()
        val sums = LinkedHashMap<String?, Long>()
        for (u in hosts.values) { // (a host that doesn't tell operators apart: its days are nobody's)
            val days = u.operators?.flatMap { o -> o.days.orEmpty().map { o.operator to it } } ?: u.days.orEmpty().map { null to it }
            for ((whose, d) in days) if (d.day.orEmpty() in from..to) // (YYYY-MM-DD: in order as they're written)
                sums[whose] = (sums[whose] ?: 0) + maxOf(0, (d.tokens?.toLong() ?: 0) - (d.cacheRead?.toLong() ?: 0))
        }
        val most = sums.values.maxOrNull()?.coerceAtLeast(1) ?: 1
        return sums.filter { it.value > 0 }.map { (w, n) -> Place(w, n, n.toFloat() / most) }.sortedWith(compareBy({ it.whose == null }, { -it.tokens }))
    }

    fun total(period: Period, today: LocalDate) = leaders(period, today).sumOf { it.tokens }

    private val rates = hosts.values.flatMap { it.rate.orEmpty() }

    /** Everyone in the last hour, in an order that doesn't move as their figures do. */
    val people: List<String?> = rates.map { it.operator }.distinct().sortedWith(compareBy({ it == null }, { it }))

    /** The last hour, a minute at a time, the earliest first, each minute people's tokens in their order; now in seconds. */
    fun minutes(now: Long): List<LongArray> {
        val first = now / 60 - MINUTES + 1
        val out = List(MINUTES) { LongArray(people.size) }
        for (r in rates) out.getOrNull(((r.at?.toLong() ?: 0) / 60 - first).toInt())?.let { it[people.indexOf(r.operator)] += r.tokens?.toLong() ?: 0 }
        return out
    }

    companion object { const val MINUTES = 60 }
}

private const val USAGE_AGAIN_MS = 30_000L

/** Settings → Usage: tokens a minute over the last hour, by operator; this week, month and year; and who spent what of
 * the one picked. */
@Composable
fun UsagePage() {
    val c = LocalBaude.current
    Mesh.tick.value
    val said = remember { mutableStateMapOf<String, Msg.TelemetryUsage>() }
    var now by remember { mutableStateOf(System.currentTimeMillis() / 1000) }
    var answered by remember { mutableStateOf(false) }
    val from = Mesh.states.values.filter { it.state == "up" && takes(it.info, Op.TELEMETRY_READ) }.map { it.id }.sorted()
    LaunchedEffect(from) {
        said.keys.retainAll(from.toSet())
        while (true) {
            for (h in from) Mesh.ask(h, Msg.TelemetryRead(from = 0, what = listOf("usage")).json()) { r ->
                val u = if (r.optString("op") == Op.ERROR) null else Msg.TelemetryReadReply.from(r).usage
                if (u != null) said[h] = u else said.remove(h)
                now = System.currentTimeMillis() / 1000
                answered = true
            }
            kotlinx.coroutines.delay(USAGE_AGAIN_MS)
        }
    }
    var period by remember { mutableStateOf(Usage.Period.WEEK) }
    Column(Modifier.fillMaxSize().background(c.frame).verticalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (!answered && from.isNotEmpty()) Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { Spinner() }
        else Figures(Usage(said.toMap()), now, period) { period = it }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Figures(usage: Usage, now: Long, period: Usage.Period, pick: (Usage.Period) -> Unit) {
    val c = LocalBaude.current
    val today = LocalDate.now()
    @Composable fun of(whose: String?) = whose?.let { People.of(it) }
    @Composable fun color(whose: String?) = of(whose)?.color ?: c.dim
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        val minutes = usage.minutes(now)
        var held by remember { mutableStateOf<Int?>(null) } // (the minute under your finger)
        Panel {
            Text(Wording.Operators.burnRate, style = Type.folder, color = c.dim)
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val at = held
                Text(fmtTokens(if (at != null) minutes[at].sum() else minutes.sumOf { it.sum() } / Usage.MINUTES), style = Type.title.copy(fontSize = Type.title.fontSize * 1.7f,
                    lineHeight = Type.title.lineHeight * 1.7f), color = c.fg)
                Text(if (at != null) formatOomTime((now / 60 - Usage.MINUTES + 1 + at) * 60) else Wording.Operators.lastHour, style = Type.caption, color = c.dim,
                    modifier = Modifier.padding(bottom = 5.dp))
            }
            Minutes(minutes, usage.people.map { color(it) }, held) { held = it }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                usage.people.forEachIndexed { i, w -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Box(Modifier.size(9.dp).clip(CircleShape).background(color(w)))
                    Text(of(w)?.named ?: Wording.Operators.unknownOperator, style = Type.caption, color = c.fg)
                    held?.let { Text(fmtTokens(minutes[it][i]), style = Type.caption, color = c.dim) }
                } }
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (p in Usage.Period.entries) Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(c.inside)
                .then(if (p == period) Modifier.border(1.5.dp, c.accent, RoundedCornerShape(12.dp)) else Modifier)
                .clickable { pick(p) }.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(p.said, style = Type.caption, color = c.dim, maxLines = 1)
                Text(fmtTokens(usage.total(p, today)), style = Type.title, color = c.fg, maxLines = 1)
            }
        }
        val leaders = usage.leaders(period, today)
        if (leaders.isNotEmpty()) Panel {
            Text("${Wording.Operators.leaderboard} · ${period.said}", style = Type.folder, color = c.dim)
            for (l in leaders) Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                of(l.whose)?.let { Face(it, 32.dp) } ?: Box(Modifier.size(32.dp).clip(CircleShape).background(c.fg.copy(alpha = 0.10f)))
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(of(l.whose)?.named ?: Wording.Operators.unknownOperator, style = Type.body, color = c.fg, maxLines = 1,
                            overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        Text(fmtTokens(l.tokens), style = Type.bold, color = c.fg, maxLines = 1)
                    }
                    Box(Modifier.fillMaxWidth(maxOf(l.share, 0.01f)).height(8.dp)
                        .clip(RoundedCornerShape(topEnd = 4.dp, bottomEnd = 4.dp)).background(color(l.whose)))
                }
            }
        }
    }
}

/** The last hour's bars, a minute each, stacked by operator with a gap between; a finger on them holds a minute. */
@Composable
private fun Minutes(minutes: List<LongArray>, colors: List<Color>, held: Int?, hold: (Int?) -> Unit) {
    val c = LocalBaude.current
    val most = minutes.maxOfOrNull { it.sum() }?.coerceAtLeast(1) ?: 1
    val rule = c.rule
    Canvas(Modifier.fillMaxWidth().height(110.dp).pointerInput(minutes.size) {
        awaitEachGesture {
            fun at(x: Float) = (x / size.width * minutes.size).toInt().coerceIn(0, minutes.size - 1)
            hold(at(awaitFirstDown(requireUnconsumed = false).position.x))
            while (true) {
                val p = awaitPointerEvent().changes.firstOrNull() ?: break
                if (!p.pressed || p.isConsumed) break
                hold(at(p.position.x))
            }
            hold(null)
        }
    }) {
        val step = size.width / minutes.size
        val gap = 2.dp.toPx().coerceAtMost(step / 3)
        val seam = 1.5.dp.toPx()
        val r = 2.dp.toPx()
        drawLine(rule, Offset(0f, size.height - 0.5f), Offset(size.width, size.height - 0.5f), 1f)
        minutes.forEachIndexed { i, m ->
            var y = size.height
            val last = m.indexOfLast { it > 0 }
            m.forEachIndexed { k, n -> if (n > 0) {
                val h = maxOf(1f, n.toFloat() / most * (size.height - 2f))
                val box = Rect(Offset(i * step + gap / 2, y - h + if (k < last && h > 2 * seam) seam else 0f), Size(step - gap, if (k < last && h > 2 * seam) h - seam else h))
                val color = colors[k].copy(alpha = if (held == null || held == i) 1f else 0.4f)
                if (k == last) drawPath(Path().apply { addRoundRect(RoundRect(box, topLeft = CornerRadius(r), topRight = CornerRadius(r))) }, color)
                else drawRect(color, box.topLeft, box.size)
                y -= h
            } }
        }
    }
}
