package dev.baude.android

import android.net.Uri
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.MessageDigest
import java.util.Base64

/** Files of any kind and size picked on the phone, given to their chat's host (BaudeInternal#771: "too big to send
 * (20 MB at most)", and only pictures, PDFs and text). */
@RunWith(RobolectricTestRunner::class)
class BigFilesTest {
    private val app get() = RuntimeEnvironment.getApplication()

    @Before fun fresh() {
        BigFiles.start(app.filesDir, emptyList())
    }

    private fun bytes(n: Int) = ByteArray(n) { (it * 31 % 251).toByte() }

    private fun pick(name: String, data: ByteArray): Pair<Picked?, String?> {
        val uri = Uri.parse("content://files/$name")
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri) { data.inputStream() }
        return read(app, uri)
    }

    /** A host that takes files as the daemon does, its link gone once `goes` bytes have come, if that's said. */
    private inner class Host(var goes: Int = -1) : Connection(app, Place.Direct(Host(id = "h1", name = "workshop", user = "dev",
        address = "workshop.example")), identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {}) {
        val got = ByteArrayOutputStream()
        var carried = 0
        var largest = 0
        var whole = false
        var dropped = false

        override fun request(msg: JSONObject, then: (JSONObject) -> Unit) {
            assertEquals(Op.ATTACH_FILE, msg.optString("op"))
            if (msg.optBoolean("drop")) {
                dropped = true
                return then(Msg.FileAttached(session = "s", id = msg.optString("id"), have = 0).json())
            }
            if (goes >= 0 && got.size() >= goes) return then(Msg.Error(error = WENT).json())
            val data = Base64.getDecoder().decode(msg.optString("data"))
            carried += data.size
            largest = maxOf(largest, data.size)
            if (msg.optLong("offset") == got.size().toLong()) got.write(data)
            if (msg.has("sha256") && got.size().toLong() == msg.getLong("size")) {
                assertEquals(MessageDigest.getInstance("SHA-256").digest(got.toByteArray()).joinToString("") { "%02x".format(it) }, msg.getString("sha256"))
                whole = true
            }
            then(Msg.FileAttached(session = "s", id = msg.optString("id"), have = got.size(), path = if (whole) "/there/room.mp4" else null).json())
        }
    }

    @Test fun aVideoOfAnySizeIsPickedAndNotHeld() {
        val data = bytes(30 * 1024 * 1024)
        val (picked, why) = pick("room.mp4", data)
        assertNull(why)
        assertEquals(0, picked!!.bytes.size)
        assertEquals(data.size.toLong(), picked.big!!.size)
        assertTrue(picked.big!!.at.readBytes().contentEquals(data))
    }

    @Test fun aFileGoesWholeInSmallPieces() {
        for (size in listOf(0, 5, 256 * 1024, 3_000_001)) {
            val data = bytes(size)
            val f = pick("room.mp4", data).first!!
            val host = Host()
            var there: String? = null
            assertNull(BigFiles.send(host, "s", f.name, f.big!!) { there = it })
            assertEquals("/there/room.mp4", there)
            assertArrayEquals(data, host.got.toByteArray())
            assertTrue(host.largest <= 256 * 1024)
            assertEquals(size, host.carried)
            assertEquals(size.toLong(), f.big!!.done)
        }
    }

    @Test fun oneWhoseLinkWentGoesOnFromWhatItsHostHas() {
        val data = bytes(5_000_000)
        val f = pick("room.mp4", data).first!!
        val host = Host(goes = 2_000_000)
        assertEquals(Connection.WENT, BigFiles.send(host, "s", f.name, f.big!!) {}?.optString("error"))
        host.goes = -1
        assertNull(BigFiles.send(host, "s", f.name, f.big!!) {})
        assertArrayEquals(data, host.got.toByteArray())
        assertEquals(data.size, host.carried)
    }

    @Test fun oneStoppedIsLetGoOfThere() {
        val f = pick("room.mp4", bytes(1_000_000)).first!!
        f.big!!.stopped = true
        val host = Host()
        assertEquals(BigFiles.STOPPED, BigFiles.send(host, "s", f.name, f.big!!) {}?.optString("error"))
        assertTrue(host.dropped && !host.whole)
    }

    @Test fun oneAskedForTwiceAtOnceGoesOnce() {
        val data = bytes(5_000_000)
        val f = pick("room.mp4", data).first!!
        val host = Host()
        val said = java.util.Collections.synchronizedList(ArrayList<String?>())
        val both = List(2) { kotlin.concurrent.thread { said.add(BigFiles.give(host, "h1", "s", f.name, f.big!!)?.toString()) } }
        both.forEach { it.join() }
        assertEquals(listOf(null, null), said.toList())
        assertEquals("h1/s" to "/there/room.mp4", f.big!!.there)
        assertArrayEquals(data, host.got.toByteArray())
        assertEquals(data.size, host.carried)
    }

    @Test fun whatsWrittenAsFilesGoWaitsBehindThemAndIsKept() {
        val f = pick("room.mp4", bytes(1_000_000)).first!!
        val next = pick("plan.zip", bytes(1_000)).first!!
        val chat = Chat("h1", "s")
        chat.sent.add(Outgoing("u1", emptyList(), "What's in this room?", listOf(f), kept = true))
        assertTrue(chat.filing)
        Queue.submit(chat, working = false, "And this?", listOf(next))
        assertEquals(listOf("And this?" to 0), chat.queued.map { it.text to it.hosted })
        // (the app ended meanwhile: both are there as it starts, each with its file)
        Queue.loadDrafts(app.filesDir)
        Queue.save(chat)
        val deadline = System.currentTimeMillis() + 10_000
        while (File(app.filesDir, "drafts").listFiles().orEmpty().none { it.name.endsWith(".json") } && System.currentTimeMillis() < deadline) Thread.sleep(20)
        Mesh.drafts.clear()
        Queue.loadDrafts(app.filesDir)
        assertEquals(listOf("What's in this room?" to f.big!!.id, "And this?" to next.big!!.id),
            Mesh.drafts["h1/s"]!!.queue.map { it.text to it.files.single().big!!.id })
        f.big!!.there = "h1/s" to "/there/room.mp4"
        assertTrue(!chat.filing)
    }

    @Test fun oneIsKeptWithItsDraftAndSweptOnceNothingHasIt() {
        val f = pick("room.mp4", bytes(100_000)).first!!
        val back = BigFiles.read(JSONObject(BigFiles.json(f.big!!).toString()))!!
        assertEquals(f.big!!.id to 100_000L, back.id to back.size)
        BigFiles.start(app.filesDir, listOf(f))
        assertTrue(f.big!!.at.isFile)
        BigFiles.start(app.filesDir, emptyList())
        assertTrue(!f.big!!.at.exists() && File(app.filesDir, "attached").listFiles().orEmpty().isEmpty())
        assertNull(BigFiles.read(BigFiles.json(f.big!!)))
    }

    @Test fun itsMessageSaysWhereItIsThere() {
        val f = pick("room.mp4", bytes(3_000_000)).first!!
        assertEquals("", BigFiles.said(listOf(f)))
        f.big!!.there = "h/s" to "/there/room.mp4"
        assertEquals("Attached file: [room.mp4](</there/room.mp4>) (${formatBytes(3_000_000)})", BigFiles.said(listOf(f)))
        assertEquals(0, fileBlocks(listOf(f)).length())
    }
}
