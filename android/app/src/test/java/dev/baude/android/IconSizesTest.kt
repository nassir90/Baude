package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.File

/** Every icon and spinner sized in Baude's px (Dp.icon), so it stands to the phone's words as the desktop's does, and
 * follows Icon Scale. */
class IconSizesTest {
    // (pictures in a frame of their own, no words beside them: a player's badge, a file's or a picture's place, a page loading)
    private val apart = setOf("LinkedMedia.kt 96", "MediaPlay.kt 44", "MediaPlay.kt 20", "PdfPages.kt 36", "UserTurn.kt 24")

    @Test fun noneIsLeftInThePhonesOwnDp() {
        val drawn = Regex("""\b(?:Icon|CircularProgressIndicator)\(""")
        val raw = Regex("""\.size\((\d+)\.dp\)""")
        val left = File("src/main/java/dev/baude/android").listFiles { f -> f.extension == "kt" }!!.flatMap { f ->
            val s = f.readText()
            drawn.findAll(s).flatMap { m ->
                var depth = 0
                val end = (m.range.last until s.length).first { i ->
                    if (s[i] == '(') depth++ else if (s[i] == ')') depth--
                    depth == 0
                }
                raw.findAll(s.substring(m.range.first, end + 1)).map { "${f.name} ${it.groupValues[1]}" }
            }.toList()
        }.toSet()
        assertEquals(emptySet<String>(), left - apart)
    }
}
