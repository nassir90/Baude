package dev.baude.android

import android.content.res.Configuration
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp

/** The phone's screen in two panes (GPUI's panes, on a phone: two at most): the screen that's up, and another under it
 * (beside it, turned) — a host's terminal, or the open chat or one of its pages (its browser, files, git…). Split by
 * Meta's panes tool or a chat's ☰ → Split; the rule between them dragged to share the room, its ⇅ swaps them and its
 * ✕ closes the other. The phone keeps one chat open at a time (Mesh.open), so the other pane can't be another chat. */
object Panes {
    /** The other pane's screen: ["terminal", host], ["chat", host, sid] or ["chat", host, sid, page]; null: one pane. */
    val second = mutableStateOf<List<String>?>(null)
    /** The first pane's share of the room (0.2–0.8). */
    val share = mutableFloatStateOf(0.5f)
    /** The screen that's up, as MainActivity has it, and its way to another (for swap): set by MainActivity. */
    var main: () -> List<String> = { listOf("contacts") }
    var setMain: (List<String>) -> Unit = {}

    /** Why route can't go in the other pane, or null if it can. */
    fun refused(route: List<String>): String? {
        val now = main()
        return when {
            route.isEmpty() || route[0] !in setOf("terminal", "chat") -> Wording.Panes.only
            route[0] == "terminal" && route.size < 2 -> Wording.Panes.only
            route[0] == "chat" && route.size < 3 -> Wording.Panes.only
            route[0] == "chat" && now[0] == "chat" && (now[1] != route[1] || now[2] != route[2]) -> Wording.Panes.oneChat
            else -> null
        }
    }

    fun split(route: List<String>): String? = refused(route) ?: run { second.value = route; null }

    fun close() { second.value = null }

    /** The panes swapped: the other one's screen up top (first), the first's in the other. Home or another screen that
     * can't be in the other pane: refused. */
    fun swap(): String? {
        val other = second.value ?: return Wording.Panes.none
        val now = main()
        if (now[0] !in setOf("terminal", "chat")) return Wording.Panes.only
        setMain(other)
        second.value = now
        return null
    }

    /** The screen that's up left (main: where it goes now): the other pane closed if it showed that chat. */
    fun left(from: List<String>, to: List<String>) {
        val o = second.value ?: return
        if (from[0] == "chat" && o[0] == "chat" && (to[0] != "chat" || to[1] != o[1] || to[2] != o[2])) close()
    }

    /** What Meta's panes tool lists. */
    fun describe(): String {
        val o = second.value ?: return "one pane: " + main().joinToString(" ")
        return "two panes, ${(share.floatValue * 100).toInt()}% / ${100 - (share.floatValue * 100).toInt()}%: " +
            "first: " + main().joinToString(" ") + "; second: " + o.joinToString(" ")
    }
}

/** The screen up (main), with the other pane (second: its screen drawn by other) under it, or beside it turned. */
@Composable
fun PaneFrame(main: @Composable () -> Unit, other: @Composable (List<String>) -> Unit) {
    val o = Panes.second.value
    if (o == null) { main(); return }
    val c = LocalBaude.current
    val wide = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    var room by remember { mutableIntStateOf(1) } // (px: the frame's height, or width turned)
    val share = Panes.share.floatValue
    val rule = @Composable {
        // (the rule between: dragged, the room shared; ⇅ swaps, ✕ closes the other)
        val drag = rememberDraggableState { d -> Panes.share.floatValue = (Panes.share.floatValue + d / room).coerceIn(0.2f, 0.8f) }
        val m = Modifier.background(c.frame).draggable(drag, if (wide) Orientation.Horizontal else Orientation.Vertical)
        if (wide) Column(m.fillMaxHeight().width(28.dp), verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally) {
            IconButton(Adwaita.ViewRefresh, Wording.Panes.swap, side = 24.dp) { Panes.swap()?.let { toast(it) } }
            Box(Modifier.width(4.dp).height(36.dp).clip(RoundedCornerShape(2.dp)).background(c.dim.copy(alpha = 0.4f)))
            IconButton(Adwaita.WindowClose, Wording.Panes.close, side = 24.dp) { Panes.close() }
        } else Row(m.fillMaxWidth().height(28.dp), horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically) {
            IconButton(Adwaita.ViewRefresh, Wording.Panes.swap, side = 24.dp) { Panes.swap()?.let { toast(it) } }
            Box(Modifier.width(36.dp).height(4.dp).clip(RoundedCornerShape(2.dp)).background(c.dim.copy(alpha = 0.4f)))
            IconButton(Adwaita.WindowClose, Wording.Panes.close, side = 24.dp) { Panes.close() }
        }
    }
    if (wide) Row(Modifier.fillMaxSize().onSizeChanged { room = it.width.coerceAtLeast(1) }) {
        Box(Modifier.weight(share).fillMaxHeight()) { main() }
        rule()
        Box(Modifier.weight(1f - share).fillMaxHeight()) { other(o) }
    } else Column(Modifier.fillMaxSize().onSizeChanged { room = it.height.coerceAtLeast(1) }) {
        Box(Modifier.weight(share).fillMaxWidth()) { main() }
        rule()
        Box(Modifier.weight(1f - share).fillMaxWidth()) { other(o) }
    }
}
