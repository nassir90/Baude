package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** The Inbox's Running and Pending requests as a tree (#628). */
@RunWith(RobolectricTestRunner::class)
class InboxTreeTest {
    private fun item(id: String, by: String? = null) = Item("h", Msg.Session(id = id, spawnedBy = by), 0)

    @Test fun underTheirStarter() {
        val got = nested(listOf(item("a"), item("b", by = "a"), item("c", by = "gone"), item("d", by = "b")))
        assertEquals(listOf("a" to 0, "b" to 1, "d" to 2, "c" to 0), got.map { it.id to it.depth })
    }
}
