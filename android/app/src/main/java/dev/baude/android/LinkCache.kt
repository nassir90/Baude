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
    const val MOST = 4_000_000            // (a chat's transcript kept: its last this many bytes at most)
    private val io = java.util.concurrent.Executors.newSingleThreadExecutor()
    private val later = java.util.concurrent.Executors.newSingleThreadScheduledExecutor()
    private var latest: Map<String, List<Msg.Session>> = emptyMap()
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
        val o = try { JSONObject(f.readText()) } catch (_: Exception) { return emptyMap() }
        return hosts.filter { o.has(it) }.associateWith { h ->
            o.optJSONArray(h).list().mapNotNull { try { Msg.Session.from(it) } catch (_: Exception) { null } }
        }
    }

    /** The sessions the hosts list now, kept (once every couple of seconds at most: they're listed again as any
     * changes). */
    fun keepSessions(now: Map<String, List<Msg.Session>>) {
        root ?: return
        synchronized(this) {
            latest = now
            if (sessionsDue) return
            sessionsDue = true
        }
        later.schedule({
            val kept = synchronized(this) { sessionsDue = false; latest }
            try {
                val o = JSONObject()
                for ((h, l) in kept) o.put(h, JSONArray(l.map { it.json() }))
                write(File(root, "sessions.json"), o.toString().toByteArray())
            } catch (_: Exception) {
            }
        }, 2, java.util.concurrent.TimeUnit.SECONDS)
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
