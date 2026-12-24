package dev.baude.android

import org.junit.Assert.*
import org.junit.Test

@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
class CaptureRetryTest {
    @Test fun failedWatchReasksOnceAndStopCancelsTheTimer() {
        var asks = 0
        var sendOk = true
        lateinit var changed: (Connection) -> Unit
        lateinit var deliver: (Connection, org.json.JSONObject) -> Unit
        val link = object : Connection(org.robolectric.RuntimeEnvironment.getApplication(), Place.Phone,
            { _, _ -> }, { null }, { _, _ -> }, false, {}) {
            override fun send(msg: org.json.JSONObject): Boolean { asks++; return sendOk }
        }
        val watch = Watch("test", null) { _, heard, change -> deliver = heard; changed = change; link }
        val clock = org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper())
        fun advance(ms: Long) = clock.idleFor(java.time.Duration.ofMillis(ms))
        fun event(op: String, reason: String = op, idle: Boolean = false) {
            deliver(link, org.json.JSONObject().put("op", op).put("req", Watch.REQ).put("error", reason).put("idle", idle))
            clock.idle()
        }
        watch.start()
        link.state = "up"
        changed(link)
        assertEquals(1, asks)
        asks = 0
        event("emission_frame", "No frame")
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
        event("emission_frame", "Later failure")
        sendOk = false
        advance(24000)
        assertEquals(4, asks)
        sendOk = true
        advance(48000)
        assertEquals(5, asks)
        assertEquals("No frame", watch.why.value)
        event("emission_watch_end", idle = true)
        assertEquals("idle", watch.status.value)
        assertNull(watch.why.value)
        event("emission_frame", "Fresh failure")
        link.state = "connecting"
        changed(link)
        advance(3000)
        assertEquals(5, asks)
        link.state = "up"
        changed(link)
        assertEquals(6, asks)
        event("emission_frame")
        link.state = "down"
        changed(link)
        link.state = "up"
        changed(link)
        advance(3000)
        assertEquals(7, asks)
        // The UI thread missed the entire down/connecting/up cycle.
        link.state = "down"
        link.state = "connecting"
        link.state = "up"
        repeat(3) { changed(link) }
        assertEquals(8, asks)
        event("emission_watch_end", idle = true)
        link.state = "connecting"
        advance(5000)
        assertEquals(8, asks)
        link.state = "up"
        changed(link)
        assertEquals(9, asks)
        event("emission_watch_end", idle = true)
        link.state = "connecting"
        watch.wake()
        advance(500)
        assertEquals(9, asks)
        link.state = "up"
        changed(link)
        assertEquals(10, asks)
        event("emission_frame")
        watch.stop()
        advance(60000)
        assertEquals(10, asks)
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
