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
    @Test fun keepMineResolvesOnlyOverlapsAndKeepsReviewDecisions() {
        val page = DocPageState()
        page.accept(DocVersion("one\ntwo\nthree", "one\ntwo\nthree", "a"))
        page.seen = "mine\ntwo\nthree"
        page.text = page.seen
        page.edits++
        val host = DocVersion("host\ntwo\nnew", "one\ntwo\nthree", "b")
        page.reconcile(host)
        assertEquals(host, page.conflict)
        page.reconcile(host, true)
        assertEquals("mine\ntwo\nnew", page.text)
        assertEquals("mine\ntwo\nthree", page.seen)
        assertEquals(listOf(Hunk(2, 3, listOf("new"))), hunks(page.seen.lines(),page.text.lines()))
        val accepted = DocPageState()
        accepted.accept(DocVersion("one\nproposal\nthree", "one\ntwo\nthree", "a"))
        accepted.seen = "mine\nproposal\nthree"
        accepted.text = accepted.seen
        accepted.reconcile(host.copy(text = "host\nproposal\nnew"), true)
        assertEquals("mine\nproposal\nthree", accepted.seen)
        assertEquals("mine\nproposal\nnew", accepted.text)
    }

    @Test fun restoreOrDiscardMissingAndMovedPages() {
        for (destination in listOf(null, "New.md")) for (mine in listOf(true, false)) {
            val p = edited("1")
            val missing = DocVersion("", "", null, "removed", movedTo = destination)
            p.reconcile(missing)
            assertEquals(missing, p.conflict)
            p.reconcile(missing, mine)
            assertEquals(null, p.conflict)
            assertEquals(null, p.revision)
            assertEquals("", p.base)
            assertEquals(if (mine) "mine\ntwo" else "", p.text)
            assertEquals(if (mine) 1 else 0, p.edits)
        }
    }

    @Test fun strictLineBoundaries() {
        assertEquals(null, mergeDocument("10","20","11"))
        assertEquals(null, mergeDocument("meet at 10:00","meet at 11:00","meet at 10:30"))
        assertEquals(null, mergeDocument("one\ntwo","ONE\ntwo","one\nnew\ntwo"))
        assertEquals("ONE\nTWO", mergeDocument("one\ntwo","ONE\ntwo","one\nTWO"))
    }

    @Test fun keepMineKeepsLinesAddedBeside() {
        assertEquals(null, mergeDocument("a\nb", "a\nB", "a\nb\nc"))
        assertEquals("a\nB\nc", mergeDocument("a\nb", "a\nB", "a\nb\nc", true))
        assertEquals("a\nc\nB", mergeDocument("a\nb", "a\nB", "a\nc\nb", true))
        assertEquals("a\nmine\nhost", mergeDocument("a", "a\nmine", "a\nhost", true)) // (both added at the end)
        assertEquals("a\nhello world", mergeDocument("a", "a\nhello world", "a\nhello", true)) // (half of it sent already)
        assertEquals("a\nhello world", mergeDocument("a", "a\nhello", "a\nhello world", true))
        assertEquals("a\nmine", mergeDocument("a\nb", "a\nmine", "a\nhost", true)) // (the same line changed: yours)
    }

    @Test fun typingOnAnAddedPageIsNoConflict() {
        val page = DocPageState()
        page.accept(DocVersion("the Bot's", "the Bot's", null))
        page.edits++
        page.text = "the Bot's\nmine"
        page.seen = page.text
        page.reconcile(DocVersion("the Bot's", "", "1", "added"))
        assertEquals(null, page.conflict)
        assertEquals("the Bot's\nmine", page.text)
        assertEquals(page.text, page.seen)
        assertEquals(1, page.edits)
        val changed = DocVersion("another", "", "2", "added")
        page.reconcile(changed)
        assertEquals(changed, page.conflict)
    }

    @Test fun movedAndEditedIsKnown() {
        assertEquals(true, likelyMoved("# Plan\none\ntwo\nthree", "# Plan\none\n2\nthree\nfour"))
        assertEquals(false, likelyMoved("# Plan\none\ntwo", "# Other\nfour\nfive"))
        assertEquals(false, likelyMoved("", ""))
    }

    @Test fun conflictShowsWhatDiffers() {
        val lines = (1..20).map { "$it" }
        assertEquals(listOf(null to false, "9\n10" to false, "11" to true, "12\n13" to false, null to false),
            passages(lines, listOf(10..10)))
        assertEquals(listOf(null to false, "9\n10" to false, "11\n12" to false, null to false), // (added in the other)
            passages(lines, listOf(10 until 10)))
        assertEquals(listOf("1" to true, "2" to false), passages(listOf("1", "2"), listOf(0..0)))
        assertEquals(listOf(null to false), passages(lines, emptyList()))
    }
}
