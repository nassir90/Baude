package dev.baude.android

import org.junit.Assert.*
import org.junit.Test

class CaptureRetryTest {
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
