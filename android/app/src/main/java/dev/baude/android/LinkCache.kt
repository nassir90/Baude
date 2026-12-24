package dev.baude.android

import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** What the hosts last said, kept on this phone so the app shows it at once, its host reached or not: each host's
 * sessions as it last listed them, and the chats last open, the part of each one's transcript that was read (whole
 * lines, from a line's start: as read from its host, it's read on from where it ends). Android kills the app's process
 * and its connections while it's put away; this is what's on screen as it comes back, till its hosts are reached again. */
object LinkCache {
    private const val CHATS = 12          // (the chats kept: those last open)
    private const val KEEP_S = 15L        // (its sessions written this long after one changes)
    const val MOST = 4_000_000            // (a chat's transcript kept: its last this many bytes at most)
    private val io = java.util.concurrent.Executors.newSingleThreadExecutor()
    private val later = java.util.concurrent.Executors.newSingleThreadScheduledExecutor()
    private var latest: Map<String, List<Msg.Session>> = emptyMap()
    private var written: Map<String, List<Msg.Session>>? = null // (what sessions.json has, written since the app started)
    private var root: File? = null
    private var sessionsDue = false

    fun start(filesDir: File) {
        root = File(filesDir, "link-cache").apply { mkdirs() }
    }

    private fun name(key: String) = java.security.MessageDigest.getInstance("SHA-1").digest(key.toByteArray())
        .joinToString("") { "%02x".format(it) }

    private fun write(f: File, bytes: ByteArray) {
        replace(f) { it.write(bytes) }
    }

    /** The sessions it holds to keep (MemorySnap's). */
    fun held(): Long = synchronized(this) { latest.values.sumOf { it.size }.toLong() }

    /** The sessions each of hosts last listed (none kept: none). */
    fun sessions(hosts: Collection<String>): Map<String, List<Msg.Session>> {
        val f = File(root ?: return emptyMap(), "sessions.json")
        val b = try { f.readBytes() } catch (_: Exception) { return emptyMap() }
        val out = LinkedHashMap<String, List<Msg.Session>>()
        JsonBytes.fields(b, 0, b.size) { key, keyEnd, value, end -> // (one session made at a time, not the file whole)
            val h = JsonBytes.plain(b, key - 1, keyEnd + 1)
            if (h != null && h in hosts) out[h] = ArrayList<Msg.Session>().also { l ->
                JsonBytes.items(b, value, end) { from, to ->
                    try { l.add(Msg.Session.from(JSONObject(String(b, from, to - from, Charsets.UTF_8)))) } catch (_: Exception) {}
                }
            }
        }
        return out
    }

    /** The sessions the hosts list now, kept: every quarter of a minute at most as they change (they're listed again as
     * any does), and as the app's left (keepNow), since Android may end it from then on. */
    fun keepSessions(now: Map<String, List<Msg.Session>>) {
        root ?: return
        synchronized(this) {
            latest = now
            if (sessionsDue) return
            sessionsDue = true
        }
        later.schedule(::writeSessions, KEEP_S, java.util.concurrent.TimeUnit.SECONDS)
    }

    /** What's waiting to be kept, kept now. */
    fun keepNow() {
        if (synchronized(this) { sessionsDue }) later.execute(::writeSessions)
    }

    private fun writeSessions() {
        val kept = synchronized(this) { sessionsDue = false; latest }
        val was = written
        if (was != null && was.keys == kept.keys && kept.all { (h, l) -> was[h] === l }) return // (as it's written)
        try {
            replace(File(root, "sessions.json")) { out -> // (one session's text at a time)
                val w = out.bufferedWriter()
                w.write("{")
                kept.entries.forEachIndexed { i, (h, l) ->
                    w.write((if (i > 0) "," else "") + JSONObject.quote(h) + ":[")
                    l.forEachIndexed { k, s -> if (k > 0) w.write(","); w.write(s.json().toString()) }
                    w.write("]")
                }
                w.write("}")
                w.flush()
            }
            written = kept
        } catch (_: Exception) {
        }
    }

    private fun file(key: String): File? = root?.let { File(File(it, "chats"), name(key)) }

    /** Whether a chat's transcript is kept. */
    fun has(hostId: String, sid: String) = file("$hostId/$sid")?.exists() == true

    /** A kept chat's file: a line of its own ({key, start}: where in the transcript what follows it starts), then the
     * transcript's bytes from there. */
    private class Kept(val start: Long, val body: Long)

    /** What a kept file's first line says; null if it's not key's. */
    private fun head(r: java.io.RandomAccessFile, key: String): Kept? = try {
        val line = java.io.ByteArrayOutputStream()
        val some = ByteArray(512)
        r.seek(0)
        while (true) {
            val n = r.read(some)
            if (n <= 0) break
            val end = (0 until n).firstOrNull { some[it] == JsonBytes.NL }
            line.write(some, 0, end ?: n)
            if (end != null) break
        }
        val o = JSONObject(line.toString("UTF-8"))
        if (o.optString("key") == key) Kept(o.getLong("start"), line.size() + 1L) else null
    } catch (_: Exception) {
        null
    }

    private fun headLine(key: String, start: Long) = (JSONObject().put("key", key).put("start", start).toString() + "\n").toByteArray()

    /** A chat's transcript as it was kept, its last most bytes of it at most, whole lines: where that starts in the
     * transcript, and its bytes from there (null: none), told off the main thread. */
    fun chat(hostId: String, sid: String, most: Long, then: (Pair<Long, ByteArray>?) -> Unit) {
        val key = "$hostId/$sid"
        val f = file(key) ?: return then(null)
        io.execute {
            then(try {
                java.io.RandomAccessFile(f, "r").use { r ->
                    head(r, key)?.let { h ->
                        val from = maxOf(h.body, r.length() - most - 1) // (and the byte before it: is a line's start there?)
                        val got = ByteArray((r.length() - from).toInt())
                        r.seek(from)
                        r.readFully(got)
                        val cut = if (from == h.body) 0 else got.indexOf(JsonBytes.NL) + 1
                        val end = got.lastIndexOf(JsonBytes.NL) + 1 // (cut short as it was written: read again from there)
                        f.setLastModified(System.currentTimeMillis()) // (opened: kept as one of the last)
                        if (end <= cut || got.contains(0)) null // (a transcript has no zeros: blocks a crash never wrote)
                        else h.start + (from + cut - h.body) to got.copyOfRange(cut, end)
                    }
                }
            } catch (_: Exception) {
                null
            })
        }
    }

    /** More of a chat's transcript read, kept as it comes (nothing of it's held for that): bytes from skip on, which
     * start at in it, put after what's kept if they follow it, else in its place (fresh: read from nothing, whatever's
     * kept). Past MOST by a quarter it's cut to its last MOST; past CHATS, the chats opened longest ago go. */
    fun keep(hostId: String, sid: String, at: Long, bytes: ByteArray, skip: Int, fresh: Boolean) {
        val key = "$hostId/$sid"
        val f = file(key) ?: return
        if (skip >= bytes.size && !fresh) return
        io.execute {
            try {
                val added = !fresh && f.exists() && java.io.RandomAccessFile(f, "rw").use { r ->
                    val h = head(r, key)
                    val had = r.length() - (h?.body ?: 0)
                    if (h == null || at !in h.start..h.start + had) return@use false
                    r.setLength(h.body + (at - h.start)) // (a line cut short as it was written last)
                    r.seek(r.length())
                    r.write(bytes, skip, bytes.size - skip)
                    true
                }
                if (!added) {
                    f.parentFile?.mkdirs()
                    replace(f) { out ->
                        out.write(headLine(key, at))
                        if (skip < bytes.size) out.write(bytes, skip, bytes.size - skip)
                    }
                    f.parentFile?.listFiles().orEmpty().filter { !it.name.endsWith(".new") }.sortedByDescending { it.lastModified() }
                        .drop(CHATS).forEach { it.delete() }
                }
                if (f.length() > MOST + MOST / 4) trim(f, key)
            } catch (_: Exception) {
            }
        }
    }

    /** The part of a chat's transcript that ends at until, most bytes of it at most (more, if its last line's longer),
     * if it's kept: where it starts, a line's start, and its whole lines (null: not kept), told off the main thread. */
    fun before(hostId: String, sid: String, until: Long, most: Long, then: (Pair<Long, ByteArray>?) -> Unit) {
        val key = "$hostId/$sid"
        val f = file(key) ?: return then(null)
        io.execute {
            then(try {
                java.io.RandomAccessFile(f, "r").use { r ->
                    val h = head(r, key) ?: return@use null
                    if (until <= h.start || until > h.start + r.length() - h.body) return@use null
                    var size = most
                    while (true) {
                        val from = maxOf(h.start, until - size)
                        val got = ByteArray((until - from).toInt())
                        r.seek(h.body + from - h.start)
                        r.readFully(got)
                        if (got.last() != JsonBytes.NL || got.contains(0)) return@use null
                        val cut = if (from == h.start) 0 else got.indexOf(JsonBytes.NL) + 1
                        if (cut < got.size) return@use from + cut to if (cut == 0) got else got.copyOfRange(cut, got.size)
                        size *= 4
                    }
                    @Suppress("UNREACHABLE_CODE") null
                }
            } catch (_: Exception) {
                null
            })
        }
    }

    /** What's before what's kept of a chat's transcript (bytes from skip on, whole lines, which start at at in it), kept
     * before it, if it ends where that starts and there's room (MOST). */
    fun keepBefore(hostId: String, sid: String, at: Long, bytes: ByteArray, skip: Int) {
        val key = "$hostId/$sid"
        val f = file(key) ?: return
        val size = bytes.size - skip
        if (size <= 0 || size > MOST) return
        io.execute {
            try {
                java.io.RandomAccessFile(f, "r").use { r ->
                    val h = head(r, key) ?: return@use
                    if (at + size != h.start || r.length() - h.body + size > MOST) return@use
                    replace(f) { out ->
                        out.write(headLine(key, at))
                        out.write(bytes, skip, size)
                        r.seek(h.body)
                        java.io.FileInputStream(r.fd).copyTo(out, 1 shl 16)
                    }
                }
            } catch (_: Exception) {
            }
        }
    }

    /** A kept chat's file cut to its last MOST bytes, from a line's start. */
    private fun trim(f: File, key: String) = java.io.RandomAccessFile(f, "r").use { r ->
        val h = head(r, key) ?: return@use
        val some = ByteArray(1 shl 16)
        var from = r.length() - MOST - 1
        r.seek(from)
        while (true) { // (on to the next line's start)
            val n = r.read(some)
            if (n <= 0) return@use
            val nl = (0 until n).firstOrNull { some[it] == JsonBytes.NL }
            from += nl?.plus(1) ?: n
            if (nl != null) break
        }
        replace(f) { out ->
            out.write(headLine(key, h.start + (from - h.body)))
            r.seek(from)
            while (true) out.write(some, 0, r.read(some).takeIf { it > 0 } ?: break)
        }
    }

    private inline fun replace(f: File, write: (java.io.OutputStream) -> Unit) {
        val tmp = File(f.path + ".new")
        tmp.outputStream().use(write)
        tmp.renameTo(f)
    }

    /** A host removed: what's kept of it let go of, its sessions and its chats' transcripts. */
    fun forget(hostId: String) {
        val dir = File(root ?: return, "chats")
        synchronized(this) { latest = latest - hostId }
        later.execute { written = null }
        io.execute {
            try {
                val f = File(root, "sessions.json")
                val o = JSONObject(f.readText())
                if (o.has(hostId)) {
                    o.remove(hostId)
                    write(f, o.toString().toByteArray())
                }
            } catch (_: Exception) {
            }
            for (f in dir.listFiles().orEmpty()) try {
                val key = f.bufferedReader().use { JSONObject(it.readLine() ?: "").optString("key") }
                if (key.startsWith("$hostId/")) f.delete()
            } catch (_: Exception) {
            }
        }
    }
}
