package dev.baude.android

import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.graphics.drawable.AnimatedImageDrawable
import android.media.MediaPlayer
import android.os.Build
import android.view.Surface
import android.view.TextureView
import android.widget.ImageView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Base64
import java.util.Calendar
import java.util.Date
import java.util.Locale

/** A picture or silent looping video of an ask's, fetched (inbox_picture): its bitmap (still images, GIF fallback),
 * its raw bytes (animated GIFs, MP4 videos, and the large view), and its MIME type. */
const val TALLEST = 0.5f

class AskPicture(bitmap: ImageBitmap?, val bytes: ByteArray, val mime: String = "") {
    /** (null: a video's, or one let go while it wasn't on screen: `Inbox.trim`) */
    var bitmap by mutableStateOf(bitmap)
    /** Its height over its width, as it was decoded: kept when its bitmap's let go. */
    val ratio: Float? = bitmap?.takeIf { it.width > 0 && it.height > 0 }?.let { it.height.toFloat() / it.width }
    val isVideo: Boolean get() = mime == "video/mp4"
    val isGif: Boolean get() = mime == "image/gif"
    /** A video's (width, height) as it's shown, as its bytes say (mp4Size). */
    val videoSize: Pair<Int, Int>? by lazy { if (isVideo) mp4Size(bytes) else null }
}

/** (width, height) an MP4's video is shown at (baudelib/inbox.py's mp4_size): its first track with a size, tkhd's,
 * turned a quarter as its matrix has it (a phone's portrait clip); null if its bytes don't say. */
internal fun mp4Size(b: ByteArray): Pair<Int, Int>? {
    fun u32(i: Int) = ((b[i].toLong() and 0xFF) shl 24) or ((b[i + 1].toLong() and 0xFF) shl 16) or
        ((b[i + 2].toLong() and 0xFF) shl 8) or (b[i + 3].toLong() and 0xFF)
    fun boxes(start: Int, end: Int): List<Triple<String, Int, Int>> {
        val out = ArrayList<Triple<String, Int, Int>>()
        var i = start.toLong()
        while (i + 8 <= end) {
            var size = u32(i.toInt())
            var head = 8
            if (size == 1L) { size = (u32(i.toInt() + 8) shl 32) or u32(i.toInt() + 12); head = 16 }
            else if (size == 0L) size = end - i
            if (size < head) break
            out.add(Triple(String(b, i.toInt() + 4, 4, Charsets.ISO_8859_1), (i + head).toInt(), minOf(i + size, end.toLong()).toInt()))
            i += size
        }
        return out
    }
    try {
        for ((moov, at, end) in boxes(0, b.size)) if (moov == "moov") for ((trak, ta, te) in boxes(at, end)) if (trak == "trak") {
            for ((tkhd, ka, _) in boxes(ta, te)) if (tkhd == "tkhd") {
                val m = ka + if (b[ka].toInt() == 1) 52 else 40 // (its matrix, past version 1's 64-bit times or 0's)
                val turned = u32(m) == 0L && u32(m + 4) != 0L
                val w = (u32(m + 36) shr 16).toInt()
                val h = (u32(m + 40) shr 16).toInt()
                if (w > 0 && h > 0) return if (turned) h to w else w to h
            }
        }
    } catch (_: IndexOutOfBoundsException) {
    }
    return null
}

/** MIME type of fetched ask media from the reply header, falling back to magic bytes (baudelib/inbox.py's mime_of). */
internal fun askMediaMime(mime: String?, bytes: ByteArray): String {
    mime?.trim()?.takeIf { it.isNotEmpty() }?.let { return it.lowercase(Locale.ROOT) }
    if (bytes.size >= 12 && bytes[4] == 'f'.code.toByte() && bytes[5] == 't'.code.toByte() &&
        bytes[6] == 'y'.code.toByte() && bytes[7] == 'p'.code.toByte()) return "video/mp4"
    if (bytes.size >= 6 && bytes[0] == 'G'.code.toByte() && bytes[1] == 'I'.code.toByte() &&
        bytes[2] == 'F'.code.toByte() && bytes[3] == '8'.code.toByte() &&
        (bytes[4] == '7'.code.toByte() || bytes[4] == '9'.code.toByte()) && bytes[5] == 'a'.code.toByte()) return "image/gif"
    return ""
}

/** Height-to-width ratio for an ask picture or video (decoded bitmap or the video's own size, else host metadata, else
 * 16:9 for MP4 or fallback): a portrait video's frame portrait, no bars beside it. */
internal fun askMediaRatio(got: AskPicture?, meta: Msg.InboxPicture?, fallback: Float): Float {
    got?.ratio?.let { return it }
    got?.videoSize?.let { (w, h) -> return h.toFloat() / w }
    meta?.width?.toFloat()?.takeIf { it > 0 }?.let { w ->
        meta.height?.toFloat()?.takeIf { it > 0 }?.let { h -> return h / w }
    }
    return if (got?.isVideo == true || meta?.mime == "video/mp4") 9f / 16f else fallback
}

/** Center-fit (scaleX, scaleY) for a TextureView of size viewW x viewH displaying a video of videoW x videoH. */
internal fun fitVideoScale(viewW: Int, viewH: Int, videoW: Int, videoH: Int): Pair<Float, Float> {
    if (viewW <= 0 || viewH <= 0 || videoW <= 0 || videoH <= 0) return 1f to 1f
    val videoRatio = videoW.toFloat() / videoH
    val viewRatio = viewW.toFloat() / viewH
    return if (videoRatio > viewRatio) 1f to (viewRatio / videoRatio) else (videoRatio / viewRatio) to 1f
}

/** Center-crop (scaleX, scaleY) for a TextureView of size viewW x viewH filled by a video of videoW x videoH. */
internal fun coverVideoScale(viewW: Int, viewH: Int, videoW: Int, videoH: Int): Pair<Float, Float> {
    val (sx, sy) = fitVideoScale(viewW, viewH, videoW, videoH)
    return (sx / minOf(sx, sy)) to (sy / minOf(sx, sy))
}

/** Content-addressed cache file for an MP4 ask clip so MediaPlayer can stream it without rewriting on recomposition. */
internal fun askVideoFile(cacheDir: File, bytes: ByteArray): File {
    val hash = MessageDigest.getInstance("SHA-256").digest(bytes).take(8).joinToString("") { "%02x".format(it) }
    val dir = File(cacheDir, "ask-media").apply { mkdirs() }
    val target = File(dir, "$hash.mp4")
    if (target.isFile && target.length() == bytes.size.toLong()) return target
    val tmp = File(dir, "$hash-${System.nanoTime()}.tmp")
    tmp.writeBytes(bytes)
    if (!tmp.renameTo(target)) {
        target.writeBytes(bytes)
        tmp.delete()
    }
    return target
}

/** The Inbox as this app has it (Inbox.page.json): every host's asks of a person (inbox, once a link's up; then
 * inbox_changed), the form each ask's filled with so far, its pictures as they're fetched, and the ask open (or last
 * opened), which Meta reads and fills (MetaTools' read_ask, fill_ask). Compose's state, changed on the main thread. */
object Inbox {
    val asks = mutableStateMapOf<String, List<Msg.InboxAsk>>() // (a connection's id: its host's asks, waiting or stopped)
    private val asked = java.util.Collections.synchronizedMap(java.util.WeakHashMap<Connection, Boolean>()) // (the links asked for their asks: once each time one's up)
    private val forms = HashMap<String, SnapshotStateMap<String, Any>>() // ("host/ask": its form's values, text or on/off)
    private val drafts = HashMap<String, MutableState<String>>() // ("host/ask": what's written in its box, not sent:
    // kept as its screen's left or its chat's archived, BaudeInternal#406)
    val pictures = mutableStateMapOf<String, AskPicture>() // ("host/ask/version/name")
    private val fetching = HashSet<String>()
    val failed = mutableStateMapOf<String, Boolean>() // (pictures that couldn't be fetched)
    val versions = mutableStateMapOf<String, Int>() // ("host/ask": the version ⋯ → History shows, by index; none: the last)
    val peeked = mutableStateMapOf<String, org.json.JSONObject>() // ("host/chat": peek's last answer, Running's pictures: #492)
    var shown: Pair<String, String>? = null // (the ask open, or last opened: host, ask id)
    var openAsk: ((String, String) -> Unit)? = null // (an ask's own screen opened: MainActivity's)
    var openChat: ((String, String) -> Unit)? = null // (a chat opened: MainActivity's, the From line's, #625)

    /** An ask's comments (what the person wrote in its box, inbox.say's) not yet taken by its model (#639); the asking
 * chat's replies (by) are never pending. */
    fun pending(a: Msg.InboxAsk) = a.comments.orEmpty().any { it.optBoolean("pending") }

    fun key(host: String, id: String?) = "$host/${id.orEmpty()}"

    /** What's written in an ask's box and not sent yet. */
    fun draft(host: String, id: String): MutableState<String> = drafts.getOrPut(key(host, id)) { mutableStateOf("") }

    // ---- an ask's box's draft, as its host keeps it (draft_save's ask), the same on every head, as a chat's is
    // (HostDraft: the rules); what's written here kept here too (drafts), shown while its host can't be reached
    private val boxes = HashMap<String, HostDraft>() // ("host/ask": its box's)
    private val hostDrafts = HashMap<String, Msg.ChatDraft?>() // ("host/ask": its draft as its host last said it)
    private val keeping = HashSet<String>() // ("host/ask": asks whose host keeps their box's draft, as it's listed them)
    var showing: String? = null // ("host/ask": the ask whose screen is shown now)

    /** The draft its host has for an ask's box, as it last said (none: nothing written, or it doesn't keep it). */
    fun hostDraft(host: String, id: String): Msg.ChatDraft? = hostDrafts[key(host, id)]

    /** Text for an ask's box in place of what's written: its host's draft, on its way into it (AskBox's incoming). */
    fun incoming(host: String, id: String): MutableState<String?> = incomings.getOrPut(key(host, id)) { mutableStateOf(null) }
    private val incomings = HashMap<String, MutableState<String?>>()

    /** An ask's box's HostDraft, bound to what's written in it (draft) and to its host. */
    fun box(host: String, id: String): HostDraft = boxes.getOrPut(key(host, id)) {
        val k = key(host, id)
        val text = draft(host, id)
        val into = incoming(host, id)
        HostDraft("ask") { id }.also { b ->
            b.markdown = { toMarkdown(into.value ?: text.value) }
            b.put = { t ->
                b.putText = toMarkdown(t)
                into.value = t
            }
            b.keeps = { k in keeping && Mesh.conn(host)?.state == "up" }
            b.request = { msg, done ->
                Mesh.ask(host, msg, done)
                true
            }
            b.shown = { showing == k }
            b.left = { md -> if (b.flight == 0 && !b.typing && b.markdown() == md) b.dirty = false } // (its screen left
            // as its save went: taken, nothing written since)
        }
    }

    /** (an ask's listing, raw) Whether its host keeps its box's draft (it says what it has, if only none), and that
     * draft taken: in its box if it's open. */
    private fun tookDraft(host: String, raw: JSONObject?) {
        val id = raw?.optString("id")?.ifBlank { null } ?: return
        val k = key(host, id)
        if (!raw.has("draft")) {
            keeping.remove(k)
            return
        }
        keeping.add(k)
        val d = raw.optJSONObject("draft")?.let { Msg.ChatDraft.from(it) }
        hostDrafts[k] = d
        boxes[k]?.let { if (showing == k) it.came(d) }
    }

    /** Another head's write of an ask's box's draft (draft_changed's ask). */
    fun draftChanged(host: String, id: String, d: Msg.ChatDraft?) {
        val k = key(host, id)
        hostDrafts[k] = d
        if (showing == k) boxes[k]?.came(d)
    }

    /** Everything forgotten (the screenshot rig's, between its scenes). */
    fun clear() {
        asks.clear(); forms.clear(); drafts.clear(); pictures.clear(); seen.clear(); holds.clear(); fetching.clear(); failed.clear(); versions.clear(); shown = null
        boxes.clear(); hostDrafts.clear(); keeping.clear(); incomings.clear(); showing = null
    }

    private fun kept(a: Msg.InboxAsk) = a.status in setOf("waiting", "stopped", "answered", "withdrawn") // (answered
    // lately: Dismissed, as its host lists it)

    /** Does it wait on you (the Inbox's top), not answered (Pending, Dismissed)? */
    fun open(a: Msg.InboxAsk) = a.status == "waiting" || a.status == "stopped"

    /** (a link listed its sessions) Its host asked for its asks, once each link; one that says no has none. */
    fun listed(c: Connection) {
        if (asked[c] == true || !takes(c.info, Op.INBOX)) return
        asked[c] = true
        val id = c.id
        c.request(Msg.Inbox().json()) { r ->
            Mesh.post {
                if (Mesh.conn(id) !== c) return@post
                if (r.optString("op") != Op.INBOX_REPLY) asks.remove(id)
                else {
                    asks[id] = Msg.InboxReply.from(r).asks.orEmpty().filter(::kept)
                    r.optJSONArray("asks")?.let { l -> for (i in 0 until l.length()) tookDraft(id, l.optJSONObject(i)) }
                }
            }
        }
    }

    /** (a link went down) Its asks asked for again once it's up: it comes back as the same connection, and what changed
     * while it was away isn't told. */
    fun down(c: Connection) {
        asked.remove(c)
    }

    /** An ask as its host says it is now: answered, withdrawn or removed, out; else put in (or in its place). A model's
     * answer that's just come fills the form with its values, for the person to check. */
    fun changed(host: String, ev: Msg.InboxChanged, raw: JSONObject? = null) {
        val a = ev.ask ?: return
        raw?.optJSONObject("ask")?.let { j -> Mesh.post { tookDraft(host, j) } }
        if (ev.removed == true || !kept(a)) Mesh.post { // (gone: its box's draft with it)
            val k = key(host, a.id)
            boxes.remove(k); hostDrafts.remove(k); keeping.remove(k)
        }
        val before = asks[host].orEmpty().firstOrNull { it.id == a.id }
        val rest = asks[host].orEmpty().filter { it.id != a.id }
        asks[host] = if (ev.removed != true && kept(a)) rest + a else rest
        val p = a.proposal
        if (p?.status == "ready" && before?.proposal?.status != "ready") {
            val v = a.versions?.lastOrNull() ?: return
            val values = p.values ?: return
            fill(host, a, v, values)
        }
    }

    fun find(host: String, id: String): Msg.InboxAsk? = asks[host]?.firstOrNull { it.id == id }

    /** Every host's asks, newest first: (host, ask). */
    fun all(): List<Pair<String, Msg.InboxAsk>> =
        asks.flatMap { (h, l) -> l.map { h to it } }.sortedByDescending { it.second.at?.toDouble() ?: 0.0 }

    /** How many asks are waiting on you, on every host. */
    /** How many asks wait on you: not those you've written back to since their latest version (inbox.needs_you, #362). */
    fun waiting(): Int = asks.values.sumOf { l -> l.count { it.status == "waiting" && it.replied != it.versions?.lastOrNull()?.n } } +
        Mesh.sessions.values.sumOf { l -> l.count { it.archived != true && it.draft != true &&
            (Mesh.dot(it) == "waiting" || !it.asks.isNullOrEmpty()) } }

    /** The ask's form's values (its last version's fields, each its default till it's filled). */
    fun form(host: String, a: Msg.InboxAsk, v: Msg.InboxVersion): SnapshotStateMap<String, Any> {
        val m = forms.getOrPut(key(host, a.id)) { mutableStateMapOf() }
        for (f in v.form.orEmpty()) {
            val n = f.name ?: continue
            if (n !in m) m[n] = fieldDefault(f)
        }
        return m
    }

    /** The form's values as they're sent: a number as the number it is (none while it's empty), on/off as true or false. */
    fun sent(v: Msg.InboxVersion, values: Map<String, Any>): JSONObject = fieldValuesJson(v.form.orEmpty(), values)

    /** values put in the ask's form where they fit its fields: what didn't, said (none: all of it did). */
    fun fill(host: String, a: Msg.InboxAsk, v: Msg.InboxVersion, values: JSONObject): List<String> {
        val m = form(host, a, v)
        val wrong = ArrayList<String>()
        for (k in values.keys()) {
            val f = v.form.orEmpty().firstOrNull { it.name == k }
            val x = values.opt(k)
            if (f == null) { wrong.add("$k: no such field"); continue }
            when (f.type) {
                "bool" -> when {
                    x is Boolean -> m[k] = x
                    x.toString().lowercase() in setOf("true", "false") -> m[k] = x.toString().lowercase() == "true"
                    else -> wrong.add("$k: on or off (true or false), not $x")
                }
                "number" -> if (numberOf(x.toString()) != null) m[k] = x.toString() else wrong.add("$k: a number, not $x")
                "choice" -> if (x.toString() in f.choices.orEmpty()) m[k] = x.toString()
                    else wrong.add("$k: one of ${f.choices.orEmpty().joinToString(", ")}, not $x")
                else -> m[k] = if (x == null || x == JSONObject.NULL) "" else x.toString()
            }
        }
        return wrong
    }

    /** A picture's bytes decoded as big as an ask draws it, either way the phone's turned (askPictureWidth): the large
     * view decodes its own; null if they aren't a picture. */
    fun decoded(bytes: ByteArray): android.graphics.Bitmap? {
        val screen = android.content.res.Resources.getSystem().displayMetrics
        val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)
        if (o.outWidth <= 0 || o.outHeight <= 0) return null
        return decodeAt(bytes, askPictureWidth(o.outWidth, o.outHeight, screen.widthPixels, screen.heightPixels)) { w, _ -> w }
    }

    // ---- what's kept of them: those on screen, whatever they come to, and of the rest the last seen, BITMAPS of
    // pixels and BYTES as they came (decoded again from those; fetched again once those are let go too)
    private const val BITMAPS = 24L * 1024 * 1024
    private const val BYTES = 48L * 1024 * 1024
    private val seen = LinkedHashSet<String>() // (the pictures kept, the least lately on screen first)
    private val holds = HashMap<String, Int>() // (those on screen: how many times)

    init {
        MemorySnap.hold("inbox.pictures") { MemorySnap.Held(pictures.size.toLong(), pictures.values.sumOf { pixels(it) + it.bytes.size }) }
        PictureMemory.add(fetched = false) { trim(bitmaps = 0) }
        PictureMemory.add(fetched = true) { trim(bitmaps = 0, bytes = 0) }
    }

    private fun pixels(p: AskPicture): Long = p.bitmap?.let { it.width.toLong() * it.height * 4 } ?: 0L

    /** A picture's on screen (hold), or gone from it (release): kept while it's there. */
    fun hold(k: String) {
        holds[k] = (holds[k] ?: 0) + 1
        if (seen.remove(k)) seen.add(k)
    }

    fun release(k: String) {
        val n = (holds[k] ?: 0) - 1
        if (n > 0) holds[k] = n else holds.remove(k)
        trim()
    }

    /** What's over [bitmaps] of pixels and [bytes] let go, the least lately on screen first, never one that's on it. */
    fun trim(bitmaps: Long = BITMAPS, bytes: Long = BYTES) {
        var drawn = pictures.values.sumOf { pixels(it) }
        var came = pictures.values.sumOf { it.bytes.size.toLong() }
        for (k in seen.toList()) {
            if (drawn <= bitmaps && came <= bytes) return
            if (k in holds) continue
            val p = pictures[k] ?: continue
            if (drawn > bitmaps) {
                drawn -= pixels(p)
                p.bitmap = null
            }
            if (came > bytes) {
                came -= p.bytes.size
                drawn -= pixels(p)
                pictures.remove(k)
                seen.remove(k)
            }
        }
    }

    private fun keep(k: String, p: AskPicture) {
        pictures[k] = p
        seen.remove(k)
        seen.add(k)
        trim()
    }

    /** One of an ask's pictures, fetched once (inbox_picture) and kept. */
    private val tries = HashMap<String, Int>() // (a picture's fetches that failed so far: tried again a few times)
    private const val TRIES = 4

    /** A picture's fetch that failed: tried again a moment later (its host's link still being made, or gone a moment:
     * a relayed one often is), twice as long each time, TRIES times; only then said it couldn't be fetched. */
    private fun fetchFailed(k: String, again: () -> Unit) {
        val n = (tries[k] ?: 0) + 1
        tries[k] = n
        if (n >= TRIES) { failed[k] = true; return }
        Mesh.later(1_500L shl (n - 1)) { again() }
    }

    /** A picture that couldn't be fetched, asked for again (its "couldn't be fetched" tapped). */
    fun retry(host: String, id: String, version: Int, name: String) {
        val k = "${key(host, id)}/$version/$name"
        failed.remove(k)
        tries.remove(k)
        fetch(host, id, version, name)
    }

    fun fetch(host: String, id: String, version: Int, name: String) {
        val k = "${key(host, id)}/$version/$name"
        if (k in pictures || k in fetching || failed[k] == true) return
        fetching.add(k)
        val again = { fetch(host, id, version, name) }
        Mesh.ask(host, Msg.InboxPictureGet(ask = id, version = version, name = name).json()) { r ->
            fetching.remove(k)
            if (r.optString("op") != Op.INBOX_PICTURE_DATA) { fetchFailed(k, again); return@ask }
            val reply = Msg.InboxPictureReply.from(r)
            val bytes = try { Base64.getDecoder().decode(reply.data.orEmpty()) } catch (_: Exception) { null }
            if (bytes == null || bytes.isEmpty()) { fetchFailed(k, again); return@ask }
            val mime = askMediaMime(reply.mime, bytes)
            if (mime == "video/mp4") {
                keep(k, AskPicture(null, bytes, mime))
            } else {
                val bmp = decoded(bytes)
                if (bmp == null) failed[k] = true else keep(k, AskPicture(bmp.asImageBitmap(), bytes, mime))
            }
        }
    }

    /** Is it a chat's own ask (its model's, raised with its chat's tools), not a task's run's? */
    fun chats(a: Msg.InboxAsk) = a.run.isNullOrBlank()

    /** Who an ask's from, as its from line and screen name it: a task's, its task's name; a chat's own, the chat's (its
     * Bot's name, or its title as its host lists it now, else as it was when it asked). */
    fun asker(host: String, a: Msg.InboxAsk): String =
        if (!chats(a)) a.taskName.orEmpty()
        else Mesh.session(host, a.session.orEmpty())?.let(::chatName) ?: a.chat?.ifBlank { null } ?: a.bot.orEmpty()

    /** The ask as Meta reads it (read_ask): its title, body, buttons by index, form and its values now, task and run. */
    fun described(host: String, a: Msg.InboxAsk): String {
        val v = a.versions?.lastOrNull() ?: return "(it has no version)"
        val values = form(host, a, v)
        return buildString {
            if (chats(a)) append("<ask id=\"${a.id}\" status=\"${a.status}\" chat=\"${asker(host, a)}\" session=\"${a.session}\" ")
            else append("<ask id=\"${a.id}\" status=\"${a.status}\" task=\"${a.taskName}\" task_id=\"${a.task}\" run=\"${a.run}\" ")
            append("bot=\"${a.bot.orEmpty()}\" host=\"${Mesh.label(host)}\" version=\"${a.versions.orEmpty().size}\">\n")
            v.title?.let { append("Title: $it\n") }
            append(v.body.orEmpty().trim()).append("\n\n")
            append(Wording.Inbox.buttonsSaid).append("\n")
            v.buttons.orEmpty().forEachIndexed { i, b -> append("$i. ${b.label}\n") }
            if (!v.form.isNullOrEmpty()) {
                append(Wording.Inbox.formSaid).append("\n")
                for (f in v.form.orEmpty()) append("- ${f.name} (${f.type}${f.choices?.let { ": " + it.joinToString(", ") } ?: ""})" +
                    (f.label?.let { " \"$it\"" } ?: "") + " = ${values[f.name.orEmpty()] ?: ""}\n")
            }
            a.proposal?.let { p -> append("A model's answer (${p.name}, ${p.status}): button ${p.button}, ${p.text.orEmpty()}\n") }
            a.sentToName?.let { append(Wording.Inbox.sentTo(bot = it)).append("\n") }
            append("</ask>")
        }
    }
}

// ------------------------------------------------------------------------------------------------- the home row --

/** Home's Inbox row (Sidebar.region.json's), right over Search sessions, drawn as New session is: the envelope and
 * "Inbox", then how many asks are waiting on every host and the waiting dot; with none, neither. */
@Composable
fun InboxRow(onClick: () -> Unit) {
    val skin = LocalSkin.current?.takeIf { LocalOverScene.current && it.look("inbox") in setOf("foil", "blob") }
    if (skin != null && skin.look("inbox") == "blob") {
        // (over a theme's scene: a drop of liquid glass of its own tint, in the glass's ink)
        androidx.compose.foundation.layout.Box(Modifier.padding(vertical = 4.dp).fillMaxWidth()
            .coversScene().liquid(skin, seed = 7, fillKey = "inbox").padding(6.dp)) {
            OnPaper(skin.c(skin.blob, "inboxInk", skin.blobPaper.ink)) { InboxRowPlain(onClick) }
        }
        return
    }
    if (skin != null) {
        // (over a theme's scene: a gold-foil card, its words the foil's)
        androidx.compose.foundation.layout.Box(Modifier.padding(vertical = 4.dp).fillMaxWidth().foil(skin).padding(6.dp)) {
            OnPaper(skin.c(skin.foil, "ink", androidx.compose.ui.graphics.Color(0xFFF7DC8A))) { InboxRowPlain(onClick) }
        }
        return
    }
    InboxRowPlain(onClick)
}

@Composable
private fun InboxRowPlain(onClick: () -> Unit) {
    val c = LocalBaude.current
    val n = Inbox.waiting()
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(6.dp)).tip(Wording.Inbox.tip, onClick)
        .padding(start = 10.dp, end = 8.dp, top = 7.dp, bottom = 7.dp), // (its icon and name in line with New session's)
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Icon(Adwaita.MailUnread, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        Text(Wording.Inbox.title, style = Type.body, color = c.fg, maxLines = 1, modifier = Modifier.weight(1f))
        if (n > 0) {
            Text("$n", style = Type.body, color = c.dim)
            StatusDot("", true)
        }
    }
}

// ------------------------------------------------------------------------------------------------- the Inbox --

/** When an ask was raised, as its head says it: HH:MM today, else the weekday and time this week, else the date. */
fun askWhen(at: Double?): String {
    at ?: return ""
    val d = Date((at * 1000).toLong())
    val day = SimpleDateFormat("yyyyMMdd", Locale.ROOT)
    val week = Calendar.getInstance().apply { add(Calendar.DAY_OF_YEAR, -6) }.time
    val pattern = when {
        day.format(d) == day.format(Date()) -> "HH:mm"
        d.after(week) -> "EEE HH:mm"
        else -> "d MMM"
    }
    return SimpleDateFormat(pattern, Locale.ENGLISH).format(d)
}

/** The chats every host lists that wait on a permission (Pending requests), and those at a turn (Running): newest first. */
private fun chatsWhere(keep: (Msg.Session) -> Boolean): List<Item> = nested(Mesh.sessions.flatMap { (h, l) ->
    l.filter { it.archived != true && it.draft != true && keep(it) }.map { Item(h, it, 0) }
}.sortedByDescending { (it.s.said ?: it.s.updated)?.toDouble() ?: 0.0 })

/** Each chat under the one that started it (spawned_by) when that one's listed too, its depth one more, as the
 * sidebar's are (inboxview.nested, #628); the rest at the top, in the order given. */
fun nested(chats: List<Item>): List<Item> {
    val ids = chats.map { it.id }.toSet()
    val kids = chats.groupBy { c -> c.s.spawnedBy?.takeIf { it in ids } }
    val out = ArrayList<Item>()
    fun walk(parent: String?, depth: Int) {
        for (c in kids[parent].orEmpty()) {
            out.add(c.copy(depth = depth))
            if (c.id != parent) walk(c.id, depth + 1)
        }
    }
    walk(null, 0)
    return out
}

/** The Inbox (Inbox.page.json, its phone override): a screen of its own from home's Inbox row, Back returns. The asks
 * tasks have raised, newest first, each a card cut a few lines down; then Pending requests and Running, each left out
 * when it's empty; "Nothing is waiting on you" when all are. */
@Composable
fun InboxScreen(back: () -> Unit, open: (String, String) -> Unit, ask: (String, String) -> Unit) {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(Unit) { HomePrefs.load(ctx) }
    Mesh.tick.value
    val asks = Inbox.all()
    // (and each chat whose last turn's end nobody's seen yet: its blue dot, gone as it's read, BaudeInternal#442)
    // (its host reached: a gone host's, kept from before, isn't known to be unread now, as on the desktop)
    val pending = chatsWhere { Mesh.dot(it) == "waiting" || Mesh.dot(it) == "done" || !it.asks.isNullOrEmpty() }
        .filter { Mesh.dot(it.s) != "done" || !it.s.asks.isNullOrEmpty() || Mesh.reach(it.hostId) == "up" }
    val atWork = chatsWhere { (it.state == "working" || !it.taskRuns.isNullOrEmpty()) && Mesh.dot(it) != "waiting" &&
        it.asks.isNullOrEmpty() }.filter { w -> pending.none { it.hostId == w.hostId && it.s.id == w.s.id } } // (a Bot with a run whose turn ended unseen: Pending's) // (a Bot whose task is running too: its run under it, #530)
    val runHosts = Mesh.sessions.keys.toList()
    // (at its top: words to find, which Bots', which hosts': its asks, Pending and Running alike, the words shaded
    // where they're found, as the home list's search shades them: the desktop's InboxPage, BaudeInternal#471)
    var query by remember { mutableStateOf("") }
    var runPicks by remember { mutableStateOf(HostPicks.get(ctx, "inbox_running_hosts")) }
    var botPicks by remember { mutableStateOf(HostPicks.get(ctx, "inbox_bots")) }
    val bots = (asks.filter { (_, a) -> a.bot != null || a.run != null }.map { (h, a) -> Inbox.asker(h, a) } +
        Mesh.sessions.values.flatten().filter { it.bot != null && it.archived != true }.mapNotNull { chatName(it) })
        .filter { it.isNotBlank() }.distinct().sorted()
    val hostsOn = HostPicks.shown(runPicks, runHosts, null, every = true).toSet()
    val botsOn = HostPicks.shown(botPicks, bots, null, every = true).toSet()
    val allBots = botPicks.let { p -> p == null || "all" in p || bots.none { it in p } } // (those picked gone: all)
    fun wanted(host: String, bot: String?, vararg words: String?) = host in hostsOn &&
        (allBots || bot != null && bot in botsOn) &&
        (query.isBlank() || words.any { it != null && it.contains(query.trim(), ignoreCase = true) })
    fun wantedChat(it: Item) = wanted(it.hostId, if (it.s.bot != null) chatName(it.s) else null, chatName(it.s))
    val shownAsks = asks.filter { (h, a) -> val v = a.versions?.lastOrNull()
        wanted(h, if (a.bot != null || a.run != null) Inbox.asker(h, a) else null, v?.let { askTitle(it) }, v?.body, Inbox.asker(h, a)) }
    val running = atWork.filter { wantedChat(it) }
    // (several dismissed at once, BaudeInternal#665: the asks waiting on you that are shown, those picked of them)
    val waiting = shownAsks.filter { Inbox.open(it.second) && it.second.status != "stopped" }
    val waitingKeys = waiting.map { Inbox.key(it.first, it.second.id) }.toSet()
    var sent by remember { mutableStateOf(setOf<String>()) } // (dismissed here, until the host says they're gone)
    var pickedAll by remember { mutableStateOf(setOf<String>()) }
    val picked = pickedAll.filter { it in waitingKeys && it !in sent }.toSet() // (one gone, or dismissed: not picked)
    var confirm by remember { mutableStateOf<Pair<List<Pair<String, Msg.InboxAsk>>, Boolean>?>(null) } // (which, quiet)
    fun dismissMany(asked: List<Pair<String, Msg.InboxAsk>>, quiet: Boolean) {
        // (only those still waiting, and not already sent: one answered or moved on while it was asked isn't)
        val list = asked.filter { Inbox.key(it.first, it.second.id).let { k -> k in waitingKeys && k !in sent } }
        sent = sent.filter { it in waitingKeys } .toSet() + list.map { Inbox.key(it.first, it.second.id) }
        var left = list.size
        var failed = 0
        var why = ""
        for ((h, a) in list) Mesh.ask(h, JSONObject().put("op", "inbox_dismiss").put("ask", a.id.orEmpty())
            .apply { if (quiet) put("quiet", true) }) { r ->
            refused(r)?.let { failed++; why = it }
            if (--left == 0 && failed > 0) toast(Wording.Inbox.dismissManyFailed(n = failed, why = why))
        }
        pickedAll = emptySet()
    }
    val skin = sceneSkin
    AskPictures {
    CompositionLocalProvider(LocalOpenChat provides open, LocalOverScene provides (skin != null),
        LocalSearched provides query.trim()) { // (what's searched for shaded in the titles, as the home list's)
    Box(Modifier.fillMaxSize().background(if (skin != null) androidx.compose.ui.graphics.Color.Transparent else c.frame)
        .sceneTouches()) {
        confirm?.let { (list, quiet) -> // (asked first, as the desktop's: how many, and whether they're told)
            androidx.compose.material3.AlertDialog(onDismissRequest = { confirm = null },
                title = { Text(Wording.Inbox.dismissAllHeading(n = list.count { Inbox.key(it.first, it.second.id).let { k -> k in waitingKeys && k !in sent } })) },
                text = { Text(if (quiet) Wording.Inbox.dismissAllQuietlyBody else Wording.Inbox.dismissAllBody) },
                confirmButton = { androidx.compose.material3.TextButton({ confirm = null; dismissMany(list, quiet) }) {
                    Text(if (quiet) Wording.Inbox.dismissQuietly else Wording.CodeApart.dismiss, color = c.destructive) } },
                dismissButton = { androidx.compose.material3.TextButton({ confirm = null }) { Text(Wording.Common.cancel) } })
        }
        Column(Modifier.fillMaxSize()) {
            Bar(Wording.Inbox.title, start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) }, end = {
                if (waiting.size > 1) MainMenu(listOf(listOf( // (all the asks waiting that are shown, asked first)
                    MenuItem(Wording.Inbox.dismissAll) { confirm = waiting to false },
                    MenuItem(Wording.Inbox.dismissQuietly) { confirm = waiting to true },
                )))
            })
            // (the search, its filters and Asks · Pictures: over a theme's scene, on a panel as Home's top is)
            OnPanel(skin, "search") {
            Column(if (skin != null) Modifier.padding(start = 8.dp, end = 8.dp, top = 4.dp, bottom = 4.dp).panel(skin, "search")
                .padding(vertical = 2.dp) else Modifier) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                SearchField(query, { query = it }, Wording.Inbox.search, Modifier.weight(1f))
                if (bots.isNotEmpty()) // (no Bots: no Bots filter, as the desktop's)
                    HostsFilter("inbox_bots", bots, null, every = true, label = { it }, hosts = false, allWord = Wording.Inbox.allBots,
                        noneWord = Wording.Inbox.noBots, bare = true, hint = Wording.Inbox.searchBots) { botPicks = it }
                HostsFilter("inbox_running_hosts", runHosts, null, every = true, bare = true) { runPicks = it }
            }
            ViewSwitch(Modifier.padding(horizontal = 10.dp, vertical = 4.dp)) // (Asks · Pictures, BaudeInternal#491)
            if (picked.isNotEmpty()) Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                val these = waiting.filter { Inbox.key(it.first, it.second.id) in picked }
                Text(Wording.Inbox.pickedCount(n = these.size), style = Type.body, color = c.fg, modifier = Modifier.weight(1f))
                var quietly by remember { mutableStateOf(false) }
                Box {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Button(Wording.Inbox.dismissPicked, destructive = true) { confirm = these to false }
                        IconButton(Adwaita.PanDown, Wording.Inbox.dismissQuietly, side = 28.dp) { quietly = true }
                    }
                    Popover(quietly, { quietly = false }) {
                        MenuChoice(Wording.Inbox.dismissQuietly, false) { quietly = false; confirm = these to true }
                    }
                }
                Button(Wording.Common.cancel) { pickedAll = emptySet() }
            }
            }
            }
            val nothing = asks.isEmpty() && pending.isEmpty() && atWork.isEmpty() && UsageAlerts.all().isEmpty()
            val unmatched = !nothing && shownAsks.isEmpty() && running.isEmpty() && pending.none { wantedChat(it) } &&
                UsageAlerts.all().isEmpty() // (all of it filtered away: said, not a blank page)
            if (HomePrefs.inboxPictures.value) Gallery(shownAsks, query.isNotBlank(), Modifier.weight(1f).fillMaxWidth()) { h, id -> ask(h, id) }
            else if (nothing || unmatched) Box(Modifier.weight(1f).fillMaxWidth(),
                contentAlignment = Alignment.Center) {
                Text(if (nothing) Wording.Inbox.nothing else Wording.Find.noMatches, style = Type.body, color = c.dim,
                    textAlign = TextAlign.Center)
            } else {
                LazyColumn(Modifier.weight(1f).fillMaxWidth().navigationBarsPadding(),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(vertical = 10.dp)) {
                    val top = shownAsks.filter { Inbox.open(it.second) } // (what waits on you: no heading)
                    val unsent = shownAsks.filter { !Inbox.open(it.second) && Inbox.pending(it.second) } // (answered, not yet
                    val gone = shownAsks.filter { !Inbox.open(it.second) && !Inbox.pending(it.second) } // taken; then Dismissed)
                    items(top, key = { "a:" + Inbox.key(it.first, it.second.id) }) { (h, a) ->
                        val k = Inbox.key(h, a.id)
                        val canPick = k in waitingKeys && k !in sent
                        OnCard(skin, a) {
                            AskCard(h, a, picked = k in picked, picking = picked.isNotEmpty(),
                                pick = if (canPick) ({ pickedAll = if (k in picked) picked - k else picked + k }) else null) { ask(h, a.id.orEmpty()) }
                        }
                    }
                    if (unsent.isNotEmpty()) {
                        item(key = "h:unsent") { GroupHead(Wording.Inbox.commentPending) }
                        items(unsent, key = { "u:" + Inbox.key(it.first, it.second.id) }) { (h, a) ->
                            DoneCard(h, a) { ask(h, a.id.orEmpty()) }
                        }
                    }
                    if (gone.isNotEmpty()) {
                        item(key = "h:dismissed") {
                            GroupHead(Wording.Inbox.dismissed, folded = !HomePrefs.inboxOpen.value) {
                                HomePrefs.inboxOpen.value = !HomePrefs.inboxOpen.value
                                HomePrefs.save()
                            }
                        }
                        if (HomePrefs.inboxOpen.value) for ((n, day) in gone.groupBy { daysAgo(it.second.at?.toDouble() ?: 0.0) }.toSortedMap()) {
                            item(key = "h:day:$n") { GroupHead(dayLabel(n), small = true) } // (a heading for each day, as the sidebar's)
                            items(day, key = { "d:" + Inbox.key(it.first, it.second.id) }) { (h, a) ->
                                DoneCard(h, a) { ask(h, a.id.orEmpty()) }
                            }
                        }
                    }
                    fun folds(name: String) = "inbox:$name" in HomePrefs.collapsed // (Pending, Running: folded as
                    fun fold(name: String) {                                          //  left, #410)
                        if (!HomePrefs.collapsed.remove("inbox:$name")) HomePrefs.collapsed.add("inbox:$name")
                        HomePrefs.save()
                    }
                    val alerts = UsageAlerts.all()
                    if (alerts.isNotEmpty()) { // (subscriptions near a limit, each dismissed for every app: #543)
                        item(key = "h:warnings") { GroupHead(Wording.UsageAlerts.warnings) }
                        items(alerts, key = { "w:" + it.first + "/" + it.second.key + "/" + it.second.window }) { (h, a) -> UsageAlertRow(h, a) }
                    }
                    val pending = pending.filter { wantedChat(it) }
                    if (pending.isNotEmpty()) {
                        item(key = "h:pending") { GroupHead(Wording.Inbox.pendingRequests, folded = folds("pending")) { fold("pending") } }
                        if (!folds("pending")) items(pending, key = { "p:" + it.hostId + "/" + it.id }) { item ->
                            val first = item.s.asks?.firstOrNull()
                            Column(Modifier.padding(start = Gap.inside + 8.dp, end = Gap.inside)
                                .then(if (skin != null) Modifier.padding(vertical = 2.dp).panel(skin, "inboxRow", 14.dp, item.id.hashCode()) else Modifier)) { OnPanel(skin, "inboxRow") { // (its text where the cards' is)
                                ChatRow(item, first?.let { Wording.Asks.allowTool(tool =
                                    McpNames.permissionTitle(it.tool.orEmpty(), it.input).ifBlank { Wording.Asks.aTool }) }
                                    ?: if (item.s.cut != null) Wording.CutShort.line else null) {
                                        open(item.hostId, item.id)
                                }
                                val up = Mesh.conn(item.hostId)?.state == "up"
                                if (first != null && first.tool != "AskUserQuestion" && up)
                                    Row(Modifier.padding(start = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                        Button(Wording.Common.allow, suggested = true) {
                                            Mesh.answerListed(item.hostId, item.id, first, true)
                                        }
                                        Button(Wording.Common.deny, destructive = true) {
                                            Mesh.answerListed(item.hostId, item.id, first, false)
                                        }
                                    }
                                else if (first == null && item.s.cut != null && up) // (cut short: Continue, as Allow is)
                                    Row(Modifier.padding(start = 6.dp)) {
                                        Button(Wording.Common.`continue`, suggested = true) { Mesh.continueListed(item.hostId, item.id) }
                                    }
                            } }
                        }
                    }
                    if (running.isNotEmpty()) { // (its filter's at the top now, #471: no rows, no heading)
                        item(key = "h:running") { GroupHead(Wording.Signal.running, folded = folds("running")) { fold("running") } }
                        if (!folds("running")) items(running, key = { "r:" + it.hostId + "/" + it.id }) { item ->
                            Column(Modifier.padding(start = Gap.inside + 8.dp, end = Gap.inside)
                                .then(if (skin != null) Modifier.padding(vertical = 2.dp).panel(skin, "inboxRow", 14.dp, item.id.hashCode()) else Modifier)) { OnPanel(skin, "inboxRow") {
                                ChatRow(item, Mesh.label(item.hostId).ifBlank { null }, runningModel(item)) { open(item.hostId, item.id) }
                                if (item.s.state == "working") DoingLines(item.hostId, item.id, item.s.doing.orEmpty(),
                                    item.s.peeks?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty()) {
                                    open(item.hostId, item.id)
                                }
                                item.s.taskRuns.orEmpty().forEach { run -> TaskRunRow(run) { open(item.hostId, item.id) } }
                            } }
                        }
                    }
                }
            }
        }
        ViewerOverlay()
    }
    }
    }
}

/** The Inbox's Asks · Pictures, two halves of one rounded bar, the one shown pressed (inboxview's toggles). */
@Composable
private fun ViewSwitch(modifier: Modifier) {
    val c = LocalBaude.current
    Row(modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.10f))) {
        for ((label, pictures) in listOf(Wording.Inbox.viewAsks to false, Wording.Inbox.viewPictures to true)) {
            val on = HomePrefs.inboxPictures.value == pictures
            Box(Modifier.weight(1f).background(if (on) c.fg.copy(alpha = 0.18f) else Color.Transparent)
                .clickable { HomePrefs.inboxPictures.value = pictures; HomePrefs.save() }
                .padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                Text(label, style = Type.bold, color = c.fg)
            }
        }
    }
}

/** Every picture of an ask's latest version (inboxview.gallery_pictures): the ones its body and buttons show, then
 * the rest it lists. */
internal fun galleryPictures(v: Msg.InboxVersion): List<Triple<String, String, Msg.InboxPicture>> {
    val shown = previewed(v)
    val seen = shown.map { it.first }.toSet()
    return shown + v.pictures.orEmpty().filter { !it.name.isNullOrBlank() && it.name !in seen }.distinctBy { it.name }
        .map { Triple(it.name.orEmpty(), it.name.orEmpty(), it) }
}

/** The Inbox's Pictures (inboxview.Gallery, BaudeInternal#491): every picture in the asks shown, newest first, under a
 * heading for each day as the sidebar's, two to a row, each its ask's title and who asked and when under it. The
 * picture opens large; the words open the ask. */
@Composable
private fun Gallery(asks: List<Pair<String, Msg.InboxAsk>>, searched: Boolean, modifier: Modifier, open: (String, String) -> Unit) {
    val c = LocalBaude.current
    val tiles = asks.sortedByDescending { it.second.at?.toDouble() ?: 0.0 }.flatMap { (h, a) ->
        val v = a.versions?.lastOrNull()
        if (v == null) emptyList() else galleryPictures(v).map { Triple(h, a, it) }
    }
    if (tiles.isEmpty()) {
        Box(modifier, contentAlignment = Alignment.Center) {
            Text(if (searched) Wording.Find.noMatches else Wording.Inbox.noPictures, style = Type.body, color = c.dim,
                textAlign = TextAlign.Center)
        }
        return
    }
    LazyColumn(modifier.navigationBarsPadding(), contentPadding = androidx.compose.foundation.layout.PaddingValues(10.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        for ((n, day) in tiles.groupBy { daysAgo(it.second.at?.toDouble() ?: 0.0) }.toSortedMap()) {
            item(key = "g:day:$n") { Text(dayLabel(n), style = Type.bold, color = c.fg, modifier = Modifier.padding(top = 4.dp)) }
            items(day.chunked(2), key = { row -> "g:" + row.joinToString("|") { (h, a, p) -> Inbox.key(h, a.id) + "/" + p.first } }) { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    for ((h, a, p) in row) Box(Modifier.weight(1f)) { GalleryTile(h, a, p) { open(h, a.id.orEmpty()) } }
                    if (row.size == 1) Spacer(Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun GalleryTile(host: String, a: Msg.InboxAsk, p: Triple<String, String, Msg.InboxPicture>, open: () -> Unit) {
    val c = LocalBaude.current
    val (name, alt, _) = p
    val version = a.versions.orEmpty().size
    val k = "${Inbox.key(host, a.id)}/$version/$name"
    val got = askPicture(host, a.id.orEmpty(), version, name)
    val shape = RoundedCornerShape(10.dp)
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        val frame = Modifier.fillMaxWidth().aspectRatio(1.6f).clip(shape).background(c.raised)
            .border(1.dp, c.fg.copy(alpha = 0.12f), shape)
        if (got == null) Box(frame)
        else Box(frame) { ImageTouch("ask:$k") { AskMedia(got, alt, ContentScale.Crop, Modifier.fillMaxSize()) } }
        Column(Modifier.fillMaxWidth().clickable(onClick = open).padding(top = 4.dp)) {
            val v = a.versions?.lastOrNull()
            Text(v?.let { askTitle(it) } ?: Inbox.asker(host, a), style = Type.bold, color = c.fg, maxLines = 1,
                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            Text("${Inbox.asker(host, a)} · ${askWhen(a.at?.toDouble())}", style = Type.caption, color = c.dim, maxLines = 1,
                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
    }
}

/** An ask over a theme's scene: on a card of its skin's set (a postcard, or a short card; a blob's, a tint of it),
 * picked by its Bot (Skin.askCard), so a Bot's asks look alike; as it was without one. */
@Composable
private fun OnCard(skin: Skin?, a: Msg.InboxAsk, content: @Composable () -> Unit) {
    if (skin != null && skin.look("toolCard") == "blob") {
        Box(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 5.dp).coversScene()
            .liquid(skin, seed = 3, tint = skin.tintOf(skin.askKey(a))).padding(10.dp)) {
            OnPaper(skin.blobPaper.ink) { content() }
        }
        return
    }
    if (skin == null || skin.look("toolCard") != "postcard") { content(); return }
    val kind = skin.askCard(a)
    if (kind != "postcard") {
        val inset = when (kind) {
            "tag" -> PaddingValues(start = 30.dp, end = 10.dp, top = 10.dp, bottom = 10.dp)
            "letter" -> PaddingValues(start = 24.dp, end = 10.dp, top = 10.dp, bottom = 10.dp)
            "ticket" -> PaddingValues(start = 10.dp, end = 40.dp, top = 10.dp, bottom = 10.dp)
            "airmail" -> PaddingValues(14.dp)
            else -> PaddingValues(start = 14.dp, end = 10.dp, top = 10.dp, bottom = 10.dp)
        }
        val p = skin.paperOf(kind)
        Box(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 5.dp).padding(start = 4.dp, top = 6.dp, bottom = 6.dp)
            .cardPiece(skin, kind, top = true, bottom = true, seed = a.id.orEmpty().hashCode()).padding(inset)) {
            OnPaper(p.ink, p.paper) { content() }
        }
        return
    }
    Postcard(skin, Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 5.dp).padding(start = 4.dp, top = 6.dp, bottom = 6.dp)) {
        content()
    }
}

/** A chat's row as home draws it: a Bot's with its picture and name, another's its title; tag: what it asks. */
@Composable
private fun ChatRow(item: Item, tag: String?, model: String? = null, onClick: () -> Unit) {
    if (item.bot != null && !dead(item.hostId)) BotRow(item, false, tag, model, onClick)
    else SessionRow(item, emptySet(), false, tag, model, onClick)
}

/** A running chat's model's name, as Running's rows say it beside its host's (inboxview.running_said). */
private fun runningModel(item: Item): String? = modelName(item.s.model, models(item.hostId))?.ifBlank { null }

/** What a working chat in Running is doing, under its row (#492, inboxview.doing_row): its turn's latest tool calls
 * in plain words, the newest last and the older dimmed, a line each; at their right, small, what its tools look at
 * (peek: its browser's page, its terminal's last lines), fetched again every PEEK_S while it's shown; tapped, the chat. */
@Composable
private fun DoingLines(host: String, id: String, doing: List<org.json.JSONObject>, peeks: List<String>, onClick: () -> Unit) {
    if (doing.isEmpty() && peeks.isEmpty()) return
    LaunchedEffect(host, id, peeks.isEmpty()) { if (peeks.isEmpty()) Inbox.peeked.remove(Inbox.key(host, id)) } // (nothing now)
    val c = LocalBaude.current
    val k = Inbox.key(host, id)
    if (peeks.isNotEmpty()) LaunchedEffect(host, id) {
        while (true) {
            Mesh.ask(host, org.json.JSONObject().put("op", "peek").put("session", id)) { r ->
                if (r.optString("op") == "peek") Inbox.peeked[k] = r
            }
            kotlinx.coroutines.delay(PEEK_S * 1000L)
        }
    }
    val got = Inbox.peeked[k].takeIf { peeks.isNotEmpty() }
    val jpeg = got?.optJSONObject("browser")?.optString("jpeg")?.ifBlank { null }
    var page by remember(k) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    LaunchedEffect(jpeg, got) { // (the last page kept till the next one's decoded: never blank between; none: gone)
        if (got != null && jpeg == null) page = null
        jpeg?.let { runCatching { android.util.Base64.decode(it, android.util.Base64.DEFAULT) }.getOrNull() }
            ?.let { android.graphics.BitmapFactory.decodeByteArray(it, 0, it.size)?.asImageBitmap() }?.let { page = it }
    }
    val term = got?.optJSONArray("terminal")?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty()
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(start = 30.dp, end = 12.dp, bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            for ((i, d) in doing.withIndex())
                Text(d.optString("text"), style = Type.caption, color = if (i < doing.lastIndex) c.dim else c.fg, maxLines = 1,
                    overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
        page?.let {
            androidx.compose.foundation.Image(it, null, contentScale = androidx.compose.ui.layout.ContentScale.Crop,
                modifier = Modifier.size(72.dp, 45.dp).clip(RoundedCornerShape(6.dp)))
        }
        if (term.isNotEmpty())
            Text(term.takeLast(3).joinToString("\n"), style = Type.caption.copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                fontSize = 8.sp, lineHeight = 10.sp), color = c.fg, maxLines = 3, softWrap = false,
                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                modifier = Modifier.width(110.dp).height(45.dp).clip(RoundedCornerShape(6.dp))
                    .background(c.fg.copy(alpha = 0.06f)).padding(4.dp))
    }
}

private const val PEEK_S = 3 // (Running's pictures: fetched again this often, as inboxview's PEEK_S)

/** A Bot's task's run in Running, under the Bot's row: Task “name”, running; tapped, its Bot. */
@Composable
private fun TaskRunRow(run: org.json.JSONObject, onClick: () -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(start = 30.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Text(Wording.InboxReply.task(task = run.optString("name")), style = Type.body, color = c.fg, maxLines = 1,
            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        AgentStatus("running")
    }
}

/** A group's heading (Pending requests, Running), as home's sections' are; folded: Dismissed's, with the arrow home's
 * sections have, tapped to fold it (toggle); small: a day's under it. */
@Composable
internal fun GroupHead(text: String, folded: Boolean? = null, small: Boolean = false, toggle: () -> Unit = {}) {
    val c = LocalBaude.current
    val skin = LocalSkin.current?.takeIf { LocalOverScene.current } // (over a theme's scene: the skin's title, white)
    val style = Type.folder.copy(fontSize = Type.body.fontSize * 0.93f).let { if (skin != null) it.skinned(skin, 1.5f).overScene(skin) else it }
    Row(Modifier.fillMaxWidth().padding(top = if (small) 6.dp else 14.dp, bottom = 4.dp)
        .then(if (folded != null) Modifier.clickable(onClick = toggle) else Modifier),
        verticalAlignment = Alignment.CenterVertically) {
        Text(text, style = style, color = if (skin != null) style.color else c.fg, maxLines = 1,
            modifier = Modifier.alpha(if (skin != null) 1f else 0.6f).padding(start = Gap.inside + 14.dp)) // (where the cards' text starts)
        if (folded != null) Box(Modifier.size(24.dp).alpha(if (folded) 0.75f else 0.4f), contentAlignment = Alignment.Center) {
            Icon(if (folded) Adwaita.PanEnd else Adwaita.PanDown,
                if (folded) Wording.Common.expand else Wording.Common.collapse, tint = skin?.headerInk ?: c.fg, modifier = Modifier.size(16.dp.icon))
        }
    }
}

/** An ask in the Inbox: an inset card on the frame (Panel) as wide as the screen with the chat's gutters, its head
 * (title, when, the waiting dot; a stopped one's title struck through), then the ask as it's opened, its body cut a
 * few lines down. */
@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
internal fun AskCard(host: String, a: Msg.InboxAsk, picked: Boolean = false, picking: Boolean = false, pick: (() -> Unit)? = null,
                     open: () -> Unit) {
    val c = LocalBaude.current
    val stopped = a.status == "stopped"
    val v = a.versions?.lastOrNull() ?: return
    // (a tap on it anywhere opens it (its buttons and links their own: #675); a long-press picks it, several to
    // dismiss at once, and while some are picked a tap picks too (the desktop's Shift/⌘-click, BaudeInternal#665))
    Box(Modifier.padding(horizontal = Gap.inside, vertical = 5.dp)
        .then(if (picked) Modifier.border(2.dp, c.accentBg, RoundedCornerShape(Gap.cardRadius)) else Modifier)
        .clip(RoundedCornerShape(Gap.cardRadius))
        .combinedClickable(onClick = { if (picking && pick != null) pick() else open() }, onLongClick = pick)) { Panel {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FadedLine(askTitle(v), Type.bold.copy(textDecoration = if (stopped) androidx.compose.ui.text.style.TextDecoration.LineThrough else null),
                if (stopped) c.dim else c.fg, c.inside, Modifier.weight(1f)) // (its taps the card's: open, or pick)
            if (!stopped) { // (a stopped one's "Not answered" is on its from line: the phone's too narrow for it beside the title)
                Text(askWhen(a.at?.toDouble()), style = Type.caption, color = c.dim, maxLines = 1)
                StatusDot("", true)
            }
        }
        AskView(host, a, inList = true, under = c.inside, titled = true)
    } }
}

/** What an ask's called: its title, else its body's first line (its heading's marks off). */
fun askTitle(v: Msg.InboxVersion): String = v.title?.ifBlank { null }
    ?: v.body.orEmpty().lineSequence().map { it.trim().trimStart('#', ' ') }.firstOrNull { it.isNotEmpty() }.orEmpty()

/** Its body as shown under its title (a card's): its first heading left out where it says the title again
 * (inbox.under_title). */
fun underTitle(v: Msg.InboxVersion): String {
    val body = v.body.orEmpty()
    val m = Regex("^\\s*#{1,6}[ \t]+(.+?)[ \t#]*(?:\n|$)\\s*").find(body) ?: return body
    return if (m.groupValues[1].trim() == askTitle(v).trim()) body.substring(m.range.last + 1) else body
}

/** A line of text on one line, fading out into under where it's cut. */
@Composable
private fun FadedLine(text: String, style: androidx.compose.ui.text.TextStyle, color: Color, under: Color, modifier: Modifier) {
    var cut by remember(text) { mutableStateOf(false) }
    Text(foundIn(androidx.compose.ui.text.AnnotatedString(text)), style = style, color = color, maxLines = 1, softWrap = false, overflow = TextOverflow.Clip,
        onTextLayout = { cut = it.hasVisualOverflow }, modifier = modifier.drawWithContent {
            drawContent()
            if (cut) {
                val w = 28.dp.toPx().coerceAtMost(size.width)
                drawRect(Brush.horizontalGradient(listOf(under.copy(alpha = 0f), under), startX = size.width - w, endX = size.width),
                    topLeft = Offset(size.width - w, 0f), size = Size(w, size.height))
            }
        })
}

// ------------------------------------------------------------------------------------------------ an ask opened --

/** An ask opened (InboxAsk.page.json, its phone override): a screen of its own from the Inbox, titled with its task's
 * name, Back returns. The ask whole, and the composer at its foot writing to the asking task's Bot. One that stops
 * waiting while it's open (answered elsewhere): "This ask is no longer waiting", its buttons off. */
@Composable
fun AskScreen(host: String, id: String, back: () -> Unit) {
    val c = LocalBaude.current
    val now = Inbox.find(host, id)
    var last by remember { mutableStateOf(now) }
    if (now != null && now !== last) last = now
    val a = now ?: last
    DisposableEffect(host, id) { Inbox.shown = host to id; onDispose { } }
    // (over a theme's scene, as a chat is: the bar see-through, the ask on the skin's frosted pane, which paints no
    // ground of its own; as it was without one. The Inbox's list itself stays clear on the phone, the scene sharp)
    val skin = sceneSkin
    val clear = androidx.compose.ui.graphics.Color.Transparent
    val ground = if (skin != null) Modifier.paneGround(skin, c.inside) else Modifier.background(c.inside)
    AskPictures {
    CompositionLocalProvider(LocalOverScene provides (skin != null)) {
    Box(Modifier.fillMaxSize().background(if (skin != null) clear else c.frame)) {
        Column(Modifier.fillMaxSize().imePadding()) {
            Bar(a?.versions?.lastOrNull()?.let { askTitle(it) }?.ifBlank { null } // (its subject, BaudeInternal#493)
                ?: a?.let { Inbox.asker(host, it) }?.ifBlank { null } ?: Wording.Inbox.title,
                start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) })
            CompositionLocalProvider(LocalBaude provides if (skin != null) c.copy(frame = clear, inside = clear, window = clear) else c) {
            Column(Modifier.weight(1f).fillMaxWidth().then(ground)) {
                if (a == null) Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Text(Wording.Inbox.gone, style = Type.body, color = c.dim)
                } else {
                    Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState())
                        .padding(horizontal = Gap.chatH, vertical = 12.dp)) {
                        AskView(host, a, inList = false, under = c.inside, gone = now == null, answered = back) // (its
                        ThreadHistory(host, a)              // form and buttons under its body: only the box you write in
                    }                                       // stays; its thread folded at its foot)
                    val bot = (if (Inbox.chats(a)) Inbox.asker(host, a).ifBlank { null } else null) ?: a.bot?.ifBlank { null }
                        ?: Mesh.contact(host, a.session.orEmpty())?.name ?: Wording.Sidebar.bot
                    val draft = Inbox.draft(host, id)
                    val box = remember(host, id) { Inbox.box(host, id) } // (what's written, as its host keeps it too)
                    DisposableEffect(box) {
                        Inbox.showing = Inbox.key(host, id)
                        box.attached(Inbox.hostDraft(host, id))
                        onDispose {
                            box.flush() // (left: saved now)
                            if (Inbox.showing == Inbox.key(host, id)) Inbox.showing = null
                        }
                    }
                    val into = Inbox.incoming(host, id)
                    LaunchedEffect(box, draft.value) { if (into.value == null) box.typed(toMarkdown(draft.value)) }
                    val live = !Inbox.chats(a) || a.status != "stopped" // (stopped: shown only with what's written, not sent)
                    if (live || draft.value.isNotBlank()) Box(Modifier.navigationBarsPadding()) {
                        val files = remember(id) { androidx.compose.runtime.mutableStateListOf<Picked>() }
                        val ctx = androidx.compose.ui.platform.LocalContext.current
                        val pick = androidx.activity.compose.rememberLauncherForActivityResult(
                            androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments()) { uris ->
                            take(ctx, files, uris) // (images and PDFs with what's written, as a chat's box: #468)
                        }
                        AskBox("", compact = true, sendLabel = Wording.Inbox.sendTo(bot = bot), draft = draft, sendable = live,
                            incoming = into, files = files, pick = { pick.launch(arrayOf("image/*", "application/pdf")) }) { text ->
                            box.sentNow() // (a send of its own: its host's draft emptied, nothing from before it back)
                            val sent = files.toList()
                            files.clear() // (taken off at once: a second tap doesn't send them again; back if refused)
                            kotlin.concurrent.thread { // (read and encoded off the main thread, as a chat's send)
                                val say = Msg.InboxSay(ask = id, text = text).json()
                                fileBlocks(sent).takeIf { it.length() > 0 }?.let { say.put("attachments", it) }
                                Mesh.post { Mesh.ask(host, say) { r -> // (sent from the main thread, as before)
                                    refused(r)?.let { toast(it); files.addAll(0, sent) } ?: back() // (answered: closed as a button's)
                                } }
                            }
                        }
                    }
                }
            }
            }
        }
        ViewerOverlay()
    }
    }
    }
}

/** Why a request about an ask wasn't done, for a person (null: it was). */
private fun refused(r: JSONObject): String? = if (r.optString("op") == Op.ERROR) Msg.Error.from(r).said.orEmpty() else null

/** The ask's pictures where its body names them, and the large view for them (a tap; a long-press, their menu). */
@Composable
private fun AskPictures(content: @Composable () -> Unit) {
    val opener = { k: String -> openAskPicture(k) }
    CompositionLocalProvider(LocalImageOpener provides opener, LocalImageItem provides { k: String -> askItems(k).firstOrNull { it.key == k } }) {
        content()
    }
}

/** How wide an ask's picture of w by h is decoded, on a screen of these sides: the widest it's drawn with the phone
 * either way up, as wide as the text and no taller than TALLEST of the screen (its own width if that's less). */
internal fun askPictureWidth(w: Int, h: Int, screenW: Int, screenH: Int): Int {
    val short = minOf(screenW, screenH)
    val long = maxOf(screenW, screenH)
    fun at(across: Int, down: Int) = minOf(across.toFloat(), down * TALLEST * w / h)
    return kotlin.math.ceil(maxOf(at(short, long), at(long, short), minOf(short / 2f, w.toFloat()))).toInt().coerceIn(1, w)
}

/** An ask's picture as it's drawn: fetched once it's shown (null till it's come), kept while it's on screen, its
 * bitmap decoded again if it was let go meanwhile. */
@Composable
private fun askPicture(host: String, id: String, version: Int, name: String): AskPicture? {
    val k = "${Inbox.key(host, id)}/$version/$name"
    DisposableEffect(k) {
        Inbox.hold(k)
        onDispose { Inbox.release(k) }
    }
    LaunchedEffect(k) { Inbox.fetch(host, id, version, name) }
    val got = Inbox.pictures[k]
    if (got != null && !got.isVideo && got.bitmap == null) LaunchedEffect(got) {
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) { Inbox.decoded(got.bytes) }?.let { got.bitmap = it.asImageBitmap() }
    }
    return got
}

/** The pictures of the ask version a picture's key names ("ask:host/ask/version/name"), as the large view has them:
 * those its body shows, in its order, then its picture buttons', each named by its alt text or its button's label. */
private fun askItems(key: String): List<ViewItem> {
    val k = key.removePrefix("ask:")
    val version = k.substringBeforeLast("/")
    val ask = version.substringBeforeLast("/")
    val n = version.substringAfterLast("/").toIntOrNull() ?: 0
    val v = Inbox.asks.firstNotNullOfOrNull { (h, l) -> l.firstOrNull { Inbox.key(h, it.id) == ask } }?.versions?.getOrNull(n - 1)
    val named = LinkedHashMap<String, String>()
    if (v != null) {
        for (m in MD_IMAGE.findAll(v.body.orEmpty())) named.putIfAbsent(m.groupValues[2], m.groupValues[1].ifBlank { m.groupValues[2] })
        for (b in v.buttons.orEmpty()) b.picture?.ifBlank { null }?.let { named.putIfAbsent(it, b.label.orEmpty().ifBlank { it }) }
    }
    if (k.substringAfterLast("/") !in named) named[k.substringAfterLast("/")] = k.substringAfterLast("/")
    return named.mapNotNull { (name, title) ->
        Inbox.pictures["$version/$name"]?.let { ViewItem("ask:$version/$name", it.bytes, null, null, title, null, video = it.isVideo) }
    }
}

private val MD_IMAGE = Regex("!\\[([^\\]]*)\\]\\(([^)\\s]+)\\)")

private fun openAskPicture(key: String) {
    val items = askItems(key)
    Viewer.open(items, items.indexOfFirst { it.key == key }.coerceAtLeast(0), ImageSpots.rects[key])
}

/** The pictures an ask's version names, drawn where its body names them (MarkdownPictures): on a line of its own as
 * wide as the text, its height as its shape has it, rounded; alone in a table's cell, a small one; never a path. */
private class VersionPictures(val host: String, val id: String, val version: Int, val v: Msg.InboxVersion) : MarkdownPictures {
    fun meta(src: String) = v.pictures.orEmpty().firstOrNull { it.name == src }

    override fun cellWidth(src: String): Dp = meta(src)?.width?.toInt()?.let { minOf((it / 2).dp, CELL_MOST) } ?: CELL_MOST

    @Composable override fun Line(alt: String, src: String) {
        BoxWithConstraints(Modifier.fillMaxWidth()) { Picture(alt, src, maxWidth, Tokens.Markdown.imageRadius) }
    }

    @Composable override fun Cell(alt: String, src: String) = Picture(alt, src, cellWidth(src), 4.dp)

    @Composable fun Picture(alt: String, src: String, width: Dp, radius: Dp) {
        val c = LocalBaude.current
        val k = "${Inbox.key(host, id)}/$version/$src"
        val got = askPicture(host, id, version, src)
        val m = meta(src)
        val ratio = askMediaRatio(got, m, 0.5f)
        if (Inbox.failed[k] == true || (m == null && got == null)) {
            Text(Wording.Inbox.noPicture, style = Type.caption, color = c.dim, // (tapped: asked for again)
                modifier = if (m != null) Modifier.clickable { Inbox.retry(host, id, version, src) } else Modifier)
            return
        }
        val shape = RoundedCornerShape(radius)
        val most = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * TALLEST).dp // (never the
        val tall = minOf(width * ratio, most)                     // screen's height for being as wide as the text: a
        val box = Modifier.width(tall / ratio).height(tall).clip(shape) // tall one narrower, its shape kept)
        when {
            got == null -> Box(box.background(c.raised))
            got.isVideo -> ImageTouch("ask:$k") { AskMedia(got, alt.ifBlank { Wording.Inbox.picture }, ContentScale.Fit, box.background(c.raised)) }
            else -> ImageTouch("ask:$k") {
                AskMedia(got, alt.ifBlank { Wording.Inbox.picture }, ContentScale.FillBounds, box)
            }
        }
    }
}

/** Play an ask's MP4 silently on a loop, animate a GIF on API 28+, or draw a still picture (inboxview.py's show_media). */
@Composable
private fun AskMedia(pic: AskPicture, alt: String, contentScale: ContentScale, modifier: Modifier) {
    if (pic.isVideo) {
        AskVideo(pic.bytes, alt, modifier, crop = contentScale == ContentScale.Crop)
        return
    }
    if (pic.isGif && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        val drawable = remember(pic) {
            try {
                ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(pic.bytes)))
            } catch (_: Throwable) {
                null
            }
        }
        if (drawable is AnimatedImageDrawable) {
            drawable.repeatCount = AnimatedImageDrawable.REPEAT_INFINITE
            DisposableEffect(drawable) {
                drawable.start()
                onDispose { drawable.stop() }
            }
            AndroidView(
                factory = { ctx ->
                    ImageView(ctx).apply {
                        scaleType = if (contentScale == ContentScale.FillBounds) ImageView.ScaleType.FIT_XY else ImageView.ScaleType.FIT_CENTER
                        contentDescription = alt
                        setImageDrawable(drawable)
                    }
                },
                update = { iv ->
                    iv.scaleType = if (contentScale == ContentScale.FillBounds) ImageView.ScaleType.FIT_XY else ImageView.ScaleType.FIT_CENTER
                    iv.contentDescription = alt
                    if (iv.drawable !== drawable) iv.setImageDrawable(drawable)
                    if (!drawable.isRunning) drawable.start()
                },
                modifier = modifier,
            )
            return
        }
    }
    pic.bitmap?.let { Image(it, alt, contentScale = contentScale, modifier = modifier) }
}

/** Silent, autoplaying, looping MP4 clip on a TextureView so Compose clipping (rounded corners, Cut, scrolling) works;
 * fitted in its box, or filling it (crop); its first frame under it till it plays. */
@Composable
internal fun AskVideo(bytes: ByteArray, alt: String, modifier: Modifier, crop: Boolean = false) {
    val ctx = LocalContext.current
    val file = remember(bytes) {
        try { askVideoFile(ctx.cacheDir, bytes) } catch (_: Throwable) { null }
    } ?: return
    val poster by androidx.compose.runtime.produceState<ImageBitmap?>(null, file) {
        value = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            try {
                android.media.MediaMetadataRetriever().run {
                    try { setDataSource(file.path); getFrameAtTime(0)?.asImageBitmap() } finally { release() }
                }
            } catch (_: Throwable) { null }
        }
    }
    val holder = remember(file) {
        object {
            var player: MediaPlayer? = null
            var surface: Surface? = null
            var videoW = 0
            var videoH = 0
            fun applyTransform(view: TextureView) {
                val (sx, sy) = (if (crop) ::coverVideoScale else ::fitVideoScale)(view.width, view.height, videoW, videoH)
                val m = Matrix()
                m.setScale(sx, sy, view.width / 2f, view.height / 2f)
                view.setTransform(m)
            }
            fun release() {
                player?.let { try { it.stop() } catch (_: Throwable) {}; try { it.release() } catch (_: Throwable) {} }
                player = null
                surface?.let { try { it.release() } catch (_: Throwable) {} }
                surface = null
            }
            fun start(view: TextureView, st: SurfaceTexture) {
                release()
                val s = Surface(st)
                surface = s
                val mp = MediaPlayer()
                player = mp
                try {
                    mp.setDataSource(file.path)
                    mp.setSurface(s)
                    mp.isLooping = true
                    mp.setVolume(0f, 0f)
                    mp.setOnVideoSizeChangedListener { _, w, h ->
                        videoW = w; videoH = h
                        applyTransform(view)
                    }
                    mp.setOnPreparedListener { p ->
                        p.isLooping = true
                        p.setVolume(0f, 0f)
                        p.start()
                    }
                    mp.setOnErrorListener { _, _, _ -> true }
                    mp.prepareAsync()
                } catch (_: Throwable) {
                    release()
                }
            }
        }
    }
    DisposableEffect(holder) {
        onDispose { holder.release() }
    }
    key(file) { Box(modifier) {
        poster?.let { Image(it, null, contentScale = if (crop) ContentScale.Crop else ContentScale.Fit, modifier = Modifier.fillMaxSize()) }
        AndroidView(
            factory = { c ->
                TextureView(c).apply {
                    isOpaque = false
                    contentDescription = alt
                    surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                        override fun onSurfaceTextureAvailable(st: SurfaceTexture, w: Int, h: Int) { holder.start(this@apply, st) }
                        override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, w: Int, h: Int) { holder.applyTransform(this@apply) }
                        override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean { holder.release(); return true }
                        override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
                    }
                }
            },
            update = { tv ->
                tv.contentDescription = alt
                if (holder.player == null && tv.isAvailable) tv.surfaceTexture?.let { holder.start(tv, it) }
            },
            modifier = Modifier.fillMaxSize(),
        )
    } }
}

private val CELL_MOST = 80.dp
private val CUT_AT = 160.dp

/** An ask as it's drawn, in the Inbox's list (inList: its body cut a few lines down) and opened: who it's from and ⋮,
 * its Markdown with its pictures, a model's answer, its form and its buttons with Route to…. gone: it's stopped
 * waiting while it's open; answered: a button of it pressed here, and taken. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AskView(host: String, a: Msg.InboxAsk, inList: Boolean, under: Color, gone: Boolean = false, answered: () -> Unit = {},
                    actions: Boolean = true, sender: Boolean = true, titled: Boolean = false, preview: Boolean = inList,
                    textEnd: ((String, androidx.compose.ui.layout.LayoutCoordinates) -> Unit)? = null) {
    val c = LocalBaude.current
    val id = a.id.orEmpty()
    val all = a.versions.orEmpty()
    if (all.isEmpty()) return
    val k = Inbox.key(host, id)
    val at = (Inbox.versions[k] ?: all.lastIndex).coerceIn(0, all.lastIndex)
    val v = all[at]
    val stopped = a.status == "stopped"
    val pictures = remember(k, at, v) { VersionPictures(host, id, at + 1, v) }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (sender) FromRow(host, a, all, at) // (none in the chat that asked: #397)
        val shown = if (titled) underTitle(v) else v.body.orEmpty() // (under a card's title: not said twice)
        val body = if (stopped && shown == v.body.orEmpty()) strikeFirstHeading(shown) else shown
        fun ends(key: String) = textEnd?.let { told -> Modifier.onGloballyPositioned { told(key, it) } }
            ?: Modifier // (where its text ends, and its pictures: AskInChat's to cut only for those, #396)
        val previews = if (preview) remember(v) { previewed(v) } else emptyList()
        var opened by remember(k) { mutableStateOf(false) } // (cut, with pictures, Show more pressed: all of it shown)
        val tasting = previews.isNotEmpty() && !opened // (its text, then a taste of its pictures by Show more)
        CompositionLocalProvider(LocalMarkdownPictures provides pictures) {
            Box(Modifier.alpha(if (stopped) 0.55f else 1f).then(ends("body"))) {
                if (previews.isEmpty()) Cut(inList, under) { MarkdownView(body, under = under) }
                else Cut(tasting, under, toggle = false) {
                    MarkdownView(if (tasting) withoutPictures(body, v) else body, under = under)
                }
            }
        }
        if (tasting) Previews(host, id, at + 1, previews, numbered(v)) { opened = true }
        else if (previews.isNotEmpty()) ShowMore(Wording.Inbox.showLess) { opened = false }
        if (gone) Text(Wording.Inbox.gone, style = Type.body, color = c.dim)
        val since = all.last().at?.toDouble() ?: 0.0 // (what you wrote to this version: the rest's in its thread)
        for ((i, cm) in a.comments.orEmpty().filter { it.optDouble("at", 0.0) >= since }.withIndex())
            Box(ends("comment$i")) { Comment(host, id, cm) }
        if (actions) AskActions(host, a, gone, answered, ends("pictures"), tasting)
    }
}

/** An ask's proposal, form and buttons (and Route to): under its body, or, on its own screen, pinned under the body
 * as it scrolls (#640). */
@Composable
internal fun AskActions(host: String, a: Msg.InboxAsk, gone: Boolean = false, answered: () -> Unit = {},
                        picturesEnd: Modifier = Modifier, tasting: Boolean = false) {
    val c = LocalBaude.current
    val id = a.id.orEmpty()
    val all = a.versions.orEmpty()
    if (all.isEmpty()) return
    val k = Inbox.key(host, id)
    val at = (Inbox.versions[k] ?: all.lastIndex).coerceIn(0, all.lastIndex)
    val v = all[at]
    val latest = at == all.lastIndex
    val stopped = a.status == "stopped"
    val live = a.status == "waiting" && !gone && latest
    val values = Inbox.form(host, a, all.last())
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        a.proposal?.takeIf { live || it.status == "answering" && !stopped }?.let { Proposal(host, id, it, v) }
        if (!v.form.isNullOrEmpty()) TaskFormRows(v.form, values, enabled = live, suffixNumber = true)
        val suggested = a.proposal?.takeIf { it.status == "ready" }?.button?.toInt()
        val press = { i: Int ->
            Mesh.ask(host, Msg.InboxPress(ask = id, button = i, version = v.n, values = Inbox.sent(v, values)).json()) { r ->
                refused(r)?.let(::toast) ?: answered()
            }
        }
        val (withPictures, plain) = v.buttons.orEmpty().withIndex() // (tasting: its picture buttons plain, with the rest)
            .partition { !tasting && !it.value.picture.isNullOrBlank() }
        if (withPictures.isNotEmpty()) BoxWithConstraints(Modifier.fillMaxWidth().then(picturesEnd)) {
            val cols = ((maxWidth + PICTURE_GAP) / (PICTURE_BUTTON + PICTURE_GAP)).toInt().coerceIn(1, PICTURE_ROW)
            val cell = (maxWidth - PICTURE_GAP * (cols - 1)) / cols
            Column(verticalArrangement = Arrangement.spacedBy(PICTURE_GAP)) {
                for (row in withPictures.chunked(cols)) Row(horizontalArrangement = Arrangement.spacedBy(PICTURE_GAP)) {
                    for ((i, b) in row) PictureButton(host, id, at + 1, v, b, enabled = live, suggested = live && suggested == i,
                        modifier = Modifier.width(cell)) { press(i) }
                }
            }
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp),
            itemVerticalAlignment = Alignment.CenterVertically) {
            val numbers = numbered(v)
            for ((i, b) in plain) AskButton(b, enabled = live, suggested = live && suggested == i,
                number = b.picture?.let { numbers[it] }) { press(i) }
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    DismissButton(host, id, live, answered)
                    RouteTo(host, a, enabled = live)
                }
            }
        }
    }
}

/** Dismiss (unanswered, out of the top: its asker told it may raise it again) and its ▾: Dismiss Without Telling (its
 * asker never told), as the desktop's split button. */
@Composable
private fun DismissButton(host: String, id: String, live: Boolean, answered: () -> Unit) {
    val c = LocalBaude.current
    var open by remember { mutableStateOf(false) }
    fun dismiss(quiet: Boolean) = Mesh.ask(host, JSONObject().put("op", "inbox_dismiss").put("ask", id)
        .apply { if (quiet) put("quiet", true) }) { r -> refused(r)?.let(::toast) ?: answered() }
    Box {
        Row(Modifier.alpha(if (live) 1f else 0.4f), verticalAlignment = Alignment.CenterVertically) {
            Text(Wording.CodeApart.dismiss, style = Type.bold, color = c.fg, modifier = Modifier.clip(RoundedCornerShape(6.dp))
                .clickable(enabled = live) { dismiss(false) }.padding(start = 8.dp, end = 4.dp, top = 8.dp, bottom = 8.dp))
            Box(Modifier.clip(RoundedCornerShape(6.dp)).clickable(enabled = live) { open = true }.padding(4.dp)) {
                Icon(Adwaita.PanDown, Wording.Inbox.dismissQuietly, tint = c.fg, modifier = Modifier.size(16.dp.icon))
            }
        }
        Popover(open, { open = false }) {
            MenuChoice(Wording.Inbox.dismissQuietly, false) { open = false; dismiss(true) }
        }
    }
}

/** The body's first heading struck through (a stopped ask's). */
private fun strikeFirstHeading(md: String): String {
    val lines = md.split("\n").toMutableList()
    val i = lines.indexOfFirst { Regex("^#{1,6}\\s+\\S").containsMatchIn(it) }
    if (i >= 0) lines[i] = Regex("^(#{1,6}\\s+)(.*?)\\s*$").replace(lines[i]) { m -> "${m.groupValues[1]}~~${m.groupValues[2]}~~" }
    return lines.joinToString("\n")
}

/** Who it's from: the asking Bot's picture, "from Task “<task>” on <host>" (a chat's own: "from <chat> on <host>", a
 * picture only if it's a Bot's) (dim, small); at its end, a stopped ask's "Not answered — the task stopped" (a chat's:
 * "Not answered — the chat was archived or deleted") or "Sent to <Bot>", then ⋮: History (each
 * version and when it came, the one shown ticked) and, on a stopped ask, Remove. */
@Composable
private fun FromRow(host: String, a: Msg.InboxAsk, all: List<Msg.InboxVersion>, at: Int) {
    val c = LocalBaude.current
    val contact = Mesh.contact(host, a.session.orEmpty())
    LaunchedEffect(contact?.pictureKey) { contact?.let { Mesh.picture(it) } }
    val name = a.bot?.ifBlank { null } ?: contact?.name ?: Inbox.asker(host, a).ifBlank { null } ?: Wording.Sidebar.bot
    var menu by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (!Inbox.chats(a) || !a.bot.isNullOrBlank()) Avatar(name, contact?.let { Mesh.pictures[it.pictureKey] }, size = 20.dp.icon)
        val end = when {
            a.status == "stopped" -> if (Inbox.chats(a)) Wording.Inbox.chatStopped else Wording.Inbox.notAnswered
            a.sentToName != null -> Wording.Inbox.sentTo(bot = a.sentToName)
            else -> null
        }
        // (what's at its end follows it on the line, wrapping under it where the phone's too narrow for both)
        // (who: its face says it's from them; then where: inboxview.from_line)
        val who = if (Inbox.chats(a)) Inbox.asker(host, a) else Wording.InboxReply.task(task = a.taskName.orEmpty())
        Text(Wording.Senders.on(who = who, where = Mesh.label(host)) + (end?.let { " · $it" } ?: ""),
            style = Type.caption, color = c.dim, maxLines = 3, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f).clickable(enabled = !a.session.isNullOrBlank()) { // (the asking chat, a
                Inbox.openChat?.invoke(host, a.session.orEmpty()) })                         // task's Bot: #625)
        if (a.status == "stopped") Box { // (its one item, Remove: its versions are its thread's, at its foot)
            IconButton(Adwaita.ViewMore, Wording.Inbox.more, side = 28.dp) { menu = true }
            Popover(menu, { menu = false }, ticks = Ticks.END) {
                if (a.status == "stopped") { // (its versions: its thread, at its foot, not a menu)
                    MenuChoice(Wording.Common.remove, false) {
                        menu = false
                        Mesh.ask(host, Msg.InboxRemove(ask = a.id).json()) { r -> refused(r)?.let(::toast) }
                    }
                }
            }
        }
    }
}

/** content cut CUT_AT down (cut: while it's taller) with a fade into under, "Show more" under it to show it whole
 * ("Show less" then); not cut, it's drawn whole. */
@Composable
private fun Cut(cut: Boolean, under: Color, toggle: Boolean = true, content: @Composable () -> Unit) {
    var tall by remember { mutableStateOf(false) }
    var whole by remember { mutableStateOf(false) }
    val c = LocalBaude.current
    val folded = cut && tall && !whole
    Column {
        Layout(content, Modifier.clipToBounds().drawWithContent {
            drawContent()
            if (folded) {
                val h = 48.dp.toPx().coerceAtMost(size.height)
                drawRect(Brush.verticalGradient(listOf(under.copy(alpha = 0f), under), startY = size.height - h, endY = size.height),
                    topLeft = Offset(0f, size.height - h), size = Size(size.width, h))
            }
        }) { ms, k ->
            val ps = ms.map { it.measure(k.copy(minHeight = 0, maxHeight = Constraints.Infinity)) }
            val h = ps.maxOfOrNull { it.height } ?: 0
            val most = CUT_AT.roundToPx()
            if (cut && (h > most) != tall) tall = h > most
            val shown = if (cut && h > most && !whole) most else h
            layout(ps.maxOfOrNull { it.width } ?: 0, shown) { ps.forEach { it.place(0, 0) } }
        }
        if (cut && tall && toggle) ShowMore(if (whole) Wording.Inbox.showLess else Wording.Git.showMore, Modifier.padding(top = 4.dp)) {
            whole = !whole
        }
    }
}

/** Show more (or less): bold, flat. */
@Composable
private fun ShowMore(label: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val c = LocalBaude.current
    Text(label, style = Type.bold, color = c.fg, maxLines = 1, modifier = modifier.clip(RoundedCornerShape(6.dp))
        .clickable(onClick = onClick).padding(horizontal = 8.dp, vertical = 6.dp))
}

private val PREVIEW_TALL = 72.dp // (a cut ask's pictures, a taste of them in a row by its Show more: this tall)
private const val PREVIEWS = 3 // (that many of them at most: PREVIEWS_PORTRAIT where they're all portrait)
private const val PREVIEWS_PORTRAIT = 4
private const val PREVIEW_LEAST = 0.6f // (a preview as wide as its picture's shape has it, cropped to these widths
private const val PREVIEW_MOST = 1.6f  // to height)
private val ANY_IMAGE = Regex("!\\[([^\\]]*)\\]\\(([^)\\s]+)\\)")

/** A version's pictures, as a cut ask previews them (inboxview.previewed): (name, alt, its listing) of each in its
 * body, then of its picture buttons', in the order they come, each once. */
internal fun previewed(v: Msg.InboxVersion): List<Triple<String, String, Msg.InboxPicture>> {
    val listed = v.pictures.orEmpty().associateBy { it.name.orEmpty() }
    val named = ANY_IMAGE.findAll(v.body.orEmpty()).map { it.groupValues[2] to it.groupValues[1] }.toList() +
        v.buttons.orEmpty().mapNotNull { b -> b.picture?.ifBlank { null }?.let { it to b.label.orEmpty() } }
    return named.filter { it.first in listed }.distinctBy { it.first }
        .map { (name, alt) -> Triple(name, alt.ifBlank { name }, listed.getValue(name)) }
}

/** {picture: its number} for a version's picture buttons, 1, 2, 3 as they come (inboxview.numbered): what ties a
 * preview to its plain button while the ask's cut. */
internal fun numbered(v: Msg.InboxVersion): Map<String, Int> =
    v.buttons.orEmpty().mapNotNull { it.picture?.ifBlank { null } }.withIndex().associate { (i, p) -> p to i + 1 }

/** A picture button's number, a small dark circle (on its preview, and on its plain button while the ask's cut). */
@Composable
private fun NumberBadge(n: Int, modifier: Modifier = Modifier) {
    Box(modifier.size(20.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.6f)), contentAlignment = Alignment.Center) {
        Text(n.toString(), style = Type.caption.copy(fontWeight = Tokens.Font.bold), color = Color.White)
    }
}

/** An ask's Markdown with its pictures taken out (a table's cell of one left empty). */
private fun withoutPictures(md: String, v: Msg.InboxVersion): String {
    val listed = v.pictures.orEmpty().mapNotNull { it.name }.toSet()
    return ANY_IMAGE.replace(md) { m -> if (m.groupValues[2] in listed) "" else m.value }
}

/** A cut ask's pictures, a taste (inboxview.Previews): PREVIEWS of them at most (PREVIEWS_PORTRAIT if those are all
 * portrait), each PREVIEW_TALL tall and as wide as its shape (cropped to PREVIEW_LEAST..PREVIEW_MOST), "+n" on the
 * last where there are more; a tap opens it in the large view. Then Show more, at the row's end; narrower than all
 * that, the pictures narrowed alike, cropped. */
@Composable
private fun Previews(host: String, id: String, version: Int, previews: List<Triple<String, String, Msg.InboxPicture>>,
                     numbers: Map<String, Int> = emptyMap(), more: (() -> Unit)? = null) {
    val c = LocalBaude.current
    val portrait = previews.size >= PREVIEWS_PORTRAIT &&
        previews.take(PREVIEWS_PORTRAIT).all { (it.third.height?.toFloat() ?: 0f) > (it.third.width?.toFloat() ?: 0f) }
    val shown = previews.take(if (portrait) PREVIEWS_PORTRAIT else PREVIEWS)
    val shape = RoundedCornerShape(10.dp)
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for ((i, p) in shown.withIndex()) {
            val (name, alt, m) = p
            val k = "${Inbox.key(host, id)}/$version/$name"
            val got = askPicture(host, id, version, name)
            val ratio = (1f / askMediaRatio(got?.takeIf { it.isVideo }, m, 0.75f)).coerceIn(PREVIEW_LEAST, PREVIEW_MOST)
            val frame = Modifier.weight(ratio, fill = false).width(PREVIEW_TALL * ratio).height(PREVIEW_TALL).clip(shape)
                .background(c.raised).border(1.dp, c.fg.copy(alpha = 0.12f), shape)
            val rest = previews.size - shown.size
            @Composable fun inside() {
                if (got != null) AskMedia(got, alt, ContentScale.Crop, Modifier.fillMaxSize())
                numbers[name]?.let { NumberBadge(it, Modifier.padding(5.dp)) }
                if (i == shown.lastIndex && rest > 0) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.5f)),
                    contentAlignment = Alignment.Center) { Text(Wording.Git.added(n = rest), style = Type.bold, color = Color.White) }
            }
            if (got == null) Box(frame) { inside() }
            else Box(frame) { ImageTouch("ask:$k") { Box(Modifier.fillMaxSize()) { inside() } } }
        }
        if (more != null) ShowMore(Wording.Git.showMore, onClick = more)
    }
}

/** A button's colours: (fill, text) by its style; yellow's text dark. */
@Composable
private fun buttonColours(style: String?): Pair<Color, Color> {
    val c = LocalBaude.current
    return when (style) {
        "primary" -> LocalSkin.current?.primary?.colours(c) ?: (c.accentBg to c.accentFg) // (a skin's buttons.primary)
        "blue" -> Tokens.Accent.blue to Color.White
        "teal" -> Tokens.Accent.teal to Color.White
        "green" -> Tokens.Accent.green to Color.White
        "yellow" -> Tokens.Accent.yellow to Color(0xCC000000)
        "orange" -> Tokens.Accent.orange to Color.White
        "red" -> Tokens.Accent.red to Color.White
        "pink" -> Tokens.Accent.pink to Color.White
        "purple" -> Tokens.Accent.purple to Color.White
        "slate" -> Tokens.Accent.slate to Color.White
        else -> c.fg.copy(alpha = 0.10f) to c.fg
    }
}

/** One of the ask's buttons, sized to its label (wide: as wide as what it's in): its style's colours; suggested (a
 * model would press it), ringed in the accent. */
@Composable
private fun AskButton(b: Msg.InboxButton, enabled: Boolean, suggested: Boolean, wide: Boolean = false, number: Int? = null,
                      onClick: () -> Unit) {
    val c = LocalBaude.current
    val (fill, text) = buttonColours(b.style)
    val shape = RoundedCornerShape(Gap.controlRadius)
    val ring = if (suggested) Modifier.border(2.dp, c.accent, RoundedCornerShape(10.dp)).padding(3.dp) else Modifier
    val width = if (wide) Modifier.fillMaxWidth() else Modifier
    Box(width.then(ring).alpha(if (enabled) 1f else 0.4f)) {
        Box(width.clip(shape).background(fill)
            .clickable(enabled = enabled, onClick = onClick).padding(horizontal = 14.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                number?.let { NumberBadge(it) } // (a picture button's, plain while its ask's cut: its preview's number)
                Text(b.label.orEmpty(), style = Type.bold, color = text, textAlign = TextAlign.Center)
            }
        }
    }
}

/** A picture button, as wide as it's given: its picture (a tap opens it in the large view, with the ask's other
 * pictures either side; a magnifier in its corner says so) over the button with its label, which presses it. */
@Composable
private fun PictureButton(host: String, id: String, version: Int, v: Msg.InboxVersion, b: Msg.InboxButton, enabled: Boolean,
                          suggested: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val c = LocalBaude.current
    val pic = b.picture.orEmpty()
    val k = "${Inbox.key(host, id)}/$version/$pic"
    val got = askPicture(host, id, version, pic)
    val m = v.pictures.orEmpty().firstOrNull { it.name == pic }
    val ratio = askMediaRatio(got, m, 1f).coerceIn(0.2f, PICTURE_TALL)
    val frameShape = RoundedCornerShape(12.dp)
    val alt = b.label.orEmpty().ifBlank { Wording.Inbox.picture }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        val frame = Modifier.fillMaxWidth().aspectRatio(1f / ratio).clip(frameShape).background(c.raised)
            .border(1.dp, c.fg.copy(alpha = 0.12f), frameShape)
        when {
            got == null -> Box(frame)
            else -> ImageTouch("ask:$k") {
                Box(frame) {
                    AskMedia(got, alt, ContentScale.Fit, Modifier.fillMaxSize())
                    Box(Modifier.align(Alignment.TopEnd).padding(6.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.55f))
                        .padding(4.dp)) {
                        Icon(Adwaita.SystemSearch, null, tint = Color.White, modifier = Modifier.size(14.dp))
                    }
                }
            }
        }
        AskButton(b, enabled = enabled, suggested = suggested, wide = true, onClick = onClick)
    }
}

private val PICTURE_BUTTON = 150.dp // (a picture button, at least, wide: as many to a row as fit, PICTURE_ROW at most)
private const val PICTURE_ROW = 2
private val PICTURE_GAP = 10.dp
private const val PICTURE_TALL = 1.25f // (a picture button's picture, at most, this many times as tall as it's wide)

/** Forward… (BaudeInternal#436, as Baude's): a flat menu button; its popover every Bot in the mesh (its picture, its
 * name, its host after it), narrowed as it's searched, a message to go with it, and Forward. A Bot on the ask's host
 * is sent it by that host; one on another, by the phone: the ask's host told it's sent to that Bot (and what to tell it,
 * back), then that Bot's chat sent it. */
@Composable
private fun RouteTo(host: String, a: Msg.InboxAsk, enabled: Boolean) {
    val c = LocalBaude.current
    var open by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var note by remember { mutableStateOf("") }
    var picked by remember { mutableStateOf<Contact?>(null) }
    Box {
        Row(Modifier.clip(RoundedCornerShape(6.dp)).alpha(if (enabled) 1f else 0.4f)
            .tip(Wording.Inbox.forwardTip) { if (enabled) open = true }.padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(Wording.Inbox.forwardMenu, style = Type.bold, color = c.fg, maxLines = 1)
            Icon(Adwaita.PanDown, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        }
        Popover(open, { open = false }) {
            fun forward(b: Contact) {
                val here = b.hostId == host
                val botHost = if (here) null else Mesh.hostIdOf(b.hostId) ?: return toast(Wording.Inbox.forwardHostUnknown(
                    bot = b.name, host = Mesh.label(b.hostId)))
                open = false
                val msg = Msg.InboxRoute(ask = a.id, bot = b.id, note = note.trim().ifBlank { null },
                    botHost = botHost, botName = if (here) null else b.name).json()
                query = ""; note = ""; picked = null // (the next one begun afresh)
                Mesh.ask(host, msg) { r ->
                    refused(r)?.let(::toast) ?: r.optString("deliver").ifBlank { null }?.let { text ->
                        Mesh.ask(b.hostId, org.json.JSONObject().put("op", "input").put("session", b.id).put("msg",
                            org.json.JSONObject().put("type", "user").put("uuid", java.util.UUID.randomUUID().toString())
                                .put("message", org.json.JSONObject().put("role", "user").put("content", text)))) { r2 ->
                            refused(r2)?.let { why -> toast(Wording.Inbox.forwardFailed(bot = b.name, host = Mesh.label(b.hostId), why = why)) }
                        }
                    }
                }
            }
            Column(Modifier.padding(8.dp).width(300.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                SearchField(query, { query = it }, Wording.Inbox.searchBots, Modifier.fillMaxWidth())
                val q = query.trim().lowercase()
                val bots = Mesh.contacts.filter { q.isEmpty() || q in "${it.name} ${Mesh.label(it.hostId)}".lowercase() }
                    .sortedBy { it.name.lowercase() }
                Column(Modifier.heightIn(max = 280.dp).verticalScroll(rememberScrollState())) {
                    for (b in bots) MenuLine(onClick = { picked = b }) {
                        LaunchedEffect(b.pictureKey) { Mesh.picture(b) }
                        Avatar(b.name, Mesh.pictures[b.pictureKey], size = 20.dp.icon)
                        Text(b.name, style = Type.body, color = if (picked == b) c.accent else c.fg, maxLines = 1,
                            overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        Text(Mesh.label(b.hostId), style = Type.caption, color = c.dim, maxLines = 1)
                    }
                }
                NameField(note, { note = it }, Wording.Inbox.forwardNoteHint, onDone = { picked?.let(::forward) }, focus = false)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    Button(Wording.Browser.forward, suggested = true, enabled = picked != null) { picked?.let(::forward) }
                }
            }
        }
    }
}

/** A model's answer over the buttons: while it's asked, "<model> is answering…" with a spinner; ready, "<model> would
 * press “<button>”" (bold) and its reason, with Dismiss; failed, "<model> couldn't answer: <why>", with Dismiss. */
@Composable
private fun Proposal(host: String, id: String, p: Msg.InboxProposal, v: Msg.InboxVersion) {
    val c = LocalBaude.current
    val name = p.name?.ifBlank { null } ?: p.model.orEmpty()
    fun dismiss() = Mesh.ask(host, Msg.InboxRoute(ask = id).json()) { r -> refused(r)?.let(::toast) }
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.quiet).padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp)) {
        when (p.status) {
            "answering" -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CircularProgressIndicator(Modifier.size(16.dp), color = c.fg.copy(alpha = 0.55f), strokeWidth = 2.dp)
                Text(Wording.Inbox.modelAnswering(model = name), style = Type.body, color = c.fg)
            }
            "ready" -> {
                val label = p.button?.toInt()?.let { v.buttons.orEmpty().getOrNull(it)?.label }.orEmpty()
                Text(Wording.Inbox.modelWouldPress(model = name, button = label), style = Type.bold, color = c.fg)
                p.text?.ifBlank { null }?.let { Text(it, style = Type.body, color = c.fg) }
                ProposalDismiss(::dismiss)
            }
            else -> {
                Text(Wording.Inbox.modelFailed(model = name, why = p.text.orEmpty()), style = Type.body, color = c.fg)
                ProposalDismiss(::dismiss)
            }
        }
    }
}

@Composable
private fun ProposalDismiss(onClick: () -> Unit) {
    val c = LocalBaude.current
    Text(Wording.CodeApart.dismiss, style = Type.bold, color = c.fg, modifier = Modifier.padding(top = 2.dp)
        .clip(RoundedCornerShape(6.dp)).background(c.fg.copy(alpha = 0.10f)).clickable(onClick = onClick)
        .padding(horizontal = 12.dp, vertical = 6.dp))
}


/** Is an ask in the Inbox now (waiting or stopped: AskInChat's to show in its call's place)? */
fun inInbox(id: String) = Inbox.all().any { it.second.id == id && Inbox.open(it.second) }

/** A chat's ask being answered in words from that chat's box (its card's Reply: inboxview.ReplyBar, BaudeInternal#499),
 * by chat ("host/session"): what's sent there goes to the ask (inbox_say), not the chat, till × or it's sent. */
object Replying {
    class To(val host: String, val ask: String, val subject: String)
    val chats = androidx.compose.runtime.mutableStateMapOf<String, To>()

    fun start(host: String, a: Msg.InboxAsk) {
        val v = a.versions?.lastOrNull() ?: return
        chats["$host/${a.session}"] = To(host, a.id.orEmpty(), askTitle(v))
    }

    fun of(chat: Chat): To? = chats["${chat.hostId}/${chat.sid}"]
    fun stop(chat: Chat) { chats.remove("${chat.hostId}/${chat.sid}") }

    /** What's written sent to the ask; put back (again) with what its host said if it won't take it. */
    fun send(chat: Chat, text: String, back: (String) -> Unit) {
        val to = of(chat) ?: return
        stop(chat)
        Mesh.ask(to.host, Msg.InboxSay(ask = to.ask, text = text).json()) { r ->
            refused(r)?.let { toast(it); back(text) } // (back: only into an empty box)
        }
    }
}

/** Over a chat's box while it replies to one of its asks: the reply sign and the ask's subject, quiet, and ×. */
@Composable
fun ReplyBar(chat: Chat) {
    val c = LocalBaude.current
    androidx.compose.runtime.DisposableEffect(chat) { onDispose { Replying.stop(chat) } } // (another chat: not replying)
    Mesh.tick.value
    val to = Replying.of(chat) ?: return
    if (Inbox.all().none { it.first == to.host && it.second.id == to.ask && Inbox.open(it.second) }) { // (answered
        androidx.compose.runtime.SideEffect { Replying.stop(chat) }                                     //  elsewhere)
        return
    }
    Row(Modifier.fillMaxWidth().padding(start = 8.dp, end = 2.dp, bottom = 2.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Icon(Adwaita.MailReplySender, null, tint = c.dim, modifier = Modifier.size(14.dp))
        Text(to.subject, style = Type.caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Medium),
            color = c.fg.copy(alpha = c.fg.alpha * 0.82f), maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        IconButton(Adwaita.WindowClose, Wording.Inbox.replyOff, tint = c.dim, side = 28.dp) { Replying.stop(chat) }
    }
}

/** An ask a chat's agent made (inboxview.AskInChat), in its call's place while it's in the Inbox: as the Inbox's list
 * shows it, drawn as a tool call is (no fill, the rule's border: Meta's settings as Settings' turned inside out), the
 * whole of it cut a few lines down with Show more. */
@Composable
fun AskInChat(id: String) {
    val c = LocalBaude.current
    Mesh.tick.value
    val (h, a) = Inbox.all().firstOrNull { it.second.id == id && Inbox.open(it.second) } ?: return
    val v = a.versions?.lastOrNull() ?: return
    var open by remember(id) { mutableStateOf(false) }
    val ends = remember(id) { androidx.compose.runtime.mutableStateMapOf<String, Float>() } // (how far down its text
    var box by remember(id) { mutableStateOf<androidx.compose.ui.layout.LayoutCoordinates?>(null) } // and pictures go:
    val most = with(androidx.compose.ui.platform.LocalDensity.current) { 200.dp.toPx() } // cut only where those are
    val tastes = remember(v) { previewed(v).isNotEmpty() } // (its pictures: its own Show more, from a taste of them)
    val cuts = !tastes && (ends.values.maxOrNull() ?: 0f) > most + 1                     // hidden, #396)
    Column(Modifier.fillMaxWidth().border(1.dp, c.rule, RoundedCornerShape(Gap.cardRadius))
        .padding(horizontal = Gap.cardH, vertical = Gap.cardV)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FadedLine(askTitle(v), Type.bold, c.fg, c.inside, Modifier.weight(1f).clickable { Inbox.openAsk?.invoke(h, id) })
            Text(askWhen(a.at?.toDouble()), style = Type.caption, color = c.dim, maxLines = 1)
            Row(Modifier.clip(RoundedCornerShape(6.dp)).clickable(onClickLabel = Wording.Inbox.replyTip) { Replying.start(h, a) }
                .padding(horizontal = 6.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp)) { // (answered in words from the chat's box, #499)
                Icon(Adwaita.MailReplySender, null, tint = c.dim, modifier = Modifier.size(16.dp))
                Text(Wording.Inbox.reply, style = Type.caption, color = c.dim)
            }
        }
        Box((if (open || !cuts) Modifier.fillMaxWidth() else Modifier.fillMaxWidth().heightIn(max = 200.dp).clipToBounds())
            .onGloballyPositioned { box = it }) {
            Box(Modifier.wrapContentHeight(Alignment.Top, unbounded = true)) {
                AskView(h, a, inList = false, under = c.inside, sender = false, titled = true, preview = true) { key, at ->
                    box?.takeIf { it.isAttached && at.isAttached }?.let { ends[key] = it.localPositionOf(at, Offset.Zero).y + at.size.height }
                }
            }
        }
        if (cuts) Text(if (open) Wording.Inbox.showLess else Wording.Git.showMore, style = Type.body, color = c.accentBg,
            modifier = Modifier.clickable { open = !open }.padding(vertical = 8.dp))
    }
}


/** What the person wrote in an ask's box (#639): a bubble on the right; while its model hasn't taken it, Pending and
 * Send to model now (its chat interrupted so it takes it: inbox_send_now). */
@Composable
private fun Comment(host: String, id: String, cm: JSONObject, time: Boolean = false) {
    val c = LocalBaude.current
    cm.optString("by").ifBlank { null }?.let { by -> // (the asking chat's reply, reply_ask: a normal thread's message, #478)
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(by, style = Type.bold, color = c.fg)
            MarkdownView(cm.optString("text"))
            if (time) Text(askWhen(cm.optDouble("at", 0.0)), style = Type.caption, color = c.dim)
        }
        return
    }
    val bubble = c.accentBg.copy(alpha = 0.14f).compositeOver(c.inside)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
        Column(Modifier.widthIn(max = 320.dp).clip(RoundedCornerShape(14.dp)).background(bubble)
            .padding(horizontal = 14.dp, vertical = 10.dp)) {
            MessageBubbleMarkdown(cm.optString("text"), bubble)
            if (time) Text(askWhen(cm.optDouble("at", 0.0)), style = Type.caption, color = c.dim)
            if (cm.optBoolean("pending")) {
                var sending by remember(id, cm.optString("id")) { mutableStateOf(false) }
                Row(verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(Wording.Inbox.commentPending, style = Type.caption, color = c.dim)
                    Text(Wording.Inbox.sendCommentNow, style = Type.caption.copy(fontWeight = Tokens.Font.bold),
                        color = if (sending) c.dim else c.fg,
                        modifier = Modifier.clickable(enabled = !sending) {
                            sending = true
                            Mesh.ask(host, JSONObject().put("op", "inbox_send_now").put("ask", id).put("comment", cm.optString("id"))) { r ->
                                refused(r)?.let {
                                    sending = false
                                    toast(it)
                                }
                            }
                        }.padding(vertical = 4.dp))
                }
            }
        }
    }
}


/** An answered ask under Queued or Dismissed, on a card as the asks above it: its title and when, and what was done
 * with it (its last word, or Dismissed, Withdrawn), not the ask, then a taste of its pictures (Previews); opened, the
 * ask. */
@Composable
private fun DoneCard(host: String, a: Msg.InboxAsk, open: () -> Unit) {
    val c = LocalBaude.current
    val v = a.versions?.lastOrNull() ?: return
    val ans = a.answer
    val queued = a.comments.orEmpty().lastOrNull { it.optBoolean("pending") } // (written, its asker yet to take it)
    val said = queued?.optString("text")?.ifBlank { null } ?: ans?.text?.ifBlank { null }
        ?: ans?.label?.takeIf { (ans.button?.toInt() ?: 0) >= 0 }?.ifBlank { null } // (its last word: a bubble, as the desktop's)
    val note = when {
        a.status == "withdrawn" -> Wording.Inbox.withdrawn
        said != null -> null
        ans?.quiet == true -> Wording.Inbox.dismissedQuietly
        else -> Wording.Inbox.dismissed
    }
    Box(Modifier.padding(horizontal = Gap.inside, vertical = 5.dp)) { Panel { // (on a card, as the asks above it are)
    Column(Modifier.fillMaxWidth().clickable(onClick = open), verticalArrangement = Arrangement.spacedBy(8.dp)) { // (its title clear of what's under it)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(askTitle(v), style = Type.bold, color = c.fg, maxLines = 1,
                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Text(askWhen(a.at?.toDouble()), style = Type.caption, color = c.dim)
        }
        val previews = remember(v) { previewed(v) } // (a taste of its pictures over what was done: "+n", no Show more)
        if (previews.isNotEmpty()) Box(Modifier.padding(vertical = 6.dp)) {
            Previews(host, a.id.orEmpty(), a.versions.orEmpty().size, previews, numbered(v))
        }
        if (note != null) Text(note, style = Type.body, color = c.dim, maxLines = 2, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        else Comment(host, a.id.orEmpty(), queued ?: JSONObject().put("text", said).put("pending", false))
    }
    } }
}


/** Show thread history, folded, at an ask's foot (inboxview.AskPage.draw_thread): oldest first under Changes | Whole
 * (for every version at once), each earlier version (what it changed from the one before, drawn as Record draws a
 * change: diffMarkdown; or the whole of it) and what you wrote back between them, as bubbles. */
@Composable
private fun ThreadHistory(host: String, a: Msg.InboxAsk) {
    val c = LocalBaude.current
    val all = a.versions.orEmpty()
    val items = all.dropLast(1).mapIndexed { i, v -> Triple(v.at?.toDouble() ?: 0.0, i + 1, null as JSONObject?) } +
        a.comments.orEmpty().map { Triple(it.optDouble("at", 0.0), 0, it) }
    if (items.isEmpty()) return
    var open by remember(a.id) { mutableStateOf(false) }
    var whole by remember(a.id) { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().padding(top = 14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text((if (open) "▾ " else "▸ ") + Wording.Inbox.threadHistory, style = Type.bold, color = c.fg,
            modifier = Modifier.clip(RoundedCornerShape(6.dp)).clickable { open = !open }.padding(vertical = 6.dp))
        if (!open) return@Column
        if (all.size > 2) Row(Modifier.clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))) {
            for ((on, label) in listOf(false to Wording.Meta.toolChanges, true to Wording.Inbox.whole))
                Text(label, style = Type.bold, color = c.fg, modifier = Modifier
                    .background(if (whole == on) c.fg.copy(alpha = 0.15f) else Color.Transparent)
                    .clickable { whole = on }.padding(horizontal = 12.dp, vertical = 6.dp))
        }
        for ((_, n, comment) in items.sortedBy { it.first }) {
            if (comment != null) Comment(host, a.id.orEmpty(), comment, time = true) else VersionItem(a, n, whole)
        }
    }
}

/** An earlier version in an ask's thread: Version n · when, then what it changed (the first: all of it), or all of it. */
@Composable
private fun VersionItem(a: Msg.InboxAsk, n: Int, whole: Boolean) {
    val c = LocalBaude.current
    val all = a.versions.orEmpty()
    val v = all[n - 1]
    Column(Modifier.fillMaxWidth().drawBehind { // (plain, a rule over it, not a pill)
        drawLine(c.fg.copy(alpha = 0.12f), androidx.compose.ui.geometry.Offset(0f, 0f), androidx.compose.ui.geometry.Offset(size.width, 0f))
    }.padding(top = 10.dp, bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(Wording.Inbox.versionN(n = n.toString()), style = Type.bold, color = c.fg)
            Text(askWhen(v.at?.toDouble()), style = Type.caption, color = c.dim)
        }
        MarkdownView(if (whole || n == 1) v.body.orEmpty() else diffMarkdown(all[n - 2].body.orEmpty(), v.body.orEmpty()),
            under = c.inside)
    }
}
