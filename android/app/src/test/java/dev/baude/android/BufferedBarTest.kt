package dev.baude.android

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.github.takahirom.roborazzi.captureRoboImage
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.settle
import java.io.File
import java.util.Base64
import kotlin.concurrent.thread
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
import org.robolectric.annotation.GraphicsMode

/** The bar of a video that's still coming shows what of it is here (BaudeInternal#772). */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h120dp-xxhdpi")
class BufferedBarTest {
    private lateinit var activity: ComponentActivity
    private val size = HostFile.PART * 10

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        val host = Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example")
        Mesh.hosts.add(host)
        FixtureConnection.up(Mesh.app, host) { m ->
            if (m.optString("op") != "read_file") null
            else {
                val at = m.optInt("offset")
                val to = minOf(size, at + m.getInt("limit"))
                JSONObject().put("op", "file").put("size", size).put("truncated", to < size).put("data", Base64.getEncoder().encodeToString(ByteArray(to - at)))
            }
        }
    }

    @After fun down() {
        FixtureConnection.down()
        Mesh.hosts.clear()
        File(Mesh.app.cacheDir, "linked").deleteRecursively()
    }

    private fun till(ok: () -> Boolean) {
        val since = System.nanoTime()
        while (!ok()) {
            assertTrue("never came", System.nanoTime() - since < 20_000_000_000)
            // (the clock moved on too: a frame that's due holds the rest back till it's drawn)
            shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(16))
            Thread.sleep(1)
        }
    }

    private fun read(file: HostFile, part: Int) {
        val t = thread { file.read(part.toLong() * HostFile.PART, ByteArray(1), 0, 1) }
        till { !t.isAlive }
    }

    private fun drawn(play: MediaPlay, name: String) {
        activity.setContent { BaudeTheme { Box(Modifier.fillMaxWidth().background(Color.Black).padding(16.dp)) {
            PlayBar(play, "film.mp4", Color.White, LocalBaude.current.accent, 180_000, mute = true)
        } } }
        settle()
        System.getenv("BAUDE_BAR_SHOTS")?.let { activity.window.decorView.captureRoboImage("$it/$name.png") }
    }

    @Test fun whatsHereIsInItsBar() {
        val file = HostFiles.of("h1", "/home/dev/garden/photos/film.mp4", "s1", "bar")
        val play = MediaPlay(file)
        assertEquals(emptyList<Pair<Float, Float>>(), file.here())
        read(file, 0) // (and the two after it)
        till { file.here() == listOf(0f to 0.3f) }
        play.at = 27_000
        drawn(play, "before")
        play.tick()
        assertEquals(listOf(0f to 0.3f), play.here)
        drawn(play, "after")
        read(file, 7) // (moved on: what's between isn't fetched)
        till { file.here() == listOf(0f to 0.3f, 0.7f to 1f) }
        play.tick()
        play.at = 128_000
        drawn(play, "after-seek")
        for (n in 3..6) read(file, n)
        till { file.whole }
        play.tick()
        assertEquals("all of it here: a plain bar", emptyList<Pair<Float, Float>>(), play.here)
    }
}
