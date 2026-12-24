package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A reply read as it grows is read as it would be whole, at every length, and its finished blocks stay the same ones. */
@RunWith(RobolectricTestRunner::class)
class GrowingBlocksTest {
    private val pieces = listOf("A line\nand its next.\n", "\n", "\n\n", "# Heading\n", "- item\n", "  more of it\n", "1. one\n", "> said\n", "> and said\n",
        "```kotlin\nval a = 1\n\nval b = 2\n```\n", "```\nnever closed\n\n", "| a | b |\n|---|---|\n| 1 | 2 |\n", "---\n", "![shot](a.png)\n", "   \n", "    deep\n", "**bold** and `code`",
        "ended\r\n", "\r\n", "🌱 grows 👩‍🌾\n", "\ttabbed\n", "* star\n", "+ plus\n", "    - an item in it\n", "2) two\n", "| 3 | 4 |\n", "~~~\n")

    @Test fun readAsItWouldBeWhole() {
        val r = java.util.Random(5)
        repeat(400) {
            val text = (0 until 14).joinToString("") { pieces[r.nextInt(pieces.size)] }
            val g = GrowingBlocks()
            var at = 0
            while (at < text.length) {
                at = minOf(text.length, at + 1 + r.nextInt(9))
                val now = text.substring(0, at)
                assertEquals(now, markdownBlocks(now), g.of(now))
            }
        }
    }

    @Test fun oneChangedAsItGrowsIsReadAnew() {
        val r = java.util.Random(6)
        repeat(100) {
            val g = GrowingBlocks()
            val text = StringBuilder()
            repeat(14) {
                if (text.isNotEmpty() && r.nextInt(4) == 0) text.setCharAt(r.nextInt(text.length), "x\n -|"[r.nextInt(5)])
                text.append(pieces[r.nextInt(pieces.size)])
                assertEquals(markdownBlocks(text.toString()), g.of(text.toString()))
            }
        }
    }

    @Test fun whatsFinishedIsTheSame() {
        val g = GrowingBlocks()
        val text = "First.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nThen"
        g.of("F")
        val one = g.of(text)
        val two = g.of("$text more")
        assertSame(one[1], two[1])
        assertEquals(Block.Para(listOf("Then more")), two.last())
    }

    @Test fun anotherTextIsReadAnew() {
        val g = GrowingBlocks()
        g.of("One.\n\nTwo")
        g.of("One.\n\nTwo.\n\nThree")
        assertEquals(markdownBlocks("- other"), g.of("- other"))
        assertEquals(markdownBlocks("- other\n\nx"), g.of("- other\n\nx"))
        assertTrue(g.of("").isEmpty())
    }
}
