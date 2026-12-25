package dev.baude.android

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlin.math.roundToInt
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicReference

/** A watched browser's frames made pictures: each decoded into one that's been off the screen a while, not into a new
 * one (megabytes, many a second). */
internal class Frames {
    private val spare = ArrayDeque<Bitmap>()
    private var on: Bitmap? = null
    private var before: Bitmap? = null // (the last one on the screen: may still be being drawn)

    fun decode(jpeg: ByteArray): Bitmap? {
        val into = synchronized(this) { spare.removeFirstOrNull() }
        val how = BitmapFactory.Options().apply { inMutable = true; inBitmap = into }
        return try {
            BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, how)
        } catch (_: IllegalArgumentException) { // (it doesn't fit there: the picture's size changed)
            how.inBitmap = null
            BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, how)
        }
    }

    /** It's on the screen now, in place of the last. */
    @Synchronized fun shown(b: Bitmap) {
        before?.let(::free)
        before = on
        on = b
    }

    /** It's done with (never shown, a newer one come before it was). */
    @Synchronized fun free(b: Bitmap) {
        if (spare.size < 2) spare.addLast(b)
    }
}

/** A Bot's browser watched, as Baude's Browser page's Stream does from another machine: a connection of its own to
 * the Bot's host (one watch a connection), emission_watch on it, each frame (a JPEG) shown and acknowledged, its
 * state (tabs, the page's size, what's asked) kept; its picture's size told as it changes. */
internal class CaptureRetry {
    private var next = 3000L
    var pending = false
        private set
    var reason: String? = null
        private set

    fun failed(message: String): Long? {
        if (pending) return null
        pending = true
        reason = reason ?: message
        return next.also { next = (next * 2).coerceAtMost(60000L) }
    }

    fun resume() { pending = false }
    fun clear() { pending = false; reason = null; next = 3000L }
}

class Watch(
    private val hostId: String,
    private val bot: Msg.BotRef?,
    private val connect: (String, (Connection, JSONObject) -> Unit, (Connection) -> Unit) -> Connection? = Mesh::watch,
) {
    val frame = mutableStateOf<ImageBitmap?>(null) // (read as the picture's drawn, not as the page is made: many a second)
    val shape = mutableStateOf<IntSize?>(null) // (its size; null while there's none)
    private val frames = Frames()
    /** A frame come by a connection, and its number there. */
    private class Came(val picture: Bitmap, val n: Int, val by: Connection)
    private val come = AtomicReference<Came?>(null) // (the newest, not on the screen yet)
    val state = mutableStateOf<Msg.WatchState?>(null)
    val status = mutableStateOf("connecting") // (connecting, watching, failed, stopped)
    val why = mutableStateOf<String?>(null)
    @Volatile var size = IntSize(1080, 1600)
    /** The page gives no picture, its host there all the same: its browser's driven meanwhile (BaudeInternal#791). */
    val blind = mutableStateOf(false)
    val round = mutableIntStateOf(0) // (one more each watch's first state: the page fitted again for each)
    @Volatile private var fresh = false
    @Volatile var woken = false // (started though it'd be a blank page: an address typed, #484)
    private val later = android.os.Handler(android.os.Looper.getMainLooper())
    private var conn: Connection? = null
    private val retry = CaptureRetry()
    // The writer queue exists before hello completes. Only the up callback
    // starts a watch on a new connection, even if a retry timer fires first.
    private var ready: Long? = null
    // A failed watch's host says why, then that it's ended: that end is still to come, and isn't the next watch's.
    private var endDue = false
    private var wanted = false // (looked at again as soon as the watch that's failing is over)
    private fun ready(c: Connection) = conn === c && c.state == "up" && ready == c.handshake
    private val retryWatch = Runnable {
        if (retry.pending) conn?.let {
            if (!ready(it)) return@Runnable
            retry.resume()
            ask(it)
        }
    }

    private fun retryCapture(reason: String? = retry.reason): Boolean {
        if (reason == null) return false
        retry.failed(reason)?.let { later.postDelayed(retryWatch, it) }
        blind.value = conn?.let(::ready) == true
        if (wanted) again()
        return true
    }

    /** Something was done in the browser (another tab picked, the page read again): looked at again now, not once the
     * wait since the last failure is over. */
    fun again() {
        val c = conn?.takeIf(::ready) ?: return
        if (retry.reason == null) return
        // (its host takes one watch a connection: the one going on, or not said to be over yet, first)
        if (!retry.pending || endDue) { wanted = true; return }
        later.removeCallbacks(retryWatch)
        retry.resume()
        wanted = false
        ask(c)
    }

    private fun resetRetry() {
        later.removeCallbacks(retryWatch)
        retry.clear()
        blind.value = false
        endDue = false
        wanted = false
    }

    /** The watch asked for: lazily (not started if it'd be a blank page: its host says idle) till it's woken. */
    @Volatile private var lazyRefused = false // (a host from before it: watched as it was)

    private fun ask(c: Connection) {
        fresh = true
        Mesh.post { if (status.value == "idle") status.value = "connecting" }
        val sent = c.send(Msg.EmissionWatch(req = REQ, bot = bot, default = if (bot == null) true else null, maxW = size.width.coerceAtLeast(200),
            maxH = size.height.coerceAtLeast(200)).json().apply { if (bot != null && !woken && !lazyRefused) put("lazy", true) })
        if (!sent) Mesh.post { if (conn === c) retryCapture() }
    }

    /** Started for what's been asked of it (an address typed), and watched as it comes up. */
    fun wake() {
        if (woken) return
        woken = true
        if (status.value == "idle") conn?.let { c ->
            val current = ready
            later.postDelayed({ if (ready(c) && ready == current && status.value == "idle") ask(c) }, 500)
        }
    }

    fun start() {
        conn = connect(hostId, ::heard) { c ->
            if (conn !== c) return@connect
            if (c.state == "up") {
                if (ready(c)) return@connect
                ready = c.handshake
                later.removeCallbacks(retryWatch)
                retry.resume()
                if (retry.reason == null) status.value = "connecting"
                blind.value = retry.reason != null
                endDue = false
                wanted = false
                ask(c)
            } else {
                ready = null
                blind.value = false
                if (c.state != "down" || status.value != "watching") return@connect
                status.value = "failed"
                why.value = Wording.BotBrowser.cantConnect
            }
        }
    }

    fun stop() {
        ready = null
        resetRetry()
        conn?.stop()
        conn = null
    }

    /** The picture's new size (device pixels), for frames that fit it. */
    fun resized(to: IntSize) {
        if (to == size || to.width < 1) return
        size = to
        conn?.send(Msg.EmissionWatchSay(line = Msg.WatchSay(maxW = to.width.coerceAtLeast(200),
            maxH = to.height.coerceAtLeast(200))).json())
    }

    /** (on its connection's thread) What the watch says. */
    private fun heard(c: Connection, msg: JSONObject) {
        if (msg.optInt("req", -1) != REQ) return
        when (msg.optString("op")) {
            Op.EMISSION_WATCHING -> Mesh.post {
                if (conn === c) endDue = false
                if (conn === c && retry.reason == null) { status.value = "watching"; why.value = null }
            }
            Op.ERROR -> if (!woken && !lazyRefused && Msg.Error.from(msg).said.orEmpty().contains("lazy")) {
                lazyRefused = true
                ask(c)
            } else Mesh.post {
                if (conn === c && !retryCapture()) {
                    status.value = "failed"
                    why.value = Msg.Error.from(msg).said.orEmpty()
                }
            }
            Op.EMISSION_WATCH_END -> if (msg.optBoolean("idle")) Mesh.post { // (it'd be a blank page: not started,
                if (conn !== c) return@post
                resetRetry()
                why.value = null
                status.value = "idle"                                                // looked at again in a while)
                frame.value = null
                shape.value = null
                val current = ready
                later.postDelayed({ if (ready(c) && ready == current && status.value == "idle" && !woken) ask(c) }, IDLE_MS)
            } else Mesh.post {
                if (conn === c && endDue) {
                    endDue = false
                    if (wanted) again()
                    return@post
                }
                if (conn === c && !retryCapture() && status.value != "failed") status.value = "stopped"
            }
            Op.EMISSION_FRAME -> {
                val jpeg = carried(msg, "jpeg")
                val f = Msg.EmissionFrame.from(msg)
                f.state?.let { s ->
                    val first = fresh
                    fresh = false
                    Mesh.post {
                        state.value = s
                        if (first) round.intValue++
                    }
                }
                f.error?.let { e ->
                    Mesh.post {
                        if (conn === c) {
                            status.value = "failed"
                            endDue = true
                            retryCapture(e)
                            why.value = retry.reason
                            shape.value = null
                            frame.value = null
                        }
                    }
                    return
                }
                if (jpeg.isEmpty()) return
                val bmp = frames.decode(jpeg) ?: return
                // (one not shown before this came is let go of: this is what the page is now)
                val late = come.getAndSet(Came(bmp, f.frame?.toInt() ?: 0, c))
                if (late != null) frames.free(late.picture) else Mesh.post(::show)
            }
        }
    }

    /** The newest frame put on the screen, and said to be. */
    private fun show() {
        val f = come.getAndSet(null) ?: return
        if (f.by !== conn || retry.pending || (status.value == "failed" && retry.reason == null)) {
            frames.free(f.picture)
            return
        }
        resetRetry()
        why.value = null
        val bmp = f.picture
        frames.shown(bmp)
        frame.value = bmp.asImageBitmap()
        shape.value = IntSize(bmp.width, bmp.height)
        status.value = "watching"
        f.by.send(Msg.EmissionWatchSay(line = Msg.WatchSay(ack = f.n)).json())
    }

    companion object {
        const val REQ = 1 // (the watch's own: no request of the connection's is numbered so)
        const val IDLE_MS = 5_000L // (a browser not started, as it'd be blank: looked at again this often, #484)
    }
}

/** c, a scroll where last, a scroll not sent yet, is too: made one with it. (A link slower than a finger had them wait in
 * line, the page still scrolling after the finger's gone.) */
internal fun scrolledOn(last: JSONObject?, c: JSONObject): Boolean {
    if (last == null || last.optString("op") != "scroll" || c.optString("op") != "scroll") return false
    if (listOf("tab", "x", "y").any { last.opt(it) != c.opt(it) }) return false
    for (d in listOf("dx", "dy")) last.put(d, last.optInt(d) + c.optInt(d))
    return true
}

/** The browser's calls (the emission op's), sent one at a time in turn, each answered before the next (Asks). */
private class Calls(val hostId: String, val bot: Msg.BotRef?, val went: (String) -> Unit, val failed: (String) -> Unit) {
    var exits by mutableStateOf(emptyList<HostItem>())
    var chosen by mutableStateOf("")
    private val queue = ArrayDeque<JSONObject>()
    private var going = false

    fun call(c: JSONObject) {
        if (scrolledOn(queue.lastOrNull(), c)) return
        queue.addLast(c.put("from_pane", true))
        next()
    }

    private fun next() {
        if (going) return
        val c = queue.removeFirstOrNull() ?: return
        going = true
        Mesh.ask(hostId, Msg.Emission(bot = bot, default = if (bot == null) true else null, call = c).json()) { r ->
            going = false
            val error = if (r.optString("op") == Op.ERROR) Msg.Error.from(r).error.orEmpty()
            else Msg.EmissionReply.from(r).result?.optString("error")?.ifBlank { null }
            val op = c.optString("op")
            if (op == "exit_nodes" || op == "exit_node") {
                val result = r.optJSONObject("result")
                val nodes = result?.optJSONArray("exit_nodes")
                if (nodes != null) {
                    exits = (0 until nodes.length()).mapNotNull { i ->
                        val entry = nodes.optJSONArray(i) ?: return@mapNotNull null
                        HostItem(entry.optString(0), if (i == 0) Wording.Emission.profileHost else entry.optString(1), Adwaita.NetworkServer)
                    }
                    chosen = result.optString("exit_node")
                } else if (op == "exit_nodes") exits = emptyList()
            }
            // (a page not fitted to the screen isn't said, as Baude's browser pane doesn't)
            if (error != null && op != "exit_nodes" && op != "resize") failed(if (error in setOf(Wording.Hosts.notThere, Wording.Hosts.gone, "not connected"))
                Wording.BotBrowser.cantConnect else Wording.BotBrowser.couldntDo(op = op))
            else if (error == null) went(op)
            next()
        }
    }
}

/** A Bot's browser (Baude's Browser page): its own Emission on its host, watched while the page is shown and driven
 * from here (a tap clicks, a drag scrolls, the keyboard types into the page), with back, forward, reload, the address,
 * a new tab, its tabs and what its pages ask; Read-only keeps it from being driven. */
@Composable
fun BrowserPage(hostId: String, sid: String, name: String, here: Boolean, profile: Msg.BotRef? = null,
                connect: (String, (Connection, JSONObject) -> Unit, (Connection) -> Unit) -> Connection? = Mesh::watch) {
    var owner by remember(hostId, sid, profile?.id) { mutableStateOf(hostId) }
    var shared by remember(hostId, sid, profile?.id) { mutableStateOf(false) }
    val bot = remember(sid, name, profile?.id) { profile ?: Msg.BotRef(id = sid, name = name) }
    androidx.compose.runtime.key(owner, shared, bot.id, sid) {
        ProfilePage(owner, sid, here, if (shared) null else bot, bot.name.orEmpty().ifBlank { Wording.Chats.chat }, connect) { node, default ->
            owner = node
            shared = default
        }
    }
}

@Composable
private fun ProfilePage(hostId: String, sid: String, here: Boolean, bot: Msg.BotRef?, chatName: String,
                        connect: (String, (Connection, JSONObject) -> Unit, (Connection) -> Unit) -> Connection?,
                        select: (String, Boolean) -> Unit) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    val density = LocalDensity.current
    val watch = remember(hostId, sid) { Watch(hostId, bot, connect) }
    var said by remember { mutableStateOf<String?>(null) }
    val calls = remember(hostId, sid) { Calls(hostId, bot, { if (it in NAVIGATES) watch.again() }) { said = it } }
    val prefs = ctx.getSharedPreferences("browser", Context.MODE_PRIVATE)
    var readOnly by remember(sid) { mutableStateOf(prefs.getBoolean("ro:$sid", false)) }
    var picture by remember { mutableStateOf(IntSize.Zero) }
    var typing by remember { mutableStateOf(false) }
    Mesh.tick.value
    val s = Mesh.session(hostId, sid)
    val reachable = Mesh.conn(hostId) != null // (opened before its host's connection is made: watched once it is)
    val phoned = bot != null && s?.onPhone == true // (its browser on a phone, as its host lists it: said, not watched)
    DisposableEffect(here, hostId, sid, reachable, phoned) {
        if (here && reachable && !phoned) watch.start()
        onDispose { watch.stop() }
    }
    LaunchedEffect(picture) { // (its size told once it's settled)
        if (picture.width == 0) return@LaunchedEffect
        delay(250)
        watch.resized(picture)
    }
    val state = watch.state.value
    val tab = state?.selected?.ifBlank { null }
    val now = state?.now
    val agent = state?.agent == true
    val blind = watch.blind.value // (a page that gives no picture may not answer either: what's asked next would wait on it)
    LaunchedEffect(agent, readOnly, picture, watch.round.intValue, blind) { // (the page made the picture's size, while the
        if (!agent || picture.width == 0 || blind) return@LaunchedEffect // Bot's own browser's watched: each watch's own)
        delay(300)
        if (readOnly) calls.call(JSONObject().put("op", "resize").put("restore", true))
        else calls.call(JSONObject().put("op", "resize").put("width", (picture.width / density.density).roundToInt()
            .coerceAtLeast(200)).put("height", (picture.height / density.density).roundToInt().coerceAtLeast(200))
            .put("fit", true))
    }
    fun call(o: JSONObject) {
        if (readOnly || phoned) return
        said = null
        if (tab != null && !o.has("tab") && o.optString("op") !in setOf("new_tab", "answer_prompt", "resize")) o.put("tab", tab)
        calls.call(o)
    }
    val acting = s?.acting == true && s.state == "working"
    val on = !readOnly && !phoned && (watch.status.value == "watching" || blind)
    LaunchedEffect(on, watch.round.intValue) {
        if (on && bot == null) calls.call(JSONObject().put("op", "exit_nodes"))
    }
    val idle = !readOnly && !phoned && watch.status.value == "idle" // (not started: its address starts it, #484)
    Column(Modifier.fillMaxSize()) {
        // the toolbar: back, forward, reload (stop while it loads), the address, a new tab, typing, read-only
        Row(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            IconButton(Adwaita.GoPrevious, Wording.Browser.back, enabled = on && (now == null || now.back == true)) {
                call(JSONObject().put("op", "navigate").put("url", "back")) }
            IconButton(Adwaita.GoNext, Wording.Browser.forward, enabled = on && now?.forward == true) {
                call(JSONObject().put("op", "navigate").put("url", "forward")) }
            val loading = now?.loading == true
            IconButton(if (loading) Adwaita.WindowClose else Adwaita.ViewRefresh, Wording.Browser.reload, enabled = on) {
                call(JSONObject().put("op", "navigate").put("url", "reload")) }
            AddressField(now?.url.orEmpty(), { watch.wake(); call(JSONObject().put("op", "navigate").put("url", it)) },
                Modifier.weight(1f), enabled = on || idle)
            Box {
                var open by remember { mutableStateOf(false) }
                IconButton(Adwaita.WebBrowser, Wording.Emission.profileOn(host = Mesh.label(hostId))) { open = true }
                Popover(open, { open = false }) {
                    val nodes = Mesh.reached("emission_watch")
                    val items = nodes.flatMap { (id, label) ->
                        listOf(HostItem("chat/$id", "$chatName · $label", Adwaita.NetworkServer),
                            HostItem("default/$id", Wording.Emission.defaultOn(host = label), Adwaita.NetworkServer))
                    }
                    val picked = if (bot == null) "default/$hostId" else "chat/$hostId"
                    Text(Wording.Emission.profile, style = Type.bold, modifier = Modifier.padding(10.dp))
                    HostList(items, setOf(picked), several = false) { key, _ ->
                        open = false
                        select(key.substringAfter('/'), key.startsWith("default/"))
                    }
                }
            }
            if (calls.exits.isNotEmpty()) Box {
                var open by remember { mutableStateOf(false) }
                val selected = calls.exits.find { it.key == calls.chosen }?.name
                IconButton(Adwaita.NetworkServer, selected?.let { Wording.Emission.exitNodeNamed(name = it) } ?: Wording.Emission.exitNode, enabled = on) { open = true }
                Popover(open, { open = false }) {
                    Text(Wording.Emission.exitNode, style = Type.bold, modifier = Modifier.padding(10.dp))
                    HostList(calls.exits, setOf(calls.chosen), several = false) { key, _ ->
                        open = false
                        calls.call(JSONObject().put("op", "exit_node").put("node", key))
                    }
                }
            }
            IconButton(Adwaita.ListAdd, Wording.Browser.newTab, enabled = on) { call(JSONObject().put("op", "new_tab").put("url", "about:blank")) }
            IconButton(Adwaita.InputKeyboard, Wording.BotBrowser.typeInto, enabled = on,
                background = if (typing) c.fg.copy(alpha = 0.10f) else null) { typing = !typing }
            IconButton(if (readOnly) Adwaita.ChangesPrevent else Adwaita.ChangesAllow, Wording.BotBrowser.readOnly,
                background = if (readOnly) c.fg.copy(alpha = 0.10f) else null) {
                readOnly = !readOnly
                prefs.edit().putBoolean("ro:$sid", readOnly).apply()
            }
        }
        val tabs = state?.tabs.orEmpty()
        TabStrip(
            tabs = tabs.map { t ->
                Shown(t.tab.orEmpty(), t.title.orEmpty().ifBlank { t.url.orEmpty() }.ifBlank { Wording.Browser.untitledTab }, t.loading == true,
                    acting = acting && t.acted == true)
            },
            selected = tab,
            pick = { call(JSONObject().put("op", "select_tab").put("tab", it)) },
            close = { call(JSONObject().put("op", "close_tab").put("tab", it)) },
            enabled = on,
            autohide = true,
        )
        for (p in state?.prompts.orEmpty()) PromptCard(p) { accept, text ->
            call(JSONObject().put("op", "answer_prompt").put("id", p.optString("id")).put("accept", accept).apply {
                if (text != null) put("text", text) })
        }
        if (typing) TypeRow(!readOnly) { call(it) }
        // the page: inside the frame, the picture letterboxed in it
        Box(Modifier.fillMaxSize().padding(start = Gap.inside, end = Gap.inside, bottom = Gap.inside)
            .border(if (acting) 2.dp else 1.dp, if (acting) c.accentBg else c.rule).background(c.inside)
            .padding(1.dp).onSizeChanged { picture = it }) { // (the same size while the Bot acts: its border over the edge)
            val shape = watch.shape.value
            if (phoned) {
                StatusPage(Adwaita.WebBrowser, Wording.BotBrowser.onPhone)
                return@Box
            }
            if (shape == null) {
                when (watch.status.value) {
                    "failed" -> StatusPage(Adwaita.WebBrowser, Wording.BotBrowser.couldntOpen, watch.why.value)
                    "stopped" -> StatusPage(Adwaita.WebBrowser, Wording.BotBrowser.stopped, Wording.BotBrowser.restartsOnOpen)
                    // (not started: says nothing, as on the desktop (#1061): it starts when an agent uses it)
                    "idle" -> {}
                    else -> StatusPage(Adwaita.WebBrowser, if (here) Wording.BotBrowser.connecting else Wording.BotBrowser.noPages)
                }
                return@Box
            }
            val latest = androidx.compose.runtime.rememberUpdatedState(state)
            val send = androidx.compose.runtime.rememberUpdatedState<(JSONObject) -> Unit> { call(it) }
            val title = now?.title.orEmpty()
            Box(Modifier.fillMaxSize().semantics { contentDescription = title; role = Role.Image }
                .pointerTaps(shape, picture, { latest.value }, { readOnly }) { send.value(it) }
                .drawBehind {
                    val bmp = watch.frame.value ?: return@drawBehind
                    val s = minOf(size.width / bmp.width, size.height / bmp.height)
                    val at = IntSize((bmp.width * s).roundToInt(), (bmp.height * s).roundToInt())
                    drawImage(bmp, dstOffset = IntOffset((size.width.roundToInt() - at.width) / 2, (size.height.roundToInt() - at.height) / 2),
                        dstSize = at)
                })
            if (watch.status.value == "stopped") Text(Wording.BotBrowser.stoppedAgain(again = Wording.BotBrowser.restartsOnOpen),
                style = Type.caption, color = c.dim, modifier = Modifier.align(Alignment.BottomCenter)
                    .background(c.inside).padding(start = 8.dp, end = 8.dp, bottom = 4.dp))
        }
        said?.let { Text(it, style = Type.caption, color = c.dim, modifier = Modifier.padding(horizontal = 10.dp, vertical = 2.dp)) }
    }
}

/** What changes the page in front, or which one it is. */
private val NAVIGATES = setOf("navigate", "select_tab", "close_tab", "new_tab")

/** Where a point on the picture is on the page, in its CSS pixels (as the pane works it out: the frame letterboxed in
 * the picture, then the page's own size over the frame's); null outside the frame. */
private fun css(p: Offset, frame: IntSize, picture: IntSize, state: Msg.WatchState?): Pair<Double, Double>? {
    val fw = frame.width.toDouble()
    val fh = frame.height.toDouble()
    val s = minOf(picture.width / fw, picture.height / fh)
    val ox = (picture.width - fw * s) / 2
    val oy = (picture.height - fh * s) / 2
    val fx = (p.x - ox) / s
    val fy = (p.y - oy) / s
    if (fx < 0 || fy < 0 || fx > fw || fy > fh) return null
    val view = state?.view
    val vw = view?.getOrNull(0)?.toDouble()?.takeIf { it > 0 } ?: fw
    val vh = view?.getOrNull(1)?.toDouble()?.takeIf { it > 0 } ?: fh
    return Math.round(fx * vw / fw * 10) / 10.0 to Math.round(fy * vh / fh * 10) / 10.0
}

/** A tap clicks (twice, a double click; held, the right button), a drag scrolls the page (sent as it goes: Calls
 * makes one of those that have to wait). */
private fun Modifier.pointerTaps(frame: IntSize, picture: IntSize, state: () -> Msg.WatchState?, readOnly: () -> Boolean,
                                 call: (JSONObject) -> Unit): Modifier = this
    .pointerInput(frame, picture) {
        fun click(p: Offset, press: Int, button: String) {
            if (readOnly()) return
            val (x, y) = css(p, frame, picture, state()) ?: return
            call(JSONObject().put("op", "click").put("x", x).put("y", y).put("css", true).put("press", press)
                .put("button", button))
        }
        detectTapGestures(onTap = { click(it, 1, "left") }, onDoubleTap = { click(it, 2, "left") },
            onLongPress = { click(it, 1, "right") })
    }
    .pointerInput(frame, picture) {
        var at: Pair<Double, Double>? = null
        var dx = 0.0
        var dy = 0.0
        var last = 0L
        var k = 1.0
        val fw = frame.width.toDouble()
        fun flush() {
            val p = at ?: return
            if (dx == 0.0 && dy == 0.0) return
            call(JSONObject().put("op", "scroll").put("x", p.first).put("y", p.second).put("css", true)
                .put("dx", Math.round(dx).toInt()).put("dy", Math.round(dy).toInt()))
            dx = 0.0
            dy = 0.0
            last = System.currentTimeMillis()
        }
        detectDragGestures(onDragStart = {
            at = if (readOnly()) null else css(it, frame, picture, state())
            val view = state()?.view // (the page's pixels a picture's pixel is)
            k = (view?.getOrNull(0)?.toDouble()?.takeIf { w -> w > 0 } ?: fw) / fw /
                minOf(picture.width / fw, picture.height / frame.height.toDouble())
        },
            onDragEnd = { flush(); at = null }, onDragCancel = { at = null }) { change, d ->
            change.consume()
            dx -= d.x * k
            dy -= d.y * k
            if (System.currentTimeMillis() - last >= 16) flush()
        }
    }

/** Typing into the page: what's written here typed as it's written (taken back, Backspace), Enter and Backspace
 * keys beside it. */
@Composable
private fun TypeRow(enabled: Boolean, call: (JSONObject) -> Unit) {
    val c = LocalBaude.current
    var text by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Row(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        Box(Modifier.weight(1f).clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))
            .padding(horizontal = 8.dp, vertical = 7.dp)) {
            if (text.isEmpty()) Text(Wording.BotBrowser.typeInto, style = Type.body, color = c.dim)
            BasicTextField(text, { now ->
                val same = text.commonPrefixWith(now).length // (a correction: what changed taken back, then typed)
                repeat(text.length - same) { call(JSONObject().put("op", "key").put("keys", "Backspace")) }
                val added = now.substring(same)
                if (added == " ") call(JSONObject().put("op", "key").put("keys", "Space"))
                else if (added.isNotEmpty()) call(JSONObject().put("op", "type").put("text", added).put("anywhere", true))
                text = now
            }, enabled = enabled, singleLine = true, textStyle = Type.body.copy(color = c.fg), cursorBrush = SolidColor(c.accentBg),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { call(JSONObject().put("op", "key").put("keys", "Enter")); text = "" }),
                modifier = Modifier.fillMaxWidth().focusRequester(focus))
        }
        IconButton(Adwaita.EditClear, Wording.PhoneKeys.backspace, enabled = enabled) { call(JSONObject().put("op", "key").put("keys", "Backspace")) }
        IconButton(Adwaita.Return, Wording.PhoneKeys.enter, enabled = enabled) {
            call(JSONObject().put("op", "key").put("keys", "Enter")); text = "" }
    }
}

/** What a page asks (an alert, a confirm, a prompt, a sign-in, files to upload): Cancel and OK. */
@Composable
private fun PromptCard(p: JSONObject, answer: (Boolean, String?) -> Unit) {
    val c = LocalBaude.current
    val kind = p.optString("kind")
    var text by remember(p.optString("id")) { mutableStateOf(p.optString("default")) }
    Column(Modifier.fillMaxWidth().padding(6.dp).card(c), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(when (kind) {
            "sign_in" -> p.optString("host").ifBlank { Wording.Browser.aSite }.let { host ->
                p.optString("realm").let { if (it.isNotBlank()) Wording.Browser.signInRealm(host = host, realm = it)
                    else Wording.Browser.signIn(host = host) } }
            "files" -> Wording.BotBrowser.asksForFiles
            else -> p.optString("message")
        }, style = Type.body, color = c.fg)
        if (kind == "prompt") Field(text, { text = it }, "")
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (kind != "alert") Button(Wording.Common.cancel) { answer(false, null) }
            if (kind != "files") Button(Wording.Common.ok, suggested = true) { answer(true, if (kind == "prompt") text else null) }
        }
    }
}
