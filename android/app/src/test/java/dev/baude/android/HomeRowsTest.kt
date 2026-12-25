package dev.baude.android

import android.graphics.Bitmap.CompressFormat.PNG
import android.graphics.Canvas
import android.view.View
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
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

    /** Whether each row ends in the yellow dot. */
    private fun dots(): List<Boolean> {
        val v = activity.window.decorView
        val b = createBitmap(v.width, v.height).also { v.draw(Canvas(it)) }
        val waiting = (0 until b.height).filter { y -> (b.width * 3 / 4 until b.width).any { x -> b.getPixel(x, y) == WAITING_INK } }
        return items().map { r -> // (each by where its name is)
            val at = parts(v).first { it.config.getOrNull(SemanticsProperties.Text)?.any { t -> t.text == if (r.bot != null) "Juniper" else "Pond pump" } == true }.boundsInRoot
            waiting.any { it.toFloat() in at.top..at.bottom }
        }
    }

    @Test fun asLongAsItsHostsThere() {
        draw(items())
        assertEquals(listOf(false, false), items().map(::dim))
        assertEquals("a Bot cut short waits on you as a chat does", listOf(true, true), dots())
    }

    @Test fun itsHostIsDeactivated() {
        Mesh.deactivated.add("h1")
        draw(items(asleep = true))
        assertEquals(listOf(true, true), items().map(::dim))
        assertEquals("no dot", listOf(false, false), dots())
        assertEquals("its name and nothing else", listOf("Pond pump", "J", "Juniper"), words())
        assertEquals("studio is deactivated", hostState("h1"))
    }

    @Test fun itsSubscriptionIsDisabled() {
        draw(items(asleep = true))
        assertEquals(listOf(true, true), items(asleep = true).map(::dim))
        assertEquals(2, words().count { it == Wording.Sidebar.subscriptionDisabled })
        assertEquals("the dot greyed", listOf(false, false), dots())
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

private val WAITING_INK = 0xFFE5A50A.toInt()
