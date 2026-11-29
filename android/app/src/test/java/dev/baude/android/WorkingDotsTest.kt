package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class WorkingDotsTest {
    @Test fun states() {
        assertEquals(DotsState.NONE, dotsState(false, false, 100, 100, false))
        assertEquals(DotsState.WORKING, dotsState(true, false, 100, 100 + ACTIVE_MS - 1, false))
        assertEquals(DotsState.QUIET, dotsState(true, false, 100, 100 + ACTIVE_MS, false))
        assertEquals(DotsState.WORKING, dotsState(true, false, 100, 100 + ACTIVE_MS, true))
        assertEquals(DotsState.ASKING, dotsState(true, true, 100, 100, true))
        assertEquals(DotsState.NONE, dotsState(false, true, 100, 100, true))
    }

    @Test fun sentWaitsForItsModelsFirstOutput() {
        val chat = Chat("host", "session")
        chat.unacked["sent"] = true
        chat.heardAgent(JSONObject().put("type", "stream_event").put("parent_tool_use_id", "child"))
        assertTrue(chat.unacked["sent"] == true)
        chat.heardAgent(JSONObject().put("type", "stream_event"))
        assertFalse(chat.unacked.containsKey("sent"))
    }
}
