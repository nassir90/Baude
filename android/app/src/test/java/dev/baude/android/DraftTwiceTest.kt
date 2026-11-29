package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Two copies of one chat's box kept as one: its text once, never a copy and then the box that went on from it
 * (BaudeInternal#415). */
@RunWith(RobolectricTestRunner::class)
class DraftTwiceTest {
    @Test fun aCopyGoneOnFromIsOnce() {
        val first = "In terms of initial bugs:\n- Fix (1) and (2)"
        val later = "$first\n- Host thread crash, try fix that too"
        assertEquals(later, Queue.merged(first, later))
        assertEquals(later, Queue.merged(later, first))
        assertEquals("one\n\ntwo", Queue.merged("one", "two"))
        assertEquals("two", Queue.merged("", "two"))
    }
}
