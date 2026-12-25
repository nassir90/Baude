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

    private fun said(result: String, vararg lines: Line, stopped: Boolean = false) =
        turnFailed(JSONObject(result), lines.toList(), stopped)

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
        assertNull(said(failed, you, stopped = true))
    }

    @Test fun whatWasSentIsNoLongerFadedOnceItsTurnIsOver() {
        val chat = Chat("h", "s")
        chat.unacked["u1"] = true
        chat.heardAgent(JSONObject("""{"type":"result","is_error":true,"parent_tool_use_id":"t1"}"""))
        assertEquals("a subagent's end isn't the turn's", 1, chat.unacked.size)
        chat.heardAgent(JSONObject("""{"type":"result","is_error":true}"""))
        assertTrue(chat.unacked.isEmpty())
    }

    private fun failed(why: String, size: Long?) =
        FailedTurn(JSONObject().put("type", "result").put("subtype", "error").put("is_error", true).put("result", why), size)
    private fun you(id: String) = JSONObject().put("type", "user").put("uuid", id)
        .put("message", JSONObject().put("role", "user").put("content", id)).toString() + "\n"
    private fun shown(chat: Chat) = chat.lines.map { it.text.removePrefix("Turn ended with error: ") }

    @Test fun itsSaidUnderItsOwnMessageThoughTheNextIsReadWithIt() {
        val (a, b) = you("a") to you("b")
        val chat = Chat("h", "s")
        chat.turnEnds.add(failed("why a", a.length.toLong()))
        chat.turnEnds.add(failed("why b", (a + b).length.toLong()))
        Mesh.take(chat, parse((a + b).toByteArray()))
        sayTurnsFailed(chat, (a + b).length.toLong(), last = true)
        assertEquals(listOf("a", "why a", "b", "why b"), shown(chat))
        // (read on from where it was read to: where a line starts is counted from there)
        val c = you("c")
        chat.turnEnds.add(failed("late", (a + b + c).length.toLong()))
        Mesh.take(chat, parse(c.toByteArray()), at = (a + b).length.toLong())
        assertEquals(listOf("a", "why a", "b", "why b", "c"), shown(chat))
    }

    @Test fun oneNotReadToItsEndWaits() {
        val chat = Chat("h", "s")
        chat.turnEnds.add(failed("far", 900))
        chat.turnEnds.add(failed("unknown", null))
        sayTurnsFailed(chat, 100)
        assertTrue(chat.lines.isEmpty())
        sayTurnsFailed(chat, 100, last = true)
        assertEquals(listOf("unknown"), shown(chat))
        sayTurnsFailed(chat, 900, last = true)
        assertEquals(listOf("unknown", "far"), shown(chat))
    }

    @Test fun onlyAStopYouMadeInItSilencesIt() {
        val chat = Chat("h", "s")
        Mesh.take(chat, listOf(Line("you", "a", "a"), Line("call", "", said = JSONObject().put("id", "t").put("name", "Bash").put("input", JSONObject()))))
        settle(chat.calls, "idle") // (listed idle before why it failed is said: its call cut off, but not by you)
        chat.turnEnds.add(failed("gone", 0))
        sayTurnsFailed(chat, 0, last = true)
        assertEquals("gone", shown(chat).last())
        Mesh.take(chat, listOf(Line("you", "b", "b"), Line("stopped", "")))
        chat.turnEnds.add(failed("stopped", 0))
        sayTurnsFailed(chat, 0, last = true)
        assertTrue("stopped" !in shown(chat))
        Mesh.take(chat, listOf(Line("you", "c", "c")))
        chat.turnEnds.add(failed("again", 0))
        sayTurnsFailed(chat, 0, last = true)
        assertEquals("again", shown(chat).last())
    }
}
