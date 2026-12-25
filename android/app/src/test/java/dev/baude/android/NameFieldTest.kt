package dev.baude.android

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.parts
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.time.Duration

/** The dialogs' text entry: a name to change opens selected, so what's typed replaces it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-notnight-xxhdpi")
class NameFieldTest {
    private lateinit var activity: ComponentActivity
    private val text = mutableStateOf("studio")

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
    }

    private fun idle() = repeat(4) { Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofMillis(16)) }

    private fun mount(focus: Boolean) {
        activity.setContent { BaudeTheme { NameField(text.value, { text.value = it }, "Name", onDone = {}, focus = focus) } }
        idle()
    }

    private fun field() = parts(activity.window.decorView, merged = true).single { SemanticsProperties.EditableText in it.config }.config
    private fun selected() = field()[SemanticsProperties.TextSelectionRange]
    private fun shown() = field()[SemanticsProperties.EditableText].text

    @Test fun aNameToChangeOpensSelected() {
        mount(focus = true)
        assertEquals(TextRange(0, 6), selected())
        field()[SemanticsActions.InsertTextAtCursor].action!!(AnnotatedString("harbor"))
        idle()
        assertEquals("harbor", text.value)
        assertEquals("harbor", shown())
    }

    @Test fun oneNotFocusedIsntSelected() {
        mount(focus = false)
        assertEquals(TextRange(6), selected())
    }

    @Test fun whatsSetFromOutsideIsShown() {
        mount(focus = true)
        text.value = "~/projects"
        idle()
        assertEquals("~/projects", shown())
        text.value = ""
        idle()
        assertEquals("", shown())
    }
}
