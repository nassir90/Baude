package dev.baude.android

import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.settle
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What's written and attached stays in the box as the chat under it changes: another model, another host
 * (BaudeInternal#815). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w400dp-h800dp")
class CarryBoxTest {
    private lateinit var activity: ComponentActivity
    private val picture = Picked("garden.png", "image/png", byteArrayOf(1, 2, 3))
    private val refused = "codex/gpt-refused"
    private var opened: String? = null
    private var started = 0
    private val said = ArrayList<String>()
    private val asked = HashMap<String, String>()

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Queue.loadDrafts(activity.filesDir)
        // (its host starts each new chat, named for its model, but refused's)
        for (h in listOf("h1", "h2")) FixtureConnection.up(activity, Host(id = h, name = h, user = "dev", address = "$h.example")) { msg ->
            if (msg.optString("op") != Op.START) null
            else if (msg.optString("model") == refused) JSONObject().put("op", Op.ERROR).put("error", "no such model")
            else JSONObject().put("op", Op.STARTED).put("session", JSONObject().put("id", "on ${msg.optString("model").ifEmpty { "its own, ${++started}" }}"))
        }
        Mesh.sessions["h1"] = listOf(Msg.Session(id = "new", cwd = "/home/dev/garden", state = "idle", model = "sonnet", draft = true))
    }

    @After fun down() {
        activity.finish()
        FixtureConnection.down()
        Mesh.sessions.clear()
        Mesh.drafts.clear()
        Shares.returns = false
    }

    private val here: (String, String) -> Unit = { _, sid -> opened = sid } // (its screen's)

    private fun written() = Mesh.openChat("h1", "new").also {
        it.openers.add(here)
        it.typed = "What grows here?"
        it.files.add(picture)
    }

    private fun pick(model: String) = pickModel("h1", "new", Mesh.session("h1", "new")!!, model, emptyList(), asked, { said += it },
        here, {})

    private fun boxOf(sid: String) = Mesh.openChat("h1", sid, hold = false).let { it.draft.value to it.files.map { f -> f.name } }

    @Test fun anotherMakersModel() {
        val old = written()
        Shares.returns = true
        pick("codex/gpt-5.4")
        settle()
        assertEquals("on codex/gpt-5.4", opened)
        assertEquals("What grows here?" to listOf("garden.png"), boxOf("on codex/gpt-5.4"))
        assertEquals("moved, not copied", "" to 0, old.typed to old.files.size)
        assertTrue("back still goes to the app it was shared from", Shares.returns)
        Mesh.release(old)
        assertTrue("nothing kept of it under the old one", "h1/new" !in Mesh.drafts)
    }

    @Test fun twoPickedQuickly() {
        written()
        pick("codex/gpt-5.4")
        pick("codex/gpt-5.4-mini")
        settle()
        assertEquals("the last picked", "on codex/gpt-5.4-mini", opened)
        assertEquals("What grows here?" to listOf("garden.png"), boxOf("on codex/gpt-5.4-mini"))
    }

    @Test fun itsHostSaysNo() {
        val old = written()
        pick(refused)
        settle()
        assertTrue("said why: $said", said.single().contains("no such model"))
        assertEquals("What grows here?" to 1, old.typed to old.files.size)
    }

    /** A big picture is still being read as the model's changed: it goes to the new chat. */
    @Test fun stillBeingRead() {
        val old = written()
        val going = Taking(old, 1).also { old.taking.add(it) }
        pick("codex/gpt-5.4")
        settle()
        val new = Mesh.openChat("h1", "on codex/gpt-5.4", hold = false)
        assertEquals(new, going.chat)
        assertEquals("waited for there, not here", 1 to 0, new.taking.size to old.taking.size)
    }

    /** The chat left before its host answered: nothing opens, and its box is kept. */
    @Test fun leftMeanwhile() {
        val old = written()
        pick("codex/gpt-5.4")
        old.openers.remove(here)
        Mesh.release(old)
        settle()
        assertEquals(null, opened)
        assertEquals("What grows here?" to listOf("garden.png"), boxOf("new"))
    }

    /** The phone turned before its host answered: the chat's screen, made again, opens it. */
    @Test fun turnedMeanwhile() {
        val before = written()
        pick("codex/gpt-5.4")
        before.openers.remove(here)
        Mesh.release(before)
        var again: String? = null
        Mesh.openChat("h1", "new").openers.add { _, sid -> again = sid }
        settle()
        assertEquals(null to "on codex/gpt-5.4", opened to again)
        assertEquals("What grows here?" to listOf("garden.png"), boxOf("on codex/gpt-5.4"))
    }

    /** One of the same maker picked before the other's chat was there: this chat, on it, is stayed in. */
    @Test fun changedMyMind() {
        val old = written()
        pick("codex/gpt-5.4")
        pick("haiku")
        settle()
        assertEquals(null, opened)
        assertEquals("What grows here?" to 1, old.typed to old.files.size)
    }

    /** New chat, for one its host no longer has, tapped twice: the box is in the one that opens. */
    @Test fun newChatTwice() {
        val old = written()
        Mesh.sessions["h1"] = emptyList()
        repeat(2) { newChatOn(old, here, carry = true) }
        settle()
        assertEquals("What grows here?" to listOf("garden.png"), boxOf(opened!!))
    }

    /** A file picker closed with nothing picked: nothing's waited for. */
    @Test fun nothingPicked() {
        val chat = written()
        take(activity, chat, emptyList())
        assertEquals(0, chat.taking.size)
    }

    /** A chat on the page moves to another host (a machine reached another way): its box is as it was. */
    @Test fun itsHostChanges() {
        val chat = Mesh.openChat("h1", "new")
        activity.setContent { BaudeTheme { ChatPage(chat, "New session") } }
        chat.draft.value = "What grows here?"
        drawn()
        assertEquals(listOf("What grows here?"), boxes())
        Mesh.sessions["h2"] = Mesh.sessions["h1"]!!
        chat.hostId = "h2"
        drawn()
        assertEquals(listOf("What grows here?"), boxes())
        assertEquals("What grows here?", chat.typed)
    }

    private fun drawn() {
        settle()
        roots(activity.window.decorView).forEach { it.measureAndLayoutForTest() }
        settle()
    }

    private fun roots(v: View): List<RootForTest> = when (v) {
        is RootForTest -> listOf(v)
        is ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
        else -> emptyList()
    }

    private fun walk(n: SemanticsNode): List<SemanticsNode> = listOf(n) + n.children.flatMap(::walk)

    private fun boxes(): List<String> = roots(activity.window.decorView).flatMap { walk(it.semanticsOwner.unmergedRootSemanticsNode) }
        .mapNotNull { it.config.getOrNull(SemanticsProperties.EditableText)?.text }
}
