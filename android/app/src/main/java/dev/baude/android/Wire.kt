package dev.baude.android

import android.content.Context
import com.jcraft.jsch.ChannelExec
import com.jcraft.jsch.JSch
import com.jcraft.jsch.Session
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.io.OutputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import android.os.SystemClock
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

const val PING_MS = WireConstants.PING_S * 1000L     // (each end says something at least this often)
const val SILENT_MS = WireConstants.SILENT_S * 1000L // (silent this long, the other end's taken for gone)
const val START_MS = 14_000L  // (connect may start the host process: up to 20 s to its hello, as Baude's 25 allow)
const val OPEN_MS = WireConstants.OPEN_S * 1000L // (a member's tunnel has this long to open)
const val CHECK_MS = PING_MS + 2_000L // (after the phone's slept: this long for a link to be heard from, or it's taken for gone)
const val LEEWAY_MS = 30_000L // (a host not reached this long, the app on screen: said plainly; till then, only that it's reconnecting)
const val HOLD_MS = 10_000L   // (a request made while its link's being made: held this long for it, then not connected)
const val PROBE_MS = 1_500L   // (the app brought back: a link that's up has this long to answer, or it's made again)
const val STUCK_MS = 2_000L   // (a try that's heard nothing this long is cut short by a kick, and made again at once)
/** msg as it goes: its nulls left out where its fields can't be null
 * (WireCheck.unnulled). One the wire's schema hasn't (an op, a field: WireCheck.problem) is said in the log and not
 * sent (null); a host's answer (answer true) goes as its request's INVALID refusal instead, if it has a req. */
fun checked(msg: JSONObject, answer: Boolean = false): JSONObject? {
    val out = WireCheck.unnulled(msg)
    val bad = WireCheck.problem(out) ?: return out.also { WireStrict.check("sent", it) }
    android.util.Log.w("wire", "not sent: $bad")
    val req = out.opt("req")?.takeIf { it != JSONObject.NULL } ?: return null
    return if (answer) WireCheck.refused(WireCheck.INVALID, req, bad) else null
}

/** Traces: a request's W3C ids (a trace id for what set it going, a span of its own, the span of the
 * request it was made handling, if any) and who sent it, carried to a host whose hello says it takes them (Info's
 * traces); one that doesn't is sent none. */
object Traces {
    private val random = java.security.SecureRandom()
    @Volatile var host: String? = null // (the id of the phone's own host: PhoneHost's)

    private fun hex(n: Int) = ByteArray(n).also { random.nextBytes(it) }.joinToString("") { "%02x".format(it) }

    /** This app, as a trace's from says it. */
    fun from(): JSONObject = JSONObject().put("app", "baude-android").put("host", host ?: JSONObject.NULL)
        .put("pid", android.os.Process.myPid()).put("commit", BuildConfig.COMMIT.take(12).ifEmpty { null } ?: JSONObject.NULL)

    /** A new trace: a span of handling's (its id, its span the parent) if it's one, else a trace of its own. */
    fun new(handling: JSONObject? = null): JSONObject {
        val id = handling?.optString("id")?.takeIf { Regex("[0-9a-f]{32}").matches(it) }
        val span = handling?.optString("span")?.takeIf { id != null && Regex("[0-9a-f]{16}").matches(it) }
        return JSONObject().put("id", id ?: hex(16)).put("span", hex(8)).put("parent", span ?: JSONObject.NULL).put("from", from())
    }

    /** msg as it goes to a host (takes: its hello says it takes traces): a traced request given one if it has none;
     * one it doesn't take, left without. */
    fun onto(msg: JSONObject, takes: Boolean): JSONObject {
        if (msg.optString("op") !in WireCheck.TRACED) return msg
        if (!takes) msg.remove("trace") else if (msg.optJSONObject("trace") == null) msg.put("trace", new())
        return msg
    }
}

/** A head's own request that the schema hasn't (an op, a field: WireCheck.problem), as its INVALID refusal, for its
 * caller: it isn't sent (null: it's one the schema has). */
fun ownRefusal(msg: JSONObject): JSONObject? {
    val bad = WireCheck.problem(msg) ?: return null
    android.util.Log.w("wire", "not sent: $bad")
    return WireCheck.refused(WireCheck.INVALID, msg.opt("req"), bad)
}

/** Every message sent and read type-checked against the schema (WireCheck.problems), what's wrong logged under the
 * wire tag, each once, as $BAUDE_WIRE_STRICT has the hosts do: on if the app's external files folder has a file
 * wire-strict in it as it starts (adb shell touch /sdcard/Android/data/dev.baude.android/files/wire-strict). */
object WireStrict {
    @Volatile var on = false
        private set
    private val said = java.util.Collections.newSetFromMap(ConcurrentHashMap<String, Boolean>())

    fun look(ctx: Context) {
        on = try {
            ctx.getExternalFilesDir(null)?.let { java.io.File(it, "wire-strict").exists() } == true
        } catch (_: Exception) {
            false
        }
        if (on) android.util.Log.i("wire", "strict: what's sent and read is checked")
    }

    /** A message sent or read (how), as it is on the wire: what of it isn't as the schema has it, in the log. */
    fun check(how: String, msg: JSONObject) {
        if (!on) return
        for (p in WireCheck.problems(JSONObject(msg.toString()))) {
            val line = "$how: $p"
            if (line in said) continue
            if (said.size < SAID_MOST) said.add(line) // (each once, the first SAID_MOST; after that, all of them)
            android.util.Log.w("wire", line)
        }
    }

    private const val SAID_MOST = 1000
}

/** What an error says, for a person: its error, and a refusal's detail after it (null: it says nothing). */
/** What a chat is called wherever it is named: a Bot, by its name alone; else its title. */
fun chatName(s: Msg.Session): String? = s.bot?.name?.ifBlank { null } ?: s.title?.ifBlank { null }

val Msg.Error.said: String? get() = error?.let { e -> detail?.ifBlank { null }?.let { "$e: $it" } ?: e }

/** Why a request didn't do what it asked, for a person: an error's (said), else what its reply's own error field
 * (own) says; "" for neither. */
fun said(r: JSONObject, own: String?): String = (if (r.optString("op") == Op.ERROR) Msg.Error.from(r).said else own).orEmpty()

/** Is it an id a host may give (its own, a session's): a plain word, no path in it? */
fun isId(value: String?): Boolean = value != null && Regex("[A-Za-z0-9][A-Za-z0-9_-]{0,63}").matches(value)

const val RELAY_RETRY_MS = 10_000L // (a member that's dropped, tried again this often while it's listed: Baude's 10 s)

/** What ssh offers and takes here: what Android's own crypto has, P-256's ECDH and ECDSA, RSA and AES. */
private val KEX = "ecdh-sha2-nistp256,ecdh-sha2-nistp384,ecdh-sha2-nistp521,diffie-hellman-group16-sha512," +
    "diffie-hellman-group14-sha256"
private val HOST_KEYS = "ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521,rsa-sha2-512,rsa-sha2-256"

/** Where a connection goes: a host you added, over ssh; or a member of the mesh one of them is in, through it (relay,
 * as Baude reaches a member through its own machine's host process). */
sealed class Place {
    abstract val id: String

    data class Direct(val host: Host) : Place() {
        override val id: String get() = host.id
    }

    data class Member(val member: String) : Place() {
        override val id: String get() = "mesh:$member"
    }

    /** This phone's own host (PhoneHost), talked to in the app. */
    object Phone : Place() {
        override val id: String get() = "phone"
    }
}

/** The channel a connection talks to its host process on: ssh's (ExecPipe), or a test's. */
interface Pipe {
    val input: java.io.InputStream
    val output: OutputStream
    val errors: java.io.InputStream
    val closed: Boolean
    val exit: Int // (its command's exit status, once it's closed: -1 till then)
    fun connect(ms: Int)
    fun disconnect()
}

/** An ssh channel running CONNECT, as a Pipe. */
class ExecPipe(private val ch: ChannelExec) : Pipe {
    override val input: java.io.InputStream = ch.inputStream
    override val output: OutputStream = ch.outputStream
    override val errors: java.io.InputStream = ch.errStream
    override val closed get() = ch.isClosed
    override val exit get() = ch.exitStatus
    override fun connect(ms: Int) = ch.connect(ms)
    override fun disconnect() = ch.disconnect()
}

/** ssh's socket, made here so a connect still waiting on the network can be cut short (close: JSch's own disconnect
 * does nothing till it's connected); each byte it brings, heard. */
class Sockets(private val heard: () -> Unit) : com.jcraft.jsch.SocketFactory {
    @Volatile private var socket: java.net.Socket? = null
    @Volatile private var closed = false

    override fun createSocket(host: String, port: Int): java.net.Socket {
        val s = java.net.Socket()
        socket = s
        if (closed) s.close()
        s.connect(java.net.InetSocketAddress(host, port), 15_000)
        return s
    }

    override fun getInputStream(s: java.net.Socket): java.io.InputStream = object : java.io.FilterInputStream(s.getInputStream()) {
        override fun read(): Int = super.read().also { heard() }
        override fun read(b: ByteArray, off: Int, len: Int): Int = super.read(b, off, len).also { heard() }
    }

    override fun getOutputStream(s: java.net.Socket): OutputStream = s.getOutputStream()

    fun close() {
        closed = true
        try { socket?.close() } catch (_: Exception) {}
    }
}

/** What ssh runs on a host for its host process: the command Baude installs on every machine, then connect. */
const val CONNECT = "${WireConstants.HOST_COMMAND} connect"

/** A connection to a host's process, as Baude's own: ssh to the host, CONNECT run there
 * (~/.local/bin/baude-headless connect), and the host process's JSON lines over its stdin and stdout. A member of the
 * mesh is reached the same way through a host that's up and lists it (route): another CONNECT on that host's ssh, told to relay to the
 * member, and from then on a tunnel to it, hello first as ever. Made again whenever it drops, a little
 * later each time (a member: every RELAY_RETRY_MS while a host lists it, else once one does); not while the host's key
 * isn't one you've trusted (shown, for you to say). */
open class Connection(
    private val ctx: Context,
    val place: Place,
    private val identify: (JSch, (String) -> Unit) -> Unit, // (its keys given to JSch; why one couldn't sign, said)
    private val route: (String) -> Connection?,
    private val heard: (Connection, JSONObject) -> Unit,
    private val subscribes: Boolean = true, // (false: one for a watch of its own, which a connection carries one of)
    private val changed: (Connection) -> Unit,
) {
    val id: String get() = place.id
    val host: Host? get() = (place as? Place.Direct)?.host
    // A queued callback can observe a later handshake on the same Connection.
    @Volatile internal var handshake = 0L
        private set
    @Volatile var state = "connecting" // (connecting, up, down, key: the host's key waits to be trusted)
        set(value) {
            if (value == "up" && field != "up") handshake++
            field = value
        }
    @Volatile var why: String? = null
    @Volatile var info: Msg.Info? = null
    @Volatile private var lastTrace: String? = null // (the trace id of the last request sent: a drop's row has it)
    @Volatile var shown: ShownKey? = null
    @Volatile var via: Connection? = null // (a member's: the host it's reached through, this time)
    @Volatile var listed = true // (a member's: whether a host that's up lists it)
    @Volatile private var stopped = false
    @Volatile private var running = false // (started: its loop's making it)
    @Volatile private var out: OutputStream? = null
    @Volatile private var session: Session? = null
    @Volatile private var end: () -> Unit = {} // (this connection let go of: its ssh, or a member's channel on another's)
    private val calls = ConcurrentHashMap<Int, (JSONObject) -> Unit>()

    companion object {
        const val NOT_CONNECTED = "not connected"  // (a request's error: never written)
        private val END = JSONObject()             // (in writes: nothing more to send)
        const val WENT = "the connection went"     // (a request's error: written, and maybe had)
        private val timer = java.util.concurrent.Executors.newSingleThreadScheduledExecutor { r ->
            Thread(r, "conn-timer").apply { isDaemon = true } // (held requests' and probes' time up)
        }
    }
    private val nextReq = AtomicInteger(100)
    @Volatile private var writes: LinkedBlockingQueue<JSONObject>? = null // (made text and sent on a thread of its own:
    // Android allows no network from its main thread, and a picture's megabytes held it up. A message is its connection's
    // once it's sent: not changed after)

    open fun start() {
        running = true
        thread(name = "conn-$id", isDaemon = true) { loop() }
    }

    open fun stop() {
        stopped = true
        wake.offer(Unit)
        end()
        failHeld()
    }

    /** (SystemClock.elapsedRealtime) Since when it's been without its host: since it first went (tries that fail
     * meanwhile, and the network coming and going, don't count it again), or since the app was last brought back
     * (resume, fresh) if that's later; 0 while it's up. */
    @Volatile var awaySince = SystemClock.elapsedRealtime()
        private set

    private fun set(state: String, why: String? = null) {
        if (state == "up") awaySince = 0L else if (awaySince == 0L) awaySince = SystemClock.elapsedRealtime()
        this.state = state
        this.why = why
        changed(this)
    }

    // (what LinkLog's told of it: when it last came up and went, the tries since, and what this try saw end it)
    @Volatile private var upAt = 0L
    @Volatile private var downAt = SystemClock.elapsedRealtime()
    @Volatile private var tries = 0
    @Volatile private var seen = LinkReasons.Seen()
    private val logged get() = subscribes && place !is Place.Phone // (a watch's link is its connection's, told by it)

    /** Its host as Telemetry's Connections names it: your name for it, else its own, else where it is. */
    internal fun named(): String? = (try { Mesh.labelled(id) } catch (_: Throwable) { null })
        ?: host?.name?.ifBlank { null } ?: info?.name?.ifBlank { null } ?: host?.address

    private fun cameUp() {
        val now = SystemClock.elapsedRealtime()
        if (logged) LinkLog.up(id, named(), LinkReasons.place(place), now - downAt, tries)
        upAt = now
        tries = 0
    }

    /** (this try over) LinkLog told how: down if it was up (reached), else a try that failed. */
    private fun ended(reached: Boolean, why: String?) {
        val now = SystemClock.elapsedRealtime()
        if (logged) LinkLog.ended(reached, id, named(), LinkReasons.place(place), seen.copy(stopped = stopped), why,
            if (reached) now - upAt else 0L, now - downAt, tries, lastTrace)
        if (reached) downAt = now
    }

    private fun loop() {
        var wait = 1_000L
        while (!stopped) {
            wake.clear() // (a wake from before this try: not one for after it)
            tries++
            seen = LinkReasons.Seen()
            reached = false
            cut = false
            probing = false
            tryAt = SystemClock.elapsedRealtime()
            try {
                run()
                if (!stopped && !cut) set("down", said.ifBlank { if (reached) Wording.Link.lost else Wording.Link.lostBeforeAnswer })
                if (!cut) ended(reached, why)
            } catch (e: Exception) {
                seen = seen.copy(noRoute = e is NoRoute, error = when { // (silent: the socket closed for it, not its error)
                    e is NoRoute -> null
                    seen.error != null || seen.silent -> seen.error
                    else -> e
                })
                if (stopped) {
                    ended(reached, null)
                    break
                }
                val repo = lastRepo
                if (repo?.shown != null && !repo.shown!!.changed) { // (a changed key is refused as ssh's BatchMode does: down, in JSch's words)
                    shown = repo.shown
                    set("key", Wording.PhoneKeys.notTrustedYet)
                    seen = seen.copy(key = true)
                    ended(reached, why)
                    failHeld()
                    return // (made again once you've said: Mesh.trust)
                }
                if (!cut) { // (one a kick cut short isn't a failure of its own: the next try's at once, its row counting it)
                    set("down", if (e is NoRoute) e.message else plain(e))
                    ended(reached, why)
                }
            } finally {
                out = null
                end()
                end = {}
                session = null
                failAll()
            }
            if (cut && !stopped) { // (cut short by a kick: made again at once)
                wait = 1_000L
                continue
            }
            val now = SystemClock.elapsedRealtime()
            if (place is Place.Member) { // (as Baude's: tried again soon while a host lists it, else once one does)
                retryAt = if (listed) now + RELAY_RETRY_MS else Long.MAX_VALUE
                if (retryAt - now > holdMs) failHeld()
                if (listed) wake.poll(RELAY_RETRY_MS, TimeUnit.MILLISECONDS) else wake.take()
                continue
            }
            if (reached) wait = 1_000L // (it was up: tried again at once, then more slowly each time it fails)
            val pause = kotlin.random.Random.nextLong(wait + 1) // (full jitter: phones that went together don't all
            retryAt = now + pause                                // come back at once)
            if (pause > holdMs) failHeld()
            wait = if (wake.poll(pause, TimeUnit.MILLISECONDS) != null) 1_000L // (the network's back: now)
            else (wait * 2).coerceAtMost(30_000L)
        }
    }

    @Volatile private var lastRepo: TrustedKeys? = null
    @Volatile private var heardAt = 0L // (SystemClock.elapsedRealtime of the last byte heard)
    @Volatile private var byteAt = 0L // (of the last byte heard, as it was: not moved on for a sleep, as heardAt is)
    @Volatile private var tryAt = 0L // (as this try began)
    @Volatile private var reached = false // (this try got as far as the host process's hello)
    @Volatile private var cut = false // (this try cut short by a kick: the next at once)
    @Volatile private var retryAt = 0L // (down: when the next try begins; Long.MAX_VALUE, not till it's kicked)
    @Volatile private var probing = false // (up: asked whether it's there still, the app brought back)
    private val held = java.util.concurrent.ConcurrentLinkedQueue<Held>() // (requests waiting for it to be up)
    private val wake = LinkedBlockingQueue<Unit>() // (kick: the wait between tries cut short)
    @Volatile private var said = "" // (what ssh, or the host's command, last said on stderr: why it went)
    @Volatile private var signError: String? = null // (why this phone's key couldn't sign, this try)
    protected open val holdMs get() = HOLD_MS

    /** Tried again now, not after the wait (the network's back, or a member's listed again); a try that's heard
     * nothing for STUCK_MS (begun while the network was going, say: its connect would wait out its 15 s) cut short and
     * made again at once, on the same thread. */
    fun kick() {
        when (state) {
            "down" -> wake.offer(Unit)
            "connecting" -> if (SystemClock.elapsedRealtime() - maxOf(tryAt, byteAt) > STUCK_MS) {
                cut = true
                if (state == "connecting") end() else cut = false // (up meanwhile: left be)
            }
        }
    }

    /** The app brought back (fresh), or the network given back after Doze: down, tried again now; up, asked whether
     * it's there (probe): requests made meanwhile held till it answers, and made again at once if it doesn't. The app
     * brought back: the time it's been away counted from now. */
    fun resume(fresh: Boolean) {
        val now = SystemClock.elapsedRealtime()
        if (state == "up") {
            heardAt = maxOf(heardAt, now - SILENT_MS + CHECK_MS) // (its silence while the phone slept: not held against it)
            probe()
        } else if (fresh) awaySince = now
        kick()
    }

    /** (up) Is it there still: a hello asked again (the host process answers one at once; a ping it doesn't), and
     * let go of if no answer comes in PROBE_MS. One not heard from for SILENT_MS is let go of at once: its host has
     * taken this end for gone as long. */
    private fun probe() {
        if (place is Place.Phone || probing || out == null) return
        if (SystemClock.elapsedRealtime() - byteAt > SILENT_MS) return silent()
        probing = true
        val n = tries
        ask(hello()) { reply ->
            if (tries == n && reply.optString("op") == Op.HELLO) {
                probing = false
                flush()
            }
        }
        timer.schedule({ if (probing && tries == n && state == "up") silent() }, PROBE_MS, TimeUnit.MILLISECONDS)
    }

    /** (up) Taken for gone, not heard from: down at once (nothing more sent on it), and let go of. */
    private fun silent() {
        said = Wording.Link.stoppedAnswering
        seen = seen.copy(silent = true)
        if (state == "up") going()
        end()
    }

    private fun hello() = Msg.Hello(client = "baude-android", commit = BuildConfig.COMMIT.ifEmpty { null }).json()

    private class NoRoute(why: String) : Exception(why)

    /** Another CONNECT on this host's ssh, for a member reached through it (null if it isn't up). */
    internal fun browserChannel(): com.jcraft.jsch.ChannelDirectTCPIP? {
        val s = session ?: return null
        if (host == null || !s.isConnected) return null
        return s.openChannel("direct-tcpip") as com.jcraft.jsch.ChannelDirectTCPIP
    }

    fun exec(): ChannelExec? {
        val s = session ?: return null
        if (host == null || state != "up" || !s.isConnected) return null
        return (s.openChannel("exec") as ChannelExec).apply { setCommand(CONNECT) }
    }

    /** The channel to the host process: ssh to a host you added, or one on the ssh of the host a member's reached
     * through. */
    protected open fun open(): Pipe = when (val p = place) {
        is Place.Direct -> {
            val jsch = JSch()
            signError = null
            identify(jsch) { signError = it }
            val repo = TrustedKeys(ctx, p.host)
            lastRepo = repo
            jsch.hostKeyRepository = repo
            val s = jsch.getSession(p.host.user, p.host.address, p.host.port)
            s.setConfig("StrictHostKeyChecking", "yes")
            s.setConfig("PreferredAuthentications", "publickey")
            s.setConfig("kex", KEX)
            s.setConfig("server_host_key", HOST_KEYS)
            s.setConfig("PubkeyAcceptedAlgorithms", "ecdsa-sha2-nistp256")
            for (way in listOf("compression.s2c", "compression.c2s")) s.setConfig(way, "zlib@openssh.com,none") // (what's
            s.setConfig("zlib@openssh.com", "com.jcraft.jsch.juz.Compression") // said is JSON and base64; by Android's own zlib)
            s.setServerAliveInterval(15_000)
            s.setServerAliveCountMax(3)
            val socket = Sockets { byteAt = SystemClock.elapsedRealtime() }
            s.setSocketFactory(socket)
            session = s
            end = { socket.close(); s.disconnect() } // (closed: a connect still waiting on the network too)
            s.connect(15_000)
            ExecPipe((s.openChannel("exec") as ChannelExec).apply { setCommand(CONNECT) })
        }
        is Place.Phone -> throw NoRoute(Wording.Link.phoneOwn)
        is Place.Member -> {
            val v = route(p.member) ?: throw NoRoute(Wording.Link.noRoute)
            via = v
            val ch = try {
                v.exec()
            } catch (_: Exception) {
                null
            } ?: throw NoRoute(Wording.Link.routeWent(host = v.host?.label ?: Wording.Link.itsHost))
            end = { ch.disconnect() }
            ExecPipe(ch)
        }
    }

    /** One connection, till it ends (reached: whether it got as far as the host process's hello). */
    private fun run() {
        set("connecting")
        said = ""
        val ch = open()
        val opened = end
        end = { opened(); ch.disconnect() }
        val input = object : java.io.FilterInputStream(ch.input) { // (every byte heard: a long line coming
            override fun read(): Int = super.read().also { heard() }                    // slowly isn't silence)
            override fun read(b: ByteArray, off: Int, len: Int): Int = super.read(b, off, len).also { heard() }
        }
        val stream = ch.output
        val errors = ch.errors
        ch.connect(15_000)
        val stderr = thread(name = "stderr-$id", isDaemon = true) {
            try {
                BufferedReader(InputStreamReader(errors, Charsets.UTF_8)).forEachLine { line ->
                    if (line.isNotBlank()) said = line.trim().take(200)
                }
            } catch (_: Exception) {
            }
        }
        val queue = LinkedBlockingQueue<JSONObject>()
        val writer = thread(name = "write-$id", isDaemon = true) {
            try {
                while (true) {
                    val line = queue.take()
                    if (line === END) break
                    stream.write(JsonBytes.line(line))
                    if (queue.isEmpty()) stream.flush()
                }
            } catch (e: Exception) {
                if (seen.error == null) seen = seen.copy(error = e)
                end() // (can't write: the reader ends, and it's made again)
            }
        }
        writes = queue
        out = stream
        val hello = {
            ask(hello()) { reply ->
                val server = Msg.HelloReply.from(reply).server
                when {
                    reply.optString("op") != Op.HELLO -> {
                        said = Msg.Error.from(reply).said ?: Wording.BotBrowser.hostSaidNo
                        seen = seen.copy(helloRefused = true)
                        end()
                    }
                    else -> {
                        info = server
                        said = "" // (what it said starting: not why it goes later)
                        reached = true
                        cut = false // (a kick too late to cut it short)
                        cameUp()
                        set("up")
                        if (subscribes) // (archived ones too: the home screen lists them, folded)
                            true.takeIf { server?.listsChanges == true }.let { // (in parts, the newest first: a phone's always
                                send(Msg.Subscribe(archived = true, changes = it, parts = it).json()) // on another machine)
                            }
                        flush() // (what was asked while it was being made)
                    }
                }
            }
        }
        val member = (place as? Place.Member)?.member
        if (member == null) hello()
        else ask(Msg.Relay(to = member).json()) { reply ->
            if (reply.optString("op") == Op.RELAYED) hello()
            else {
                said = Msg.Error.from(reply).said ?: Wording.Link.viaFailed(host = via?.host?.label ?: Wording.Link.itsHost)
                seen = seen.copy(noRoute = true)
                end()
            }
        }
        heardAt = SystemClock.elapsedRealtime() + START_MS + // (a host process connect starts: its hello waited for;
            if (member != null) OPEN_MS else 0L              // a member's tunnel, the time it has to open)
        val pinger = thread(name = "ping-$id", isDaemon = true) {
            try {
                var pinged = SystemClock.elapsedRealtime()
                while (!stopped && out != null) {
                    val before = SystemClock.elapsedRealtime()
                    Thread.sleep(1_000)
                    val now = SystemClock.elapsedRealtime()
                    if (now - before > 4_000) { // (the phone slept, or the app was frozen: a moment to hear)
                        heardAt = maxOf(heardAt, now - SILENT_MS + CHECK_MS)
                        LinkLog.froze(now - before - 1_000)
                    }
                    if (now - pinged >= PING_MS) {
                        send(Msg.Ping().json())
                        pinged = now
                    }
                    if (now - heardAt > SILENT_MS) { // (nothing from it: gone, whatever the socket says)
                        silent()
                        break
                    }
                }
            } catch (_: InterruptedException) {
            }
        }
        try {
            input.use {
                val lines = Lines(input)
                val listing = Listing()
                while (!stopped) {
                    if (!lines.next()) {
                        seen = seen.copy(eof = true)
                        break
                    }
                    took(lines, listing)
                }
            }
        } catch (e: java.io.IOException) { // (a member's channel let go of: closed under the reader)
            if (seen.error == null && !seen.silent) seen = seen.copy(error = e)
            if (place is Place.Direct) throw e
        } finally {
            if (!stopped && state == "up") going() // (down before it's let go of: what's asked meanwhile held, not
            pinger.interrupt()                     // refused as not connected)
            writes = null
            queue.put(END)
            writer.join(1_000)
            for (i in 0 until 10) if (!ch.closed) Thread.sleep(50) // (its exit status comes after its end: a moment)
            stderr.join(500)
            seen = seen.copy(said = said, exit = ch.exit)
            if (said.isBlank() && ch.exit > 0) said = Wording.Link.commandEnded(status = ch.exit.toString())
            if (place is Place.Direct && (ch.exit == 127 || "No such file or directory" in said || "not found" in said))
                said = Wording.Hosts.noCommands(host = host?.label ?: id)
        }
    }

    /** A line heard: its request's answer, or what the host says. (One of its own: what's made of a line isn't held
     * while the next is waited for.) */
    private fun took(lines: Lines, listing: Listing) {
        val msg = (if (lines.op() == Op.SESSIONS) listing.read(lines) else null)
            ?: lines.json() ?: return // (not a line of the host process's: a shell's greeting, say)
        if (WireStrict.on) WireStrict.check("read", if (msg is Listed) lines.json() ?: msg else msg)
        val req = (msg.opt("req") as? Number)?.toInt() ?: -1 // (any line's: every op's may have one)
        val call = if (req >= 0) calls.remove(req) else null
        if (call != null) call(msg) else heard(this, msg)
    }

    private fun heard() {
        heardAt = SystemClock.elapsedRealtime()
        byteAt = heardAt
    }

    /** (it's going) Down at once, said once it's let go of (loop): its next try's at once. */
    private fun going() {
        retryAt = SystemClock.elapsedRealtime()
        if (awaySince == 0L) awaySince = retryAt
        state = "down"
    }

    /** A line to the host process, sent in turn on its own thread (false if there's no connection; one the schema
     * hasn't, said in the log, isn't sent). */
    open fun send(msg: JSONObject): Boolean {
        val q = writes ?: return false
        // (traced only once it's up on this try: info's from the last one till its hello's answered, and a member's
        // relay goes to its via-host, which may not take traces)
        Traces.onto(msg, state == "up" && info?.traces == true).optJSONObject("trace")?.let { lastTrace = it.optString("id") }
        q.put(checked(msg) ?: return true)
        return true
    }

    /** A request, its reply to then (on this connection's thread), or an error reply if it can't be sent or the
     * connection goes first (one the schema hasn't: its INVALID refusal, here, not sent). One made while it's being
     * made (or made again at once, or asked whether it's there still) held till it's up, HOLD_MS at most, and sent
     * once, then: not connected after that. One whose error is the user's noted with where it was made
     * (PhoneErrors.watching). */
    open fun request(msg: JSONObject, then: (JSONObject) -> Unit) {
        val noted = PhoneErrors.watching(msg, then)
        ownRefusal(msg.put("req", nextReq.getAndIncrement()))?.let { return noted(it) }
        val h = Held(msg, noted, System.nanoTime() + holdMs * 1_000_000)
        if (holds()) hold(h) else ask(msg, h, noted)
    }

    /** A request sent now: its reply to then; not connected if there's no connection (held, if h's is one that's held,
     * and it's being made again). */
    private fun ask(msg: JSONObject, h: Held? = null, then: (JSONObject) -> Unit) {
        val req = nextReq.getAndIncrement()
        calls[req] = then
        if (send(msg.put("req", req))) return
        calls.remove(req)
        if (h != null && holds()) hold(h) else then(notConnected())
    }

    private class Held(val msg: JSONObject, val then: (JSONObject) -> Unit, val until: Long) // (System.nanoTime)

    /** Is a request made now held, not sent: it's being made, made again at once, or asked whether it's there? */
    private fun holds(): Boolean = running && !stopped && place !is Place.Phone && when (state) {
        "connecting" -> true
        "up" -> probing
        "down" -> retryAt - SystemClock.elapsedRealtime() <= holdMs
        else -> false
    }

    private fun hold(h: Held) {
        held.add(h)
        timer.schedule({ if (held.remove(h)) h.then(notConnected()) }, h.until - System.nanoTime(), TimeUnit.NANOSECONDS)
    }

    /** (up) What was held sent, in turn. */
    private fun flush() {
        while (!holds()) {
            val h = held.poll() ?: return
            ask(h.msg, h, h.then)
        }
    }

    /** What's held refused: it won't be up in time. */
    private fun failHeld() {
        while (true) held.poll()?.then?.invoke(notConnected()) ?: return
    }

    private fun notConnected() = Msg.Error(error = NOT_CONNECTED, detail = why?.takeIf { state != "up" }).json()

    private fun failAll() {
        val waiting = calls.values.toList()
        calls.clear()
        waiting.forEach { it(Msg.Error(error = WENT).json()) }
    }

    private fun plain(e: Exception): String {
        val m = e.message ?: e.javaClass.simpleName
        return when {
            signError != null -> Wording.Link.keyNotSigned(why = signError.toString())
            m.contains("Auth fail", true) -> Wording.Link.keyNotListed
            m.contains("timeout", true) || m.contains("timed out", true) -> Wording.Link.noAnswer
            m.contains("UnknownHost", true) || e is java.net.UnknownHostException -> Wording.HostStatus.noSuchHost
            m.contains("Connection refused", true) -> Wording.Link.refused
            else -> m
        }
    }
}
