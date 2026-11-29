package dev.baude.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A streamed block stays on screen from its first delta till its line is read from the transcript: claude says its
 * assistant message (the block whole) before the transcript has it, and the gap between was a reply taken away. */
@RunWith(RobolectricTestRunner::class)
class StreamedTest {
    private fun ev(e: JSONObject, parent: String? = null) =
        JSONObject().put("type", "stream_event").put("event", e).put("parent_tool_use_id", parent ?: JSONObject.NULL)
    private fun start(i: Int, kind: String) = ev(JSONObject().put("type", "content_block_start").put("index", i)
        .put("content_block", JSONObject().put("type", kind)))
    private fun delta(i: Int, text: String, kind: String = "text", parent: String? = null) = ev(JSONObject()
        .put("type", "content_block_delta").put("index", i).put("delta", JSONObject().put("type", "${kind}_delta").put(kind, text)), parent)
    private fun whole(uuid: String?, kind: String, text: String, parent: String? = null) = JSONObject().put("type", "assistant")
        .put("uuid", uuid ?: "").put("parent_tool_use_id", parent ?: JSONObject.NULL).put("message", JSONObject()
            .put("content", JSONArray().put(JSONObject().put("type", kind).put(kind, text))))
    private val messageStart = ev(JSONObject().put("type", "message_start"))
    private fun shown(s: Streamed) = s.parts.map { it.kind to it.text }

    /** Thinking then text, as claude 2.1 streams them: each block's assistant message comes as it ends. */
    @Test fun keptTillItsLineIsRead() {
        val s = Streamed()
        listOf(messageStart, start(0, "thinking"), delta(0, "Rayleigh.", "thinking"), whole("t1", "thinking", "Rayleigh."),
            start(1, "text"), delta(1, "The sky "), delta(1, "is blue.")).forEach(s::heard)
        assertEquals(listOf("thinking" to "Rayleigh.", "text" to "The sky is blue."), shown(s)) // (its thinking's line not read yet)
        s.took(Line("thinking", "Rayleigh.", "t1"))
        assertEquals(listOf("text" to "The sky is blue."), shown(s))
        s.heard(whole("x1", "text", "The sky is blue."))
        assertEquals(listOf("text" to "The sky is blue."), shown(s)) // (whole, its line not read: still there)
        s.heard(JSONObject().put("type", "result"))
        assertEquals(listOf("text" to "The sky is blue."), shown(s))
        s.took(Line("bot", "The sky is blue.", "x1"))
        assertEquals(emptyList<Pair<String, String>>(), shown(s))
    }

    /** A subagent's message doesn't take the main reply away. */
    @Test fun subagentsAreTheirOwn() {
        val s = Streamed()
        listOf(messageStart, start(0, "text"), delta(0, "Looking."), delta(0, "Sub's words.", parent = "toolu_1"),
            whole("s1", "text", "Sub's words.", parent = "toolu_1")).forEach(s::heard)
        assertEquals(listOf("text" to "Looking."), shown(s))
    }

    /** Its line read before its message said it was whole; codex's (no uuid) matched by its text. */
    @Test fun readFirstOrNoUuid() {
        val s = Streamed()
        listOf(messageStart, start(0, "text"), delta(0, "Done.")).forEach(s::heard)
        s.took(Line("bot", "Done.", "x2"))
        assertEquals(1, s.parts.size) // (not whole yet: kept)
        s.heard(whole("x2", "text", "Done."))
        assertEquals(0, s.parts.size)
        listOf(messageStart, delta(0, "From codex.")).forEach(s::heard)
        s.heard(whole(null, "text", "From codex."))
        s.took(Line("bot", "From codex.", "c-line"))
        assertEquals(0, s.parts.size)
    }

    /** A second message's text, the first's line still not read: both shown, in order. */
    @Test fun nextMessageKeepsTheLast() {
        val s = Streamed()
        listOf(messageStart, start(0, "text"), delta(0, "First."), whole("a", "text", "First."),
            messageStart, start(0, "text"), delta(0, "Second")).forEach(s::heard)
        assertEquals(listOf("text" to "First.", "text" to "Second"), shown(s))
        s.heard(JSONObject().put("type", "result")) // (cut off: the unfinished one let go of)
        assertEquals(listOf("text" to "First."), shown(s))
    }
}
