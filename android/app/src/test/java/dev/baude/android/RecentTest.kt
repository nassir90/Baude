package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What hosts said lately: the last used kept, the rest let go of and told of; few once memory's short. */
@RunWith(RobolectricTestRunner::class)
class RecentTest {
    @Test fun lastUsedKept() {
        val gone = mutableListOf<String>()
        val r = Recent<Int>("test.recent", 3) { gone += it }
        for ((i, k) in listOf("a", "b", "c").withIndex()) r[k] = i
        assertEquals(0, r["a"]) // (used: b is the oldest now)
        r["d"] = 3
        assertEquals(listOf("b"), gone)
        assertNull(r["b"])
        assertEquals(7, r.getOrPut("e") { 7 })
        assertEquals(listOf("b", "c"), gone)
        r["a"] = 9 // (one it has: none goes)
        assertEquals(3, r.size)
        r.remove("a")
        assertEquals(listOf("b", "c"), gone) // (taken out by who has it: not told)
    }

    @Test fun fewOnceMemorysShort() {
        val asked = Recent<Int>("test.asked", 50)
        val yours = Recent<Int>("test.yours", 50, asked = false)
        for (i in 0 until 20) { asked["$i"] = i; yours["$i"] = i }
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        assertEquals(20, asked.size) // (only the app put away)
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_BACKGROUND)
        assertEquals(4, asked.size)
        assertEquals(19, asked["19"])
        assertEquals(20, yours.size)
    }
}
