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

/** A host's chats listed in parts (Mesh.heard): shown as they come, and what needs them all done once they have. */
@RunWith(RobolectricTestRunner::class)
class ListingPartsTest {
    @get:Rule val tmp = TemporaryFolder()
    private val asked = ArrayList<Pair<JSONObject, (JSONObject) -> Unit>>()

    private val host = object : Connection(RuntimeEnvironment.getApplication(), Place.Direct(Host(id = "h", name = "shop", user = "dev", address = "shop.example")),
        identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {}) {
        init { state = "up" }
        override fun start() {}
        override fun stop() {}
        override fun send(msg: JSONObject) = true
        override fun request(msg: JSONObject, then: (JSONObject) -> Unit) { asked.add(msg to then) }
    }

    private fun field(name: String) = Mesh::class.java.getDeclaredField(name).apply { isAccessible = true }
    @Suppress("UNCHECKED_CAST")
    private val conns get() = field("conns").get(Mesh) as HashMap<String, Connection>
    private fun of(op: String) = asked.filter { it.first.optString("op") == op }
    private fun reads() = of("transcript").map { it.first.optString("session") }

    private var listing = Listing()
    private fun hear(o: JSONObject) {
        val lines = Lines((o.toString() + "\n").byteInputStream()).also { it.next() }
        Mesh::class.java.getDeclaredMethod("heard", Connection::class.java, JSONObject::class.java).apply { isAccessible = true }
            .invoke(Mesh, host, if (lines.op() == Op.SESSIONS) listing.read(lines) ?: o else o)
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun chat(id: String, said: Int) = JSONObject().put("id", id).put("title", id).put("state", "idle").put("said", said).put("size", 100)
    private fun part(more: Boolean, vararg s: JSONObject) =
        hear(JSONObject().put("op", "sessions").put("more", more).put("changed", JSONArray(s.toList())))
    private fun ids() = Mesh.sessions["h"].orEmpty().map { it.id }

    @Before fun start() {
        Mesh.app = RuntimeEnvironment.getApplication()
        LinkCache.start(tmp.root)
        field("started").setBoolean(Mesh, true)
        conns["h"] = host
    }

    @After fun end() {
        Mesh.closeAll()
        conns.remove("h")
        Mesh.sessions.remove("h")
        field("started").setBoolean(Mesh, false)
    }

    @Test fun chatsAreListedAsTheyComeAndOneOpenIsReadAsItsPartDoes() {
        Mesh.openChat("h", "late")
        assertEquals(emptyList<String>(), reads())
        part(true, chat("new", 90))
        assertEquals(listOf("new"), ids())
        assertFalse("h" in Mesh.listed) // (one that's not in it may be yet)
        assertEquals(0, of("inbox").size)
        assertEquals(emptyList<String>(), reads()) // (its size not known: not read whole)
        part(true, chat("late", 50))
        assertEquals(listOf("late"), reads())
        part(false, chat("old", 10))
        assertEquals(listOf("new", "late", "old"), ids())
        assertTrue("h" in Mesh.listed)
    }

    @Test fun whatWasListedStaysTillAllHaveComeThoughTheLinkGoesHalfway() {
        part(false, chat("a", 30), chat("gone", 20))
        listing = Listing()
        part(true, chat("b", 40))
        assertEquals(listOf("b", "a", "gone"), ids())
        assertTrue("h" in Mesh.listed)
        listing = Listing() // (made again)
        part(true, chat("b", 40))
        part(false, chat("a", 30))
        assertEquals(listOf("b", "a"), ids())
    }

    @Test fun aBotRotatedKeepsWhatItAsksAsItsPartComes() {
        part(false, chat("bot", 30).put("rotated", 1))
        val open = Mesh.openChat("h", "bot")
        shadowOf(Looper.getMainLooper()).idle()
        listing = Listing()
        hear(JSONObject().put("op", "sessions").put("more", true).put("changed", JSONArray()))
        val now = chat("bot", 30).put("rotated", 2)
        val ask = JSONObject().put("type", "control_request").put("request_id", "r1")
            .put("request", JSONObject().put("subtype", "can_use_tool").put("tool_name", "Bash").put("input", JSONObject().put("command", "make")))
        of("attach").last().second(JSONObject().put("op", "attached").put("session", now).put("asks", JSONArray(listOf(ask))))
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(listOf("r1"), open.asks.map { it.rid })
        part(true, now)
        assertEquals(listOf("r1"), open.asks.map { it.rid })
    }

    @Test fun aTurnThatEndsBeforeItsBotIsListedIsSaidOnceAllHaveCome() {
        val notes = shadowOf(RuntimeEnvironment.getApplication().getSystemService(android.app.NotificationManager::class.java))
        shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        part(true, chat("new", 90))
        hear(JSONObject().put("op", "turn_ended").put("session", "bot").put("result", "Shelves painted").put("size", 100))
        assertEquals(0, notes.size())
        part(false, chat("bot", 10).put("bot", JSONObject().put("name", "Juniper")))
        assertEquals(1, notes.size())
    }
}
