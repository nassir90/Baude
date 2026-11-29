package dev.baude.android.screenshots

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.weight
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.baude.android.Adwaita
import dev.baude.android.BaudeTheme
import dev.baude.android.BottomBar
import dev.baude.android.LocalBaude
import dev.baude.android.Page
import dev.baude.android.Type
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

/** Right bar navigation studies, using the app's actual Compose theme and BottomBar. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35])
class RightbarIdeas {
    private val out = File(System.getenv("RIGHTBAR_OUT")?.ifBlank { null } ?: "build/screenshots/rightbar")

    @Composable private fun line(title: String, detail: String = "") {
        val c = LocalBaude.current
        Column(Modifier.fillMaxWidth().background(c.frame, RoundedCornerShape(12.dp)).padding(14.dp)) {
            Text(title, style = Type.body, color = c.fg)
            if (detail.isNotEmpty()) Text(detail, style = Type.caption, color = c.dim)
        }
    }

    @Composable private fun study(kind: String) {
        val c = LocalBaude.current
        val pages = when (kind) {
            "groups" -> listOf(Page("chat", "Chat", Adwaita.Claude), Page("work", "Work", Adwaita.SystemUsers),
                Page("explore", "Explore", Adwaita.Folder), Page("activity", "Activity", Adwaita.UtilitiesTerminal))
            "pins" -> listOf(Page("chat", "Chat", Adwaita.Claude), Page("meta", "Meta", Adwaita.Meta),
                Page("files", "Files", Adwaita.Folder), Page("tasks", "Tasks", Adwaita.Alarm),
                Page("more", "More", Adwaita.ViewMore))
            "context" -> listOf(Page("chat", "Chat", Adwaita.Claude), Page("agents", "Agents", Adwaita.SystemUsers),
                Page("processes", "Processes", Adwaita.UtilitiesTerminal), Page("browser", "Browser", Adwaita.WebBrowser),
                Page("all", "All", Adwaita.ViewMore))
            else -> listOf(Page("chat", "Chat", Adwaita.Claude), Page("files", "Files", Adwaita.Folder),
                Page("search", "Pages", Adwaita.SystemSearch))
        }
        Column(Modifier.fillMaxSize().background(c.inside)) {
            Text("Right bar ideas", modifier = Modifier.fillMaxWidth().background(c.frame).padding(17.dp),
                style = Type.body.copy(fontWeight = FontWeight.Bold), color = c.fg)
            Column(Modifier.weight(1f).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                val title = when (kind) {
                    "groups" -> "Work"
                    "pins" -> "Files"
                    "context" -> "Here now"
                    else -> "Jump to a page"
                }
                Text(title, style = Type.body.copy(fontWeight = FontWeight.Bold), color = c.fg)
                Text(when (kind) {
                    "groups" -> "Pages grouped by purpose"
                    "pins" -> "Your pinned pages stay in the bar"
                    "context" -> "Pages follow what is happening"
                    else -> "Search from anywhere"
                }, style = Type.caption, color = c.dim)
                when (kind) {
                    "groups" -> {
                        line("Meta", "The helper for this chat")
                        line("Memory", "This Bot's notes")
                        line("Tasks", "Scripts and schedules")
                        line("Subagents", "2 open")
                    }
                    "pins" -> {
                        line("☆  Pin this page", "Keep it in the bottom bar")
                        line("Current folder", "~/projects/Baude")
                        Text("More pages", style = Type.body, color = c.fg)
                        line("Browser")
                        line("Processes", "1 running")
                        line("Side questions")
                    }
                    "context" -> {
                        line("Subagents", "2 working")
                        line("Processes", "1 running")
                        line("Browser", "Last used 2 min ago")
                        Text("Always available", style = Type.body, color = c.fg)
                        line("Meta")
                        line("All pages…", "11 pages")
                    }
                    else -> {
                        line("⌕   fi", "Find a page…")
                        line("Files", "Current folder")
                        line("Artifacts", "Shared in this chat")
                        line("Git", "Branch history")
                        Text("Recent: Tasks  ·  Browser  ·  Memory", style = Type.caption, color = c.dim)
                    }
                }
            }
            BottomBar(pages, if (kind == "launcher") 2 else 1) { }
        }
    }

    @Test fun render() {
        val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        out.mkdirs()
        for (kind in listOf("groups", "pins", "context", "launcher")) {
            activity.setContent { BaudeTheme { study(kind) } }
            captureScreenRoboImage(File(out, "$kind-phone.png").path)
        }
    }
}
