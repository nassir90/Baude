package dev.baude.android

import org.json.JSONObject

/** A box's draft, as its host keeps it (draft_save): a chat's box (field "session": its Chat's), or an Inbox ask's box
 * (field "ask": Inbox.box), the same on every head that shows it, on any machine.
 * What's written here that its host hasn't taken yet is dirty: typed, pasted or put in by hand, till its host
 * answers a save of that very text. Saved SAVE_MS after typing stops (typed), at once as the box is emptied (sent,
 * queued) and as the box is left (flush); another head's save comes as draft_changed (came). The last write wins: one
 * that comes while this box is dirty or has a save on its way is held, and put in once it's neither, if its host had
 * it after this box's. Typing its host never took is never replaced by another's write: a save it refused as too long
 * (DRAFT_CHARS_MAX) stays this box's, not saved again, another's write held as before; one it couldn't be given is
 * saved again RETRY_MS later, twice as long each time, RETRIES times, another's write held meanwhile, and as the box's
 * attached again. Each send that empties the box is one of its own (sentNow): its save empties its host's draft and
 * starts the draft's next epoch. Nothing written before a send comes back: its host refuses a save of an earlier epoch
 * (stale_draft), and every box drops a write of one; typing here from before another head's send keeps only what was
 * typed here, what its host had then (and has sent) taken out of it (rebase). Only a dirty copy kept here is ever
 * saved over its host's as the box is shown. Changed on the main thread. */
class HostDraft(val field: String, val id: () -> String) {
    val head = java.util.UUID.randomUUID().toString() // (its box, as its saves name it: draft_save's head)
    var open = false     // (its host's draft taken as it's shown: saved from then on)
    var rev = 0L         // (the last revision of it its host's said)
    var text: String? = null // (the markdown its host has, as far as is known here)
    var flight = 0       // (saves on their way)
    var typing = false   // (typed, its save not sent yet)
    var held: Msg.ChatDraft? = null // (another head's, come while this one's own was waiting: came)
    var dirty = false    // (written here, not taken by its host yet)
    var failed = false   // (its last save not given to its host, nothing typed since: saved again)
    var retrying = false // (a save to be made again is waiting: retry)
    var tries = 0        // (saves made again since one was last taken)
    var putText = ""     // (the box's text as it was last put there, not written: markdown)
    var epoch = 0L       // (the last epoch of it its host's said, or this box's own send's, to come: sentNow)
    var base = ""        // (what its host had in it as this box's typing began)
    var typedIn = 0L     // (the epoch what's in the box was written in)
    var before: String? = null // (what the box had before more was put after it, its host's draft not in it yet: added)
    var sent: Pair<String, Long>? = null // (this box's send, its save not taken yet: its id, and the epoch before it)

    // ---- its box, as whoever shows it has it
    var markdown: () -> String = { "" }            // (what's in the box, as markdown)
    var put: (String) -> Unit = {}                 // (its host's text in the box, in place of what's there)
    var keeps: () -> Boolean = { false }           // (its host keeps it now: there, and this head may write it)
    var request: (JSONObject, (JSONObject) -> Unit) -> Boolean = { _, _ -> false } // (sent its host, answered on the main
    // thread; false: not sent, as its host isn't there)
    var shown: () -> Boolean = { true }            // (its box is on screen, this its draft)
    var paused: () -> Boolean = { false }          // (what's in it isn't its own typing: a chat's revert, asked)
    var left: (String) -> Unit = {}                // (a save of this markdown taken after its box was left)
    var later: (Long, () -> Unit) -> Unit = { ms, f -> Mesh.later(ms, f) }

    /** (the box shown, its host's draft d, or none) Its host's draft in the box, unless what's here is dirty (saved
     * to it instead), or its host has none (what's here saved to it); shown again (its host back), what's dirty
     * saved, else what its host has had since. */
    fun attached(d: Msg.ChatDraft?) {
        val box = markdown()
        val was = before
        before = null
        if (open) {
            if (dirty) save(box) else came(d)
            return
        }
        open = true
        if (d == null) {
            if (box.isNotBlank()) {
                dirty = true
                save(box)
            }
            return
        }
        val theirs = d.text.orEmpty()
        if (dirty && box != theirs && typedIn < (d.epoch?.toLong() ?: 0L)) return rebase(d)
        // (more put after was: after what its host has, if that was changed there since; unless was is typing its host may
        // have taken part of, which is this box's to save)
        if (dirty && was != null && theirs != base && (was == base || theirs.trim() !in was)) return rebase(d)
        rev = d.rev?.toLong() ?: 0L
        text = d.text.orEmpty()
        epoch = d.epoch?.toLong() ?: 0L
        base = d.text.orEmpty()
        typedIn = epoch
        if (dirty && box != text) return save(box)
        dirty = false
        if (box != text) put(text.orEmpty())
    }

    /** (something put after what the box had, before, not by typing: shared from another app, or another chat's box) Yours
     * till its host has it, as typing is: its host's draft, coming as the box is shown, doesn't take its place, but goes
     * before it. */
    fun added(before: String) {
        if (!open) {
            if (!dirty) base = before // (as its host had it)
            if (this.before == null) this.before = before
        }
        dirty = true
    }

    /** (its box's text, as markdown, changed: as it's typed) Dirty, and saved SAVE_MS after typing stops, at once as
     * it's emptied; written back to what its host has, clean. */
    suspend fun typed(md: String) {
        if (paused()) return
        if (md == text) { // (written back to what its host has)
            typing = false
            if (flight == 0) {
                dirty = false
                releaseHeld()
            }
            return
        }
        if (md == putText) return // (as it was put there, not written)
        typedIn = epoch // (written in the epoch its host's last said, or after this box's own send)
        if (md.isNotBlank()) sent = null
        dirty = true
        failed = false
        tries = 0
        if (!keeps()) {
            typing = false
            return
        }
        typing = true
        if (md.isNotBlank()) kotlinx.coroutines.delay(SAVE_MS)
        typing = false
        save(md)
    }

    /** What's in the box (md) saved to its host: clean once its host's taken that very text and nothing's been typed
     * since. */
    fun save(md: String) {
        if (!keeps()) return
        val sending = sent?.takeIf { md.isBlank() }
        val msg = JSONObject().put("op", Op.DRAFT_SAVE).put(field, id()).put("text", md).put("head", head)
            .put("epoch", sending?.second ?: typedIn)
        if (sending != null) msg.put("sent", sending.first)
        val was = text
        text = md
        failed = false
        flight++
        if (!request(msg) { r -> answered(r, md, sending) }) {
            flight--
            text = was
        }
    }

    private fun answered(r: JSONObject, md: String, sending: Pair<String, Long>?) {
        flight--
        val took = r.optString("op") == Op.DRAFT_SAVED
        val stale = r.optString("code") == WireCheck.STALE
        val back = if (took) Msg.DraftSaved.from(r).draft else null
        val again = sending != null && back != null && back.head != head // (that send's own, made again: its host's
        if (back != null && !again) { // draft now, which another head may have written, comes in below)
            rev = maxOf(rev, back.rev?.toLong() ?: 0L)
            if ((back.epoch?.toLong() ?: 0L) >= epoch) {
                epoch = back.epoch?.toLong() ?: 0L
                base = back.text.orEmpty()
            }
        }
        if ((took || stale) && sending != null && sent == sending) sent = null
        if (stale && shown()) { // (written before a send since: its host's draft in, and only what was typed here)
            val d = Msg.Error.from(r).draft
            if (d != null && (d.epoch?.toLong() ?: 0L) >= epoch && (d.rev?.toLong() ?: 0L) >= rev) rebase(d)
            return
        }
        if (!shown()) { // (left: what was kept of it clean, if this was what it had)
            if (took) left(md)
            return
        }
        if (again) {
            if (flight == 0 && !typing && markdown() == md) dirty = false
            came(back)
            return
        }
        if (!took) { // (not kept there: still dirty, this box's, and held against others'. Too long: stays so, as its
            text = null // host will never take it. Else saved again soon, and as it's shown or attached)
            if (flight == 0 && !typing && markdown() == md && r.optString("code") != WireCheck.INVALID && !stale) {
                failed = true
                retry(md)
            }
            return
        }
        tries = 0
        if (flight == 0 && !typing && markdown() == md) {
            dirty = false
            releaseHeld()
        }
    }

    /** (a save of md its host didn't take) Saved again in a while, unless it's been tried RETRIES times, or the box
     * has changed, another's write come or the box's been left meanwhile. */
    private fun retry(md: String) {
        if (tries >= RETRIES || retrying) return
        val wait = RETRY_MS shl tries++
        retrying = true
        later(wait) {
            retrying = false
            if (shown() && failed && flight == 0 && !typing && markdown() == md) save(md)
        }
    }

    /** Another head's write held while this box was dirty or saving, put in now it's neither. */
    fun releaseHeld() {
        val h = held ?: return
        if (flight > 0 || typing || dirty) return
        held = null
        came(h)
    }

    /** (d: its host's draft, of an epoch after this box's typing: a send emptied it since) The box: d's text, and what
     * was typed here (afterSend); saved a moment later if that's more than d's. */
    fun rebase(d: Msg.ChatDraft) {
        val now = d.text.orEmpty()
        val keep = afterSend(base, markdown(), now)
        val e = d.epoch?.toLong() ?: 0L
        rev = maxOf(rev, d.rev?.toLong() ?: 0L)
        epoch = e
        base = now
        typedIn = e
        text = now
        held = null
        failed = false
        tries = 0
        typing = false
        if (markdown() != keep) put(keep)
        dirty = keep != now
        if (dirty) later(SAVE_MS) { if (shown() && dirty && markdown() == keep) save(keep) }
    }

    /** (Send, or a command run, emptying the box) A send of its own: its host's draft emptied for it at once, and the
     * next epoch begun here, so nothing written before it is saved back. */
    fun sentNow() {
        if (!keeps() || paused()) return
        sent = java.util.UUID.randomUUID().toString() to epoch
        epoch++
        base = ""
        typedIn = epoch
        dirty = true
        typing = false
        save("")
    }

    /** (the box being left) Dirty typing saved to its host now. */
    fun flush() {
        typing = false
        if (!paused() && dirty && keeps()) save(markdown())
    }

    /** Another head's write of the draft (draft_changed), or its host's as it's attached again: in the box, unless
     * this box is dirty or saving (held: put in after, if its host had it after this box's). */
    fun came(d: Msg.ChatDraft?) {
        val r = d?.rev?.toLong() ?: return
        val e = d.epoch?.toLong() ?: 0L
        if (!open || e < epoch) return // (from before a send: what was sent, never back)
        if (r <= rev) return // (one seen already, or older than one that has been)
        if (d.head == head) { // (this box's own save, back)
            rev = r
            epoch = e
            return
        }
        if (e > typedIn && (dirty || typing) && !paused()) return rebase(d)
        if (flight > 0 || typing || dirty || paused()) {
            if ((held?.rev?.toLong() ?: -1L) < r) held = d
            return
        }
        rev = r
        text = d.text.orEmpty()
        epoch = e
        base = d.text.orEmpty()
        typedIn = e
        if (markdown() != text) put(text.orEmpty())
    }

    companion object {
        const val SAVE_MS = 400L
        const val RETRY_MS = 1000L
        const val RETRIES = 3

        /** Where offset at in old is in new, the change between them the part neither's start nor end shares. */
        fun movedOffset(old: String, new: String, at: Int): Int {
            val most = minOf(old.length, new.length)
            var start = 0
            while (start < most && old[start] == new[start]) start++
            var end = 0
            while (end < most - start && old[old.length - 1 - end] == new[new.length - 1 - end]) end++
            return when {
                at <= start -> at
                at >= old.length - end -> (at + new.length - old.length).coerceIn(0, new.length)
                else -> new.length - end
            }
        }

        /** (the box written in from base, its host's draft then, as typed; its draft emptied by a send since, now what
         * it has) What the box keeps: now, and what was typed here into base (the part base's start and end don't
         * share), not base's own text, sent. */
        fun afterSend(base: String, typed: String, now: String): String {
            val most = minOf(base.length, typed.length)
            var start = 0
            while (start < most && base[start] == typed[start]) start++
            var end = 0
            while (end < most - start && base[base.length - 1 - end] == typed[typed.length - 1 - end]) end++
            val mine = if (base.isEmpty()) typed else typed.substring(start, typed.length - end).trim()
            return listOf(now, mine).filter { it.isNotBlank() }.joinToString("\n\n")
        }
    }
}
