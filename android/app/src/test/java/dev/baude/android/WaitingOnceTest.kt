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

/** A message sent in an idle chat whose subscription is out: its host queues it, and it's shown once, as waiting
 * (BaudeInternal#794: shown as sent too). */
@RunWith(RobolectricTestRunner::class)
class WaitingOnceTest {
    @get:Rule val tmp = TemporaryFolder()
    private val asked = java.util.Collections.synchronizedList(ArrayList<Pair<JSONObject, (JSONObject) -> Unit>>())
    private var rev = 0

    private val host = object : Connection(RuntimeEnvironment.getApplication(), Place.Direct(Host(id = "h", name = "shop", user = "dev", address = "shop.example")),
        identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {}) {
        init { state = "up" }
        override fun start() {}
        override fun stop() {}
        override fun send(msg: JSONObject) = true
        override fun request(msg: JSONObject, then: (JSONObject) -> Unit) { asked.add(msg to then) }
    }

    @Suppress("UNCHECKED_CAST")
    private val conns get() = Mesh::class.java.getDeclaredField("conns").apply { isAccessible = true }.get(Mesh) as HashMap<String, Connection>

    @Before fun start() {
        Mesh.app = RuntimeEnvironment.getApplication()
        LinkCache.start(tmp.root)
        Mesh.drafts.clear()
        Queue.loadDrafts(tmp.newFolder())
        conns["h"] = host
        Mesh.sessions["h"] = listOf(Msg.Session.from(JSONObject().put("id", "s").put("state", "idle").put("size", 0)))
    }

    @After fun end() {
        Mesh.closeAll()
        conns.remove("h")
        Mesh.sessions.remove("h")
        Mesh.drafts.clear()
    }

    private fun inputs() = synchronized(asked) { asked.filter { it.first.optString("op") == "input" } }

    /** What's written sent: the message as its host was asked to take it (made on a thread of its own). */
    private fun sent(chat: Chat, text: String, files: List<Picked> = emptyList()): Pair<JSONObject, (JSONObject) -> Unit> {
        val before = inputs().size
        Queue.submit(chat, working = false, text = text, files = files)
        return next(before)
    }

    private fun next(before: Int): Pair<JSONObject, (JSONObject) -> Unit> {
        for (i in 0 until 500) {
            shadowOf(Looper.getMainLooper()).idle()
            inputs().getOrNull(before)?.let { return it }
            Thread.sleep(10)
        }
        throw AssertionError("not sent")
    }

    /** How many were sent, once anything being made to send has been. */
    private fun sentInAll(): Int {
        val io = Mesh::class.java.getDeclaredField("io").apply { isAccessible = true }.get(Mesh) as java.util.concurrent.ExecutorService
        repeat(3) {
            shadowOf(Looper.getMainLooper()).idle()
            io.submit {}.get()
        }
        shadowOf(Looper.getMainLooper()).idle()
        return inputs().size
    }

    /** What its host was asked of its queue (key: add, drop, upto). */
    private fun queueAsks(key: String) = synchronized(asked) { asked.filter { it.first.optString("op") == "queue" && it.first.has(key) } }

    private fun working(on: Boolean) {
        Mesh.sessions["h"] = listOf(Msg.Session.from(JSONObject().put("id", "s").put("state", if (on) "working" else "idle").put("size", 0)))
    }

    private fun id(m: Pair<JSONObject, (JSONObject) -> Unit>) = m.first.getJSONObject("msg").getString("uuid")

    /** Its host's queue as it says it's become. */
    private fun queue(chat: Chat, vararg turns: Pair<String, String>) = Mesh.queueIn(chat, JSONObject().put("rev", ++rev).put("turns",
        JSONArray(turns.map { (id, text) -> JSONObject().put("id", id).put("text", text).put("content", text) })))

    private fun answer(m: Pair<JSONObject, (JSONObject) -> Unit>, said: JSONObject = JSONObject().put("op", "ok")) {
        m.second(said)
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun shown(chat: Chat) = chat.sent.map { "sent ${it.text}" } + chat.queued.map { "waiting ${it.text}" }

    @Test fun shownOnceAsWaitingWhicheverItsHostSaysFirst() {
        val chat = Mesh.openChat("h", "s")
        val one = sent(chat, "count the jars")
        assertEquals(listOf("sent count the jars"), shown(chat))
        queue(chat, id(one) to "count the jars") // (its queue, then that it took it)
        assertEquals(listOf("waiting count the jars"), shown(chat))
        answer(one)
        assertEquals(listOf("waiting count the jars"), shown(chat))
        val two = sent(chat, "and the lids")
        answer(two) // (that it took it, then its queue)
        queue(chat, id(one) to "count the jars", id(two) to "and the lids")
        assertEquals(listOf("waiting count the jars", "waiting and the lids"), shown(chat))
        queue(chat) // (sent by its host, as its subscription's back)
        assertEquals(emptyList<String>(), shown(chat))
    }

    @Test fun itsFilesStayWithIt() {
        val chat = Mesh.openChat("h", "s")
        val note = Picked("notes.txt", "text/plain", "three jars".toByteArray())
        val m = sent(chat, "read this", listOf(note))
        queue(chat, id(m) to "read this\n\nnotes.txt:\n```\nthree jars\n```")
        answer(m)
        val q = chat.queued.single()
        assertEquals("read this", q.text)
        assertEquals(listOf(note), q.files)
    }

    @Test fun oneSentToAChatThatsNotWaitingStaysAsSent() {
        val chat = Mesh.openChat("h", "s")
        val m = sent(chat, "count the jars")
        answer(m)
        queue(chat)
        assertEquals(listOf("sent count the jars"), shown(chat))
    }

    @Test fun shownOnceAndNotSentAgainIfTheLinkGoesBeforeTheAnswer() {
        val chat = Mesh.openChat("h", "s")
        val m = sent(chat, "count the jars")
        queue(chat, id(m) to "count the jars")
        answer(m, Msg.Error(error = Connection.WENT).json())
        assertEquals(listOf("waiting count the jars"), shown(chat))
        val n = sentInAll()
        Queue.resend(chat)
        assertEquals(n, sentInAll())
    }

    @Test fun oneKeptToGoAgainIsItsHostsOnceItHasIt() {
        val chat = Mesh.openChat("h", "s")
        val m = sent(chat, "count the jars")
        answer(m, Msg.Error(error = Connection.WENT).json()) // (its host queued it, the answer lost)
        assertTrue(chat.queued.single().offline)
        queue(chat, id(m) to "count the jars") // (its host back)
        assertEquals(listOf("waiting count the jars"), shown(chat))
        assertFalse(chat.queued.single().offline)
        assertEquals(2, chat.queued.single().hosted)
        val n = sentInAll()
        Queue.resend(chat)
        assertEquals(n, sentInAll())
        assertEquals(listOf("waiting count the jars"), shown(chat))
    }

    @Test fun oneItsHostSaysItHasWhileItsMadeToGoAgainIsNotSentOrShownTwice() {
        val chat = Mesh.openChat("h", "s")
        val m = sent(chat, "count the jars")
        answer(m, Msg.Error(error = Connection.WENT).json())
        val n = sentInAll()
        Queue.resend(chat)
        queue(chat, id(m) to "count the jars")
        assertEquals(n, sentInAll())
        assertEquals(listOf("waiting count the jars"), shown(chat))
    }

    @Test fun oneDeletedBeforeItsAnswerIsLostStaysDeleted() {
        val chat = Mesh.openChat("h", "s")
        val m = sent(chat, "count the jars")
        queue(chat, id(m) to "count the jars")
        Queue.drop(chat, chat.queued.single())
        answer(m, Msg.Error(error = Connection.WENT).json())
        assertEquals(emptyList<String>(), shown(chat))
    }

    @Test fun oneSentNowBeforeItsHostAnsweredThatItQueuedItStaysAsSent() {
        val chat = Mesh.openChat("h", "s")
        working(true)
        Queue.submit(chat, working = true, text = "count the jars", files = emptyList())
        sentInAll()
        val add = queueAsks("add").single()
        val q = chat.queued.single()
        val before = inputs().size
        Queue.sendNow(chat, q)
        val m = next(before)
        assertEquals(q.uuid, id(m))
        queue(chat, q.uuid!! to "count the jars") // (its host's word on the add, from before the drop)
        assertEquals(listOf("sent count the jars"), shown(chat))
        val turns = JSONArray(listOf(JSONObject().put("id", q.uuid).put("text", q.text).put("content", q.text)))
        answer(add, JSONObject().put("op", "queue").put("queue", JSONObject().put("rev", rev).put("turns", turns)))
        assertEquals(listOf("sent count the jars"), shown(chat))
        answer(queueAsks("drop").single(), JSONObject().put("op", "queue").put("queue", JSONObject().put("rev", ++rev).put("turns", JSONArray())))
        assertEquals(listOf("sent count the jars"), shown(chat))
        queue(chat, q.uuid to "count the jars") // (and queued again since: its subscription's out)
        assertEquals(listOf("waiting count the jars"), shown(chat))
    }

    @Test fun sendNowOnOneWaitingIsAskedOfItsHost() {
        val chat = Mesh.openChat("h", "s")
        val m = sent(chat, "count the jars")
        queue(chat, id(m) to "count the jars")
        answer(m)
        val n = sentInAll()
        Queue.sendNow(chat, chat.queued.single())
        assertEquals(id(m), queueAsks("upto").single().first.getString("upto"))
        assertEquals(n, sentInAll())
        assertEquals(0, queueAsks("drop").size)
    }

    @Test fun oneItsHostMayHaveQueuedIsNeverJoinedWithAnother() {
        val chat = Mesh.openChat("h", "s")
        working(true)
        for (t in listOf("count the jars", "and the lids")) Queue.submit(chat, working = true, text = t, files = emptyList())
        sentInAll()
        val ids = chat.queued.map { it.uuid }
        queueAsks("add").forEach { answer(it, Msg.Error(error = Connection.WENT).json()) }
        working(false)
        val before = inputs().size
        Queue.flush(chat)
        assertEquals(before + 2, sentInAll())
        assertEquals(ids, inputs().drop(before).map { id(it) })
    }

    @Test fun oneItsHostWouldntQueueGoesIfTheTurnIsOverMeanwhile() {
        val chat = Mesh.openChat("h", "s")
        working(true)
        Queue.submit(chat, working = true, text = "count the jars", files = emptyList())
        sentInAll()
        working(false)
        Queue.flush(chat) // (the turn's end: its host's to send, as far as this phone knows)
        val before = sentInAll()
        answer(queueAsks("add").single(), Msg.Error(error = "invalid data type").json())
        assertEquals(before + 1, sentInAll())
        assertEquals(listOf("sent count the jars"), shown(chat))
    }

    @Test fun aBigFileItsHostHasIsKeptWithTheBoxItsPutBackIn() {
        val gone = java.io.File(tmp.root, "gone")
        val had = BigFile("b", gone, 9).also { it.there = "h/s" to "/srv/files/plan.bin" }
        assertEquals("h/s" to "/srv/files/plan.bin", BigFiles.read(BigFiles.json(had))?.there)
        assertEquals(null, BigFiles.read(BigFiles.json(BigFile("b", gone, 9))))
    }
}
