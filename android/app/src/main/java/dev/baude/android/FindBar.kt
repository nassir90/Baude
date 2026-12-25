package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp

/** Find in a chat: its bar over the transcript, shown by a chat's ⋮ menu; its matches shaded. */
object Find {
    val open = mutableStateMapOf<String, Boolean>()
    val query = mutableStateMapOf<String, String>()
    val at = mutableStateMapOf<String, Int>()
    const val MOST = 2000

    fun key(chat: Chat) = "${chat.hostId}/${chat.sid}"
}

/** What's being found in the chat drawn (empty: nothing), the line that has the match stepped to, and the line being
 * drawn. */
val LocalFind = compositionLocalOf { "" }
val LocalFindCurrent = compositionLocalOf<Line?> { null }
val LocalFindLine = compositionLocalOf<Line?> { null }

/** Where a match is: the line it's in, and which of its matches it is. */
class Match(val line: Line, val lineIndex: Int, val nth: Int)

/** The texts a line's drawn as, if any may have the query (q: a reply that hasn't it at all isn't read as markdown). */
private fun texts(chat: Chat, line: Line, q: String, place: ChatPlace?): List<String> = when (line.kind) {
    "you", "bot" -> shownOf(line, line.uuid?.let { chat.senders[it] }.takeIf { line.kind == "you" })
        .takeIf { it.contains(q, ignoreCase = true) }?.let { drawnWords(it, place) }.orEmpty()
    "note", "error" -> listOf(line.text)
    "gitnote" -> listOf(runCatching { org.json.JSONObject(line.text).optString("text") }.getOrDefault(""))
    "call" -> chat.calls.byId[line.text]?.let { call ->
        (if (call.inputOpen) listOf(call.input.toString()) else emptyList()) + (if (call.outputOpen) call.outputs.map { it.text } else emptyList())
    }.orEmpty()
    else -> emptyList()
}

/** Every place the query is, in the order it stands (any case), at most MOST. */
fun findMatches(chat: Chat, query: String, place: ChatPlace?): List<Match> {
    if (query.isBlank()) return emptyList()
    val out = ArrayList<Match>()
    for ((i, line) in chat.lines.withIndex()) {
        var nth = 0
        for (t in texts(chat, line, query, place)) for (at in placesOf(query, t)) {
            if (out.size == Find.MOST) return out
            out.add(Match(line, i, nth++))
        }
    }
    return out
}

/** Where a query starts in a text, any case, one after another. */
private fun placesOf(query: String, text: String) = generateSequence(text.indexOf(query, ignoreCase = true)) {
    text.indexOf(query, it + query.length, ignoreCase = true) }.takeWhile { it >= 0 }

/** The rows a chat's list has before its lines: the spinner, while there's more before them to read (Mesh.readEarlier). */
fun earlierRows(chat: Chat): Int = if (chat.earlier.value) 1 else 0

/** The list item a line is drawn in (drawn: a run of calls is one). */
fun itemIndex(chat: Chat, lineIndex: Int): Int {
    var items = 0
    eachItem(chat.lines, chat.calls) { from, _ -> if (from > lineIndex) return items - 1 else items++ }
    return items - 1
}

/** One text drawn in the line stepped to: where its matches start in it (each length long), and where it's drawn. */
class FindSpot(val starts: List<Int>, private val length: Int) {
    val requester = BringIntoViewRequester()
    var layout: TextLayoutResult? = null
    var at: LayoutCoordinates? = null

    /** The ith match in the text's own place: all of it, or what's on its first line. */
    fun box(i: Int): Rect? {
        val l = layout ?: return null
        val from = starts[i].coerceAtMost(l.layoutInput.text.length - 1)
        val to = (from + length).coerceAtMost(l.getLineEnd(l.getLineForOffset(from))).coerceAtLeast(from + 1)
        return l.getPathForRange(from, to.coerceAtMost(l.layoutInput.text.length)).getBounds()
    }
}

/** The texts drawn in the line stepped to that have what's being found, and the match that's stepped to. */
class FindSpots {
    val spots = ArrayList<FindSpot>()
    var current by mutableStateOf<Pair<FindSpot, Int>?>(null) // (its text, and which of that text's)
    var view: LayoutCoordinates? = null // (the conversation's place)
    var bringing = false // (it's scrolled by bring, not by the reader)
        private set

    /** The line's nth match made the current one, once it's drawn: is it? */
    suspend fun mark(nth: Int, rtl: Boolean): Boolean {
        repeat(FRAMES) {
            withFrameNanos { }
            val drawn = spots.filter { it.layout != null && it.at?.isAttached == true }
                .map { it to generateSequence(it.at) { at -> at.parentCoordinates }.toList().asReversed() }
                .sortedWith { a, b -> asRead(a.second, b.second, rtl) }.map { it.first }
            if (drawn.isEmpty()) return@repeat
            // (a tool's input is searched as it's sent, and drawn in its own way: the last there is, if fewer are)
            current = drawn.flatMap { s -> s.starts.indices.map { s to it } }.let { it[nth.coerceAtMost(it.size - 1)] }
            return true
        }
        return false
    }

    /** The current match scrolled into view: in what scrolls inside its message (a code block), then the chat, clear of
     * what's covered at its top and of the fade at its foot. */
    suspend fun bring(list: LazyListState, covered: Float) {
        val (spot, i) = current ?: return
        val box = spot.box(i) ?: return
        bringing = true
        try {
            spot.requester.bringIntoView(box)
        } finally {
            bringing = false
        }
        withFrameNanos { }
        val port = view?.takeIf { it.isAttached } ?: return
        val y = (spot.at?.takeIf { it.isAttached } ?: return).positionInRoot().y - port.positionInRoot().y
        val from = covered + box.height
        val to = port.size.height - box.height * 3
        val by = if (y + box.top < from) y + box.top - from else (y + box.bottom - to).coerceIn(0f, maxOf(0f, y + box.top - from))
        if (by != 0f) list.animateScrollBy(by)
    }

    private companion object {
        /** Which of two texts is read first, each by all it's drawn in, outermost first: by where the two parts of the
         * message they're in stand. (Not by where the texts are: a code block scrolled inside itself has its text far
         * above what's before it.) */
        fun asRead(a: List<LayoutCoordinates>, b: List<LayoutCoordinates>, rtl: Boolean): Int {
            val apart = a.zip(b).indexOfFirst { (x, y) -> x != y }
            if (apart < 1) return 0
            val (p, q) = listOf(a, b).map { a[apart - 1].localPositionOf(it[apart], Offset.Zero) }
            return if (p.y != q.y) p.y.compareTo(q.y) else if (rtl) q.x.compareTo(p.x) else p.x.compareTo(q.x)
        }

        const val FRAMES = 5
    }
}

val LocalFindSpots = compositionLocalOf<FindSpots?> { null }

/** Is what's drawn the line that has the match stepped to? */
@Composable
fun steppedTo() = LocalFindCurrent.current.let { it != null && it === LocalFindLine.current }

/** A text drawn with what's being found in it shaded, the match stepped to more: draw, with it so, what's put on it
 * (inside any padding) and what's told its layout. */
@Composable
fun Found(text: AnnotatedString, draw: @Composable (AnnotatedString, Modifier, (TextLayoutResult) -> Unit) -> Unit) {
    val q = LocalFind.current
    val starts = remember(q, text) { if (q.isBlank()) emptyList() else placesOf(q, text.text).toList() }
    val here = steppedTo()
    val spots = LocalFindSpots.current?.takeIf { starts.isNotEmpty() && here }
    val spot = remember(starts) { FindSpot(starts, q.length) }
    DisposableEffect(spots, spot) {
        spots?.spots?.add(spot)
        onDispose { spots?.spots?.remove(spot) }
    }
    val accent = LocalBaude.current.accent
    val current = spots?.current?.takeIf { it.first === spot }?.second
    val shaded = remember(text, starts, current, accent) {
        if (starts.isEmpty()) text else AnnotatedString.Builder(text).apply {
            starts.forEachIndexed { i, at -> addStyle(SpanStyle(background = accent.copy(alpha = if (i == current) 0.5f else 0.25f)), at, at + q.length) }
        }.toAnnotatedString()
    }
    draw(shaded, if (spots == null) Modifier else Modifier.bringIntoViewRequester(spot.requester).onGloballyPositioned { spot.at = it }) { spot.layout = it }
}

/** The bar: a field, how many and which, previous and next, and close. */
@Composable
fun FindBar(chat: Chat, matches: List<Match>, modifier: Modifier = Modifier) {
    val c = LocalBaude.current
    val key = Find.key(chat)
    val q = Find.query[key].orEmpty()
    val at = (Find.at[key] ?: 0).coerceIn(0, maxOf(0, matches.size - 1))
    val focus = remember { FocusRequester() }
    var field by remember { mutableStateOf(TextFieldValue(q, TextRange(0, q.length))) } // (opened: its text selected)
    if (field.text != q) field = TextFieldValue(q, TextRange(q.length))
    LaunchedEffect(Unit) { focus.requestFocus() }
    fun step(d: Int) { if (matches.isNotEmpty()) Find.at[key] = (at + d + matches.size) % matches.size }
    fun close() { Find.open[key] = false }
    androidx.activity.compose.BackHandler { close() }
    Row(modifier.fillMaxWidth().background(c.frame).padding(6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).background(c.fg.copy(alpha = 0.08f), androidx.compose.foundation.shape.RoundedCornerShape(8.dp))
            .padding(horizontal = 10.dp, vertical = 8.dp)) {
            if (q.isEmpty()) Text(Wording.Find.placeholder, style = Type.body, color = c.dim)
            BasicTextField(field, { now ->
                field = now
                if (now.text != Find.query[key].orEmpty()) { Find.query[key] = now.text; Find.at[key] = 0 }
            }, singleLine = true, textStyle = Type.body.copy(color = c.fg),
                cursorBrush = SolidColor(c.accentBg), keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { step(1) }),
                modifier = Modifier.fillMaxWidth().focusRequester(focus).onPreviewKeyEvent { e ->
                    if (e.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                    when (e.key) {
                        Key.Enter -> { step(if (e.isShiftPressed) -1 else 1); true }
                        Key.Escape -> { close(); true }
                        else -> false
                    }
                })
        }
        val count = when {
            q.isBlank() -> ""
            matches.isEmpty() -> Wording.Find.noMatches
            matches.size >= Find.MOST -> Wording.Find.matchOfMore(at = at + 1, total = matches.size)
            else -> Wording.Find.matchOf(at = at + 1, total = matches.size)
        }
        Text(count, style = Type.caption, color = c.dim, maxLines = 1)
        IconButton(Adwaita.GoUp, Wording.Find.previous) { step(-1) }
        IconButton(Adwaita.GoDown, Wording.Find.next) { step(1) }
        IconButton(Adwaita.WindowClose, Wording.Images.close) { close() }
    }
}
