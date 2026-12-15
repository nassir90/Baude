package dev.baude.android

import android.os.Handler
import android.os.Looper
import android.os.Process
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject
import java.time.LocalDate
import java.util.Locale

/** What this app tells its own host (this phone's: PhoneHost, the telemetry op) of chats as it happens
 * (telemetryview.py's Recorder, the same): while that host's telemetry is on, each chat opened, coming in front (its
 * screen shown, the app in front) or leaving it, each turn sent and each turn's end (how long it took, its model and
 * effort, its tokens), by its host's id and its session's id, each with its own time. Nothing is sent anywhere else. */
object Telemetry {
    private val main = Handler(Looper.getMainLooper())
    private val queue = ArrayList<Msg.TelemetryEvent>()
    private var sending = false
    private var shown = false
    private var opened = setOf<Pair<String, String>>()
    private var front = setOf<Pair<String, String>>() // (the chats on screen, in either pane)
    private var errorsDue = false
    private var counting = false
    /** The other pane's screen, if there are two: its chat in front too. */
    var other: List<String>? = null
        set(v) { field = v; look() }
    var screen: List<String> = listOf("contacts") // (MainActivity's: the screen shown)
        set(v) {
            field = v
            PhoneErrors.shown(v)
            if (shown) PhoneCounts.front(PhoneErrors.shownScreen())
            look()
        }

    /** (any thread) This app has an error (PhoneErrors' wake), or a link went or came (LinkLog's): told in a moment,
     * with any meanwhile. */
    fun errorsSoon() {
        main.post {
            if (!errorsDue) {
                errorsDue = true
                main.postDelayed({
                    errorsDue = false
                    if (!TelemetryStore.on) { PhoneErrors.take(); LinkLog.take() }
                    else if (!sending) { sending = true; tell() }
                }, 1000)
            }
        }
    }

    private fun hostOf(id: String) = Mesh.hostIdOf(id) ?: id // (a connection's: the id of the host it's to)

    /** The chat on screen now, and the one in front: told if they've changed. */
    private fun look() {
        if (!TelemetryStore.on) {
            opened = emptySet()
            front = emptySet()
            return
        }
        val chats = listOfNotNull(screen, other).filter { it.size >= 3 && it[0] == "chat" }.map { hostOf(it[1]) to it[2] }.toSet()
        for (c in chats - opened) event("chat_opened", c)
        opened = chats
        val now = if (shown) chats else emptySet()
        for (c in front - now) event("chat_left", c)
        for (c in now - front) event("chat_front", c)
        front = now
    }

    /** Whether this app's in front (someone's at the phone): TelemetryStore samples less often while it isn't. */
    fun inFront() = shown

        /** In front (MainActivity's onResume). */
    fun resumed() {
        shown = true
        LinkLog.front(true)
        PhoneErrors.watchMain(true)
        PhoneCounts.front(PhoneErrors.shownScreen())
        if (!counting) {
            counting = true
            main.postDelayed(::tellCounts, PhoneCounts.FLUSH_MS)
        }
        look()
    }

    /** Gone to the background (onPause). */
    fun paused() {
        shown = false
        LinkLog.front(false)
        PhoneErrors.watchMain(false)
        PhoneCounts.front(null)
        look()
    }

    /** Every PhoneCounts.FLUSH_MS: what this app counted since, told as a row (while telemetry's on). */
    private fun tellCounts() {
        main.postDelayed(::tellCounts, PhoneCounts.FLUSH_MS)
        val row = PhoneCounts.take() ?: return
        if (!TelemetryStore.on) return
        val msg = Msg.Telemetry(app = "phone", pid = Process.myPid(), commit = BuildConfig.COMMIT.take(12).ifEmpty { null },
            wire = WireConstants.VERSION).json().put("counters", row)
        Mesh.ask("phone", msg) { r -> if (r.optString("op") != "telemetry_kept") PhoneCounts.giveBack(row) }
    }

    /** A turn sent in a chat (Mesh.send). */
    fun sent(chat: Chat) {
        if (!TelemetryStore.on) return
        event("turn_sent", hostOf(chat.hostId) to chat.sid)
    }

    private fun event(kind: String, chat: Pair<String, String>, seconds: Double? = null, turn: String? = null,
                      model: String? = null, effort: String? = null, tokens: LongArray? = null) {
        if (chat.first.isEmpty() || chat.second.isEmpty()) return
        queue.add(Msg.TelemetryEvent(at = System.currentTimeMillis() / 1000.0, kind = kind, host = chat.first,
            session = chat.second, seconds = seconds?.let { Math.round(it * 1000) / 1000.0 }, turn = turn, model = model,
            effort = effort, tokensInput = tokens?.get(0), tokensCacheWrite = tokens?.get(1), tokensCacheRead = tokens?.get(2),
            tokensOut = tokens?.get(3)))
        if (queue.size > 1000) queue.subList(0, queue.size - 1000).clear()
        if (!sending) {
            sending = true
            main.post { tell() }
        }
    }

    private fun tell() {
        val events = ArrayList(queue)
        queue.clear()
        val errors = PhoneErrors.take()
        val links = LinkLog.take()
        if (events.isEmpty() && errors.isEmpty() && links.isEmpty()) {
            sending = false
            return
        }
        val msg = Msg.Telemetry(app = "phone", pid = Process.myPid(), events = events,
            commit = BuildConfig.COMMIT.take(12).ifEmpty { null }, wire = WireConstants.VERSION).json()
        if (errors.isNotEmpty()) msg.put("errors", org.json.JSONArray(errors))
        if (links.isNotEmpty()) msg.put("links", org.json.JSONArray(links))
        Mesh.ask("phone", msg) { r ->
            if (r.optString("op") != "telemetry_kept") { // (kept: told next time)
                queue.addAll(0, events)
                PhoneErrors.giveBack(errors)
                LinkLog.giveBack(links)
            }
            sending = false
            if (r.optString("op") == "telemetry_kept" && queue.isNotEmpty()) {
                sending = true
                main.post { tell() }
            }
        }
    }
}

private val APP_NAMES = linkedMapOf("host" to { Wording.Telemetry.hostProcess }, "baude" to { Wording.MeshVersions.baude },
    "record" to { Wording.MeshVersions.record }, "emission" to { Wording.MeshVersions.emission },
    "multiplex" to { Wording.Deps.multiplex }, "phone" to { Wording.MeshVersions.baude })
/** Each process's app's logo (schema/icons/baude's baude-app-<logo>-symbolic), as telemetryview.APP_LOGOS. */
private val APP_LOGOS = mapOf("host" to Adwaita.AppBaude, "baude" to Adwaita.AppBaude, "record" to Adwaita.AppRecord,
    "emission" to Adwaita.AppEmission, "multiplex" to Adwaita.AppMultiplex, "phone" to Adwaita.AppBaude)
private val PROFILED = listOf("host", "baude", "record")
private const val WEEKS = 53

private fun saidSize(n: Long?): String = formatBytes(n, ByteStyle.MEMORY)

private fun pressureSaid(s: Msg.TelemetrySample): String? =
    s.memoryPressure?.let { Wording.byKey["telemetry.pressure_$it"] ?: it }
        ?: s.memoryStall?.let { Wording.Telemetry.stalled(percent = String.format(Locale.ROOT, "%.1f", it.toDouble())) }

private fun tokens(n: Long) = fmtTokens(n)

private fun effortSaid(e: String?) = e?.let { Wording.byKey["mode_effort.effort_$it"] ?: it } ?: "–"

/** Each day's level in the grid, 0 to 4 (telemetryview.levels). */
private fun levels(days: List<Msg.TelemetryDay>): Map<String, Int> {
    val most = days.maxOfOrNull { it.tokens?.toLong() ?: 0L } ?: 0
    return days.associate { d ->
        val t = d.tokens?.toLong() ?: 0
        d.day.orEmpty() to if (t == 0L || most == 0L) 0 else minOf(4, 1 + (4 * t / (most + 1)).toInt())
    }
}

/** A year of tokens, a square a day, a column a week (Sunday at the top), today's the last (TokenGrid). */
@Composable
private fun TokenGrid(days: List<Msg.TelemetryDay>) {
    val c = LocalBaude.current
    val level = remember(days) { levels(days) }
    val today = LocalDate.now()
    val first = today.minusDays(((WEEKS - 1) * 7 + (today.dayOfWeek.value % 7)).toLong())
    Canvas(Modifier.fillMaxWidth().padding(12.dp).aspectRatio(WEEKS / 7.2f)) { // (as tall as its squares)
        val gap = 2.dp.toPx()
        val cell = minOf((size.width - (WEEKS - 1) * gap) / WEEKS, (size.height - 6 * gap) / 7)
        val left = (size.width - (WEEKS * cell + (WEEKS - 1) * gap)) / 2
        for (i in 0 until WEEKS * 7) {
            val d = first.plusDays(i.toLong())
            if (d.isAfter(today)) break
            val l = level[d.toString()] ?: 0
            val colour = if (l == 0) c.fg.copy(alpha = 0.08f) else c.accentBg.copy(alpha = listOf(0.25f, 0.45f, 0.7f, 1f)[l - 1])
            drawRoundRect(colour, Offset(left + i / 7 * (cell + gap), i % 7 * (cell + gap)), Size(cell, cell),
                CornerRadius(cell / 5))
        }
    }
}

/** usage's tokens, each kind apart, in the order they're shown (telemetryview.KINDS): input, cache writes, cache
 * reads, output, and older turns' input with their cache in it. */
private fun kinds(input: Long?, cacheWrite: Long?, cacheRead: Long?, output: Long?, inputWithCache: Long?) = listOf(
    Wording.Meta.input to (input ?: 0L), Wording.Telemetry.cacheWrite to (cacheWrite ?: 0L),
    Wording.Telemetry.cacheRead to (cacheRead ?: 0L), Wording.Meta.output to (output ?: 0L),
    Wording.Telemetry.inputWithCache to (inputWithCache ?: 0L))

/** A row each kind of token (telemetryview.token_rows), the older turns' only where there are some. */
private fun tokenRows(k: List<Pair<String, Long>>): List<@Composable () -> Unit> =
    k.filterIndexed { i, (_, n) -> i < 4 || n > 0 }.map { (name, n) -> valueRow(name, tokens(n)) }

/** A model's row (telemetryview.model_expander): its name, its slug on a long-press, its turns after it; tapped,
 * opened to its tokens, a row each kind, as Adw.ExpanderRow is. */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
private fun modelExpander(m: Msg.TelemetryModel, name: String, slug: String?): @Composable () -> Unit = {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var open by remember(m.model) { mutableStateOf(false) }
    Column {
        Box(Modifier.combinedClickable(onClick = { open = !open }, onLongClick = slug?.let { { showSlug(ctx, it) } })) {
            ActionRow(name, null, suffix = {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(Wording.Telemetry.turns(turns = m.turns?.toLong() ?: 0), style = Type.body, color = c.dim, maxLines = 1)
                    Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(16.dp.icon).rotate(if (open) 180f else 0f))
                }
            })
        }
        if (open) for (r in tokenRows(kinds(m.input?.toLong(), m.cacheWrite?.toLong(), m.cacheRead?.toLong(),
                m.output?.toLong(), m.inputWithCache?.toLong()))) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(c.rule))
            r()
        }
    }
}

private const val ERRORS_SHOWN = 20
private const val MEMORY_HISTORY_S = 600 // (what grew is over this long: telemetryview.PROCS_HISTORY_S)
private const val COUNTS_SHOWN = 10
private const val COUNTS_DAYS = 7
private val USED_KINDS = setOf("part", "menu", "screen")
private val TIMED_KINDS = setOf("part", "menu", "op", "callback")

/** A count's name as a row says it (telemetryview.count_title): a part's entity and part, else its name. */
private fun countTitle(c: Msg.TelemetryCount): String {
    val name = c.name.orEmpty()
    if (c.kind == "part" || c.kind == "menu") {
        if ("|copy:" in name) name.substringAfter("|copy:").let { key ->
            return name.substringBefore("|copy:") + " · " + (Wording.byKey[key] ?: key) }
        if ("/" in name) return name.substringBefore("/") + " · " + name.substringAfter("/")
    }
    return name
}

/** What picked a function for line profiling (telemetryview.picked_said): its own time, in the stretch its counts were
 * from where its pick says it. */
private fun pickedSaid(k: Msg.TelemetryPick): String {
    val secs = String.format(Locale.ROOT, "%.1f", k.seconds?.toDouble() ?: 0.0)
    val from = k.from?.toDouble()
    val to = k.to?.toDouble()
    return if (from != null && to != null) Wording.Telemetry.pickedWindow(seconds = secs, span = span(to - from), ago = ago(to.toLong()))
    else Wording.Telemetry.pickedBy(seconds = secs)
}

/** A count (telemetryview.count_row): its process's logo, its name, how many times (and a screen's time in front;
 * slow: its time each). */
@Composable
private fun CountRow(c: Msg.TelemetryCount, slow: Boolean) {
    val k = LocalBaude.current
    val n = c.count?.toLong() ?: 0L
    val secs = c.seconds?.toDouble() ?: 0.0
    val values = listOfNotNull(
        if (slow) Wording.Telemetry.averageMs(ms = String.format(Locale.ROOT, "%.1f", 1000 * secs / maxOf(1L, n)))
        else if (c.kind == "screen" && secs > 0) span(secs) else null,
        Wording.Telemetry.errorTimes(count = n))
    ActionRow(countTitle(c), null, titleLines = 3,
        prefix = { Icon(APP_LOGOS[c.app] ?: Adwaita.AppBaude, null, tint = k.fg, modifier = Modifier.size(16.dp.icon)) },
        suffix = { Text(values.joinToString("  "), style = Type.body, color = k.dim, maxLines = 2, textAlign = TextAlign.End,
            modifier = Modifier.widthIn(max = 72.dp)) })
}
private const val ERRORS_DAYS = 7
private const val LINKS_DAYS = 3 // (Connections: its apps' links' latest drops, failed tries and comebacks)
private const val LINKS_SHOWN = 20
private val LINK_SHOWN = setOf("down", "failed", "up") // (what the device did is in the rows, by their cause)

/** A link row (TelemetryLink) as Connections says it (telemetryview.link_said): (title, subtitle): what happened to
 * which host, and how it went (its place, how long it was up, the tries, what the device was doing, the error). */
internal fun linkSaid(r: Msg.TelemetryLink): Pair<String, String> {
    val name = r.name ?: r.host ?: "–"
    val title = if (r.kind == "up") Wording.Telemetry.linkUp(name = name, down = span(r.downSeconds?.toDouble() ?: 0.0))
    else if (r.kind == "down") Wording.Telemetry.linkDown(name = name, reason = r.reason ?: "–")
    else Wording.Telemetry.linkFailed(name = name, reason = r.reason ?: "–")
    val bits = listOf(r.place,
        r.upSeconds?.takeIf { r.kind == "down" }?.let { Wording.Telemetry.linkWasUp(span = span(it.toDouble())) },
        r.attempts?.toLong()?.takeIf { r.kind != "down" && it > 0 }?.let { Wording.Telemetry.linkTries(count = it) },
        r.cause, r.error?.take(80)?.ifEmpty { null })
    return title to bits.filterNotNull().joinToString(" · ")
}

/** Connections' rows (telemetryview.link_rows): the latest LINKS_SHOWN drops, failed tries and comebacks, the latest first. */
internal fun linkRows(rows: List<Msg.TelemetryLink>): List<Msg.TelemetryLink> =
    rows.asReversed().filter { it.kind in LINK_SHOWN }.take(LINKS_SHOWN)

/** A link row (telemetryview.link_row): its app's logo, what happened and how, how long ago. */
@Composable
private fun LinkRow(r: Msg.TelemetryLink) {
    val c = LocalBaude.current
    val (title, sub) = linkSaid(r)
    ActionRow(title, sub, titleLines = 2,
        prefix = { Icon(APP_LOGOS[r.app] ?: Adwaita.AppBaude, null, tint = c.fg, modifier = Modifier.size(16.dp.icon)) },
        suffix = { Text(ago(r.at?.toLong() ?: 0L), style = Type.body, color = c.dim, maxLines = 1) })
}

private fun whereSaid(screen: String?, part: String?) = listOfNotNull(screen, part).joinToString(" · ").ifEmpty { "–" }

/** An error (telemetryview.error_row): its process's logo, its type and message, how long ago it last happened and how
 * many times; tapped, opened to where it was raised, what was on screen, the user's last actions before it and the
 * code it ran, as Adw.ExpanderRow is. */
private fun errorExpander(e: Msg.TelemetryError): @Composable () -> Unit = {
    val c = LocalBaude.current
    var open by remember(e.fingerprint, e.app) { mutableStateOf(false) }
    val title = if (!e.message.isNullOrEmpty() && e.message != e.type) "${e.type}: ${e.message}" else e.type.orEmpty()
    Column {
        ActionRow(title, null, onClick = { open = !open },
            prefix = { Icon(APP_LOGOS[e.app] ?: Adwaita.AppBaude, null, tint = c.fg, modifier = Modifier.size(16.dp.icon)) },
            suffix = {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(ago(e.last?.toLong() ?: 0L), style = Type.body, color = c.dim, maxLines = 1)
                    Text(Wording.Telemetry.errorTimes(count = e.count?.toLong() ?: 1L), style = Type.body, color = c.dim, maxLines = 1)
                    Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(16.dp.icon).rotate(if (open) 180f else 0f))
                }
            })
        if (open) {
            val rows = ArrayList<@Composable () -> Unit>()
            e.file?.let { rows.add(valueRow(Wording.Telemetry.errorWhere, "$it:${e.line}" + (e.function?.let { f -> " $f" } ?: ""))) }
            if (e.wireOp != null) rows.add(valueRow(Wording.Telemetry.errorOp, e.wireOp + (e.code?.let { " · $it" } ?: "")))
            else e.code?.let { rows.add(valueRow(Wording.Telemetry.errorCode, it.toString())) }
            if (e.screen != null || e.part != null) rows.add(valueRow(Wording.Telemetry.errorScreen, whereSaid(e.screen, e.part)))
            for (k in e.crumbs.orEmpty().reversed()) rows.add(valueRow(Wording.byKey["telemetry.action_${k.action}"] ?: k.action.orEmpty(),
                whereSaid(k.screen, k.part ?: k.widget), ago = ago(k.at?.toLong() ?: 0L)))
            if (e.commit != null || e.wire != null) rows.add(valueRow(Wording.Telemetry.errorVersion,
                Wording.Telemetry.versionOf(commit = e.commit ?: "–", wire = e.wire?.toString() ?: "–")))
            if ((e.count?.toLong() ?: 1L) > 1) e.first?.let { rows.add(valueRow(Wording.Telemetry.errorFirst, ago(it.toLong()))) }
            for (r in rows) {
                Box(Modifier.fillMaxWidth().height(1.dp).background(c.rule))
                r()
            }
        }
    }
}

private fun valueRow(title: String, value: String?, slug: String? = null, ago: String? = null): @Composable () -> Unit = {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    Box(if (slug == null) Modifier else Modifier.pointerInput(slug) { detectTapGestures(onLongPress = { showSlug(ctx, slug) }) }) {
        ActionRow(title, null, suffix = {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                value?.let { Text(it, style = Type.body, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 170.dp)) }
                ago?.let { Text(it, style = Type.body, color = c.dim, maxLines = 1) }
            }
        })
    }
}

/** A size, a change in one too (telemetryview.said_bytes): kB under a MB. */
internal fun saidBytes(n: Long): String = formatBytes(n, ByteStyle.MEMORY, signed = true)

/** A process's Memory row's subtitle (telemetryview.memory_said): its memory (the phone's total PSS, else its
 * resident) and its Python objects, or the last trim level its phone asked for. */
internal fun memorySaid(p: MemorySnap.Shown): String {
    val size = saidSize(p.totals["pss_total"] ?: p.totals["rss"] ?: p.totals["footprint"])
    return when {
        p.objects != null -> Wording.Telemetry.memoryObjects(size = size, objects = MemorySnap.saidCount(p.objects))
        p.trim != null -> "$size · " + Wording.Telemetry.memoryTrim(level = p.trim.toString())
        else -> size
    }
}

/** A process's Memory rows, opened (telemetryview.memory_children): what grew most (or that nothing did), its lines
 * allocating, then its totals: (title, value) each, a null value the nothing-grew row's. */
internal fun memoryChildren(p: MemorySnap.Shown): List<Pair<String, String?>> =
    p.grew.map { (name, n, b) -> name to Wording.Telemetry.memoryGrew(count = MemorySnap.saidCount(n), size = saidBytes(b)) }
        .ifEmpty { listOf(Wording.Telemetry.nothingGrew to null) } +
        p.sites.map { it.where.orEmpty() to Wording.Telemetry.memoryGrew(count = MemorySnap.saidCount(it.countChange?.toLong() ?: 0),
            size = saidBytes(it.bytesChange?.toLong() ?: 0)) } +
        p.totals.map { (k, v) -> k to saidBytes(v).removePrefix("+") }

/** A process's Memory row (telemetryview.Page.took_memory's): its app's logo, its name and what memorySaid says;
 * tapped, opened to memoryChildren, as Adw.ExpanderRow is. */
private fun memoryExpander(p: MemorySnap.Shown, name: String): @Composable () -> Unit = {
    val c = LocalBaude.current
    var open by remember(p.app, p.pid) { mutableStateOf(false) }
    Column {
        ActionRow(name, memorySaid(p), onClick = { open = !open },
            prefix = { Icon(APP_LOGOS[p.app] ?: Adwaita.AppBaude, null, tint = c.fg, modifier = Modifier.size(16.dp.icon)) },
            suffix = { Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(16.dp.icon).rotate(if (open) 180f else 0f)) })
        if (open) for ((title, value) in memoryChildren(p)) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(c.rule))
            if (value == null) ActionRow(title, null) else valueRow(title, value)()
        }
    }
}

private val PROVIDER_NAMES = mapOf("mlx" to "MLX", "ollama" to "Ollama") // (baudelib.providers.NAMES)

/** A loaded local model's memory (telemetryview.local_size): with how much of it is in GPU memory where that's less. */
private fun localSize(m: Msg.TelemetryLocalModel): String {
    val size = saidSize(m.bytes?.toLong())
    val gpu = m.vram?.toLong()
    return if (gpu != null && m.bytes != null && gpu < m.bytes.toLong()) Wording.Telemetry.modelGpu(size = size, gpu = saidSize(gpu)) else size
}

/** A local model loaded on the host's machine (telemetryview.Page.took_local's): its name, its provider and how many
 * chats are on it, its memory after it; tapped, opened to its chats (opened at first if it has some), each with its
 * context and the cache it holds, as Adw.ExpanderRow is. */
private fun localExpander(m: Msg.TelemetryLocalModel): @Composable () -> Unit = {
    val c = LocalBaude.current
    val chats = m.chats.orEmpty()
    var open by remember(m.provider, m.model) { mutableStateOf(chats.isNotEmpty()) }
    Column {
        ActionRow(m.name ?: m.model.orEmpty(), Wording.Telemetry.modelChats(chats = chats.size.toLong(),
            provider = PROVIDER_NAMES[m.provider] ?: m.provider.orEmpty()), onClick = { open = !open },
            suffix = { Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(localSize(m), style = Type.body, color = c.fg, maxLines = 1)
                Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(16.dp.icon).rotate(if (open) 180f else 0f))
            } })
        if (open) for (chat in chats) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(c.rule))
            valueRow(chat.title ?: Wording.Common.untitled, Wording.Telemetry.chatCache(
                tokens = chat.tokens?.let { tokens(it.toLong()) } ?: "–", cache = saidSize(chat.cache?.toLong())))()
        }
    }
}

/** Processes as a table (telemetryview.proc_table, without its lines over time: no room on a phone): Process, PID, CPU
 * and Memory, a line each of numbered (each with its name, numbered where its app has several), busiest first by sort
 * ("cpu" or "rss"; CPU's and Memory's headings sort by theirs), its app's logo before its name; under a rule, a bold
 * Total, the processes' CPU and memory added up (one that gave none left out). */
@Composable
private fun ProcTable(numbered: List<Pair<Msg.TelemetryProc, String>>, sort: String, resort: (String) -> Unit) {
    val c = LocalBaude.current
    fun cpu(x: Double?) = Wording.Telemetry.cpuPercent(cpu = x?.let { String.format(Locale.ROOT, "%.1f", it) } ?: "–")
    val sorted = numbered.sortedBy { (p, _) -> -((if (sort == "cpu") p.cpu?.toDouble() else p.rss?.toDouble()) ?: -1.0) }
    val cpus = numbered.mapNotNull { it.first.cpu?.toDouble() }
    val rsses = numbered.mapNotNull { it.first.rss?.toLong() }
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    fun widest(style: TextStyle, texts: List<String>): Dp =
        with(density) { (texts.maxOfOrNull { measurer.measure(it, style, softWrap = false, maxLines = 1).size.width } ?: 0).toDp() }
    val icon = 12.dp.icon
    val pids = numbered.map { (p, _) -> p.pid?.toString() ?: "–" }
    val cpuTexts = numbered.map { cpu(it.first.cpu?.toDouble()) } + cpu(if (cpus.isEmpty()) null else cpus.sum())
    val rssTexts = numbered.map { saidSize(it.first.rss?.toLong()) } + saidSize(if (rsses.isEmpty()) null else rsses.sum())
    val pidW = maxOf(widest(Type.body, pids), widest(Type.folder, listOf(Wording.Telemetry.pid)))
    val cpuW = maxOf(widest(Type.bold, cpuTexts), widest(Type.folder, listOf(Wording.Telemetry.cpu)) + icon)
    val rssW = maxOf(widest(Type.bold, rssTexts), widest(Type.folder, listOf(Wording.BotMemory.title)) + icon)
    @Composable fun RowScope.Cell(text: String, w: Dp, bold: Boolean = false, dim: Boolean = false) =
        Text(text, style = if (bold) Type.bold else Type.body, color = if (dim) c.dim else c.fg, textAlign = TextAlign.End,
            maxLines = 1, softWrap = false, modifier = Modifier.width(w))
    @Composable fun RowScope.Head(text: String, w: Dp, key: String?) =
        Row(Modifier.width(w).then(if (key != null) Modifier.clickable { resort(key) } else Modifier),
            horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            Text(text, style = Type.folder, color = c.dim, maxLines = 1, softWrap = false)
            if (key == sort) Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(12.dp.icon))
        }
    val gap = Arrangement.spacedBy(8.dp)
    BoxedList(listOf(Unit), "") {
        BoxWithConstraints {
            val nameW = maxOf(maxWidth - 24.dp - pidW - cpuW - rssW - 24.dp, 72.dp)
            val tableW = nameW + pidW + cpuW + rssW + 24.dp
            val line = Modifier.width(tableW).heightIn(min = 36.dp)
            Column(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 8.dp)) {
                Row(line.padding(bottom = 4.dp), horizontalArrangement = gap, verticalAlignment = Alignment.CenterVertically) {
                    Text(Wording.Telemetry.process, style = Type.folder, color = c.dim, maxLines = 1, softWrap = false, modifier = Modifier.width(nameW))
                    Head(Wording.Telemetry.pid, pidW, null)
                    Head(Wording.Telemetry.cpu, cpuW, "cpu")
                    Head(Wording.BotMemory.title, rssW, "rss")
                }
                for ((p, name) in sorted) Row(line, horizontalArrangement = gap, verticalAlignment = Alignment.CenterVertically) {
                    Row(Modifier.width(nameW), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(APP_LOGOS[p.app] ?: Adwaita.AppBaude, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
                        Text(name, style = Type.body, color = c.fg, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
                    }
                    Cell(p.pid?.toString() ?: "–", pidW, dim = true)
                    Cell(cpu(p.cpu?.toDouble()), cpuW)
                    Cell(saidSize(p.rss?.toLong()), rssW)
                }
                Box(Modifier.width(tableW).padding(vertical = 4.dp).height(1.dp).background(c.rule))
                Row(line, horizontalArrangement = gap, verticalAlignment = Alignment.CenterVertically) {
                    Text(Wording.Telemetry.total, style = Type.bold, color = c.fg, maxLines = 1, softWrap = false, modifier = Modifier.width(nameW))
                    Spacer(Modifier.width(pidW))
                    Cell(cpu(if (cpus.isEmpty()) null else cpus.sum()), cpuW, bold = true)
                    Cell(saidSize(if (rsses.isEmpty()) null else rsses.sum()), rssW, bold = true)
                }
            }
        }
    }
}

/** Settings → Telemetry (telemetryview.Page), Settings' fourth page: the host picked beside New session (this phone's
 * own, if it's picked), Collect Telemetry, then what that host keeps: its tokens by day over a year with the most
 * used model and effort and each model's, its machine now, its processes now, and (a computer's) line profiling with
 * its top lines. */
@Composable
fun TelemetryPage() {
    val c = LocalBaude.current
    val hostId = picked() ?: "phone"
    var asked by remember { mutableStateOf(0) }
    var usage by remember(hostId, asked) { mutableStateOf<JSONObject?>(null) }
    var metrics by remember(hostId) { mutableStateOf<JSONObject?>(null) }
    var procsAt by remember(hostId) { mutableStateOf<Msg.TelemetrySample?>(null) }
    var procSort by remember { mutableStateOf("cpu") }
    var profiles by remember(hostId, asked) { mutableStateOf<JSONObject?>(null) }
    var errors by remember(hostId, asked) { mutableStateOf<JSONObject?>(null) }
    var counted by remember(hostId, asked) { mutableStateOf<JSONObject?>(null) }
    var links by remember(hostId, asked) { mutableStateOf<JSONObject?>(null) }
    var snaps by remember(hostId) { mutableStateOf<List<Msg.TelemetryMemory>>(emptyList()) } // (memory snapshots over
    // the last MEMORY_HISTORY_S, read on from the latest every 30 seconds)
    var deps by remember(hostId) { mutableStateOf<Msg.Dep?>(null) }
    var local by remember(hostId) { mutableStateOf<List<Msg.TelemetryLocalModel>?>(null) } // (the local models loaded
    // there now: none from a host that doesn't say, an older one)
    fun read(from: Double, what: String, limit: Int?, then: (JSONObject) -> Unit) =
        Mesh.ask(hostId, Msg.TelemetryRead(from = from, what = listOf(what), limit = limit).json(), then)
    LaunchedEffect(hostId, asked) {
        val now = System.currentTimeMillis() / 1000.0
        read(now - (WEEKS * 7 + 7) * 86400.0, "usage", null) { usage = it }
        read(now - 3600, "profiles", 500) { profiles = it }
        while (true) { // (its errors read again every 30 seconds, as the desktop's are)
            read(System.currentTimeMillis() / 1000.0 - ERRORS_DAYS * 86400.0, "errors", ERRORS_SHOWN) { errors = it }
            read(System.currentTimeMillis() / 1000.0 - COUNTS_DAYS * 86400.0, "counted", 2000) { counted = it }
            read(System.currentTimeMillis() / 1000.0 - LINKS_DAYS * 86400.0, "links", 2000) { links = it }
            delay(30_000)
        }
    }
    LaunchedEffect(hostId) {
        while (true) {
            val now = System.currentTimeMillis() / 1000.0
            read(maxOf(snaps.lastOrNull()?.at?.toDouble() ?: 0.0, now - MEMORY_HISTORY_S), "memory", 400) { r ->
                if (r.optString("op") == Op.TELEMETRY_READ) { // (a host that keeps none, an older one: none)
                    val seen = snaps.map { Triple(it.app, it.pid?.toLong(), it.at?.toDouble()) }.toSet()
                    val got = Msg.TelemetryReadReply.from(r).memory.orEmpty().filter { Triple(it.app, it.pid?.toLong(), it.at?.toDouble()) !in seen }
                    val since = System.currentTimeMillis() / 1000.0 - MEMORY_HISTORY_S
                    snaps = (snaps + got).filter { (it.at?.toDouble() ?: 0.0) >= since }.sortedBy { it.at?.toDouble() ?: 0.0 }
                }
            }
            delay(30_000)
        }
    }
    LaunchedEffect(hostId) {
        while (true) {
            val since = metrics?.let { Msg.TelemetryReadReply.from(it).metrics.orEmpty().lastOrNull()?.at?.toDouble() } ?: 0.0
            read(maxOf(since, System.currentTimeMillis() / 1000.0 - 150), "metrics", 60) { r -> // (the processes: from
                // the latest sample that has them, taken less often than the machine)
                val got = Msg.TelemetryReadReply.from(r).metrics.orEmpty()
                if (got.any { it.procs != null }) procsAt = got.last { it.procs != null }
                metrics = r
            }
            if (hostId != "phone") read(System.currentTimeMillis() / 1000.0, "local_models", null) { r ->
                if (r.optString("op") == Op.TELEMETRY_READ) Msg.TelemetryReadReply.from(r).localModels?.let { local = it }
            }
            delay(5_000)
        }
    }
    val replies = listOfNotNull(usage, metrics, profiles)
    val error = replies.firstOrNull { it.optString("op") == Op.ERROR }
    val state = replies.firstOrNull { it.optString("op") == Op.TELEMETRY_READ }?.let { Msg.TelemetryReadReply.from(it).state }
    fun set(msg: Msg.TelemetrySet) = Mesh.ask(hostId, msg.json()) { asked++ }
    val profiling = state?.on == true && state.lineProfiling == true
    LaunchedEffect(hostId, asked, profiling) { // (its top lines read again as often as they're taken, while it profiles)
        while (profiling) {
            delay(30_000)
            read(System.currentTimeMillis() / 1000.0 - 3600, "profiles", 500) { profiles = it }
        }
    }
    LaunchedEffect(hostId, state?.lineProfiler) {
        if (state != null && state.lineProfiler == false && hostId != "phone")
            Mesh.ask(hostId, Msg.Deps().json()) { r -> deps = Msg.DepsReply.from(r).deps?.firstOrNull { it.dep == "line_profiler" } }
    }
    Column(Modifier.fillMaxSize().background(c.frame).verticalScroll(rememberScrollState())) {
        BoxedList(listOf<@Composable () -> Unit>(
            valueRow(Wording.NewSession.host, Mesh.label(hostId)),
            { SwitchRow(Wording.Telemetry.collect, null, state?.on == true, enabled = state != null) { set(Msg.TelemetrySet(on = it)) } },
        ) + listOfNotNull<@Composable () -> Unit>(state?.machine?.let { on -> { // (the machine alone, each minute: #473)
            SwitchRow(Wording.Telemetry.sampleMachine, null, on) { set(Msg.TelemetrySet(machine = it)) }
        } }), "") { it() }
        if (error != null) {
            BoxedList(listOf(Msg.Error.from(error).said.orEmpty()), "") { ActionRow(it, null) }
            return@Column
        }
        val u = usage?.let { Msg.TelemetryReadReply.from(it).usage }
        if (u != null) {
            val models = models(hostId)
            fun named(v: String?) = modelName(v, models).orEmpty()
            Heading(Wording.Telemetry.tokensByDay)
            val days = u.days.orEmpty()
            BoxedList(listOfNotNull<@Composable () -> Unit>({ TokenGrid(days) },
                u.combos.orEmpty().firstOrNull()?.let { top -> valueRow(Wording.Telemetry.mostUsed,
                    Wording.Telemetry.modelEffort(model = named(top.model), effort = effortSaid(top.effort)),
                    top.model?.let { modelSlug(it, models) }) }) + tokenRows(kinds(days.sumOf { it.input?.toLong() ?: 0L },
                days.sumOf { it.cacheWrite?.toLong() ?: 0L }, days.sumOf { it.cacheRead?.toLong() ?: 0L },
                days.sumOf { it.output?.toLong() ?: 0L }, days.sumOf { it.inputWithCache?.toLong() ?: 0L })), "") { it() }
            if (u.models.orEmpty().isNotEmpty()) {
                Heading(Wording.Telemetry.models)
                BoxedList(u.models.orEmpty(), "") { m -> modelExpander(m, named(m.model), m.model?.let { modelSlug(it, models) })() }
            }
        }
        val machine = state?.on == true || state?.machine == true
        if (state != null && !machine) BoxedList(listOf(Wording.Telemetry.off), "") { ActionRow(it, null) }
        metrics?.takeIf { machine }?.let { Msg.TelemetryReadReply.from(it).metrics.orEmpty().lastOrNull() }?.let { s ->
            Heading(Wording.Telemetry.machine)
            val rows = ArrayList<@Composable () -> Unit>()
            s.load?.takeIf { it.isNotEmpty() }?.let { l ->
                rows.add(valueRow(Wording.Telemetry.load, l.joinToString(" · ") { String.format(Locale.ROOT, "%.2f", it.toDouble()) })) }
            s.memoryTotal?.let { t -> rows.add(valueRow(Wording.BotMemory.title,
                Wording.Telemetry.memoryOf(used = saidSize(s.memoryUsed?.toLong()), total = saidSize(t.toLong())))) }
            s.swapTotal?.takeIf { it.toLong() > 0 }?.let { t -> rows.add(valueRow(Wording.Telemetry.swap,
                Wording.Telemetry.memoryOf(used = saidSize(s.swapUsed?.toLong()), total = saidSize(t.toLong())))) }
            pressureSaid(s)?.let { rows.add(valueRow(Wording.Telemetry.memoryPressure, it)) }
            s.diskTotal?.let { t -> rows.add(valueRow(Wording.Telemetry.disk, // (its disk, reads and writes, battery: #549)
                Wording.Telemetry.memoryOf(used = saidSize(s.diskUsed?.toLong()), total = saidSize(t.toLong())))) }
            if (s.diskRead != null && s.diskWrite != null) rows.add(valueRow(Wording.Telemetry.diskActivity,
                Wording.Telemetry.diskRates(read = saidSize(s.diskRead.toLong()), written = saidSize(s.diskWrite.toLong()))))
            s.battery?.let { b -> rows.add(valueRow(Wording.Telemetry.battery,
                if (s.batteryCharging == true) Wording.Telemetry.batteryCharging(n = b.toLong()) else Wording.Telemetry.batteryLevel(n = b.toLong()))) }
            BoxedList(rows, "") { it() }
            local?.let { loaded -> // (Local Models, under Machine: #527)
                Heading(Wording.Telemetry.localModels)
                if (loaded.isEmpty()) BoxedList(listOf(Wording.Telemetry.noLocalModels), "") { ActionRow(it, null) }
                else BoxedList(loaded, "") { m -> localExpander(m)() }
            }
            val order = APP_NAMES.keys.toList()
            val procs = procsAt?.procs.orEmpty().filter { it.app in APP_NAMES }
                .sortedWith(compareBy({ order.indexOf(it.app) }, { it.pid?.toLong() ?: 0L }))
            if (procs.isNotEmpty()) {
                Heading(Wording.SidePanel.processes)
                val numbered = procs.mapIndexed { i, p ->
                    val same = procs.filter { it.app == p.app }
                    val name = APP_NAMES[p.app]?.invoke() ?: p.app.orEmpty()
                    p to if (same.size > 1) Wording.Telemetry.processN(name = name, n = procs.subList(0, i).count { it.app == p.app } + 1) else name
                }
                ProcTable(numbered, procSort) { procSort = it }
            }
        }
        usage?.takeIf { it.optString("op") == Op.TELEMETRY_READ }?.let { Msg.TelemetryReadReply.from(it).disk }?.let { d ->
            // (what Baude takes of the disk, BaudeInternal#620: its total, then its folders and the agents' transcripts,
            // the largest first, as the host measured them at most an hour ago; with telemetry on or off)
            Heading(Wording.Telemetry.baudeDisk)
            BoxedList(listOf<@Composable () -> Unit>(valueRow(Wording.Telemetry.total, saidSize(d.total?.toLong()), ago = d.at?.let { ago(it.toLong()) })) +
                d.parts.orEmpty().map { p -> valueRow(if (p.what == "transcripts") Wording.Telemetry.diskTranscripts else p.path.orEmpty(),
                    Wording.Telemetry.diskFiles(size = saidSize(p.bytes?.toLong()), n = p.files?.toLong() ?: 0L)) }, "") { it() }
        }
        val shown = if (state?.on == true) MemorySnap.byProcess(snaps) else emptyList()
        if (shown.isNotEmpty()) {
            Heading(Wording.BotMemory.title)
            val names = shown.mapIndexed { i, p ->
                val name = APP_NAMES[p.app]?.invoke() ?: p.app
                if (shown.count { it.app == p.app } > 1) Wording.Telemetry.processN(name = name, n = shown.subList(0, i).count { it.app == p.app } + 1)
                else name
            }
            BoxedList(listOfNotNull<@Composable () -> Unit>(state?.traceMemory?.let { tracing -> { // (a computer's: an
                // older host, or a phone, says nothing)
                SwitchRow(Wording.Telemetry.traceMemory, null, tracing, enabled = state.on == true) { set(Msg.TelemetrySet(traceMemory = it)) } } }) +
                shown.mapIndexed { i, p -> memoryExpander(p, names[i]) }, "") { it() }
        }
        counted?.takeIf { it.optString("op") == Op.TELEMETRY_READ }?.let { r ->
            val rows = Msg.TelemetryReadReply.from(r).counted.orEmpty()
            val used = rows.filter { it.kind in USED_KINDS && it.app != "host" && (it.count?.toLong() ?: 0L) > 0 }
                .sortedWith(compareBy({ -(it.count?.toLong() ?: 0L) }, { -(it.seconds?.toDouble() ?: 0.0) })).take(COUNTS_SHOWN)
            val slow = rows.filter { it.kind in TIMED_KINDS && (it.count?.toLong() ?: 0L) > 0 }
                .sortedBy { -(it.seconds?.toDouble() ?: 0.0) / (it.count?.toDouble() ?: 1.0) }.take(COUNTS_SHOWN)
            if (used.isNotEmpty()) {
                Heading(Wording.Telemetry.mostUsed)
                BoxedList(used, "") { CountRow(it, false) }
            }
            if (slow.isNotEmpty()) {
                Heading(Wording.Telemetry.slowest)
                BoxedList(slow, "") { CountRow(it, true) }
            }
        }
        errors?.takeIf { it.optString("op") == Op.TELEMETRY_READ }?.let { r ->
            val list = Msg.TelemetryReadReply.from(r).errors.orEmpty()
            Heading(Wording.Telemetry.errors)
            if (list.isEmpty()) BoxedList(listOf(Wording.Telemetry.noErrors), "") { ActionRow(it, null) }
            else BoxedList(list, "") { e -> errorExpander(e)() }
        }
        links?.takeIf { it.optString("op") == Op.TELEMETRY_READ }?.let { r -> // (a host that keeps none, an older one: none)
            val rows = linkRows(Msg.TelemetryReadReply.from(r).links.orEmpty())
            if (rows.isNotEmpty()) {
                Heading(Wording.Telemetry.links)
                BoxedList(rows, "") { LinkRow(it) }
            }
        }
        if (hostId != "phone" && state != null) Profiling(state, profiles, deps, { asked++ }) { set(it) }
    }
}

/** Line profiling of a computer's processes (telemetryview.Page.show_profiling): on or off (what each profiles is
 * Baude's own pick, or what telemetry_set named for it), each process's error, every process's top lines in the last
 * hour, each with its app's logo; line_profiler missing there, what installs it. */
@Composable
private fun Profiling(state: Msg.TelemetryState, profiles: JSONObject?, dep: Msg.Dep?, again: () -> Unit,
                      set: (Msg.TelemetrySet) -> Unit) {
    val c = LocalBaude.current
    if (state.lineProfiler != true) {
        if (dep != null && dep.present != true) Box(Modifier.fillMaxWidth().height(280.dp)) { // (as every feature without
            MissingDep(dep, Wording.Telemetry.lineProfiling) { again() }                // what it needs shows it)
        }
        return
    }
    fun logo(app: String?): @Composable () -> Unit =
        { Icon(APP_LOGOS[app] ?: Adwaita.AppBaude, null, tint = c.fg, modifier = Modifier.size(16.dp.icon)) }
    BoxedList(listOf<@Composable () -> Unit>(
        { SwitchRow(Wording.Telemetry.lineProfiling, null, state.on == true && state.lineProfiling == true,
            enabled = state.on == true) { set(Msg.TelemetrySet(lineProfiling = it)) } },
    ) + state.profiling.orEmpty().filter { it.app in PROFILED && !it.error.isNullOrEmpty() }.map { p ->
        { ActionRow(p.error.orEmpty(), null, prefix = logo(p.app)) } }, "") { it() }
    val lines = HashMap<Triple<String, String, Long>, Triple<Msg.TelemetryLine, Long, Double>>()
    val picks = HashMap<Triple<String, String, String>, Msg.TelemetryPick>()
    profiles?.let { Msg.TelemetryReadReply.from(it).profiles }.orEmpty().filter { it.app in PROFILED }.forEach { p ->
        for (k in p.picked.orEmpty()) { // (by its function's file and Class.method, as line_profiler says it)
            val fn = k.function.orEmpty()
            picks[Triple(p.app.orEmpty(), fn.substringBefore(":").replace('.', '/') + ".py", fn.substringAfter(":", ""))] = k
        }
        for (x in p.lines.orEmpty()) {
            val k = Triple(p.app.orEmpty(), x.file.orEmpty(), x.line?.toLong() ?: 0)
            val got = lines[k]
            lines[k] = Triple(x, (got?.second ?: 0) + (x.hits?.toLong() ?: 0), (got?.third ?: 0.0) + (x.seconds?.toDouble() ?: 0.0))
        }
    }
    val top = lines.entries.sortedByDescending { it.value.third }.take(10)
    if (top.isEmpty()) return
    Heading(Wording.Telemetry.topLines)
    BoxedList(top, "") { (k, v) ->
        val (x, _, seconds) = v
        Row(Modifier.fillMaxWidth().heightIn(min = 50.dp).padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            logo(k.first)()
            Column(Modifier.weight(1f)) {
                Text("${x.file.orEmpty().substringAfterLast('/')}:${x.line}  ${x.code ?: x.function.orEmpty()}", style = Type.mono,
                    color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                picks[Triple(k.first, x.file.orEmpty(), x.function.orEmpty())]?.let { // (aimed at by its counts: the
                    Text(pickedSaid(it), style = Type.caption, color = c.dim, maxLines = 2) } // desktop's tooltip)
            }
            Text(Wording.Time.seconds(seconds = String.format(Locale.ROOT, "%.3f", seconds)), style = Type.body,
                color = c.dim, maxLines = 1) // (a phone's width: its time alone, the hits left to the desktop's)
        }
    }
}
