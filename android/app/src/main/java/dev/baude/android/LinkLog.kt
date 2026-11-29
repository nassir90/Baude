package dev.baude.android

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock
import org.json.JSONObject

/** How a link went and what the device was doing as it did (TelemetryLink's reason, cause and place): worked out from
 * what the link saw and what LinkLog knows of the device, apart so it's tested on its own. */
object LinkReasons {
    const val CHANGED_MS = 30_000L // (the network changed this soon before: it's why)
    const val FROZE_MS = 60_000L   // (the process found frozen this soon before: it's why)

    /** What a link saw as it ended: let go of here (stopped), the host's key waiting on you (key), nothing to reach it
     * through (noRoute), its hello not answered with one (helloRefused), nothing heard for SILENT_MS (silent), its stream
     * ended (eof), the exception it ended with (error), what the host's end said (said) and its command's exit status. */
    data class Seen(val stopped: Boolean = false, val key: Boolean = false, val noRoute: Boolean = false,
                    val helloRefused: Boolean = false, val silent: Boolean = false, val eof: Boolean = false,
                    val error: Throwable? = null, val said: String = "", val exit: Int = -1)

    /** The device as a link went: its network (null: none), how long since that changed and since the process was last
     * found frozen (null: not since the app started), and whether it's in Doze, the app in front, the screen on (null:
     * not known). */
    data class Device(val network: String? = null, val changedAgoMs: Long? = null, val frozeAgoMs: Long? = null,
                      val idle: Boolean? = null, val front: Boolean? = null, val screen: Boolean? = null)

    /** How it went (TelemetryLink's reason). */
    fun reason(s: Seen): String {
        if (s.stopped) return "let_go"
        if (s.key) return "key"
        if (s.noRoute) return "no_route"
        s.error?.let { return errorReason(it) }
        if (s.helloRefused) return "hello_refused"
        if (s.silent) return "silent"
        if (s.said.isNotBlank() || s.exit > 0) return "server_closed"
        return "eof"
    }

    /** An exception's reason, by its class and message and those of its causes (JSch wraps the socket's). */
    fun errorReason(e: Throwable): String {
        val chain = generateSequence(e) { it.cause?.takeIf { c -> c !== it } }.take(5).toList()
        fun any(test: (Throwable) -> Boolean) = chain.any(test)
        fun says(vararg bits: String) = any { t -> bits.any { b -> (t.message ?: "").contains(b, true) } }
        return when {
            says("Auth fail", "couldn't sign", "authorized_keys") -> "auth"
            any { it is java.net.UnknownHostException } || says("UnknownHost") -> "dns"
            any { it is java.net.SocketTimeoutException } || says("timeout", "timed out") -> "timeout"
            any { it is java.net.ConnectException } || says("Connection refused") -> "refused"
            else -> "socket"
        }
    }

    /** What the device was doing that it likely went with, the likeliest first (TelemetryLink's cause), or null. */
    fun cause(d: Device): String? = when {
        d.network == null -> "network_lost"
        d.changedAgoMs != null && d.changedAgoMs <= CHANGED_MS -> "network_changed"
        d.frozeAgoMs != null && d.frozeAgoMs <= FROZE_MS -> "frozen"
        d.idle == true -> "idle"
        d.screen == false -> "screen_off"
        d.front == false -> "background"
        else -> null
    }

    /** How a connection goes (TelemetryLink's place): ssh to a host on the local network (lan) or not (direct), a member
     * through a host (relay); null for this phone's own host, which isn't a link. */
    fun place(p: Place): String? = when (p) {
        is Place.Direct -> if (isLan(p.host.address)) "lan" else "direct"
        is Place.Member -> "relay"
        is Place.Phone -> null
    }

    /** Is an address on the local network: a .local name or one without a dot, or a private, link-local or unique
     * local address? */
    fun isLan(address: String): Boolean {
        val a = address.trim().lowercase().removePrefix("[").removeSuffix("]")
        if (a.endsWith(".local") || a.endsWith(".lan") || a == "localhost") return true
        val v4 = a.split(".").mapNotNull { it.toIntOrNull() }.takeIf { it.size == 4 && a.count { c -> c == '.' } == 3 }
        if (v4 != null) return v4[0] == 10 || v4[0] == 127 || v4[0] == 192 && v4[1] == 168 ||
            v4[0] == 172 && v4[1] in 16..31 || v4[0] == 169 && v4[1] == 254
        if (':' in a) return a.startsWith("fe80:") || a.startsWith("fc") || a.startsWith("fd") || a == "::1"
        return '.' !in a
    }

    /** A TelemetryLink row: kind's, at at (seconds since the epoch), the device as d has it, and more (nulls left out). */
    fun row(kind: String, at: Double, d: Device, vararg more: Pair<String, Any?>): JSONObject {
        val o = JSONObject().put("at", Math.round(at * 1000) / 1000.0).put("app", "phone").put("kind", kind)
            .put("network", d.network ?: JSONObject.NULL)
        d.screen?.let { o.put("screen", it) }
        d.front?.let { o.put("front", it) }
        d.idle?.let { o.put("idle", it) }
        for ((k, v) in more) when (v) {
            null -> {}
            is Double -> o.put(k, Math.round(v * 1000) / 1000.0)
            is String -> o.put(k, v.take(200))
            else -> o.put(k, v)
        }
        return o
    }

    /** A link's row as it goes down (it was up: down) or a try fails (failed): how, and what the device was doing. */
    fun ended(up: Boolean, at: Double, d: Device, host: String, name: String?, place: String?, s: Seen, said: String?,
              upSeconds: Double?, downSeconds: Double?, attempt: Int, trace: String? = null): JSONObject {
        val reason = reason(s)
        return row(if (up) "down" else "failed", at, d, "host" to host, "name" to name, "place" to place, "reason" to reason,
            "cause" to if (reason == "let_go") null else cause(d), "error" to (s.error?.let(::errorSaid) ?: s.said.ifBlank { null }),
            "said" to said, "up_seconds" to if (up) upSeconds else null, "down_seconds" to if (up) null else downSeconds,
            "attempts" to if (up) null else attempt, "trace" to trace)
    }

    /** An exception as a row's error says it: its class and message, and its cause's where it has one. */
    fun errorSaid(e: Throwable): String {
        val own = "${e.javaClass.name}: ${e.message.orEmpty()}".trimEnd(':', ' ')
        val c = e.cause?.takeIf { it !== e } ?: return own
        return "$own (${c.javaClass.name}: ${c.message.orEmpty()})".take(200)
    }
}

/** This app's links' drops, failed tries and comebacks, and what the device did that they may go with (the app in
 * front or put away, the screen on or off, Doze, the default network changing, the process found frozen): a
 * TelemetryLink each, held till Telemetry tells them to this phone's host (as PhoneErrors' errors are), dropped if its
 * telemetry is off. */
object LinkLog {
    private const val PENDING_MAX = 1000
    private const val FROZEN_SHOWN_MS = 10_000L // (a freeze this long or longer: a row of its own)
    private val pending = ArrayList<JSONObject>()
    @Volatile var network: String? = null
        private set
    @Volatile private var changedAt = 0L // (SystemClock.elapsedRealtime, of each of these: 0, not since the app started)
    @Volatile private var frozeAt = 0L
    @Volatile private var screen: Boolean? = null
    @Volatile private var front: Boolean? = null
    @Volatile private var idle: Boolean? = null
    private var installed = false
    var wake: () -> Unit = {}

    /** The device as it is now. */
    fun device(): LinkReasons.Device {
        val now = SystemClock.elapsedRealtime()
        return LinkReasons.Device(network, changedAt.takeIf { it > 0 }?.let { now - it }, frozeAt.takeIf { it > 0 }?.let { now - it },
            idle, front, screen)
    }

    private fun now() = System.currentTimeMillis() / 1000.0

    @Synchronized
    fun add(row: JSONObject) {
        if (pending.size >= PENDING_MAX) pending.removeAt(0)
        pending.add(row)
        wake()
    }

    /** What's happened since they were last taken. */
    @Synchronized
    fun take(): List<JSONObject> = ArrayList(pending).also { pending.clear() }

    /** Rows taken but not kept (the host wasn't there): held again, before any since. */
    @Synchronized
    fun giveBack(rows: List<JSONObject>) {
        pending.addAll(0, rows)
        while (pending.size > PENDING_MAX) pending.removeAt(0)
    }

    /** What the device does, followed from now: its default network, the screen, Doze. */
    fun install(ctx: Context) {
        synchronized(this) { if (installed) return; installed = true }
        val pm = ctx.getSystemService(PowerManager::class.java)
        screen = try { pm?.isInteractive } catch (_: Exception) { null }
        idle = try { pm?.isDeviceIdleMode } catch (_: Exception) { null }
        try {
            val cm = ctx.getSystemService(ConnectivityManager::class.java)
            network = cm.activeNetwork?.let { said(it, cm.getNetworkCapabilities(it)) }
            cm.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(n: Network, caps: NetworkCapabilities) = networkIs(said(n, caps))
                override fun onLost(n: Network) = networkIs(null)
            })
        } catch (_: Exception) {
        }
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                when (i.action) {
                    Intent.ACTION_SCREEN_ON -> lifecycle("screen_on") { screen = true }
                    Intent.ACTION_SCREEN_OFF -> lifecycle("screen_off") { screen = false }
                    PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED -> {
                        val now = try { pm?.isDeviceIdleMode } catch (_: Exception) { null } ?: return
                        if (now != idle) lifecycle(if (now) "idle_on" else "idle_off") { idle = now }
                    }
                }
            }
        }
        val f = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED)
        }
        try {
            if (Build.VERSION.SDK_INT >= 33) ctx.registerReceiver(r, f, Context.RECEIVER_NOT_EXPORTED) else ctx.registerReceiver(r, f)
        } catch (_: Exception) {
        }
    }

    /** A network as a row says it: its transport and its id ("wifi 104"). */
    private fun said(n: Network, caps: NetworkCapabilities?): String {
        val t = when {
            caps == null -> "?"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> "vpn"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            else -> "other"
        }
        return "$t $n"
    }

    private fun networkIs(now: String?) {
        val before = network
        if (now == before) return
        network = now
        changedAt = SystemClock.elapsedRealtime()
        add(LinkReasons.row("network", now(), device(), "network_before" to before))
    }

    private fun lifecycle(kind: String, set: () -> Unit) {
        set()
        add(LinkReasons.row(kind, now(), device()))
    }

    /** The app in front, or put away (Telemetry.resumed's and paused's). */
    fun front(now: Boolean) {
        if (front == now) return
        lifecycle(if (now) "front" else "back") { front = now }
    }

    /** (any thread) The process found to have been stopped for ms (a link's pinger slept far longer than it asked):
     * the device asleep, or the app frozen in the background. Each freeze once, however many links find it. */
    fun froze(ms: Long) {
        val now = SystemClock.elapsedRealtime()
        synchronized(this) {
            if (now - frozeAt < 5_000) return
            frozeAt = now
        }
        if (ms >= FROZEN_SHOWN_MS) add(LinkReasons.row("frozen", now(), device(), "frozen_seconds" to ms / 1000.0))
    }

    /** A link up (again): after downMs (since it went, or since it was first tried) and attempts tries. */
    fun up(host: String, name: String?, place: String?, downMs: Long, attempts: Int) = add(LinkReasons.row("up", now(), device(),
        "host" to host, "name" to name, "place" to place, "down_seconds" to downMs / 1000.0, "attempts" to attempts))

    /** A link down (up: it was) or a try failed: s, what it saw; said, why as the app says it; upMs, how long it was up;
     * downMs, how long it's been down; attempt, which try; trace, the trace id of the last request sent on it. A failed
     * try past the fifth is a row only each tenth. */
    fun ended(up: Boolean, host: String, name: String?, place: String?, s: LinkReasons.Seen, said: String?, upMs: Long,
              downMs: Long, attempt: Int, trace: String? = null) {
        if (!up && attempt > 5 && attempt % 10 != 0) return
        add(LinkReasons.ended(up, now(), device(), host, name, place, s, said, upMs / 1000.0, downMs / 1000.0, attempt, trace))
    }
}
