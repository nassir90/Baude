package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PermissionModeTest {
    @Test fun heldDeliveryFollowsTheListingAndCoexistsWithErrors() {
        val hold = "Inbox reply from Studio Laptop on hold. Shell access is required"
        val error = Wording.ChatTurns.couldntRevert(why = Wording.HostStatus.noAnswer)
        val chat = Msg.Session(id = "chat", deliveryHold = hold)
        assertEquals(listOf(error, hold), modeStatus(chat, error, null).lines)
        assertEquals(listOf(error), modeStatus(Msg.Session(id = "chat"), error, null).lines)
    }

    @Test fun savedChoiceFollowsTheListingAcrossLaunchAndCancellation() {
        val saved = Msg.Session(id = "chat", mode = "default", nextPermissionMode = "bypassPermissions")
        assertEquals("Manual is active. Bypass permissions will apply the next time this chat starts.", nextModeLine(saved))
        assertNull(nextModeLine(Msg.Session(id = "chat", mode = "plan")))
        assertNull(nextModeLine(Msg.Session(id = "chat", mode = "bypassPermissions")))
        assertNull(nextModeLine(null))
    }

    @Test fun errorsStayFirstAndAListingResolvesTheWait() {
        val chat = Msg.Session(id = "chat", mode = "default")
        val saved = Msg.Session(id = "chat", mode = "default", nextPermissionMode = "bypassPermissions")
        val error = Wording.ChatTurns.couldntRevert(why = Wording.HostStatus.noAnswer)
        val both = modeStatus(saved, error, "bypassPermissions")
        assertEquals(listOf(error, nextModeLine(saved)), both.lines)
        assertNull(both.waiting)
        val slow = modeStatus(chat, error, "plan")
        assertEquals(listOf(error, Wording.ChatHeader.modeWaiting(mode = Wording.ModeEffort.plan)), slow.lines)
        val answered = modeStatus(Msg.Session(id = "chat", mode = "plan"), error, slow.waiting)
        assertNull(answered.waiting)
        assertEquals(listOf(error), answered.lines)
        assertEquals(emptyList<String>(), modeStatus(chat, null, answered.waiting).lines)
    }
}
