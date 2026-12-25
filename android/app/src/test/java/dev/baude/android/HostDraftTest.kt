package dev.baude.android

import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Two boxes for one Inbox ask (this phone's, and another head's), each a HostDraft, on a host that keeps the box's
 * draft: what one writes comes into the other, the same text every time and never a copy
 * after another, and a send empties it once, nothing from before it written back. */
@RunWith(RobolectricTestRunner::class)
class HostDraftTest {
    /** The host: one ask's draft, kept and told the other box (draft_changed). */
    private class Host {
        var draft: JSONObject? = null
        val boxes = mutableListOf<HostDraft>()

        fun save(from: HostDraft, msg: JSONObject): JSONObject {
            val was = draft ?: JSONObject()
            val epoch = was.optLong("epoch")
            val sent = msg.optString("sent").ifBlank { null }
            if (sent != null && sent == was.optString("sent")) return JSONObject().put("op", Op.DRAFT_SAVED).put("ask", "a").put("draft", was)
            if (msg.getLong("epoch") < epoch)
                return JSONObject().put("op", Op.ERROR).put("error", "stale").put("code", WireCheck.STALE).put("draft", was)
            val d = JSONObject().put("text", if (sent != null) "" else msg.getString("text")).put("rev", was.optLong("rev") + 1)
                .put("epoch", maxOf(epoch, msg.getLong("epoch")) + if (sent != null) 1 else 0)
                .put("sent", sent ?: was.optString("sent")).put("head", msg.getString("head"))
            draft = d
            for (b in boxes) if (b !== from) b.came(Msg.ChatDraft.from(d))
            return JSONObject().put("op", Op.DRAFT_SAVED).put("ask", "a").put("draft", d)
        }
    }

    private fun box(host: Host, text: Array<String>): HostDraft = HostDraft("ask") { "a" }.also { b ->
        b.markdown = { text[0] }
        b.put = { t -> text[0] = t; b.putText = t }
        b.keeps = { true }
        b.request = { msg, done ->
            assertEquals("a", msg.getString("ask"))
            done(host.save(b, msg))
            true
        }
        b.later = { _, f -> f() }
        host.boxes.add(b)
    }

    @Test fun twoHeadsSeeEachOthersDraftOnce() = runBlocking {
        val host = Host()
        val phone = arrayOf("")
        val desk = arrayOf("")
        val p = box(host, phone)
        val d = box(host, desk)
        p.attached(null)
        d.attached(null)
        phone[0] = "Keep the second layout"
        p.typed(phone[0])
        assertEquals("Keep the second layout", desk[0])
        repeat(5) { i -> // (round and round: the last write, never one copy after another, #415)
            val (from, mine) = if (i % 2 == 0) d to desk else p to phone
            mine[0] = "Keep the second layout" + "!".repeat(i + 1)
            from.typed(mine[0])
            assertEquals(mine[0], phone[0])
            assertEquals(mine[0], desk[0])
        }
        assertEquals(1, Regex("Keep the second layout").findAll(desk[0]).count())
        assertTrue(!p.dirty && !d.dirty)

        phone[0] = "" // (sent: emptied once, for every box)
        p.sentNow()
        assertEquals("", desk[0])
        assertEquals(1L, host.draft!!.getLong("epoch"))
        d.epoch = 0 // (the other's typing, from before the send)
        d.typedIn = 0
        val rev = host.draft!!.getLong("rev")
        d.save("Keep the second layout!!!!! and old")
        assertEquals(rev, host.draft!!.getLong("rev"))
        assertEquals("", host.draft!!.getString("text"))
    }

    @Test fun heldWhileTypingThenPutIn() = runBlocking {
        val host = Host()
        val phone = arrayOf("")
        val desk = arrayOf("")
        val p = box(host, phone)
        val d = box(host, desk)
        p.attached(null)
        d.attached(null)
        d.typing = true // (typing here: another's write held, not put over it)
        phone[0] = "From the phone"
        p.typed(phone[0])
        assertEquals("", desk[0])
        d.typing = false
        d.releaseHeld()
        assertEquals("From the phone", desk[0])
    }

    /** What a share puts in a box as its chat opens, its host's draft coming a moment later: opened with box in it,
     * kept clean or not as dirty, its host having had theirs written since. */
    private fun shared(box: String, theirs: String?, dirty: Boolean = false): Pair<String, String?> {
        val host = Host()
        val text = arrayOf(box)
        val b = box(host, text)
        b.dirty = dirty
        if (theirs != null) host.draft = JSONObject().put("text", theirs).put("rev", 3).put("epoch", 0).put("head", "desk")
        b.added(text[0])
        text[0] = listOf(text[0], "https://orchard.example").filter { it.isNotBlank() }.joinToString("\n")
        b.putText = text[0]
        runBlocking { b.typed(text[0]) } // (put there: not typed)
        b.attached(host.draft?.let(Msg.ChatDraft::from))
        return text[0] to host.draft?.getString("text")
    }

    @Test fun aShareIsKeptAsItsHostsDraftComes() {
        for (dirty in listOf(false, true)) { // (its host has what the box had: nothing lost, nothing twice)
            val (box, host) = shared("Look at", "Look at", dirty)
            assertEquals("Look at\nhttps://orchard.example", box)
            assertEquals(box, host)
        }
        val gone = shared("Look at", "Look at the new page") // (gone on with on the desktop meanwhile)
        assertEquals("Look at the new page\n\nhttps://orchard.example", gone.first)
        assertEquals(gone.first, gone.second)
        for ((kept, desk) in listOf("Look at" to "", "Look at the page" to "Look at", "" to "example")) { // (deleted, cut
            val (now, saved) = shared(kept, desk) // short, or written there: never the old words back, nor the desktop's gone)
            assertEquals(listOf(desk, "https://orchard.example").filter { it.isNotBlank() }.joinToString("\n\n"), now)
            assertEquals(now, saved)
        }
        val new = shared("", "From the desk") // (never written in here)
        assertEquals("From the desk\n\nhttps://orchard.example", new.first)
        assertEquals(new.first, new.second)
        assertEquals("https://orchard.example", shared("", null).first)
    }

    @Test fun moreInAnOpenBoxIsNotTakenOutByAnothersWrite() {
        val host = Host()
        val text = arrayOf("")
        val b = box(host, text)
        b.attached(null)
        b.added(text[0]) // (its page not on screen: a refused message back, or a share)
        text[0] = "Not sent"
        b.came(Msg.ChatDraft.from(JSONObject().put("text", "From the desk").put("rev", 5).put("epoch", 0).put("head", "desk")))
        assertEquals("Not sent", text[0])
        assertTrue(b.dirty)
    }
}
