package dev.baude.android

import android.graphics.Bitmap
import android.graphics.Color
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode
import java.io.ByteArrayOutputStream

/** A Bot's browser watched from the phone: its frames made pictures, and what's scrolled on them sent. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class BrowserFramesTest {
    private fun jpeg(color: Int, w: Int = 40, h: Int = 30) = ByteArrayOutputStream().also {
        Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }.compress(Bitmap.CompressFormat.JPEG, 95, it)
    }.toByteArray()

    @Test fun aPictureIsUsedAgainOnlyOnceItsOffTheScreen() {
        val frames = Frames()
        val one = frames.decode(jpeg(Color.RED))!!.also(frames::shown)
        val two = frames.decode(jpeg(Color.GREEN))!!.also(frames::shown)
        val three = frames.decode(jpeg(Color.BLUE))!!
        assertNotSame(one, two)
        assertNotSame(one, three) // (it may still be being drawn)
        assertNotSame(two, three)
        frames.shown(three)
        val four = frames.decode(jpeg(Color.WHITE))!!
        assertSame(one, four)
        assertTrue(Color.blue(three.getPixel(5, 5)) > 200 && Color.red(three.getPixel(5, 5)) < 50)
        assertTrue(Color.green(four.getPixel(5, 5)) > 200)
    }

    @Test fun aPictureOfAnotherSizeIsStillMade() {
        val frames = Frames()
        frames.free(frames.decode(jpeg(Color.RED))!!)
        val big = frames.decode(jpeg(Color.GREEN, 400, 300))!!
        assertEquals(400 to 300, big.width to big.height)
        frames.free(big)
        val small = frames.decode(jpeg(Color.BLUE, 20, 10))!!
        assertEquals(20 to 10, small.width to small.height)
    }

    private fun scroll(dy: Int, y: Double = 5.0) =
        JSONObject().put("op", "scroll").put("tab", "t").put("x", 1.0).put("y", y).put("dx", 1).put("dy", dy)

    @Test fun scrollsThatWaitAreOne() {
        val waiting = scroll(30)
        assertTrue(scrolledOn(waiting, scroll(12)))
        assertEquals(42, waiting.getInt("dy"))
        assertEquals(2, waiting.getInt("dx"))
        assertFalse("somewhere else on the page", scrolledOn(waiting, scroll(12, y = 9.0)))
        assertFalse("something done between", scrolledOn(JSONObject().put("op", "click"), scroll(12)))
        assertFalse(scrolledOn(null, scroll(12)))
        assertEquals(42, waiting.getInt("dy"))
    }
}
