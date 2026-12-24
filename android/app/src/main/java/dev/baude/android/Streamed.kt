package dev.baude.android

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject

/** A block of what an agent's writing, shown as it comes (its text or its thinking). done: its message is whole
 * (claude's assistant message for it), uuid that message's (its record's in the transcript, claude's; none, codex's). */
class StreamPart(val kind: String) {
    var text by mutableStateOf("")
    val shown by androidx.compose.runtime.derivedStateOf { text.isNotBlank() } // (the chat's list reads this, not its
    // text, which would make the whole page again at each word)
    var done = false
    var uuid: String? = null
}

/** What the open chat's agent is writing, as it comes (stream_event deltas), each block kept on screen till its line
 * is read from the transcript, not just till its message is whole: the transcript is written after the message is
 * said, so a block dropped when its assistant message came left a gap (the list shorter, scrolled up) till a later
 * read found it, as the desktop's streamed block never does (windowdrafts.h_stream_event). A subagent's words
 * (parent_tool_use_id) are its own: never these. */
class Streamed {
    val parts = mutableStateListOf<StreamPart>()
    private val live = HashMap<Int, StreamPart>() // (this message's blocks, by index)
    private val seen = LinkedHashSet<String>()     // (lines read already, by uuid and text: a block whose line
    // was read before its message said it was whole is let go of as it's said)

    fun heard(m: JSONObject) {
        if (!m.isNull("parent_tool_use_id")) return
        when (m.optString("type")) {
            "stream_event" -> event(m.optJSONObject("event") ?: return)
            "assistant" -> whole(m)
            "result" -> { // (the turn's over: a block never made whole, cut off, let go of)
                parts.removeAll { !it.done }
                live.clear()
            }
        }
    }

    private fun event(e: JSONObject) {
        when (e.optString("type")) {
            "message_start" -> {
                parts.removeAll { !it.done } // (a message cut off before it was whole: what's left of it)
                live.clear()
            }
            "content_block_start" -> {
                val kind = e.optJSONObject("content_block")?.optString("type")
                if (kind == "text" || kind == "thinking") start(e.optInt("index"), kind)
            }
            "content_block_delta" -> e.optJSONObject("delta")?.let { d ->
                val (kind, add) = when (d.optString("type")) {
                    "text_delta" -> "text" to d.optString("text")
                    "thinking_delta" -> "thinking" to d.optString("thinking")
                    else -> return
                }
                val i = e.optInt("index")
                val part = live[i]?.takeIf { it.kind == kind && !it.done } ?: start(i, kind)
                part.text += add
            }
        }
    }

    private fun start(index: Int, kind: String): StreamPart {
        val part = StreamPart(kind)
        live[index] = part
        parts.add(part)
        return part
    }

    /** Its message whole: its blocks, in order, made whole, kept till their lines are read (or let go of, read already
     * or with nothing to show). */
    private fun whole(m: JSONObject) {
        val uuid = m.optString("uuid").ifBlank { null }
        val blocks = m.optJSONObject("message")?.optJSONArray("content") ?: return
        for (i in 0 until blocks.length()) {
            val b = blocks.optJSONObject(i) ?: continue
            val kind = b.optString("type").takeIf { it == "text" || it == "thinking" } ?: continue
            val part = parts.firstOrNull { !it.done && it.kind == kind } ?: continue
            part.done = true
            part.uuid = uuid
            val said = b.optString(kind).trim()
            if (said.isEmpty() || (if (uuid != null) uuid in seen else key(kind, said) in seen)) parts.remove(part)
        }
    }

    /** A line read from the transcript: the block it is let go of, in the same change (no gap between them). */
    fun took(line: Line) {
        val kind = when (line.kind) {
            "thinking" -> "thinking"
            "bot", "error" -> "text"
            else -> return
        }
        line.uuid?.let { remember(it) }
        remember(key(kind, line.text))
        parts.removeAll { it.done && it.kind == kind && ((line.uuid != null && it.uuid == line.uuid) || it.text.trim() == line.text) }
    }

    fun clear() {
        parts.clear()
        live.clear()
        seen.clear()
    }

    private fun key(kind: String, text: String) = "$kind\u0000$text"

    private fun remember(s: String) {
        seen.remove(s)
        seen.add(s)
        while (seen.size > 64) seen.remove(seen.first())
    }
}
