package dev.baude.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first

private const val AHEAD = 12 // (rows: what's before a chat's first line is asked for with this many left above, a page of it more or less)
private const val KEYED_FAR = 100 // (rows: how far a LazyColumn looks for the row that was first in view, by its key)

/** What's before what's read of a transcript, read as its list (a chat's, or a subagent's) is scrolled up to it, and put
 * above it with what's on screen staying there. placed: the list is where it was opened to. */
@Composable
fun ReadsEarlier(chat: Chat, list: LazyListState, placed: Boolean) {
    val settled by androidx.compose.runtime.rememberUpdatedState(placed)
    LaunchedEffect(chat) { // (scrolled up near its first lines, its host up: what's before them read and put above, readEarlier)
        snapshotFlow {
            Mesh.tick.value
            val up = Mesh.conn(chat.hostId)?.state == "up"
            if (chat.loaded.value && settled && chat.earlier.value && up && list.firstVisibleItemIndex - earlierRows(chat) < AHEAD) chat.lines.size else -1
        }.collect { if (it >= 0) Mesh.readEarlier(chat) }
    }
    DisposableEffect(chat) { // (what's read before put above: what's on screen stays there)
        chat.prepended = prepended@{ n, had -> // (the first line in view where it was, under the spinner or not: earlierRows)
            val top = if (had) 1 else 0
            // (the list keeps it there by its key, a fling going on, where it's not moved far; asked to, a fling's cut short.
            // Its very first line's key may go: a call that's now in a run begun above it)
            if (list.firstVisibleItemIndex > top && n < KEYED_FAR) return@prepended
            val first = list.layoutInfo.visibleItemsInfo.firstOrNull { it.index >= top }
            if (first != null && (n > 0 || top != earlierRows(chat))) list.requestScrollToItem(first.index - top + earlierRows(chat) + n, -first.offset)
        }
        onDispose { chat.prepended = null }
    }
}

/** The row over a transcript's first line while there's more before it: a spinner as it's asked for, or asked again soon. */
@Composable
fun EarlierRow(chat: Chat) = Box(Modifier.fillMaxWidth().padding(vertical = 8.dp).height(16.dp), contentAlignment = Alignment.Center) {
    if (chat.readingEarlier) Spinner()
}

/** What a subagent said and did (page: Mesh.agentPage, its lines as shown): opened at its newest and kept there as it goes
 * on, till it's scrolled up. */
@Composable
fun AgentTalk(page: Chat, shown: List<Line>, modifier: Modifier = Modifier, view: (Call) -> Unit) {
    val list = remember(page) { LazyListState() }
    var placed by remember(page) { mutableStateOf(false) }
    var follow by remember(page) { mutableStateOf(true) }
    var settled by remember(page) { mutableStateOf(false) } // (opened a moment ago: new things glide in)
    var touched by remember(page) { mutableStateOf(false) } // (moved by the reader: a drag, or its fling)
    val reader = remember(page) { object : NestedScrollConnection {
        override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
            if (list.isScrollInProgress) touched = true // (the list's own, not a code block's scrolling inside it)
            return Offset.Zero
        }
    } }
    LaunchedEffect(page) { // (where the reader lets it rest decides)
        snapshotFlow { touched && !list.isScrollInProgress }.collect { rested ->
            if (!rested) return@collect
            touched = false
            follow = !list.canScrollForward
        }
    }
    LaunchedEffect(page) {
        snapshotFlow { page.loaded.value && list.layoutInfo.totalItemsCount > 0 }.first { it }
        withFrameNanos { }
        toEnd(list, glide = false)
        placed = true
        delay(1000)
        settled = true
    }
    LaunchedEffect(page) {
        while (true) {
            snapshotFlow { follow && placed && !touched && list.canScrollForward && !list.isScrollInProgress }.first { it }
            try {
                toEnd(list, glide = settled)
            } catch (e: CancellationException) { // (a glide cut off by another scroll: the next goes on)
                currentCoroutineContext().ensureActive()
            }
            withFrameNanos { }
        }
    }
    ReadsEarlier(page, list, placed)
    Box(modifier) {
        LazyColumn(Modifier.fillMaxSize().alpha(if (placed) 1f else 0f).nestedScroll(reader), state = list,
            contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (earlierRows(page) > 0) item(key = "earlier") { EarlierRow(page) }
            drawn(shown, page.calls, view = view) { Said(it) }
        }
        if (!placed) { // (being read: a spinner, if it takes a moment)
            var long by remember(page) { mutableStateOf(false) }
            LaunchedEffect(page) { delay(300); long = true }
            if (long) Box(Modifier.align(Alignment.Center)) { Spinner() }
        }
        if (placed && !follow) EndStrip(list, 12.dp, Modifier.align(Alignment.BottomCenter)) { follow = true }
    }
}
