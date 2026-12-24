package dev.baude.android

import android.graphics.Bitmap
import android.graphics.Matrix
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationState
import androidx.compose.animation.core.animateDecay
import androidx.compose.animation.core.tween
import androidx.compose.animation.splineBasedDecay
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A PDF read by Android's own renderer (PdfRenderer, PDFium: what Chrome draws them with), so no page of web code or
 * library is carried for it. It draws one page at a time, on its own thread. */
class PdfPages private constructor(private val renderer: PdfRenderer, val name: String) {
    /** Each page's height for its width. */
    lateinit var shapes: FloatArray
        private set
    private var open = true

    /** Page i, wide pixels across. */
    suspend fun page(i: Int, wide: Int): ImageBitmap? = drawn(i, wide, maxOf(1, (wide * shapes[i]).toInt()), wide.toFloat(), 0f, 0f)

    /** What a w by h window shows of page i, drawn whole pixels across, its corner at (x, y). */
    suspend fun part(i: Int, w: Int, h: Int, whole: Float, x: Float, y: Float): ImageBitmap? = drawn(i, w, h, whole, x, y)

    private suspend fun drawn(i: Int, w: Int, h: Int, whole: Float, x: Float, y: Float): ImageBitmap? = withContext(line) {
        if (!open) return@withContext null
        val b = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        b.eraseColor(android.graphics.Color.WHITE)
        renderer.openPage(i).use { p ->
            val k = whole / p.width
            p.render(b, null, Matrix().apply { setScale(k, k); postTranslate(-x, -y) }, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
        }
        b.asImageBitmap()
    }

    /** Let go of, once what it's drawing is drawn. */
    fun close() { threads.execute { if (open) { open = false; renderer.close() } } }

    companion object {
        private val threads = Executors.newSingleThreadExecutor { Thread(it, "pdf").apply { isDaemon = true } }
        private val line = threads.asCoroutineDispatcher()

        /** file opened; why it can't be, thrown (it isn't one, it has a password). */
        suspend fun of(file: File): PdfPages = withContext(line) {
            val from = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val r = try { PdfRenderer(from) } catch (e: Exception) { from.close(); throw e }
            PdfPages(r, file.name).apply { shapes = FloatArray(r.pageCount) { i -> r.openPage(i).use { it.height.toFloat() / maxOf(1, it.width) } } }
        }

        /** file's first page tall pixels high, and how many it has. */
        suspend fun first(file: File, tall: Int): Preview {
            val pdf = of(file)
            try {
                val n = pdf.shapes.size
                val wide = if (n == 0) 0 else maxOf(1, (tall / pdf.shapes[0]).toInt())
                return Preview(if (n == 0) null else pdf.page(0, wide), Preview.Facts(wide, tall, pages = n))
            } finally {
                pdf.close()
            }
        }
    }
}

private val drawnPages = PictureCache("pdf.pages", 48 * 1024 * 1024)

private const val MOST_ZOOM = 6f

/** A PDF of a host's: its pages down the view, as wide as it (dragged through and flung; two fingers or two taps zoom,
 * what's then in view drawn sharp again once it's still), and which page of how many it's at. A drag across it at its
 * own size is left to what it's in (the large view's next picture). top: what's over it there, kept clear. */
@Composable
fun PdfView(file: HostFile, modifier: Modifier = Modifier, top: Dp = 0.dp, ink: Color = Color.White) {
    var pdf by remember(file) { mutableStateOf<PdfPages?>(null) }
    var why by remember(file) { mutableStateOf<String?>(null) }
    var got by remember(file) { mutableStateOf<Pair<Long, Long>?>(null) }
    LaunchedEffect(file) {
        val here = try { file.fetched { done, all -> got = done to all } } catch (e: CancellationException) { throw e } catch (e: Exception) {
            why = Wording.LinkedMedia.notFetched(name = file.name, why = e.message ?: Wording.LinkedMedia.hostGone)
            return@LaunchedEffect
        }
        try { pdf = PdfPages.of(here) } catch (e: CancellationException) { throw e } catch (_: Exception) { why = Wording.LinkedMedia.notAPdf(name = file.name) }
    }
    DisposableEffect(pdf) { val it = pdf; onDispose { it?.close() } }
    val doc = pdf
    if (doc != null && doc.shapes.isNotEmpty()) return PdfSheets(doc, "${file.hostId}:${file.path}:${file.size}", modifier, top)
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically)) {
        if (why == null) CircularProgressIndicator(Modifier.size(36.dp), color = ink, strokeWidth = 3.dp)
        val said = why ?: got?.let { (done, all) -> Wording.LinkedMedia.fetching(name = file.name, done = formatBytes(done), total = formatBytes(all)) }
        said?.let { Text(it, style = Type.body, color = ink, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 24.dp)) }
    }
}

/** What's in view drawn at the size it's zoomed to: where it is among the pages (at their own size), its picture. */
private class Sharp(val at: Rect, val picture: ImageBitmap)

@Composable
private fun PdfSheets(pdf: PdfPages, key: String, modifier: Modifier, top: Dp) = BoxWithConstraints(modifier.clipToBounds()) {
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val (vw, vh) = constraints.maxWidth.toFloat() to constraints.maxHeight.toFloat()
    val head = with(density) { top.toPx() }
    val gap = with(density) { 8.dp.toPx() }
    val wide = minOf(vw, with(density) { 860.dp.toPx() })
    val tops = remember(pdf, wide) { FloatArray(pdf.shapes.size + 1).also { t -> for (i in pdf.shapes.indices) t[i + 1] = t[i] + pdf.shapes[i] * wide + gap } }
    val high = tops.last() - gap
    var zoom by remember(pdf) { mutableFloatStateOf(1f) }
    var at by remember(pdf) { mutableStateOf(Offset(0f, -head)) } // (what of the pages, zoomed, is at the view's corner)
    val pages = remember(pdf, wide) { mutableStateMapOf<Int, ImageBitmap>() }
    var sharp by remember(pdf) { mutableStateOf<Sharp?>(null) }
    var moving by remember { mutableIntStateOf(0) }
    val fling = remember { arrayOfNulls<Job>(1) }

    fun held(o: Offset, z: Float): Offset {
        val spare = vw - wide * z
        val x = if (spare >= 0) -spare / 2 else o.x.coerceIn(0f, -spare)
        val most = high * z - vh
        return Offset(x, if (most <= -head) -maxOf(head, (vh + head - high * z) / 2) else o.y.coerceIn(-head, most))
    }
    fun zoomed(z: Float, around: Offset, by: Offset = Offset.Zero) {
        val z2 = z.coerceIn(1f, MOST_ZOOM)
        at = held((at + around) * (z2 / zoom) - around - by, z2)
        zoom = z2
    }
    fun pageAt(y: Float): Int { val i = tops.binarySearch(y); return (if (i >= 0) i else -i - 2).coerceIn(0, pdf.shapes.size - 1) }
    LaunchedEffect(pdf, vw, vh, head) { at = held(at, zoom) }
    val seen = pageAt(at.y / zoom)..pageAt((at.y + vh) / zoom)
    LaunchedEffect(pdf, seen, wide) { // (those in view first, then the ones either side; the rest let go of)
        val near = (seen.first - 1).coerceAtLeast(0)..(seen.last + 1).coerceAtMost(pdf.shapes.size - 1)
        pages.keys.toList().forEach { if (it !in near) pages.remove(it) }
        for (i in seen.toList() + (near - seen.toSet())) if (i !in pages) {
            val k = "$key:$i@${wide.toInt()}"
            (drawnPages.get(k) ?: pdf.page(i, wide.toInt())?.also { drawnPages.put(k, it) })?.let { pages[i] = it }
        }
    }
    LaunchedEffect(pdf, vw, vh) {
        snapshotFlow { Triple(zoom, at, moving) }.collectLatest { (z, o, busy) ->
            if (z <= 1.01f) { sharp = null; return@collectLatest }
            if (busy > 0) return@collectLatest
            delay(120)
            val i = pageAt((o.y + vh / 2) / z)
            val sheet = Rect(0f, tops[i] * z, wide * z, (tops[i] + pdf.shapes[i] * wide) * z)
            val part = sheet.intersect(Rect(o, Size(vw, vh)))
            if (part.width < 1 || part.height < 1) return@collectLatest
            val b = pdf.part(i, part.width.toInt(), part.height.toInt(), wide * z, part.left - sheet.left, part.top - sheet.top) ?: return@collectLatest
            sharp = Sharp(Rect(part.left / z, part.top / z, part.right / z, part.bottom / z), b)
        }
    }
    val page = pageAt((at.y + vh / 2) / zoom) + 1
    val said = Wording.LinkedMedia.pageOf(n = page, total = pdf.shapes.size)
    Canvas(Modifier.fillMaxSize().semantics { contentDescription = "${pdf.name}, $said" }
        .pointerInput(pdf, vw, vh) {
            detectTapGestures(onDoubleTap = { p ->
                val (from, to) = zoom to if (zoom > 1.01f) 1f else 2.5f
                scope.launch { moving++; try { Animatable(from).animateTo(to, tween(200)) { zoomed(value, p) } } finally { moving-- } }
            }, onTap = {})
        }
        .pointerInput(pdf, vw, vh) {
            val decay = splineBasedDecay<Float>(this)
            awaitEachGesture {
                val first = awaitFirstDown(requireUnconsumed = false)
                fling[0]?.cancel()
                val speed = VelocityTracker().apply { addPosition(first.uptimeMillis, first.position) }
                var slop = Offset.Zero
                var mine = false
                moving++
                try {
                    while (true) {
                        val e = awaitPointerEvent()
                        val down = e.changes.filter { it.pressed }
                        if (down.isEmpty()) break
                        val (zc, by) = e.calculateZoom() to e.calculatePan()
                        if (!mine) {
                            slop += by
                            if (down.size < 2) {
                                if (slop.getDistance() <= viewConfiguration.touchSlop) continue
                                if (zoom <= 1.01f && Math.abs(slop.x) > Math.abs(slop.y)) return@awaitEachGesture // (to the next picture)
                            }
                            mine = true
                        }
                        if (down.size == 1) speed.addPosition(down[0].uptimeMillis, down[0].position) else speed.resetTracking()
                        val c = e.calculateCentroid(useCurrent = false)
                        if (c != Offset.Unspecified) zoomed(zoom * zc, c, by)
                        e.changes.forEach { if (it.positionChange() != Offset.Zero) it.consume() }
                    }
                } finally {
                    moving--
                }
                if (!mine) return@awaitEachGesture
                val v = speed.calculateVelocity()
                fling[0] = scope.launch {
                    moving++
                    try {
                        coroutineScope {
                            if (zoom > 1.01f) launch { AnimationState(at.x, -v.x).animateDecay(decay) { at = held(Offset(value, at.y), zoom) } }
                            launch { AnimationState(at.y, -v.y).animateDecay(decay) { val to = held(Offset(at.x, value), zoom); at = to; if (to.y != value) cancelAnimation() } }
                        }
                    } finally {
                        moving--
                    }
                }
            }
        }) {
        for (i in seen) {
            val o = Offset(-at.x, tops[i] * zoom - at.y)
            val s = Size(wide * zoom, pdf.shapes[i] * wide * zoom)
            val b = pages[i]
            if (b == null) drawRect(Color.White, o, s)
            else drawImage(b, dstOffset = IntOffset(o.x.toInt(), o.y.toInt()), dstSize = IntSize(s.width.toInt(), s.height.toInt()))
        }
        sharp?.takeIf { zoom > 1.01f }?.let { p ->
            drawImage(p.picture, dstOffset = IntOffset((p.at.left * zoom - at.x).toInt(), (p.at.top * zoom - at.y).toInt()),
                dstSize = IntSize((p.at.width * zoom).toInt(), (p.at.height * zoom).toInt()))
        }
    }
    if (pdf.shapes.size > 1) Text(said, style = Type.caption, color = Color.White, modifier = Modifier.align(Alignment.BottomCenter)
        .padding(bottom = 20.dp).clip(RoundedCornerShape(12.dp)).background(Color.Black.copy(alpha = 0.65f)).padding(horizontal = 12.dp, vertical = 5.dp))
}
