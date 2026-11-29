package dev.baude.android

import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Two boxes for one Inbox ask (this phone's, and another head's), each a HostDraft, on a host that keeps the box's
 * draft as baudelib/drafts.py does: what one writes comes into the other, the same text every time and never a copy
 * after another, and a send empties it once, nothing from before it written back. */
@RunWith(RobolectricTestRunner::class)
class HostDraftTest {
    /** The host: one ask's draft, kept and told the other box (draft_changed) as drafts.save keeps it. */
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
}
