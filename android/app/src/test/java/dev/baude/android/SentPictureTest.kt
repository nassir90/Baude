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
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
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
    @get:Rule val tmp = TemporaryFolder()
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

    private fun noise(w: Int, h: Int, format: Bitmap.CompressFormat): ByteArray { // (as big as a picture gets)
        val random = java.util.Random(1)
        val b = Bitmap.createBitmap(IntArray(w * h) { random.nextInt() or (255 shl 24) }, w, h, Bitmap.Config.ARGB_8888)
        return ByteArrayOutputStream().also { b.compress(format, 100, it) }.toByteArray()
    }

    @Test fun aScreenshotStaysAPngMadeSmaller() { // (its text sharp)
        val (type, data) = prepare(png(1080, 2400, Color.WHITE), "image/png")!!
        assertEquals("image/png" to "image/png", type to mediaType(data)!!.first)
        assertEquals(706 to 1568, pictureSize(data))
    }

    @Test fun aPngTooBigAsOneGoesAsAJpeg() {
        val big = noise(1500, 1500, Bitmap.CompressFormat.PNG)
        assertTrue(big.size > WireConstants.IMAGE_BYTES_MAX)
        val (type, data) = prepare(big, "image/png")!!
        assertEquals("image/jpeg" to "image/jpeg", type to mediaType(data)!!.first)
        assertTrue(data.size <= WireConstants.IMAGE_BYTES_MAX)
    }

    @Test fun aPhotoStaysAJpeg() {
        val (type, data) = prepare(noise(2000, 1000, Bitmap.CompressFormat.JPEG), "image/jpeg")!!
        assertEquals("image/jpeg" to "image/jpeg", type to mediaType(data)!!.first)
        assertEquals(1568, pictureSize(data)!!.first)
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

    private fun json() = File(root, "drafts").listFiles()!!.single { it.name.endsWith(".json") }

    private fun again() { // (the app started again)
        Mesh.drafts.clear()
        Queue.loadDrafts(root)
    }

    @Test fun aFileCutShortIsWrittenAgain() {
        val f = Picked("a.png", "image/png", png(30, 20, Color.RED))
        val file = File(root, "drafts/files/${f.sum}")
        file.parentFile!!.mkdirs()
        file.writeBytes(f.bytes.copyOf(5))
        Queue.setDraft("h/s", Mesh.Draft("one", listOf(f)))
        until("whole") { file.length() == f.bytes.size.toLong() && "\"one\"" in runCatching { json().readText() }.getOrDefault("") }
        again()
        assertArrayEquals(f.bytes, Mesh.drafts.getValue("h/s").files.single().bytes)
    }

    @Test fun aLostPictureIsSaidAndItsMessageWaits() {
        Mesh.app = RuntimeEnvironment.getApplication()
        LinkCache.start(tmp.root)
        fun one(name: String, colour: Int) = Picked(name, "image/png", png(30, 20, colour))
        val (a, b, c) = listOf(one("a.png", Color.RED), one("b.png", Color.GREEN), one("c.png", Color.BLUE))
        Queue.setDraft("h/s", Mesh.Draft("", listOf(a), listOf(Queued("", listOf(b), "u1", offline = true),
            Queued("both", listOf(b, c), "u2", offline = true), Queued("fine", emptyList(), "u3", offline = true))))
        until("kept") { kept.size == 3 }
        File(root, "drafts/files/${a.sum}").writeBytes(a.bytes.copyOf(a.bytes.size).also { it[20] = 1 }) // (as long, not the same)
        assertTrue(File(root, "drafts/files/${b.sum}").delete())
        again()
        val chat = Mesh.openChat("h", "s")
        try {
            assertEquals("b.png couldn't be read\na.png couldn't be read", chat.said.value)
            assertTrue(chat.files.isEmpty())
            assertEquals(listOf("", "both", "fine"), chat.queued.map { it.text })
            assertEquals(listOf("b.png couldn't be read", "b.png couldn't be read", null), chat.queued.map { it.failed })
            assertArrayEquals(c.bytes, chat.queued[1].files.single().bytes)
            Queue.sendNow(chat, chat.queued[2]) // (its host's away: they wait for it, but what's nothing now isn't sent)
            assertEquals(listOf("u1"), chat.queued.filter { it.failed != null }.map { it.uuid })
        } finally {
            Mesh.closeAll()
        }
        until("kept as it is") { "couldn't be read" in json().readText() }
        again()
        assertEquals("b.png couldn't be read", Mesh.drafts.getValue("h/s").queue[0].failed) // (still, till it's dropped)
        assertEquals(null, Queue.takeLost("h", "s", null)) // (said once)
    }

    @Test fun whatsAttachedIsBackInANewProcess() {
        Mesh.app = RuntimeEnvironment.getApplication()
        LinkCache.start(tmp.root)
        val started = Shares::class.java.getDeclaredField("started").apply { isAccessible = true }
        val f = Picked("a.png", "image/png", png(30, 20, Color.RED))
        val out = android.os.Bundle()
        try {
            val chat = Mesh.openChat("h", "s")
            chat.files.add(f)
            chat.draft.value = "look"
            Shares.save(out)
            until("written") { kept == listOf(f.sum) && File(root, "drafts").listFiles()!!.any { it.name.endsWith(".json") } }
            Mesh.opened.clear() // (the process gone: nothing let go of, so nothing kept but what save did)
            Mesh.front = null
            again()
            started.set(Shares, false)
            Shares.restore(out, listOf("chat", "h", "s"))
            val back = Mesh.opened.single()
            assertEquals("look", back.draft.value)
            assertEquals("a.png", back.files.single().name)
            assertArrayEquals(f.bytes, back.files.single().bytes)
        } finally {
            started.set(Shares, false)
            Mesh.closeAll()
        }
    }
}
