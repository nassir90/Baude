package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PermissionModeTest {
    @Test fun savedChoiceFollowsTheListingAcrossLaunchAndCancellation() {
        val saved = Msg.Session(id = "chat", mode = "default", nextPermissionMode = "bypassPermissions")
        assertEquals("Manual is active. Bypass permissions will apply the next time this chat starts.", nextModeLine(saved))
        assertNull(nextModeLine(Msg.Session(id = "chat", mode = "plan")))
        assertNull(nextModeLine(Msg.Session(id = "chat", mode = "bypassPermissions")))
        assertNull(nextModeLine(null))
    }
}
