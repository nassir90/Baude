package dev.baude.android

import android.graphics.Bitmap
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.lazy.layout.*
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import dev.baude.android.screenshots.settle
import androidx.compose.ui.graphics.asImageBitmap
import dev.baude.android.screenshots.freshCompose
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

/** Pictures decoded no bigger than they're drawn, and kept by the size of their pixels, never by their base64. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PictureCacheTest {
    private fun png(w: Int, h: Int): ByteArray = java.io.ByteArrayOutputStream().also {
        Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()

    @Test fun shrunkKeepsItsShape() {
        assertEquals(1260 to 788, shrunk(1568, 980, 1568, 1260))
        assertEquals(400 to 300, shrunk(400, 300, 400, 1260))
        assertEquals(100 to 1, shrunk(2000, 3, 2000, 100))
    }

    @Test fun decodedAtTheSizeDrawn() {
        val b = decodeAt(png(1568, 980), 1260, ::maxOf)!!
        assertEquals(1260 to 788, b.width to b.height)
        val thumb = decodeAt(png(1568, 980), 250, ::minOf)!! // (cropped to a square: its shorter side)
        assertEquals(400 to 250, thumb.width to thumb.height)
        val small = decodeAt(png(300, 200), 1260, ::maxOf)!!
        assertEquals(300 to 200, small.width to small.height)
        assertNull(decodeAt(byteArrayOf(1, 2, 3), 100, ::maxOf))
    }

    @Test fun keptByItsPixels() {
        val c = PictureCache("test.pictures", 3 * 100 * 100 * 4)
        for (i in 1..4) c.put("$i", Bitmap.createBitmap(100, 100, Bitmap.Config.ARGB_8888).asImageBitmap())
        assertNull(c.get("1"))
        assertNotNull(c.get("4"))
    }

    @Test fun aKeyIsShortAndItsPictures() {
        val a = "A".repeat(2_000_000)
        assertTrue(pictureKey(a).length < 64)
        assertEquals(pictureKey(a), pictureKey(String(a.toCharArray())))
        assertNotEquals(pictureKey(a), pictureKey(a.dropLast(1) + "B"))
        assertEquals("0:0:1125899906842597", pictureKey(""))
    }

    @Test fun sizeFromItsHeader() {
        val whole = png(1568, 980)
        assertEquals(1568 to 980, pictureSize(whole))
        assertEquals(1568 to 980, pictureSize(whole.copyOf(whole.size / 2)))
        assertNull(pictureSize(byteArrayOf(1, 2, 3)))
        assertNull(pictureSize(ByteArray(0)))
    }

    @Test fun oneFetchedAgainStaysTillMemorysShort() {
        val c = PictureCache("test.fetched", 1 shl 20, fetched = true)
        c.put("a", Bitmap.createBitmap(10, 10, Bitmap.Config.ARGB_8888).asImageBitmap())
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        assertNotNull(c.get("a"))
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
        assertNull(c.get("a"))
    }

    @Test fun linkedPhotosSettleToTheirClampedSizesWithoutLeavingTheRow() {
        freshCompose()
        val activity = org.robolectric.Robolectric.buildActivity(androidx.activity.ComponentActivity::class.java).setup().get()
        val received = androidx.compose.runtime.mutableStateOf(false)
        val sizes = mutableMapOf<String, IntSize>()
        val photos = listOf("tall" to (10 to 100), "wide" to (100 to 10), "ordinary" to (60 to 40)).map { (name, dimensions) ->
            val (w, h) = dimensions
            val file = LinkedFile(MediaKind.IMAGE, "fixture", null, "/$name", 100, "1")
            file to Preview(Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).asImageBitmap(), Preview.Facts(w, h))
        }
        activity.setContent {
            val density = LocalDensity.current
            androidx.compose.foundation.layout.Column {
                for ((file, preview) in photos) {
                    Box(Modifier.onSizeChanged { size ->
                        sizes[file.name] = IntSize((size.width / density.density).toInt(), (size.height / density.density).toInt())
                    }) {
                        LinkedTile(file, 120.dp, 300.dp, named = false, got = if (received.value) preview else null)
                    }
                }
            }
        }
        settle()
        assertEquals(List(3) { IntSize(160, 120) }, photos.map { sizes[it.first.name] })
        received.value = true
        settle()
        assertEquals(IntSize(60, 120), sizes["tall"])
        assertEquals(IntSize(288, 120), sizes["wide"])
        assertEquals(IntSize(180, 120), sizes["ordinary"])
        activity.finish()
    }

    /** What's read or decoded on another thread, waited for: real time, and the main thread's. */
    private fun wait(what: String, done: () -> Boolean) {
        for (i in 0 until 500) {
            org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(32))
            if (done()) return
            Thread.sleep(10)
        }
        org.junit.Assert.fail(what)
    }

    @Test fun composedOffscreenStripsWaitForVerticalScroll() {
        freshCompose()
        val activity = org.robolectric.Robolectric.buildActivity(androidx.activity.ComponentActivity::class.java).setup().get()
        val scroll = LazyListState()
        val sent = LazyListState()
        val linked = LazyListState()
        val images = List(300) { HeldPicture("station-$it") }
        val files = images.map { Sent("image", "image", "image/png", it) }
        val links = List(300) { LinkedFile(MediaKind.IMAGE, "vertical", null, "/$it.png", 100, "1") }
        val reads = java.util.concurrent.ConcurrentHashMap.newKeySet<Int>()
        val fetched = java.util.concurrent.ConcurrentHashMap.newKeySet<Int>()
        var dp = 1f
        activity.setContent {
            dp = LocalDensity.current.density
            LazyColumn(Modifier.width(210.dp).height(360.dp), state = scroll) {
                item {
                    Column {
                        Spacer(Modifier.height(600.dp))
                        Attachments(files, "vertical", sent) { reads.add(images.indexOf(it)); null }
                        LinkedStrip(links, linked) { file, _, _, _ -> fetched.add(links.indexOf(file)); null }
                    }
                }
            }
        }
        settle()
        assertTrue(sent.layoutInfo.visibleItemsInfo.isNotEmpty())
        assertTrue(linked.layoutInfo.visibleItemsInfo.isNotEmpty())
        assertTrue(reads.isEmpty() && fetched.isEmpty())
        fun move(distance: Float) {
            scroll.dispatchRawDelta(distance * dp)
            settle()
            // Dispatch the pre-draw pass after the item moves in its parent layer.
            val view = activity.window.decorView
            view.viewTreeObserver.dispatchOnPreDraw()
            view.draw(android.graphics.Canvas(Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)))
            settle()
        }
        move(320f)
        wait("the first sent pictures read") { reads.size >= 3 }
        assertEquals(setOf(0, 1, 2), reads.toSet())
        assertTrue(fetched.isEmpty())
        move(500f)
        wait("the linked pictures seen fetched") { fetched.size >= linked.layoutInfo.visibleItemsInfo.size }
        assertEquals(linked.layoutInfo.visibleItemsInfo.map { it.index }.toSet(), fetched.toSet())
        assertTrue(fetched.isNotEmpty())
        activity.finish()
    }

    @OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
    @Test fun stripRequestsOnlyVisiblePictures() {
        freshCompose()
        val activity = org.robolectric.Robolectric.buildActivity(androidx.activity.ComponentActivity::class.java).setup().get()
        class Neighbour : LazyListPrefetchStrategy {
            val requests = mutableListOf<PrefetchRequest>()
            override val prefetchScheduler = object : PrefetchScheduler {
                override fun schedulePrefetch(prefetchRequest: PrefetchRequest) { requests.add(prefetchRequest) }
            }
            override fun LazyListPrefetchScope.onScroll(delta: Float, layoutInfo: LazyListLayoutInfo) {
                schedulePrefetch(layoutInfo.visibleItemsInfo.last().index + 1)
            }
            override fun LazyListPrefetchScope.onVisibleItemsUpdated(layoutInfo: LazyListLayoutInfo) {}
            override fun NestedPrefetchScope.onNestedPrefetch(firstVisibleItemIndex: Int) {}
            fun precompose() {
                assertTrue(requests.isNotEmpty())
                val budget = object : PrefetchRequestScope { override fun availableTimeNanos() = Long.MAX_VALUE }
                requests.toList().forEach { request -> with(request) { while (budget.execute()) Unit } }
                requests.clear()
            }
        }
        val a = Neighbour()
        val b = Neighbour()
        val sent = LazyListState(prefetchStrategy = a)
        val linked = LazyListState(prefetchStrategy = b)
        val images = List(300) { HeldPicture(java.util.Base64.getEncoder().encodeToString("fixture-$it".toByteArray())) }
        val files = images.map { Sent("image", "image", "image/png", it) }
        val links = List(300) { LinkedFile(MediaKind.IMAGE, "fixture", null, "/$it.png", 100, "1") }
        val reads = java.util.concurrent.ConcurrentHashMap.newKeySet<Int>()
        val fetched = java.util.concurrent.ConcurrentHashMap.newKeySet<Int>()
        val mixed = androidx.compose.runtime.mutableStateOf(false)
        var dp = 1f
        activity.setContent {
            dp = LocalDensity.current.density
            androidx.compose.foundation.layout.Column(Modifier.width(210.dp)) {
                Attachments(if (!mixed.value) files else files.take(2) + List(6) {
                    Sent("file", "Document-$it.pdf", "application/pdf", null)
                }, "sample", sent) { reads.add(images.indexOf(it)); null }
                LinkedStrip(links, linked) { file, _, _, _ -> fetched.add(links.indexOf(file)); null }
            }
        }
        settle()
        wait("the first pictures read") { reads.size >= 3 }
        assertEquals(setOf(0, 1, 2), reads.toSet())
        assertNotNull(ImageSpots.rects[links.first().key])
        assertNull(ImageSpots.rects["you:sample:0"])
        val linkedHeight = linked.layoutInfo.viewportSize.height
        sent.dispatchRawDelta(120f * dp)
        linked.dispatchRawDelta(120f * dp)
        settle()
        a.precompose()
        b.precompose()
        settle()
        fun throughLast(row: LazyListState) = (0..row.layoutInfo.visibleItemsInfo.last().index).toSet()
        wait("each picture passed read") { reads.size >= throughLast(sent).size && fetched.size >= throughLast(linked).size }
        assertEquals(throughLast(sent), reads.toSet())
        assertEquals(throughLast(linked), fetched.toSet())
        linked.dispatchRawDelta(600f * dp)
        settle()
        assertTrue(linked.firstVisibleItemIndex > 0)
        assertNull(ImageSpots.rects[links.first().key])
        assertEquals(linkedHeight, linked.layoutInfo.viewportSize.height)
        mixed.value = true
        settle()
        sent.dispatchRawDelta(400f * dp)
        settle()
        assertTrue(sent.firstVisibleItemIndex >= 2)
        assertEquals(96, (sent.layoutInfo.viewportSize.height / dp).toInt())
    }

    @Test fun drawnOnceForEachPictureAndSize() {
        val cache = PictureCache("test.drawn", 1 shl 24)
        val asked = ArrayList<String>()
        val key = androidx.compose.runtime.mutableStateOf("a")
        var got: Decoded? = null
        freshCompose()
        val activity = org.robolectric.Robolectric.buildActivity(androidx.activity.ComponentActivity::class.java).setup().get()
        activity.setContent { got = drawnPicture(cache, key.value, 100, ::maxOf) { asked.add(key.value); if (key.value == "none") null else png(300, 200) } }
        wait("decoded") { got != null }
        assertEquals(100 to 67, got!!.picture!!.let { it.width to it.height })
        key.value = "none" // (another picture in its place: never the last one's)
        wait("none to be had") { got != null && got!!.picture == null }
        key.value = "a"
        wait("back") { got?.picture != null }
        assertEquals(listOf("a", "none"), asked)
        assertNotNull(cache.get("a@100"))
    }

    @Test fun letGoAsAndroidAsks() {
        val gone = ArrayList<String>()
        PictureMemory.add(fetched = false) { gone.add("quick") }
        PictureMemory.add(fetched = true) { gone.add("fetched") }
        val c = PictureCache("test.trimmed", 1 shl 20)
        c.put("a", Bitmap.createBitmap(10, 10, Bitmap.Config.ARGB_8888).asImageBitmap())
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW)
        assertNotNull(c.get("a"))
        assertTrue(gone.isEmpty())
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        assertNull(c.get("a"))
        assertEquals(listOf("quick"), gone)
        gone.clear()
        PictureMemory.trim(android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
        assertEquals(listOf("quick", "fetched"), gone)
    }
}
