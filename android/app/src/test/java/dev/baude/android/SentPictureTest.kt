package dev.baude.android

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.GraphicsMode
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Base64

/** A picture picked to send: made one the API takes, and kept with its chat's draft. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SentPictureTest {
    private val root get() = RuntimeEnvironment.getApplication().filesDir
    private val kept get() = File(root, "drafts/files").listFiles().orEmpty().map { it.name }.sorted()

    private fun png(w: Int, h: Int, colour: Int, hole: Boolean = false): ByteArray = ByteArrayOutputStream().also { out ->
        Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).apply { eraseColor(colour); if (hole) setPixel(w / 2, h / 2, 0) }
            .compress(Bitmap.CompressFormat.PNG, 100, out) }.toByteArray()

    @Before fun fresh() {
        Mesh.drafts.clear()
        File(root, "drafts").deleteRecursively()
        Queue.loadDrafts(root)
    }

    private fun until(what: String, done: () -> Boolean) { // (drafts are written on a thread of their own)
        for (i in 0 until 500) { if (done()) return; Thread.sleep(10) }
        org.junit.Assert.fail(what)
    }

    @Test fun aScreenshotGoesAsAJpeg() {
        val (type, data) = prepare(png(1080, 2400, Color.WHITE), "image/png")!! // (it could be see-through; it isn't)
        assertEquals("image/jpeg", type)
        assertEquals(706 to 1568, pictureSize(data))
    }

    @Test fun oneYouCanSeeThroughStaysAPng() {
        val (type, data) = prepare(png(1000, 2000, Color.argb(128, 255, 0, 0)), "image/png")!!
        assertEquals("image/png", type)
        assertTrue(seeThrough(BitmapFactory.decodeByteArray(data, 0, data.size)))
    }

    @Test fun oneSeeThroughPixelIsFound() {
        fun made(b: ByteArray) = BitmapFactory.decodeByteArray(b, 0, b.size)
        assertTrue(seeThrough(made(png(40, 30, Color.WHITE, hole = true))))
        assertFalse(seeThrough(made(png(40, 30, Color.WHITE))))
    }

    @Test fun aMessagesLineReadsBackTheSame() {
        val long = "AZaz09+/=".repeat(1000)
        val o = JSONObject().put("op", "input").put("n", 3).put("d", 1.5).put("yes", true).put("none", JSONObject.NULL).put("long", long)
            .put("odd", "é \"q\" \\ \u2028\n".repeat(1000)).put("empty", JSONObject()).put("a\"b", org.json.JSONArray().put("é\n").put(JSONObject().put("x", long)).put(org.json.JSONArray()))
        val line = String(JsonBytes.line(o), Charsets.UTF_8)
        assertEquals(line.length - 1, line.indexOf('\n')) // (one line, however it's written)
        assertEquals(o.toString(), JSONObject(line).toString())
    }

    @Test fun aSmallOneGoesAsItIs() {
        val b = png(300, 200, Color.WHITE)
        assertSame(b, prepare(b, "image/png")!!.second)
    }

    @Test fun aDraftsFilesAreWrittenOnce() {
        val f = Picked("a.png", "image/png", png(30, 20, Color.RED))
        Queue.setDraft("h/s", Mesh.Draft("one", listOf(f)))
        until("written") { kept == listOf(f.sum) }
        val file = File(root, "drafts/files/${f.sum}")
        assertTrue(file.setLastModified(1_000_000_000_000))
        Queue.setDraft("h/s", Mesh.Draft("two", listOf(f)))
        until("written again") { File(root, "drafts").listFiles()!!.any { it.name.endsWith(".json") && "\"two\"" in it.readText() } }
        assertEquals(1_000_000_000_000, file.lastModified())
        Mesh.drafts.clear()
        Queue.loadDrafts(root)
        val back = Mesh.drafts.getValue("h/s")
        assertEquals("two", back.text)
        assertArrayEquals(f.bytes, back.files.single().bytes)
        assertEquals("a.png" to "image/png", back.files.single().let { it.name to it.mime })
    }

    @Test fun aFileGoesWithTheLastDraftThatHasIt() {
        val f = Picked("a.png", "image/png", png(30, 20, Color.BLUE))
        val other = Picked("b.png", "image/png", png(30, 20, Color.GREEN))
        Queue.setDraft("h/s", Mesh.Draft("", listOf(f, other)))
        Queue.setDraft("h/t", Mesh.Draft("", emptyList(), listOf(Queued("later", listOf(f), "u1"))))
        until("both") { kept == listOf(f.sum, other.sum).sorted() }
        Queue.setDraft("h/s", null)
        until("the other gone") { kept == listOf(f.sum) }
        Queue.setDraft("h/t", null)
        until("none left") { kept.isEmpty() }
    }

    @Test fun oneKeptBeforeIsReadAndItsTextOutlivesALostFile() {
        val b = png(30, 20, Color.RED)
        val files = org.json.JSONArray().put(JSONObject().put("name", "a.png").put("mime", "image/png").put("data", Base64.getEncoder().encodeToString(b)))
            .put(JSONObject().put("name", "gone.png").put("mime", "image/png").put("file", "0000"))
        File(root, "drafts/x.json").writeText(JSONObject().put("key", "h/s").put("text", "hello").put("files", files).toString())
        File(root, "drafts/files").mkdirs()
        File(root, "drafts/files/stray").writeText("no draft names it")
        File(root, "another.json").writeText("not a draft's")
        Queue.loadDrafts(root)
        assertEquals("hello", Mesh.drafts.getValue("h/s").text)
        assertArrayEquals(b, Mesh.drafts.getValue("h/s").files.single().bytes)
        assertTrue(kept.isEmpty())
        assertTrue(File(root, "another.json").exists()) // (only what's in the drafts' own folder goes)
    }
}
