package dev.baude.android

import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.os.Process
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** What this app holds, in a memory snapshot (baudelib/memsnap.py's, the phone's way; a TelemetryMemory row):
 * Runtime's heap, Debug's native heap and Debug.MemoryInfo's summary (its PSS by kind), the last level Android asked it
 * to trim its memory to, and what each of its caches and lists holds, as they've registered (hold: a name, how many,
 * about how many bytes), each with its change since the snapshot before. TelemetryStore takes one with its process's
 * sample: every 30 seconds in front, every 2 minutes behind, none while it's frozen. */
object MemorySnap {
    class Held(val count: Long, val bytes: Long? = null)

    private val main = Handler(Looper.getMainLooper())
    // (registered: read on the main thread, where they change. With no lock: take holds its own while it waits for that thread)
    private val holds = ConcurrentHashMap<String, () -> Held>()
    private var before: Map<String, Held>? = null
    @Volatile var trim: Int? = null // (the last onTrimMemory's level, since the app started)
        private set
    private val SUMMARY = listOf("java-heap" to "pss_java", "native-heap" to "pss_native", "code" to "pss_code",
        "stack" to "pss_stack", "graphics" to "pss_graphics", "private-other" to "pss_private_other",
        "system" to "pss_system", "total-pss" to "pss_total")

    /** A cache or list of the app's, counted in each snapshot from now (on the main thread): how many it holds and, if
     * it knows, about how many bytes. */
    fun hold(name: String, what: () -> Held) {
        holds[name] = what
    }

    /** As PhoneHost starts: trim levels heard, and the Mesh's and the cache's holdings registered. */
    fun start(ctx: Context) {
        ctx.registerComponentCallbacks(object : ComponentCallbacks2 {
            override fun onTrimMemory(level: Int) {
                trim = level
                PictureMemory.trim(level)
            }
            override fun onConfigurationChanged(newConfig: Configuration) {}
            @Deprecated("") override fun onLowMemory() {}
        })
        hold("mesh.hosts") { Held(Mesh.hosts.size.toLong()) }
        hold("mesh.sessions") { Held(Mesh.sessions.values.sumOf { it.size }.toLong()) }
        hold("mesh.pictures") { Held(Mesh.pictures.size.toLong(), Mesh.pictures.values.sumOf { b -> b?.let { it.width.toLong() * it.height * 4 } ?: 0L }) }
        hold("chat.lines") { Held(Mesh.opened.sumOf { it.lines.size }.toLong() + Meta.chat.lines.size) }
        hold("chat.queued") { Held(Mesh.opened.sumOf { it.queued.size }.toLong() + Meta.chat.queued.size) }
        hold("chat.calls") { Held((Mesh.opened + Meta.chat).sumOf { it.calls.byId.size }.toLong() + Meta.calls.size) }
        hold("chat.pictures_on_disk") { Held(HeldPicture.held()) }
        hold("link_cache.sessions") { Held(LinkCache.held()) }
    }

    /** What's registered, each read on the main thread (none if it doesn't answer within a second: stalled). */
    private fun holdings(): Map<String, Held> {
        val these = holds.toList()
        val out = LinkedHashMap<String, Held>()
        if (Looper.myLooper() == Looper.getMainLooper()) {
            for ((name, what) in these) try { out[name] = what() } catch (_: Exception) {}
            return out
        }
        val done = CountDownLatch(1)
        main.post {
            for ((name, what) in these) try { out[name] = what() } catch (_: Exception) {}
            done.countDown()
        }
        return if (done.await(1, TimeUnit.SECONDS)) synchronized(out) { LinkedHashMap(out) } else emptyMap()
    }

    /** The holdings as kept (TelemetryHeld each), each with its change since before (null: the first snapshot), the
     * most numerous first. */
    fun held(now: Map<String, Held>, before: Map<String, Held>?): JSONArray = JSONArray(now.entries
        .sortedWith(compareBy({ -it.value.count }, { it.key })).map { (name, h) ->
            val was = before?.let { it[name] ?: Held(0, 0) }
            JSONObject().put("name", name).put("count", h.count).put("bytes", h.bytes ?: JSONObject.NULL)
                .put("count_change", was?.let { h.count - it.count } ?: JSONObject.NULL)
                .put("bytes_change", was?.let { w -> h.bytes?.let { it - (w.bytes ?: 0) } } ?: JSONObject.NULL)
        })

    /** The app's memory totals ([name, bytes]: TelemetryTotal's names): Runtime's heap, Debug's native heap, and
     * Debug.MemoryInfo's PSS by kind (its stats in kB). */
    fun totals(): List<Pair<String, Long>> {
        val rt = Runtime.getRuntime()
        val out = arrayListOf("java_used" to rt.totalMemory() - rt.freeMemory(), "java_max" to rt.maxMemory(),
            "native_allocated" to Debug.getNativeHeapAllocatedSize(), "native_size" to Debug.getNativeHeapSize())
        val mi = Debug.MemoryInfo()
        Debug.getMemoryInfo(mi)
        for ((stat, name) in SUMMARY) mi.getMemoryStat("summary.$stat")?.toLongOrNull()?.let { out.add(name to it * 1024) }
        return out
    }

    /** A snapshot now (off the main thread: Debug.getMemoryInfo reads the process's maps). */
    @Synchronized
    fun take(now: Double = System.currentTimeMillis() / 1000.0): JSONObject {
        val began = System.nanoTime()
        val totals = try { totals() } catch (_: Exception) { emptyList() }
        val holding = holdings()
        val row = JSONObject().put("at", now).put("app", "phone").put("pid", Process.myPid())
            .put("trim", trim ?: JSONObject.NULL)
            .put("totals", JSONArray(totals.map { (k, v) -> JSONObject().put("name", k).put("bytes", v) }))
            .put("held", held(holding, before))
        before = holding
        return row.put("took", Math.round((System.nanoTime() - began) / 1e5) / 1e4)
    }

    // ---- as the Telemetry page shows them (memsnap.by_process, growing, said_count: the same)
    class Shown(val app: String, val pid: Long?, val totals: Map<String, Long>, val objects: Long?, val trim: Long?,
                val grew: List<Triple<String, Long, Long>>, val sites: List<Msg.TelemetrySite>)

    /** What grew most over rows (one process's, in time order): (name, count change, bytes change), the most count
     * first, each one's changes after the first row added up. */
    fun growing(rows: List<Msg.TelemetryMemory>, n: Int = 8): List<Triple<String, Long, Long>> {
        val got = LinkedHashMap<String, LongArray>()
        for (r in rows.drop(1)) for (h in r.held.orEmpty()) {
            val g = got.getOrPut(h.name.orEmpty()) { LongArray(2) }
            g[0] += h.countChange?.toLong() ?: 0
            g[1] += h.bytesChange?.toLong() ?: 0
        }
        return got.entries.filter { it.value[0] > 0 || it.value[1] > 0 }
            .sortedWith(compareBy({ -it.value[0] }, { -it.value[1] }, { it.key }))
            .take(n).map { Triple(it.key, it.value[0], it.value[1]) }
    }

    private val ORDER = listOf("host", "baude", "record", "phone")

    /** rows (any processes', in time order) a process each, as its latest snapshot has it, with what grew most. */
    fun byProcess(rows: List<Msg.TelemetryMemory>, n: Int = 8): List<Shown> =
        rows.groupBy { it.app.orEmpty() to it.pid?.toLong() }.entries
            .sortedWith(compareBy({ ORDER.indexOf(it.key.first).let { i -> if (i < 0) 9 else i } }, { it.key.second ?: 0L }))
            .map { (k, these) ->
                val last = these.last()
                Shown(k.first, k.second, last.totals.orEmpty().associate { it.name.orEmpty() to (it.bytes?.toLong() ?: 0L) },
                    last.objects?.toLong(), last.trim?.toLong(), growing(these, n),
                    last.sites.orEmpty().filter { (it.bytesChange?.toLong() ?: 0) > 0 }
                        .sortedByDescending { it.bytesChange?.toLong() ?: 0 }.take(n))
            }

    /** A count as the page says it: 950, 12.3k, 1.2M. */
    fun saidCount(n: Long): String = when {
        kotlin.math.abs(n) >= 1_000_000 -> String.format(java.util.Locale.ROOT, "%.1fM", n / 1e6)
        kotlin.math.abs(n) >= 10_000 -> String.format(java.util.Locale.ROOT, "%.1fk", n / 1e3)
        else -> String.format(java.util.Locale.ROOT, "%,d", n)
    }
}
