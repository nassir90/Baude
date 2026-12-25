package dev.baude.android

import android.graphics.Bitmap
import androidx.test.core.app.ApplicationProvider
import dev.baude.android.screenshots.FixtureConnection
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode

/** An Inbox's pictures, kept while they're on screen and within a bound once they aren't, decoded as big as they're drawn. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class InboxPicturesTest {
    private var asked = 0
    private val png = java.io.ByteArrayOutputStream().also {
        Bitmap.createBitmap(400, 200, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()

    @Before fun up() {
        val host = Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example")
        Mesh.app = ApplicationProvider.getApplicationContext()
        Mesh.hosts.add(host)
        FixtureConnection.up(Mesh.app, host) { msg ->
            if (msg.optString("op") != Op.INBOX_PICTURE) null else {
                asked++
                JSONObject().put("op", Op.INBOX_PICTURE_DATA).put("req", msg.opt("req")).put("mime", "image/png")
                    .put("data", java.util.Base64.getEncoder().encodeToString(png))
            }
        }
    }

    @After fun down() {
        Inbox.clear()
        FixtureConnection.down()
        Mesh.hosts.clear()
    }

    private fun get(name: String): AskPicture? {
        Inbox.fetch("h1", "a", 1, name)
        // (decoded off the main thread)
        val until = System.currentTimeMillis() + 10_000
        while ("h1/a/1/$name" !in Inbox.pictures && System.currentTimeMillis() < until) {
            shadowOf(android.os.Looper.getMainLooper()).idle()
            Thread.sleep(2)
        }
        return Inbox.pictures["h1/a/1/$name"]
    }

    @Test fun onScreenItStays() {
        for (n in listOf("x", "y", "z")) assertNotNull(get(n)!!.bitmap)
        Inbox.hold("h1/a/1/x")
        Inbox.trim(0, Long.MAX_VALUE)
        assertNotNull(Inbox.pictures["h1/a/1/x"]!!.bitmap)
        val y = Inbox.pictures["h1/a/1/y"]!! // (its pixels gone, its shape and its bytes not)
        assertNull(y.bitmap)
        assertEquals(0.5f, askMediaRatio(y, null, 1f), 0.01f)
        assertEquals(png.size, y.bytes.size)
        Inbox.trim(0, 0)
        assertEquals(setOf("h1/a/1/x"), Inbox.pictures.keys.toSet())
        Inbox.release("h1/a/1/x")
        Inbox.trim(0, 0)
        assertTrue(Inbox.pictures.isEmpty())
    }

    @Test fun letGoItsFetchedAgain() {
        get("x"); get("x")
        assertEquals(1, asked)
        Inbox.trim(0, 0)
        assertFalse("h1/a/1/x" in Inbox.pictures)
        assertNotNull(get("x"))
        assertEquals(2, asked)
    }

    /** A video comes a part at a time into a file, none of it kept in memory; one cut short goes on from what's there. */
    @Test fun aVideosWrittenAsItComes() {
        val clip = ByteArray(6_500_000) { (it * 31 % 251).toByte() }.also { "\u0000\u0000\u0000\u0018ftypmp42".toByteArray(Charsets.ISO_8859_1).copyInto(it) }
        val offsets = ArrayList<Long>()
        FixtureConnection.down()
        FixtureConnection.up(Mesh.app, Mesh.hosts.first()) { msg ->
            if (msg.optString("op") != Op.INBOX_PICTURE) null else {
                val at = msg.getLong("offset")
                offsets.add(at)
                if (offsets.size % 2 == 0) JSONObject() // (gone each time one part has come: more often than it is tried in vain)
                   .put("op", "error").put("req", msg.opt("req")).put("error", "gone")
                else JSONObject().put("op", Op.INBOX_PICTURE_DATA).put("req", msg.opt("req")).put("mime", "video/mp4").put("size", clip.size)
                    .put("data", java.util.Base64.getEncoder().encodeToString(clip.copyOfRange(at.toInt(), minOf(clip.size, at.toInt() + msg.getInt("limit")))))
            }
        }
        var got: AskPicture? = null
        val until = System.currentTimeMillis() + 20_000
        while (got == null && System.currentTimeMillis() < until) {
            Inbox.fetch("h1", "a", 1, "room.mp4")
            got = Inbox.pictures["h1/a/1/room.mp4"]
            shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(100))
            Thread.sleep(5)
        }
        assertEquals(listOf(0L) + (1L..6L).flatMap { listOf(it shl 20, it shl 20) }, offsets)
        assertTrue(clip.contentEquals(got!!.file!!.readBytes()))
        assertEquals(0, got.bytes.size)
        assertFalse(java.io.File(got.file!!.path + ".part").exists())
    }

    @Test fun theLeastLatelySeenGoesFirst() {
        for (n in listOf("x", "y", "z")) get(n)
        Inbox.hold("h1/a/1/x"); Inbox.release("h1/a/1/x")
        Inbox.trim(bytes = png.size * 2L)
        assertEquals(setOf("h1/a/1/x", "h1/a/1/z"), Inbox.pictures.keys.toSet())
    }

    @Test fun asWideAsItsDrawn() {
        assertEquals(1080, askPictureWidth(1920, 1200, 1080, 2400)) // (as wide as the phone)
        assertEquals(540, askPictureWidth(1080, 2400, 1080, 2400))  // (half the screen tall)
        assertEquals(1980, askPictureWidth(2200, 600, 1080, 2400))  // (a wide one, the phone on its side)
        assertEquals(askPictureWidth(2200, 600, 1080, 2400), askPictureWidth(2200, 600, 2400, 1080))
        assertEquals(300, askPictureWidth(300, 200, 1080, 2400))
    }
}
