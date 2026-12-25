package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A turn that failed says why, as the desktop's does (history.rs, a_failed_turn_and_api_retries_are_said_quietly). */
@RunWith(RobolectricTestRunner::class)
class TurnFailedTest {
    private val you = Line("you", "go", "u1")

    private fun said(result: String, vararg lines: Line, calls: ChatCalls = ChatCalls()) =
        turnFailed(JSONObject(result), lines.toList(), calls)

    @Test fun aTurnThatFailedSaysWhyElseItsKind() {
        assertEquals("Turn ended with error: no such mode",
            said("""{"type":"result","subtype":"error","is_error":true,"result":"no such mode"}""", you))
        assertEquals("Turn ended with error: error_max_turns",
            said("""{"type":"result","subtype":"error_max_turns","is_error":true,"result":""}""", you))
        assertEquals(Wording.ChatNotes.codexThreadBusy,
            said("""{"type":"result","subtype":"error","is_error":true,"result":"thread 1 already has an active writer"}""", you))
    }

    @Test fun nothingOfOneThatWentWellWasStoppedOrIsSaidAlready() {
        val failed = """{"type":"result","subtype":"error","is_error":true,"result":"⚠ Out of quota"}"""
        assertNull(said("""{"type":"result","subtype":"success","is_error":false,"result":"done"}""", you))
        assertNull(said("""{"type":"result","subtype":"error_during_execution","is_error":true}""", you))
        assertNull(said(failed, you, Line("bot", "Out of quota")))
        assertNull(said(failed, you, Line("error", "API Error: 529")))
        assertNull(said(failed, you, Line("note", Wording.ChatNotes.interrupted)))
        // (an earlier turn's stop isn't this one's)
        assertEquals("Turn ended with error: ⚠ Out of quota", said(failed, you, Line("note", Wording.ChatNotes.interrupted), you))
    }

    @Test fun whatWasSentIsNoLongerFadedOnceItsTurnIsOver() {
        val chat = Chat("h", "s")
        chat.unacked["u1"] = true
        chat.heardAgent(JSONObject("""{"type":"result","is_error":true,"parent_tool_use_id":"t1"}"""))
        assertEquals("a subagent's end isn't the turn's", 1, chat.unacked.size)
        chat.heardAgent(JSONObject("""{"type":"result","is_error":true}"""))
        assertTrue(chat.unacked.isEmpty())
    }
}
