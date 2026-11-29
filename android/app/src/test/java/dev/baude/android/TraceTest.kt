package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A request's trace (Traces, as wire.py's): put on a traced request for a host that takes it, none for one that doesn't,
 * a span of the request it's made handling; and kept on the phone's own error and link rows. */
@RunWith(RobolectricTestRunner::class)
class TraceTest {
    @Test fun onto() {
        val sent = Traces.onto(Msg.Input(session = "s1", msg = JSONObject()).json(), true).getJSONObject("trace")
        assertTrue(Regex("[0-9a-f]{32}").matches(sent.getString("id")))
        assertTrue(Regex("[0-9a-f]{16}").matches(sent.getString("span")))
        assertTrue(sent.isNull("parent"))
        assertEquals("baude-android", sent.getJSONObject("from").getString("app"))
        assertTrue(WireCheck.problems(Msg.Input(session = "s1", msg = JSONObject()).json().put("req", 1).put("trace", sent)).isEmpty())
        val old = Msg.Input(session = "s1", msg = JSONObject()).json().put("trace", sent)
        assertFalse(Traces.onto(old, false).has("trace")) // (a host before traces would refuse it)
        assertFalse(Traces.onto(Msg.Ping().json(), true).has("trace"))
        val passed = Traces.new(sent)
        assertEquals(sent.getString("id"), passed.getString("id"))
        assertEquals(sent.getString("span"), passed.getString("parent"))
        assertNotEquals(sent.getString("span"), passed.getString("span"))
    }

    @Test fun errorAndLinkRowsKeepIt() {
        PhoneErrors.take()
        val msg = Traces.onto(Msg.Input(session = "s1", msg = JSONObject()).json(), true)
        PhoneErrors.watching(msg) {}(WireCheck.refused(WireCheck.INVALID, 1, "input.msg: no"))
        val e = PhoneErrors.take().single()
        assertEquals(msg.getJSONObject("trace").getString("id"), e.getJSONObject("trace").getString("id"))
        val d = LinkReasons.Device("wifi 104", front = true, screen = true)
        val down = LinkReasons.ended(true, 1700000000.0, d, "h1", "Studio", "lan", LinkReasons.Seen(eof = true), null,
            5.0, 0.0, 0, "4bf92f3577b34da6a3ce929d0e0e4736")
        assertEquals("4bf92f3577b34da6a3ce929d0e0e4736", down.getString("trace"))
        assertEquals("4bf92f3577b34da6a3ce929d0e0e4736", TelemetryStore.link(down, "phone")!!.getString("trace"))
    }
}
