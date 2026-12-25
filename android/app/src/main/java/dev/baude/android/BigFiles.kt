package dev.baude.android

import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/** A file picked that goes to its chat's host as one, of any kind and size (attach_file, BaudeInternal#771): a copy of
 * it on this phone (BigFiles), as what was picked may be let go of by the app it's from, till its host has it. */
class BigFile(val id: String, val at: File, val size: Long) {
    /** How much of it its host has. */
    var done by mutableLongStateOf(0L)

    /** The chat it's been given to ("host/session"), and where it is there. */
    var there by mutableStateOf<Pair<String, String>?>(null)

    /** Not to be sent after all. */
    @Volatile var stopped = false
}

object BigFiles {
    private const val PIECE = 256 * 1024
    /** The most pieces on their way at once. */
    private const val MOST = 8
    /** How long a piece's answer is waited for: the link's taken as gone then. */
    private const val ANSWER_S = 120L
    /** How often its host may say it's got to somewhere else than was sent. */
    private const val LOST = 20
    /** What's left free on the phone. */
    private const val FLOOR = 500_000_000L
    /** Its message's error, cancelled. */
    const val STOPPED = "stopped"

    private val io = java.util.concurrent.Executors.newCachedThreadPool { r -> Thread(r, "big-file").apply { isDaemon = true } }

    private fun dir(filesDir: File) = File(filesDir, "attached")

    /** (the app started, its drafts and replies read) Those none of them has let go of. */
    fun start(filesDir: File, used: List<Picked>) {
        val names = used.mapNotNull { it.big?.id }.toSet()
        for (f in dir(filesDir).listFiles().orEmpty()) if (f.name !in names) f.delete()
    }

    private class NoRoom : java.io.IOException()

    private fun noRoom(free: Long, name: String, size: Long) = Wording.Attachments.noRoom(host = android.os.Build.MODEL.orEmpty(),
        free = formatBytes(free), name = name, size = formatBytes(size), floor = formatBytes(FLOOR))

    /** What was picked, copied: it's never held whole. */
    fun keep(filesDir: File, name: String, size: Long, input: InputStream): BigFile {
        val into = dir(filesDir).apply { mkdirs() }
        if (size > 0 && into.usableSpace < size + FLOOR) throw java.io.IOException(noRoom(into.usableSpace, name, size))
        val id = java.util.UUID.randomUUID().toString()
        val at = File(into, id)
        var copied = 0L
        try {
            at.outputStream().use { out ->
                val part = ByteArray(PIECE)
                while (true) {
                    val n = input.read(part)
                    if (n < 0) break
                    // (its size may not have been told, or not be what it is: looked at as it comes)
                    if (copied % (64L * PIECE) < PIECE && into.usableSpace < FLOOR + n) throw NoRoom()
                    out.write(part, 0, n)
                    copied += n
                }
            }
        } catch (e: java.io.IOException) {
            at.delete()
            throw java.io.IOException(if (e is NoRoom) noRoom(into.usableSpace, name, maxOf(size, copied))
                else Wording.Attachments.unread(name = name, why = e.message.orEmpty()))
        }
        return BigFile(id, at, at.length())
    }

    fun json(b: BigFile): JSONObject = JSONObject().put("id", b.id).put("size", b.size).put("at", b.at.path)
        .putOpt("there", b.there?.let { org.json.JSONArray(listOf(it.first, it.second)) })

    /** One kept with a draft or a reply; null if it's gone, or cut short, and its chat's host hasn't it either (one put
     * back in the box from a message that waits there has no copy here any more). */
    fun read(o: JSONObject): BigFile? {
        val at = File(o.optString("at"))
        val there = o.optJSONArray("there")?.let { it.getString(0) to it.getString(1) }
        return BigFile(o.optString("id"), at, o.optLong("size")).also { it.there = there }
            .takeIf { there != null || at.isFile && at.length() == it.size }
    }

    /** Taken off a box, or its host has it: this phone's copy goes. */
    fun gone(files: List<Picked>) = files.mapNotNull { it.big }.let { all ->
        if (all.isNotEmpty()) io.execute { all.forEach { it.at.delete() } }
    }

    /** What a message says of the files its chat's host has been given, as the desktop's does (baude-wire's
     * attached_file): a link to where each is there. */
    fun said(files: List<Picked>): String = files.mapNotNull { f ->
        val path = f.big?.there?.second ?: return@mapNotNull null
        "Attached file: [${path.substringAfterLast('/').substringAfterLast('\\')}](<$path>) (${formatBytes(f.big.size)})"
    }.joinToString("\n")

    /** Those on their way, by their ids: one asked for again meanwhile (its queued message sent as the turn ended, say)
     * waits for the same transfer. */
    private val flying = java.util.concurrent.ConcurrentHashMap<String, CompletableFuture<JSONObject?>>()

    internal fun give(c: Connection, host: String, sid: String, name: String, b: BigFile): JSONObject? {
        val mine = CompletableFuture<JSONObject?>()
        flying.putIfAbsent("$host/$sid/${b.id}", mine)?.let { return it.get() }
        var why: JSONObject? = Msg.Error(error = Connection.WENT).json()
        try {
            why = try {
                if (host == "phone") b.there = "$host/$sid" to PhoneHost.attached(sid, name, b).path.also { b.done = b.size }
                else return send(c, sid, name, b) { b.there = "$host/$sid" to it }.also { why = it }
                null
            } catch (e: java.io.IOException) {
                Msg.Error(error = Wording.Attachments.unread(name = name, why = e.message.orEmpty())).json()
            }
            return why
        } finally {
            flying.remove("$host/$sid/${b.id}")
            mine.complete(why)
        }
    }

    /** A message's files given to its chat's host first, each from where that host has it to: then (on the main thread)
     * null once it has them all, or the error of the one it hasn't. */
    fun first(host: String, sid: String, files: List<Picked>, then: (JSONObject?) -> Unit) {
        val left = files.filter { it.big != null && it.big.there?.first != "$host/$sid" }
        if (left.isEmpty()) return then(null)
        left.forEach { it.big?.stopped = false }
        val c = Mesh.conn(host) ?: return then(Msg.Error(error = Connection.NOT_CONNECTED).json())
        io.execute {
            val why = left.firstNotNullOfOrNull { f -> give(c, host, sid, f.name, f.big!!) }
            Mesh.post { then(why) }
        }
    }

    /** How many pieces to have on their way at once, by how long one took to be answered and the least one has (ms):
     * client-core's (filesend.rs's pace). */
    private fun pace(many: Int, took: Long, least: Long): Int {
        val waited = took - least
        return when {
            took > 3_000 && waited > least -> maxOf(many / 2, 1)
            waited < 500 -> minOf(many + 1, MOST)
            waited > 1_000 -> maxOf(many - 1, minOf(many, 3))
            else -> many
        }
    }

    internal fun send(c: Connection, sid: String, name: String, b: BigFile, there: (String) -> Unit): JSONObject? {
        if (c.info != null && c.info?.takesFiles != true)
            return Msg.Error(error = Wording.Attachments.hostOld(host = Mesh.label(c.id), name = name)).json()
        fun ask(offset: Long? = null, data: String? = null, sha256: String? = null, drop: Boolean? = null) = CompletableFuture<JSONObject>().also { r ->
            c.request(Msg.AttachFile(session = sid, id = b.id, name = name, size = b.size, offset = offset, data = data, sha256 = sha256, drop = drop).json()) { r.complete(it) }
        }
        fun got(r: CompletableFuture<JSONObject>): JSONObject = try {
            r.get(ANSWER_S, TimeUnit.SECONDS)
        } catch (_: java.util.concurrent.TimeoutException) {
            Msg.Error(error = Connection.WENT).json()
        }
        fun have(r: JSONObject) = Msg.FileAttached.from(r).let { a ->
            a.path?.let(there)
            (a.have?.toLong() ?: 0L).coerceIn(0L, b.size).also { b.done = it } to (a.path != null)
        }
        fun refused(r: JSONObject) = r.optString("op") == Op.ERROR

        val asked = got(ask())
        if (refused(asked)) return asked
        var (at, whole) = have(asked)
        if (whole) return null
        RandomAccessFile(b.at, "r").use { file ->
            val sha = MessageDigest.getInstance("SHA-256")
            var hashed = 0L
            val part = ByteArray(PIECE)
            fun read(from: Long, most: Long): Int {
                val n = minOf(most, PIECE.toLong(), b.size - from).toInt()
                file.seek(from)
                file.readFully(part, 0, n)
                sha.update(part, 0, n)
                hashed += n
                return n
            }
            class Going(val answer: CompletableFuture<JSONObject>, val end: Long, val since: Long)
            val going = ArrayDeque<Going>()
            var many = 1
            var least = Long.MAX_VALUE
            var lost = 0
            var ended = false
            while (true) {
                while (going.size < many && !ended) {
                    if (b.stopped) {
                        ask(drop = true)
                        return Msg.Error(error = STOPPED).json()
                    }
                    while (hashed < at) read(hashed, at - hashed)
                    val offset = at
                    val n = read(at, PIECE.toLong())
                    at += n
                    ended = at == b.size
                    val sum = if (!ended) null else sha.digest().joinToString("") { "%02x".format(it) }.also { hashed = 0L }
                    val data = Base64.getEncoder().encodeToString(if (n == PIECE) part else part.copyOf(n))
                    going.add(Going(ask(offset, data, sum), at, SystemClock.elapsedRealtime()))
                }
                val g = going.removeFirst()
                var r = got(g.answer)
                if (refused(r)) return r
                var has = have(r)
                if (has.second) return null
                val took = SystemClock.elapsedRealtime() - g.since
                least = minOf(least, took)
                many = pace(many, took, least)
                if (has.first == g.end && !(ended && going.isEmpty())) continue
                // (somewhere else than it was sent: what's on its way is let come, then it goes on from there)
                while (going.isNotEmpty()) {
                    r = got(going.removeFirst().answer)
                    if (refused(r)) return r
                    has = have(r)
                    if (has.second) return null
                }
                if (++lost > LOST) return Msg.Error(error = Wording.Attachments.changed(name = name)).json()
                at = has.first
                ended = false
                if (hashed > at) {
                    sha.reset()
                    hashed = 0L
                }
            }
        }
        @Suppress("UNREACHABLE_CODE") return null
    }
}

/** A message's files on their way to its chat's host, under it: how much of each is there, and × to stop. */
@Composable
fun FilesGoing(files: List<Picked>) {
    val c = LocalBaude.current
    for (f in files) {
        val b = f.big ?: continue
        val done = b.done.coerceAtMost(b.size)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            Column(Modifier.widthIn(max = 320.dp).clip(RoundedCornerShape(Gap.controlRadius)).background(c.quiet)) {
                Row(Modifier.padding(start = 8.dp, end = 4.dp, top = 2.dp, bottom = 2.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Icon(Adwaita.XOfficeDocument, null, tint = c.quietFg, modifier = Modifier.size(16.dp.icon))
                    Text(Wording.Attachments.sending(name = f.name, done = formatBytes(done), size = formatBytes(b.size)), style = Type.caption,
                        color = c.quietFg, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    IconButton(Adwaita.WindowClose, Wording.Unanswered.cancelTip) { b.stopped = true }
                }
                LinearProgressIndicator({ if (b.size == 0L) 1f else done.toFloat() / b.size }, Modifier.fillMaxWidth(), color = c.accentBg,
                    trackColor = c.fg.copy(alpha = 0.1f))
            }
        }
    }
}
