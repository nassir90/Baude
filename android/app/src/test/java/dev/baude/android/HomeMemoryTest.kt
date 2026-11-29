package dev.baude.android

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A phone-hosted Bot's memory, memory.md in its folder till now, becomes its Home (Home.md) as the app starts or
 * the memory's next used, as a host's does (tests/test_bot_docs.py's HomeMigrationTests): nothing lost, done once. */
@RunWith(RobolectricTestRunner::class)
class HomeMemoryTest {
    private fun migrated(memory: String?, home: String?): String {
        val folder = Files.createTempDirectory("bot").toFile()
        memory?.let { File(folder, "memory.md").writeText(it) }
        home?.let { File(folder, "Home.md").writeText(it) }
        repeat(2) { PhoneHost.foldMemory(folder) } // (twice: the second does nothing)
        assertFalse(File(folder, "memory.md").exists())
        return File(folder, "Home.md").readText().also { folder.deleteRecursively() }
    }

    @Test fun memoryOnly() = assertEquals("Likes short PRs.\n", migrated("Likes short PRs.\n", null))

    @Test fun blankHome() = assertEquals("kept", migrated("kept", "\n  \n"))

    @Test fun bothMerged() = assertEquals("memory\n\n# Home\nnotes\n", migrated("memory\n", "# Home\nnotes\n"))

    @Test fun sameNotTwice() = assertEquals("memory\n", migrated("memory", "memory\n"))

    @Test fun strayWriteFolded() {
        val folder = Files.createTempDirectory("bot").toFile()
        File(folder, "Home.md").writeText("memory")
        File(folder, "memory.md").writeText("an old prompt's note")
        assertEquals(true, PhoneHost.foldMemory(folder))
        assertEquals(false, PhoneHost.foldMemory(folder))
        assertEquals("an old prompt's note\n\nmemory", File(folder, "Home.md").readText())
        folder.deleteRecursively()
    }
}
