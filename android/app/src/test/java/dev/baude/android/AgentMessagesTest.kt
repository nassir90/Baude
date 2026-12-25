package dev.baude.android

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.drawn
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.parts
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowToast

/** Messages between agents, at the end that sends them and the one that gets them: who, where, what became of one, and
 * the chat its line opens. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AgentMessagesTest {
    private val opened = ArrayList<Pair<String, String>>()
    private val opener = Meta.opener

    private lateinit var activity: ComponentActivity

    @Before fun up() {
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        // (a host as it is: known here by one id, by itself, and to the others of its mesh, by another)
        FixtureConnection.up(activity, Host(id = "here1", name = "studio", user = "dev", address = "studio.example"))
            .info = Msg.Info(id = OWN, name = "studio")
        list("idle")
        Meta.opener = { h, s -> opened.add(h to s) }
    }

    @After fun down() {
        Meta.opener = opener
        TaskLinks.pending = null
        FixtureConnection.down()
        Mesh.sessions.clear()
    }

    private fun list(state: String) {
        Mesh.sessions["here1"] = listOf(Msg.Session(id = "a1b2c3d4", title = "Plan the beds", state = state),
            Msg.Session(id = "n3w", state = "idle"), Msg.Session(id = "b0t", state = "idle", bot = Msg.BotListing(name = "Juniper")))
    }

    @Test fun fromOpensThatChat() { // (a message's sender names its host by the host's own id)
        openSender(OWN, "a1b2c3d4", null, null)
        assertEquals(listOf("here1" to "a1b2c3d4"), opened)
        openSender(OWN, "b0t", "water", "r1")
        assertEquals("its run's page, where the chat's drawn from", listOf("here1", "b0t", "water", "r1"), TaskLinks.pending)
        openSender(OWN, "g0ne", null, null)
        assertEquals("a chat that isn't listed any more: no empty page of it", 2, opened.size)
        assertEquals("This chat on studio isn't listed here yet", ShadowToast.getTextOfLatestToast())
        openSender("0ther-h0st", "x", null, null)
        assertEquals("nor of a host that isn't reached from here", 2, opened.size)
        assertEquals("This chat isn't listed here yet", ShadowToast.getTextOfLatestToast())
        FixtureConnection.down()
        openSender(OWN, "a1b2c3d4", null, null)
        assertEquals("its host switched off: as it was last listed", "here1" to "a1b2c3d4", opened.last())
    }

    private fun sent(session: String = "a1b2c3d4", host: String? = null, wait: Boolean = true, result: String? = null, failed: Boolean = false) =
        Call("m", "mcp__mesh__message_chat", JSONObject().put("session", session).put("text", "Six posts?").put("wait", wait).put("host", host))
            .also { if (result != null) it.result(result, failed, emptyList()) }.let { messageLine(it) }

    private fun says(l: MessageLine) = l.after.joinToString(" · ")

    @Test fun toSaysWhoAndWhere() {
        sent().let { l ->
            assertEquals("Plan the beds", l.who)
            assertEquals("studio", l.host)
            assertEquals("here1" to "a1b2c3d4", l.at?.let { it.hostId to it.id })
            assertEquals("waiting for its answer", says(l))
        }
        assertEquals("sending", says(sent(wait = false)))
        assertEquals("its host by name, though it was given by id", "studio", sent(host = OWN).host)
        sent("Juniper", result = """{"session": "b0t", "host_name": "studio", "answer": "It is."}""").let { l -> // (a Bot, by its name)
            assertEquals("Juniper", l.who)
            assertEquals("here1" to "b0t", l.at?.let { it.hostId to it.id })
            assertEquals("It is.", l.answer)
            assertEquals(true, l.whole)
            assertEquals("", says(l))
        }
        assertEquals("New session", sent("n3w").who) // (no title yet)
        val nulls = Call("m", "mcp__mesh__message_chat", JSONObject().put("session", "99887766-5544").put("host", JSONObject.NULL))
        assertNull(messageLine(nulls).host)
        sent("99887766-5544").let { l -> // (not listed here)
            assertEquals("Chat 99887766", l.who)
            assertNull(l.at)
        }
    }

    @Test fun whatBecameOfIt() {
        fun after(reply: String) = says(sent(result = reply))
        assertEquals("", after("""{"sent": true}"""))
        assertEquals("the wait ran out", after("""{"expired": true}"""))
        assertEquals("lost the connection to its host before it answered", after("""{"lost": true, "error": "gone"}"""))
        assertEquals("its claude exited (1)", after("""{"exited": 1}"""))
        assertEquals("", after("""{"exited": null}"""))
        assertEquals("interrupted", after("""{"interrupted": "stopped"}"""))
        assertEquals("stopped waiting for it", after("""{"still_working": true}"""))
        fun out(resets: Double) { Mesh.sessions["here1"] = listOf(Msg.Session(id = "a1b2c3d4", state = "idle", accountExhausted = true, accountResets = resets)) }
        val now = System.currentTimeMillis() / 1000.0
        out(now + 60)
        assertEquals("waiting for its subscription", after("""{"waiting": "it's out"}"""))
        out(now - 60)
        assertEquals("its subscription back since", "", after("""{"waiting": "it's out"}"""))
        list("working")
        assertEquals("still working", after("""{"still_working": true, "said_so_far": "Half"}"""))
        assertEquals("Half" to false, sent(result = """{"still_working": true, "said_so_far": "Half"}""").let { it.answer to it.whole })
        list("waiting")
        assertEquals("waiting for an answer", after("""{"still_working": true}"""))
        list("idle")
        val cut = Call("c", "mcp__mesh__message_chat", JSONObject().put("session", "a1b2c3d4")).also { it.state = "interrupted" }
        assertEquals("interrupted", says(messageLine(cut)))
        // (Codex's, inside an MCP result)
        assertEquals("Yes", sent(result = """{"content": [{"type": "text", "text": "{\"answer\": \"Yes\"}"}]}""").answer)
    }

    @Test fun whyItWasntSent() {
        for (l in listOf(sent(result = "this chat\nisn't there", failed = true), sent(result = """{"error": "this chat isn't there"}"""))) {
            assertEquals("this chat isn't there", l.failure)
            assertEquals("couldn't send", says(l))
            assertNull(l.answer)
        }
        assertNull("lost once it was sent: not a message that wasn't", sent(result = """{"lost": true, "error": "gone"}""").failure)
    }

    /** One cut short, drawn as the others are, not as a red card of a tool's; its answer said under it, apart. */
    @Test fun drawnAsABubble() {
        freshCompose()
        val cut = Call("c", "mcp__mesh__message_chat", JSONObject().put("session", "a1b2c3d4").put("text", "Six posts?")).also { it.state = "interrupted" }
        val told = Call("t", "mcp__mesh__message_chat", JSONObject().put("session", "b0t").put("text", "Is it full?"))
        told.result("""{"session": "b0t", "answer": null, "still_working": true, "said_so_far": "Half full"}""", false, emptyList())
        activity.setContent { BaudeTheme { Column { for (c in listOf(cut, told)) ToolCard(c, null, {}, null) } } }
        drawn(activity.window.decorView)
        val texts = parts(activity.window.decorView).flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty() }.map { it.text }
        assertEquals(listOf("to Plan the beds on studio · interrupted", "Six posts?", "J", "to Juniper on studio · stopped waiting for it",
            "Is it full?", "What it had said so far", "Half full"), texts)
    }

    private companion object {
        const val OWN = "0wn-1d-0f-the-h0st"
    }
}
