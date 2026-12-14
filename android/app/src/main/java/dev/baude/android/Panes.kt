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
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp

/** The phone's screen in two panes (GPUI's panes, on a phone: two at most): the screen that's up, and another under it
 * (beside it, turned) — a host's terminal, or the open chat or one of its pages (its browser, files, git…). Split by
 * Meta's panes tool or a chat's ☰ → Split; the divider between them (a 1px border, as the desktop's) dragged to share
 * the room, or to an edge to close the pane it pushes out; held, its Swap and Close; ☰ has them too. The phone keeps one chat open at a time (Mesh.open), so the other pane can't be another chat. */
object Panes {
    /** The other pane's screen: ["terminal", host], ["chat", host, sid] or ["chat", host, sid, page]; null: one pane. */
    val second = mutableStateOf<List<String>?>(null)
    /** The pane touched last (0: the first, 1: the other): whose bottom bar is the screen's, as the desktop's header
     * and switcher are the focused pane's. */
    val active = mutableIntStateOf(1)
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
            route[0] == "chat" && route[2].isEmpty() -> Wording.Panes.only
            // (the open chat only: the phone keeps one; with none open, the other pane can't be one)
            route[0] == "chat" && (now[0] != "chat" || now[1] != route[1] || now[2] != route[2]) -> Wording.Panes.oneChat
            // (a host's terminal once: two would share its one shell)
            route[0] == "terminal" && now[0] == "terminal" && now.getOrNull(1) == route[1] -> Wording.Panes.only
            else -> null
        }
    }

    fun split(route: List<String>): String? = refused(route) ?: run { second.value = route; active.intValue = 1; null }

    fun close() { second.value = null }

    /** The panes swapped: the other one's screen up top (first), the first's in the other. Home or another screen that
     * can't be in the other pane: refused. */
    fun swap(): String? {
        val other = second.value ?: return Wording.Panes.none
        val now = main()
        // (a plain terminal or chat only: not one opened over a chat, nor Meta's)
        val plain = now[0] == "terminal" && now.size == 2 || now[0] == "chat" && now.size == 3
        if (!plain) return Wording.Panes.only
        setMain(other)
        second.value = now
        active.intValue = 1 - active.intValue // (the pane touched last moved with its screen)
        return null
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
    var held by remember { mutableStateOf(false) } // (the divider held: its Swap and Close shown)
    val rule = @Composable {
        // (the divider: a 1px border, as the desktop's, in a wider strip that takes the drag; dragged, the room's
        // shared, and to an edge, the pane it pushes out closes; held, Swap and Close)
        val drag = rememberDraggableState { d -> Panes.share.floatValue = (Panes.share.floatValue + d / room).coerceIn(0.05f, 0.95f) }
        val m = Modifier.draggable(drag, if (wide) Orientation.Horizontal else Orientation.Vertical, onDragStarted = { held = false },
            onDragStopped = {
                val v = Panes.share.floatValue
                when {
                    v > 0.88f -> { Panes.close(); Panes.share.floatValue = 0.5f }                   // (the other pushed out)
                    v < 0.12f -> { Panes.swap(); Panes.close(); Panes.share.floatValue = 0.5f }     // (the first pushed out)
                    else -> Panes.share.floatValue = v.coerceIn(0.2f, 0.8f)
                }
            }).pointerInput(Unit) { detectTapGestures(onLongPress = { held = true }, onTap = { held = false }) }
        Box(if (wide) m.fillMaxHeight().width(12.dp) else m.fillMaxWidth().height(12.dp), contentAlignment = Alignment.Center) {
            Box(if (wide) Modifier.fillMaxHeight().width(1.dp).background(c.border) else Modifier.fillMaxWidth().height(1.dp).background(c.border))
            if (held) androidx.compose.ui.window.Popup(alignment = Alignment.Center, onDismissRequest = { held = false }) {
                Row(Modifier.clip(RoundedCornerShape(8.dp)).background(c.dialog).border(1.dp, c.border, RoundedCornerShape(8.dp))
                    .padding(4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Button(Wording.Panes.swap) { held = false; Panes.swap()?.let { toast(it) } }
                    Button(Wording.Panes.close) { held = false; Panes.close() }
                }
            }
        }
    }
    // (a touch in a pane, seen first and left for it: that pane the active one)
    fun Modifier.touched(i: Int) = pointerInput(i) {
        awaitPointerEventScope {
            while (true) {
                val e = awaitPointerEvent(PointerEventPass.Initial)
                if (e.changes.any { it.changedToDown() }) Panes.active.intValue = i
            }
        }
    }
    val active = Panes.active.intValue
    val foot = WindowInsets.navigationBars // (the foot's: the bar under the panes takes the navigation bar's room)
    @Composable fun pane(i: Int, content: @Composable () -> Unit) =
        androidx.compose.runtime.CompositionLocalProvider(LocalPaneFoot provides PaneFoot(active == i), LocalPaneIndex provides i) {
            androidx.compose.runtime.key(i, active == i) { content() }
        }
    Column(Modifier.fillMaxSize().imePadding()) {
        if (wide) Row(Modifier.weight(1f).fillMaxWidth().onSizeChanged { room = it.width.coerceAtLeast(1) }) {
            Box(Modifier.weight(share).fillMaxHeight().touched(0).consumeWindowInsets(foot)) { pane(0) { main() } }
            rule()
            Box(Modifier.weight(1f - share).fillMaxHeight().touched(1).consumeWindowInsets(foot)) { pane(1) { other(o) } }
        } else Column(Modifier.weight(1f).fillMaxWidth().onSizeChanged { room = it.height.coerceAtLeast(1) }) {
            Box(Modifier.weight(share).fillMaxWidth().touched(0).consumeWindowInsets(foot)) { pane(0) { main() } }
            rule()
            // (under the first: clear of the status bar already)
            Box(Modifier.weight(1f - share).fillMaxWidth().touched(1).consumeWindowInsets(foot.union(WindowInsets.statusBars))) { pane(1) { other(o) } }
        }
        // (the active pane's bottom bar, at the screen's foot)
        Box(Modifier.fillMaxWidth().background(c.frame)) { PaneFoot.bar.value?.invoke() }
    }
}

/** Where a pane's screen puts its bottom bar while two panes are up: at the screen's foot, the active pane's only. */
class PaneFoot(val active: Boolean) {
    companion object {
        val bar = mutableStateOf<(@Composable () -> Unit)?>(null)
    }
}

val LocalPaneFoot = androidx.compose.runtime.staticCompositionLocalOf<PaneFoot?> { null }

/** Which pane a screen's in: 0 the first (or the only one), 1 the other. */
val LocalPaneIndex = androidx.compose.runtime.staticCompositionLocalOf { 0 }

/** A screen's bottom bar (a chat's page switcher, a terminal's keys): drawn where it is with one pane; with two, at
 * the screen's foot while its pane's the one touched last, and not at all in the other. */
@Composable
fun PaneBottom(content: @Composable () -> Unit) {
    val foot = LocalPaneFoot.current
    when {
        foot == null -> content()
        foot.active -> {
            val now by androidx.compose.runtime.rememberUpdatedState(content)
            androidx.compose.runtime.DisposableEffect(Unit) {
                PaneFoot.bar.value = { now() }
                onDispose { if (foot.active) PaneFoot.bar.value = null }
            }
        }
    }
}
