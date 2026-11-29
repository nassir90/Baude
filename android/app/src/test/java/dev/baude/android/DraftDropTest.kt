package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** The phone's own host drops a new chat never written in once nobody's on it, as a host does, instead of keeping one
 * more "Untitled" for each New session; a draft made a Bot, or one written in, is kept. */
@RunWith(RobolectricTestRunner::class)
class DraftDropTest {
    @Test fun leftDrafts() {
        assertTrue(PhoneHost.leftDraft(JSONObject().put("draft", true).put("bot", JSONObject.NULL)))
        assertTrue(PhoneHost.leftDraft(JSONObject().put("draft", true)))
        assertFalse(PhoneHost.leftDraft(JSONObject().put("draft", false)))
        assertFalse(PhoneHost.leftDraft(JSONObject().put("draft", true).put("bot", JSONObject().put("name", "Fern"))))
    }
}
