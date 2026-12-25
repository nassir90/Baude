package dev.baude.android

import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

/** A chat's sign-in card is about the subscription the chat's on: it goes as the chat's moved to one that's signed in, and
 * is back if it's moved back (BaudeInternal#804). */
@RunWith(RobolectricTestRunner::class)
class SignInCardTest {
    private val needed = Msg.ChatLogin(state = "needed", expired = true, reason = WHY, turn = 1)

    @Before fun start() {
        Mesh.app = RuntimeEnvironment.getApplication()
        on(null)
    }

    @After fun end() {
        Mesh.closeAll()
        Mesh.sessions.remove("h")
    }

    /** The chat as its host lists it, on an account of the host's (null: the CLI's own sign-in). */
    private fun on(account: String?) {
        val s = JSONObject().put("id", "s").put("state", "idle").put("size", 0)
        account?.let { s.put("account", JSONObject().put("id", it).put("name", "Work").put("provider", "claude").put("kind", "token")) }
        Mesh.sessions["h"] = listOf(Msg.Session.from(s))
    }

    private fun chat() = Chat("h", "s").also { it.lines.add(Line("you", "Check the tide times")); it.lines.add(Line("error", WHY)) }
    private fun kinds(chat: Chat) = chat.lines.map { it.kind }
    private fun card(chat: Chat) = Logins.all[chat.lines.single { it.kind == "login" }.text]!!

    @Test fun itGoesAsItsHostSaysTheChatsNewSubscriptionHasNothingToSignInFor() {
        val chat = chat()
        Logins.hostSaid(chat, needed)
        assertEquals(listOf("you", "login"), kinds(chat))
        on("work")
        Logins.follow(chat) // (listed on the other first: still its host's to say)
        Logins.hostSaid(chat, null)
        assertEquals("what the turn failed for stays in the chat", listOf("you", "error"), kinds(chat))
        on(null)
        Logins.follow(chat)
        Logins.hostSaid(chat, needed)
        assertEquals(listOf("you", "login"), kinds(chat))
        assertEquals("ask", card(chat).stage.value)
    }

    @Test fun oneFromAHostThatKeepsNoSignInGoesAsTheChatsListedOnAnother() {
        val chat = chat()
        chat.chrome.keepsLogin = false
        Logins.ask(chat, WHY)
        Logins.follow(chat)
        assertEquals("still on it", listOf("you", "login"), kinds(chat))
        on("work")
        Logins.follow(chat)
        assertEquals(listOf("you", "error"), kinds(chat))
    }

    @Test fun oneSignedInToFromHereGoesOnceTheChatsOnAnother() {
        val chat = chat()
        Logins.hostSaid(chat, needed)
        Logins.hostSaid(chat, Msg.ChatLogin(state = "signed_in", who = "dev@shop.example"))
        Logins.hostSaid(chat, null)
        Logins.follow(chat)
        assertEquals("said while it's on it", "signed", card(chat).stage.value)
        val listed = Mesh.sessions.remove("h")
        Logins.follow(chat)
        assertEquals("not listed, with its link down: not a move", listOf("you", "login"), kinds(chat))
        Mesh.sessions["h"] = listed!!
        on("work")
        Logins.follow(chat)
        assertEquals(listOf("you", "error"), kinds(chat))
    }

    @Test fun oneSaidBeforeTheChatsListedBackStaysOnceSignedIn() {
        val chat = chat()
        on("work")
        Logins.hostSaid(chat, needed) // (moved back, as its host says at once; listed so a moment later)
        on(null)
        Logins.follow(chat)
        Logins.hostSaid(chat, Msg.ChatLogin(state = "signed_in", who = "dev@shop.example"))
        Logins.follow(chat)
        assertEquals("signed", card(chat).stage.value)
    }

    @Test fun oneAskedForHereIsOnlyAboutTheAccountTheChatWasOn() {
        on("work")
        val chat = Chat("h", "s")
        Logins.start(chat, emptyList())
        Logins.follow(chat)
        assertEquals("ask", card(chat).stage.value)
        on(null)
        Logins.follow(chat)
        assertEquals(emptyList<String>(), kinds(chat))
    }

    @Test fun theNextErrorIsShownOnceACardHasGone() {
        val chat = Chat("h", "s")
        Logins.hostSaid(chat, needed) // (its error's line not read yet)
        assertEquals(true, chat.chrome.loginStandsIn)
        on("work")
        Logins.hostSaid(chat, null)
        assertEquals(false, chat.chrome.loginStandsIn)
    }

    private companion object {
        const val WHY = "Failed to authenticate: this login reached its time limit and cannot be renewed."
    }
}
