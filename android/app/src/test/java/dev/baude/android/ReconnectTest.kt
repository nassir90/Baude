package dev.baude.android

import dev.baude.android.screenshots.Way
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.shadows.ShadowSystemClock
import java.io.IOException
import java.time.Duration
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

/** A link made again quickly after the phone's slept (Connection): a try stuck connecting cut short by a kick and
 * made again on the same thread; what's asked while it's being made held and sent once it's up, or refused after
 * HOLD_MS; the app brought back, a link that's up asked whether it's there before anything's sent on it. */
@RunWith(RobolectricTestRunner::class)
class ReconnectTest {
    private val conns = ArrayList<Connection>()

    @After fun down() = conns.forEach { it.stop() }

    /** A host process: what each channel to it was asked ("n:op", n its channel's number, from 1); a channel's connect
     * held at gate, or till it's let go of (stuck); one gone dead under the phone (mute: nothing answered). */
    private class FakeHost {
        val ops = java.util.Collections.synchronizedList(ArrayList<String>())
        val openers = java.util.Collections.synchronizedSet(HashSet<Thread>())
        @Volatile var opens = 0
        @Volatile var stuck = false
        @Volatile var gate: CountDownLatch? = null
        @Volatile var muted = 0 // (the channel that's gone dead)
        @Volatile var changes = false // (it takes a subscribe's changes)
        @Volatile var traces = false // (its hello takes traces)
        val traced = java.util.Collections.synchronizedList(ArrayList<String>()) // (as ops: those sent with a trace)
        @Volatile var subscribed: JSONObject? = null
        @Volatile private var current: Pair<Way, Way>? = null

        /** The channel dropped, as the OS drops a socket. */
        fun kill() = current?.let { it.first.kill("Connection reset"); it.second.kill("Connection reset") }

        fun on(n: Int) = ops.filter { it.startsWith("$n:") }.map { it.substringAfter(":") }

        fun open(): Pipe {
            openers.add(Thread.currentThread())
            val n = ++opens
            val up = Way()
            val down = Way()
            current = up to down
            val let = CountDownLatch(1)
            val stuckHere = stuck
            val gateHere = gate
            thread(isDaemon = true) {
                try {
                    up.input.bufferedReader().forEachLine { line ->
                        val m = JSONObject(line)
                        val op = m.optString("op")
                        if (op == "ping") return@forEachLine
                        if (op == "subscribe") subscribed = m
                        ops.add("$n:$op")
                        if (m.has("trace")) traced.add("$n:$op")
                        if (muted == n) return@forEachLine
                        val r = when (op) {
                            "hello" -> JSONObject().put("op", "hello").put("server", JSONObject().put("id", "m-workshop").put("name", "workshop")
                                .apply { if (changes) put("lists_changes", true); if (traces) put("traces", true) })
                            "subscribe" -> JSONObject().put("op", "sessions").put("sessions", org.json.JSONArray())
                            "attach" -> JSONObject().put("op", "attached").put("session", m.optString("session"))
                            else -> JSONObject().put("op", "error").put("error", "unsupported operation")
                        }
                        m.opt("req")?.let { r.put("req", it) }
                        try { down.output.write((r.toString() + "\n").toByteArray()) } catch (_: IOException) {}
                    }
                } catch (_: IOException) {
                }
            }
            return object : Pipe {
                override val input = down.input
                override val output = up.output
                override val errors: java.io.InputStream = java.io.ByteArrayInputStream(ByteArray(0))
                override val closed get() = up.dead != null
                override val exit get() = -1
                override fun connect(ms: Int) {
                    if (stuckHere) { // (the network gone under it: waits till it's let go of)
                        let.await()
                        throw IOException("Socket closed")
                    }
                    gateHere?.await()
                }
                override fun disconnect() {
                    let.countDown()
                    up.kill("closed")
                    down.kill("closed")
                }
            }
        }
    }

    private inner class TestConn(val lab: FakeHost, private val hold: Long = HOLD_MS) : Connection(
        RuntimeEnvironment.getApplication(), Place.Direct(Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example")),
        identify = { _, _ -> }, route = { null }, heard = { _, _ -> }, changed = {}) {
        override fun open(): Pipe = lab.open()
        override val holdMs get() = hold
    }

    private fun started(host: FakeHost, hold: Long = HOLD_MS) = TestConn(host, hold).also { conns.add(it); it.start() }

    private fun until(ms: Long = 5_000, test: () -> Boolean) {
        val end = System.currentTimeMillis() + ms
        while (!test()) {
            if (System.currentTimeMillis() > end) throw AssertionError("not so after $ms ms")
            Thread.sleep(10)
        }
    }

    private fun attach(c: Connection): AtomicReference<JSONObject?> {
        val got = AtomicReference<JSONObject?>()
        c.request(Msg.Attach(session = "a").json()) { got.set(it) }
        return got
    }

    @Test fun kickCutsAStuckTryShort() {
        val host = FakeHost().apply { stuck = true }
        val c = started(host)
        until { host.opens == 1 && c.state == "connecting" }
        c.kick() // (just begun: left be)
        Thread.sleep(200)
        assertEquals(1, host.opens)
        ShadowSystemClock.advanceBy(Duration.ofMillis(STUCK_MS + 500))
        host.stuck = false
        c.kick()
        until { c.state == "up" }
        assertEquals(2, host.opens)
        assertEquals(1, host.openers.size) // (on the same thread: never two tries at once)
    }

    @Test fun onlyAHostThatTakesItIsAskedForChangesAlone() {
        for (takes in listOf(false, true)) {
            val host = FakeHost().apply { changes = takes }
            started(host)
            until { host.subscribed != null }
            assertEquals(takes, host.subscribed!!.has("changes")) // (one from before would refuse a subscribe with it)
            assertEquals(takes, host.subscribed!!.has("parts"))
            assertTrue(host.subscribed!!.getBoolean("archived"))
        }
    }

    @Test fun heldTillHelloThenSentOnce() {
        val host = FakeHost().apply { gate = CountDownLatch(1) }
        val c = started(host)
        until { host.opens == 1 && c.state == "connecting" }
        val got = attach(c)
        Thread.sleep(200)
        assertNull(got.get()) // (held, not refused as not connected)
        host.gate!!.countDown()
        until { got.get() != null }
        assertEquals("attached", got.get()!!.optString("op"))
        assertEquals(listOf("hello", "subscribe", "attach"), host.on(1))
    }

    /** Traced only by this link's own hello: not by the last one's, its host gone back to an older version since. */
    @Test fun tracedOnlyOnceThisHelloTakesThem() {
        val host = FakeHost().apply { traces = true }
        val c = started(host)
        until { c.state == "up" }
        val first = attach(c)
        until { first.get() != null }
        assertTrue("1:attach" in host.traced)
        assertFalse("1:hello" in host.traced)
        host.traces = false
        val gate = CountDownLatch(1)
        host.gate = gate
        host.kill()
        until { host.opens == 2 }
        val held = attach(c) // (made while the last hello's still what's known of it)
        gate.countDown()
        until { held.get() != null }
        assertEquals(emptyList<String>(), host.traced.filter { it.startsWith("2:") })
        assertEquals(1, host.on(2).count { it == "attach" })
    }

    @Test fun heldRefusedAfterHold() {
        val host = FakeHost().apply { stuck = true }
        val c = started(host, hold = 400)
        until { host.opens == 1 && c.state == "connecting" }
        val got = attach(c)
        Thread.sleep(150)
        assertNull(got.get())
        until(3_000) { got.get() != null }
        assertEquals(Connection.NOT_CONNECTED, got.get()!!.optString("error"))
        assertTrue(host.ops.none { it.endsWith(":attach") })
    }

    @Test fun heldAsItGoesThenSentOnTheNext() {
        val host = FakeHost()
        val c = started(host)
        until { c.state == "up" && host.on(1) == listOf("hello", "subscribe") }
        host.kill()
        until { c.state != "up" } // (down at once, before it's let go of)
        val got = attach(c)
        until { got.get() != null }
        assertEquals("attached", got.get()!!.optString("op"))
        assertEquals(listOf("hello", "subscribe", "attach"), host.on(2))
        assertEquals(1, host.ops.count { it.endsWith(":attach") })
    }

    @Test fun resumedDeadLinkSendsNothingOnIt() {
        val host = FakeHost()
        val c = started(host)
        until { c.state == "up" && host.on(1) == listOf("hello", "subscribe") }
        host.muted = 1 // (its socket dead: nothing comes back)
        c.resume(fresh = true)
        val got = attach(c)
        until(PROBE_MS + 4_000) { got.get() != null }
        assertEquals("attached", got.get()!!.optString("op"))
        assertEquals(listOf("hello", "subscribe", "hello"), host.on(1)) // (asked whether it's there; nothing else)
        assertEquals(listOf("hello", "subscribe", "attach"), host.on(2))
    }

    @Test fun resumedLiveLinkKept() {
        val host = FakeHost()
        val c = started(host)
        until { c.state == "up" && host.on(1) == listOf("hello", "subscribe") }
        c.resume(fresh = true)
        val got = attach(c)
        until { got.get() != null }
        assertEquals("attached", got.get()!!.optString("op"))
        assertEquals(listOf("hello", "subscribe", "hello", "attach"), host.on(1))
        Thread.sleep(PROBE_MS + 300)
        assertEquals(1, host.opens)
        assertEquals("up", c.state)
    }

    @Test fun resumedSilentLinkLetGoAtOnce() {
        val host = FakeHost()
        val c = started(host)
        until { c.state == "up" && host.on(1) == listOf("hello", "subscribe") }
        ShadowSystemClock.advanceBy(Duration.ofMillis(SILENT_MS + 1_000)) // (nothing heard since: the phone asleep)
        c.resume(fresh = true)
        val got = attach(c)
        until { got.get() != null }
        assertEquals("attached", got.get()!!.optString("op"))
        assertEquals(listOf("hello", "subscribe"), host.on(1)) // (not asked: let go of at once)
        assertEquals(listOf("hello", "subscribe", "attach"), host.on(2))
    }
}
