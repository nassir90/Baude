package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** A Bot's docs as Record's pages (BaudeInternal#356). */
class DocsTest {
    private val entries = listOf(DocEntry("Home.md", false), DocEntry("Guides", true), DocEntry("Guides.md", false),
        DocEntry("Guides/Style.md", false), DocEntry("Notes", true), DocEntry("Notes/Deep", true),
        DocEntry("Notes/Deep/X.md", false), DocEntry("picture.png", false))

    @Test fun pagesAsRecords() {
        val (pages, files) = docPages(entries)
        assertEquals(listOf("Guides", "Guides:Style", "Home", "Notes", "Notes:Deep", "Notes:Deep:X"), pages)
        assertEquals(setOf("Home", "Guides", "Guides:Style", "Notes:Deep:X"), files)
    }

    @Test fun under() {
        val (pages, _) = docPages(entries)
        assertEquals(listOf("Guides", "Home", "Notes"), pagesUnder(pages, ""))
        assertEquals(listOf("Notes:Deep"), pagesUnder(pages, "Notes"))
    }

    @Test fun paths() {
        assertEquals("Notes/Deep/X.md", pagePath("Notes:Deep:X"))
    }
    @Test fun decidesVisibleOrAll() {
        val seen = "First\nKeep\nLast"
        val text = "New first\nKeep\nNew last"
        val pending = hunks(seen.split("\n"), text.split("\n"))
        assertEquals("First\nKeep\nNew last" to text, decidedText(seen, text, pending, 1, true, false))
        assertEquals(seen to "New first\nKeep\nLast", decidedText(seen, text, pending, 1, false, false))
        assertEquals(text to text, decidedText(seen, text, pending, 0, true, true))
        assertEquals(seen to seen, decidedText(seen, text, pending, 0, false, true))
    }

    private fun edited(revision: String?): DocPageState = DocPageState().apply {
        accept(DocVersion("one\ntwo", "one\ntwo", revision))
        text = "mine\ntwo"
        seen = text
        edits++
    }

    @Test fun baseMovesOnlyWhenHostIsKnown() {
        val page = edited("1")
        assertEquals("one\ntwo", page.base)
        page.accept(DocVersion(page.text, page.seen, "2"))
        assertEquals("mine\ntwo", page.base)
        assertEquals("2", page.revision)
        assertEquals(0, page.edits)
    }

    @Test fun independentChangesRebaseBeforeRetry() {
        for (revision in listOf(null, "2")) {
            val page = edited(revision)
            page.reconcile(DocVersion("one\nhost", "one\nhost", revision))
            assertEquals("mine\nhost", page.text)
            assertEquals("one\nhost", page.base)
            assertEquals(null, page.conflict)
            assertEquals(1, page.edits)
        }
    }

    @Test fun refusalSurvivesRecreationAndEitherChoice() {
        for (mine in listOf(true, false)) for (revision in listOf(null, "2")) {
            val page = edited(revision)
            val host = DocVersion("host\ntwo", "host\ntwo", revision)
            page.reconcile(host)
            assertEquals(host, page.conflict)
            val restored = DocPageState()
            restored.restore(page.draft())
            restored.reconcile(host)
            assertEquals(host, restored.conflict)
            assertEquals("mine\ntwo", restored.text)
            restored.reconcile(host, mine)
            assertEquals(null, restored.conflict)
            assertEquals(host.text, restored.base)
            assertEquals(if (mine) "mine\ntwo" else host.text, restored.text)
            assertEquals(if (mine) 1 else 0, restored.edits)
        }
    }
}
