package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** A Bot's docs' tree and breadcrumb (BaudeInternal#356). */
class DocsTest {
    private val entries = listOf(DocEntry("memory.md", false), DocEntry("guides", true),
        DocEntry("guides/style.md", false), DocEntry("guides/deep", true), DocEntry("guides/deep/x.md", false))

    @Test fun childrenFoldersFirst() {
        assertEquals(listOf("guides", "memory.md"), docChildren(entries, "").map { it.path })
        assertEquals(listOf("guides/deep", "guides/style.md"), docChildren(entries, "guides").map { it.path })
    }

    @Test fun treeInOrderWithDepth() {
        assertEquals(listOf("guides" to 0, "guides/deep" to 1, "guides/deep/x.md" to 2, "guides/style.md" to 1,
            "memory.md" to 0), docTree(entries).map { (e, d) -> e.path to d })
    }

    @Test fun levelsDownToADocOrFolder() {
        assertEquals(listOf(""), docLevels("memory.md", false))
        assertEquals(listOf("", "guides", "guides/deep"), docLevels("guides/deep/x.md", false))
        assertEquals(listOf("", "guides", "guides/deep"), docLevels("guides/deep", true))
    }
}
