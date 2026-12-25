package dev.baude.android

import org.json.JSONObject
import java.io.IOException
import java.io.InputStream
import java.util.Base64

/** What a line carried as base64 in a field, decoded as it was read: a transcript's bytes (data), a browser frame's
 * (jpeg), never made text on the way. As text (what reads it as any other field) it's that base64 again. */
class Carried(val bytes: ByteArray) {
    override fun toString(): String = Base64.getEncoder().encodeToString(bytes)
}

/** The bytes a reply carries as its data (or another field), taken out of it (what's left of it is small). */
fun carried(r: JSONObject, field: String = "data"): ByteArray = when (val data = r.remove(field)) {
    is Carried -> data.bytes
    is String -> bytesOf(data)
    else -> ByteArray(0)
}

/** A stream's lines, read as bytes in one buffer (bytes, from from to to: the line next came to, till the next): what's
 * made of a line is made of it there. A line longer than the buffer makes it bigger for as long as it's being read.
 * One longer than most isn't a host's: an error. */
class Lines(private val input: InputStream, private val most: Int = Int.MAX_VALUE - 8) {
    var bytes = ByteArray(KEPT)
        private set
    var from = 0
        private set
    var to = 0
        private set
    private var next = 0 // (where what's not taken as a line's yet starts)
    private var have = 0

    /** On to the next line: false once the stream's ended. */
    fun next(): Boolean {
        // (a long line's buffer, let go of before what's next is waited for; kept while lines as long keep coming, as a
        // watched browser's frames do)
        if (bytes.size > KEPT && have - next <= KEPT && to - from < bytes.size / 4) {
            bytes = ByteArray(KEPT).also { bytes.copyInto(it, 0, next, have) }
            have -= next
            next = 0
        }
        var look = next
        while (true) {
            while (look < have && bytes[look] != JsonBytes.NL) look++
            if (look < have) return line(look, look + 1)
            if (have == bytes.size || next == have) {
                if (next > 0) { // (room made: what's before it is done with)
                    bytes.copyInto(bytes, 0, next, have)
                    look -= next
                    have -= next
                    next = 0
                }
                if (have == bytes.size) {
                    if (have >= most) throw IOException("a line longer than ${most shr 20} MB")
                    bytes = bytes.copyOf(minOf(have * 2L, most.toLong()).toInt())
                }
            }
            val n = input.read(bytes, have, bytes.size - have)
            if (n < 0) return if (next == have) false else line(have, have) // (its last, with no end)
            have += n
        }
    }

    private fun line(end: Int, after: Int): Boolean {
        from = next
        to = if (end > next && bytes[end - 1] == '\r'.code.toByte()) end - 1 else end
        next = after
        return true
    }

    /** The line as JSON, null if it isn't an object (a shell's greeting, say); a transcript's data and a frame's jpeg
     * Carried. */
    fun json(): JSONObject? = try {
        carrying() ?: JSONObject(String(bytes, from, to - from, Charsets.UTF_8))
    } catch (_: Exception) {
        null
    }

    /** What op a line is, "" if it doesn't say plainly. */
    fun op(): String {
        var op: String? = null
        JsonBytes.fields(bytes, from, to) { key, keyEnd, value, end ->
            if (JsonBytes.same(bytes, key, keyEnd, OP)) op = JsonBytes.plain(bytes, value, end)
        }
        return op.orEmpty()
    }

    private fun carrying(): JSONObject? {
        if (to - from < LONG) return null
        val field = when (op()) {
            Op.TRANSCRIPT -> DATA
            Op.EMISSION_FRAME -> JPEG
            else -> return null
        }
        var at = -1
        var past = -1
        JsonBytes.fields(bytes, from, to) { key, keyEnd, value, end ->
            if (JsonBytes.same(bytes, key, keyEnd, field)) { at = value + 1; past = end - 1 }
        }
        if (at < 0 || bytes[at - 1] != '"'.code.toByte()) return null
        val n = past - at
        val room = java.nio.ByteBuffer.wrap(bytes, at, n)
        val data = try { Base64.getDecoder().decode(room) } catch (_: IllegalArgumentException) { return null }
        val whole = if (data.remaining() == data.array().size) data.array() else ByteArray(data.remaining()).also { data.get(it) }
        return JSONObject(String(bytes, from, at - from, Charsets.UTF_8) + String(bytes, past, to - past, Charsets.UTF_8))
            .put(String(field), Carried(whole))
    }

    companion object {
        private const val KEPT = 1 shl 16
        private const val LONG = 1 shl 14
        private val OP = "op".toByteArray()
        private val DATA = "data".toByteArray()
        private val JPEG = "jpeg".toByteArray()
    }
}

/** A host's listing (op sessions) as a head has it: what of it is the same as it was last time is what was made of it
 * then. A host that takes a subscribe's changes says only those that are new or not as they were, and the ids of those
 * gone; one from before that says all its sessions again as any of them changes, a megabyte for a thousand of them, and
 * all but one or two are as they were. One that takes parts says them all, as it's subscribed to, in parts (more): what
 * has come so far listed at each, and what's changed meanwhile kept over an older part's. One a connection, on its thread. */
class Listing {
    private var kept: androidx.collection.LongObjectMap<Msg.Session> = androidx.collection.MutableLongObjectMap()
    private var last: List<Msg.Session>? = null
    private var server: Pair<Long, Msg.Info>? = null
    private var newer: HashSet<String>? = null // (its parts coming: those changed or gone since they were asked for)

    /** The listing on this line; null if it isn't plainly one (read as any other line, then). */
    fun read(l: Lines): Listed? {
        val b = l.bytes
        var sessions: List<Msg.Session>? = null
        var info: Msg.Info? = null
        var changed: List<Msg.Session>? = null
        var gone: Set<String>? = null
        var more: Boolean? = null
        var odd = false
        val whole = JsonBytes.fields(b, l.from, l.to) { key, keyEnd, value, end ->
            when {
                JsonBytes.same(b, key, keyEnd, SESSIONS) -> sessions = rows(b, value, end).also { if (it == null) odd = true }
                JsonBytes.same(b, key, keyEnd, CHANGED) -> changed = made(b, value, end) { at, to -> session(b, at, to) }.also { if (it == null) odd = true }
                JsonBytes.same(b, key, keyEnd, GONE) -> gone = HashSet<String>().also { ids ->
                    if (!JsonBytes.items(b, value, end) { at, to -> JsonBytes.plain(b, at, to)?.let(ids::add) ?: run { odd = true } }) odd = true
                }
                JsonBytes.same(b, key, keyEnd, MORE) -> more = b[value] == 't'.code.toByte()
                JsonBytes.same(b, key, keyEnd, SERVER) -> {
                    val mark = mark(b, value, end)
                    val was = server
                    if (was != null && was.first == mark) info = was.second
                    else json(b, value, end)?.let { info = Msg.Info.from(it).also { i -> server = mark to i } } ?: run { odd = true }
                }
                JsonBytes.same(b, key, keyEnd, REQ) -> if (b[value] != 'n'.code.toByte()) odd = true // (a request's answer)
            }
        }
        if (!whole || odd) return null
        if (sessions != null) newer = null
        val part = more != null
        if (part && newer == null) { // (the first)
            newer = HashSet()
            last = null
        }
        val since = newer
        if (since != null) {
            if (part) changed = changed.orEmpty().filter { it.id !in since }
            else {
                changed?.mapNotNullTo(since) { it.id }
                gone?.let(since::addAll)
            }
        }
        if (changed != null || gone != null) sessions = since(changed.orEmpty(), gone.orEmpty())
        if (more == false) newer = null
        return Listed(Msg.Sessions(sessions = sessions, server = info),
            newer?.let { Coming(changed.orEmpty().mapNotNullTo(HashSet()) { s -> s.id }, HashSet(it)) })
    }

    /** The sessions as last said, but for these changed (some new) and these gone: newest first, as the host has them. */
    private fun since(changed: List<Msg.Session>, gone: Set<String>): List<Msg.Session> {
        val now = changed.associateByTo(LinkedHashMap()) { it.id }
        val list = last.orEmpty().filter { it.id !in gone }.map { now.remove(it.id) ?: it } + now.values
        kept = androidx.collection.emptyLongObjectMap() // (they're not all said again)
        return newestFirst(list).also { last = it }
    }

    private fun rows(b: ByteArray, from: Int, to: Int): List<Msg.Session>? {
        val now = androidx.collection.MutableLongObjectMap<Msg.Session>(kept.size + 1)
        val list = made(b, from, to) { at, end ->
            val mark = mark(b, at, end)
            (kept[mark] ?: session(b, at, end))?.also { now[mark] = it }
        } ?: return null
        kept = now
        val was = last
        if (was != null && was.size == list.size && list.indices.all { was[it] === list[it] }) return was // (nothing to draw)
        return list.also { last = it }
    }

    /** Each of an array's as one makes it; null if it isn't an array, or one can't be made. */
    private fun made(b: ByteArray, from: Int, to: Int, one: (Int, Int) -> Msg.Session?): List<Msg.Session>? {
        val list = ArrayList<Msg.Session>()
        var bad = false
        val whole = JsonBytes.items(b, from, to) { at, end -> one(at, end)?.let(list::add) ?: run { bad = true } }
        return if (whole && !bad) list else null
    }

    private fun session(b: ByteArray, from: Int, to: Int) = json(b, from, to)?.let { Msg.Session.from(it) }

    private fun json(b: ByteArray, from: Int, to: Int): JSONObject? =
        try { JSONObject(String(b, from, to - from, Charsets.UTF_8)) } catch (_: Exception) { null }

    /** What tells some bytes from others (64 bits of them: FNV-1a, their length mixed in). */
    private fun mark(b: ByteArray, from: Int, to: Int): Long {
        var h = -3750763034362895579L
        for (i in from until to) h = (h xor (b[i].toLong() and 0xff)) * 1099511628211L
        h = (h xor (to - from).toLong()) * 1099511628211L
        return h xor (h ushr 32)
    }

    companion object {
        private val SESSIONS = "sessions".toByteArray()
        private val CHANGED = "changed".toByteArray()
        private val GONE = "gone".toByteArray()
        private val MORE = "more".toByteArray()
        private val SERVER = "server".toByteArray()
        private val REQ = "req".toByteArray()

        /** Sessions as a host lists them: by when something was last said in each. */
        fun newestFirst(list: List<Msg.Session>): List<Msg.Session> = list.sortedByDescending { it.said?.toDouble() ?: 0.0 }
    }
}

/** A listing whose parts are still coming: the sessions this message said (told), and those changed or gone since it
 * was asked for (newer). */
class Coming(private val told: Set<String>, private val newer: Set<String>) {
    fun says(sid: String?): Boolean = sid in told

    /** Those that have come, and of those there were before, the ones that haven't yet. */
    fun with(come: List<Msg.Session>, before: List<Msg.Session>): List<Msg.Session> {
        val have = come.mapTo(HashSet()) { it.id }
        return Listing.newestFirst(come + before.filter { it.id !in have && it.id !in newer })
    }
}

/** A listing as it's heard: a message whose sessions and server are made already (said); coming: there's more of it to
 * come, and said's sessions are those that have. */
class Listed(val said: Msg.Sessions, val coming: Coming? = null) : JSONObject() {
    init { put("op", Op.SESSIONS) }

    companion object {
        /** What a listing says, made already or not. */
        fun of(msg: JSONObject): Msg.Sessions = (msg as? Listed)?.said ?: Msg.Sessions.from(msg)
    }
}
