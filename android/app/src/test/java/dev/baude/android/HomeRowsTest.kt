package dev.baude.android

import android.graphics.Bitmap.CompressFormat.PNG
import android.graphics.Canvas
import android.view.View
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.ResolvedTextDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.createBitmap
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.parts
import dev.baude.android.screenshots.roots
import dev.baude.android.screenshots.settle
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog

/** Home's rows as the desktop's: greyed, and what's after a name, for a Bot as for a chat; and the health light. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w400dp-h800dp-xhdpi")
class HomeRowsTest {
    private lateinit var activity: ComponentActivity
    private lateinit var host: FixtureConnection

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Mesh.deactivated.clear()
        host = FixtureConnection.up(activity, Host(id = "h1", name = "studio", user = "dev", address = "studio.example"))
    }

    @After fun down() {
        activity.finish()
        Mesh.deactivated.clear()
        FixtureConnection.down()
        Mesh.sessions.clear()
        Mesh.hosts.clear()
        HomePrefs.host.value = ""
        HomePrefs.hostName.value = ""
        HealthNotices.clear()
    }

    /** A chat and a Bot, each cut short by a restart, so waiting on you. */
    private fun items(asleep: Boolean = false) = listOf(null, Msg.BotListing(name = "Juniper")).map {
        Item("h1", Msg.Session(id = it?.name ?: "chat", title = "Pond pump", state = "idle", cut = 1.0, bot = it, accountDisabled = asleep), 0)
    }

    private fun draw(rows: List<Item>) {
        activity.setContent {
            BaudeTheme { Column { for (r in rows) if (r.bot != null) BotRow(r, false) {} else SessionRow(r, emptySet(), false) {} } }
        }
        drawn(activity.window.decorView)
    }

    private fun drawn(v: View) {
        settle()
        roots(v).forEach { it.measureAndLayoutForTest() }
        settle()
    }

    private fun words(v: View = activity.window.decorView) = parts(v).flatMap {
        it.config.getOrNull(SemanticsProperties.Text).orEmpty().map { t -> t.text } + it.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()
    }

    /** The colour in the middle of where each row's dot goes; null: nothing there but the ground. */
    private fun dots(): List<Int?> {
        val v = activity.window.decorView
        val b = createBitmap(v.width, v.height).also { v.draw(Canvas(it)) }
        val fromEnd = with(activity.resources.displayMetrics) { (Tokens.Rows.padH + Tokens.Rows.end + Gap.dot / 2).value * density }
        return listOf("Pond pump", "Juniper").map { name ->
            val y = parts(v).first { n -> n.config.getOrNull(SemanticsProperties.Text)?.any { it.text == name } == true }.boundsInRoot.center.y.toInt()
            b.getPixel((b.width - fromEnd).toInt(), y).takeIf { it != b.getPixel(b.width - 1, y) }
        }
    }

    @Test fun asLongAsItsHostsThere() {
        draw(items())
        assertEquals(listOf(false, false), items().map(::dim))
        assertEquals("a Bot cut short waits on you as a chat does", listOf(WAITING_INK, WAITING_INK), dots())
    }

    @Test fun itsHostIsDeactivated() {
        Mesh.deactivated.add("h1")
        draw(items(asleep = true))
        assertEquals(listOf(true, true), items().map(::dim))
        assertEquals("no dot", listOf(null, null), dots())
        assertEquals("its name and nothing else", listOf("Pond pump", "J", "Juniper"), words())
        assertEquals("studio is deactivated", hostState("h1"))
    }

    @Test fun itsSubscriptionIsDisabled() {
        draw(items(asleep = true))
        assertEquals(listOf(true, true), items(asleep = true).map(::dim))
        assertEquals(2, words().count { it == Wording.Sidebar.subscriptionDisabled })
        val (a, b) = dots()
        assertTrue("a dot, not yellow", a != null && a != WAITING_INK)
        assertEquals("the Bot's as the chat's", a, b)
    }

    /** At its top, the list stays there as a Bot moves over the one that was first; scrolled down, it isn't moved. */
    @Test fun whatsNowFirstIsInSight() {
        Mesh.hosts.add(Host(id = "h1", name = "studio", user = "dev", address = "studio.example"))
        HomePrefs.host.value = "h1"
        HomePrefs.by.value = "folder"
        HomeScroll.reset()
        fun bots(newest: Int) = (1..40).map { Msg.Session(id = "c$it", cwd = "/garden", state = "idle", bot = Msg.BotListing(name = "Bot $it"),
            said = if (it == newest) 1000 else 100 - it, updated = if (it == newest) 1000 else 100 - it) }
        Mesh.sessions["h1"] = bots(newest = 1)
        fun home() { activity.setContent { BaudeTheme { Home(open = { _, _ -> }, feedback = {}) } }; drawn(activity.window.decorView) }
        home()
        assertTrue("${words()}", "Bot 1" in words())
        Mesh.sessions["h1"] = bots(newest = 30)
        drawn(activity.window.decorView)
        assertTrue("${words()}", "Bot 30" in words())
        activity.setContent {} // (a chat opened over it, and written in)
        settle()
        Mesh.sessions["h1"] = bots(newest = 35)
        home()
        assertTrue("${words()}", "Bot 35" in words())
        HomeScroll.list.requestScrollToItem(20)
        drawn(activity.window.decorView)
        Mesh.sessions["h1"] = bots(newest = 38)
        drawn(activity.window.decorView)
        assertFalse("where it was scrolled to: ${words()}", "Bot 38" in words())
    }

    /** The chat's own strip: what home says of its host; one not known by the name home has picked isn't called by it. */
    @Test fun aChatOpenThere() {
        fun strip(at: String): List<String> {
            activity.setContent { BaudeTheme { ChatBanner(Chat(at, "chat"), { _, _ -> }) } }
            drawn(activity.window.decorView)
            return words()
        }
        assertEquals(emptyList<String>(), strip("h1"))
        Mesh.deactivated.add("h1")
        assertEquals(listOf("studio is deactivated"), strip("h1"))
        HomePrefs.host.value = "h1"
        HomePrefs.hostName.value = "studio"
        assertFalse("studio" in strip("mesh:laptop").single())
    }

    /** A name too long: cut, its beginning kept, at the right where it starts in a right-to-left script, whatever
     * comes after; a line's end in it is a space. */
    @Test fun aNameTooLong() {
        fun line(name: String): Pair<ResolvedTextDirection, Boolean> { // (its direction, and whether its start's in sight)
            activity.setContent { BaudeTheme { Box(Modifier.width(120.dp)) { FadedLine(AnnotatedString(name), Type.body, Color.Black) } } }
            drawn(activity.window.decorView)
            val n = parts(activity.window.decorView).first { it.config.getOrNull(SemanticsProperties.Text) != null }
            val out = ArrayList<TextLayoutResult>()
            n.config[SemanticsActions.GetTextLayoutResult].action!!(out)
            assertEquals(1, out.single().lineCount)
            assertEquals("all of it, on one line", name.length, out.single().getLineEnd(0))
            val x = n.positionInRoot.x + out.single().getHorizontalPosition(0, true)
            return out.single().getParagraphDirection(0) to (x in n.boundsInRoot.left - 1..n.boundsInRoot.right + 1)
        }
        assertEquals(ResolvedTextDirection.Ltr to true, line("How often the compost heap wants turning over the winter"))
        assertEquals(ResolvedTextDirection.Rtl to true, line("תיקון the login page crashes when the network goes away"))
        assertEquals(ResolvedTextDirection.Ltr to true, line("Fix תיקון של דף הכניסה כשהרשת נעלמת לגמרי מהמסך"))
        assertEquals(ResolvedTextDirection.Ltr to true, line("One line\nand another that is far too long for the row it is in"))
    }

    /** A host with warnings: the light's a warning sign, saying how many; tapped, each of them, then Recent. */
    @Test fun aHostsWarnings() {
        toast("Couldn't rename it: no connection")
        host.info = Msg.Info(id = "h1", name = "studio", health = Msg.Health(items = listOf(
            Msg.HealthItem(kind = "memory", level = "warning"), Msg.HealthItem(kind = "disk", free = 734003200))))
        activity.setContent { BaudeTheme { HealthLight() } }
        drawn(activity.window.decorView)
        assertTrue("${words()}", Wording.Health.tipItems(n = 2) in words())
        parts(activity.window.decorView).first { it.config.getOrNull(SemanticsActions.OnClick) != null }.config[SemanticsActions.OnClick].action!!()
        settle()
        val dialog = ShadowDialog.getLatestDialog().window!!.decorView
        drawn(dialog)
        val said = words(dialog)
        for (w in listOf(Wording.Health.title(host = "studio"), Wording.Health.memoryPressure, Wording.Health.diskPressure,
            Wording.Health.recent, "Couldn't rename it: no connection")) assertTrue("$w in $said", w in said)
        assertFalse(Wording.Health.nothingYet in said)
        System.getenv("BAUDE_HOME_SHOTS")?.let { createBitmap(dialog.width, dialog.height).also { b -> dialog.draw(Canvas(b)) }.compress(PNG, 100, java.io.FileOutputStream("$it/health.png")) }
    }
}

private val WAITING_INK = Tokens.Status.waiting.toArgb()
