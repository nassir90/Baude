package dev.baude.android.screenshots

import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsNode
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowChoreographer
import java.time.Duration

private val told = java.util.concurrent.atomic.AtomicBoolean() // (a change's telling is posted, and hasn't run)
private val telling by lazy {
    Snapshot.registerGlobalWriteObserver {
        if (told.compareAndSet(false, true)) Handler(Looper.getMainLooper()).post { told.set(false); Snapshot.sendApplyNotifications() }
    }
}

/** For the start of every test that draws with Compose: without it, only the first of them in a process works, whichever
 * that is. Compose's main-thread dispatchers are made again: each keeps the Choreographer it was made with, and
 * Robolectric makes a new one each test, so after the first nothing was composed again once drawn (no effect ran,
 * insets never arrived: a chat's bottom bar, hidden while the keyboard's up, never showed). State changes are told to
 * what shows them from here: Compose's own telling (GlobalSnapshotManager) is started once, on the first test's
 * dispatcher, and started again, the first still takes each change and tells no one. Frames come as the clock's moved
 * on, one each 16ms. */
fun freshCompose() {
    val ui = androidx.compose.ui.platform.AndroidUiDispatcher::class.java
    (ui.getDeclaredField("currentThread").apply { isAccessible = true }.get(null) as ThreadLocal<*>).remove()
    val main = ui.getDeclaredField("Main\$delegate").apply { isAccessible = true }.get(null)
    val make = Class.forName("androidx.compose.ui.platform.AndroidUiDispatcher\$Companion\$Main\$2")
        .getDeclaredField("INSTANCE").apply { isAccessible = true }.get(null) as () -> Any
    main.javaClass.getDeclaredField("_value").apply { isAccessible = true }.set(main, make())
    telling
    told.set(false) // (one posted as the last test ended was let go of with it)
    ShadowChoreographer.setPaused(true)
    ShadowChoreographer.setFrameDelay(Duration.ofMillis(16))
}

/** What's posted run, and the clock moved on a frame at a time (a frame each 16ms: an animation that asks for
 * frames, a menu opening, runs out instead of asking for them at one moment forever). */
fun settle() {
    repeat(40) { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16)) }
}

/** What Compose has drawn in v, as a test reads it. */
fun roots(v: View): List<RootForTest> = when (v) {
    is RootForTest -> listOf(v)
    is ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
    else -> emptyList()
}

/** Everything on a screen drawn in v: each part on its own, or (merged) a button and its words as one. */
fun parts(v: View, merged: Boolean = false): List<SemanticsNode> {
    fun walk(n: SemanticsNode): List<SemanticsNode> = listOf(n) + n.children.flatMap(::walk)
    return roots(v).flatMap { walk(it.semanticsOwner.run { if (merged) rootSemanticsNode else unmergedRootSemanticsNode }) }
}

/** What's changed in v composed and laid out: a list composes its items only as it's laid out. */
fun drawn(v: View) {
    settle()
    roots(v).forEach { it.measureAndLayoutForTest() }
    settle()
}
