package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** An ask_user call's ask, from its result (toolcards.ask_made). */
@RunWith(RobolectricTestRunner::class)
class AskInChatTest {
    @Test fun askMade() {
        assertEquals("a1", askMade("{\"ask\": \"a1\", \"version\": 1, \"status\": \"waiting\"}"))
        assertEquals("a2", askMade("{\"content\": [{\"type\": \"text\", \"text\": \"{\\\"ask\\\": \\\"a2\\\"}\"}]}"))
        assertNull(askMade("not json"))
    }

    @Test fun callTakesIt() {
        val call = Call("t1", "mcp__chat__ask_user")
        call.result("{\"ask\": \"a1\"}", false, emptyList())
        assertEquals("a1", call.askId)
    }
}
