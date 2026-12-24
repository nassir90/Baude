package dev.baude.android

import org.junit.Assert.*
import org.junit.Test

@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
class CaptureRetryTest {
    @Test fun failedWatchReasksOnceAndStopCancelsTheTimer() {
        var asks = 0
        lateinit var deliver: (Connection, org.json.JSONObject) -> Unit
        val link = object : Connection(org.robolectric.RuntimeEnvironment.getApplication(), Place.Phone,
            { _, _ -> }, { null }, { _, _ -> }, false, {}) {
            override fun send(msg: org.json.JSONObject): Boolean { asks++; return true }
        }
        val watch = Watch("test", null) { _, heard, _ -> deliver = heard; link }
        val clock = org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper())
        fun advance(ms: Long) = clock.idleFor(java.time.Duration.ofMillis(ms))
        fun event(op: String) {
            deliver(link, org.json.JSONObject().put("op", op).put("req", Watch.REQ).put("error", "No frame"))
            clock.idle()
        }
        watch.start()
        event("emission_frame")
        event("emission_frame")
        event("emission_watch_end")
        advance(2999)
        assertEquals(0, asks)
        advance(1)
        assertEquals(1, asks)
        event("error")
        advance(6000)
        assertEquals(2, asks)
        event("emission_watch_end")
        advance(12000)
        assertEquals(3, asks)
        assertEquals("No frame", watch.why.value)
        event("emission_frame")
        watch.stop()
        advance(60000)
        assertEquals(3, asks)
    }

    @Test fun oneRetryAtATimeUntilAFrameArrives() {
        val retry = CaptureRetry()
        for (delay in listOf(3000L, 6000L, 12000L, 24000L, 48000L, 60000L, 60000L)) {
            assertEquals(delay, retry.failed("No picture"))
            assertNull(retry.failed("Duplicate"))
            assertTrue(retry.pending)
            retry.resume()
            assertFalse(retry.pending)
            assertEquals("No picture", retry.reason)
        }
        retry.clear()
        assertNull(retry.reason)
        assertEquals(3000L, retry.failed("New failure"))
        retry.clear()
        assertFalse(retry.pending)
    }
}
