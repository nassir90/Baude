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
}
