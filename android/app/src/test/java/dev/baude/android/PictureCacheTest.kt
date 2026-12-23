package dev.baude.android

import android.graphics.Bitmap
import androidx.compose.ui.graphics.asImageBitmap
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

/** Pictures decoded no bigger than they're drawn, and kept by the size of their pixels, never by their base64. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PictureCacheTest {
    private fun png(w: Int, h: Int): ByteArray = java.io.ByteArrayOutputStream().also {
        Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()

    @Test fun shrunkKeepsItsShape() {
        assertEquals(1260 to 788, shrunk(1568, 980, 1568, 1260))
        assertEquals(400 to 300, shrunk(400, 300, 400, 1260))
        assertEquals(100 to 1, shrunk(2000, 3, 2000, 100))
    }

    @Test fun decodedAtTheSizeDrawn() {
        val b = decodeAt(png(1568, 980), 1260, ::maxOf)!!
        assertEquals(1260 to 788, b.width to b.height)
        val thumb = decodeAt(png(1568, 980), 250, ::minOf)!! // (cropped to a square: its shorter side)
        assertEquals(400 to 250, thumb.width to thumb.height)
        val small = decodeAt(png(300, 200), 1260, ::maxOf)!!
        assertEquals(300 to 200, small.width to small.height)
        assertNull(decodeAt(byteArrayOf(1, 2, 3), 100, ::maxOf))
    }

    @Test fun keptByItsPixels() {
        val c = PictureCache("test.pictures", 3 * 100 * 100 * 4)
        for (i in 1..4) c.put("$i", Bitmap.createBitmap(100, 100, Bitmap.Config.ARGB_8888).asImageBitmap())
        assertNull(c.get("1"))
        assertNotNull(c.get("4"))
    }

    @Test fun aKeyIsShortAndItsPictures() {
        val a = "A".repeat(2_000_000)
        assertTrue(pictureKey(a).length < 64)
        assertEquals(pictureKey(a), pictureKey(String(a.toCharArray())))
        assertNotEquals(pictureKey(a), pictureKey(a.dropLast(1) + "B"))
        assertEquals("0:0:1125899906842597", pictureKey(""))
    }

    @Test fun letGoAsAndroidAsks() {
        val gone = ArrayList<String>()
        PictureMemory.add(fetched = false) { gone.add("quick") }
        PictureMemory.add(fetched = true) { gone.add("fetched") }
        val c = PictureCache("test.trimmed", 1 shl 20)
        c.put("a", Bitmap.createBitmap(10, 10, Bitmap.Config.ARGB_8888).asImageBitmap())
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW)
        assertNotNull(c.get("a"))
        assertTrue(gone.isEmpty())
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        assertNull(c.get("a"))
        assertEquals(listOf("quick"), gone)
        gone.clear()
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
        assertEquals(listOf("quick", "fetched"), gone)
    }
}
