package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.json.JSONObject

@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
class PermissionModeTest {
    @Test fun heldDeliveryFollowsTheListingAndCoexistsWithErrors() {
        val hold = "Inbox replies from “Studio Laptop” and “Tablet” (44444444) on hold. Shell access is required"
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

    @Test fun delayedRefusalAndDenialClearOnlyTheirOwnWait() {
        val chrome = Chrome()
        val listed = Msg.Session(id = "chat", mode = "bypassPermissions", nextPermissionMode = "plan")
        val stale = ModePick("default", "bypassPermissions", "claude")
        val pick = ModePick("plan", "bypassPermissions", "claude")
        chrome.modePick = pick
        pick.slow(chrome)
        val refused = JSONObject().put("request_id", stale.id).put("subtype", "error").put("error", "Unavailable.")
        assertNull(pick.answer(chrome, refused, listed))
        assertNull(stale.finish(chrome, listed, "denied"))
        assertEquals("plan", chrome.waitingMode.value)
        assertNull(pick.answer(chrome, refused.put("request_id", pick.id), listed))
        val refusal = requireNotNull(chrome.modeRefusal.value)
        val reason = refusal.forListing(listed)
        assertNull(refusal.forListing(Msg.Session(id = "chat", mode = "plan")))
        assertNull(chrome.waitingMode.value)
        assertEquals("Couldn't switch to Plan: Unavailable (still Bypass permissions)", reason)
        assertEquals(listOf(reason, nextModeLine(listed)), modeStatus(listed, reason, null).lines)
        chrome.modePick = stale
        stale.slow(chrome)
        assertNull(stale.finish(chrome, listed, "access denied"))
        val denial = chrome.modeRefusal.value?.forListing(listed)
        assertEquals("Couldn't switch to Manual: access denied (still Bypass permissions)", denial)
        assertNull(chrome.waitingMode.value)
        stale.slow(chrome)
        assertNull(chrome.waitingMode.value)
    }
}
