package dev.baude.android

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.baude.android.scene.ThemePackage
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.nio.file.Files

/** A plain skin (android/README-themes.md's "A plain skin"): no looks put on the app's surfaces, only what its keys
 * say: its buttons, avatars, shapes and greeting; a paper skin (one naming surfaces or cards) isn't plain. */
@RunWith(RobolectricTestRunner::class)
class PlainSkinTest {
    private fun skin(json: String): Skin {
        val dir = Files.createTempDirectory("skin").toFile()
        dir.resolve("skin.json").writeText(json)
        return Skin.of(ThemePackage(dir, JSONObject().put("name", "t").put("skin", "skin.json")))!!
    }

    @Test fun plainOrPaper() {
        assertTrue(skin("{}").plain)
        assertFalse(skin("""{"surfaces": {"bot": "postcard"}}""").plain)
        assertFalse(skin("""{"cards": {}}""").plain)
    }

    @Test fun keys() {
        val s = skin("""{"buttons": {"primary": "ink", "send": {"fill": "#d97757", "ink": "#ffffff", "hover": "#c6613f"}},
            "shapes": {"control": 6, "card": 10}, "welcome": {"size": 32}, "working": {"motion": "pulse"}}""")
        assertTrue(s.primary!!.themeInk)
        assertEquals(Color(0xFFD97757), s.send!!.fill)
        assertEquals(Color(0xFFC6613F), s.send!!.hover)
        assertEquals(6.dp, s.controlRadius)
        assertEquals(10.dp, s.cardRadius)
        assertNull(s.composerRadius)
        assertEquals(32f, s.greets!!.size)
        assertNull(s.working) // (no picture: the app's own dots)
        assertNull(skin("{}").greets)
        assertEquals(500, s.headingWeight)
    }

    @Test fun avatarsPickedAsTheDesktopMapsColorN() {
        val flat = listOf(Color.Red, Color.Green, Color.Blue)
        for (name in listOf("Naza", "Baude Another Bot", "x", "")) {
            var h = 5381u
            for (b in name.toByteArray(Charsets.UTF_8)) h = (h shl 5) + h + b.toInt().toUInt()
            val n = (h % 14u).toInt() // (colorN's N - 1)
            assertEquals(Triple(flat[n % 3], flat[n % 3], Color.Black), avatarColors(name, flat, Color.Black))
        }
    }

    @Test fun greetingByTheHour() {
        assertEquals(Wording.ChatGreeting.morning, greetingFor(0))
        assertEquals(Wording.ChatGreeting.morning, greetingFor(11))
        assertEquals(Wording.ChatGreeting.afternoon, greetingFor(12))
        assertEquals(Wording.ChatGreeting.afternoon, greetingFor(17))
        assertEquals(Wording.ChatGreeting.evening, greetingFor(18))
    }
}
