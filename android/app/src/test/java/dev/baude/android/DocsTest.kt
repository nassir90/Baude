package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** A Bot's docs as Record's pages (BaudeInternal#356). */
class DocsTest {
    private val entries = listOf(DocEntry("memory.md", false), DocEntry("Guides", true), DocEntry("Guides.md", false),
        DocEntry("Guides/Style.md", false), DocEntry("Notes", true), DocEntry("Notes/Deep", true),
        DocEntry("Notes/Deep/X.md", false), DocEntry("picture.png", false))

    @Test fun pagesAsRecords() {
        val (pages, files) = docPages(entries)
        assertEquals(listOf("Guides", "Guides:Style", "memory", "Notes", "Notes:Deep", "Notes:Deep:X"), pages)
        assertEquals(setOf("memory", "Guides", "Guides:Style", "Notes:Deep:X"), files)
    }

    @Test fun under() {
        val (pages, _) = docPages(entries)
        assertEquals(listOf("Guides", "memory", "Notes"), pagesUnder(pages, ""))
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
}
