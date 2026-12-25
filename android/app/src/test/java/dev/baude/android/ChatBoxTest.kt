package dev.baude.android

import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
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
    private val id = "beds${++made}" // (this test's alone: where a chat was left is kept from one to the next)
    private val screen get() = activity.window.decorView

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Queue.loadDrafts(activity.filesDir)
        FixtureConnection.up(activity, Host(id = "h1", name = "studio", user = "dev", address = "studio.example"))
        Mesh.sessions["h1"] = listOf(Msg.Session(id = id, title = "Beds", cwd = "/garden", state = "idle"))
        chat = Chat("h1", id)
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
        fun fresh() = Meta::class.java.getDeclaredField("loaded").apply { isAccessible = true }.set(Meta, false)
        Meta.chat = Chat("h1", "m1").also { it.sender = { _, _ -> } }
        Meta.chat.typed = "Which hosts are up?"
        Queue.save(Meta.chat)
        val kept = File(activity.filesDir, "drafts")
        val until = System.currentTimeMillis() + 5000 // (written on a thread of its own)
        while (kept.listFiles().orEmpty().none { it.name.endsWith(".json") } && System.currentTimeMillis() < until) Thread.sleep(20)
        Mesh.drafts.clear()
        Queue.loadDrafts(activity.filesDir)
        Meta.chat = Chat("", "")
        fresh()
        Meta.restore()
        assertEquals("whatever its conversation's on now", "Which hosts are up?", Meta.chat.draft.value)
        Meta.chat = Chat("", "")
        fresh()
        Meta.restore()
        assertEquals("put back once", null, Meta.chat.draft.value)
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

    /** Where text's drawn on the screen: its own words' place, not its block's, whether it's in sight or not. */
    private fun place(text: String): Rect? = parts(screen).firstNotNullOfOrNull { n ->
        val all = n.config.getOrNull(SemanticsProperties.Text)?.firstOrNull { text in it.text } ?: return@firstNotNullOfOrNull null
        val laid = ArrayList<TextLayoutResult>()
        n.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(laid)
        val at = all.text.indexOf(text)
        laid.firstOrNull()?.getPathForRange(at, at + text.length)?.getBounds()?.translate(n.positionInRoot)
    }

    /** The words shaded as the match stepped to, with what's after them. */
    private fun current() = parts(screen).flatMap { n -> n.config.getOrNull(SemanticsProperties.Text).orEmpty() }.flatMap { t ->
        t.spanStyles.filter { kotlin.math.abs(it.item.background.alpha - 0.5f) < 0.01f }.map { t.text.substring(it.start).take(12) }
    }

    private fun step(n: Int) {
        Find.at[Find.key(chat)] = n
        stepped()
    }

    private fun inSight(what: String, text: String) {
        val bar = boxes().first { written(it) == Find.query[Find.key(chat)] }.boundsInRoot.bottom
        val foot = boxes().first { written(it) != Find.query[Find.key(chat)] }.boundsInRoot.top
        val at = place(text)
        assertTrue("$what: $at between $bar and $foot", at != null && at.top >= bar && at.bottom <= foot)
        assertTrue("$what: $at across", at!!.left >= 0 && at.right <= screen.width)
        assertEquals("$what: the only one shaded so", 1, current().size)
        assertTrue("$what: ${current()}", current().single().startsWith(text.take(6)))
    }

    @Test fun eachMatchIsInSight() {
        val far = "x".repeat(120)
        chat.lines.add(Line("you", "trellis: where does it go?"))
        chat.lines.add(Line("bot", (1..60).joinToString("\n\n") { if (it == 40) "trellis two, [there](https://garden.example/trellis)." else "Bed $it is dug." } +
            "\n\n```\ntrellis_a = 1\n" + (1..80).joinToString("\n") { "row_$it = 1" } + "\n$far trellis_b = 180\n```\n\n| Part | Count |\n|---|---|\n| Post | trellis c |"))
        find("trellis")
        assertEquals("a link's address isn't drawn, so isn't found", 5, findMatches(chat, "trellis", null).size)
        val all = listOf("trellis: where", "trellis two", "trellis_a", "trellis_b", "trellis c")
        inSight("the chat's very first message", all[0])
        for (n in listOf(1, 2, 3, 4, 3, 2, 1, 0)) { // (down, and back up: a code block's first line isn't under the bar)
            step(n)
            inSight("match $n", all[n])
        }
    }

    /** A long message from another agent, cut under Show more: the match past the cut is shown. */
    @Test fun aMatchPastTheCutIsInSight() {
        val head = "<baude-sender kind=\"bot\" name=\"Juniper\">A message from Juniper</baude-sender>\n\n"
        val line = Line("you", head + (1..60).joinToString("\n\n") { if (it == 50) "Juniper's own bed." else "Bed $it is dug." }, "u1")
        chat.lines.add(line)
        chat.lines.add(Line("bot", "Thanks."))
        chat.senders["u1"] = Msg.StoredSender(name = "Juniper", kind = "bot")
        find("Juniper")
        assertEquals("not the line its agent alone reads", 1, findMatches(chat, "Juniper", null).size)
        inSight("past the cut", "Juniper's own")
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
        fun top() = (1..80).first { n -> parts(screen).any { p ->
            p.boundsInRoot.height > 0 && p.config.getOrNull(SemanticsProperties.Text)?.any { it.text.startsWith("Bed $n ") } == true } }
        val before = top()
        assertTrue("$before", before in 20..40)
        for (now in listOf(true, false)) {
            beside = now
            stepped()
            assertTrue("beside $now: from Bed $before, not ${top()}", kotlin.math.abs(top() - before) <= 1)
        }
    }

    /** Two panes on one chat, one closed: the other's place is still kept as it goes. */
    @Test fun itsPlaceAfterAnotherPaneOfItCloses() {
        chat.lines.add(Line("bot", (1..80).joinToString("\n\n") { "Bed $it is dug." }))
        chat.lines.add(Line("you", "Thanks"))
        chat.loaded.value = true
        val shown = mutableStateListOf(1, 2)
        activity.setContent { BaudeTheme { Row { for (n in shown) key(n) { Box(Modifier.width(190.dp).fillMaxHeight()) { ChatPage(chat, "Beds") } } } } }
        stepped()
        Find.query[Find.key(chat)] = "Bed 40 "
        Find.open[Find.key(chat)] = true
        stepped()
        Find.open[Find.key(chat)] = false
        stepped()
        shown.remove(2)
        stepped()
        ChatPlaces.keep("h1/$id", LazyListState(), true) // (what the other left, gone: only its own can be there now)
        shown.remove(1)
        stepped()
        assertTrue("kept as it went", ChatPlaces.left("h1/$id") != null)
    }

    /** A chat opened by a listing from before its turn: its call was taken for cut short, and goes on. */
    @Test fun aCallGoesOnOnceItsChatIsListedAtWork() {
        fun call(id: String) = Mesh.take(chat, listOf(Line("call", "", said = JSONObject().put("id", id).put("name", "Bash").put("input", JSONObject()))))
        fun state(id: String) = chat.calls.byId[id]!!.state
        fun you(text: String) = Mesh.take(chat, listOf(Line("you", text, text)))
        call("died") // (its host ended in it: no word of that)
        settle(chat.calls, "idle")
        listed(chat.calls, chat.lines, working = true) // (what you've sent, listed at work before it's read)
        you("Build it")
        assertEquals("an earlier turn's, once your message is read", "interrupted", state("died"))
        call("new")
        settle(chat.calls, "idle")
        assertEquals("interrupted", state("new"))
        listed(chat.calls, chat.lines, working = true)
        assertEquals("running", state("new"))
        assertEquals("interrupted", state("died"))
        listed(chat.calls, chat.lines, working = false)
        settle(chat.calls, "idle")
        listed(chat.calls, chat.lines, working = true) // (the next turn, before what you wrote for it is read)
        assertEquals("one whose turn ended stays so", "interrupted", state("new"))
        call("stopped")
        settle(chat.calls, "idle")
        Mesh.take(chat, listOf(Line("stopped", "")))
        listed(chat.calls, chat.lines, working = true)
        assertEquals("and one that was stopped", "interrupted", state("stopped"))
        call("cut") // (its host ended in it, and its chat was at work again before it was ever listed idle)
        you("Watch it")
        assertEquals("one with no result as you write again", "interrupted", state("cut"))
        call("behind")
        chat.calls.byId["behind"]!!.state = "background"
        settle(chat.calls, "stopped")
        listed(chat.calls, chat.lines, working = true)
        assertEquals("one in the background isn't taken for one running", "interrupted", state("behind"))
    }

    private companion object {
        var made = 0
    }
}
