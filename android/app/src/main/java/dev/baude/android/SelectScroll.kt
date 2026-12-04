package dev.baude.android

import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** How far a frame scrolls, in px, for a finger at y in a list h px high: toward the edge it's within edge px of, the
 * faster the nearer (and past) it, at most most px; 0 away from both edges (#505). */
internal fun edgeSpeed(y: Float, h: Float, edge: Float, most: Float): Float = when {
    h <= 2 * edge -> 0f
    y < edge -> -most * ((edge - y) / edge).coerceAtMost(1f)
    y > h - edge -> most * ((y - (h - edge)) / edge).coerceAtMost(1f)
    else -> 0f
}

/** A list scrolled on by itself while text in it is selected by a long press and a drag held near its top or bottom
 * (BaudeInternal#505): Compose's selection doesn't move a list it's in. Only a press held past the long-press time before
 * it moves (a selection's): a swipe is the list's own scroll (which goes first: it holds the list at a user's priority),
 * and nothing of the gesture is consumed. following: told false as it starts scrolling, then whether it's at its end as
 * it stops (a chat follows its end again from there). */
fun Modifier.selectionAutoScroll(state: ScrollableState, following: (Boolean) -> Unit = {}): Modifier = composed {
    val scope = rememberCoroutineScope()
    pointerInput(state) {
        val edge = 56.dp.toPx()
        val most = 18.dp.toPx()
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            var y = down.position.y
            var selecting = false
            var job: Job? = null
            try {
                while (true) {
                    val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
                    if (!change.pressed) break
                    y = change.position.y
                    if (!selecting) {
                        val held = change.uptimeMillis - down.uptimeMillis >= viewConfiguration.longPressTimeoutMillis
                        if (!held && (change.position - down.position).getDistance() > viewConfiguration.touchSlop) break
                        selecting = held
                    }
                    if (selecting && job?.isActive != true && edgeSpeed(y, size.height.toFloat(), edge, most) != 0f) {
                        following(false)
                        job = scope.launch {
                            while (isActive) {
                                val by = edgeSpeed(y, size.height.toFloat(), edge, most)
                                if (by == 0f) break
                                if (state.scrollBy(by) == 0f) break // (at its end)
                                withFrameNanos { } // (a step a frame)
                            }
                        }
                    }
                }
            } finally {
                if (job != null) {
                    job.cancel()
                    following(!state.canScrollForward)
                }
            }
        }
    }
}
