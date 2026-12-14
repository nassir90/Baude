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
import androidx.compose.foundation.layout.requiredHeight
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.ui.zIndex
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.BoxWithConstraints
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
 * (beside it, turned), any screen in either: two chats, two terminals, two Bots' browsers, a chat and Meta… Split by
 * Meta's panes tool or ☰ → Open in Other Pane; the divider between them (a 1px border, as the desktop's) dragged to share
 * the room, or to an edge to close the pane it pushes out; held, its Swap and Close; ☰ has them too.  */
object Panes {
    /** The other pane's screen (any screen the app has, as the first's: a chat or one of its pages, a terminal, Meta,
     * the Inbox, Home…); null: one pane. */
    val second = mutableStateOf<List<String>?>(null)
    /** The pane touched last (0: the first, 1: the other): whose header and bottom bar are the screen's, as the
     * desktop's are the focused pane's, and whose chat the app's hooks (Meta's pages, links) are. */
    val active = mutableIntStateOf(1)
    /** The first pane's share of the room (0.2–0.8). */
    val share = mutableFloatStateOf(0.5f)
    /** The first pane's screen, and its going (MainActivity's). */
    var main: () -> List<String> = { listOf("contacts") }
    var setMain: (List<String>) -> Unit = {}
    var goMain: (List<String>) -> Unit = {}

    /** Why route can't be a pane's screen, or null if it can. */
    fun refused(route: List<String>): String? = when {
        route.isEmpty() -> Wording.Panes.only
        route[0] == "chat" && (route.size < 3 || route[2].isEmpty()) -> Wording.Panes.only
        route[0] == "terminal" && route.size < 2 -> Wording.Panes.only
        else -> null
    }

    fun split(route: List<String>): String? = refused(route) ?: run { second.value = route; active.intValue = 1; null }

    /** The screen of the pane touched last. */
    fun activeRoute(): List<String> = second.value?.takeIf { active.intValue == 1 } ?: main()

    /** The screen of the pane that isn't pane (0: the first, 1: the other); null with one pane. */
    fun otherThan(pane: Int): List<String>? = if (second.value == null) null else if (pane == 0) second.value else main()

    /** A terminal on host for the other pane: its own shell, not the one the first pane shows. */
    fun terminal(host: String): List<String> {
        val now = main()
        val taken = now.getOrNull(1) == host && now[0] in setOf("terminal", "terminal#1")
        return listOf(if (taken && now[0] == "terminal") "terminal#1" else "terminal", host)
    }

    fun close() { second.value = null; active.intValue = 0 }

    /** The other pane going to a screen, as the first goes to one (Send Feedback: the app's, with its capture). */
    fun go(to: List<String>) {
        if (to[0] == "feedback") return goMain(to)
        second.value = to
    }

    /** Back in the other pane: as in the first (backRoute) while there's somewhere to go back to in it (a screen
     * over a chat, to the chat; an ask, to the Inbox…); from where the first would go Home, the pane closed. */
    fun back() {
        val now = second.value ?: return
        val to = backRoute(now)
        if (to[0] == "contacts") close() else second.value = to
    }

    /** The panes swapped: each screen in the other pane, as it was. */
    fun swap(): String? {
        val other = second.value ?: return Wording.Panes.none
        val now = main()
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

/** The screen up (main), with the other pane (second: its screen drawn by other) under it, or beside it turned: as
 * GPUI's panes, each its content only, an inset card on the frame, the gutter between them the divider (grabbed:
 * dragged to share the room, to an edge to close the pane pushed out; held, Swap and Close); one header at the top
 * and one bottom bar at the foot, the pane touched last's. */
@Composable
fun PaneFrame(main: @Composable () -> Unit, other: @Composable (List<String>) -> Unit) {
    val o = Panes.second.value
    if (o == null) { main(); return }
    val c = LocalBaude.current
    val density = LocalDensity.current
    val wide = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    val share = Panes.share.floatValue
    var held by remember { mutableStateOf(false) }    // (the divider held: its Swap and Close shown)
    var grabbed by remember { mutableStateOf(false) } // (the divider pressed: its rule lit, as GPUI's on hover)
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
    @Composable fun pane(i: Int, content: @Composable () -> Unit) =
        androidx.compose.runtime.CompositionLocalProvider(LocalPaneFoot provides PaneFoot(active == i), LocalPaneIndex provides i) {
            content() // (never made anew as the active pane changes: only where its bars are drawn does)
        }
    // (the header's and foot's bars take the status and navigation bars' room: the panes don't again)
    val bars = WindowInsets.navigationBars.union(WindowInsets.statusBars)
    Column(Modifier.fillMaxSize().background(c.frame).imePadding()) {
        Box(Modifier.fillMaxWidth()) { PaneFoot.top.value?.invoke() }
        // (the cards laid out here, as GPUI's: one inset round them and a divider one inset wide between; the screens in
        // them draw no margins of their own)
        val g = Gap.inside
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().padding(start = g, end = g, bottom = g)) {
            val room = with(density) { ((if (wide) maxWidth else maxHeight) - g).toPx() }.coerceAtLeast(1f)
            val drag = rememberDraggableState { d -> Panes.share.floatValue = (Panes.share.floatValue + d / room).coerceIn(0.05f, 0.95f) }
            val divider = @Composable {
                // (one inset wide, drawing nothing till it's pressed (an accent rule); its touch a little wider than it)
                Box((if (wide) Modifier.fillMaxHeight().width(g) else Modifier.fillMaxWidth().height(g)).zIndex(1f),
                    contentAlignment = Alignment.Center) {
                    Box((if (wide) Modifier.fillMaxHeight().requiredWidth(28.dp) else Modifier.fillMaxWidth().requiredHeight(28.dp))
                        .draggable(drag, if (wide) Orientation.Horizontal else Orientation.Vertical,
                            onDragStarted = { held = false; grabbed = true },
                            onDragStopped = {
                                grabbed = false
                                val v = Panes.share.floatValue
                                when {
                                    v > 0.88f -> { Panes.close(); Panes.share.floatValue = 0.5f }               // (the other pushed out)
                                    v < 0.12f -> { Panes.swap(); Panes.close(); Panes.share.floatValue = 0.5f } // (the first pushed out)
                                    else -> Panes.share.floatValue = v.coerceIn(0.2f, 0.8f)
                                }
                            })
                        .pointerInput(Unit) {
                            detectTapGestures(onPress = { grabbed = true; tryAwaitRelease(); grabbed = false },
                                onLongPress = { held = true }, onTap = { held = false })
                        }, contentAlignment = Alignment.Center) {
                        if (grabbed || held) Box(if (wide) Modifier.fillMaxHeight().width(2.dp).background(c.accentBg.copy(alpha = 0.75f))
                            else Modifier.fillMaxWidth().height(2.dp).background(c.accentBg.copy(alpha = 0.75f)))
                        if (held) androidx.compose.ui.window.Popup(alignment = Alignment.Center, onDismissRequest = { held = false }) {
                            Row(Modifier.clip(RoundedCornerShape(8.dp)).background(c.dialog).border(1.dp, c.border, RoundedCornerShape(8.dp))
                                .padding(4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                Button(Wording.Panes.swap) { held = false; Panes.swap()?.let { toast(it) } }
                                Button(Wording.Panes.close) { held = false; Panes.close() }
                            }
                        }
                    }
                }
            }
            androidx.compose.runtime.CompositionLocalProvider(LocalInsideGap provides 0.dp) {
                if (wide) Row(Modifier.fillMaxSize()) {
                    Box(Modifier.weight(share).fillMaxHeight().touched(0).consumeWindowInsets(bars)) { pane(0) { main() } }
                    divider()
                    Box(Modifier.weight(1f - share).fillMaxHeight().touched(1).consumeWindowInsets(bars)) { pane(1) { other(o) } }
                } else Column(Modifier.fillMaxSize()) {
                    Box(Modifier.weight(share).fillMaxWidth().touched(0).consumeWindowInsets(bars)) { pane(0) { main() } }
                    divider()
                    Box(Modifier.weight(1f - share).fillMaxWidth().touched(1).consumeWindowInsets(bars)) { pane(1) { other(o) } }
                }
            }
        }
        Box(Modifier.fillMaxWidth()) { PaneFoot.bar.value?.invoke() }
    }
}

/** Where a pane's screen puts its bottom bar while two panes are up: at the screen's foot, the active pane's only. */
class PaneFoot(val active: Boolean) {
    companion object {
        val bar = mutableStateOf<(@Composable () -> Unit)?>(null) // (the active pane's bottom bar)
        val top = mutableStateOf<(@Composable () -> Unit)?>(null) // (and its header)
    }
}

val LocalPaneFoot = androidx.compose.runtime.staticCompositionLocalOf<PaneFoot?> { null }

/** Which pane a screen's in: 0 the first (or the only one), 1 the other. */
val LocalPaneIndex = androidx.compose.runtime.staticCompositionLocalOf { 0 }

/** A screen's bottom bar (a chat's page switcher, a terminal's keys): drawn where it is with one pane; with two, at
 * the screen's foot while its pane's the one touched last, and not at all in the other. */
@Composable
fun PaneBottom(content: @Composable () -> Unit) = PaneSlot(PaneFoot.bar, content)

/** A screen's header (its bar, a chat's model row): as PaneBottom, at the screen's top. */
@Composable
fun PaneTop(content: @Composable () -> Unit) = PaneSlot(PaneFoot.top, content)

/** Inside what's drawn in a slot: a slot in it (a chat's bar in its header) drawn where it is. */
private val LocalInSlot = androidx.compose.runtime.staticCompositionLocalOf { false }

@Composable
private fun PaneSlot(slot: androidx.compose.runtime.MutableState<(@Composable () -> Unit)?>, content: @Composable () -> Unit) {
    val foot = LocalPaneFoot.current
    when {
        foot == null || LocalInSlot.current -> content()
        else -> {
            val now by androidx.compose.runtime.rememberUpdatedState(content)
            val mine = remember { @Composable { androidx.compose.runtime.CompositionLocalProvider(LocalInSlot provides true) { now() } } }
            androidx.compose.runtime.DisposableEffect(foot.active) {
                if (foot.active) slot.value = mine
                onDispose { if (slot.value === mine) slot.value = null }
            }
        }
    }
}

/** The chat at, sid held open while this is on screen (a screen over it: its Settings, a host's tools…), as a chat's
 * own screen holds it: let go of as it goes. */
@Composable
fun ChatHeld(at: String, sid: String) {
    // (held as it's composed, before what went is let go of: a chat going to a screen over it stays open, never made anew)
    val chat = remember(at, sid) { Mesh.openChat(at, sid) }
    androidx.compose.runtime.DisposableEffect(chat) { onDispose { Mesh.release(chat) } }
}
