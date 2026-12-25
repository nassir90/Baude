package dev.baude.android

import android.os.Looper
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import java.util.Base64

/** What a chat's asked of its host as it's opened, and as it's grown since it was last read (Mesh.read). */
@RunWith(RobolectricTestRunner::class)
class ChatReadTest {
    @get:Rule val tmp = TemporaryFolder()
    private val asked = ArrayList<Pair<JSONObject, (JSONObject) -> Unit>>()
    private var transcript = ByteArray(0)

    private val host = object : Connection(RuntimeEnvironment.getApplication(), Place.Direct(Host(id = "h", name = "shop", user = "dev", address = "shop.example")),
        identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {}) {
        init {
            state = "up"
            info = Msg.Info(agentPages = true)
        }
        override fun start() {}
        override fun stop() {}
        override fun send(msg: JSONObject) = true
        override fun request(msg: JSONObject, then: (JSONObject) -> Unit) { asked.add(msg to then) }
    }

    @Suppress("UNCHECKED_CAST")
    private val conns get() = Mesh::class.java.getDeclaredField("conns").apply { isAccessible = true }.get(Mesh) as HashMap<String, Connection>

    private fun row(i: Int, fill: Int = 40) = (JSONObject().put("type", "assistant").put("uuid", "u$i").put("message", JSONObject().put("role", "assistant")
        .put("content", JSONArray().put(JSONObject().put("type", "text").put("text", "Line $i " + "x".repeat(fill))))).toString() + "\n").toByteArray()
    private fun rows(from: Int, to: Int, fill: Int = 1000) = (from until to).map { row(it, fill) }.reduce(ByteArray::plus)

    private fun listed() { Mesh.sessions["h"] = listOf(Msg.Session.from(JSONObject().put("id", "s").put("state", "idle").put("size", transcript.size))) }
    private fun reads() = asked.filter { it.first.optString("op") == "transcript" }.map { it.first.optLong("offset") }

    private var answered = 0

    /** The last transcript asked for answered as a host does (state.rs's read_lines): whole lines, a MiB at most, or one
     * that's longer. */
    private fun answer() {
        val (msg, then) = asked.last { it.first.optString("op") == "transcript" }
        answered = asked.size
        val at = msg.optInt("offset").let { if (it < 0) maxOf(0, transcript.size + it) else if (it > transcript.size) 0 else it }
        val limit = msg.optInt("limit", 1 shl 20)
        var most = at
        var end = at
        while (end == at && most < transcript.size) {
            most = minOf(transcript.size, most + limit)
            end = most
            while (end > at && transcript[end - 1] != '\n'.code.toByte()) end--
        }
        then(JSONObject().put("op", "transcript").put("offset", at).put("next", end).put("size", transcript.size)
            .put("data", Base64.getEncoder().encodeToString(transcript.copyOfRange(at, end))))
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun shown(chat: Chat) = chat.lines.map { it.text.split(" ")[1].toInt() }

    @Before fun start() {
        Mesh.app = RuntimeEnvironment.getApplication()
        LinkCache.start(tmp.root)
        conns["h"] = host
    }

    @After fun end() {
        Mesh.closeAll()
        conns.remove("h")
        Mesh.sessions.remove("h")
    }

    @Test fun itsEndIsReadInPlaceOfAllItMissed() {
        transcript = rows(0, 100)
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        assertEquals((0 until 100).toList(), shown(chat))
        transcript += rows(100, 5_000)
        listed()
        chat.atEnd = true
        Mesh.read(chat)
        assertEquals(transcript.size - 400_000L, reads().last())
        assertEquals(100, chat.lines.size) // (as it was till its end's here)
        answer()
        assertEquals(2, reads().size)
        assertEquals(4_999, shown(chat).last())
        assertEquals((shown(chat).first()..4_999).toList(), shown(chat))
        assertTrue(chat.earlier.value)
        assertEquals(transcript.size.toLong(), chat.offset)
    }

    @Test fun whatsMissedIsReadOnWhileItsReadFurtherUpOrIsLittle() {
        transcript = rows(0, 100)
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        val was = transcript.size.toLong()
        transcript += rows(100, 500)
        listed()
        chat.atEnd = true
        Mesh.read(chat)
        assertEquals(was, reads().last()) // (little)
        answer()
        val then = transcript.size.toLong()
        transcript += rows(500, 3_000)
        listed()
        chat.atEnd = false
        Mesh.read(chat)
        assertEquals(then, reads().last()) // (further up)
        while (chat.offset < transcript.size) answer()
        assertEquals((0 until 3_000).toList(), shown(chat))
    }

    @Test fun aSizeOnlyItsReplySaysIsGoneBy() { // (the app just started: listed as it was when it was last left)
        transcript = rows(0, 100)
        listed()
        val chat = Mesh.openChat("h", "s")
        transcript += rows(100, 9_000)
        answer()
        assertEquals(listOf(0L, transcript.size - 400_000L), reads())
        chat.atEnd = false
        answer()
        assertEquals(2, reads().size)
        assertEquals(8_999, shown(chat).last())
    }

    @Test fun aLastLineStillBeingWrittenIsntAskedForAgainAndAgain() {
        transcript = rows(0, 3) + """{"type":"assis""".toByteArray()
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        answer()
        assertEquals(2, reads().size)
        assertTrue(chat.loaded.value)
        assertFalse(chat.reading)
    }

    private fun parts() = asked.filter { it.first.has("limit") }.map { it.first.optLong("offset") }

    /** What LinkCache's asked of it done, and what it told the main thread. */
    private fun kept() {
        val io = LinkCache::class.java.getDeclaredField("io").apply { isAccessible = true }.get(LinkCache) as java.util.concurrent.ExecutorService
        io.submit {}.get()
        shadowOf(Looper.getMainLooper()).idle()
    }

    /** All that's before what's read of chat read, a part at a time: how many of them its host was asked for. */
    private fun toItsStart(chat: Chat): Int {
        val before = parts().size
        var goes = 0
        while (chat.earlier.value) {
            check(goes++ < 50) { "never at its start: ${chat.start}" }
            Mesh.readEarlier(chat)
            kept()
            while (asked.size > answered) { answer(); kept() }
        }
        return parts().size - before
    }

    @Test fun whatsReadFurtherUpIsKeptAndNotAskedForAgain() {
        transcript = rows(0, 2_000)
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        assertEquals(5, toItsStart(chat))
        assertEquals((0 until 2_000).toList(), shown(chat))
        assertEquals(chat.lines.size, chat.lines.map { it.key }.toSet().size)
        Mesh.closeAll()
        transcript += rows(2_000, 2_010)
        listed()
        val again = Mesh.openChat("h", "s")
        kept()
        answer()
        assertEquals(0, toItsStart(again))
        assertEquals((0 until 2_010).toList(), shown(again))
    }

    @Test fun aLineLongerThanAPartIsReadWhole() {
        transcript = rows(0, 5) + row(5, 900_000) + rows(6, 500)
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        toItsStart(chat)
        assertEquals((0 until 500).toList(), shown(chat))
        Mesh.closeAll()
        val again = Mesh.openChat("h", "s")
        kept()
        answer()
        assertEquals(0, toItsStart(again))
        assertEquals((0 until 500).toList(), shown(again))
    }

    @Test fun onlyWhatEndsWhereWhatsKeptStartsIsPutBeforeIt() {
        fun before(until: Long, most: Long): Pair<Long, String>? {
            var got: Pair<Long, ByteArray>? = null
            LinkCache.chat("h", "k", most, until) { got = it }
            kept()
            return got?.let { it.first to String(it.second) }
        }
        LinkCache.keep("h", "k", 100, "eleven\ntwelve\n".toByteArray(), 0, fresh = true)
        LinkCache.keepBefore("h", "k", 80, "elsewhere\n".toByteArray(), 0) // (ends at 90)
        LinkCache.keepBefore("h", "k", 96, "cut\nten\n".toByteArray(), 4)
        assertEquals(96L to "ten\neleven\n", before(107, 1_000))
        assertEquals(100L to "eleven\n", before(107, 9))
        assertEquals(96L to "ten\neleven\n", before(107, 3)) // (its last line longer than what is asked for: more of it)
        assertEquals(null, before(96, 1_000))
        assertEquals(null, before(115, 1_000))
    }

    @Test fun whatEndsInALongLineIsKeptToo() {
        transcript = rows(0, 5) + row(5, 900_000)
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        toItsStart(chat)
        Mesh.closeAll()
        val again = Mesh.openChat("h", "s")
        kept()
        assertEquals(5, shown(again).last()) // (nothing said by its host yet)
        assertEquals(transcript.size.toLong(), again.offset)
    }

    @Test fun itemsAreCountedAsTheyreDrawn() {
        val chat = Chat("h", "s")
        fun call(id: String, name: String) { chat.calls.byId[id] = Call(id, name, JSONObject()); chat.lines.add(Line("call", id)) }
        chat.lines.add(Line("you", "Hello"))
        call("a", "Bash"); call("b", "Read"); call("ask", "mcp__chat__ask_user"); call("c", "Bash"); call("told", "mcp__mesh__message_chat")
        chat.lines.add(Line("bot", "Done"))
        assertEquals(listOf(0, 1, 1, 2, 3, 4, 5), chat.lines.indices.map { itemIndex(chat, it) })
        assertEquals(1 to "a", itemOf(chat.lines, chat.calls, "b"))
        assertEquals(3 to null, itemOf(chat.lines, chat.calls, "c"))
    }

    /** A subagent's lines, as its own transcript has them (a side chain's). */
    private fun agentRows(from: Int, to: Int) = String(rows(from, to)).replace("{\"type\":\"assistant\"", "{\"isSidechain\":true,\"type\":\"assistant\"").toByteArray()

    @Test fun aSubagentsTranscriptIsReadFromItsEndAndBackAsItsScrolledUpTo() {
        transcript = agentRows(0, 2_000)
        val a = Subagent("toolu_1", "Look around", "Explore", "Look around the shop").apply { agentId.value = "a1"; status.value = "running" }
        val chat = Mesh.openChat("h", "s")
        asked.clear()
        val page = Mesh.agentPage(chat, a)
        Mesh.read(page)
        assertEquals("agent-a1.jsonl", asked.last().first.optString("agent"))
        assertTrue(reads().last() < 0)
        answer()
        assertTrue(page.came)
        assertEquals(1_999, shown(page).last())
        assertTrue(shown(page).size in 10..60) // (a screenful or more, not all of it)
        assertEquals(shown(page), agentLines(page).map { it.text.split(" ")[1].toInt() }) // (its prompt's before what's read)
        assertTrue(chat.lines.isEmpty())

        transcript += agentRows(2_000, 2_005) // (it goes on)
        Mesh.read(page)
        answer()
        assertEquals(2_004, shown(page).last())

        page.prepended = { _, _ -> }
        while (page.earlier.value) {
            val had = shown(page).first()
            Mesh.readEarlier(page)
            assertEquals("agent-a1.jsonl", asked.last().first.optString("agent"))
            answer()
            assertTrue(shown(page).first() < had)
        }
        assertEquals((0 until 2_005).toList(), shown(page))
        assertEquals("Look around the shop", agentLines(page).first().text)
        Mesh.leaveAgentPage(page)
        assertTrue(page.lines.isEmpty())
    }

    @Test fun aSubagentsTranscriptWrittenAnewIsReadAnew() {
        transcript = agentRows(0, 200)
        val page = Mesh.agentPage(Mesh.openChat("h", "s"), Subagent("toolu_1", "Look", "", "").apply { agentId.value = "a1" })
        Mesh.read(page)
        answer()
        transcript = agentRows(500, 510)
        Mesh.read(page)
        answer()
        answer()
        assertEquals((500 until 510).toList(), shown(page))
        Mesh.leaveAgentPage(page)
    }

    @Test fun aLinkGoneAsASubagentsReadIsntTakenForItsEnd() {
        transcript = agentRows(0, 20)
        val page = Mesh.agentPage(Mesh.openChat("h", "s"), Subagent("toolu_1", "Look", "", "").apply { agentId.value = "a1"; status.value = "completed" })
        Mesh.read(page)
        asked.last().second(Msg.Error(error = Connection.WENT).json())
        shadowOf(Looper.getMainLooper()).idle()
        assertFalse(page.came || page.reading)
        Mesh.read(page)
        answer()
        assertTrue(page.came)
        assertEquals((0 until 20).toList(), shown(page))
        Mesh.leaveAgentPage(page)
    }

    @Test fun aSubagentsLongLineStillBeingWrittenIsReadOnceItsWhole() {
        val line = String(agentRows(3, 4)).replace("Line 3 ", "Line 3 " + "y".repeat(60_000))
        transcript = agentRows(0, 3) + line.dropLast(10).toByteArray()
        val page = Mesh.agentPage(Mesh.openChat("h", "s"), Subagent("toolu_1", "Look", "", "").apply { agentId.value = "a1" })
        page.prepended = { _, _ -> }
        Mesh.read(page)
        answer()
        transcript = agentRows(0, 3) + line.toByteArray()
        Mesh.read(page)
        answer()
        while (page.earlier.value) {
            Mesh.readEarlier(page)
            answer()
        }
        assertEquals((0 until 4).toList(), shown(page))
        Mesh.leaveAgentPage(page)
    }

    @Test fun aSubagentsPageIsReadAnewFromAHostThatsBackAsAnOlderOne() = kotlinx.coroutines.runBlocking {
        transcript = agentRows(0, 200)
        val a = Subagent("toolu_1", "Look", "", "").apply { agentId.value = "a1" }
        val page = Mesh.agentPage(Mesh.openChat("h", "s"), a)
        val feed = SubagentFeed(a, page)
        Mesh.read(page)
        answer()
        assertTrue(page.earlier.value)
        page.readingEarlier = true
        assertFalse(feed.request("s").getJSONObject("have").has("agent-a1.jsonl"))
        feed.take(Msg.SubagentsReply(session = "s", more = false, files = listOf(Msg.SubagentFile(name = "agent-a1.jsonl", size = transcript.size,
            mtime = 1, offset = 0, next = transcript.size, data = Base64.getEncoder().encodeToString(transcript)))))
        assertEquals((0 until 200).toList(), shown(page))
        assertFalse(page.earlier.value || page.readingEarlier)
        assertEquals(transcript.size, feed.request("s").getJSONObject("have").getJSONArray("agent-a1.jsonl").getInt(0))
        Mesh.leaveAgentPage(page)
    }

    @Test fun whyATurnFailedWaitsForAReadThatWorked() {
        transcript = rows(0, 3)
        listed()
        val chat = Mesh.openChat("h", "s")
        answer()
        transcript += rows(3, 4)
        chat.turnEnds.add(FailedTurn(JSONObject().put("is_error", true).put("result", "no room"), transcript.size.toLong()))
        Mesh.read(chat)
        asked.last().second(JSONObject().put("op", "error").put("error", "went"))
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(3, chat.lines.size)
        Mesh.read(chat)
        answer()
        assertEquals(5, chat.lines.size)
        assertEquals(Wording.ChatNotes.turnError(why = "no room"), chat.lines.last().text)
    }
}
