package dev.baude.android

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicLong

/** This app's errors (baudelib/errorbook.py, the same): each kept once by its fingerprint with how many times it
 * happened, till Telemetry tells them to this phone's host: a message not sent or a draft not saved (a request's,
 * Connection.request's: with the code that made it as its stack), the app crashing (an exception nothing caught, on
 * any thread: written at once to crash.json, as the app goes, and kept by the host as it starts again), and its main
 * thread stalling while it's in front (STALL_MS without running anything: an ANR's start, with what it was running).
 * Each goes with the screen shown and the user's last few screens (its breadcrumbs), by their schema/ui names. */
object PhoneErrors {
    private const val STACK_MAX = 20
    private const val CRUMBS_MAX = 8
    private const val TEXT_MAX = 300
    private const val PENDING_MAX = 500
    private const val PART_RECENT_S = 5.0 // (an error this soon after a tap: that part's)
    const val STALL_MS = 5_000L // (the main thread running nothing this long, the app in front: a stall)
    private const val OURS = "dev.baude"
    /** The frames of what notes a request's error, not where it was made: left off its stack. */
    private val MACHINERY = listOf("dev.baude.android.PhoneErrors", "dev.baude.android.Connection.request",
        "dev.baude.android.PhoneHost\$Local.request", "dev.baude.android.Mesh.ask")
    /** The requests whose error is the user's: a message not sent, a draft not saved (errorbook's FAILS). */
    val FAILS = mapOf("input" to "send", "start" to "send", "held" to "send", "queue" to "send", "draft_save" to "draft_save")
    /** Each screen's schema/ui entity (MainActivity's screen[0]): what's on screen, as the desktop names it. */
    private val SCREENS = mapOf("contacts" to "Sidebar.region", "chat" to "Composer.region", "phone" to "ThisPhone.page",
        "feedback" to "SendFeedback.dialog", "settings" to "Settings.dialog", "subscriptions" to "Subscriptions.dialog",
        "changelog" to "Changelog.dialog", "mesh" to "MeshVersions.dialog", "databases" to "DatabaseSchemas.page",
        "kubernetes" to "Kubernetes.page", "docker" to "Docker.page", "terminal" to "Terminal.page",
        "fixes" to "OngoingFeedback.page")
    private val pending = LinkedHashMap<String, JSONObject>()
    private val crumbs = ArrayDeque<JSONObject>()
    @Volatile private var screen: String? = null
    private var used: Triple<Double, String?, String?>? = null // (the last tap: when, its entity, its part)
    var crashFile: File? = null
        private set
    var wake: () -> Unit = {}

    private fun plain(t: String?) = t.orEmpty().trim().lineSequence().firstOrNull().orEmpty().take(TEXT_MAX)
    private fun shape(t: String?) = plain(t).replace(Regex("0x[0-9a-fA-F]+|[0-9a-fA-F]{8}-[0-9a-fA-F-]{27}|\\d+"), "#").take(120)

    /** As the app starts: a crash on any thread written to crash.json (the host keeps it as it starts again), then
     * handled as before. */
    fun install(filesDir: File) {
        crashFile = File(filesDir, "crash.json")
        val before = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            try {
                val now = System.currentTimeMillis() / 1000.0
                val err = of(e, "crash").put("count", 1).put("first", now).put("last", now)
                    .put("commit", BuildConfig.COMMIT.take(12).ifEmpty { null } ?: JSONObject.NULL)
                    .put("wire", WireConstants.VERSION)
                context(err)
                crashFile?.writeText(err.toString())
            } catch (_: Throwable) {
            }
            before?.uncaughtException(t, e)
        }
    }

    private fun said(f: StackTraceElement) = "${f.fileName}:${f.lineNumber} ${f.className.substringAfterLast('.')}.${f.methodName}"
    private fun function(f: StackTraceElement) = "${f.className.substringAfterLast('.')}.${f.methodName}"

    /** frames (the innermost first, as Java has them) as an error's stack: the innermost last, at most STACK_MAX; cut
     * short, Baude's own kept first, the innermost of the rest after, each where it was. */
    fun stackOf(frames: List<StackTraceElement>): JSONArray {
        val kept = if (frames.size <= STACK_MAX) frames.indices.toList() else {
            val ours = frames.indices.filter { frames[it].className.startsWith(OURS) }.take(STACK_MAX)
            (ours + frames.indices.filter { it !in ours }.take(STACK_MAX - ours.size)).sorted()
        }
        return JSONArray(kept.reversed().map { said(frames[it]) })
    }

    /** A throwable as an error (without its count and times): its fingerprint its kind, type and the innermost frame of
     * Baude's own code (the innermost frame, if none is): its file and function, not its line. */
    fun of(e: Throwable, kind: String): JSONObject = framed(JSONObject().put("kind", kind).put("type", e.javaClass.name)
        .put("message", plain(e.message).ifEmpty { e.javaClass.name }), e.stackTrace.toList(), "$kind:${e.javaClass.name}")

    /** err with frames as its stack, and where it was (the innermost of Baude's own, else the innermost) as its file,
     * line and function and at the end of its fingerprint (fp, before it). */
    private fun framed(err: JSONObject, frames: List<StackTraceElement>, fp: String): JSONObject {
        val top = frames.firstOrNull { it.className.startsWith(OURS) } ?: frames.firstOrNull()
        return err.put("file", top?.fileName ?: JSONObject.NULL).put("line", top?.lineNumber ?: JSONObject.NULL)
            .put("function", top?.let(::function) ?: JSONObject.NULL).put("stack", stackOf(frames))
            .put("fingerprint", if (top != null) "$fp@${top.fileName}:${function(top)}" else fp)
    }

    /** Where a request was made (site: a Throwable made as it was asked), its frames from its caller's (what notes it
     * left off). */
    fun callerOf(site: Throwable): List<StackTraceElement> {
        val frames = site.stackTrace.toList()
        val first = frames.indexOfFirst { f -> MACHINERY.none { "${f.className}.${f.methodName}".startsWith(it) } }
        return if (first < 0) emptyList() else frames.drop(first)
    }

    /** An error noted as it happened: its fingerprint its kind, type and key (else its message's shape); site, a
     * request's (taken as it was asked): where it was made, as its stack, and at the end of its fingerprint. */
    fun note(kind: String, type: String, message: String?, key: String? = null, op: String? = null, code: Any? = null,
             site: Throwable? = null, trace: JSONObject? = null) {
        val err = JSONObject().put("kind", kind).put("type", type).put("message", plain(message).ifEmpty { type })
            .apply { op?.let { put("wire_op", it) }; code?.let { put("code", it) }; trace?.let { put("trace", JSONObject(it.toString())) } }
        val fp = "$kind:$type:${key ?: shape(message)}"
        add(if (site != null) framed(err, callerOf(site), fp) else err.put("fingerprint", fp).put("stack", JSONArray()))
    }

    /** then, for a request whose error is the user's (FAILS: a message not sent, a draft not saved): its error noted, with
     * where it was made (a Throwable taken now: the request's caller's frames) and the trace it went with (Traces: put on
     * msg as it's sent, if its host takes one). Others: then, as it is. */
    fun watching(msg: JSONObject, then: (JSONObject) -> Unit): (JSONObject) -> Unit {
        val op = msg.optString("op")
        val kind = FAILS[op] ?: return then
        val site = Throwable("asked here")
        return { r ->
            if (r.optString("op") == Op.ERROR) note(kind, op, r.optString("error"), r.optString("code").ifEmpty { null }, op,
                r.opt("code")?.takeIf { it != JSONObject.NULL }, site, msg.optJSONObject("trace"))
            then(r)
        }
    }

    private var watchdog: Thread? = null

    /** (main thread) While the app's in front (on): its main thread watched, and a stall (STALL_MS without running what's
     * posted to it) noted once, with what it was running; one this thread was stopped through too (the process frozen,
     * the phone asleep) isn't one. */
    fun watchMain(on: Boolean) {
        if (!on) {
            watchdog?.interrupt()
            watchdog = null
            return
        }
        if (watchdog != null) return
        val main = Handler(Looper.getMainLooper())
        val ranAt = AtomicLong(SystemClock.uptimeMillis())
        val tick = Runnable { ranAt.set(SystemClock.uptimeMillis()) }
        watchdog = kotlin.concurrent.thread(name = "stall-watch", isDaemon = true) {
            var last = SystemClock.uptimeMillis()
            var noted = false
            try {
                while (true) {
                    main.removeCallbacks(tick)
                    main.post(tick)
                    Thread.sleep(1_000)
                    val now = SystemClock.uptimeMillis()
                    if (now - last > 3_000) ranAt.set(now) // (this thread stopped too: not the main thread's doing)
                    last = now
                    val still = now - ranAt.get()
                    if (still < STALL_MS) noted = false
                    else if (!noted) {
                        noted = true
                        stalled(Looper.getMainLooper().thread.stackTrace.toList(), still)
                    }
                }
            } catch (_: InterruptedException) {
            }
        }
    }

    /** The main thread found stalled ms, running frames (the innermost first). */
    fun stalled(frames: List<StackTraceElement>, ms: Long) {
        add(framed(JSONObject().put("kind", "stall").put("type", "main thread stalled")
            .put("message", "the main thread ran nothing for ${ms / 1000} s"), frames, "stall"))
    }

    private fun context(err: JSONObject) {
        val (part, crumbList) = synchronized(crumbs) {
            used?.takeIf { System.currentTimeMillis() / 1000.0 - it.first <= PART_RECENT_S }?.third to JSONArray(crumbs.toList())
        }
        err.put("app", "phone").put("screen", screen ?: JSONObject.NULL).put("part", part ?: JSONObject.NULL)
            .put("crumbs", crumbList)
    }

    @Synchronized
    private fun add(err: JSONObject) {
        val now = System.currentTimeMillis() / 1000.0
        context(err)
        val fp = err.getString("fingerprint")
        val got = pending[fp]
        if (got != null) {
            for (k in err.keys()) got.put(k, err.get(k))
            got.put("count", got.getInt("count") + 1).put("last", now)
        } else if (pending.size < PENDING_MAX) pending[fp] = err.put("count", 1).put("first", now).put("last", now)
        wake()
    }

    /** What's happened since they were last taken, each once with its count. */
    @Synchronized
    fun take(): List<JSONObject> = pending.values.toList().also { pending.clear() }

    /** Errors taken but not kept (the host wasn't there): held again, counted with any since. */
    @Synchronized
    fun giveBack(errors: List<JSONObject>) {
        for (e in errors) {
            val got = pending[e.getString("fingerprint")]
            if (got == null) { if (pending.size < PENDING_MAX) pending[e.getString("fingerprint")] = e }
            else got.put("count", got.getInt("count") + e.getInt("count")).put("first", minOf(got.getDouble("first"), e.getDouble("first")))
        }
    }

    /** The schema/ui entity on screen, as last shown. */
    fun shownScreen(): String? = screen

    /** The screen shown changed (Telemetry.screen's): kept as what's on screen, and among the last few. */
    fun shown(now: List<String>) {
        val entity = SCREENS[now.firstOrNull()] ?: return
        if (entity == screen) return
        screen = entity
        synchronized(crumbs) {
            crumbs.addLast(JSONObject().put("at", System.currentTimeMillis() / 1000.0).put("action", "open").put("screen", entity))
            while (crumbs.size > CRUMBS_MAX) crumbs.removeFirst()
        }
    }

    /** A row or button tapped (a shared component's: ActionRow, Button, IconButton, ...): named as the desktop names it,
     * by the schema/ui entity and part whose copy says what it shows (texts: its label, its tip; the entity of the
     * screen shown when it has more than one), else the screen and, where its text is a copy key, that key. */
    fun tapped(vararg texts: String?): String {
        val keys = texts.mapNotNull { t -> t?.let { Wording.keyOf(it) } }
        val hits = keys.firstNotNullOfOrNull { UiParts.byKey[it] }
        val hit = hits?.firstOrNull { it.first == screen } ?: hits?.firstOrNull()
        val now = System.currentTimeMillis() / 1000.0
        val entity = hit?.first ?: screen
        synchronized(crumbs) {
            crumbs.addLast(JSONObject().put("at", now).put("action", "click").put("screen", entity ?: JSONObject.NULL)
                .put("part", hit?.second ?: JSONObject.NULL).put("widget", if (hit == null) keys.firstOrNull() ?: JSONObject.NULL else JSONObject.NULL))
            while (crumbs.size > CRUMBS_MAX) crumbs.removeFirst()
            used = Triple(now, entity, hit?.second)
        }
        return when {
            hit != null -> "${hit.first}/${hit.second}"
            keys.isNotEmpty() -> "${entity ?: "?"}|copy:${keys.first()}"
            else -> "${entity ?: "?"}/(row)"
        }
    }

    /** The crash written as the app last went, if it did: taken (and the file gone). */
    fun crashed(): JSONObject? {
        val f = crashFile ?: return null
        if (!f.exists()) return null
        return try { JSONObject(f.readText()) } catch (_: Exception) { null }.also { f.delete() }
    }
}

/** onClick, a tap on what shows one of texts first noted (PhoneErrors.tapped), then counted (kind: a menu's item
 * "menu") with how long onClick took. */
fun (() -> Unit).tapping(vararg texts: String?, kind: String = "part"): () -> Unit = {
    val name = try { PhoneErrors.tapped(*texts) } catch (_: Throwable) { null }
    val began = System.nanoTime()
    try {
        this()
    } finally {
        if (name != null) PhoneCounts.add(kind, name, (System.nanoTime() - began) / 1e9)
    }
}
