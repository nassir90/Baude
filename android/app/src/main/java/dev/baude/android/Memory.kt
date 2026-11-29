package dev.baude.android

import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.unit.dp

/** A change from one text to another, by lines: the lines [from, to) of the first, made lines. */
data class Hunk(val from: Int, val to: Int, val lines: List<String>)

/** The changes from a to b, by line (the longest lines in common kept, as difflib's are). */
fun hunks(a: List<String>, b: List<String>): List<Hunk> {
    val n = a.size
    val m = b.size
    val l = Array(n + 1) { IntArray(m + 1) }
    for (i in n - 1 downTo 0) for (j in m - 1 downTo 0)
        l[i][j] = if (a[i] == b[j]) l[i + 1][j + 1] + 1 else maxOf(l[i + 1][j], l[i][j + 1])
    val out = ArrayList<Hunk>()
    var i = 0
    var j = 0
    var start: Pair<Int, Int>? = null
    fun close() {
        start?.let { (si, sj) -> out.add(Hunk(si, i, b.subList(sj, j).toList())) }
        start = null
    }
    while (i < n || j < m) {
        if (i < n && j < m && a[i] == b[j]) {
            close(); i++; j++
        } else {
            if (start == null) start = i to j
            if (j < m && (i == n || l[i][j + 1] >= l[i + 1][j])) j++ else i++
        }
    }
    close()
    return out
}

/** a's lines with the hunks given (of hunks(a, …)) made. */
fun applied(a: List<String>, made: List<Hunk>): List<String> {
    val out = ArrayList<String>()
    var at = 0
    for (h in made.sortedBy { it.from }) {
        out.addAll(a.subList(at, h.from))
        out.addAll(h.lines)
        at = h.to
    }
    out.addAll(a.subList(at, a.size))
    return out
}

/** ours and theirs, each changed from base, made one; null if they changed the same lines (as botmemory's merge). */
fun merge3(base: String, ours: String, theirs: String): String? {
    val b = base.split("\n")
    val mine = hunks(b, ours.split("\n"))
    val other = hunks(b, theirs.split("\n"))
    val all = ArrayList(mine)
    for (h in other) {
        val same = mine.firstOrNull { it == h }
        if (same != null) continue
        if (mine.any { o -> h.from < o.to && o.from < h.to || h.from == o.from && (h.from == h.to || o.from == o.to) }) return null
        all.add(h)
    }
    return applied(b, all).joinToString("\n")
}

private val UNREACHED = setOf("the server isn't there", "the server didn't answer", "the server's gone", "not connected",
    "the connection went")

/** Do two changes (of the same text) touch the same lines? One going in at another's edge (a line added just above
 * or below it) doesn't. */
private fun overlap(a: Hunk, b: Hunk) = a.from < b.to && b.from < a.to

/** A Bot's memory as this phone has it, kept while the app runs (whichever page is shown: a view model's part):
 * base, the Bot's text as its host last said it (what a save is merged against); seen, what you've accepted, with
 * your edits; text, what's saved, seen with the Bot's changes not yet accepted or rejected in it (botmemory's
 * written()). Saved 600 ms after a change, at once on leaving the page, and again a little later if it couldn't be. */
class MemoryState(val hostId: String, val sid: String) {
    var base by mutableStateOf<String?>(null)
    var seen by mutableStateOf("")
    var text by mutableStateOf("")
    var mtime: Long? = null
    var failed by mutableStateOf<String?>(null)  // (why it couldn't be read, or saved, last)
    var edits by mutableIntStateOf(0)            // (changes made here not saved yet: 0 when it's as saved)
    private var saving = false
    private var retrying = false // (a try again waiting: one at a time)
    private var wait = 5_000L

    val pending: List<Hunk> get() = hunks(seen.split("\n"), text.split("\n"))

    private fun took(r: Msg.MemoryReply) {
        base = r.text.orEmpty()
        text = base!!
        seen = r.seen ?: base!!
        mtime = r.mtime?.toLong()
        failed = null
    }

    /** Read from its host: as it is there, or (changed here meanwhile) the Bot's changes since merged into yours. */
    fun load() = Mesh.ask(hostId, Msg.Memory(session = sid).json()) { r ->
        if (r.optString("op") != Op.MEMORY) { failed = Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotMemory.noReason }; return@ask }
        val got = Msg.MemoryReply.from(r)
        if (edits == 0 || base == null) return@ask took(got)
        val theirs = got.text.orEmpty()
        if (theirs != base) text = merge3(base!!, text, theirs) ?: text
        base = theirs
        mtime = got.mtime?.toLong()
        failed = null
    }

    /** You've edited what you've seen: what's saved is your text with each of the Bot's changes still in it (one
     * is only ever gone once you reject it; you edit around them, never in them: the page has them apart). */
    fun edit(now: String) {
        text = editedText(seen, text, now)
        seen = now
        edits++
    }

    fun decide(index: Int, accept: Boolean, all: Boolean) {
        val changes = pending
        if (index !in changes.indices) return
        val (nextSeen, nextText) = decidedText(seen, text, changes, index, accept, all)
        seen = nextSeen
        text = nextText
        edits++
    }

    /** Saved now (if there's anything to save, and it isn't being saved): merged with what the Bot wrote since, if it
     * did; tried again a little later if it couldn't be. */
    fun save(tries: Int = 3, said: (String) -> Unit = {}) {
        if (edits == 0 || saving || base == null) return
        saving = true
        val n = edits
        val t = text
        val s = seen
        val msg = Msg.Memory(session = sid, text = t, seen = s).json()
        mtime?.let { msg.put("base_mtime", it) }
        Mesh.ask(hostId, msg) { r ->
            saving = false
            val no = Msg.Error.from(r) // (memory's refusal: the memory as the Bot left it, with it)
            when {
                r.optString("op") == Op.MEMORY -> {
                    val got = Msg.MemoryReply.from(r)
                    wait = 5_000L
                    base = got.text.orEmpty()
                    mtime = got.mtime?.toLong()
                    failed = null
                    if (edits == n) { took(got); edits = 0 } else save(said = said) // (changed meanwhile: that saved next)
                }
                no.text != null && tries > 0 -> { // (the Bot wrote it since: its change and yours made one)
                    val theirs = no.text
                    val merged = merge3(base ?: theirs, text, theirs)
                    if (merged == null) said(Wording.BotMemory.conflict)
                    text = merged ?: theirs
                    base = theirs
                    mtime = no.mtime?.toLong()
                    save(tries - 1, said)
                }
                else -> {
                    failed = no.said.orEmpty().ifBlank { Wording.BotMemory.noReason }
                    said(if (failed in UNREACHED) Wording.BotMemory.notSaved else Wording.BotMemory.couldntSave(why = failed.orEmpty()))
                    if (!retrying) { // (tried again, for as long as it isn't saved: one try waiting at a time)
                        retrying = true
                        val again = wait
                        wait = (wait * 2).coerceAtMost(60_000L)
                        Mesh.later(again) { retrying = false; save(said = said) }
                    }
                }
            }
        }
    }

    companion object {
        private val held = HashMap<String, MemoryState>()
        fun of(hostId: String, sid: String) = held.getOrPut("$hostId/$sid") { MemoryState(hostId, sid) }
    }
}

/** Edit the accepted text while keeping the bot's pending changes around the edits. */
fun editedText(seen: String, text: String, now: String): String {
    val a = seen.split("\n")
    val mine = hunks(a, now.split("\n"))
    val theirs = hunks(a, text.split("\n"))
    return if (mine.none { u -> theirs.any { overlap(u, it) } })
        applied(a, (mine + theirs).sortedWith(compareBy<Hunk>({ it.from },
            { if (it in mine && it.from == it.to) 0 else if (it.from == it.to) 1 else 2 }))).joinToString("\n")
    else merge3(seen, now, text) ?: text
}

fun decidedText(seen: String, text: String, changes: List<Hunk>, index: Int, accept: Boolean, all: Boolean): Pair<String, String> {
    if (all) return if (accept) text to text else seen to seen
    val a = seen.split("\n")
    return if (accept) applied(a, listOf(changes[index])).joinToString("\n") to text
    else seen to applied(a, changes.filterIndexed { i, _ -> i != index }).joinToString("\n")
}

@Composable
fun MemoryText(m: MemoryState) {
    val failed = m.failed
    val offline = failed?.let { if (it in UNREACHED) Wording.BotMemory.cantConnect else Wording.BotMemory.couldntLoad }
    if (m.base == null) {
        when {
            failed == null -> StatusPage(Adwaita.DocumentEdit, Wording.BotMemory.noMemory)
            failed in UNREACHED -> StatusPage(Adwaita.DocumentEdit, Wording.BotMemory.cantConnect.removeSuffix("."),
                Wording.BotMemory.shownWhenBack)
            else -> StatusPage(Adwaita.DocumentEdit, Wording.BotMemory.couldntLoad.removeSuffix("."), failed)
        }
        return
    }
    Column(Modifier.fillMaxSize()) {
        if (offline != null) GreyBanner(if (m.edits > 0) "$offline Your changes are saved once it's back."
            else Wording.BotMemory.lastSaved(said = offline))
        ReviewText(m, m.seen, m.text, enabled = failed == null, edit = m::edit, decide = m::decide)
    }
}

/** A doc and its pending changes. The same editor and review bar are used for Memory and the other Bot docs. */
@Composable
fun ReviewText(page: Any, seen: String, text: String, enabled: Boolean, status: String? = null,
               edit: (String) -> Unit, decide: (Int, Boolean, Boolean) -> Unit) {
    val c = LocalBaude.current
    val a = remember(seen) { seen.split("\n") }
    val pending = remember(a, text) { hunks(a, text.split("\n")) }
    val count = if (status != null) 1 else pending.size
    var editing by remember(page, status) { mutableStateOf(false) }
    var index by remember(page) { mutableIntStateOf(0) }
    val selected = index.coerceIn(0, (count - 1).coerceAtLeast(0))
    val scroll = remember(page) { androidx.compose.foundation.ScrollState(0) }
    val positions = remember(pending) { androidx.compose.runtime.mutableStateMapOf<Int, Int>() }
    val y = positions[selected]
    LaunchedEffect(selected, y, count) {
        if (!editing && y != null && count > 0) scroll.scrollTo(y.coerceIn(0, scroll.maxValue))
    }
    Column(Modifier.fillMaxSize().inside(c)) {
        if (status == null) Row(Modifier.fillMaxWidth().padding(horizontal = Gap.chatH, vertical = 4.dp),
            horizontalArrangement = Arrangement.End) {
            Button(if (editing) Wording.Common.done else Wording.BotMemory.edit, suggested = editing, enabled = enabled) {
                editing = !editing
            }
        }
        if (pending.isEmpty()) {
            val focus = remember { FocusRequester() }
            if (editing && enabled) {
                BasicTextField(seen, edit, textStyle = Type.body.copy(color = c.fg), cursorBrush = SolidColor(c.accentBg),
                    modifier = Modifier.weight(1f).fillMaxWidth().focusRequester(focus).verticalScroll(scroll)
                        .padding(horizontal = Gap.chatH, vertical = Gap.chatV))
                LaunchedEffect(Unit) { focus.requestFocus() }
            } else Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll)
                .then(if (enabled && status == null) Modifier.clickable(
                    interactionSource = remember { MutableInteractionSource() }, indication = null) { editing = true } else Modifier)
                .padding(horizontal = Gap.chatH, vertical = Gap.chatV)) { Prose(text) }
        } else Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll).padding(horizontal = Gap.chatH, vertical = Gap.chatV),
            verticalArrangement = Arrangement.spacedBy(4.dp)) {
            @Composable
            fun segment(from: Int, to: Int) {
                val part = a.subList(from, to).joinToString("\n")
                if (!editing || !enabled) {
                    if (from < to) Prose(part)
                } else BasicTextField(part, { now ->
                    val replacement = if (from == to && now.isEmpty()) emptyList() else now.split("\n")
                    edit((a.subList(0, from) + replacement + a.subList(to, a.size)).joinToString("\n"))
                }, textStyle = Type.body.copy(color = c.fg), cursorBrush = SolidColor(c.accentBg),
                    modifier = Modifier.fillMaxWidth().heightIn(min = if (from == to) 22.dp else 0.dp))
            }
            var at = 0
            for ((k, h) in pending.withIndex()) {
                segment(at, h.from)
                val marked = if (k == selected && status == null)
                    Modifier.background(c.accentBg.copy(alpha = Tokens.light.diff.currentAlpha.toFloat())) else Modifier
                Box(Modifier.fillMaxWidth().onGloballyPositioned { positions[k] = it.positionInParent().y.toInt() }
                    .then(marked)) {
                    MarkdownView(diffMarkdown(a.subList(h.from, h.to).joinToString("\n"), h.lines.joinToString("\n")), under = c.inside)
                }
                at = h.to
            }
            segment(at, a.size)
        }
        DocsReviewBar(count, selected, status, enabled, Triple(page, pending, selected), { delta ->
            editing = false
            index = (selected + delta + count) % count
        }) { accept, all ->
            index = if (selected + 1 == count) 0 else selected
            decide(selected, accept, all)
        }
    }
}
