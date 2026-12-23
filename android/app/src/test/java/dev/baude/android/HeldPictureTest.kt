package dev.baude.android

import java.io.File
import java.nio.file.Files
import java.util.Base64
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A transcript's picture: in a file while its chat has it, the same to who draws it, its file gone with it. */
@RunWith(RobolectricTestRunner::class)
class HeldPictureTest {
    private fun soon(ok: () -> Boolean): Boolean { // (what it does off this thread, waited for)
        for (i in 0 until 500) if (ok()) return true else Thread.sleep(10)
        return ok()
    }

    @Test fun awayAndGone() {
        val dir = File(Files.createTempDirectory("held").toFile(), "pictures")
        dir.mkdirs()
        File(dir, "old").writeText("left by the app as it last ended")
        HeldPicture.start(dir)
        assertTrue(soon { dir.isDirectory && !File(dir, "old").exists() })
        val some = ByteArray(60_000) { (it * 31).toByte() }
        val data = Base64.getEncoder().encodeToString(some)
        var picture: HeldPicture? = HeldPicture(data)
        assertArrayEquals(some, runBlocking { picture!!.bytes() })
        repeat(2) { picture!!.away() } // (twice: once put away)
        assertTrue(soon { !picture!!.here })
        assertEquals(1, dir.list()!!.size)
        assertArrayEquals(some, runBlocking { picture!!.bytes() })
        assertEquals(pictureKey(data), picture!!.key)
        val small = HeldPicture("QUJD").also { it.away() }
        val not = HeldPicture("?".repeat(50_000)).also { it.away() } // (not base64: as it came)
        assertNull(runBlocking { not.bytes() })
        assertTrue(small.here && not.here)
        picture = null
        val next = HeldPicture(data)
        assertTrue(soon { System.gc(); HeldPicture(data).away(); !File(dir, "1").exists() }) // (its file goes as others come)
        assertFalse(next.key.isEmpty())
    }
}
