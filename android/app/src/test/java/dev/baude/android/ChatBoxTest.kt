package dev.baude.android

import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.drawn
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.parts
import dev.baude.android.screenshots.roots
import java.io.File
import java.time.Duration
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** A chat's box and its find bar: what's written there as the page around it changes, and each match brought into sight. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w400dp-h800dp")
class ChatBoxTest {
    private lateinit var activity: ComponentActivity
    private lateinit var chat: Chat
    private val screen get() = activity.window.decorView

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Queue.loadDrafts(activity.filesDir)
        FixtureConnection.up(activity, Host(id = "h1", name = "studio", user = "dev", address = "studio.example"))
        Mesh.sessions["h1"] = listOf(Msg.Session(id = "beds", title = "Beds", cwd = "/garden", state = "idle"))
        chat = Chat("h1", "beds") // (no other test's: its place is kept)
    }

    @After fun down() {
        activity.finish()
        FixtureConnection.down()
        Mesh.sessions.clear()
        Mesh.drafts.clear()
        Find.open.clear()
        Find.query.clear()
        Find.at.clear()
    }

    private fun boxes() = parts(screen).filter { it.config.getOrNull(SemanticsActions.SetText) != null }
    private fun written(n: SemanticsNode) = n.config.getOrNull(SemanticsProperties.EditableText)?.text
    private fun write(n: SemanticsNode, text: String) {
        n.config[SemanticsActions.SetText].action!!(AnnotatedString(text))
        drawn(screen)
    }

    /** The phone on its side, its pages put beside the chat and away again: the chat's drawn in another place. */
    @Test fun writtenAsThePagesOpenBesideIt() {
        var beside by mutableStateOf(false)
        activity.setContent { BaudeTheme {
            if (beside) Row { Box(Modifier.width(200.dp).fillMaxHeight()) { ChatPage(chat, "Beds") } }
            else Box(Modifier.fillMaxWidth()) { ChatPage(chat, "Beds") }
        } }
        drawn(screen)
        write(boxes().single(), "Water the north bed")
        for (now in listOf(true, false)) {
            beside = now
            drawn(screen)
            assertEquals("beside: $now", "Water the north bed", written(boxes().single()))
        }
        assertEquals("Water the north bed", chat.typed)
    }

    @Test fun metasBoxAsTheAppsMadeAgain() {
        val meta = Chat("h1", "m1").also { it.sender = { _, _ -> } }
        meta.typed = "Which hosts are up?"
        Queue.save(meta)
        val kept = File(activity.filesDir, "drafts")
        val until = System.currentTimeMillis() + 5000 // (written on a thread of its own)
        while (kept.listFiles().orEmpty().none { it.name.endsWith(".json") } && System.currentTimeMillis() < until) Thread.sleep(20)
        Mesh.drafts.clear()
        Queue.loadDrafts(activity.filesDir)
        assertEquals("whatever its conversation's on now", "Which hosts are up?", Queue.takeMeta())
        assertEquals(null, Queue.takeMeta())
    }

    /** Drawn a frame at a time, each laid out, as a phone does: find goes by where a match is drawn. */
    private fun stepped() = repeat(60) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
        roots(screen).forEach { it.measureAndLayoutForTest() }
    }

    private fun find(words: String) {
        Find.query[Find.key(chat)] = words
        Find.open[Find.key(chat)] = true
        activity.setContent { BaudeTheme { ChatPage(chat, "Beds") } }
        stepped()
    }

    @Test fun foundAgainItsWordsAreSelected() {
        find("trellis")
        val field = boxes().first { written(it) == "trellis" }
        assertEquals("what's typed next goes in their place", TextRange(0, 7), field.config[SemanticsProperties.TextSelectionRange])
    }

    /** Where text's drawn on the screen, if any of it is in sight. */
    private fun seen(text: String) = parts(screen).firstOrNull { n ->
        n.config.getOrNull(SemanticsProperties.Text)?.any { text in it.text } == true && n.boundsInRoot.height > 0 }?.boundsInRoot

    @Test fun eachMatchIsInSight() {
        chat.lines.add(Line("you", "Where does the trellis go?"))
        chat.lines.add(Line("bot", (1..60).joinToString("\n\n") { if (it == 40) "A second trellis here." else "Bed $it is dug." } +
            "\n\n```\n" + (1..80).joinToString("\n") { "row_$it = 1" } + "\ntrellis = 180\n```"))
        find("trellis")
        val bar = boxes().first { written(it) == "trellis" }.boundsInRoot.bottom
        val box = boxes().first { written(it) != "trellis" }.boundsInRoot.top
        fun inSight(what: String, text: String) {
            val at = seen(text)
            assertTrue("$what: $at between $bar and $box", at != null && at.top >= bar && at.bottom <= box)
        }
        inSight("the chat's very first message, below the bar", "Where does")
        for ((n, text) in listOf(1 to "A second trellis", 0 to "Where does", 1 to "A second trellis")) {
            Find.at[Find.key(chat)] = n
            stepped()
            inSight("match $n", text)
        }
        Find.at[Find.key(chat)] = 2
        stepped()
        val code = seen("trellis = 180")
        assertTrue("the code block's end in sight, its own scrolling too: $code", code != null && code.bottom <= box)
    }

    /** Where a long message was being read, its pages put beside the chat: the same words, drawn narrower. */
    @Test fun itsPlaceAsThePagesOpenBesideIt() {
        chat.lines.add(Line("you", "How are the beds laid out?"))
        chat.lines.add(Line("bot", (1..80).joinToString("\n\n") { "Bed $it is dug over, watered well and left to stand for a day before the next one." }))
        chat.lines.add(Line("you", "Thanks"))
        chat.loaded.value = true
        var beside by mutableStateOf(false)
        activity.setContent { BaudeTheme {
            if (beside) Row { Box(Modifier.width(220.dp).fillMaxHeight()) { ChatPage(chat, "Beds") } }
            else Box(Modifier.fillMaxWidth()) { ChatPage(chat, "Beds") }
        } }
        stepped()
        Find.query[Find.key(chat)] = "Bed 40 "
        Find.open[Find.key(chat)] = true
        stepped()
        Find.open[Find.key(chat)] = false
        stepped()
        fun top() = (1..80).first { seen("Bed $it ") != null }
        val before = top()
        assertTrue("$before", before in 20..40)
        for (now in listOf(true, false)) {
            beside = now
            stepped()
            assertTrue("beside $now: from Bed $before, not ${top()}", kotlin.math.abs(top() - before) <= 1)
        }
    }

    /** A chat opened by a listing from before its turn: its call was taken for cut short, and goes on. */
    @Test fun aCallGoesOnOnceItsChatIsListedAtWork() {
        val calls = ChatCalls()
        val lines = ArrayList<Line>()
        fun call(id: String) = took(calls, lines, Line("call", "", said = JSONObject().put("id", id).put("name", "Bash").put("input", JSONObject())))
        call("old")
        settle(calls, "idle")
        lines.add(Line("you", "Build it"))
        call("new")
        settle(calls, "idle")
        assertEquals("interrupted", calls.byId["new"]!!.state)
        listed(calls, lines, working = true)
        assertEquals("running", calls.byId["new"]!!.state)
        assertEquals("an earlier turn's stays cut", "interrupted", calls.byId["old"]!!.state)
        listed(calls, lines, working = false)
        settle(calls, "idle")
        listed(calls, lines, working = true) // (the next turn, before what you wrote for it is read)
        assertEquals("one whose turn ended stays so", "interrupted", calls.byId["new"]!!.state)
        call("stopped")
        settle(calls, "idle")
        took(calls, lines, Line("stopped", ""))
        listed(calls, lines, working = true)
        assertEquals("and one that was stopped", "interrupted", calls.byId["stopped"]!!.state)
    }
}
