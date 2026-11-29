package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A chat cut short by a restart: the yellow dot an ask has (BaudeInternal#392). */
@RunWith(RobolectricTestRunner::class)
class CutDotTest {
    @Test fun cutIsWaiting() {
        assertEquals("waiting", Mesh.dot(Msg.Session(id = "a", state = "stopped", cut = 1.0)))
        assertEquals("working", Mesh.dot(Msg.Session(id = "a", state = "working", cut = 1.0)))
    }
}
