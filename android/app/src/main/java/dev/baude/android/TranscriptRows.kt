package dev.baude.android

import org.json.JSONObject
import java.util.Base64

/** The bytes a host's reply carries as base64 (none given: none). */
fun bytesOf(data: String?): ByteArray = if (data.isNullOrEmpty()) ByteArray(0) else Base64.getDecoder().decode(data)

/** A transcript's rows (claude's JSONL) read out of its bytes one at a time: a window of it is never made text whole
 * (one letter past ASCII in it made all of it two bytes a letter), and a row that shows nothing (an API request kept,
 * a hook's attachment: a third of a long chat's bytes) is known by its own type, and isn't read further. */
object TranscriptRows {
    /** What a row says of itself at its top: its type and its uuid ("" for one it hasn't). */
    class Head(val type: String, val uuid: String)

    private val SHOWN = setOf("last-prompt", "cost-state", "attachment", "system", "user", "assistant")
    private val QUEUED = "queued_command".toByteArray()
    private val TYPE = "type".toByteArray()
    private val UUID = "uuid".toByteArray()

    /** Each row of bytes from [from] that has something in it: read whole, or (one that shows nothing) only its head.
     * Rows that aren't JSON are left out. whole: a row, and where in bytes it starts. */
    inline fun each(bytes: ByteArray, from: Int, whole: (JSONObject, Int) -> Unit, headOnly: (Head) -> Unit) {
        var at = from
        while (at < bytes.size) {
            var end = at
            while (end < bytes.size && bytes[end] != JsonBytes.NL) end++
            val head = head(bytes, at, end)
            if (head != null && !shows(head, bytes, at, end)) headOnly(head)
            else if (!blank(bytes, at, end)) {
                val o = try { JSONObject(String(bytes, at, end - at, Charsets.UTF_8)) } catch (_: Exception) { null }
                if (o != null) whole(o, at)
            }
            at = end + 1
        }
    }

    fun blank(b: ByteArray, from: Int, to: Int): Boolean {
        for (i in from until to) if (b[i] != ' '.code.toByte() && b[i] != '\r'.code.toByte() && b[i] != '\t'.code.toByte()) return false
        return true
    }

    /** Can a row of this type show something (an attachment: only a message queued as a turn ran)? */
    fun shows(head: Head, b: ByteArray, from: Int, to: Int): Boolean =
        head.type in SHOWN && (head.type != "attachment" || JsonBytes.has(b, from, to, QUEUED))

    /** The head of the row from [from] to [to]; null for one that's not plainly an object, or whose type or uuid isn't
     * plain text (read whole, then). */
    fun head(b: ByteArray, from: Int, to: Int): Head? {
        var type: String? = ""
        var uuid: String? = ""
        val whole = JsonBytes.fields(b, from, to) { key, keyEnd, value, end ->
            if (JsonBytes.same(b, key, keyEnd, TYPE)) type = JsonBytes.plain(b, value, end)
            else if (JsonBytes.same(b, key, keyEnd, UUID)) uuid = JsonBytes.plain(b, value, end)
        }
        return if (whole) Head(type ?: return null, uuid ?: return null) else null
    }
}
