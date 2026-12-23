package dev.baude.android

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class AskMediaTest {
    @get:Rule val tmp = TemporaryFolder()

    private val mp4 = byteArrayOf(0, 0, 0, 0x18, 'f'.code.toByte(), 't'.code.toByte(), 'y'.code.toByte(), 'p'.code.toByte(),
        'i'.code.toByte(), 's'.code.toByte(), 'o'.code.toByte(), 'm'.code.toByte())
    private val gif = "GIF89a\u0001\u0000\u0001\u0000".toByteArray(Charsets.ISO_8859_1)

    @Test fun mimeHeaderAndMagicSniffing() {
        assertEquals("video/mp4", askMediaMime("Video/MP4", byteArrayOf(1, 2, 3)))
        assertEquals("image/gif", askMediaMime("image/gif", byteArrayOf(1, 2, 3)))
        assertEquals("video/mp4", askMediaMime(null, mp4))
        assertEquals("image/gif", askMediaMime("", gif))
        assertEquals("", askMediaMime(null, byteArrayOf(0, 0, 0, 0x18, 'b'.code.toByte(), 'a'.code.toByte(), 'd'.code.toByte(), '!'.code.toByte(), 0, 0, 0, 0)))
    }

    @Test fun aspectRatioDefaultsToSixteenByNineForVideo() {
        val videoPic = AskPicture(null, mp4, "video/mp4")
        assertTrue(videoPic.isVideo)
        assertFalse(videoPic.isGif)
        assertEquals(9f / 16f, askMediaRatio(videoPic, null, 0.5f), 0.0001f)
        val meta = Msg.InboxPicture(name = "clip.mp4", mime = "video/mp4", size = 12, width = 800, height = 600)
        assertEquals(0.75f, askMediaRatio(videoPic, meta, 0.5f), 0.0001f)
        val metaNoDims = Msg.InboxPicture(name = "clip.mp4", mime = "video/mp4", size = 12)
        assertEquals(9f / 16f, askMediaRatio(null, metaNoDims, 1f), 0.0001f)
        val stillMeta = Msg.InboxPicture(name = "shot.png", mime = "image/png", size = 12)
        assertEquals(0.5f, askMediaRatio(null, stillMeta, 0.5f), 0.0001f)
    }

    @Test fun centerFitScalePreservesAspectRatio() {
        assertEquals(1f to 1f, fitVideoScale(160, 90, 1920, 1080))
        val (sxWide, syWide) = fitVideoScale(100, 100, 200, 100)
        assertEquals(1f, sxWide, 0.0001f)
        assertEquals(0.5f, syWide, 0.0001f)
        val (sxTall, syTall) = fitVideoScale(100, 100, 100, 200)
        assertEquals(0.5f, sxTall, 0.0001f)
        assertEquals(1f, syTall, 0.0001f)
        assertEquals(1f to 1f, fitVideoScale(0, 100, 100, 100))
    }

    @Test fun videoCacheFileIsContentAddressedAndReused() {
        val dir = tmp.newFolder("cache")
        val f1 = mediaFile(dir, mp4)
        assertTrue(f1.isFile)
        assertTrue(f1.name.endsWith(".mp4"))
        assertArrayEquals(mp4, f1.readBytes())
        val f2 = mediaFile(dir, mp4)
        assertEquals(f1.path, f2.path)
        val f3 = mediaFile(dir, mp4 + byteArrayOf(1, 2, 3, 4))
        assertNotEquals(f1.path, f3.path)
    }

    @Test fun aFileCutShortIsWrittenAgain() {
        val dir = tmp.newFolder("cut")
        val f = mediaFile(dir, mp4)
        f.writeBytes(mp4.copyOf(4)) // (the app gone halfway through writing it)
        assertArrayEquals(mp4, mediaFile(dir, mp4).readBytes())
        assertEquals("no part of one left", listOf(f.name), f.parentFile!!.list()!!.toList())
    }

    @Test fun typeFromItsFirstBytes() {
        assertEquals("image/png" to ".png", mediaType(byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 13)))
        assertEquals("image/jpeg" to ".jpg", mediaType(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte())))
        assertEquals("image/webp" to ".webp", mediaType("RIFF1234WEBP".toByteArray()))
        assertEquals("image/gif" to ".gif", mediaType(gif))
        assertEquals("video/mp4" to ".mp4", mediaType(mp4))
        assertEquals(null, mediaType(byteArrayOf(1, 2)))
        assertEquals(null, mediaType(ByteArray(0)))
    }

    @Test fun mp4SizeFromItsTrackHeader() {
        assertEquals(1280 to 720, mp4Size(fakeMp4(1280, 720)))
        assertEquals(1280 to 720, mp4Size(fakeMp4(1280, 720, version = 1)))
        assertEquals("a phone's portrait clip", 1080 to 1920, mp4Size(fakeMp4(1920, 1080, turned = true)))
        assertEquals(null, mp4Size(mp4))
        assertEquals(null, mp4Size(fakeMp4(1280, 720).copyOf(60)))
    }

    @Test fun portraitVideoFramedPortraitWithoutBars() {
        val tall = AskPicture(null, fakeMp4(720, 1480), "video/mp4")
        assertEquals(1480f / 720f, askMediaRatio(tall, Msg.InboxPicture(name = "tour.mp4", mime = "video/mp4", size = 12), 0.5f), 0.0001f)
        assertEquals("its frame its own shape: fitted, no scaling", 1f to 1f, fitVideoScale(360, 740, 720, 1480))
        assertEquals(2f to 1f, coverVideoScale(100, 100, 200, 100))
        assertEquals(1f to 2f, coverVideoScale(100, 100, 100, 200))
    }
}
