package dev.baude.android

import android.graphics.Typeface
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.StrikethroughSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration

/** A Markdown text as its notification shows it, read as the chat reads it (markdownBlocks, inlineMarkup): bold,
 * italic, struck through and code as spans, none of the marks. line: all of it on one line, as the notification's
 * closed; whole: a line for each block, as it's opened. */
class NotificationText private constructor(val line: CharSequence, val whole: CharSequence) {
    companion object {
        private const val READ = 16 * 1024 // (as the desktop's: many times what's shown, however much of it is marks)
        private const val LINE = 200
        private const val WHOLE = 2000
        private const val TITLE = 90
        private val SPACES = Regex("\\s+")
        private val TASK = Regex("^\\[([ xX])]\\s+")
        private val BREAK = Regex("<br\\s*/?>", RegexOption.IGNORE_CASE)

        /** otherwise: what's said when the text has no words (a rule, a picture with none). */
        fun of(markdown: String, otherwise: String = ""): NotificationText {
            val out = SpannableStringBuilder()
            for (block in markdownBlocks(markdown.take(READ))) {
                val from = out.length
                if (from > WHOLE) break
                if (from > 0) out.append('\n')
                val start = out.length
                write(block, out)
                if (out.length == start) out.delete(from, out.length) // (a rule: nothing to say)
            }
            if (out.isBlank()) return NotificationText(otherwise, otherwise)
            return NotificationText(cut(spaced(out), LINE), cut(out, WHOLE))
        }

        /** What was typed as its chat's title: its words on one line, or what was typed if it's marks only. */
        fun title(typed: String) = cut(spaced(of(typed, typed.trim()).whole), TITLE).toString()

        private fun write(block: Block, out: SpannableStringBuilder) {
            when (block) {
                is Block.Para -> inline(block.lines.joinToString("\n"), out)
                is Block.Heading -> styled(out, StyleSpan(Typeface.BOLD)) { inline(block.text, out) }
                is Block.Item -> {
                    out.append(if (block.marker[0].isDigit()) block.marker else "-").append(' ')
                    val task = TASK.find(block.text)
                    if (task != null) out.append(if (task.groupValues[1] == " ") "☐ " else "☑ ")
                    inline(block.text.substring(task?.value?.length ?: 0), out)
                }
                is Block.Quote -> inline(block.text, out)
                is Block.Code -> styled(out, TypefaceSpan("monospace")) { out.append(block.code.trimEnd()) }
                is Block.Table -> block.rows.forEachIndexed { n, row ->
                    if (n > 0) out.append('\n')
                    row.forEachIndexed { i, cell ->
                        if (i > 0) out.append("  ")
                        inline(imageOnly(cell)?.first ?: cell, out)
                    }
                }
                is Block.Image -> out.append(block.alt)
                Block.Rule -> {}
            }
        }

        /** A block's text, its inline Markdown as the chat styles it, its lines kept and its spaces one each. */
        private fun inline(text: String, out: SpannableStringBuilder) {
            val source = BREAK.replace(text, "\n").split("\n").map { SPACES.replace(it.trim(), " ") }.filter { it.isNotEmpty() }
            val drawn = annotate(inlineMarkup(source.joinToString("\n"), null, dashes = false), Color.Unspecified, {}, { _, _, _ -> })
            val at = out.length
            out.append(drawn.text)
            for (s in drawn.spanStyles) {
                fun span(what: Any) = out.setSpan(what, at + s.start, at + s.end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                if (s.item.fontWeight == FontWeight.Bold) span(StyleSpan(Typeface.BOLD))
                if (s.item.fontStyle == FontStyle.Italic) span(StyleSpan(Typeface.ITALIC))
                if (s.item.textDecoration == TextDecoration.LineThrough) span(StrikethroughSpan())
                if (s.item.fontFamily == FontFamily.Monospace) span(TypefaceSpan("monospace"))
            }
        }

        private fun styled(out: SpannableStringBuilder, what: Any, write: () -> Unit) {
            val from = out.length
            write()
            if (out.length > from) out.setSpan(what, from, out.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }

        /** Its line breaks and runs of spaces one space each, its spans kept. */
        private fun spaced(text: CharSequence): CharSequence {
            val out = SpannableStringBuilder(text)
            for (m in SPACES.findAll(text).toList().asReversed()) if (m.value != " ") out.replace(m.range.first, m.range.last + 1, " ")
            return out
        }

        /** At most this many characters of it, cut between words (inside one that's longer than half of it). */
        private fun cut(text: CharSequence, most: Int): CharSequence {
            if (text.length <= most) return text
            val space = (most - 1 downTo most / 2).firstOrNull { text[it].isWhitespace() }
            var end = space ?: (most - 1)
            if (space == null && text[end - 1].isHighSurrogate()) end--
            while (end > 0 && (text[end - 1].isWhitespace() || text[end - 1] in ",;:-–—")) end--
            return SpannableStringBuilder(text.subSequence(0, end)).append("…")
        }
    }
}
