package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** diffMarkdown: a change drawn as Record draws one, each line's Markdown kept outside its marks. */
class DiffTest {
    @Test fun wordsInALine() {
        assertEquals("What changed: ${DEL_OPEN}fixed the empty${DEL_CLOSE}${INS_OPEN} Mondays start the${INS_CLOSE} week.",
            diffMarkdown("What changed: fixed the empty week.", "What changed: Mondays start the week."))
    }

    @Test fun headingKeptOutside() {
        assertEquals("### Chart, ${DEL_OPEN}v1${DEL_CLOSE}${INS_OPEN}v2${INS_CLOSE}", diffMarkdown("### Chart, v1", "### Chart, v2"))
    }

    @Test fun linesPutInAndTakenOut() {
        assertEquals("a\n- ${INS_OPEN}new item${INS_CLOSE}", diffMarkdown("a", "a\n- new item"))
        assertEquals("a\n${DEL_OPEN}gone${DEL_CLOSE}", diffMarkdown("a\ngone", "a"))
    }
}
