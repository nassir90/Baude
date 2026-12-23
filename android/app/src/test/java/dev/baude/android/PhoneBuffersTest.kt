package dev.baude.android

import java.io.File
import java.util.Base64
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What a phone-hosted chat reads piece by piece: its transcript's whole lines, and a model's answer as it streams. */
@RunWith(RobolectricTestRunner::class)
class PhoneBuffersTest {
    private fun read(f: File, offset: Long, limit: Int) = PhoneHost.lines(f, offset, limit).toMap().let {
        Triple((it["offset"] as Number).toLong(), (it["next"] as Number).toLong(), String(Base64.getDecoder().decode(it["data"] as String)))
    }

    @Test fun wholeLinesOnly() {
        val f = File.createTempFile("transcript", ".jsonl")
        val long = "é".repeat(5000) // (10,000 bytes: longer than the least a read asks for)
        f.writeText("one\n$long\ntwo\nto")
        assertEquals(Triple(0L, 4L, "one\n"), read(f, 0, 4096)) // (what's asked for ends inside the long line)
        assertEquals(Triple(4L, 10_009L, "$long\ntwo\n"), read(f, 4, 4096)) // (read on to the long line's end)
        assertEquals(Triple(0L, 10_009L, "one\n$long\ntwo\n"), read(f, 0, 0))
        assertEquals(Triple(10_009L, 10_009L, ""), read(f, 10_009, 0)) // (a line still being written: not yet)
        assertEquals(Triple(0L, 10_009L, "one\n$long\ntwo\n"), read(f, 99_999, 0)) // (past its end: from its start)
        f.delete()
        assertEquals(Triple(0L, 0L, ""), read(f, 0, 0))
    }

    @Test fun answerCutAnywhere() {
        val said = listOf("Hé", "llo ", "wörld")
        val sent = (said.joinToString("") { "data: ${JSONObject().put("choices", org.json.JSONArray().put(
            JSONObject().put("delta", JSONObject().put("content", it))))}\r\n\r\n" } + "data: [DONE]").toByteArray()
        for (size in listOf(1, 7, 64, sent.size)) {
            val heard = mutableListOf<String>()
            val sse = Inference.Sse { heard += it }
            sse.head(200, "text/event-stream")
            for (at in sent.indices step size) sse.feed(sent.copyOfRange(at, minOf(at + size, sent.size)))
            assertEquals("Héllo wörld", sse.answer("it").text)
            assertEquals(said, heard)
        }
    }
}
