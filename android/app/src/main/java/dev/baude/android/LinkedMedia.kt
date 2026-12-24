package dev.baude.android

import android.content.Intent
import android.graphics.Bitmap
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.os.Build
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.runtime.derivedStateOf
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

/** Where a reply's linked files are shown: under the paragraph that links them, or beside it (at its right, where
 * there's the width for it: Tokens.Media.besideFrom). The one place that's picked. */
enum class MediaPlace { BELOW, BESIDE }

object LinkedLook {
    var place = MediaPlace.BELOW
}

/** A picture, video, audio file or PDF on a chat's host, as it's shown there. */
data class LinkedFile(val kind: MediaKind, val hostId: String, val sid: String?, val path: String, val size: Long?, val stamp: String) {
    val name: String get() = path.substringAfterLast('/')
    val key: String get() = "linked:$hostId:$path:$stamp"
    val file: HostFile get() = HostFiles.of(hostId, path, sid, stamp)
    /** Small enough to be fetched for its preview before it's asked for. */
    val light: Boolean get() = (size ?: Long.MAX_VALUE) <= Tokens.Media.fetchMost * 1024 * 1024

    /** As the large view has it. */
    fun item() = ViewItem(key, null, hostId, path, name, null, linked = this,
        load = if (kind == MediaKind.IMAGE) ({ file.bytes(64L shl 20) }) else null)
}

/** The files a reply links that are shown with it, each once, where it's first linked. */
object LinkedFiles {
    private val NAMED = Regex("\\.(?:" + MediaKind.entries.flatMap { it.endings }.joinToString("|") + ")\\b", RegexOption.IGNORE_CASE)
    private val LINK = Regex("""<a kind="file" href="([^"]*)"""")
    private val plans = LruCache<List<Any?>, Map<Int, List<LinkedFile>>>(128)
        .also { c -> MemorySnap.hold("linked.plans") { MemorySnap.Held(c.size().toLong()) } }

    /** path, as it is on place's host if it's there and one that's shown. */
    fun at(place: ChatPlace, path: String): LinkedFile? {
        val kind = MediaKind.of(path) ?: return null
        val hit = PathCheck.find(place, path)?.takeIf { !it.dir } ?: return null
        return LinkedFile(kind, place.hostId, place.sid, hit.path, hit.size, hit.stamp)
    }

    private fun linked(texts: List<String>, place: ChatPlace): List<LinkedFile> = texts.filter { NAMED.containsMatchIn(it) }
        .flatMap { t -> t.split("\n").flatMap { l -> LINK.findAll(inlineMarkup(l, place)).map { unescaped(it.groupValues[1]) } } }
        .mapNotNull { at(place, it) }

    private fun unescaped(s: String) = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")

    /** A reply's files by the block they're shown with: a paragraph's (a heading's, a quote's, a table's) with it, a
     * list's all with its last item. Those it draws itself (![alt](src)) aren't among them. */
    fun plan(text: String, place: ChatPlace): Map<Int, List<LinkedFile>> {
        if (!NAMED.containsMatchIn(text)) return emptyMap()
        val key = listOf(text, place.hostId, place.cwd, place.home, place.sid, PathCheck.version.intValue)
        plans.get(key)?.let { return it }
        val blocks = cachedBlocks(text)
        val seen = blocks.filterIsInstance<Block.Image>().mapNotNullTo(HashSet()) { PathCheck.absolute(place, it.src.removePrefix("file://")) }
        val out = LinkedHashMap<Int, List<LinkedFile>>()
        var run = ArrayList<LinkedFile>()
        for ((i, b) in blocks.withIndex()) {
            run.addAll(linked(when (b) {
                is Block.Para -> b.lines
                is Block.Heading -> listOf(b.text)
                is Block.Item -> listOf(b.text)
                is Block.Quote -> listOf(b.text)
                is Block.Table -> b.rows.flatten()
                else -> emptyList()
            }, place).filter { seen.add(it.path) })
            if (b is Block.Item && blocks.getOrNull(i + 1) is Block.Item) continue
            if (run.isNotEmpty()) out[i] = run
            run = ArrayList()
        }
        plans.put(key, out)
        return out
    }
}

/** Whether what's drawn as markdown here shows the files it links (a finished reply does; one still being written, a
 * page, an ask doesn't). */
val LocalShowsLinked = staticCompositionLocalOf { false }

/** A reply's files by their block (LinkedFiles.plan), where they're shown. */
@Composable
fun linkedPlan(text: String): Map<Int, List<LinkedFile>> {
    val place = LocalChatPlace.current
    if (!LocalShowsLinked.current || place == null) return emptyMap()
    val known = PathCheck.version.intValue
    return remember(text, place, known) { LinkedFiles.plan(text, place) }
}

// ---------------------------------------------------------------------------------------------------- previews --

/** What's shown of a file before it's opened: its picture (a video's first frame, a PDF's first page), its size in
 * pixels, how long it is (ms), its sound's shape, its pages. */
class Preview(val picture: ImageBitmap?, val facts: Facts) {
    class Facts(val w: Int = 0, val h: Int = 0, val length: Int = 0, val peaks: FloatArray? = null, val pages: Int = 0)
}

private val pictures = PictureCache("linked.pictures", 24 * 1024 * 1024, fetched = true)
private val facts = Recent<Preview.Facts>("linked.facts", 300)
private val loading = Semaphore(3)

/** f's preview, its picture tall pixels high; null till it's come (nothing in it if it can't be had, or it's too big to
 * fetch unasked: asked, it's fetched all the same). Read off the main thread, no more than three at once. */
@Composable
fun previewOf(f: LinkedFile, tall: Int, asked: Boolean = false, visible: Boolean = true,
              read: suspend (LinkedFile, Int, Boolean, Boolean) -> Preview? = ::readPreview): Preview? {
    val key = "${f.key}@$tall"
    var got by remember(key) {
        val known = facts[f.key]
        val picture = pictures.get(key)
        mutableStateOf(if (known != null && (picture != null || f.kind == MediaKind.AUDIO)) Preview(picture, known) else null)
    }
    if (visible) LaunchedEffect(key) {
        if (got != null) return@LaunchedEffect
        val made = try {
            loading.withPermit { withContext(Dispatchers.IO) { read(f, tall, asked || f.light, asked) } }
        } catch (e: CancellationException) { throw e } catch (_: Throwable) { null } ?: Preview(null, Preview.Facts())
        made.picture?.let { pictures.put(key, it) }
        if (made.picture != null || made.facts.length > 0) facts[f.key] = made.facts
        got = made
    }
    return got
}

private suspend fun readPreview(f: LinkedFile, tall: Int, fetch: Boolean, asked: Boolean): Preview? = when (f.kind) {
    MediaKind.IMAGE -> if (!fetch) null else f.file.bytes(Long.MAX_VALUE)?.let { b ->
        val (w, h) = pictureSize(b) ?: (0 to 0)
        Preview(pictureAt(b, tall, if (asked) ::maxOf else { _, high -> high }), Preview.Facts(w, h))
    }
    MediaKind.VIDEO -> probe(f.file, tall)
    MediaKind.AUDIO -> Preview(null, Preview.Facts(length = probe(f.file, 0).facts.length, peaks = if (fetch) soundShape(f.file) else null))
    MediaKind.PDF -> if (!fetch) null else PdfPages.first(f.file.fetched(), tall)
}

/** A video's or a sound's length and size, and its frame at the start tall pixels high (0: none), from the parts of it
 * that say so. */
internal fun probe(file: HostFile, tall: Int): Preview {
    val r = MediaMetadataRetriever()
    try {
        r.setDataSource(HostSource(file))
        fun n(k: Int) = r.extractMetadata(k)?.toIntOrNull() ?: 0
        val turned = n(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION) % 180 != 0
        val (a, b) = n(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH) to n(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)
        val (w, h) = if (turned) b to a else a to b
        val frame: Bitmap? = if (tall <= 0) null else if (Build.VERSION.SDK_INT >= 27 && w > 0 && h > 0) {
            val t = minOf(tall, h)
            r.getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, maxOf(1, w * t / h), t)
        } else r.getFrameAtTime(0)
        return Preview(frame?.asImageBitmap(), Preview.Facts(w, h, n(MediaMetadataRetriever.METADATA_KEY_DURATION)))
    } finally {
        r.release()
    }
}

private const val PEAKS = 48

/** A sound's shape: how loud it is (0 to 1) at PEAKS places through it, a moment of each decoded, not the whole. */
private fun soundShape(file: HostFile): FloatArray? {
    val from = MediaExtractor()
    var codec: MediaCodec? = null
    try {
        from.setDataSource(HostSource(file))
        val track = (0 until from.trackCount).firstOrNull { from.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true } ?: return null
        val format = from.getTrackFormat(track)
        if (!format.containsKey(MediaFormat.KEY_DURATION)) return null
        val length = format.getLong(MediaFormat.KEY_DURATION)
        from.selectTrack(track)
        codec = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!).apply { configure(format, null, null, 0); start() }
        val info = MediaCodec.BufferInfo()
        val out = FloatArray(PEAKS)
        for (i in 0 until PEAKS) {
            from.seekTo(length * i / PEAKS, MediaExtractor.SEEK_TO_CLOSEST_SYNC)
            if (i > 0) codec.flush()
            var heard = 0
            var fed = 0
            var tries = 0
            while (heard < 3 && tries++ < 40) {
                if (fed < 6) codec.dequeueInputBuffer(2000).takeIf { it >= 0 }?.let { n ->
                    val got = from.readSampleData(codec.getInputBuffer(n)!!, 0)
                    codec.queueInputBuffer(n, 0, maxOf(0, got), maxOf(0L, from.sampleTime), 0)
                    fed++
                    from.advance()
                }
                val n = codec.dequeueOutputBuffer(info, 2000)
                if (n < 0) continue
                val pcm = codec.getOutputBuffer(n)!!.order(java.nio.ByteOrder.nativeOrder()).asShortBuffer()
                val all = info.size / 2
                var k = 0
                while (k < all) { out[i] = maxOf(out[i], Math.abs(pcm.get(k).toInt()) / 32768f); k += 7 }
                if (all > 0) heard++
                codec.releaseOutputBuffer(n, false)
            }
        }
        val loudest = out.max()
        return if (loudest <= 0f) null else FloatArray(PEAKS) { (out[it] / loudest).coerceIn(0.06f, 1f) }
    } catch (_: Exception) {
        return null
    } finally {
        try { codec?.release() } catch (_: Exception) {}
        from.release()
    }
}

// ------------------------------------------------------------------------------------------------------- drawn --

/** A block of a reply and the files it links: under it, or beside it (LinkedLook) where there's room. */
@Composable
fun WithLinked(files: List<LinkedFile>, block: @Composable () -> Unit) {
    if (LinkedLook.place == MediaPlace.BELOW) return Column(verticalArrangement = Arrangement.spacedBy(Tokens.Media.gap)) {
        block()
        LinkedStrip(files)
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val beside = maxWidth * Tokens.Media.besideShare.toFloat()
        if (maxWidth < Tokens.Media.besideFrom) Column(verticalArrangement = Arrangement.spacedBy(Tokens.Media.gap)) {
            block()
            LinkedStrip(files)
        } else Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Media.gap * 2)) {
            Box(Modifier.weight(1f)) { block() }
            Box(Modifier.width(beside)) { LinkedStrip(files) }
        }
    }
}

/** LazyRow may precompose a neighbour. Measure its slot, but don't request its bytes
 * until the row actually places it in the viewport. */
@Composable
internal fun PictureStrip(count: Int, gap: Dp, state: LazyListState, height: Dp?, tile: @Composable (Int, Boolean) -> Unit) {
    // A tall chat message can be composed while this strip is still below the screen.
    // Keep measuring it so it can scroll into view, and leave cache hits available.
    var onScreen by remember { mutableStateOf(false) }
    val strip = if (height == null) Modifier else Modifier.height(height)
    LazyRow(strip.onGloballyPositioned { onScreen = !it.boundsInWindow().isEmpty },
        state = state, horizontalArrangement = Arrangement.spacedBy(gap)) {
        items(count) { index ->
            val visible by remember(state, index) {
                derivedStateOf { state.layoutInfo.visibleItemsInfo.any { it.index == index } }
            }
            tile(index, onScreen && visible)
        }
    }
}

/** A reply's files: its pictures, videos and PDFs in a row (scrolled along if they're more than its width; a lone one
 * larger), its sounds each a card under them. */
@Composable
fun LinkedStrip(files: List<LinkedFile>, state: LazyListState = rememberLazyListState(),
                read: suspend (LinkedFile, Int, Boolean, Boolean) -> Preview? = ::readPreview) {
    val seen = files.filter { it.kind != MediaKind.AUDIO }
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Media.gap)) {
        if (seen.isNotEmpty()) BoxWithConstraints {
            val most = maxWidth
            val tall = if (seen.size == 1) Tokens.Media.one else Tokens.Media.many
            val pixels = with(LocalDensity.current) { tall.roundToPx() }
            val height = if (seen.size == 1) null else minOf(tall, most / Tokens.Media.narrowest.toFloat())
            PictureStrip(seen.size, Tokens.Media.gap, state, height) { index, visible ->
                val f = seen[index]
                val preview = previewOf(f, pixels, visible = visible, read = read)
                LinkedTile(f, tall, most, named = seen.size > 1 || f.kind == MediaKind.PDF, got = preview, visible = visible)
            }
        }
        for (f in files) if (f.kind == MediaKind.AUDIO) SoundCard(f)
    }
}

/** A picture, a video's first frame (▶ and how long it is on it) or a PDF's first page; a tap opens it large, a long
 * press its menu. named: its name on it (where which is which isn't plain). */
@Composable
internal fun LinkedTile(f: LinkedFile, tall: Dp, most: Dp, named: Boolean, got: Preview?, visible: Boolean = true) {
    val c = LocalBaude.current
    val picture = got?.picture
    val shape = when {
        picture != null -> (picture.width.toFloat() / picture.height).coerceIn(Tokens.Media.narrowest.toFloat(), Tokens.Media.widest.toFloat())
        f.kind == MediaKind.VIDEO -> 16f / 9
        f.kind == MediaKind.PDF -> 0.77f
        else -> 4f / 3
    }
    val high = minOf(tall, most / shape)
    ImageTouch(f.key, Modifier.semantics { contentDescription = said(f) }, visible = visible) {
        Box(Modifier.size(high * shape, high).clip(RoundedCornerShape(Tokens.Media.radius)).background(c.fg.copy(alpha = 0.06f))
            .border(1.dp, c.fg.copy(alpha = 0.10f), RoundedCornerShape(Tokens.Media.radius)), contentAlignment = Alignment.Center) {
            if (picture != null) Image(picture, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            else if (got == null) Text("…", color = c.dim)
            else Icon(iconOf(f.kind), null, tint = c.dim, modifier = Modifier.size(32.dp.icon))
            if (f.kind == MediaKind.VIDEO) PlayBadge(if (tall >= Tokens.Media.one) 48 else 36)
            val facts = got?.facts
            val more = when {
                f.kind == MediaKind.VIDEO && facts != null && facts.length > 0 -> clock(facts.length)
                f.kind == MediaKind.PDF && facts != null && facts.pages > 0 -> pagesSaid(facts.pages)
                picture == null && got != null -> formatBytes(f.size)
                else -> null
            }
            if (named || picture == null && got != null || more != null) Row(Modifier.align(Alignment.BottomStart).fillMaxWidth()
                .background(Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.72f))))
                .padding(start = 6.dp, end = 6.dp, top = 14.dp, bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(if (named || picture == null) f.name else "", style = Type.caption, color = Color.White, maxLines = 1, overflow = TextOverflow.MiddleEllipsis,
                    modifier = Modifier.weight(1f))
                more?.let { Text(it, style = Type.caption, color = Color.White.copy(alpha = 0.85f), maxLines = 1) }
            }
        }
    }
}

private fun said(f: LinkedFile) = if (f.kind == MediaKind.VIDEO) Wording.LinkedMedia.playFile(name = f.name) else Wording.Meta.openItem(name = f.name)

internal fun pagesSaid(n: Int) = if (n == 1) Wording.LinkedMedia.onePage else Wording.LinkedMedia.pages(n = n)

internal fun iconOf(kind: MediaKind) = when (kind) {
    MediaKind.IMAGE -> Adwaita.ImageXGeneric
    MediaKind.VIDEO -> Adwaita.VideoXGeneric
    MediaKind.AUDIO -> Adwaita.AudioXGeneric
    MediaKind.PDF -> Adwaita.XOfficeDocument
}

/** A sound: ▶, its name over its shape, how long it is; played here, in its place. */
@Composable
private fun SoundCard(f: LinkedFile) {
    val c = LocalBaude.current
    val got = previewOf(f, 0)
    val play = soundOf(remember(f) { f.file })
    var menu by remember { mutableStateOf(false) }
    Column(Modifier.widthIn(max = Tokens.Media.audio).fillMaxWidth().clip(RoundedCornerShape(Tokens.Media.radius * 1.5f))
        .background(c.fg.copy(alpha = 0.06f)).padding(horizontal = 8.dp, vertical = 6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(if (play.state == MediaPlay.State.FAILED) Wording.LinkedMedia.notPlayed(name = f.name) else f.name, style = Type.caption,
                color = c.fg, maxLines = if (play.state == MediaPlay.State.FAILED) 2 else 1, overflow = TextOverflow.MiddleEllipsis, modifier = Modifier.weight(1f))
            Box {
                Icon(Adwaita.ViewMore, Wording.LinkedMedia.moreActions, tint = c.dim, modifier = Modifier.clickable { menu = true }.padding(horizontal = 6.dp, vertical = 2.dp).size(16.dp.icon))
                if (menu) ImageMenu(remember(f) { f.item() }, null, androidx.compose.ui.unit.DpOffset.Zero) { menu = false }
            }
        }
        PlayBar(play, f.name, c.fg, c.accent, got?.facts?.length ?: 0, got?.facts?.peaks)
    }
}

/** Opens or shares a file fetched here in another app, by its own name and kind. */
object Handed {
    suspend fun open(ctx: android.content.Context, file: HostFile) = hand(ctx, file) { u, mime -> Intent(Intent.ACTION_VIEW).setDataAndType(u, mime) }

    suspend fun share(ctx: android.content.Context, file: HostFile) = hand(ctx, file) { u, mime ->
        Intent.createChooser(Intent(Intent.ACTION_SEND).setType(mime).putExtra(Intent.EXTRA_STREAM, u)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), file.name)
    }

    private suspend fun hand(ctx: android.content.Context, file: HostFile, made: (android.net.Uri, String) -> Intent) {
        try {
            val here = file.fetched()
            val u = androidx.core.content.FileProvider.getUriForFile(ctx, "${ctx.packageName}.images", here)
            ctx.startActivity(made(u, guessMime(file.name)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (e: CancellationException) { throw e } catch (_: android.content.ActivityNotFoundException) {
            toast(Wording.LinkedMedia.noApp(name = file.name))
        } catch (e: Exception) {
            toast(Wording.LinkedMedia.notFetched(name = file.name, why = e.message ?: Wording.LinkedMedia.hostGone))
        }
    }
}

// ------------------------------------------------------------------------------------------------------- opened --

/** A video, a sound or a PDF in the large view, one of its pages: here as it's the one shown (what's played starts then,
 * stops as it's passed). bar: the view's own bar over it; starts: played as it's shown, not only when it's told. */
@Composable
fun HostPage(f: LinkedFile, here: Boolean, bar: Dp, modifier: Modifier, ink: Color = Color.White, starts: Boolean = true) {
    if (f.kind == MediaKind.PDF) return PdfView(remember(f) { f.file }, modifier.padding(top = bar), ink = ink)
    val play = rememberPlay(remember(f) { f.file })
    LaunchedEffect(here) { if (!here) play.pause() else if (starts) play.play() }
    val got = previewOf(f, with(LocalDensity.current) { if (f.kind == MediaKind.VIDEO) Tokens.Media.one.roundToPx() else 0 })
    Column(modifier.padding(top = bar).navigationBarsPadding()) {
        if (f.kind == MediaKind.VIDEO) VideoFrame(play, f.name, Modifier.weight(1f).fillMaxWidth(), got?.picture)
        else Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            Icon(iconOf(f.kind), null, tint = ink.copy(alpha = 0.8f), modifier = Modifier.size(96.dp))
        }
        if (play.state == MediaPlay.State.FAILED && f.kind == MediaKind.AUDIO) Text(Wording.LinkedMedia.notPlayed(name = f.name), style = Type.body,
            color = ink, modifier = Modifier.padding(horizontal = 20.dp))
        PlayBar(play, f.name, ink, LocalBaude.current.accent, got?.facts?.length ?: 0, got?.facts?.peaks, mute = f.kind == MediaKind.VIDEO,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp))
    }
}

// ------------------------------------------------------------------------------------------- a folded run's reads --

/** The pictures, videos and sounds a run of calls read, in order: those their results carried, and the videos and
 * sounds they were given the path of (a file on the host still). */
fun runMedia(group: List<Call>, place: ChatPlace?): List<ViewItem> = group.flatMap { call ->
    val path = listOf("file_path", "path").firstNotNullOfOrNull { k -> call.input.optString(k).takeIf { it.isNotBlank() } }
    if (call.images.isNotEmpty()) call.images.mapIndexed { i, d ->
        ViewItem("call:${call.id}:$i", null, place?.hostId, path?.let { p -> place?.let { PathCheck.absolute(it, p) } }, path?.substringAfterLast('/'), null, load = d::bytes, held = d)
    } else if (path != null && place != null && call.state != "error" && MediaKind.of(path) in setOf(MediaKind.VIDEO, MediaKind.AUDIO))
        listOfNotNull(LinkedFiles.at(place, path)?.let { f -> f.item() })
    else emptyList()
}

/** A folded run's media at the end of its line: the first few small, then +N for the rest; each opens the large view on
 * it, among all the run's, +N on the first it stands for. */
@Composable
fun RunThumbs(items: List<ViewItem>) {
    val most = Tokens.Media.runMost.toInt()
    fun open(i: Int) = Viewer.open(items, i, ImageSpots.rects["run:" + items[i].key])
    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Media.runGap), verticalAlignment = Alignment.CenterVertically) {
        for ((i, item) in items.take(most).withIndex()) RunThumb(item) { open(i) }
        if (items.size > most) {
            val c = LocalBaude.current
            Box(Modifier.size(Tokens.Media.runSide).clip(RoundedCornerShape(Tokens.Media.runRadius)).background(c.fg.copy(alpha = 0.10f))
                .clickable { open(most) }.semantics { contentDescription = Wording.LinkedMedia.moreTip(n = items.size - most) }, contentAlignment = Alignment.Center) {
                Text(Wording.LinkedMedia.more(n = items.size - most), style = Type.caption, color = c.fg, maxLines = 1)
            }
        }
    }
}

private val small = PictureCache("run.thumbs", 4 * 1024 * 1024)

@Composable
private fun RunThumb(item: ViewItem, open: () -> Unit) {
    val c = LocalBaude.current
    val side = with(LocalDensity.current) { Tokens.Media.runSide.roundToPx() }
    val picture = if (item.held != null) drawnPicture(small, item.held.key, side, ::minOf, item.held::bytes)?.picture
        else if (item.kind == MediaKind.VIDEO && item.linked != null) previewOf(item.linked, side)?.picture else null
    val shape = RoundedCornerShape(Tokens.Media.runRadius)
    Box(Modifier.spot("run:" + item.key).size(Tokens.Media.runSide).clip(shape).background(c.fg.copy(alpha = 0.08f)).border(1.dp, c.fg.copy(alpha = 0.12f), shape)
        .clickable(onClick = open).semantics { contentDescription = Wording.Meta.openItem(name = item.name ?: Wording.Images.untitled) }, contentAlignment = Alignment.Center) {
        if (picture != null) Image(picture, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        else if (item.kind != MediaKind.IMAGE) Icon(iconOf(item.kind), null, tint = c.fg.copy(alpha = 0.7f), modifier = Modifier.size(16.dp.icon))
        if (item.kind == MediaKind.VIDEO && picture != null) PlayBadge(18)
    }
}
