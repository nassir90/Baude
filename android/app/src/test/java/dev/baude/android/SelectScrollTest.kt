package dev.baude.android

import android.os.SystemClock
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.time.Duration

/** A list scrolled on as text in it is selected by a long press and a drag held near its edge (#505). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w400dp-h800dp")
class SelectScrollTest {
    @Test fun speed() {
        assertEquals(0f, edgeSpeed(400f, 800f, 50f, 20f))
        assertEquals(-20f, edgeSpeed(0f, 800f, 50f, 20f))
        assertEquals(10f, edgeSpeed(775f, 800f, 50f, 20f))
        assertEquals(20f, edgeSpeed(900f, 800f, 50f, 20f)) // (past its end: as fast as it goes)
        assertEquals(0f, edgeSpeed(10f, 80f, 50f, 20f)) // (too short a list to have edges)
    }

    private fun list(): Pair<ComponentActivity, LazyListState> {
        org.robolectric.shadows.ShadowChoreographer.setPaused(true) // (frames as the clock's moved on)
        org.robolectric.shadows.ShadowChoreographer.setFrameDelay(Duration.ofMillis(16))
        val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        val state = LazyListState()
        activity.setContent {
            LazyColumn(Modifier.fillMaxSize().selectionAutoScroll(state), state = state) {
                items(200) { Text("line $it", Modifier.height(40.dp)) }
            }
        }
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(200)) // (composed and laid out: frames)
        return activity to state
    }

    private fun touch(activity: ComponentActivity, action: Int, down: Long, y: Float) {
        val e = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 100f, y, 0)
        activity.window.decorView.dispatchTouchEvent(e)
        e.recycle()
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(20))
    }

    private fun bottom(activity: ComponentActivity) = activity.window.decorView.height - 10f

    @Test fun heldThenDraggedToTheEdgeScrolls() {
        val (activity, state) = list()
        val at = bottom(activity)
        val down = SystemClock.uptimeMillis()
        touch(activity, MotionEvent.ACTION_DOWN, down, at - 4)
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(700)) // (past the long press: a selection's)
        touch(activity, MotionEvent.ACTION_MOVE, down, at)
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(500))
        assertTrue("scrolled on: ${state.firstVisibleItemIndex}", state.firstVisibleItemIndex > 0)
        val stopped = state.firstVisibleItemIndex
        touch(activity, MotionEvent.ACTION_UP, down, at)
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(500))
        assertEquals("let go: still", stopped, state.firstVisibleItemIndex)
    }

    @Test fun heldAwayFromTheEdgesDoesNot() {
        val (activity, state) = list()
        val down = SystemClock.uptimeMillis()
        touch(activity, MotionEvent.ACTION_DOWN, down, 300f)
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(700))
        touch(activity, MotionEvent.ACTION_MOVE, down, 302f)
        shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(500))
        touch(activity, MotionEvent.ACTION_UP, down, 302f)
        assertEquals(0, state.firstVisibleItemIndex)
    }
}
