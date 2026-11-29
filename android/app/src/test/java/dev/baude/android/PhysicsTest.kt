package dev.baude.android

import dev.baude.android.scene.Physics
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.sqrt

/** The scene's physics' floating things (physics.hover, shape "ball"): they rise to their place and stay about it,
 * and round ones don't sink into each other. */
class PhysicsTest {
    private fun ball(x: Float, y: Float, z: Float) = Physics.Body(floatArrayOf(0.5f, 0.5f, 0.5f), 1f).also {
        it.p[0] = x; it.p[1] = y; it.p[2] = z; it.home = floatArrayOf(x, y + 4f, z)
    }

    @Test fun aFloatingBodyRisesToItsHomeAndStaysThere() {
        val ph = Physics(0f, null, null).apply { gravity = 0f; hover = Physics.Hover(1.4f, 1.3f, 0.2f, 2.5f) }
        val b = ball(1f, 0.5f, 0f)
        ph.bodies += b
        repeat(60 * 20) { ph.step(1 / 60f) }
        assertEquals(4.5f, b.p[1], 0.5f)
        assertTrue("a floating body never sleeps", !b.asleep)
    }

    @Test fun roundBodiesPushEachOtherApartInThreeDimensions() {
        val ph = Physics(0f, null, null).apply { gravity = 0f; round = true; hover = Physics.Hover(1.4f, 1.3f, 0f, 2.5f) }
        val a = ball(0f, 4f, 0f).also { it.home = floatArrayOf(0f, 4f, 0f) }
        val b = ball(0f, 4.2f, 0f).also { it.home = floatArrayOf(0f, 4.2f, 0f) }
        ph.bodies += a; ph.bodies += b
        repeat(60 * 5) { ph.step(1 / 60f) }
        val d = sqrt((a.p[0] - b.p[0]).let { it * it } + (a.p[1] - b.p[1]).let { it * it } + (a.p[2] - b.p[2]).let { it * it })
        assertTrue("they're kept about a ball's width apart (were ${"%.2f".format(d)})", d > 0.8f)
    }
}
