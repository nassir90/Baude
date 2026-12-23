package dev.baude.android

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap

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
 * first, counted in a memory snapshot as [name]. One on screen is its page's own as long as it's drawn. */
class PictureCache(name: String, most: Int) {
    private val kept = object : LruCache<String, ImageBitmap>(most) {
        override fun sizeOf(key: String, value: ImageBitmap) = value.asAndroidBitmap().byteCount
    }

    init {
        MemorySnap.hold(name) { MemorySnap.Held(kept.snapshot().size.toLong(), kept.size().toLong()) }
        PictureMemory.add(fetched = false) { kept.evictAll() }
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

/** A picture's bytes decoded no bigger than it's drawn: [across] of its size (its longer side, say) made [most] pixels
 * if it's more. Null if they aren't a picture. */
fun decodeAt(bytes: ByteArray, most: Int, across: (Int, Int) -> Int): Bitmap? {
    val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)
    if (o.outWidth <= 0 || o.outHeight <= 0) return null
    val from = across(o.outWidth, o.outHeight)
    var sample = 1
    while (from / (sample * 2) >= most) sample *= 2
    val b = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
    val (w, h) = shrunk(b.width, b.height, across(b.width, b.height), most)
    if (w == b.width && h == b.height) return b
    return Bitmap.createScaledBitmap(b, w, h, true).also { if (it !== b) b.recycle() }
}

/** The same, to be drawn by Compose. */
fun pictureAt(bytes: ByteArray, most: Int, across: (Int, Int) -> Int): ImageBitmap? = decodeAt(bytes, most, across)?.asImageBitmap()
