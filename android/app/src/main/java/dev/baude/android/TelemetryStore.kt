package dev.baude.android

import android.app.ActivityManager
import android.content.Context
import android.os.Process
import android.system.Os
import android.system.OsConstants
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

/** This phone's host's telemetry: what this app saw done in chats (the telemetry
 * op's events), its links' drops, failed tries and comebacks and what the phone did (its links), its own turns' ends, samples of the phone and this app's process every SAMPLE_S while it's on, read
 * back over a stretch by telemetry_read and switched by telemetry_set; what the app holds (MemorySnap's snapshots) with its
 * process's samples. Kept in the app's folder, phone/telemetry/
 * <events|metrics|counters|links|memory>/YYYY-MM-DD.jsonl (this phone's time) and phone/telemetry/state.json. The phone
 * profiles nothing. Nothing here is sent anywhere. */
object TelemetryStore {
    private const val SAMPLE_S = 5L
    private const val PROCS_TICKS = 6L // (its process every 30 seconds)
    private const val LIMIT = 5000
    private const val ERRORS_KEPT = 1000 // (errors kept: the latest by when they last happened)
    private val KEEP = mapOf("events" to 400L, "metrics" to 30L, "profiles" to 30L, "errors" to 90L, "counters" to 90L,
        "links" to 90L, "memory" to 90L)
    private val LINK_KINDS = setOf("down", "failed", "up", "front", "back", "screen_on", "screen_off", "idle_on", "idle_off",
        "network", "frozen")
    private val LINK_PLACES = setOf("direct", "lan", "relay", "mesh")
    private val LINK_REASONS = setOf("let_go", "silent", "eof", "server_closed", "socket", "timeout", "refused", "dns", "auth",
        "key", "no_route", "hello_refused")
    private val LINK_CAUSES = setOf("network_lost", "network_changed", "frozen", "idle", "background", "screen_off")
    private val KINDS = setOf("chat_opened", "chat_front", "chat_left", "turn_sent", "turn_ended")
    private val APPS = setOf("baude", "record", "phone")
    /** A turn's tokens, each kind apart, and usage's names for an event's tokens. */
    val TOKENS = arrayOf("tokens_input", "tokens_cache_write", "tokens_cache_read", "tokens_out")
    private val NAMES = mapOf("tokens_input" to "input", "tokens_cache_write" to "cache_write",
        "tokens_cache_read" to "cache_read", "tokens_out" to "output", "tokens_in" to "input_with_cache")
    private val work = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "telemetry").apply { isDaemon = true } }
    private var sampling: ScheduledFuture<*>? = null
    private var root: File? = null
    private var hostId = ""
    private var pruned: LocalDate? = null
    private var cpuBefore: Pair<Long, Long>? = null // (when, this process's CPU ms: the sample before's)
    @Volatile var on = true
        private set
    @Volatile private var front: Set<Pair<String, String>> = emptySet() // (this phone's app's chats in front (either
    // pane), as each chat_front said, till its chat_left: Info's front)

    private fun dir() = File(root!!, "telemetry")
    /** The version of this app's code, on each row it makes: its commit and wire version. */
    private val ver = JSONObject().put("commit", BuildConfig.COMMIT.take(12).ifEmpty { null } ?: JSONObject.NULL)
        .put("wire", WireConstants.VERSION)
    private var errs: LinkedHashMap<String, JSONObject>? = null // (errors.json's, as read: by process and fingerprint)
    private val LATEST = listOf("message", "file", "line", "function", "stack", "commit", "wire", "screen", "part",
        "wire_op", "code", "crumbs", "trace") // (an error's, as it was the last time)

    /** As PhoneHost starts: its state read, sampling started if it's on, and a crash as the app last went kept. */
    @Synchronized
    fun start(phoneRoot: File, id: String) {
        root = phoneRoot
        hostId = id
        MemorySnap.start(PhoneHost.ctx)
        on = try { JSONObject(File(dir(), "state.json").readText()).optBoolean("on", true) } catch (_: Exception) { true }
        if (on) run()
        PhoneErrors.crashed()?.let { if (on) keepErrors(listOf(it), "phone", null) }
    }

    private fun run() {
        if (sampling == null) sampling = work.scheduleWithFixedDelay({ tick() }, SAMPLE_S, SAMPLE_S, TimeUnit.SECONDS)
    }

    /** The wire's TelemetryState: on or off; nothing profiled here. */
    fun state(): JSONObject = JSONObject().put("on", on).put("line_profiler", false).put("line_profiling", false)
        .put("profiling", JSONArray())

    /** telemetry_set's: on or off (profiling isn't on this phone: an error, if it's asked for). */
    @Synchronized
    fun set(msg: JSONObject): String? {
        val m = Msg.TelemetrySet.from(msg)
        if (m.lineProfiling == true || m.app != null && !m.functions.isNullOrEmpty()) return Wording.Telemetry.noProfiling
        m.on?.let { now ->
            if (now != on) {
                on = now
                if (on) run() else { sampling?.cancel(false); sampling = null; cpuBefore = null; front = emptySet() }
            }
        }
        dir().mkdirs()
        File(dir(), "state.json").writeText(JSONObject().put("on", on).toString())
        return null
    }

    /** An app's telling (this phone's app's): its events kept, while it's on. */
    fun keep(msg: JSONObject) {
        if (!on) return
        val app = msg.optString("app").takeIf { it in APPS } ?: return
        val told = JSONObject().put("commit", msg.optString("commit").takeIf { !msg.isNull("commit") && it.isNotEmpty() }?.take(12)
            ?: JSONObject.NULL).put("wire", (msg.opt("wire") as? Number)?.toInt() ?: JSONObject.NULL)
        msg.optJSONArray("errors")?.let { keepErrors(it.list(), app, told) }
        msg.optJSONObject("counters")?.let { c -> counters(c, app)?.let { write("counters", listOf(it.put("commit", told.get("commit"))
            .put("wire", told.get("wire")))) } }
        val rows = msg.optJSONArray("events").list().take(1000).mapNotNull { e -> event(e, app)?.also { r ->
            r.put("commit", told.get("commit")).put("wire", told.get("wire")) } }
        write("events", rows)
        write("links", msg.optJSONArray("links").list().take(1000).mapNotNull { link(it, app)?.put("commit", told.get("commit"))
            ?.put("wire", told.get("wire")) })
        if (follow(rows)) PhoneHost.changed() // (every head told: none notifies of the chat in front)
    }

    /** The chat in front followed through what's told: whether it's changed. */
    @Synchronized
    private fun follow(rows: List<JSONObject>): Boolean {
        val before = front
        for (e in rows) {
            val chat = e.getString("host") to e.getString("session")
            if (e.getString("kind") == "chat_front") front = front + chat
            else if (e.getString("kind") == "chat_left") front = front - chat
        }
        return front != before
    }

    /** Errors told: each added to what's kept of it, by its process and
     * fingerprint, written at once (they're few). told: the telling's version, for one that doesn't say its own. */
    @Synchronized
    fun keepErrors(errors: List<JSONObject>, app: String, told: JSONObject?) {
        val kept = errors()
        for (e in errors.take(500)) {
            val fp = e.optString("fingerprint").takeIf { it.isNotEmpty() } ?: continue
            if (e.optString("type").isEmpty() || e.optInt("count", 0) < 1 || e.opt("first") !is Number || e.opt("last") !is Number) continue
            val r = JSONObject(e.toString()).put("app", app)
            if (told != null && (r.isNull("commit") || !r.has("commit")) && (r.isNull("wire") || !r.has("wire")))
                r.put("commit", told.opt("commit")).put("wire", told.opt("wire"))
            if (!r.has("first_commit") || r.isNull("first_commit")) r.put("first_commit", r.opt("commit") ?: JSONObject.NULL)
            val key = "$app:$fp"
            val got = kept[key]
            if (got == null) { kept[key] = r; continue }
            if (r.getDouble("last") >= got.getDouble("last")) for (k in LATEST) got.put(k, r.opt(k) ?: JSONObject.NULL)
            got.put("count", got.getInt("count") + r.getInt("count")).put("first", minOf(got.getDouble("first"), r.getDouble("first")))
                .put("last", maxOf(got.getDouble("last"), r.getDouble("last")))
        }
        val old = System.currentTimeMillis() / 1000.0 - KEEP.getValue("errors") * 86400
        kept.entries.removeAll { it.value.optDouble("last", 0.0) < old }
        if (kept.size > ERRORS_KEPT) kept.entries.sortedByDescending { it.value.optDouble("last", 0.0) }.drop(ERRORS_KEPT)
            .forEach { kept.remove(it.key) }
        if (root == null) return
        dir().mkdirs()
        val tmp = File(dir(), "errors.json.tmp")
        tmp.writeText(JSONObject().put("errors", JSONArray(kept.values.toList())).toString())
        tmp.renameTo(File(dir(), "errors.json"))
    }

    private fun errors(): LinkedHashMap<String, JSONObject> = errs ?: LinkedHashMap<String, JSONObject>().also { m ->
        try {
            JSONObject(File(dir(), "errors.json").readText()).optJSONArray("errors").list()
                .forEach { m["${it.optString("app")}:${it.optString("fingerprint")}"] = it }
        } catch (_: Exception) {
        }
        errs = m
    }

    /** A told row of counts as it's kept, or null. */
    private fun counters(row: JSONObject, app: String): JSONObject? {
        val at = (row.opt("at") as? Number)?.toDouble() ?: return null
        val from = (row.opt("from") as? Number)?.toDouble() ?: return null
        val counts = row.optJSONArray("counts").list().take(2000).filter {
            it.optString("kind") in setOf("part", "menu", "screen", "op", "callback", "function", "subprocess") && it.optString("name").isNotEmpty()
                && it.opt("count") is Number && it.opt("seconds") is Number }
        if (counts.isEmpty()) return null
        return JSONObject().put("at", at).put("from", from).put("app", app).put("counts", JSONArray(counts))
    }

    /** Rows of counts added up: by process, kind and name, the most times first. */
    fun counted(rows: List<JSONObject>): List<JSONObject> {
        val out = LinkedHashMap<Triple<String, String, String>, DoubleArray>()
        for (r in rows) for (c in r.optJSONArray("counts").list()) {
            val got = out.getOrPut(Triple(r.optString("app"), c.optString("kind"), c.optString("name"))) { DoubleArray(3) }
            got[0] += c.optDouble("count"); got[1] += c.optDouble("seconds"); got[2] = maxOf(got[2], c.optDouble("max", 0.0))
        }
        return out.entries.sortedWith(compareBy({ -it.value[0] }, { -it.value[1] })).map { (k, v) ->
            JSONObject().put("app", k.first).put("kind", k.second).put("name", k.third).put("count", v[0].toLong())
                .put("seconds", v[1]).put("max", if (v[2] > 0) v[2] else JSONObject.NULL) }
    }

    /** The errors that happened from start to end, the last to happen first, the latest limit of them. */
    @Synchronized
    fun errorRows(start: Double, end: Double, limit: Int): List<JSONObject> = errors().values
        .filter { it.optDouble("last") >= start && it.optDouble("first") <= end }.sortedByDescending { it.optDouble("last") }
        .take(limit)

    /** The chats in front on this phone now (Info's front, a TelemetryFront each): what no head notifies of. */
    fun fronts(): JSONArray = JSONArray(front.map { (h, s) -> JSONObject().put("host", h).put("session", s)
        .put("operator", Operators.id ?: JSONObject.NULL) })

    private fun event(e: JSONObject, app: String): JSONObject? {
        val kind = e.optString("kind").takeIf { it in KINDS } ?: return null
        val at = (e.opt("at") as? Number)?.toDouble() ?: return null
        val host = e.optString("host").takeIf { it.isNotEmpty() } ?: return null
        val session = e.optString("session").takeIf { it.isNotEmpty() } ?: return null
        val out = JSONObject().put("at", Math.round(at * 1000) / 1000.0).put("app", app).put("kind", kind)
            .put("host", host.take(200)).put("session", session.take(200))
        for (k in listOf("turn", "model", "effort", "operator")) e.optString(k).takeIf { !e.isNull(k) && it.isNotEmpty() }?.let { out.put(k, it.take(200)) }
        (e.opt("seconds") as? Number)?.toDouble()?.takeIf { it >= 0 }?.let { out.put("seconds", Math.round(it * 1000) / 1000.0) }
        for (k in listOf(*TOKENS, "tokens_in")) (e.opt(k) as? Number)?.toLong()?.takeIf { it >= 0 }?.let { out.put(k, it) }
        return out
    }

    /** A told link row as it's kept, or null. */
    fun link(x: JSONObject, app: String): JSONObject? {
        val kind = x.optString("kind").takeIf { it in LINK_KINDS } ?: return null
        val at = (x.opt("at") as? Number)?.toDouble() ?: return null
        val out = JSONObject().put("at", Math.round(at * 1000) / 1000.0).put("app", app).put("kind", kind)
        for (k in listOf("host", "name", "error", "said", "network", "network_before", "trace"))
            (x.opt(k) as? String)?.takeIf { it.isNotEmpty() }?.let { out.put(k, it.take(200)) }
        for ((k, known) in listOf("place" to LINK_PLACES, "reason" to LINK_REASONS, "cause" to LINK_CAUSES))
            (x.opt(k) as? String)?.takeIf { it in known }?.let { out.put(k, it) }
        for (k in listOf("up_seconds", "down_seconds", "frozen_seconds"))
            (x.opt(k) as? Number)?.toDouble()?.takeIf { it >= 0 }?.let { out.put(k, Math.round(it * 1000) / 1000.0) }
        (x.opt("attempts") as? Number)?.toLong()?.takeIf { it >= 0 }?.let { out.put("attempts", it) }
        for (k in listOf("screen", "front", "idle")) (x.opt(k) as? Boolean)?.let { out.put(k, it) }
        return out
    }

    /** A turn of one of this phone's sessions ended: the host's own turn_ended (what tokens are added up from): operator, whose message began it. */
    fun turn(session: String, seconds: Double, model: String?, effort: String?, tokens: LongArray,
             operator: String?, turn: String) {
        if (!on) return
        event(JSONObject().put("at", System.currentTimeMillis() / 1000.0).put("kind", "turn_ended").put("host", hostId)
            .put("session", session).put("seconds", seconds).put("operator", operator ?: JSONObject.NULL).put("turn", turn).put("model", model ?: JSONObject.NULL)
            .put("effort", effort ?: JSONObject.NULL).apply { TOKENS.forEachIndexed { i, k -> put(k, tokens[i]) } }, "phone")
            ?.let { write("events", listOf(it.put("app", "host"))) }
    }

    private fun day(at: Double) = Instant.ofEpochMilli((at * 1000).toLong()).atZone(ZoneId.systemDefault()).toLocalDate()

    @Synchronized
    private fun write(kind: String, rows: List<JSONObject>) {
        if (rows.isEmpty() || root == null) return
        for (r in rows) if (!r.has("wire")) r.put("commit", ver.get("commit")).put("wire", ver.get("wire")) // (the host's own)
        val where = File(dir(), kind).apply { mkdirs() }
        for ((d, these) in rows.groupBy { day(it.getDouble("at")) })
            File(where, "$d.jsonl").appendText(these.joinToString("") { "$it\n" })
        val today = LocalDate.now()
        if (pruned != today) {
            pruned = today
            for (f in File(dir(), "metrics").listFiles().orEmpty()) { // (old samples rolled up: a row a minute, then an hour)
                val d = try { LocalDate.parse(f.name.removeSuffix(".jsonl")) } catch (_: Exception) { continue }
                val span = if (d.plusDays(7).isBefore(today)) 3600 else if (d.plusDays(1).isBefore(today)) 60 else 0
                if (span > 0) try { roll(f, span) } catch (_: Exception) {}
            }
            for (f in File(dir(), "memory").listFiles().orEmpty()) { // (old snapshots: a row each 10 minutes, then an hour)
                val d = try { LocalDate.parse(f.name.removeSuffix(".jsonl")) } catch (_: Exception) { continue }
                val span = if (d.plusDays(7).isBefore(today)) 3600 else if (d.plusDays(1).isBefore(today)) 600 else 0
                if (span > 0) try { rollMemory(f, span) } catch (_: Exception) {}
            }
            for ((k, days) in KEEP) for (f in File(dir(), k).listFiles().orEmpty()) {
                val d = try { LocalDate.parse(f.name.removeSuffix(".jsonl")) } catch (_: Exception) { continue }
                if (d.plusDays(days).isBefore(today)) f.delete()
            }
        }
    }

    /** A day file of samples rolled up to a row each span seconds, unless it is: the
     * numbers their mean, the pressure the worst, the process's CPU and memory their mean. */
    private fun roll(f: File, span: Int) {
        val rows = f.readLines().mapNotNull { try { JSONObject(it) } catch (_: Exception) { null } }
        if (rows.isEmpty() || rows.all { it.optInt("span", 0) >= span }) return
        fun mean(xs: List<Double>) = if (xs.isEmpty()) null else xs.sum() / xs.size
        fun nums(these: List<JSONObject>, k: String) = these.mapNotNull { (it.opt(k) as? Number)?.toDouble() }
        val out = rows.groupBy { Triple((it.getDouble("at") / span).toLong(), it.opt("commit")?.toString(), it.opt("wire")?.toString()) }
            .toSortedMap(compareBy({ it.first }, { it.second }, { it.third })).map { (key, these) ->
                val o = JSONObject().put("at", key.first * span).put("span", span).put("load", JSONObject.NULL)
                    .put("commit", these.last().opt("commit") ?: JSONObject.NULL).put("wire", these.last().opt("wire") ?: JSONObject.NULL)
                for (k in listOf("memory_total", "memory_used", "swap_total", "swap_used")) o.put(k, mean(nums(these, k))?.toLong() ?: JSONObject.NULL)
                o.put("memory_stall", JSONObject.NULL)
                o.put("memory_pressure", if (these.any { it.optString("memory_pressure") == "critical" }) "critical" else "normal")
                val procs = these.flatMap { it.optJSONArray("procs").list() }.groupBy { it.optString("app") to it.optLong("pid") }
                if (procs.isNotEmpty()) o.put("procs", JSONArray(procs.map { (k, ps) -> JSONObject().put("app", k.first).put("pid", k.second)
                    .put("cpu", mean(nums(ps, "cpu"))?.let { Math.round(it * 10) / 10.0 } ?: JSONObject.NULL)
                    .put("rss", mean(nums(ps, "rss"))?.toLong() ?: JSONObject.NULL) }))
                o
            }
        val tmp = File(f.path + ".tmp")
        tmp.writeText(out.joinToString("") { "$it\n" })
        tmp.renameTo(f)
    }

    /** A day file of memory snapshots rolled up to a row each span seconds a process, unless
     * it is: the totals their mean, the trim level the worst, what's held as the last had it, its changes added up. */
    private fun rollMemory(f: File, span: Int) {
        val rows = f.readLines().mapNotNull { try { JSONObject(it) } catch (_: Exception) { null } }
        if (rows.isEmpty() || rows.all { it.optInt("span", 0) >= span }) return
        File(f.path + ".tmp").apply { writeText(rollMemory(rows, span).joinToString("") { "$it\n" }) }.renameTo(f)
    }

    fun rollMemory(rows: List<JSONObject>, span: Int): List<JSONObject> = rows.sortedBy { it.getDouble("at") }
        .groupBy { listOf((it.getDouble("at") / span).toLong(), it.optString("app"), it.opt("pid")?.toString(),
            it.opt("commit")?.toString(), it.opt("wire")?.toString()) }.entries
        .sortedWith(compareBy({ it.key[0] as Long }, { it.key.drop(1).toString() })).map { (key, these) ->
            val last = these.last()
            val o = JSONObject().put("at", (key[0] as Long) * span).put("span", span).put("app", last.optString("app"))
                .put("commit", last.opt("commit") ?: JSONObject.NULL).put("wire", last.opt("wire") ?: JSONObject.NULL)
            last.opt("pid")?.let { o.put("pid", it) }
            these.mapNotNull { (it.opt("took") as? Number)?.toDouble() }.takeIf { it.isNotEmpty() }?.let { o.put("took", Math.round(it.average() * 1e4) / 1e4) }
            these.mapNotNull { (it.opt("trim") as? Number)?.toInt() }.maxOrNull()?.let { o.put("trim", it) }
            val totals = LinkedHashMap<String, MutableList<Long>>()
            for (r in these) for (t in r.optJSONArray("totals").list()) totals.getOrPut(t.optString("name")) { ArrayList() }.add(t.optLong("bytes"))
            o.put("totals", JSONArray(totals.map { (n, bs) -> JSONObject().put("name", n).put("bytes", bs.sum() / bs.size) }))
            val held = LinkedHashMap<String, JSONObject>()
            for (r in these) for (h in r.optJSONArray("held").list()) {
                val got = held[h.optString("name")]
                val x = JSONObject(h.toString())
                for (k in listOf("count_change", "bytes_change")) if (got != null && !got.isNull(k) && got.has(k))
                    x.put(k, got.getLong(k) + (if (x.isNull(k)) 0L else x.optLong(k)))
                held[h.optString("name")] = x
            }
            val lastNames = last.optJSONArray("held").list().map { it.optString("name") }.toSet()
            o.put("held", JSONArray(held.values.filter { it.optString("name") in lastNames || it.optLong("count_change", 0) != 0L }))
        }

    private var ticks = 0L

    /** Every SAMPLE_S: the phone sampled (every 6th tick with this app in the background: nobody's at it), its
     * process with it every PROCS_TICKS (4 times as seldom in the background). */
    private fun tick() {
        val away = !Telemetry.inFront()
        ticks++
        if (away && ticks % 6 != 0L) return
        val procs = ticks % (if (away) PROCS_TICKS * 4 else PROCS_TICKS) == 0L || cpuBefore == null
        sampleNow(procs)
        if (procs) try { write("memory", listOf(MemorySnap.take())) } catch (_: Exception) {} // (what it holds, with them)
    }

    /** One sample: the phone's memory, swap and low memory, and (procs) this app's process (its host too) CPU and
     * memory. No load average: Android keeps it from apps. */
    private fun sampleNow(procs: Boolean) {
        try {
            val now = System.currentTimeMillis()
            val cpu = Process.getElapsedCpuTime()
            val before = cpuBefore
            if (procs) cpuBefore = now to cpu
            val pct = before?.takeIf { now > it.first }?.let { Math.round((cpu - it.second) * 1000.0 / (now - it.first)) / 10.0 }
            val rss = try {
                File("/proc/self/statm").readText().trim().split(" ")[1].toLong() * Os.sysconf(OsConstants._SC_PAGESIZE)
            } catch (_: Exception) { null }
            val mem = ActivityManager.MemoryInfo()
            (PhoneHost.ctx.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(mem)
            val proc = JSONObject().put("app", "phone").put("pid", Process.myPid()).put("cpu", pct ?: JSONObject.NULL)
                .put("rss", rss ?: JSONObject.NULL)
            val swap = swap()
            write("metrics", listOf(JSONObject().put("at", now / 1000.0).put("load", JSONObject.NULL)
                .put("memory_total", mem.totalMem).put("memory_used", mem.totalMem - mem.availMem)
                .put("swap_total", swap?.first ?: JSONObject.NULL).put("swap_used", swap?.second ?: JSONObject.NULL)
                .put("memory_pressure", if (mem.lowMemory) "critical" else "normal").put("memory_stall", JSONObject.NULL)
                .apply { if (procs) put("procs", JSONArray().put(proc)) }))
        } catch (_: Exception) {
        }
    }

    /** The phone's swap (zram), total and in use, in bytes, from /proc/meminfo; null if it can't be read. */
    private fun swap(): Pair<Long, Long>? = try {
        val kb = File("/proc/meminfo").readLines().mapNotNull { l ->
            l.split(":", limit = 2).takeIf { it.size == 2 }?.let { (k, v) -> v.trim().split(" ")[0].toLongOrNull()?.let { k to it * 1024 } }
        }.toMap()
        kb["SwapTotal"]?.let { t -> t to t - (kb["SwapFree"] ?: 0L) }
    } catch (_: Exception) { null }

    /** kind's rows from start to end, the earliest first, the latest limit of them (0: all). */
    @Synchronized
    fun rows(kind: String, start: Double, end: Double, limit: Int): List<JSONObject> {
        if (root == null) return emptyList()
        val out = ArrayList<JSONObject>()
        val last = day(end)
        var d = day(maxOf(0.0, start)).let { if (it.plusDays(KEEP.getValue(kind)).isBefore(last)) last.minusDays(KEEP.getValue(kind)) else it }
        while (!d.isAfter(last)) {
            File(File(dir(), kind), "$d.jsonl").takeIf { it.exists() }?.forEachLine { line ->
                val r = try { JSONObject(line) } catch (_: Exception) { return@forEachLine }
                val at = r.optDouble("at", -1.0)
                if (at in start..end) out.add(r)
            }
            d = d.plusDays(1)
        }
        out.sortBy { it.getDouble("at") }
        return if (limit > 0 && out.size > limit) out.subList(out.size - limit, out.size) else out
    }

    /** telemetry_read's answer's fields. */
    fun read(msg: JSONObject): Array<Pair<String, Any?>> {
        val m = Msg.TelemetryRead.from(msg)
        val now = System.currentTimeMillis() / 1000.0
        val start = m.from?.toDouble() ?: (now - 86400)
        val end = m.to?.toDouble() ?: now
        val limit = m.limit?.toInt()?.coerceIn(1, 100_000) ?: LIMIT
        val what = m.what.orEmpty()
        val out = arrayListOf<Pair<String, Any?>>("host" to hostId, "state" to state())
        val cut = ArrayList<String>() // (each list cut short by limit: said, never silently)
        fun capped(kind: String, all: List<JSONObject>, latestLast: Boolean = true): JSONArray {
            if (all.size > limit) cut.add(kind)
            return JSONArray(if (all.size <= limit) all else if (latestLast) all.subList(all.size - limit, all.size) else all.take(limit))
        }
        for (kind in listOf("events", "links", "metrics", "profiles", "counters", "memory")) if (kind in what) out.add(kind to capped(kind, rows(kind, start, end, 0)))
        if ("usage" in what) out.add("usage" to usage(rows("events", start, end, 0)))
        if ("errors" in what) out.add("errors" to capped("errors", errorRows(start, end, Int.MAX_VALUE), false))
        if ("counted" in what) out.add("counted" to capped("counted", counted(rows("counters", start, end, 0)), false))
        if (cut.isNotEmpty()) out.add("truncated" to JSONArray(cut))
        return out.toTypedArray()
    }

    /** A turn's result's tokens, each kind apart, as TOKENS. */
    fun tokensOf(m: JSONObject): LongArray {
        val byModel = m.optJSONObject("model_usage_since_last_result")
        val (parts, keys) = if (byModel != null)
            byModel.keys().asSequence().mapNotNull { byModel.optJSONObject(it) }.toList() to
                listOf("inputTokens", "cacheCreationInputTokens", "cacheReadInputTokens", "outputTokens")
        else listOfNotNull(m.optJSONObject("usage")) to
            listOf("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")
        return LongArray(4) { i -> parts.sumOf { (it.opt(keys[i]) as? Number)?.toLong()?.coerceAtLeast(0) ?: 0 } }
    }

    private val FAMILIES = listOf("opus", "sonnet", "haiku", "fable")

    /** The family a model name is of (opus, from opus, opus[1m] or claude-opus-5-5[1m]), or null. */
    private fun familyOf(model: String): String? {
        val parts = model.replace(Regex("\\[[^\\]]*\\]"), "").split("-")
        return FAMILIES.firstOrNull { it in parts }
    }

    /** An alias (opus, opus[1m]) kept before turns said the id they ran on, as the first id of its family the same
     * events have from then on, else itself. */
    private fun canonicalModels(events: List<JSONObject>): (String, Double) -> String {
        val ids = HashMap<String, MutableList<Pair<Double, String>>>()
        for (e in events.sortedBy { it.optDouble("at", 0.0) }) {
            val m = e.optString("model")
            if (m.startsWith("claude-")) familyOf(m)?.let { ids.getOrPut(it) { ArrayList() }.add(e.optDouble("at", 0.0) to m) }
        }
        return { model, at ->
            val family = if (model.startsWith("claude-")) null else familyOf(model)
            if (family == null) model else {
                val later = ids[family].orEmpty().filter { it.first >= at }.map { it.second }
                val long = later.filter { "[1m]" in it }
                (if ("[1m]" in model && long.isNotEmpty()) long else later).firstOrNull() ?: model
            }
        }
    }

    /** The hosts' own turn_ended events added up. */
    fun usage(events: List<JSONObject>): JSONObject {
        val names = canonicalModels(events)
        val seen = HashSet<String>()
        val days = sortedMapOf<String, HashMap<String, Long>>()
        val models = HashMap<Pair<String, String?>, HashMap<String, Long>>()
        val combos = HashMap<Pair<String, String?>, HashMap<String, Long>>()
        val operators = HashMap<String?, java.util.TreeMap<String, HashMap<String, Long>>>() // (whose turns: by day)
        val rate = HashMap<Pair<Long, String?>, DoubleArray>() // (the last hour's: a minute's start and whose; all, output)
        val hour = (System.currentTimeMillis() / 60_000 - 59) * 60
        fun add(t: HashMap<String, Long>, e: JSONObject) {
            t["turns"] = (t["turns"] ?: 0) + 1
            for ((field, name) in NAMES) {
                val n = (e.opt(field) as? Number)?.toLong()?.takeIf { it > 0 } ?: continue
                t[name] = (t[name] ?: 0) + n
                t["tokens"] = (t["tokens"] ?: 0) + n
            }
        }
        for (e in events) {
            if (e.optString("kind") != "turn_ended" || e.optString("app") != "host") continue
            val key = "${e.optString("host")}/${e.optString("session")}/${e.optString("turn").ifEmpty { Math.round(e.getDouble("at")).toString() }}"
            if (!seen.add(key)) continue
            val on = day(e.getDouble("at")).toString()
            val operator = e.str("operator")
            add(days.getOrPut(on) { HashMap() }, e)
            add(operators.getOrPut(operator) { java.util.TreeMap() }.getOrPut(on) { HashMap() }, e)
            spread(e, hour) { minute, share ->
                val t = rate.getOrPut(minute to operator) { DoubleArray(2) }
                t[0] += share * listOf("tokens_input", "tokens_cache_write", "tokens_out").sumOf { e.optDouble(it, 0.0) }
                t[1] += share * e.optDouble("tokens_out", 0.0)
            }
            val model = e.optString("model").takeIf { !e.isNull("model") && it.isNotEmpty() }
                ?.let { names(it, e.getDouble("at")) } ?: continue
            val effort = e.optString("effort").takeIf { !e.isNull("effort") && it.isNotEmpty() }
            add(models.getOrPut(model to null) { HashMap() }, e)
            add(combos.getOrPut(model to effort) { HashMap() }, e)
        }
        fun counts(o: JSONObject, t: Map<String, Long>) = o.apply {
            for (k in listOf("turns", "tokens", *NAMES.values.toTypedArray())) put(k, t[k] ?: 0L)
        }
        fun ranked(t: Map<Pair<String, String?>, HashMap<String, Long>>) = JSONArray(t.entries.sortedWith(compareBy(
            { -(it.value["turns"] ?: 0) }, { -(it.value["tokens"] ?: 0) }, { it.key.toString() })).map {
            counts(JSONObject().put("model", it.key.first).put("effort", it.key.second ?: JSONObject.NULL), it.value) })
        return JSONObject().put("days", JSONArray(days.map { (d, v) -> counts(JSONObject().put("day", d), v) }))
            .put("models", ranked(models)).put("combos", ranked(combos))
            .put("operators", JSONArray(operators.entries.sortedByDescending { o -> o.value.values.sumOf { it["tokens"] ?: 0L } }.map { (who, by) ->
                JSONObject().put("operator", who ?: JSONObject.NULL).put("days", JSONArray(by.map { (d, v) -> counts(JSONObject().put("day", d), v) })) }))
            .put("rate", JSONArray(rate.entries.sortedWith(compareBy({ it.key.first }, { it.key.second.orEmpty() })).map { (k, v) ->
                JSONObject().put("at", k.first).put("operator", k.second ?: JSONObject.NULL).put("tokens", Math.round(v[0])).put("output", Math.round(v[1])) }))
    }

    /** A turn's share of each minute since from that it ran in, evenly over how long it took. */
    private fun spread(e: JSONObject, from: Long, minute: (Long, Double) -> Unit) {
        val end = e.getDouble("at")
        if (end < from) return
        val took = e.optDouble("seconds", 0.0).takeIf { it > 1 } ?: 1.0
        var m = maxOf(from, ((end - took) / 60).toLong() * 60)
        while (m < end) {
            val ran = minOf(end, m + 60.0) - maxOf(end - took, m.toDouble())
            if (ran > 0) minute(m, ran / took)
            m += 60
        }
    }

    /** A chat's size from its transcript as it is. */
    fun chatSize(f: File): Array<Pair<String, Any?>> {
        if (!f.exists()) return arrayOf("bytes" to 0, "messages" to 0, "images" to 0)
        var messages = 0
        var images = 0
        val replies = HashSet<String>()
        fun imagesIn(a: JSONArray?): Int = a.list().sumOf { b -> (if (b.optString("type") == "image") 1 else 0) + imagesIn(b.optJSONArray("content")) }
        f.forEachLine { line ->
            val d = try { JSONObject(line) } catch (_: Exception) { return@forEachLine }
            val type = d.optString("type")
            if (type != "user" && type != "assistant" || d.optBoolean("isMeta") || d.optBoolean("turnCompanion") || d.optBoolean("isCompactSummary")) return@forEachLine
            val m = d.optJSONObject("message") ?: JSONObject()
            val content = m.optJSONArray("content")
            images += imagesIn(content)
            if (type == "assistant") {
                if (replies.add(m.optString("id").ifEmpty { d.optString("uuid") })) messages++
            } else if (m.opt("content") is String || content.list().any { it.optString("type") in setOf("text", "image") }) messages++
        }
        return arrayOf("bytes" to f.length(), "messages" to messages, "images" to images)
    }
}
