package dev.baude.android

import android.os.Looper
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** What the phone's app holds, in a memory snapshot (MemorySnap: its caches' registry, each with its change since the
 * snapshot before), rolled up as they age (TelemetryStore.rollMemory, memsnap.roll's), and as the Telemetry page says
 * them (byProcess, memorySaid, memoryChildren: telemetryview's, the same). */
@RunWith(RobolectricTestRunner::class)
class MemorySnapTest {
    @Test fun heldAndItsChange() {
        val first = MemorySnap.held(mapOf("chat.lines" to MemorySnap.Held(120), "markdown.pictures" to MemorySnap.Held(3, 9_000_000)), null)
        assertEquals("chat.lines", first.getJSONObject(0).getString("name"))
        assertTrue(first.getJSONObject(0).isNull("count_change"))
        val next = MemorySnap.held(mapOf("chat.lines" to MemorySnap.Held(150), "markdown.pictures" to MemorySnap.Held(2, 6_000_000)),
            mapOf("chat.lines" to MemorySnap.Held(120), "markdown.pictures" to MemorySnap.Held(3, 9_000_000)))
        assertEquals(30, next.getJSONObject(0).getLong("count_change"))
        assertTrue(next.getJSONObject(0).isNull("bytes"))
        assertEquals(-3_000_000, next.getJSONObject(1).getLong("bytes_change"))
    }

    @Test fun aSnapshot() {
        var n = 5L
        MemorySnap.hold("test.cache") { MemorySnap.Held(n, n * 100) }
        MemorySnap.take()
        n = 9
        val r = MemorySnap.take()
        assertEquals("phone", r.getString("app"))
        assertTrue(r.getDouble("took") >= 0)
        assertTrue(r.getJSONArray("totals").list().any { it.getString("name") == "java_max" && it.getLong("bytes") > 0 })
        val held = r.getJSONArray("held").list().first { it.getString("name") == "test.cache" }
        assertEquals(4, held.getLong("count_change"))
        assertEquals(400, held.getLong("bytes_change"))
        Msg.TelemetryMemory.from(r) // (as the wire has it)
    }

    /** A cache made on the main thread (the first chat opened) while a snapshot waits for that thread: neither waits for
     * the other. */
    @Test fun aCacheIsMadeAsOneIsTaken() {
        var row: JSONObject? = null
        val taking = Thread { row = MemorySnap.take() }.apply { start() }
        while (taking.isAlive && taking.stackTrace.none { it.className == "java.util.concurrent.CountDownLatch" }) Thread.sleep(1)
        assertTrue("it waits for the main thread", taking.isAlive)
        MemorySnap.hold("test.made") { MemorySnap.Held(1) }
        assertTrue("made only once the snapshot had given up waiting", taking.isAlive)
        shadowOf(Looper.getMainLooper()).idle()
        taking.join()
        assertTrue("and what's held is in it", row!!.getJSONArray("held").length() > 0)
    }

    private fun snap(at: Double, count: Long, change: Long?, objects: Long? = null, app: String = "phone", pid: Long = 7) =
        JSONObject().put("at", at).put("app", app).put("pid", pid).apply { objects?.let { put("objects", it) } }
            .put("totals", org.json.JSONArray(listOf(JSONObject().put("name", "pss_total").put("bytes", 300L shl 20))))
            .put("held", org.json.JSONArray(listOf(JSONObject().put("name", "chat.lines").put("count", count)
                .put("bytes", JSONObject.NULL).put("count_change", change ?: JSONObject.NULL).put("bytes_change", JSONObject.NULL))))

    @Test fun rolledUp() {
        val out = TelemetryStore.rollMemory(listOf(snap(1000.0, 10, null), snap(1030.0, 15, 5), snap(1060.0, 12, -3)), 600)
        assertEquals(1, out.size)
        assertEquals(600, out[0].getInt("at"))
        val h = out[0].getJSONArray("held").getJSONObject(0)
        assertEquals(12, h.getLong("count"))
        assertEquals(2, h.getLong("count_change"))
    }

    @Test fun shown() {
        val rows = listOf(snap(1.0, 10, null), snap(2.0, 15, 5), snap(3.0, 22, 7), snap(2.0, 4, null, 400_000, "host", 1))
            .map { Msg.TelemetryMemory.from(it) }.sortedBy { it.at?.toDouble() }
        val procs = MemorySnap.byProcess(rows)
        assertEquals(listOf("host", "phone"), procs.map { it.app })
        assertEquals(listOf(Triple("chat.lines", 12L, 0L)), procs[1].grew)
        assertEquals("300 MB", memorySaid(procs[1]))
        assertEquals("300 MB · 400.0k Objects", memorySaid(procs[0]))
        assertEquals(listOf("chat.lines" to "+12 · 0.0 kB", "pss_total" to "300 MB"), memoryChildren(procs[1]))
        assertEquals(Wording.Telemetry.nothingGrew to null, memoryChildren(procs[0])[0])
        assertEquals(listOf("950", "12.3k", "1.2M", "1,000"), listOf(950L, 12_345L, 1_234_567L, 1000L).map { MemorySnap.saidCount(it) })
        assertEquals("+64 kB", saidBytes(64 * 1024))
    }
}
