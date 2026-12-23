package dev.baude.android

import java.io.File
import java.lang.ref.PhantomReference
import java.lang.ref.ReferenceQueue
import java.util.Base64
import java.util.concurrent.Executors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** A picture of a transcript's (one a call returned, or sent with a message), from its base64. A chat read back has
 * hundreds of them, half its bytes: once it's in a chat (away) its bytes are a file's, read when it's drawn. Until
 * then, or with nowhere to put it, it's kept as it came. */
class HeldPicture(data: String) {
    @Volatile private var text: String? = data
    @Volatile private var file: File? = null
    private var asked = false

    /** Its pictureKey. */
    val key: String by lazy { pictureKey(text.orEmpty()) }

    /** Its size, from its header; (0, 0) if it isn't a picture. */
    val size: Pair<Int, Int> by lazy {
        try { pictureSize(Base64.getDecoder().decode(text.orEmpty().take(HEADER))) } catch (_: IllegalArgumentException) { null } ?: (0 to 0)
    }

    /** Whether its bytes are in memory still. */
    val here: Boolean get() = text != null

    /** Its bytes, or null if they can't be had (or its base64 isn't any). */
    suspend fun bytes(): ByteArray? {
        text?.let { return unbase64(it) }
        return withContext(Dispatchers.IO) { try { file?.readBytes() } catch (_: java.io.IOException) { null } }
    }

    /** Its bytes put in a file, off this thread. The file goes once the picture's let go of. */
    fun away() {
        val dir = root ?: return
        if (asked || text.orEmpty().length < LEAST) return
        asked = true
        io.execute {
            tidy()
            val data = text ?: return@execute
            val f = File(dir, "${++count}")
            try {
                key // (both made of its text, while it's here)
                size
                f.writeBytes(Base64.getDecoder().decode(data))
                synchronized(files) { files.add(Gone(this, f)) }
                file = f
                text = null
            } catch (_: Exception) { // (no room, or not base64: kept as it came)
                f.delete()
            }
        }
    }

    private class Gone(p: HeldPicture, val file: File) : PhantomReference<HeldPicture>(p, gone)

    companion object {
        private const val HEADER = 65536 // (of its base64: enough for a picture's size)
        private const val LEAST = 32_768 // (a smaller one isn't worth a file)
        private val io = Executors.newSingleThreadExecutor()
        private val gone = ReferenceQueue<HeldPicture>()
        private val files = HashSet<Gone>() // (held, so that they're told of)
        private var count = 0L
        @Volatile private var root: File? = null

        /** Where they're put from now on: what the app had there when it last ended goes. */
        fun start(dir: File) {
            io.execute {
                dir.deleteRecursively()
                if (dir.mkdirs()) root = dir
            }
        }

        private fun tidy() {
            while (true) {
                val g = gone.poll() as Gone? ?: return
                g.file.delete()
                synchronized(files) { files.remove(g) }
            }
        }

        /** How many are in files (MemorySnap's). */
        fun held(): Long = synchronized(files) { files.size.toLong() }
    }
}
