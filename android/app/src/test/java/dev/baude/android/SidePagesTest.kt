package dev.baude.android

import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.dp
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.drawn
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.parts
import dev.baude.android.screenshots.settle
import org.json.JSONArray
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
import java.io.File
import java.time.Duration

/** The pages beside a chat: Git's branch list, the chat's buttons over the pages a swipe turns, and the Kubernetes
 * categories' icons. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w400dp-h800dp")
class SidePagesTest {
    private lateinit var activity: ComponentActivity

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
    }

    @After fun down() {
        Mesh.sessions.clear()
        FixtureConnection.down()
    }

    /** Every window's parts: a menu is in one of its own. */
    private fun everything() = windows().onEach(::drawn).flatMap { parts(it, merged = true) }

    private fun windows(): List<View> {
        val g = Class.forName("android.view.WindowManagerGlobal")
        @Suppress("UNCHECKED_CAST")
        return (g.getDeclaredField("mViews").apply { isAccessible = true }.get(g.getMethod("getInstance").invoke(null)) as List<View>).toList()
    }

    private fun SemanticsNode.words() = config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }
    private fun SemanticsNode.about() = config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()

    private fun press(what: String, hold: Boolean = false) {
        val at = everything().last { (what in it.words() || what in it.about()) && it.config.getOrNull(SemanticsActions.OnClick) != null }
        at.config[if (hold) SemanticsActions.OnLongClick else SemanticsActions.OnClick].action!!()
        settle()
    }

    /** What the host's asked for, and answers: the branches asked for, else the chat's own and main. */
    private val asked = ArrayList<Pair<List<String>?, Boolean>>()

    private fun git(cwd: String = "/home/dev/garden") {
        fun branch(name: String) = JSONObject().put("rev", name).put("name", name).put("label", name).put("touched", true)
        FixtureConnection.up(activity, Host(id = "here3", name = "studio", user = "dev", address = "studio.example")) { msg ->
            if (msg.optString("op") != "git" || msg.optString("what") != "page") null
            else {
                val revs = msg.optJSONArray("revs")?.let { a -> List(a.length()) { a.getString(it) } }
                val every = msg.optBoolean("every")
                asked.add(revs to every)
                JSONObject().put("op", "git").put("what", "page").put("top", "/home/dev/garden").put("mine", "fix/upload-retry")
                    .put("branches", JSONArray(listOf(branch("main"), branch("fix/upload-retry"), branch("docs"))))
                    .put("picked", JSONArray(revs ?: listOf("main", "fix/upload-retry"))).put("every", every).put("commits", JSONArray())
            }
        }
        Mesh.sessions["here3"] = listOf(Msg.Session(id = "work", state = "idle", cwd = cwd))
        GitPages.prepare("here3", "work", null, false)
        activity.setContent { BaudeTheme { GitPage("here3", "work", here = true, openPage = {}) } }
        settle()
    }

    @Test fun theBranchesShown() {
        git()
        fun button() = everything().first { n -> n.about().any { it.startsWith(Wording.Git.branchesTip) } }.words()
        fun ticked() = everything().filter { it.config.getOrNull(SemanticsProperties.Selected) == true }.flatMap { it.words() }.filter { it != "✦" }
        assertEquals("the chat's own by name, then how many more", listOf("fix/upload-retry", Wording.Git.moreBranches(n = 1)), button())
        press(Wording.Git.showEveryBranch)
        assertEquals(listOf(Wording.Git.every), button())
        press(Wording.Git.every)
        val mine = everything().filter { Wording.Git.thisChat in it.about() }
        assertEquals("the chat's own is marked", listOf("fix/upload-retry"), mine.flatMap { it.words() }.filter { it != "✦" })
        assertEquals("none of them alone", emptyList<String>(), ticked())
        press("docs")
        press("main", hold = true)
        assertEquals(listOf("main", "docs"), ticked())
        asked.clear()
        windows().last().let { it.onTouchEvent(MotionEvent.obtain(0, 0, MotionEvent.ACTION_DOWN, -9f, -9f, 0)) } // (beside the menu)
        settle()
        assertEquals("those two, and every one no more", listOf(listOf("docs", "main") to false), asked)
        assertEquals(listOf("docs", Wording.Git.moreBranches(n = 1)), button())
    }

    /** The folder's named only when it isn't the chat's. */
    @Test fun theFolderShown() {
        fun named() = everything().flatMap { it.words() }.filter { "garden" in it }
        git()
        assertEquals(emptyList<String>(), named())
        activity.setContent {}
        settle()
        git("/home/dev/shed")
        GitPages.of("here3", "work").pinned = "/home/dev/garden" // (opened from a link)
        settle()
        assertEquals(1, named().size)
    }

    /** The chat's buttons, wider than the screen, over pages a swipe turns: a long swipe along them only scrolls them. */
    @OptIn(ExperimentalFoundationApi::class)
    @Test fun aSwipeAlongTheButtons() {
        val pages = PagerState { 3 }
        var wide = 900.dp
        fun show() {
            activity.setContent {
                BaudeTheme {
                    HorizontalPager(pages) {
                        Column(Modifier.fillMaxSize()) { ControlsRow(false) { Box(Modifier.width(wide).height(40.dp)) } }
                    }
                }
            }
            drawn(activity.window.decorView)
        }
        show()
        repeat(4) { swipe(20f) }
        assertEquals("the page stays", 0, pages.currentPage)
        swipe(400f)
        assertEquals("a swipe under them turns it", 1, pages.currentPage)
        wide = 100.dp
        activity.setContent {}
        settle()
        show()
        swipe(20f)
        assertEquals("all of them in view: a swipe there turns it too", 2, pages.currentPage)
    }

    private fun swipe(y: Float) {
        val down = SystemClock.uptimeMillis()
        fun touch(action: Int, x: Float) {
            val e = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0)
            activity.window.decorView.dispatchTouchEvent(e)
            e.recycle()
            shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(16))
        }
        touch(MotionEvent.ACTION_DOWN, 380f)
        for (x in 360 downTo 20 step 20) touch(MotionEvent.ACTION_MOVE, x.toFloat())
        touch(MotionEvent.ACTION_UP, 20f)
        repeat(3) { settle() }
    }

    /** Each category the host can name has its own drawing here, made from the desktop's. */
    @Test fun aCategorysIcon() {
        val names = File("../../schema/icons/kube").list()!!.filter { it.endsWith(".svg") }.map { it.removeSuffix(".svg") }
        assertTrue(names.isNotEmpty())
        assertEquals(emptyList<String>(), names.filter { kubeIcon(it) == null })
        assertEquals("none twice", names.size, names.map { kubeIcon(it)!!.name }.toSet().size)
    }
}
