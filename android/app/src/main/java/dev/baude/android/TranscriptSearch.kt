package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject
import java.time.Instant

/** A message found (client_core::transcript_search's Found): its chat on its host, the chat's name, when, whether you
 * said it, the text around the match and the matched characters in it ([start, end) in characters), its score. */
class FoundHit(val host: String, val sid: String, val title: String, val at: Double, val user: Boolean,
               val text: String, val marks: List<Pair<Int, Int>>, val score: Long)

/** Searching every chat's words (BaudeInternal#629; the desktop's ⌘⇧F, client_core::transcript_search, its wire ops
 * as they are: search_chats to each host's daemon, fuzzy, at once, the hits the best first, then the newest): what's
 * typed searched as typing pauses, a quick pass over the last two days shown first; the hosts asked, how far back
 * (since) and Bots only picked over it (the daemon's own filters). */
object TranscriptSearch {
    const val LIMIT = 60
    const val RECENT_S = 2 * 24 * 3600.0 // (the quick first pass: the chats written in these two days)

    /** How far back: the period's label and its seconds (null: any time). */
    val PERIODS: List<Pair<String, Double?>> get() = listOf(
        Wording.TranscriptSearch.anyTime to null,
        Wording.Sidebar.today to 86400.0,
        Wording.TranscriptSearch.week to 7 * 86400.0,
        Wording.TranscriptSearch.month to 30 * 86400.0,
    )

    /** The hosts that can be asked now: every one connected that searches chats (key, name). */
    fun hosts(): List<String> = Mesh.known("search_chats").filter { (id, _, up) -> up && id != "phone" }.map { it.first }

    /** query searched on hosts at once (fuzzy), messages since (an epoch; null: all), Bots' chats only if bots; done
     * with the hits, the best first then the newest, at most LIMIT: a host that hasn't answered in 4 s left out. */
    fun search(hosts: List<String>, query: String, since: Double?, bots: Boolean, done: (List<FoundHit>) -> Unit) {
        val q = query.trim()
        if (q.isEmpty() || hosts.isEmpty()) return done(emptyList())
        val got = mutableListOf<FoundHit>()
        var waiting = hosts.size
        var over = false
        fun finish() {
            if (over) return
            over = true
            done(got.sortedWith(compareByDescending<FoundHit> { it.score }.thenByDescending { it.at }).take(LIMIT))
        }
        for (h in hosts) {
            val msg = Msg.SearchChats(query = q, since = since, limit = LIMIT, fuzzy = true, bots = if (bots) true else null).json()
            Mesh.ask(h, msg) { r -> // (on the main thread: Mesh.ask answers there)
                if (over) return@ask
                if (r.optString("op") == Op.SEARCH_CHATS) r.optJSONArray("hits")?.let { a ->
                    for (i in 0 until a.length()) a.optJSONObject(i)?.let { got.add(hit(h, it)) }
                }
                if (--waiting == 0) finish()
            }
        }
        Mesh.later(4000) { finish() }
    }

    /** A character offset (the daemon's, in code points, as Rust counts them) as an index into text (UTF-16). */
    fun index(text: String, chars: Int): Int =
        runCatching { text.offsetByCodePoints(0, chars.coerceIn(0, text.codePointCount(0, text.length))) }.getOrDefault(text.length)

    private fun hit(host: String, o: JSONObject): FoundHit {
        val at = o.optString("at").takeIf { it.isNotEmpty() && it != "null" }
            ?.let { runCatching { java.time.OffsetDateTime.parse(it).toEpochSecond().toDouble() }.getOrNull()
                ?: runCatching { Instant.parse(it).epochSecond.toDouble() }.getOrNull() } ?: 0.0
        val marks = o.optJSONArray("marks")?.let { a ->
            (0 until a.length()).mapNotNull { i -> a.optJSONArray(i)?.let { it.optInt(0) to it.optInt(1) } }
        }.orEmpty()
        val title = o.optString("bot").ifEmpty { o.optString("title").takeIf { it != "null" }.orEmpty() }
            .ifEmpty { Wording.Sidebar.newSession }
        return FoundHit(host, o.optString("session"), title, at, o.optString("who") == "user", o.optString("text"),
            marks, o.optLong("score", 0))
    }

    /** What the found chat's find bar looks for (client_core's find_words): the query if the text has it as typed,
     * else the longest run of letters the fuzzy match picked out. */
    fun findWords(hit: FoundHit, query: String): String {
        val q = query.trim()
        if (hit.text.lowercase().contains(q.lowercase())) return q
        return hit.marks.maxByOrNull { it.second - it.first }
            ?.let { (a, b) -> hit.text.substring(index(hit.text, a), maxOf(index(hit.text, a), index(hit.text, b))) }
            ?.takeIf { it.isNotBlank() } ?: q
    }
}

/** The search's screen (the desktop's ⌘⇧F dialog, its rows as GPUI's): its search, the filters over the hits (the hosts
 * asked, how far back, Bots only), how many, and the hits: each its host's pill, its chat, You if you said it, how long
 * ago, and the text around the match, its matches shaded as every find is; one tapped opens its chat with the words
 * found in its find bar. */
@Composable
fun TranscriptSearchScreen(start: String, back: () -> Unit, open: (String, String) -> Unit) {
    val c = LocalBaude.current
    androidx.activity.compose.BackHandler(onBack = back)
    var query by remember { mutableStateOf(start) }
    var picked by remember { mutableStateOf<Set<String>>(emptySet()) } // (none: every host)
    var period by remember { mutableStateOf(0) }
    var bots by remember { mutableStateOf(false) }
    var hits by remember { mutableStateOf<List<FoundHit>>(emptyList()) }
    var searching by remember { mutableStateOf(false) }
    var asked by remember { mutableStateOf("") }
    var run by remember { mutableStateOf(0) } // (each search numbered: an older one's answers, come late, dropped)
    Mesh.tick.value
    val all = TranscriptSearch.hosts()
    val hosts = if (picked.isEmpty()) all else all.filter { it in picked }
    // (as typing pauses: the quick pass over the chats in use shown, then all of it)
    LaunchedEffect(query, picked, period, bots, all.size) {
        delay(120)
        val q = query.trim()
        val mine = ++run
        if (q.isEmpty()) { hits = emptyList(); searching = false; asked = ""; return@LaunchedEffect }
        searching = true
        val now = System.currentTimeMillis() / 1000.0
        val since = TranscriptSearch.PERIODS[period].second?.let { now - it }
        var full = false
        // (the quick pass over the chats in use, unless the period's no longer than it: then it'd be the full one)
        if (since == null || since < now - TranscriptSearch.RECENT_S)
            TranscriptSearch.search(hosts, q, now - TranscriptSearch.RECENT_S, bots) { found ->
                if (mine == run && !full && found.isNotEmpty()) hits = found
            }
        TranscriptSearch.search(hosts, q, since, bots) { found ->
            if (mine != run) return@search
            full = true; hits = found; searching = false; asked = q
        }
    }
    Column(Modifier.fillMaxSize().background(c.frame).imePadding().navigationBarsPadding()) {
        Bar(Wording.TranscriptSearch.title, start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) })
        Column(Modifier.padding(horizontal = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            SearchField(query, { query = it }, Wording.TranscriptSearch.placeholder, Modifier.fillMaxWidth(), focus = true)
            // (the filters: the hosts asked, how far back, Bots only: pills, as the desktop's filters are)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                var hostList by remember { mutableStateOf(false) }
                Box {
                    FilterPill(if (picked.isEmpty()) Wording.Subscriptions.allHosts else hosts.joinToString(", ") { Mesh.label(it) },
                        on = picked.isNotEmpty()) { hostList = true }
                    Popover(hostList, { hostList = false }) {
                        HostList(all.map { hostItem(it) }, picked, several = true) { h, more ->
                            val next = pickHost(picked, h, more)
                            picked = if (next.containsAll(all)) emptySet() else next
                            if (!more) hostList = false
                        }
                    }
                }
                var periods by remember { mutableStateOf(false) }
                Box {
                    FilterPill(TranscriptSearch.PERIODS[period].first, on = period != 0) { periods = true }
                    Popover(periods, { periods = false }, ticks = Ticks.END) {
                        TranscriptSearch.PERIODS.forEachIndexed { i, (label, _) ->
                            MenuChoice(label, i == period) { period = i; periods = false }
                        }
                    }
                }
                FilterPill(Wording.TranscriptSearch.bots, on = bots, menu = false) { bots = !bots }
            }
            val count = when {
                query.isBlank() -> ""
                searching || asked != query.trim() -> Wording.TranscriptSearch.searching
                hits.isEmpty() -> Wording.Meta.nothingFound
                else -> Wording.Meta.found(n = hits.size)
            }
            if (count.isNotEmpty()) Text(count, style = Type.caption, color = c.dim, modifier = Modifier.padding(start = 4.dp))
        }
        LazyColumn(Modifier.fillMaxSize().padding(horizontal = 6.dp, vertical = 4.dp)) {
            itemsIndexed(hits, key = { _, h -> "${h.host}/${h.sid}/${h.at}/${h.text.hashCode()}" }) { _, hit ->
                FoundRow(hit) {
                    val key = "${hit.host}/${hit.sid}"
                    Find.query[key] = TranscriptSearch.findWords(hit, query)
                    Find.open[key] = true
                    open(hit.host, hit.sid)
                }
            }
        }
    }
}

/** A filter of the search's: a rounded pill, lit while it narrows what's found. */
@Composable
private fun FilterPill(label: String, on: Boolean, menu: Boolean = true, onClick: () -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.clip(RoundedCornerShape(8.dp)).background(if (on) c.accentBg.copy(alpha = 0.18f) else c.fg.copy(alpha = 0.08f))
        .clickable(onClick = onClick).padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, style = Type.caption, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(end = 2.dp).widthIn(max = 160.dp))
        if (menu) Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(12.dp.icon)) // (a toggle: none)
    }
}

/** A hit's row (GPUI's): its host's pill, its chat · You · how long ago, then the text around the match, three lines,
 * its matches shaded (found.match). */
@Composable
private fun FoundRow(hit: FoundHit, onClick: () -> Unit) {
    val c = LocalBaude.current
    val shade = if (c.dark) Tokens.dark.found.match else Tokens.light.found.match
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(6.dp)).clickable(onClick = onClick).padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            HostTag(Mesh.label(hit.host), c.dim)
            val head = listOfNotNull(hit.title, Wording.TranscriptSearch.you.takeIf { hit.user },
                hit.at.takeIf { it > 0 }?.let { ago(it.toLong()) }).joinToString(" · ")
            Text(head, style = Type.caption, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        val text = hit.text.replace('\n', ' ').replace('\r', ' ')
        val shown: AnnotatedString = buildAnnotatedString {
            append(text)
            for ((a, b) in hit.marks) { // (characters: as UTF-16 indices, a character outside the BMP two of them)
                val from = TranscriptSearch.index(text, a)
                val to = TranscriptSearch.index(text, b)
                if (from < to) addStyle(SpanStyle(background = shade), from, to)
            }
        }
        Text(shown, style = Type.body, color = c.fg, maxLines = 3, overflow = TextOverflow.Ellipsis)
    }
}
