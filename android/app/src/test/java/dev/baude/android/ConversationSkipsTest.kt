package dev.baude.android

import android.os.Looper
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.settle
import java.time.Duration
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** A chat's page composes its conversation again only for what's changed in it: not for what's typed in the box, and
 * what in it goes by its host's connection keeps up by itself. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w400dp-h800dp")
class ConversationSkipsTest {
    private lateinit var activity: ComponentActivity
    private lateinit var host: FixtureConnection
    private lateinit var chat: Chat

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        host = FixtureConnection.up(activity, Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example"))
        Mesh.sessions["h1"] = listOf(Msg.Session(id = "a", title = "Tidy up", cwd = "/home/dev/garden", state = "idle",
            model = "codex/gpt-5", mode = "default"))
        chat = Chat("h1", "a")
        repeat(6) { chat.lines.add(Line(if (it % 2 == 0) "you" else "bot", "Line $it")) }
    }

    @After fun down() {
        activity.finish()
        FixtureConnection.down()
        Mesh.sessions.clear()
    }

    private fun show() {
        activity.setContent { BaudeTheme { ChatPage(chat, "Tidy up") } }
        drawn()
    }

    /** What's changed composed and laid out: a list composes its items only as it's laid out. */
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

    /** Every text on the page, and what's in its box. */
    private fun texts(): List<String> = roots(activity.window.decorView)
        .flatMap { walk(it.semanticsOwner.unmergedRootSemanticsNode) }
        .flatMap { n ->
            n.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } +
                listOfNotNull(n.config.getOrNull(SemanticsProperties.EditableText)?.text)
        }

    private fun takes(vararg ops: String) {
        host.info = Msg.Info.from(host.info!!.json().put("ops", JSONArray(ops.toList())))
    }

    @Test fun notComposedAsYouType() {
        show()
        assertTrue("the conversation's on the page", "Line 5" in texts())
        val before = conversationsDrawn
        assertTrue("and was composed", before > 0)
        for (word in listOf("one", "two", "three")) {
            chat.draft.value = word
            drawn()
            assertTrue("the box has $word: ${texts()}", texts().any { it.endsWith(word) })
        }
        assertEquals("composed again as the box changed", before, conversationsDrawn)
        chat.lines.add(Line("bot", "Line 6"))
        drawn()
        assertTrue("what's said is still drawn: ${texts()}", "Line 6" in texts())
    }

    /** A long chat's end is the first of it drawn, whether its lines are there already or come once the page is up. */
    @Test fun opensAtItsEnd() {
        for (late in listOf(false, true)) {
            chat = Chat("h1", "a")
            fun fill() = repeat(200) { chat.lines.add(Line(if (it % 2 == 0) "you" else "bot", "Line $it")) }
            if (!late) fill()
            activity.setContent { BaudeTheme { ChatPage(chat, "Tidy up") } }
            if (late) { drawn(); fill(); Snapshot.sendApplyNotifications() }
            val seen = LinkedHashSet<String>() // (every line laid out on the way, a frame at a time)
            var frames = 0
            while (frames++ < 100 && "Line 199" !in seen) {
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
                roots(activity.window.decorView).forEach { it.measureAndLayoutForTest() }
                seen += texts().filter { it.startsWith("Line ") }
            }
            assertTrue("late $late: its last line drawn: $seen", "Line 199" in seen)
            assertTrue("late $late: and none far above it: $seen", seen.all { it.removePrefix("Line ").toInt() > 100 })
            drawn()
            assertTrue("late $late: still there: ${texts()}", "Line 199" in texts())
        }
    }

    @Test fun permissionKeepsUpWithItsHost() {
        takes("send")
        chat.asks.add(Ask("r1", "Bash", JSONObject().put("command", "ls"), null))
        show()
        val always = Wording.Asks.alwaysAllow(tool = toolTitle("Bash"))
        assertTrue("asked: ${texts()}", Wording.Common.allow in texts())
        assertFalse(always in texts())
        assertFalse(Wording.Circumvent.button in texts())
        takes("send", "always_allow", "circumvent")
        Mesh.tick.value++ // (as Mesh says a connection's changed)
        drawn()
        assertTrue("its host takes always_allow now: ${texts()}", always in texts())
        assertTrue("and circumvent: ${texts()}", Wording.Circumvent.button in texts())
    }
}
