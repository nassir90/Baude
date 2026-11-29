package dev.baude.android

import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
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
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowChoreographer
import java.time.Duration

/** Send Feedback's add-capture control: a flat + icon button with its accessibility label (BaudeInternal#398). */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-notnight-xxhdpi")
class FeedbackScreenTest {
    private lateinit var activity: ComponentActivity

    @Before fun up() {
        ShadowChoreographer.setPaused(true)
        ShadowChoreographer.setFrameDelay(Duration.ofMillis(16))
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        FeedbackDraft.clear()
    }

    @After fun down() {
        FeedbackDraft.clear()
        Mesh.hosts.clear()
        Mesh.sessions.clear()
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

    private fun mount(capture: () -> Unit = {}) {
        activity.setContent { BaudeTheme { FeedbackScreen(listOf("screen: contacts"), back = {}, capture = capture) } }
        repeat(4) { Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofMillis(16)) }
    }

    @Test fun addCaptureIsIconButtonWithAccessibilityLabel() {
        var captured = 0
        mount { captured += 1 }
        val all = nodes()
        val add = all.single { n ->
            n.config.getOrElse(SemanticsProperties.ContentDescription) { emptyList() }.contains(Wording.Feedback.addCapture)
        }
        // Icon-only control: its accessibility text is not drawn as a button label.
        assertTrue(all.none { n ->
            n.config.getOrElse(SemanticsProperties.Text) { emptyList() }.any { Wording.Feedback.addCapture in it.text }
        })
        assertFalse(SemanticsProperties.Disabled in add.config)
        add.config[SemanticsActions.OnClick].action!!.invoke()
        assertEquals(1, captured)
    }

    @Test fun addCaptureDisablesAtFourCaptures() {
        repeat(4) { FeedbackDraft.captures.add(JSONObject().put("png", "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")) }
        mount()
        val add = nodes().single { n ->
            n.config.getOrElse(SemanticsProperties.ContentDescription) { emptyList() }.contains(Wording.Feedback.addCapture)
        }
        assertTrue(SemanticsProperties.Disabled in add.config)
    }
}
