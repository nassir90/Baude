package dev.baude.android

import android.graphics.Typeface
import android.text.Spanned
import android.text.style.StrikethroughSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import java.io.File
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What a notification says for a Bot's Markdown: its words, formatted, with none of the marks. */
@RunWith(RobolectricTestRunner::class)
class NotificationTextTest {
    /** The desktop's table (rust/plaintext reads it too): the words are the same on both. */
    @Test fun readsAsItsWords() {
        val table = JSONArray(File("../../schema/notification_text.json").readText())
        assertTrue(table.length() > 30)
        val wrong = (0 until table.length()).map { table.getJSONArray(it) }.mapNotNull { row ->
            val said = NotificationText.of(row.getString(0)).line.toString()
            if (said == row.getString(1)) null else "${row.getString(0)}\n  wanted: ${row.getString(1)}\n  said:   $said"
        }
        assertEquals("", wrong.joinToString("\n"))
    }

    private inline fun <reified T : Any> spanned(text: CharSequence, which: (T) -> Boolean = { true }): List<String> {
        val s = text as Spanned
        return s.getSpans(0, s.length, T::class.java).filter(which).map { s.subSequence(s.getSpanStart(it), s.getSpanEnd(it)).toString() }
    }

    @Test fun formatted() {
        val said = NotificationText.of("# Title\n\n**Bold**, *slanted*, ~~gone~~ and `code   here`\n\n```\nlet a = 1\n```")
        assertEquals("Title\nBold, slanted, gone and code here\nlet a = 1", said.whole.toString())
        for (text in listOf(said.line, said.whole)) {
            assertEquals(listOf("Title", "Bold"), spanned<StyleSpan>(text) { it.style == Typeface.BOLD })
            assertEquals(listOf("slanted"), spanned<StyleSpan>(text) { it.style == Typeface.ITALIC })
            assertEquals(listOf("gone"), spanned<StrikethroughSpan>(text))
            assertEquals(listOf("code here", "let a = 1"), spanned<TypefaceSpan>(text).sorted())
        }
    }

    @Test fun cutBetweenWordsOnceTheMarksAreGone() {
        val said = NotificationText.of("**word** ".repeat(600))
        for ((text, most) in listOf(said.line to 200, said.whole to 2000)) {
            assertTrue(text.length <= most && text.endsWith("word…") && '*' !in text)
            assertTrue(spanned<StyleSpan>(text).all { it == "word" })
        }
        assertEquals("See the PR now", NotificationText.of("See [the PR](https://example.com/${"x".repeat(300)}) now").line.toString())
        assertEquals("x".repeat(199) + "…", NotificationText.of("x".repeat(300)).line.toString())
    }

    @Test fun noWordsIsSaidPlainly() {
        for (text in listOf("![](shot.png)", "---", " \n")) {
            val said = NotificationText.of(text, "Finished")
            assertEquals(listOf("Finished", "Finished"), listOf(said.line.toString(), said.whole.toString()))
        }
    }

    @Test fun aLongLineIsRead() {
        val words = "a_b word ".repeat(20_000)
        for (mark in listOf("__", "___", "**", "*", "`", "["))
            assertTrue(mark, inlineMarkup(mark + words, null).length >= words.length)
        assertEquals("<b>${words.trim()}</b>", inlineMarkup("__${words.trim()}__", null))
    }

    @Test fun aTablesRowsAreAllRead() {
        assertEquals(listOf(Block.Table(listOf(listOf("a", "b"), listOf("-", "-"), listOf("c", "d")))),
            markdownBlocks("| a | b |\n|---|---|\n| - | - |\n| c | d |"))
    }

    @Test fun aChatsTitle() {
        assertEquals("Fix the import in pkg/__init__.py and src/*.rs", NotificationText.title("Fix **the import**\nin `pkg/__init__.py` and src/*.rs"))
        assertEquals("---", NotificationText.title(" ---\n"))
        assertEquals("", NotificationText.title(" \n"))
        assertTrue(NotificationText.title("word ".repeat(60)).let { it.length <= 90 && it.endsWith("word…") })
    }

    @Test fun linesKeptWhenOpened() {
        assertEquals("Changed:\n- a\n- nested\n1. b", NotificationText.of("Changed:\n\n- a\n  - nested\n1. b\n\n---\n").whole.toString())
    }
}
