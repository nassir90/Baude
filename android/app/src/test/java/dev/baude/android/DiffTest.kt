package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** diffMarkdown: a change drawn as Record draws one, each line's Markdown kept outside its marks. */
class DiffTest {
    private fun shown(s: String) = s.replace(DEL_OPEN, "[-").replace(DEL_CLOSE, "-]").replace(INS_OPEN, "{+")
        .replace(INS_CLOSE, "+}")

    @Test fun wordsInALine() {
        val got = shown(diffMarkdown("What changed: fixed the empty week.", "What changed: Mondays start the week."))
        assert(got.startsWith("What changed: ") && got.endsWith("week.")) { got }
        val del = Regex("""\[-(.*?)-]""").find(got)?.groupValues?.get(1).orEmpty()
        val ins = Regex("""\{\+(.*?)\+}""").find(got)?.groupValues?.get(1).orEmpty()
        assert("fixed" in del && "empty" in del && "Mondays" in ins && "start" in ins) { got }
    }

    @Test fun headingKeptOutside() {
        assertEquals("### Chart, ${DEL_OPEN}v1${DEL_CLOSE}${INS_OPEN}v2${INS_CLOSE}", diffMarkdown("### Chart, v1", "### Chart, v2"))
    }

    @Test fun linesPutInAndTakenOut() {
        assertEquals("a\n- ${INS_OPEN}new item${INS_CLOSE}", diffMarkdown("a", "a\n- new item"))
        assertEquals("a\n${DEL_OPEN}gone${DEL_CLOSE}", diffMarkdown("a\ngone", "a"))
        assertEquals("# ${INS_OPEN}Rowan${INS_CLOSE}", diffMarkdown("", "# Rowan")) // (a page's first words: a heading, not its #)
        assertEquals("# ${DEL_OPEN}Rowan${DEL_CLOSE}", diffMarkdown("# Rowan", ""))
    }
}
