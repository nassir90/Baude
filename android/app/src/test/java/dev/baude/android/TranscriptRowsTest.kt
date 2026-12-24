package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/** A transcript read out of its bytes (TranscriptRows, parse), and kept on the phone as it's read (LinkCache.keep). */
@RunWith(RobolectricTestRunner::class)
class TranscriptRowsTest {
    @get:Rule val tmp = TemporaryFolder()
    private val chats get() = File(tmp.root, "link-cache/chats")

    @Before fun start() = LinkCache.start(tmp.root)

    private fun kept(sid: String = "s", most: Long = 1L shl 30): Pair<Long, String>? = CompletableFuture<Pair<Long, ByteArray>?>()
        .also { f -> LinkCache.chat("h", sid, most) { f.complete(it) } }.get(5, TimeUnit.SECONDS)?.let { it.first to String(it.second) }

    private fun keep(at: Long, text: String, skip: Int = 0, fresh: Boolean = false, sid: String = "s") =
        LinkCache.keep("h", sid, at, text.toByteArray(), skip, fresh)

    @Test fun headReadsOnlyItsOwnTypeAndUuid() {
        fun head(s: String) = s.toByteArray().let { TranscriptRows.head(it, 0, it.size) }
        head("""{"message":{"type":"x","uuid":"no","a":["}",{"b":"\"}"}]},"n":-1.5e3,"z":null, "uuid" : "u1","type":"api-request-blob"}""")!!.let {
            assertEquals("api-request-blob", it.type)
            assertEquals("u1", it.uuid)
        }
        assertEquals("", head("""{"a":"café — ✓"}""")!!.type)
        assertEquals("", head(" {} ")!!.uuid)
        for (odd in listOf("", "[1]", "{", """{"type":"a\u0062"}""", """{"type":5}""", """{"type":"a"} x""", """{"type":"a""", """{type:"a"}""", """{"a":"\"""))
            assertNull(odd, head(odd))
    }

    @Test fun rowsThatShowNothingOnlyMarkTheirEnd() {
        val text = listOf("""{"type":"api-request-blob","uuid":"a","data":"${"x".repeat(5000)}"}""", "", "a shell's greeting",
            """{"type":"attachment","uuid":"b","attachment":{"type":"hook_result","content":"hi"}}""",
            """{"type":"attachment","uuid":"c","attachment":{"type":"queued_command","prompt":"Also the café","source_uuid":"q"}}""",
            """{"type":"mode"}""", """{"type":"last-prompt","rewound":true,"leafUuid":"b"}""",
            """{"type":"cost-state","totalCostUSD":1.5}""").joinToString("\n")
        assertEquals(listOf("record a", "record b", "you q", "record c", "rewind b", "cost null"),
            parse(text.toByteArray()).map { "${it.kind} ${it.uuid}" })
        assertEquals("Also the café", parse(text.toByteArray()).first { it.kind == "you" }.text)
        assertEquals(5, parse(text.toByteArray(), cutFirst = true).size)
        assertTrue(parse("no line's end".toByteArray(), cutFirst = true).isEmpty())
    }

    @Test fun aCallAndItsPictureAreTheirRecordsOwn() {
        val text = """{"type":"assistant","uuid":"a","message":{"content":[{"type":"tool_use","id":"t","name":"Read","input":{"file_path":"/a.png"}}]}}
{"type":"user","uuid":"b","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":[{"type":"text","text":"Here"},{"type":"image","source":{"type":"base64","data":"QUJD"}}]}]}}
{"type":"user","uuid":"c","message":{"content":"<task-notification><task-id>k</task-id><status>completed</status><summary>Done it</summary></task-notification>"}}"""
        val calls = ChatCalls()
        val lines = ArrayList<Line>()
        for (l in parse(text.toByteArray())) if (l.kind != "record") took(calls, lines, l)
        val call = calls.byId["t"]!!
        assertEquals("/a.png", call.input.getString("file_path"))
        assertEquals(listOf(pictureKey("QUJD")), call.images.map { it.key })
        assertEquals("done", call.state)
        assertEquals(listOf("call", "tasknote"), lines.map { it.kind })
        assertEquals("Done it", JSONObject(lines[1].text).getString("summary"))
    }

    @Test fun keptAsItsReadAndCutToWholeLines() {
        keep(100, "cut\none\ntwo\n", skip = 4, fresh = true)
        // (its start: where the bytes from skip on are)
        assertEquals(100L to "one\ntwo\n", kept())
        keep(108, "three\n")
        assertEquals(100L to "one\ntwo\nthree\n", kept())
        assertEquals(108L to "three\n", kept(most = 8)) // (its last 8 bytes: from a line's start)
        chats.listFiles()!!.single().appendText("""{"cut sh""") // (the app ended as it was writing)
        assertEquals(100L to "one\ntwo\nthree\n", kept())
        keep(114, "four\n")
        assertEquals(100L to "one\ntwo\nthree\nfour\n", kept())
        keep(500, "far on\n") // (not after what's kept: in its place)
        assertEquals(500L to "far on\n", kept())
        keep(0, "anew\n", fresh = true)
        assertEquals(0L to "anew\n", kept())
        chats.listFiles()!!.single().appendBytes(ByteArray(9)); chats.listFiles()!!.single().appendText("\n")
        assertNull(kept())
    }

    @Test fun keptNoLongerThanItsMost() {
        val row = "x".repeat(99_999) + "\n"
        keep(0, row, fresh = true)
        for (i in 1..52) keep(i * 100_000L, row)
        val (start, text) = kept()!!
        assertTrue("${text.length}", text.length in LinkCache.MOST - 100_000..LinkCache.MOST + LinkCache.MOST / 4)
        assertEquals(5_300_000L, start + text.length)
        assertEquals(0, start % 100_000)
        assertArrayEquals(row.toByteArray(), text.takeLast(100_000).toByteArray())
    }

    @Test fun theChatsOpenedLongestAgoGo() {
        for (i in 0 until 12) { keep(0, "a\n", fresh = true, sid = "s$i"); kept("s$i"); chats.listFiles()!!.filter { it.lastModified() > 1_000_000 }.forEach { it.setLastModified(1000L * (i + 1)) } }
        kept("s0") // (opened again)
        keep(0, "b\n", fresh = true, sid = "new")
        assertEquals(12, kept("new").let { chats.listFiles()!!.size })
        assertEquals(0L to "a\n", kept("s0"))
        assertNull(kept("s1"))
    }
}
