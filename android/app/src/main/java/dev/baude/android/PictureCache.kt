package dev.baude.android

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.Base64

/** The caches of pictures, let go of as Android asks: what's drawn is its page's own, and stays. */
object PictureMemory {
    private val quick = ArrayList<() -> Unit>() // (made again from what the app has)
    private val asked = ArrayList<() -> Unit>() // (asked of a host or the web again)

    @Synchronized
    fun add(fetched: Boolean, letGo: () -> Unit) { (if (fetched) asked else quick).add(letGo) }

    /** (onTrimMemory) The app's left the screen: what's made again from what it has goes. It has a service in front, so
     * it's rarely told it's in the background; told that, or that memory's nearly out: what's fetched again goes too. */
    @Synchronized
    fun trim(level: Int) {
        val short = level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND || level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL
        if (short || level == ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN) quick.forEach { it() }
        if (short) asked.forEach { it() }
    }
}

/** Pictures decoded to be drawn, kept to be drawn again: at most [most] bytes of pixels, the least lately drawn let go
 * first, counted in a memory snapshot as [name]; [fetched]: asked of a host again once let go, so only when memory's
 * short (PictureMemory). One on screen is its page's own as long as it's drawn. */
class PictureCache(name: String, most: Int, fetched: Boolean = false) {
    private val kept = object : LruCache<String, ImageBitmap>(most) {
        override fun sizeOf(key: String, value: ImageBitmap) = value.asAndroidBitmap().byteCount
    }

    init {
        MemorySnap.hold(name) { MemorySnap.Held(kept.snapshot().size.toLong(), kept.size().toLong()) }
        PictureMemory.add(fetched) { kept.evictAll() }
    }

    fun get(key: String): ImageBitmap? = kept.get(key)
    fun put(key: String, picture: ImageBitmap) { kept.put(key, picture) }
}

/** A short name for a picture's base64, to keep what's made of it by: the base64 itself as a cache's key would be kept
 * as long as the cache keeps it, megabytes each, after its chat's closed. */
fun pictureKey(data: String): String {
    var mixed = 1125899906842597L // (a second hash, of letters spread through it, beside String's own)
    val step = maxOf(1, data.length / 256)
    for (i in data.indices step step) mixed = 31 * mixed + data[i].code
    return "${data.length}:${data.hashCode()}:$mixed"
}

/** The size (w, h) is drawn at so that its [across] (of w, h) is no more than most: itself if it's smaller. */
internal fun shrunk(w: Int, h: Int, across: Int, most: Int): Pair<Int, Int> {
    if (across <= most || across <= 0) return w to h
    val k = most.toDouble() / across
    return maxOf(1, Math.round(w * k).toInt()) to maxOf(1, Math.round(h * k).toInt())
}

/** A picture's size, from its header (its first bytes do), or null if it isn't one. */
fun pictureSize(bytes: ByteArray): Pair<Int, Int>? {
    val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)
    return if (o.outWidth > 0 && o.outHeight > 0) o.outWidth to o.outHeight else null
}

/** A picture's bytes decoded no bigger than it's drawn: [across] of its size (its longer side, say) made [most] pixels
 * if it's more. Null if they aren't a picture. */
fun decodeAt(bytes: ByteArray, most: Int, across: (Int, Int) -> Int): Bitmap? {
    val (wide, high) = pictureSize(bytes) ?: return null
    val from = across(wide, high)
    var sample = 1
    while (from / (sample * 2) >= most) sample *= 2
    val b = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
    val (w, h) = shrunk(b.width, b.height, across(b.width, b.height), most)
    if (w == b.width && h == b.height) return b
    return Bitmap.createScaledBitmap(b, w, h, true).also { if (it !== b) b.recycle() }
}

/** The same, to be drawn by Compose. */
fun pictureAt(bytes: ByteArray, most: Int, across: (Int, Int) -> Int): ImageBitmap? = decodeAt(bytes, most, across)?.asImageBitmap()

/** Base64 decoded off the main thread, or null if it isn't any. */
suspend fun unbase64(data: String?): ByteArray? = withContext(Dispatchers.Default) {
    try { Base64.getDecoder().decode(data.orEmpty()) } catch (_: IllegalArgumentException) { null }
}

/** A host's file's bytes, [most] of them (read_file, as many at a time as a host sends): all of it, or null; its first
 * ones too if not [whole]. sid: the chat that links it, which is what lets one outside the chats' folders be read. */
suspend fun hostFile(hostId: String, path: String, most: Int = 20_000_000, whole: Boolean = true, sid: String? = null): ByteArray? {
    val out = java.io.ByteArrayOutputStream()
    while (true) {
        val r = asked(hostId, Msg.ReadFile(path = path, limit = minOf(most - out.size(), 2_000_000), offset = out.size().toLong(), session = sid).json())
        val f = Msg.File.from(r)
        if (r.optString("op") != Op.FILE || !f.error.isNullOrBlank()) return null
        val total = f.size?.toLong()
        if (whole && total != null && total > most) return null
        val got = unbase64(f.data) ?: return null
        out.write(got)
        if (f.truncated != true || got.isEmpty()) return out.toByteArray()
        if (out.size() >= most) return if (whole) null else out.toByteArray()
    }
}

/** What came of a picture: none if it couldn't be had, or isn't one. */
class Decoded(val picture: ImageBitmap?)

/** A picture as a page draws it: [cache]'s, else its [bytes] (asked for on the main thread) decoded off it, no bigger
 * than it's drawn (decodeAt), and kept there. Null till it's come. */
@Composable
fun drawnPicture(cache: PictureCache, key: String, most: Int, across: (Int, Int) -> Int, bytes: suspend () -> ByteArray?): Decoded? {
    return drawnTile(cache, key, most, across, true, bytes)
}

@Composable
internal fun drawnTile(cache: PictureCache, key: String, most: Int, across: (Int, Int) -> Int,
                       visible: Boolean, bytes: suspend () -> ByteArray?): Decoded? {
    val at = "$key@$most" // (one shown at two sizes is two)
    var got by remember(at) { mutableStateOf(cache.get(at)?.let(::Decoded)) }
    if (visible) LaunchedEffect(at) {
        if (got != null) return@LaunchedEffect
        val b = bytes()
        got = Decoded(withContext(Dispatchers.Default) { b?.let { pictureAt(it, most, across) } }?.also { cache.put(at, it) })
    }
    return got
}
