package dev.baude.android

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import com.github.takahirom.roborazzi.captureRoboImage
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.freshCompose
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.ByteArrayOutputStream
import java.time.Duration
import java.util.Base64

/** A browser with a tab that gives no picture, watched from the phone (BaudeInternal#791): its bar and tabs used while
 * that tab's picture is waited for, and another tab's picture come as it's picked. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-notnight-xxhdpi")
class BrowserBlindTest {
    private lateinit var activity: ComponentActivity
    private val host = Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example")
    private val pages = linkedMapOf("t1" to "Seed catalogue", "t2" to "Weather for the garden")
    private var front = "t2"
    private val broken = mutableSetOf<String>()
    private val asked = ArrayList<String>() // (the browser's calls, as they came)
    private var watches = 0
    private var going = false // (a watch the host has: it takes one a connection)
    private var slow = false
    private var agent = false
    private lateinit var link: Connection
    private lateinit var heard: (Connection, JSONObject) -> Unit
    private lateinit var changed: (Connection) -> Unit

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Mesh.hosts.add(host)
        FixtureConnection.up(activity, host) { msg ->
            val call = msg.optJSONObject("call") ?: return@up null
            asked.add(listOf(call.optString("op"), call.optString("url"), call.optString("tab")).filter { it.isNotBlank() }.joinToString(" "))
            when (call.optString("op")) {
                "select_tab" -> front = call.optString("tab")
                "new_tab" -> { front = "t3"; pages["t3"] = "New tab" }
            }
            JSONObject().put("op", "emission_reply").put("result", JSONObject().put("ok", true))
        }
    }

    @After fun down() {
        FixtureConnection.down()
        Mesh.hosts.clear()
        Mesh.sessions.clear()
    }

    private fun state() = JSONObject().put("selected", front).put("agent", agent).put("tabs", JSONArray(pages.map { (id, title) ->
        JSONObject().put("tab", id).put("title", title).put("url", "https://$id.example/").put("loading", false) }))
        .put("now", JSONObject().put("url", "https://$front.example/").put("title", pages[front]).put("back", true).put("forward", false)
            .put("loading", false)).put("view", JSONArray(listOf(411, 700)))

    private fun jpeg(): String {
        val b = Bitmap.createBitmap(822, 1400, Bitmap.Config.ARGB_8888)
        val ink = Paint(Paint.ANTI_ALIAS_FLAG)
        Canvas(b).apply {
            drawColor(Color.WHITE)
            drawText(pages[front]!!, 50f, 120f, ink.apply { textSize = 52f; color = Color.DKGRAY })
            for (i in 0 until 6) drawRoundRect(50f, 190f + i * 190, 772f, 340f + i * 190, 20f, 20f, ink.apply { color = Color.rgb(214, 228, 208 + i * 6) })
        }
        return Base64.getEncoder().encodeToString(ByteArrayOutputStream().also { b.compress(Bitmap.CompressFormat.JPEG, 90, it) }.toByteArray())
    }

    private fun said(op: String) = JSONObject().put("op", op).put("req", Watch.REQ)
    private fun frame() = said(Op.EMISSION_FRAME)

    /** The page in front's no picture, said by its host: why, then that the watch is over. */
    private fun fails(ends: Boolean = true) {
        heard(link, frame().put("error", "The page didn't draw in time."))
        if (ends) ends()
    }

    private fun ends() {
        going = false
        heard(link, said(Op.EMISSION_WATCH_END))
    }

    /** The host's word on the watch just asked for: its tabs, then the page's picture, or that it gives none (at once,
     * where a real one takes three seconds, unless slow). */
    private fun answer() {
        heard(link, said(Op.EMISSION_WATCHING))
        heard(link, frame().put("state", state()))
        if (front !in broken) heard(link, frame().put("frame", watches).put("w", 822).put("h", 1400).put("jpeg", jpeg()))
        else if (!slow) fails()
    }

    private fun pass(ms: Long) {
        Snapshot.sendApplyNotifications()
        val main = Shadows.shadowOf(android.os.Looper.getMainLooper())
        main.idleFor(Duration.ofMillis(ms))
        // (what it changed laid out and drawn: the tabs, laid out as they're measured, are there only once that's done)
        repeat(3) {
            repeat(4) { Snapshot.sendApplyNotifications(); main.idleFor(Duration.ofMillis(16)) }
            activity.window.decorView.draw(Canvas(Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)))
        }
    }

    /** The page's size told, as it is once it's stood still for 0.3 s (a coroutine's wait: the real clock's). */
    private fun settled() {
        pass(16)
        Thread.sleep(500)
        pass(16)
    }

    private fun open() {
        link = object : Connection(activity, Place.Phone, { _, _ -> }, { null }, { _, _ -> }, false, {}) {
            override fun send(msg: JSONObject): Boolean {
                if (msg.optString("op") == Op.EMISSION_WATCH) {
                    assertFalse("a second watch on the connection", going)
                    going = true
                    watches++
                    answer()
                }
                return true
            }
        }
        activity.setContent { BaudeTheme { BrowserPage("h1", "a", "Garden", true, connect = { _, h, c -> heard = h; changed = c; link }) } }
        pass(16)
        link.state = "up"
        changed(link)
        pass(400)
    }

    private fun nodes(): List<SemanticsNode> {
        fun roots(v: View): List<RootForTest> = when (v) {
            is RootForTest -> listOf(v)
            is ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun walk(n: SemanticsNode): List<SemanticsNode> = listOf(n) + n.children.flatMap { walk(it) }
        return roots(activity.window.decorView).flatMap { walk(it.semanticsOwner.rootSemanticsNode) }
    }

    private fun said(n: SemanticsNode) = n.config.getOrElse(SemanticsProperties.ContentDescription) { emptyList() } +
        n.config.getOrElse(SemanticsProperties.Text) { emptyList() }.map { it.text }
    private fun button(name: String) = nodes().let { all -> all.firstOrNull { name in said(it) && SemanticsActions.OnClick in it.config }
        ?: throw AssertionError("no \"$name\" among ${all.map(::said).filter { it.isNotEmpty() }}") }
    private fun off(name: String) = SemanticsProperties.Disabled in button(name).config
    private fun tap(name: String) {
        if (!off(name)) button(name).config[SemanticsActions.OnClick].action!!.invoke()
        pass(16)
    }
    private fun picture(name: String) = activity.window.decorView.captureRoboImage("build/screenshots/browser/$name.png")

    @Test fun aTabWithNoPictureLeavesTheBarAndTheOtherTabs() {
        open()
        assertFalse(off(Wording.Browser.reload))
        // (the tab in front stops giving a picture, tried again after longer and longer waits)
        broken += "t1"
        tap("Seed catalogue")
        assertEquals("select_tab t1", asked.last())
        fails()
        pass(3_000 + 6_000 + 12_000 + 24_000 + 1_000)
        picture("791-retrying")
        val before = watches
        val offered = listOf(Wording.Browser.back, Wording.Browser.reload, Wording.Browser.newTab, "Weather for the garden")
        assertEquals(offered, offered.filterNot(::off))
        assertTrue(off(Wording.Browser.forward)) // (nowhere to go on to, as ever)
        tap(Wording.Browser.reload)
        assertEquals("navigate reload t1", asked.last())
        assertEquals(before + 1, watches) // (looked at again as it's read again, not up to a minute later)
        tap("Weather for the garden")
        pass(16)
        picture("791-other-tab")
        assertEquals("select_tab t2", asked.last())
        assertEquals(before + 2, watches)
        assertTrue(shown("Weather for the garden"))
        pass(60_000)
        assertEquals(before + 2, watches)
    }

    private fun shown(title: String) = nodes().any { title in it.config.getOrElse(SemanticsProperties.ContentDescription) { emptyList() } }

    /** The host's word that a watch failed, then that it's over: another tab picked between them. */
    @Test fun aTabPickedJustBeforeTheFailedWatchsEndIsSeen() {
        open()
        broken += "t1"
        tap("Seed catalogue")
        fails(ends = false)
        pass(16)
        val before = watches
        tap("Weather for the garden")
        assertEquals(before, watches)
        ends()
        pass(16)
        assertEquals(before + 1, watches)
        assertTrue(shown("Weather for the garden"))
        pass(60_000)
        assertEquals(before + 1, watches)
    }

    @Test fun aTabPickedWhileThePageIsTriedAgainIsSeenOnceThatsFailed() {
        open()
        broken += "t1"
        tap("Seed catalogue")
        fails()
        slow = true
        pass(3_000)
        val before = watches
        tap("Weather for the garden")
        assertEquals(before, watches)
        fails()
        pass(16)
        assertEquals(before + 1, watches)
        assertTrue(shown("Weather for the garden"))
    }

    /** A page that gives no picture may not answer either: nothing's asked of it by itself, for a tab picked to wait on. */
    @Test fun aPageThatGivesNoPictureIsntResized() {
        agent = true
        open()
        settled()
        assertEquals(listOf("resize"), asked.distinct())
        broken += "t1"
        tap("Seed catalogue")
        fails()
        asked.clear()
        pass(3_000 + 6_000 + 12_000 + 1_000)
        settled()
        assertEquals(emptyList<String>(), asked)
        tap("Weather for the garden")
        settled()
        assertEquals(listOf("select_tab t2", "resize"), asked)
    }

    @Test fun aHostThatsGoneTurnsTheBarOff() {
        broken += front
        open()
        assertFalse(off(Wording.Browser.reload))
        link.state = "down"
        going = false
        changed(link)
        pass(16)
        assertTrue(off(Wording.Browser.reload))
        assertTrue(off(Wording.Browser.newTab))
        link.state = "up"
        changed(link)
        pass(16)
        assertFalse(off(Wording.Browser.reload))
    }
}
