package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What the Mesh page and the restart dialog say of a host's restart, from its restart_status: the desktop's words
 * (client-core's restart_status.rs has the same cases). */
@RunWith(RobolectricTestRunner::class)
class RestartStatusTest {
    private val waiting = """{"op": "restart_status", "commit": "0a1b2c3d4", "to": "7d71fac59", "pending": true,
        "paused": false, "left": [], "cuts": 2, "may_restart": true, "blockers": [
        {"kind": "chat", "session": "b", "name": "Settings", "what": "cargo build"},
        {"kind": "terminal", "terminal": "t", "name": "Release build", "what": "make"},
        {"kind": "task", "session": "b", "name": "Nightly"}, {"kind": "chat", "name": ""}]}"""

    private fun told(text: String) = RestartKnown.Told(Msg.RestartStatusReply.from(JSONObject(text)))
    private fun lines(known: RestartKnown?, info: Msg.RestartState? = null) = restartLines(known, info, "Studio") { blockerTitle("h1", it) }
    private fun said(known: RestartKnown?, info: Msg.RestartState? = null) = restartSaid(known, info, "Studio", up = true)

    @Test fun meshAndTheDialogSayTheSameOfAHostWaiting() {
        val line = "7d71fac is ready: it starts once 4 things running there are done"
        assertEquals(listOf(line, "Settings, Release build, Nightly and 1 more"), lines(told(waiting)))
        val d = said(told(waiting))
        assertEquals(listOf(line, "Force Restart stops what's listed now",
            "2 chats are at work: Force Restart cuts their turns short"), d.lines)
        assertEquals(listOf("Settings", "Release build", "Nightly", "Something you don't have access to see"),
            d.rows!!.map { blockerTitle("h1", it) })
        assertTrue(d.can)
    }

    @Test fun terminalsNobodyHasOpenAreListedAsEndedToo() {
        val quiet = told("""{"op": "restart_status", "to": null, "pending": false, "paused": false, "blockers": [],
            "left": [{"kind": "terminal", "name": "Index rebuild"}], "cuts": 0, "may_restart": true}""")
        assertEquals(listOf("1 terminal nobody has open is listed too: any restart ends it"), said(quiet).lines)
        assertEquals("Index rebuild", said(quiet).rows!!.single().name)
        assertEquals(emptyList<String>(), lines(quiet))
    }

    @Test fun oneThatRefusesThisPhoneOffersNeither() {
        val d = said(told(waiting.replace("\"may_restart\": true", "\"may_restart\": false")))
        assertFalse(d.can)
        assertEquals("Studio doesn't let you restart it: that's set there, in Settings → Access", d.lines.last())
    }

    @Test fun anOlderHostIsNotSaidToHaveNothingRunning() {
        val older = "Studio runs an older version, which can't say what a restart would stop or whether an update is waiting"
        assertEquals(listOf(older), lines(RestartKnown.Older))
        assertNull(said(RestartKnown.Older).rows)
        assertTrue(said(RestartKnown.Older).can)
        val info = Msg.RestartState(paused = false, blockers = listOf(Msg.RestartBlocker(kind = "chat", name = "Settings")))
        assertEquals(listOf("Restarting the daemon once 1 thing is done", "Settings"), lines(RestartKnown.Older, info))
        assertEquals("Settings", said(RestartKnown.Older, info).rows!!.single().name)
    }

    @Test fun oneNotAskedYetOrNotAnsweringSaysSo() {
        assertEquals(listOf("Asking Studio what's running…"), said(null).lines)
        assertEquals(emptyList<String>(), lines(null))
        val why = "Studio didn't say what's running: the connection was lost"
        assertEquals(listOf(why), said(RestartKnown.Unanswered("the connection was lost")).lines)
        assertNull(said(RestartKnown.Unanswered("the connection was lost")).rows)
    }
}
