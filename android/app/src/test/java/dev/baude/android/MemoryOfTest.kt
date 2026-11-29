package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Whose memory a chat's Memory page shows (memoryOf): a Bot's own; a Bot's subchat's, its Bot's, on the Bot's host
 * (BaudeInternal#400); none for a chat of no Bot's. */
class MemoryOfTest {
    private val bot = "22222222-2222-4222-8222-222222222222"

    @Test fun botsOwn() =
        assertEquals("h1" to "a", memoryOf("h1", "a", Msg.Session(id = "a", bot = Msg.BotListing(name = "Helper"))))

    @Test fun subchatsBotOnItsHost() =
        assertEquals("h2" to bot, memoryOf("h1", "c", Msg.Session(id = "c", botOf = Msg.BotOf(id = bot, host = "h2"))))

    @Test fun subchatsBotHereWhenNoHostSaid() =
        assertEquals("h1" to bot, memoryOf("h1", "c", Msg.Session(id = "c", botOf = Msg.BotOf(id = bot))))

    @Test fun plainChatHasNone() = assertNull(memoryOf("h1", "p", Msg.Session(id = "p")))
}
