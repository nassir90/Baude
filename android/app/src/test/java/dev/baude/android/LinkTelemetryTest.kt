package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

/** Why a link went, as LinkLog tells it (LinkReasons: its reason, cause and place, and the rows), the Connections rows
 * the Telemetry page shows, and a request's error noted with where it was made. */
@RunWith(RobolectricTestRunner::class)
class LinkTelemetryTest {
    private val ctx: android.content.Context get() = RuntimeEnvironment.getApplication()

    @Test fun reasons() {
        val r = LinkReasons
        assertEquals("let_go", r.reason(LinkReasons.Seen(stopped = true, silent = true, error = java.io.IOException("x"))))
        assertEquals("key", r.reason(LinkReasons.Seen(key = true)))
        assertEquals("no_route", r.reason(LinkReasons.Seen(noRoute = true)))
        assertEquals("silent", r.reason(LinkReasons.Seen(silent = true, eof = true)))
        assertEquals("hello_refused", r.reason(LinkReasons.Seen(helloRefused = true, said = "no")))
        assertEquals("server_closed", r.reason(LinkReasons.Seen(eof = true, said = "Connection to host closed")))
        assertEquals("server_closed", r.reason(LinkReasons.Seen(eof = true, exit = 1)))
        assertEquals("eof", r.reason(LinkReasons.Seen(eof = true)))
        assertEquals("eof", r.reason(LinkReasons.Seen()))
        assertEquals("socket", r.reason(LinkReasons.Seen(error = java.net.SocketException("Software caused connection abort"))))
        assertEquals("timeout", r.reason(LinkReasons.Seen(error = java.net.SocketTimeoutException("Read timed out"))))
        assertEquals("refused", r.reason(LinkReasons.Seen(error = Exception("session is down", java.net.ConnectException("x")))))
        assertEquals("dns", r.reason(LinkReasons.Seen(error = Exception("java.net.UnknownHostException: box.local"))))
        assertEquals("auth", r.reason(LinkReasons.Seen(error = Exception("Auth fail for methods 'publickey'"))))
    }

    @Test fun causes() {
        val wifi = "wifi 104"
        assertEquals("network_lost", LinkReasons.cause(LinkReasons.Device(network = null, front = true, screen = true)))
        assertEquals("network_changed", LinkReasons.cause(LinkReasons.Device(wifi, changedAgoMs = 2_000, frozeAgoMs = 1_000)))
        assertEquals("frozen", LinkReasons.cause(LinkReasons.Device(wifi, changedAgoMs = 600_000, frozeAgoMs = 1_000, idle = true)))
        assertEquals("idle", LinkReasons.cause(LinkReasons.Device(wifi, frozeAgoMs = 600_000, idle = true, screen = false)))
        assertEquals("screen_off", LinkReasons.cause(LinkReasons.Device(wifi, idle = false, front = false, screen = false)))
        assertEquals("background", LinkReasons.cause(LinkReasons.Device(wifi, front = false, screen = true)))
        assertNull(LinkReasons.cause(LinkReasons.Device(wifi, idle = false, front = true, screen = true)))
    }

    @Test fun places() {
        fun direct(a: String) = LinkReasons.place(Place.Direct(Host(name = "", user = "u", address = a)))
        assertEquals("lan", direct("192.168.1.20"))
        assertEquals("lan", direct("10.0.0.2"))
        assertEquals("lan", direct("172.20.1.1"))
        assertEquals("lan", direct("studio.local"))
        assertEquals("lan", direct("studio"))
        assertEquals("lan", direct("fe80::1"))
        assertEquals("direct", direct("172.32.1.1"))
        assertEquals("direct", direct("100.101.102.103"))
        assertEquals("direct", direct("box.example.com"))
        assertEquals("relay", LinkReasons.place(Place.Member("m1")))
        assertNull(LinkReasons.place(Place.Phone))
    }

    @Test fun rows() {
        val d = LinkReasons.Device("wifi 104", changedAgoMs = 5_000, front = false, screen = false, idle = false)
        val down = LinkReasons.ended(true, 1700000000.12345, d, "h1", "Studio", "lan",
            LinkReasons.Seen(error = java.net.SocketException("Connection reset")), "lost the connection to the host", 754.5, 0.0, 0)
        assertEquals("down", down.getString("kind"))
        assertEquals(1700000000.123, down.getDouble("at"), 0.0)
        assertEquals("phone", down.getString("app"))
        assertEquals("h1", down.getString("host"))
        assertEquals("Studio", down.getString("name"))
        assertEquals("lan", down.getString("place"))
        assertEquals("socket", down.getString("reason"))
        assertEquals("network_changed", down.getString("cause"))
        assertEquals("java.net.SocketException: Connection reset", down.getString("error"))
        assertEquals("lost the connection to the host", down.getString("said"))
        assertEquals(754.5, down.getDouble("up_seconds"), 0.0)
        assertFalse(down.has("down_seconds"))
        assertFalse(down.has("attempts"))
        assertEquals("wifi 104", down.getString("network"))
        assertEquals(false, down.getBoolean("screen"))
        assertEquals(false, down.getBoolean("front"))

        val failed = LinkReasons.ended(false, 1700000001.0, d, "mesh:m1", "Laptop", "relay", LinkReasons.Seen(noRoute = true),
            null, 0.0, 12.0, 3)
        assertEquals("failed", failed.getString("kind"))
        assertEquals("no_route", failed.getString("reason"))
        assertEquals(3, failed.getInt("attempts"))
        assertEquals(12.0, failed.getDouble("down_seconds"), 0.0)
        assertFalse(failed.has("up_seconds"))
        assertFalse(failed.has("error"))

        val letGo = LinkReasons.ended(true, 1700000002.0, d, "h1", null, "direct", LinkReasons.Seen(stopped = true), null, 5.0, 0.0, 0)
        assertEquals("let_go", letGo.getString("reason"))
        assertFalse(letGo.has("cause")) // (let go of here: nothing the device did)

        // (each kept as the phone's host keeps it)
        for (r in listOf(down, failed, letGo)) {
            val kept = TelemetryStore.link(JSONObject(r.toString()), "phone")!!
            for (k in r.keys()) assertEquals(k, r.get(k).toString(), kept.get(k).toString())
        }
        assertNull(TelemetryStore.link(JSONObject().put("at", 1.0).put("kind", "exploded"), "phone"))
        assertFalse(TelemetryStore.link(JSONObject(down.toString()).put("reason", "gremlins"), "phone")!!.has("reason"))
    }

    @Test fun connectionsRows() {
        val rows = listOf(
            Msg.TelemetryLink(at = 1.0, app = "phone", kind = "screen_off", screen = false),
            Msg.TelemetryLink(at = 2.0, app = "phone", kind = "down", host = "h1", name = "Studio", place = "lan", reason = "silent",
                cause = "frozen", upSeconds = 754.0, error = null),
            Msg.TelemetryLink(at = 3.0, app = "phone", kind = "failed", host = "h1", name = "Studio", place = "lan", reason = "timeout",
                attempts = 1L, error = "java.net.SocketTimeoutException: timeout"),
            Msg.TelemetryLink(at = 4.0, app = "phone", kind = "up", host = "h1", name = "Studio", place = "lan", downSeconds = 42.0,
                attempts = 2L))
        val shown = linkRows(rows)
        assertEquals(listOf("up", "failed", "down"), shown.map { it.kind })
        assertEquals("Studio Back After 42s" to "lan · 2 Tries", linkSaid(shown[0]))
        assertEquals("Studio Didn't Connect: timeout", linkSaid(shown[1]).first)
        assertEquals("lan · 1 Try · java.net.SocketTimeoutException: timeout", linkSaid(shown[1]).second)
        assertEquals("Studio Dropped: silent", linkSaid(shown[2]).first)
        assertEquals("lan · Up 12m 34s · frozen", linkSaid(shown[2]).second)
    }

    /** A connection whose host answers hello and then its stream ends: an up row, then a down row saying so. */
    @Test fun aHostYouHaveNotNamedIsCalledByItsOwnNameThenItsAddress() {
        val conn = Connection(ctx, Place.Direct(Host(id = "h2", name = "", user = "u", address = "192.168.1.5")),
            identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {})
        assertEquals("192.168.1.5", conn.named())
        conn.info = Msg.Info(name = "studio")
        assertEquals("studio", conn.named())
    }

    @Test fun connectionDropTold() {
        LinkLog.take()
        val pipe = object : Pipe {
            override val input = ByteArrayInputStream("{\"op\":\"hello\",\"req\":100}\n".toByteArray())
            override val output = ByteArrayOutputStream()
            override val errors = ByteArrayInputStream(ByteArray(0))
            override val closed = true
            override val exit = -1
            override fun connect(ms: Int) {}
            override fun disconnect() {}
        }
        val conn = object : Connection(ctx, Place.Direct(Host(id = "h1", name = "Studio", user = "u", address = "192.168.1.5")),
            identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {}) {
            override fun open(): Pipe = pipe
        }
        conn.start()
        val rows = ArrayList<JSONObject>()
        val until = System.currentTimeMillis() + 10_000
        while (rows.none { it.getString("kind") == "down" } && System.currentTimeMillis() < until) {
            rows.addAll(LinkLog.take())
            Thread.sleep(20)
        }
        conn.stop()
        val up = rows.first { it.getString("kind") == "up" }
        assertEquals("h1", up.getString("host"))
        assertEquals("lan", up.getString("place"))
        assertEquals(1, up.getInt("attempts"))
        val down = rows.first { it.getString("kind") == "down" }
        assertEquals("Studio", down.getString("name"))
        assertEquals("eof", down.getString("reason"))
        assertNotNull(down.opt("up_seconds"))
    }

    /** A request whose error is the user's, noted with where it was made: its caller's frames as its stack, its file and
     * function, and its fingerprint by them; not Connection's or PhoneErrors' own. */
    @Test fun requestErrorSaysWhereFrom() {
        PhoneErrors.take()
        val c = Connection(ctx, Place.Direct(Host(id = "h2", name = "Box", user = "u", address = "box.example.com")),
            identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {})
        var answer: JSONObject? = null
        c.request(Msg.Input(session = "s1", msg = JSONObject()).json()) { answer = it }
        assertEquals(Connection.NOT_CONNECTED, answer!!.optString("error"))
        val e = PhoneErrors.take().single()
        assertEquals("send", e.getString("kind"))
        assertEquals("LinkTelemetryTest.kt", e.getString("file"))
        assertEquals("LinkTelemetryTest.requestErrorSaysWhereFrom", e.getString("function"))
        assertEquals("send:input:not connected@LinkTelemetryTest.kt:LinkTelemetryTest.requestErrorSaysWhereFrom", e.getString("fingerprint"))
        val stack = e.getJSONArray("stack")
        assertTrue(stack.length() in 1..20)
        assertTrue(stack.getString(stack.length() - 1).contains("LinkTelemetryTest.requestErrorSaysWhereFrom"))
        for (i in 0 until stack.length()) assertFalse(stack.getString(i), stack.getString(i).contains("PhoneErrors."))
        // (one that isn't the user's: not noted)
        c.request(Msg.Ping().json()) {}
        assertTrue(PhoneErrors.take().isEmpty())
    }

    /** A stack cut short keeps Baude's own frames first, each where it was, the innermost last. */
    @Test fun stackKeepsOwnFrames() {
        val frames = (0 until 40).map { i ->
            if (i == 3 || i == 30) StackTraceElement("dev.baude.android.Ours$i", "f", "Ours.kt", i)
            else StackTraceElement("androidx.compose.Lib$i", "g", "Lib.kt", i)
        }
        val s = PhoneErrors.stackOf(frames)
        assertEquals(20, s.length())
        val said = (0 until s.length()).map { s.getString(it) }
        assertTrue(said.any { "Ours30" in it })
        assertTrue(said.indexOf(said.first { "Ours30" in it }) < said.indexOf(said.first { "Ours3." in it }))
        assertEquals("Lib.kt:0 Lib0.g", said.last())
        assertEquals(3, PhoneErrors.stackOf(frames.take(3)).length())
    }

    /** A main thread stall, noted with what it was running. */
    @Test fun stallNoted() {
        PhoneErrors.take()
        PhoneErrors.stalled(listOf(StackTraceElement("java.lang.Thread", "sleep", "Thread.java", 1),
            StackTraceElement("dev.baude.android.Markdown", "parse", "Markdown.kt", 42)), 6_200)
        val e = PhoneErrors.take().single()
        assertEquals("stall", e.getString("kind"))
        assertEquals("Markdown.kt", e.getString("file"))
        assertEquals("stall@Markdown.kt:Markdown.parse", e.getString("fingerprint"))
        assertEquals("Markdown.kt:42 Markdown.parse", e.getJSONArray("stack").getString(0))
    }
}
