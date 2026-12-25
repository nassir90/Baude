package dev.baude.android

import android.media.MediaDataSource
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.util.Base64
import java.util.BitSet
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

/** What kind of file Baude shows itself, by its name's ending (schema/media.json, the desktop's too: MediaKindTest). */
enum class MediaKind(val endings: Set<String>) {
    IMAGE(setOf("png", "jpg", "jpeg", "gif", "webp", "bmp")),
    VIDEO(setOf("mp4", "m4v", "mov", "webm", "mkv")),
    AUDIO(setOf("mp3", "wav", "m4a", "aac", "ogg", "oga", "opus", "flac")),
    PDF(setOf("pdf"));

    companion object {
        private val of = entries.flatMap { k -> k.endings.map { it to k } }.toMap()

        fun of(path: String): MediaKind? = of[path.substringAfterLast('/').substringAfterLast('.', "").lowercase()]
    }
}

/** A file on a chat's host as it's read here: a part at a time (read_file, PART bytes) as something needs it, the parts
 * kept in a file under the cache, so a video plays as it comes, its first frame costs its first parts and not the whole
 * of it, and what's been read once isn't fetched again. Its parts are asked for on the main thread, answered there. */
class HostFile internal constructor(val hostId: String, val path: String, private val sid: String?, private val parts: File, private val done: File) {
    val name: String = path.substringAfterLast('/')
    private val have = BitSet()
    private val coming = HashMap<Int, CompletableFuture<Unit>>()
    @Volatile var size: Long = if (done.isFile) done.length() else -1L
        private set

    /** The whole of it here already. */
    val whole: Boolean get() = done.isFile

    /** What of it is here while the rest's still to come, each stretch as shares (0 to 1) of its bytes: none, all of it. */
    @Volatile var here: List<Pair<Float, Float>> = emptyList()
        private set

    /** here, worked out as a part's kept (its parts' lock held): read by what draws it without waiting for a write. */
    private fun stretches(): List<Pair<Float, Float>> {
        val out = ArrayList<Pair<Float, Float>>()
        var from = have.nextSetBit(0)
        while (from >= 0) {
            val to = have.nextClearBit(from)
            out.add((from * PART.toLong()).toFloat() / size to minOf(1f, (to * PART.toLong()).toFloat() / size))
            from = have.nextSetBit(to)
        }
        return out
    }

    /** Part n asked for, if it isn't here nor coming. */
    private fun ask(n: Int): CompletableFuture<Unit> = synchronized(this) {
        if (done.isFile) return HERE
        if (!parts.isFile) have.clear() // (let go of meanwhile: HostFiles.tidy)
        if (have[n]) return HERE
        coming.getOrPut(n) {
            val got = CompletableFuture<Unit>()
            got.whenComplete { _, _ -> synchronized(this) { coming.remove(n) } }
            Mesh.post {
                Mesh.ask(hostId, Msg.ReadFile(path = path, limit = PART, offset = n.toLong() * PART, session = sid).json()) { r ->
                    io.execute { try { keep(n, r); got.complete(Unit) } catch (e: Exception) { got.completeExceptionally(e) } }
                }
            }
            got
        }
    }

    private fun keep(n: Int, r: org.json.JSONObject) {
        val f = Msg.File.from(r)
        if (r.optString("op") != Op.FILE || !f.error.isNullOrBlank()) throw IOException(said(r, f.error).ifBlank { Wording.LinkedMedia.hostGone })
        val bytes = Base64.getDecoder().decode(f.data.orEmpty())
        synchronized(this) {
            val total = f.size?.toLong() ?: (n.toLong() * PART + bytes.size)
            if (size >= 0 && total != size && !done.isFile) have.clear() // (written again meanwhile: what's here isn't of this one)
            size = total
            parts.parentFile?.mkdirs()
            RandomAccessFile(parts, "rw").use { it.seek(n.toLong() * PART); it.write(bytes) }
            have.set(n)
            val whole = total > 0 && have.cardinality() >= count(total)
            if (whole && !done.isFile) parts.renameTo(done)
            here = if (whole || total <= 0) emptyList() else stretches()
        }
    }

    private fun count(total: Long) = ((total + PART - 1) / PART).toInt()

    /** Up to len of its bytes from pos into into (at at), waited for (never on the main thread); -1 past its end.
     * stop: no longer wanted (what plays it was let go of). */
    fun read(pos: Long, into: ByteArray, at: Int, len: Int, stop: () -> Boolean = { false }): Int {
        if (len == 0) return 0
        if (size in 0..pos) return -1
        val n = (pos / PART).toInt()
        if (!done.isFile) {
            await(ask(n), stop)
            if (size in 0..pos) return -1
            for (next in n + 1..minOf(n + AHEAD, count(size) - 1)) ask(next)
        }
        val most = minOf(len.toLong(), (n + 1L) * PART - pos, size - pos).toInt()
        synchronized(this) { RandomAccessFile(if (done.isFile) done else parts, "r").use { it.seek(pos); return it.read(into, at, most) } }
    }

    private fun await(part: CompletableFuture<Unit>, stop: () -> Boolean) {
        val since = System.nanoTime()
        while (true) {
            try { part.get(50, TimeUnit.MILLISECONDS); return } catch (_: TimeoutException) {
            } catch (e: java.util.concurrent.ExecutionException) { throw IOException(e.cause?.message, e.cause) }
            if (stop()) throw IOException("closed")
            if (System.nanoTime() - since > WAIT_NS) throw IOException(Wording.LinkedMedia.hostGone)
        }
    }

    /** The whole of it as a file here, fetched if it isn't (progress: how much of how much); why not, thrown. */
    suspend fun fetched(progress: (Long, Long) -> Unit = { _, _ -> }): File = withContext(Dispatchers.IO) {
        if (!done.isFile) {
            val first = ByteArray(1)
            read(0, first, 0, 1)
            if (size == 0L) { done.parentFile?.mkdirs(); done.createNewFile() }
            for (n in 0 until count(size)) {
                ensureActive()
                if (n + 1 < count(size)) ask(n + 1)
                await(ask(n)) { false }
                withContext(Dispatchers.Main) { progress(minOf(size, (n + 1L) * PART), size) }
            }
            if (!done.isFile) throw IOException(Wording.LinkedMedia.hostGone)
        }
        done.setLastModified(System.currentTimeMillis())
        HostFiles.tidy(done)
        done
    }

    /** All its bytes, or null if they can't be had or are more than most. */
    suspend fun bytes(most: Long): ByteArray? = try {
        withContext(Dispatchers.IO) {
            if (size < 0) read(0, ByteArray(1), 0, 1)
            if (size > most) null else fetched().readBytes()
        }
    } catch (e: CancellationException) { throw e } catch (_: Exception) { null }

    companion object {
        const val PART = 512 * 1024
        private const val AHEAD = 2
        private const val WAIT_NS = 45_000_000_000L
        private val HERE: CompletableFuture<Unit> = CompletableFuture.completedFuture(Unit)
        private val io = java.util.concurrent.Executors.newSingleThreadExecutor()
    }
}

/** The files of hosts' read here (HostFile), each known by its host, its path and which writing of it (its size and
 * when it was changed, as its folder's listing has them: one written again is another). MOST bytes of them are kept, the
 * least lately used let go of; those half read go as the app starts. */
object HostFiles {
    private const val MOST = 256L * 1024 * 1024
    private val open = HashMap<String, java.lang.ref.WeakReference<HostFile>>()
    @Volatile private var cleared = false

    private fun dir() = File(Mesh.app.cacheDir, "linked")

    @Synchronized
    fun of(hostId: String, path: String, sid: String?, stamp: String): HostFile {
        val dir = dir()
        if (!cleared) {
            cleared = true
            dir.listFiles()?.filter { File(it, PARTS).isFile }?.forEach { it.deleteRecursively() }
        }
        val hash = java.security.MessageDigest.getInstance("SHA-256").digest("$hostId\u0000$path\u0000$stamp".toByteArray())
            .take(10).joinToString("") { "%02x".format(it) }
        open[hash]?.get()?.let { return it }
        open.values.removeAll { it.get() == null }
        // (its own name kept: an app it's opened in or shared with shows it)
        val at = File(dir, hash)
        val name = path.substringAfterLast('/').takeLast(120).ifBlank { "file" }
        return HostFile(hostId, path, sid, File(at, PARTS), File(at, name)).also { open[hash] = java.lang.ref.WeakReference(it) }
    }

    private const val PARTS = ".parts"

    /** Those past MOST let go of, the least lately used first, never but. */
    fun tidy(but: File) {
        val all = dir().listFiles().orEmpty().mapNotNull { d -> d.listFiles()?.firstOrNull { it.name != PARTS } }.sortedBy { it.lastModified() }
        var total = all.sumOf { it.length() }
        for (f in all) {
            if (total <= MOST) break
            if (f == but) continue
            total -= f.length()
            f.parentFile?.deleteRecursively()
        }
    }
}

/** A host's file as Android's players read one: each part fetched as it's played or sought to. */
class HostSource(private val file: HostFile) : MediaDataSource() {
    @Volatile private var closed = false

    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int =
        if (closed) -1 else try { file.read(position, buffer, offset, size) { closed } } catch (e: IOException) { if (closed) -1 else throw e }

    override fun getSize(): Long {
        if (file.size < 0) file.read(0, ByteArray(1), 0, 1) { closed }
        return file.size
    }

    override fun close() { closed = true }
}
