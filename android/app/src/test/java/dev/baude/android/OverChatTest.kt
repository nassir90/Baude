package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The chat a screen is over, by its route: none when it's opened from Home, whatever the screen. */
class OverChatTest {
    @Test fun fromHomeNone() {
        for (screen in MainActivity.OVER) assertNull(screen, overChat(listOf(screen)))
        assertNull(overChat(listOf("feedback", "fixes")))
        assertNull(overChat(listOf("contacts")))
    }

    @Test fun itsHostAndSession() {
        assertEquals(listOf("h1", "s1"), overChat(listOf("fixes", "h1", "s1")))
        assertEquals(listOf("h1", "s1"), overChat(listOf("settings", "h1", "s1")))
        assertEquals(listOf("h1", "s1"), overChat(listOf("docker", "h2", "h1", "s1")))
        assertEquals(listOf("h1", "s1"), overChat(listOf("feedback", "h1", "s1", "fixes")))
        assertNull(overChat(listOf("chat", "h1", "s1")))
    }
}
