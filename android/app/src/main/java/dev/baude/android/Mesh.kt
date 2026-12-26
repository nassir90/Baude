package dev.baude.android

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.BitmapFactory
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.jcraft.jsch.JSch
import org.json.JSONArray
import org.json.JSONObject
import java.util.Base64

/** A Bot, as a contact: its chat (session) on its host. */
data class Contact(val hostId: String, val session: Msg.Session) {
    val id: String get() = session.id.orEmpty()
    val name: String get() = session.bot?.name?.ifBlank { null } ?: Wording.Sidebar.bot
    val said: Double get() = (session.said ?: session.updated)?.toDouble() ?: 0.0
    val state: String get() = session.state ?: "stopped"
    val asking: Boolean get() = !session.asks.isNullOrEmpty()
    val pictureKey: String get() = "$hostId/$id/${session.bot?.picture}"
}

/** Whether "always allow" is offered for what a chat asks, as Baude offers it: for Claude Code's models (another
 * program's asks each call); or, whatever its program, where its host lists the ops it takes
 * and always_allow's one of them (a phone's agents, which keep it as claude's). */
fun alwaysOffered(m: String?, hostId: String? = null): Boolean = m == null ||
    !(m.startsWith("codex/") || m == "apple" || m.startsWith("ollama/") || m.startsWith("openai/") ||
        m.startsWith("agent/") || m.startsWith("mlx-")) ||
    hostId != null && lists(hostId, "always_allow")

/** One line of a chat as it's shown: yours, the Bot's, what it did (a tool it used: "call", by its id in the chat's
 * Calls), or a note (a background task ended, "tasknote": its call's not drawn; the conversation compacted, an API
 * error). Some aren't shown: "record", the end of a transcript record (uuid: its uuid, shown or not), "rewind", a
 * revert's mark (uuid: the record it keeps last; none, none kept), and "stopped", a turn stopped (a note, unless a call
 * of it says so). said: what a "call", "result", "use", "link" or "task" of a transcript tells, as its record has it
 * (never made text to be read again); pictures: what a "result" returned with it. */
data class Line(val kind: String, val text: String, val uuid: String? = null, val files: List<Sent> = emptyList(),
                val model: String? = null, val said: JSONObject? = null, val pictures: List<HeldPicture> = emptyList()) {
    /** Its row's in a list (drawn): no other line's. */
    val key: Long = made.incrementAndGet()
    /** Where its record starts in the bytes it was read from. */
    var from = 0

    private companion object { val made = java.util.concurrent.atomic.AtomicLong() }
}

/** A file or picture sent with a message of yours, as its record has it (kind: "image" or "file"). */
class Sent(val kind: String, val name: String, val mime: String, val picture: HeldPicture?)

/** A permission its Bot asks, not answered yet: claude's control_request (can_use_tool) for request_id. seen: its
 * host has listed it (so a listing without it means it's been answered, or its claude's gone). */
class Ask(val rid: String, val tool: String, val input: JSONObject, val toolUseId: String?) {
    val at = android.os.SystemClock.elapsedRealtime()
    var seen = false

    companion object {
        fun of(msg: JSONObject): Ask? {
            if (msg.optString("type") != "control_request") return null
            val req = msg.optJSONObject("request") ?: return null
            if (req.optString("subtype") != "can_use_tool") return null
            val rid = msg.optString("request_id").ifBlank { return null }
            return Ask(rid, req.optString("tool_name"), req.optJSONObject("input") ?: JSONObject(),
                if (req.isNull("tool_use_id")) null else req.optString("tool_use_id"))
        }
    }
}

/** A chat open: its lines, read from its transcript on its host (more read as it grows), what's sent to it. hostId:
 * the connection it's on (a member's, till that machine's reached as a host of yours: then that host's). agent: one of
 * its subagents, whose own transcript this is instead (Mesh.agentPage): read as a chat's is, nothing's sent to it. */
class Chat(hostId: String, sid: String, val agent: Subagent? = null) {
    /** Its transcript's file, where it's a subagent's (a SubagentFile's name), once its id is known. */
    val agentFile get() = agent?.agentId?.value?.ifBlank { null }?.let { "agent-$it.jsonl" }
    var sid by mutableStateOf(sid)
    var hostId by mutableStateOf(hostId)
    var inView = true // (its chat page on screen in some pane: not another page swiped to; Mesh.tellSeen)
    var holds = 0       // (the screens showing it, in any pane: attached while there's one, let go of with the last)
    var shells = 0      // (its chat screens: its listeners made with the first, let go of with the last)
    var unlisten: (() -> Unit)? = null
    val viewers = HashSet<Any>() // (the chat screens showing its chat page: in view while there's one)
    var atEnd = false // (its list scrolled to its end, its last line drawn: ChatPage; Mesh.tellSeen)
    val lines = mutableStateListOf<Line>()
    val files = mutableStateListOf<Picked>() // (picked to send: kept as the phone's turned)
    val draft = mutableStateOf<String?>(null) // (text for the box: shared from another app, or kept as the app went)
    val openers = ArrayList<(String, String) -> Unit>() // (its screens' ways to open another chat in their place)
    val taking = mutableStateListOf<Taking>() // (picked, still being read)
    val ends = HashMap<String, Int>()         // (a record's uuid: how many lines were shown up to its end)
    val busy = mutableStateOf(false)
    val thinking = mutableStateOf(false)     // (at a turn, where its host doesn't list it: Meta's)
    var activityAt by mutableStateOf(0L)     // (elapsed time of the agent's last word, call, or task update)
    val unacked = mutableStateMapOf<String, Boolean>() // (sent here, till its model first speaks or calls, or
    // its turn's over: one that failed before it said anything too)
    internal val turnEnds = ArrayList<FailedTurn>() // (turns that failed, till sayTurnsFailed says why)
    internal var endedAt: Msg.TurnEnd? = null // (where its last turn ended, told before its result is)
    internal var stopped = false             // (what's read of it since you last wrote says the turn was stopped)
    val said = mutableStateOf<String?>(null)
    val jump = mutableStateOf<String?>(null) // (a call to scroll to: Made by this chat, on the Git page)
    var reverting by mutableStateOf<Reverting?>(null) // (a revert asked, not made: the page for it may be left and come back to)
    val clearBox = mutableStateOf(false) // (a revert made: the box is emptied when next composed)
    val stream = Streamed() // (what its agent's writing and thinking now, as it comes: till its lines are read)
    val asks = mutableStateListOf<Ask>()      // (what its Bot asks, answered here: Allow, Deny)
    val calls = ChatCalls()                     // (its tool calls, as their cards have them)
    val showAgent = mutableStateOf<String?>(null) // (a call whose subagent's page is asked for: View)
    val fetched = HashSet<String>()           // (asks its host listed that weren't here: fetched again, once)
    val senders = mutableStateMapOf<String, Msg.StoredSender>() // (a message's uuid: who it's from, if not you, as its
    // host's sender store has it: wire's Senders)
    var sendersRev = 0L                       // (the store's revision fetched: what its host lists is checked against)
    val holding = mutableStateListOf<String>() // (held messages being sent or dropped: not shown meanwhile)
    var fetchingSenders = false
    val artifacts = mutableStateListOf<Artifact>() // (what it published, newest first: the Artifacts page)
    val agents = mutableStateListOf<Subagent>()    // (the subagents it started, newest first: the Subagents page)
    internal var agentMetas = AgentMetas()         // (what its host's said of those they started)
    val btw = mutableStateListOf<SideQuestion>()   // (its side questions, newest first, while it's open)
    val siteTitles = HashMap<String, String>()     // (the ChatGPT Sites it made: each one's slug, its title)
    val uses = HashMap<String, JSONObject>()       // (an Artifact or Agent call's id: the call, till its result's read)
    var rotated: Double? = null              // (when its Bot last rotated, as listed as it was first read: one since, and
    var rotatedKnown = false                 // it's read anew, whether the phone was connected then or not)
    var offset = -1L
    var told: Line? = null                   // (a subagent's prompt as it's drawn: agentLines)
    var start = -1L                          // (where what's read of its transcript starts: what's before is read as
    val earlier = mutableStateOf(false)      // it's scrolled up to, readEarlier; earlier: there's some)
    var readingEarlier by mutableStateOf(false) // (asked for, or asked again soon: the spinner's up meanwhile)
    val rewound = HashSet<String>()          // (records a rewind went back to, before what's read: cut there once read)
    val orphans = ArrayList<Line>()          // (results whose calls are before what's read: given them once read)
    var prepended: ((Int, Boolean) -> Unit)? = null // (items drawn before the first, and whether earlier was: its list kept where it was)
    var reading by mutableStateOf(false)
    var came = false // (the last that was asked of its transcript was read: not refused, nor its link gone)
    var restoring = false // (what LinkCache kept being read in, off the main thread: read from its host once it's in)
    var era = 0 // (read again from nothing this many times (Mesh.restart): what was asked before it, let go of)
    val loaded = mutableStateOf(false) // (its transcript read to its end once: where it was left can be found)
    var again = false
    /** A message's files still on their way to its host, before it: what's written meanwhile goes after it. */
    val filing get() = sent.any { !it.accepted && it.files.any { f -> f.big != null && f.big.there?.first != "$hostId/$sid" } }
    val sent = mutableStateListOf<Outgoing>()     // (what you sent that its transcript doesn't show yet: drawn as sent)
    val queued = mutableStateListOf<Queued>() // (written while a turn ran: sent when it ends)
    var queueUpto: Queued? = null             // (↑ on a queued message: the queue is sent up to it at the turn's end)
    var queueRev = -1L                        // (its host's queue: the last revision it's said, Mesh.queueIn)
    var stopAsked = false                     // (the turn was stopped: its queue stays)
    val dropping = HashSet<String>()          // (queued messages dropped here, till its host's answered: what it said
                                              // of its queue before that still has them, Mesh.queueIn)
    val edit = mutableStateOf<String?>(null)  // (a queued message's revert: text for the box, before what's written)
    val box = mutableStateOf("")              // (what's in its box: the chat's, whatever page shows it, one made anew too)
    var typed by box
    var keepPlace: (() -> Unit)? = null       // (a page showing it: where it's scrolled to kept now, as another's made)
    val boxText = mutableStateOf<String?>(null) // (text for the box in place of what's there: its host's draft)
    val sync = HostDraft("session") { this.sid } // (its box's draft, as its host keeps it: every box's rules, Mesh.bindDraft)
    val head get() = sync.head
    var draftOpen by sync::open
    var draftRev by sync::rev
    var draftText by sync::text
    var draftFlight by sync::flight
    var draftTyping by sync::typing
    var draftHeld by sync::held
    var draftDirty by sync::dirty
    var draftFailed by sync::failed
    var draftTries by sync::tries
    var draftRestoring = false // (what was kept here going back in the box: not written now)
    var putText by sync::putText
    var draftEpoch by sync::epoch
    var draftBase by sync::base
    var draftTypedIn by sync::typedIn
    var draftSent by sync::sent
    var sender: ((String, List<Picked>) -> Unit)? = null // (one that's sent its own way: Meta's)
    val chrome = Chrome() // (what its status bar, banner and stop button keep)

    init {
        Mesh.bindDraft(this)
    }

    /** (closed) What was read of it let go of (not what you wrote): Compose may hold its page, and so it, till something's
     * next laid out. */
    fun empty() {
        era++ // (what's before it, being read: let go of)
        lines.clear()
        for (call in calls.byId.values) call.empty() // (its page's cards hold them)
        calls.byId.clear()
        ends.clear()
        uses.clear()
        orphans.clear()
        rewound.clear()
        stream.clear()
        turnEnds.clear()
        stopped = false
        agents.clear()
        agentMetas = AgentMetas()
        artifacts.clear()
        siteTitles.clear()
        senders.clear()
    }

    fun heardAgent(m: JSONObject) {
        val type = m.optString("type")
        if (type == "control_response") chrome.modePick?.let { pick ->
            m.optJSONObject("response")?.let { pick.answer(chrome, it, Mesh.session(hostId, sid))?.let { line -> said.value = line } }
        }
        if (type in setOf("stream_event", "assistant", "user") ||
            type == "system" && m.optString("subtype").startsWith("task_"))
            activityAt = android.os.SystemClock.elapsedRealtime()
        if (type in setOf("stream_event", "assistant", "result") && m.isNull("parent_tool_use_id")) unacked.clear()
    }

    fun send(text: String, files: List<Picked>, uuid: String? = null, taken: (() -> Unit)? = null) =
        sender?.invoke(text, files) ?: Mesh.send(this, text, files, uuid = uuid, taken = taken)
}

/** The mesh as this app has it: your hosts, a connection to each, their Bots, the chat open, notifications as a Bot
 * says something. One for the app (the activity and the browser's service share it); its state's Compose's, changed on the main
 * thread. */
object Mesh {
    lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())
    val hosts = mutableStateListOf<Host>()
    val states = mutableStateMapOf<String, Connection>() // (host id: its connection, whose state is read)
    val tick = mutableStateOf(0) // (a connection's state changed: what reads it drawn again)
    val sessions = mutableStateMapOf<String, List<Msg.Session>>() // (a connection's id: its host's sessions, drafts
    // and archived ones too, which the home screen leaves out or folds)
    val listeners = ArrayList<(String, JSONObject) -> Unit>() // (what a host says, as it's heard, on the main thread:
    // the pages' own, by the connection's id)
    val pictures = mutableStateMapOf<String, ImageBitmap?>()
    val key = mutableStateOf<Key?>(null)
    val keyError = mutableStateOf<String?>(null) // (why the Keystore's key couldn't be read, or made: none made then)
    val making = mutableStateOf(false) // (a key being made, off the main thread)
    val deactivated = mutableStateListOf<String>() // (connection ids switched off: a host's id, or "mesh:<id>")
    val infos = mutableStateMapOf<String, Msg.Info>() // (a host of yours: what its host process last said it is,
    // its mesh too: Mesh Versions)
    val members = mutableStateMapOf<String, Pair<Msg.Member, String?>>() // (a member of a host's mesh, by its id: its
    // record, as the host it's reached through lists it (id, name, host, hops, through), and that host's label)
    @Volatile private var routes = emptyMap<String, Connection>() // (a member: the host that's up and reaches it in
    // fewest hops)
    private val listedBy = HashMap<String, MutableSet<String>>() // (a host of yours: the members it's listed)
    private val moved = HashMap<String, String>() // (a member's connection id: the host of yours its machine is now)
    private val askNotes = HashMap<String, MutableSet<String>>() // (a chat, "connection/session": the asks notified)
    private val toldSeen = HashMap<String, String>() // (a chat, "connection/session": the turn's end its host was told
    // was seen here, by its uuid)
    private val listedAt = HashMap<String, Long>() // (a connection: when it last listed its sessions, elapsedRealtime)
    /** The chats open: each one any pane shows (a chat, its pages, a screen over it), held by each that does, every
     * one of them attached, read, answering, as the others are (Mesh.hold, release). */
    val opened = mutableStateListOf<Chat>()
    /** The chat of the pane touched last (Panes.active), else the one opened last: what's "the chat open" to the app's
     * hooks (sharing into it, Meta's index, notifications' "in front" is any of opened). */
    var front by mutableStateOf<Chat?>(null)
    val open: Chat? get() = front?.takeIf { it in opened } ?: opened.lastOrNull()
    private fun opened(hostId: String) = opened.filter { it.hostId == hostId }
    fun isOpen(chat: Chat) = opened.any { it === chat } || agentPages.any { it === chat }

    private val agentPages = ArrayList<Chat>() // (the subagents' transcripts shown)

    /** The transcript of one of chat's subagents, to be shown: read as a chat's is (read, readEarlier), till it's left. */
    fun agentPage(chat: Chat, agent: Subagent) = Chat(chat.hostId, chat.sid, agent).also { agentPages.add(it) }

    fun leaveAgentPage(page: Chat) {
        agentPages.removeAll { it === page }
        page.empty()
    }

    /** How the chat stands, for its calls that go on (settle): a subagent over is as a chat between turns. */
    private fun standing(chat: Chat) = if (chat.agent == null) session(chat.hostId, chat.sid)?.state
        else if (agentStatus(opened.firstOrNull { it.hostId == chat.hostId && it.sid == chat.sid } ?: chat, chat.agent) == "running") null
        else "idle"

    /** What goes on of what's read of a chat (or a subagent: calls, lines), as its host lists it now. */
    private fun asListed(chat: Chat, calls: ChatCalls = chat.calls, lines: List<Line> = chat.lines) {
        settle(calls, standing(chat))
        settleTasks(calls, if (isWorking(chat)) lines else emptyList(), session(chat.hostId, chat.sid))
    }

    var lastOpen by mutableStateOf<Pair<String, String>?>(null) // (host, session: the chat last opened, kept as it's
    // closed: the chat list keeps it, archived, where it was, greyed, BaudeInternal#406)
    var shown = false // (the app in front: no notification for the chat open)
    private var visible = false // (the app on screen: the chat open answers what it asks)
    private val conns = HashMap<String, Connection>()
    private val live = HashSet<String>() // (hosts whose sessions are as they listed them on this link, not kept from before)
    private val heardHere = HashSet<String>() // (hosts that have listed their sessions since the app started)
    private val keptStates = HashMap<String, List<Msg.Session>>() // (a host's sessions as LinkCache kept them, turns and
    // all, till it lists them: what a queue left at a turn is sent by, Queue.sendLeft)
    private val listingFrom = HashMap<String, List<Msg.Session>?>() // (hosts whose listing's coming in parts: what they
    // listed before it, what the whole of it is measured against)
    private val endedEarly = HashMap<String, ArrayList<JSONObject>>() // (a host whose listing's coming: turns that ended in
    // chats it hasn't come to yet, said once it has)
    private val catchUp = HashSet<String>() // (hosts back after a drop: Bots' turns that ended meanwhile, notified)
    private var started = false

    fun start(ctx: Context) {
        if (started) return
        started = true
        app = ctx.applicationContext
        WireStrict.look(app)
        readKey()
        hosts.addAll(HostStore.load(app))
        deactivated.addAll(HostStore.deactivated(app))
        Queue.loadDrafts(app.filesDir)
        Replies.start(app.filesDir)
        LinkCache.start(app.filesDir)
        HeldPicture.start(java.io.File(app.noBackupFilesDir, "pictures"))
        loadCache()
        Queue.migrateUnsent(app.filesDir) { machine, host -> // (its chat's host: the one of yours that's its machine, or the machine as a member)
            hosts.firstOrNull { machine != null && HostStore.machine(app, it) == machine }?.id
                ?: machine?.let { "mesh:$it" } ?: moved[host] ?: host
        }
        BigFiles.start(app.filesDir, drafts.values.flatMap { d -> d.files + d.queue.flatMap { it.files } } + Replies.files())
        channel()
        hosts.forEach { connect(it) }
        start(PhoneHost.connection(app, ::heard) { conn -> main.post { changed(conn) } }) // (this phone's own agents)
        try { // (the network back: each host that's down tried again at once, and each that's up asked if it's there)
            app.getSystemService(android.net.ConnectivityManager::class.java).registerDefaultNetworkCallback(
                object : android.net.ConnectivityManager.NetworkCallback() {
                    private var validated: android.net.Network? = null
                    override fun onAvailable(network: android.net.Network) {
                        main.post { conns.values.forEach { it.resume(fresh = false) } }
                    }
                    override fun onCapabilitiesChanged(network: android.net.Network, caps: android.net.NetworkCapabilities) {
                        if (!caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_VALIDATED) || network == validated) return
                        validated = network // (it reaches the internet now: a try begun as it came, before it could, made
                        main.post { conns.values.forEach { it.kick() }; PhoneLink.resume() } // again; once each network)
                    }
                    override fun onLost(network: android.net.Network) {
                        if (network == validated) validated = null
                    }
                    override fun onBlockedStatusChanged(network: android.net.Network, blocked: Boolean) { // (Doze over,
                        if (!blocked) main.post { conns.values.forEach { it.resume(fresh = false) }; PhoneLink.resume() } // or Data Saver)
                    }
                })
        } catch (_: Exception) {
        }
    }

    /** (the app started) The sessions your hosts last listed, as LinkCache kept them: listed at once, as they were
     * last seen, till each host's reached; between turns, since what was at a turn then may not be now. */
    private fun loadCache() {
        for ((h, l) in LinkCache.sessions(hosts.map { it.id })) if (sessions[h] == null) {
            keptStates[h] = l
            sessions[h] = l.map { s ->
                if (s.state != "working" && s.state != "waiting" && s.asks.isNullOrEmpty()) s
                else Msg.Session.from(s.json().put("state", "idle").put("asks", JSONArray()))
            }
        }
    }

    /** Whether a host's reached: "up"; "away" while it's been gone less than LEEWAY_MS (since it first went, or since
     * the app was brought back), or is being reached again, a link Android closed (Doze, a network change, the app put away)
     * being made again; "gone" past that, or for a reason a retry won't fix (its key, its sign-in, no Baude there).
     * Only gone is said plainly. */
    fun reach(id: String): String {
        val c = conns[id] ?: return "gone"
        if (c.state == "up") return "up"
        if (c.state == "key" || !passing(c.why)) return "gone"
        val since = c.awaySince.takeIf { it > 0 } ?: return "away"
        return if (android.os.SystemClock.elapsedRealtime() - since < LEEWAY_MS) "away" else "gone"
    }

    /** Is why a reason a link goes and comes back (the network, the host's machine asleep or restarting), not one that
     * needs you (null: none said yet)? */
    private fun passing(why: String?): Boolean = why == null || listOf(Wording.Link.keyNotListed, Wording.Link.keyNotSigned(why = ""), "authorized_keys", "Baude commands",
        "key").none { why.contains(it) }

    // ---- hosts

    /** The Keystore's key read (again): none, or why it couldn't be read, which isn't the same (it's never made anew
     * for that). */
    fun readKey() {
        try {
            key.value = Keys.load()
            keyError.value = null
        } catch (e: Exception) {
            keyError.value = Wording.PhoneKeys.unreadable(why = e.message ?: e.javaClass.simpleName)
        }
    }

    /** A new key made, off the main thread, and each host tried again with it. */
    fun makeKey() {
        if (making.value) return
        making.value = true
        kotlin.concurrent.thread(name = "make-key", isDaemon = true) {
            val made = runCatching { Keys.make() }
            main.post {
                making.value = false
                made.onSuccess {
                    key.value = it
                    keyError.value = null
                    hosts.forEach { h -> connect(h) }
                }.onFailure { keyError.value = Wording.PhoneKeys.notMade(why = it.message ?: it.javaClass.simpleName) }
            }
        }
    }

    /** What this phone signs in with: its Keystore key. */
    private fun identify(jsch: JSch, failed: (String) -> Unit) {
        key.value?.let { jsch.addIdentity(it.identity(failed), null) }
    }

    fun addHost(host: Host) {
        hosts.add(host)
        HostStore.save(app, hosts)
        connect(host)
    }

    fun removeHost(host: Host) {
        val machine = conns[host.id]?.info?.id?.takeIf(::isId) ?: HostStore.machine(app, host)
        if (machine != null) HostStore.setRemoved(app, machine, true) // (nor reached again as a member another host lists)
        if (machine != null) PhoneLink.forget(machine)
        hosts.removeAll { it.id == host.id }
        HostStore.save(app, hosts)
        if (hosts.none { it.address == host.address && it.port == host.port }) HostStore.forget(app, host)
        conns.remove(host.id)?.stop()
        states.remove(host.id)
        sessions.remove(host.id)
        keptStates.remove(host.id)
        listingFrom.remove(host.id)
        endedEarly.remove(host.id)
        LinkCache.forget(host.id)
        Replies.forget(host.id)
        listedBy.remove(host.id)
        moved.values.removeAll { it == host.id }
        meshed()
        Shares.look()
    }

    /** A host (or a member, "mesh:<id>") switched off, or on again: not reached while off, its chats listed as last seen
     * (Baude's Network.deactivate). */
    fun deactivate(id: String, off: Boolean) {
        if (off) { if (id !in deactivated) deactivated.add(id) } else deactivated.remove(id)
        HostStore.setDeactivated(app, deactivated)
        if (off) {
            conns.remove(id)?.stop()
            states.remove(id)
        } else if (id.startsWith("mesh:")) meshed()
        else hosts.firstOrNull { it.id == id }?.let { declined.removeAll { d -> d.startsWith("${it.id} ") }; connect(it) }
        tick.value++
    }

    /** A host's or a member's name here (Mesh's Rename): a host's, as it was added; a member's, kept by its id. Empty:
     * its own again. */
    fun rename(id: String, name: String) {
        val i = hosts.indexOfFirst { it.id == id }
        if (i >= 0) {
            hosts[i] = hosts[i].copy(name = name.trim())
            HostStore.save(app, hosts)
        } else HostStore.setAlias(app, id.removePrefix("mesh:"), name)
        tick.value++
    }

    /** A host or a member removed here (Mesh's Remove): a host of yours, as Hosts' Remove does; a member, not reached
     * or listed here from now on, even while a host of yours lists it, till its machine's added as a host. Nothing on
     * it changes. */
    fun remove(id: String) {
        val h = hosts.firstOrNull { it.id == id }
        if (h != null) return removeHost(h)
        val member = id.removePrefix("mesh:")
        HostStore.setRemoved(app, member, true)
        PhoneLink.forget(member)
        conns["mesh:$member"]?.let { drop(it) }
        members.remove(member)
        tick.value++
    }

    fun connect(host: Host) {
        conns.remove(host.id)?.stop()
        if (key.value == null || host.id in deactivated) return
        start(Connection(app, Place.Direct(host), ::identify, { routes[it] }, ::heard) { conn -> main.post { changed(conn) } })
    }

    private fun start(c: Connection) {
        conns[c.id] = c
        states[c.id] = c
        c.start()
    }

    /** Where a connection's id is, as you'd say it: this phone's own host, local (as Baude names its own machine's); a
     * host's name, or a member's (the one it's given here, if it's been renamed). */
    fun label(id: String): String = labelled(id) ?: "a host"

    /** What label says, or null for one it knows nothing of. */
    fun labelled(id: String): String? {
        if (id == "phone") return Wording.Senders.local
        (hosts.firstOrNull { it.id == id } ?: conns[id]?.host)?.let { h ->
            return h.name.ifBlank { null } ?: infos[id]?.name?.ifBlank { null }
                ?: conns[id]?.info?.name?.ifBlank { null } ?: h.address
        }
        HostStore.alias(app, id.removePrefix("mesh:"))?.let { return it }
        val m = members[id.removePrefix("mesh:")]?.first
        return m?.name?.ifBlank { null } ?: conns[id]?.info?.name?.ifBlank { null }
    }

    /** (a host's info changed, or whether it's up) Each member of its mesh reached through it, as Baude reaches each
     * member through its own machine's host process: one that's a host of yours already
     * reached so, not through another; each through the host that's up and lists it in fewest hops; one that's no
     * longer listed by any kept, as it was last seen, till one lists it again, and let go of once no host of yours
     * has listed it. A machine whose key is waiting on you (not trusted yet, or changed) isn't reached through
     * another either, till you've said. */
    private fun meshed() {
        val known = HashMap<String, Host>() // (machines that are hosts of yours: reached so)
        val held = ArrayList<Host>()        // (hosts whose key is waiting on you)
        for (h in hosts) {
            val c = conns[h.id]
            (c?.info?.id?.takeIf(::isId) ?: HostStore.machine(app, h))?.let { known.putIfAbsent(it, h) }
            if (c?.state == "key") held.add(h)
        }
        fun heldBy(m: Msg.Member?): Host? = if (m == null) null else held.firstOrNull { h -> // (its machine, by its id
            HostStore.machine(app, h) == m.id.orEmpty() || h.address.lowercase() in listOf(m.host, m.bonjour, m.name)
                .mapNotNull { it.orEmpty().lowercase().ifBlank { null } }.flatMap { listOf(it, "$it.local") }
        }                                                                    // or the names its record gives it)
        val removed = HostStore.removed(app)
        val best = HashMap<String, Pair<Msg.Member, Connection>>()
        for (h in hosts) {
            val c = conns[h.id]?.takeIf { it.state == "up" } ?: continue
            val seen = listedBy.getOrPut(h.id) { HashSet() }
            for (m in c.info?.mesh?.members.orEmpty()) {
                val id = m.id?.takeIf(::isId) ?: continue
                seen.add(id)
                if (id in known || heldBy(m) != null || id == PhoneHost.id || id in removed) continue // (this phone, as
                // the mesh has it; one removed here)
                val now = best[id]
                if (now == null || (m.hops?.toInt() ?: 99) < (now.first.hops?.toInt() ?: 99)) best[id] = m to c
            }
        }
        routes = best.mapValues { it.value.second }
        for ((id, pair) in best) {
            members[id] = pair.first to pair.second.host?.label
            if ("mesh:$id" in deactivated) continue
            val c = conns["mesh:$id"]
            if (c == null) {
                moved.remove("mesh:$id") // (reached through the mesh again: its chats here, not a host's)
                start(Connection(app, Place.Member(id), ::identify, { routes[it] }, ::heard) { conn ->
                    main.post { changed(conn) }
                })
                continue
            }
            val back = !c.listed
            c.listed = true
            if (back) c.kick()
        }
        val kept = hosts.flatMap { listedBy[it.id].orEmpty() }.toSet()
        for (c in conns.values.filter { it.place is Place.Member }.toList()) {
            val id = (c.place as Place.Member).member
            val mine = known[id] ?: heldBy(members[id]?.first) // (a host of yours: reached so, or not till you've said of its
            when {                                     // key; the chat open on it moved there)
                mine != null -> {
                    moved[c.id] = mine.id
                    for (chat in opened(c.id)) {
                        chat.hostId = mine.id
                        attach(chat)
                        read(chat)
                    }
                    drop(c)
                }
                id !in kept -> drop(c) // (no host of yours lists it any more)
                id !in best -> c.listed = false
            }
        }
    }

    /** A member's connection let go of, and its Bots with it. */
    private fun drop(c: Connection) {
        c.stop()
        conns.remove(c.id)
        states.remove(c.id)
        sessions.remove(c.id)
        listingFrom.remove(c.id)
        endedEarly.remove(c.id)
        members.remove(c.id.removePrefix("mesh:"))
        tick.value++
        Shares.look()
    }

    /** Hosts whose key you've said not to trust ("host id fingerprint"), this run: not asked again till the app starts again. */
    val declined = mutableStateListOf<String>()

    /** The key a host showed trusted (you've compared its fingerprint), and the host tried again. */
    fun trust(host: Host, shown: ShownKey) {
        HostStore.trust(app, host, shown.type, shown.blob)
        hosts.filter { it.address == host.address && it.port == host.port }.forEach { connect(it) } // (each that's
    }                                                                                              // there: its key)

    private fun changed(c: Connection) {
        if (conns[c.id] !== c) return
        tick.value++
        if (c.state != "up") live.remove(c.id)
        if (c.state == "down") Inbox.down(c)
        if (c.state != "up") main.postDelayed({ tick.value++ }, LEEWAY_MS + 100) // (said plainly once it's been gone
                                                                                 // that long)
        PhoneBrowser.changed(c)
        Presences.changed(c)
        Levels.changed(c)
        if (c.state == "up") {
            c.host?.let { h ->
                c.info?.id?.takeIf(::isId)?.let {
                    HostStore.setMachine(app, h, it)
                    if (it in HostStore.removed(app)) HostStore.setRemoved(app, it, false) // (added as a host again)
                }
            }
            if (c.id in heardHere) catchUp.add(c.id) // (not on a cold start: what grew before it isn't news)
            opened(c.id).forEach { attach(it) } // (read once its sessions are listed: their sizes)
        }
        if (c.place is Place.Direct) {
            meshed()
            if (c.state == "up") conns.values.forEach { // (members waiting on a host to be reached through: tried
                if (it.place is Place.Member && (it.state == "down" || it.via?.state != "up")) it.kick() // now it's
            }                                                                    // routed, not RELAY_RETRY_MS on)
            PhoneLink.look()
        }
        if (c.place !is Place.Phone) PhoneHost.changed() // (the models the mesh serves the phone's agents: heads told)
        if (c.state == "up") DocsState.connected(c.id)
        if (c.state == "up") for (l in listeners.toList()) l(c.id, JSONObject().put("op", "connected")) // (its pages:
    }                                                                                                    // attached again)

    fun conn(hostId: String): Connection? = conns[hostId]

    /** The mesh as one of your hosts that's up says it is (the first in your list), for Mesh Versions: what its host
     * process is, and its mesh's members, each with the apps connected to it; null with none up. */
    fun versions(): Msg.Info? = versionsHost()?.let { infos[it] }

    /** The host versions() is from: your first that's up and has said its mesh. */
    fun versionsHost(): String? = hosts.firstOrNull { h ->
        infos[h.id]?.mesh != null && states[h.id]?.state == "up"
    }?.id

    /** A request to a host, its reply on the main thread (an error one if it isn't connected; one whose error is the
     * user's noted, by Connection.request, with where it was made). */
    fun ask(hostId: String, msg: JSONObject, answered: (JSONObject) -> Unit) {
        val c = conns[hostId]
        if (c == null) {
            PhoneErrors.watching(msg, answered)(Msg.Error(error = Wording.Hosts.notThere).json())
            return
        }
        c.request(msg) { r -> main.post { answered(r) } }
    }

    fun post(block: () -> Unit) {
        main.post(block)
    }

    fun later(ms: Long, block: () -> Unit) {
        main.postDelayed(block, ms)
    }

    /** The hosts whose sessions are all known: as they list them now, or listed them before. (Not one whose first
     * listing is still coming in parts.) */
    val listed: Set<String> get() = sessions.keys.filterTo(HashSet()) { it !in listingFrom || listingFrom[it] != null }

    /** A session as its host lists it, or null. */
    fun session(hostId: String, sid: String): Msg.Session? = sessions[hostId]?.firstOrNull { it.id == sid }

    /** A session wherever it's listed, as (its connection, it): one on host at, if it's on several. */
    fun listed(sid: String, at: String? = null): Pair<String, Msg.Session>? =
        at?.let { h -> session(h, sid)?.let { h to it } } ?: sessions.firstNotNullOfOrNull { (h, l) -> l.firstOrNull { it.id == sid }?.let { h to it } }

    /** Every host and member of the mesh known here, up or not (as Baude's New session dropdown lists them), that takes
     * op if it's given and it's up (takes): (id, label, whether it's up), your hosts first. */
    fun known(op: String? = null): List<Triple<String, String, Boolean>> = (hosts.map { it.id } + conns.keys).distinct()
        .map { it to (conns[it]?.state == "up") }
        .filter { (id, up) -> !up || op == null || takes(id, op) }
        .sortedWith(compareBy({ conns[it.first]?.place is Place.Member }, { label(it.first).lowercase() }))
        .map { (id, up) -> Triple(id, label(id), up) }

    /** Every connection that's up, as a host or a member of the mesh, that takes op if it's given (takes): (id,
     * label), your hosts first. */
    fun reached(op: String? = null): List<Pair<String, String>> = conns.values
        .filter { it.state == "up" && (op == null || takes(it.id, op)) }
        .sortedWith(compareBy({ it.place is Place.Member }, { label(it.id).lowercase() })).map { it.id to label(it.id) }

    /** Another connection to where hostId is, for a watch of its own (it doesn't subscribe): started; stop it when
     * it's done with. */
    fun watch(hostId: String, heard: (Connection, JSONObject) -> Unit, changed: (Connection) -> Unit): Connection? {
        // (this phone's own host is in the app: no watch of its own)
        val c = conns[hostId]?.takeIf { it.place !is Place.Phone } ?: return null
        return Connection(app, c.place, ::identify, { routes[it] }, heard, subscribes = false) { w ->
            main.post { changed(w) }
        }.also { it.start() }
    }

    // ---- what the hosts say

    private fun heard(c: Connection, msg: JSONObject) {
        main.post {
            if (conns[c.id] !== c) return@post
            if (!started) { // (a link SeenJob made, the app not started: only what's been seen heard)
                if (msg.optString("op") == Op.SESSIONS && (msg as? Listed)?.coming == null) Listed.of(msg).sessions?.let { now -> // (none: its info alone)
                    sessions[c.id] = now
                    withdrawSeen(c.id, now)
                    listedAt[c.id] = android.os.SystemClock.elapsedRealtime()
                }
                return@post
            }
            for (l in listeners.toList()) l(c.id, msg)
            when (msg.optString("op")) {
                Op.SESSIONS -> {
                    val listing = Listed.of(msg)
                    val coming = (msg as? Listed)?.coming // (more of it to come: what needs it all waits for its last part)
                    val had = sessions[c.id]
                    if (coming != null && c.id !in listingFrom) listingFrom[c.id] = had
                    val before = if (coming == null && c.id in listingFrom) listingFrom.remove(c.id) else had
                    // (none: its info alone, its sessions as they were)
                    val now = listing.sessions?.let { coming?.with(it, had.orEmpty()) ?: it } ?: had.orEmpty()
                    val was = opened(c.id).filter { isWorking(it) }
                    if (listing.sessions != null || had != null || coming == null) sessions[c.id] = now
                    was.filter { !isWorking(it) }.forEach { Queue.flush(it) } // (a turn ended: what's queued sent)
                    if (coming == null) {
                        val left = keptStates.remove(c.id) ?: before
                        live.add(c.id)
                        heardHere.add(c.id)
                        if (c.place is Place.Direct) LinkCache.keepSessions(hosts.mapNotNull { h -> // (one half listed: as it was)
                            (if (h.id in listingFrom) listingFrom[h.id] else sessions[h.id])?.let { h.id to it }
                        }.toMap())
                        Queue.sendLeft(c.id, left, now) // (and the queues of chats left at a turn that's ended)
                        resend(c, now) // (permission answers whose connection went: sent again, if still asked)
                        Shares.look() // (its Bots, in the share sheet)
                    }
                    listing.server?.let { // (its mesh as it is now)
                        val was = c.info
                        c.info = it
                        UsageAlerts.listed(c.id, it) // (a subscription near a limit: said once, BaudeInternal#543)
                        if (it !== was && (it.restart?.json()?.toString() != was?.restart?.json()?.toString() ||
                                it.health?.json()?.toString() != was?.health?.json()?.toString())) tick.value++ // (a pending restart's waits or host health, drawn as they are now)
                        if (c.place is Place.Direct) {
                            infos[c.id] = it
                            meshed()
                        }
                    }
                    val said = { sid: String -> coming?.says(sid) != false } // (a part: its chats alone)
                    if (coming == null) {
                        if (catchUp.remove(c.id) && before != null) missed(c, before, now)
                        endedEarly.remove(c.id)?.forEach { ended(c, it) }
                        asked(c, before, now)
                        Inbox.listed(c) // (its asks of a person, once each link: then kept as inbox_changed says)
                        withdrawSeen(c.id, now)
                        listedAt[c.id] = android.os.SystemClock.elapsedRealtime()
                    }
                    for (page in agentPages) if (page.hostId == c.id && said(page.sid)) asListed(page)
                    for (it in opened(c.id).filter { said(it.sid) }) {
                        val listed = now.firstOrNull { s -> s.id == it.sid }
                        if (listed != null) listed(it.calls, it.lines, working = isWorking(it))
                        asListed(it)
                        if (it.loaded.value) runningListed(it, listed)
                        if (listed != null) rotated(it, listed) // (not listed now: nothing to go by)
                        Logins.follow(it)
                        senders(it) // (who its messages from others are from, if its host's store is newer)
                        read(it) // (its first read, or what it missed)
                        tellSeen(it)
                    }
                }
                Op.TURN_ENDED -> ended(c, msg)
                Op.PRESENCE -> Presences.heard(c.id, Msg.PresenceNow.from(msg))
                Op.INBOX_CHANGED -> Inbox.changed(c.id, Msg.InboxChanged.from(msg), msg)
                Op.LOGIN_STATE -> { // (an open chat's sign-in, as its host has it: its card, as on every head)
                    val said = Msg.LoginState.from(msg)
                    main.post { opened(c.id).filter { it.sid == said.session.orEmpty() }.forEach { Logins.hostSaid(it, said.login) } }
                }
                Op.DRAFT_CHANGED -> Msg.DraftChanged.from(msg).let { said -> // (a box's draft, another head's write: the
                    if (said.ask != null) main.post { Inbox.draftChanged(c.id, said.ask, said.draft) } // open chat's, an ask's)
                    else main.post { opened(c.id).filter { it.sid == said.session.orEmpty() }.forEach { draftIn(it, said.draft) } }
                }
                Op.QUEUE_CHANGED -> main.post { // (an open chat's queue, another head's change or its host sending it)
                    opened(c.id).filter { it.sid == msg.optString("session") }.forEach { queueIn(it, msg.optJSONObject("queue")) }
                }
                Op.EMISSION_CALL -> PhoneBrowser.called(c, msg) // (a Bot's browser tools, for its browser here)
                Op.EMISSION_UNSERVED -> PhoneBrowser.unserved(c, msg)
                Op.CLAUDE -> {
                    val said = Msg.Claude.from(msg)
                    for (it in opened.toList().filter { it.hostId == c.id && it.sid == said.session.orEmpty() }) {
                        said.msg?.let(it::heardAgent)
                        said.msg?.let { m -> if (m.optString("type") == "system") task(it, m) }
                        streamed(it, said.msg)
                        if (said.msg?.optString("type") == "stream_event") continue // (its text: no read)
                        val ask = said.msg?.let(Ask::of)
                        if (ask != null && it.asks.none { a -> a.rid == ask.rid }) it.asks.add(ask)
                        read(it)
                    }
                }
            }
        }
    }

    /** What an agent's writing, shown as it comes (claude's stream_event: its text's deltas), and gone once its
     * lines are read from its transcript (Streamed). The turn over, what's still waiting for its lines let go of a
     * little later (a read that failed: not left on screen for good). */
    private fun streamed(chat: Chat, m: JSONObject?) {
        m ?: return
        main.post {
            chat.stream.heard(m)
            if (m.optString("type") == "result") {
                val left = chat.stream.parts.toList()
                if (left.isNotEmpty()) main.postDelayed({ chat.stream.parts.removeAll(left) }, 10_000)
            }
        }
    }

    /** (a host listed its sessions) The open chat's asks kept as its host has them: gone at once once answered
     * (here, in Baude, or its claude's gone), and fetched again (attach) if it lists one that isn't here. A Bot that's
     * started asking, out of sight, notified once for each ask, and the notification taken back once it's answered,
     * wherever. */
    private fun asked(c: Connection, before: List<Msg.Session>?, now: List<Msg.Session>) {
        fun rids(s: Msg.Session?) = s?.asks.orEmpty().map { it.requestId.orEmpty() }.toSet()
        for (chat in opened(c.id)) {
            val listed = rids(now.firstOrNull { it.id == chat.sid })
            chat.asks.removeAll { it.rid !in listed }
            val missing = listed - chat.asks.map { it.rid }.toSet() - chat.fetched
            if (missing.isNotEmpty()) {
                chat.fetched.addAll(missing)
                attach(chat)
            }
        }
        val nm = NotificationManagerCompat.from(app)
        for (s in now) {
            val sid = s.id.orEmpty()
            val key = "${c.id}/$sid"
            val listed = rids(s)
            val notified = askNotes.getOrPut(key) { HashSet() }
            for (rid in notified.filter { it !in listed }) { // (answered: its notification taken back)
                nm.cancel("ask:$key/$rid", ASK_NOTE)
                notified.remove(rid)
            }
            if (s.bot == null) continue
            val inFront = shown && opened.any { it.hostId == c.id && it.sid == sid } // (on screen in a pane)
            for (ask in s.asks.orEmpty()) {
                val rid = ask.requestId.orEmpty()
                if (rid in notified) continue
                notified.add(rid)
                if (inFront || (before == null && shown)) continue // (in front, or there as the app opened: seen)
                val contact = contact(c.id, sid) ?: continue
                post(contact, if (ask.tool == "AskUserQuestion") Wording.Asks.hasQuestionForYou(name = contact.name)
                    else Wording.Asks.allowTool(tool = McpNames.permissionTitle(ask.tool.orEmpty(), ask.input)
                        .ifBlank { Wording.Asks.aTool }), "ask:$key/$rid")
            }
        }
    }

    /** An ask answered, as Baude answers it: claude's control_response for it, sent as the chat's input. allow: Allow
     * (always: and allowed whenever it asks for that tool, its host told so too: always_allow); answers: claude's
     * questions answered (AskUserQuestion's). */
    fun answer(chat: Chat, ask: Ask, allow: Boolean, always: Boolean = false, answers: JSONObject? = null) {
        val c = conns[chat.hostId] ?: return
        chat.asks.remove(ask)
        if (!allow && answers == null) {
            val call = ask.toolUseId?.let { chat.calls.byId[it] }
            val questions = ask.tool == "AskUserQuestion" && ask.input.optJSONArray("questions") != null
            if (call != null) {
                if (!questions) call.decision = "denied"
            } else chat.lines.add(Line("note", if (questions) Wording.ToolCalls.notAnsweredTool(tool = toolTitle(ask.tool))
                else Wording.ToolCalls.deniedTool(tool = toolTitle(ask.tool))))
        }
        if (answers != null) ask.toolUseId?.let { chat.calls.byId[it] }?.input = JSONObject(ask.input.toString()).put("answers", answers)
        val response = when {
            answers != null -> JSONObject().put("behavior", "allow")
                .put("updatedInput", JSONObject(ask.input.toString()).put("answers", answers))
            allow -> JSONObject().put("behavior", "allow").put("updatedInput", ask.input)
            ask.tool == "AskUserQuestion" -> JSONObject().put("behavior", "deny").put("message",
                "The user chose not to answer. Carry on without their answers, or ask in your reply.")
            else -> JSONObject().put("behavior", "deny").put("message", "The user denied this tool use.")
        }
        if (always) {
            c.request(Msg.AlwaysAllow(session = chat.sid, add = listOf(ask.tool)).json()) { r -> // (refused: not here either)
                if (r.optString("op") == Op.ERROR) main.post {
                    chat.said.value = Wording.Asks.notAlwaysAllowed(tool = toolTitle(ask.tool), why = Msg.Error.from(r).said.orEmpty())
                }
            }
        }
        sendAnswer(chat.hostId, chat.sid, ask.rid, response) { r ->
            chat.said.value = Wording.Asks.notAnswered(why = Msg.Error.from(r).said.orEmpty())
            if (isOpen(chat) && chat.asks.none { it.rid == ask.rid }) chat.asks.add(ask) // (still asked: again)
        }
    }

    /** A permission handed to a chat on model (Circumvent, BaudeInternal#632): the host starts a chat on it under the
     * chat in its folder and answers the permission no itself, saying where it went; refused (a model it doesn't run,
     * or no longer waiting), the permission's shown again with why. */
    fun circumvent(chat: Chat, ask: Ask, model: String) {
        val c = conns[chat.hostId] ?: return
        chat.asks.remove(ask)
        c.request(Msg.Circumvent(session = chat.sid, request = ask.rid, model = model).json()) { r ->
            if (r.optString("op") == Op.ERROR) main.post {
                val why = Wording.Circumvent.refused(why = Msg.Error.from(r).said.orEmpty())
                chat.said.value = why
                toast(why)
                if (isOpen(chat) && chat.asks.none { it.rid == ask.rid }) chat.asks.add(ask) // (still asked: again)
            }
        }
    }

    /** A permission's answer sent: claude's control_response for rid, as sid's input. One whose connection went, or
     * wasn't up, before the host had it is kept (unsent) and sent again as that host next lists the ask still
     * waiting (resend): a phone's connection goes as it sleeps or changes network, and an answer with it was lost,
     * the ask back as the chat was opened again (BaudeInternal#507). refused: the host had it and said no. */
    fun sendAnswer(hostId: String, sid: String, rid: String, response: JSONObject, refused: (JSONObject) -> Unit = {}) {
        val c = conns[hostId]
        if (c == null) {
            main.post { refused(Msg.Error(error = Wording.Hosts.notThere).json()) }
            return
        }
        val msg = JSONObject().put("type", "control_response").put("response", JSONObject().put("subtype", "success")
            .put("request_id", rid).put("response", response))
        val kept = Unsent(c.id, sid, rid, msg)
        unsent.removeAll { it.hostId == c.id && it.rid == rid }
        unsent.add(kept)
        c.request(Msg.Input(session = sid, msg = msg).json()) { r ->
            val error = if (r.optString("op") == Op.ERROR) Msg.Error.from(r).error else null
            if (error == Connection.WENT || error == Connection.NOT_CONNECTED) return@request // (kept: sent again)
            unsent.remove(kept)
            if (error != null) main.post { refused(r) }
        }
    }

    private class Unsent(val hostId: String, val sid: String, val rid: String, val msg: JSONObject)
    private val unsent = java.util.concurrent.CopyOnWriteArrayList<Unsent>()

    /** Answers kept unsent for a host, as it lists its chats: sent again where it still lists the ask waiting,
     * dropped where it doesn't (answered after all, or its agent gone). */
    private fun resend(c: Connection, now: List<Msg.Session>) {
        for (u in unsent.filter { it.hostId == c.id }) {
            unsent.remove(u)
            val waiting = now.firstOrNull { it.id == u.sid }?.asks.orEmpty().any { it.requestId == u.rid }
            if (waiting) sendAnswer(c.id, u.sid, u.rid, u.msg.getJSONObject("response").getJSONObject("response"))
        }
    }

    /** Answer a permission from the Inbox before its chat is opened. */
    /** Continue a chat a restart cut short from the Inbox, as its own Continue does (CutShort). */
    fun continueListed(hostId: String, sid: String) {
        val id = continuing.getOrPut("$hostId/$sid") { java.util.UUID.randomUUID().toString() }
        val msg = JSONObject().put("type", "user").put("uuid", id)
            .put("message", JSONObject().put("role", "user").put("content", Wording.CutShort.message))
        this.ask(hostId, Msg.Input(session = sid, msg = msg).json()) { r ->
            val e = if (r.optString("op") == Op.ERROR) Msg.Error.from(r) else null
            if (e?.error != Connection.WENT) continuing.remove("$hostId/$sid")
            e?.let { toast(it.said.orEmpty()) }
        }
    }

    /** ("host/session") Continues whose answer was lost: pressed again, the same message, so it's taken once. */
    private val continuing = HashMap<String, String>()

    fun answerListed(hostId: String, sid: String, ask: Msg.Ask, allow: Boolean) {
        val rid = ask.requestId ?: return
        if (session(hostId, sid)?.asks.orEmpty().none { it.requestId == rid }) return
        val response = if (allow) JSONObject().put("behavior", "allow")
            else JSONObject().put("behavior", "deny").put("message", "The user denied this tool use.")
        sendAnswer(hostId, sid, rid, response) { r -> toast(Msg.Error.from(r).said.orEmpty()) }
    }

    val contacts: List<Contact>
        get() = sessions.flatMap { (hostId, list) ->
            list.filter { it.bot != null && it.archived != true }.map { Contact(hostId, it) }
        }.sortedByDescending { it.said }

    fun contact(hostId: String, sid: String): Contact? = contacts.firstOrNull { it.hostId == hostId && it.id == sid }

    /** A Bot's picture, asked of its host once for each time it changes; then(), once it's come or couldn't be got
     * (not if it was already asked for). */
    fun picture(c: Contact, then: (() -> Unit)? = null) {
        if (c.pictureKey in pictures || c.session.bot?.picture == null) return
        pictures[c.pictureKey] = null
        val conn = conns[c.hostId] ?: return run { pictures.remove(c.pictureKey); then?.invoke() }
        conn.request(Msg.BotPicture(session = c.id).json()) { r ->
            val data = Msg.BotPictureReply.from(r).picture.orEmpty()
            val bytes = if (data.isEmpty()) null else Base64.getDecoder().decode(data)
            val bmp = bytes?.let { BitmapFactory.decodeByteArray(it, 0, it.size)?.asImageBitmap() }
            main.post {
                if (bmp == null) pictures.remove(c.pictureKey) // (asked again next time it's drawn)
                else {
                    pictures[c.pictureKey] = bmp
                    Shares.look()
                }
                then?.invoke()
            }
        }
    }

    // ---- a chat

    /** The chat at, sid, open (the one there already, if it is), held by the screen asking: each screen that shows it
     * holds it once, and lets go of it with release as it goes (hold: false, only find it). */
    fun openChat(at: String, sid: String, hold: Boolean = true): Chat {
        val hostId = moved[at] ?: at // (a member's, its machine a host of yours since: that host's)
        opened.firstOrNull { it.hostId == hostId && it.sid == sid }?.let {
            if (hold) it.holds++
            senders(it) // (who its messages from others are from, if its host's store is newer)
            return it
        }
        val chat = Chat(hostId, sid)
        if (hold) chat.holds = 1
        session(hostId, sid)?.let { // (when its Bot last rotated, as it's listed now: what's read is of that)
            chat.rotated = it.rotated?.toDouble()
            chat.rotatedKnown = true
        }
        Queue.takeDraft(hostId, sid, machine(hostId))?.let { d ->
            chat.draft.value = d.text.ifBlank { null }
            chat.draftDirty = d.dirty && d.text.isNotBlank()
            chat.draftRestoring = d.text.isNotBlank()
            chat.draftEpoch = d.epoch
            chat.draftTypedIn = d.epoch
            chat.draftBase = d.base
            chat.sync.before = d.before
            chat.files.addAll(d.files)
            chat.queued.addAll(d.queue) // (its queue under it again; its ↑ and stop for the turn going on, if one is)
            if (isWorking(chat)) {
                chat.queueUpto = d.upto?.let { chat.queued.getOrNull(it) }
                chat.stopAsked = d.hold
            }
        }
        Queue.takeLost(hostId, sid, machine(hostId))?.let { chat.said.value = it }
        opened.add(chat)
        front = chat
        lastOpen = hostId to sid
        chat.restoring = LinkCache.has(hostId, sid)
        if (chat.restoring) LinkCache.chat(hostId, sid, TAIL) { kept -> // (as it was last read, its last TAIL of it,
            val lines = kept?.let { parse(it.second) } // off the main thread: shown once it's in, read on from its
            main.post {                                // end; what's before it, as it's scrolled up to)
                chat.restoring = false
                if (kept != null && isOpen(chat) && chat.offset < 0) {
                    val (from, bytes) = kept
                    chat.start = from
                    chat.earlier.value = from > 0
                    chat.offset = from + bytes.size
                    take(chat, lines!!)
                    asListed(chat)
                }
                if (isOpen(chat)) read(chat) // (before it's loaded: its end may be read in place of what was kept)
                if (chat.offset >= 0) chat.loaded.value = true
            }
        }
        attach(chat)
        senders(chat)
        read(chat)
        NotificationManagerCompat.from(app).cancel(turnTag(hostId, sid), TURN_NOTE)
        return chat
    }

    private val starting = HashMap<String, Any>() // ("host/session": the last chat being started in its place)

    /** A chat started (msg, start) in the place of another on its host, on another program's model, say: opened where
     * that one's shown (open, or whichever screen has it by now: the phone may have been turned), with what's written
     * and attached in it. The last one started is the one opened; none, that one having been left meanwhile, its box
     * with it. answered: why its host didn't start it, or null. */
    fun startInstead(hostId: String, sid: String, msg: JSONObject, open: (String, String) -> Unit, answered: (String?) -> Unit) {
        val key = "$hostId/$sid"
        val mine = Any()
        starting[key] = mine
        ask(hostId, msg) { r ->
            if (!starting.remove(key, mine)) return@ask
            val id = Msg.Started.from(r).session?.id
            val started = r.optString("op") == Op.STARTED && id != null
            answered(if (started) null else Msg.Error.from(r).said.orEmpty())
            val old = opened.firstOrNull { it.hostId == hostId && it.sid == sid }
            val to = old?.openers?.let { l -> open.takeIf { it in l } ?: l.lastOrNull() }
            if (!started || to == null) return@ask
            val returns = Shares.returns // (shared to from another app: back still goes to it)
            carryBox(old, openChat(hostId, id, hold = false))
            to(hostId, id)
            Shares.returns = returns
        }
    }

    /** The chat kept to after all: none being started opens in its place. */
    fun keepTo(hostId: String, sid: String) {
        starting.remove("$hostId/$sid")
    }

    /** text put after what's in chat's box, not by typing. */
    fun putAfter(chat: Chat, text: String) {
        if (text.isBlank()) return
        chat.sync.added(boxMarkdown(chat))
        chat.draft.value = listOfNotNull(chat.draft.value, text).joinToString("\n")
    }

    /** What's written and attached in old's box made new's, after what's in its own; a file still being read goes there
     * too (BaudeInternal#815). Not a message being edited: that's of the chat it's in. */
    private fun carryBox(old: Chat, new: Chat) {
        if (new === old || old.reverting != null) return
        val text = Queue.merged(old.draft.value.orEmpty(), old.boxText.value ?: old.typed)
        putAfter(new, text)
        new.files.addAll(old.files)
        for (t in old.taking) t.chat = new
        new.taking.addAll(old.taking)
        Queue.save(new) // (first: the files kept on disk are never without a draft that has them)
        old.taking.clear()
        old.files.clear()
        old.draft.value = null
        old.boxText.value = null
        old.typed = ""
        old.clearBox.value = true
        boxSent(old) // (its host's draft of it emptied, as a send empties it)
        Queue.save(old)
    }

    /** Every chat let go of, however many screens held it (the tests' scenes, between one and the next). */
    fun closeAll() {
        for (chat in opened.toList()) { chat.holds = 1; release(chat) }
        front = null
    }

    /** A screen showing chat gone: let go of once the last that showed it is. */
    fun release(chat: Chat) {
        if (!isOpen(chat)) return
        if (--chat.holds > 0) return
        flushDraft(chat)
        Queue.keepDraft(chat)
        conns[chat.hostId]?.send(Msg.Detach(session = chat.sid).json())
        for (q in chat.btw) if (q.sid.isNotEmpty()) // (its side questions let go of with it, as Baude's window's are)
            conns[chat.hostId]?.send(Msg.Detach(session = q.sid).json())
        opened.removeAll { it === chat }
        if (front === chat) front = null
        chat.empty()
    }

    /** The app on screen, or not: the chat open attached again as one that answers what it asks, or doesn't (so a
     * Bot's ask_timeout runs out while the phone's put away, as if nobody were there; its notification still comes). */
    fun onScreen(now: Boolean) {
        if (visible == now) return
        visible = now
        if (now) { // (back: each link made again now, or checked, and given its leeway again)
            conns.values.forEach { it.resume(fresh = true) }
            PhoneLink.resume()
            tick.value++
            main.postDelayed({ tick.value++ }, LEEWAY_MS + 100)
        } else LinkCache.keepNow() // (Android may end the app while it's away)
        opened.forEach { attach(it) }
    }

    /** A Bot rotated, since its chat was first read: its new conversation, read from nothing. */
    private fun rotated(chat: Chat, now: Msg.Session) {
        val rotated = now.rotated?.toDouble()
        if (!chat.rotatedKnown) {
            chat.rotated = rotated
            chat.rotatedKnown = true
        } else if (rotated != chat.rotated) {
            chat.rotated = rotated
            restart(chat)
            chat.sent.clear()
            chat.asks.clear()
            chat.sendersRev = -1
            chat.senders.clear()
            chat.again = chat.reading
        }
    }

    /** The chat attached to live, as one that answers what it asks while the app's on screen (its asks, as they are,
     * shown to answer). */
    private fun attach(chat: Chat) {
        conns[chat.hostId]?.request(Msg.Attach(session = chat.sid, live = true, answers = visible).json()) { r ->
            if (r.optString("op") == Op.ERROR && Msg.Error.from(r).said.orEmpty().startsWith("no session"))
                main.post { chat.chrome.missing.value = true } // (its host there, but with no such session)
            if (r.optString("op") != Op.ATTACHED) return@request
            val attached = Msg.Attached.from(r)
            main.post {
                chat.chrome.missing.value = false
                chat.chrome.writes.value = attached.writes != false
                chat.chrome.keepsLogin = r.has("login") // (an older host's doesn't: the card worked out here)
                if (isOpen(chat) && attached.writes != false) draftAttached(chat, attached.draft)
                if (isOpen(chat) && attached.writes != false) queueIn(chat, r.optJSONObject("queue"))
            }
            val asks = attached.asks.orEmpty().mapNotNull(Ask::of)
            main.post {
                if (!isOpen(chat)) return@post
                // (ahead of the part of the list it's in: rotated since, what's asked now isn't let go of as that comes)
                if (chat.hostId in listingFrom) attached.session?.let { rotated(chat, it) }
                chat.asks.clear()
                chat.asks.addAll(asks)
                // (its sign-in, as its host has it: its card; none any more, if it was signed in to while its link was down)
                if (attached.login != null || chat.chrome.keepsLogin) Logins.hostSaid(chat, attached.login)
            }
        }
    }

    // ---- a chat's draft: its text kept by its host (draft_save), the same on every head that opens it, on any
    // machine, as every box's is that a host keeps (HostDraft: the rules, the Inbox's boxes' too). Each send that
    // empties the box is one of its own (boxSent). What's attached stays this phone's (Queue's drafts)

    const val DRAFT_SAVE_MS = HostDraft.SAVE_MS
    const val DRAFT_RETRY_MS = HostDraft.RETRY_MS
    const val DRAFT_RETRIES = HostDraft.RETRIES

    /** chat's box bound to its HostDraft: its text, its host's connection, the chat open. */
    fun bindDraft(chat: Chat) {
        val d = chat.sync
        d.markdown = { boxMarkdown(chat) }
        d.put = { t ->
            chat.draft.value = null
            chat.boxText.value = t
        }
        d.keeps = { keepsDraft(chat) }
        d.request = { msg, done ->
            val c = conns[chat.hostId]
            c?.request(msg) { r -> main.post { done(r) } }
            c != null
        }
        d.shown = { isOpen(chat) }
        d.paused = { chat.reverting != null }
        d.left = { md -> // (what was kept of it clean, if this was what it had)
            val key = "${chat.hostId}/${chat.sid}"
            val kept = drafts[key]
            if (kept != null && toMarkdown(kept.text) == md)
                Queue.setDraft(key, Draft(kept.text, kept.files, kept.queue, kept.upto, kept.hold, dirty = false,
                    epoch = kept.epoch, base = kept.base))
        }
    }

    /** Does chat's host keep its draft for it (a host's chat, not a new one nor a Claude Desktop chat, this phone let
     * write it, its host's draft taken)? */
    fun keepsDraft(chat: Chat) = chat.sender == null && chat.draftOpen && chat.chrome.writes.value &&
        session(chat.hostId, chat.sid)?.let { it.draft != true && it.desktop != true } != false && conns[chat.hostId] != null

    /** What chat's box has, as its host keeps it (markdown, as it's sent). */
    fun boxMarkdown(chat: Chat) = toMarkdown(chat.boxText.value // (its host's, on its way into the box)
        ?: listOf(chat.typed, chat.draft.value.orEmpty()).filter { it.isNotBlank() }.joinToString("\n"))

    /** (attached) Its host's draft in the box as the chat's opened (HostDraft.attached): not a new chat's, nor a
     * Claude Desktop chat's, nor one sent its own way. */
    private fun draftAttached(chat: Chat, d: Msg.ChatDraft?) {
        val listed = session(chat.hostId, chat.sid)
        if (chat.sender != null || listed?.draft == true || listed?.desktop == true) return
        chat.sync.attached(d)
    }

    fun movedOffset(old: String, new: String, at: Int) = HostDraft.movedOffset(old, new, at)

    fun saveDraft(chat: Chat, markdown: String) = chat.sync.save(markdown)

    fun releaseHeld(chat: Chat) = chat.sync.releaseHeld()

    fun afterSend(base: String, typed: String, now: String) = HostDraft.afterSend(base, typed, now)

    fun rebase(chat: Chat, d: Msg.ChatDraft) = chat.sync.rebase(d)

    /** (Send, or a command run, emptying chat's box) A send of its own (HostDraft.sentNow). */
    fun boxSent(chat: Chat) = chat.sync.sentNow()

    /** (the chat being left) Dirty typing saved to its host now. */
    fun flushDraft(chat: Chat) = chat.sync.flush()

    /** Another head's write of chat's draft (draft_changed), or its host's as it's attached again (HostDraft.came). */
    fun draftIn(chat: Chat, d: Msg.ChatDraft?) = chat.sync.came(d)

    // ---- a chat's queue: kept by its host, the same on every head that opens it, on any machine. What's
    // queued here is added there, and what's sent, edited or deleted here dropped there; its host leads it, sending it
    // as the turn ends, so every head shows it and it's sent once. One its host won't take stays this phone's

    /** Does chat's host keep its queue (a host's chat this phone may write, not a new one nor a Claude Desktop chat)? */
    fun keepsQueue(chat: Chat) = chat.sender == null && chat.chrome.writes.value && conns[chat.hostId]?.state == "up" &&
        session(chat.hostId, chat.sid)?.let { it.draft != true && it.desktop != true } != false

    private fun queueOp(chat: Chat, op: JSONObject) {
        val c = conns[chat.hostId] ?: return
        c.request(op.put("op", Op.QUEUE).put("session", chat.sid)) { r ->
            main.post { if (isOpen(chat) && r.optString("op") == Op.QUEUE) queueIn(chat, r.optJSONObject("queue")) }
        }
    }

    /** A message just queued, added to its host's queue (its content made off the main thread). */
    fun queueAdd(chat: Chat, q: Queued) {
        val id = q.uuid ?: return
        if (!keepsQueue(chat)) return
        val c = conns[chat.hostId] ?: return
        // (one with files for its host isn't its host's till they're there: this phone's draft keeps it, and a turn that ends
        // first sends it, by the same transfer)
        val big = q.files.any { it.big != null }
        if (!big) q.hosted = 1
        io.execute {
            val msg = try { build(id, q.text, q.files) } catch (e: Exception) { null }
            main.post {
                if (msg == null) {
                    q.hosted = 0
                    return@post
                }
                filed(chat.hostId, chat.sid, id, q.text, q.files, msg, refused = refused@{ r ->
                    val e = Msg.Error.from(r)
                    if (q !in chat.queued || e.error == BigFiles.STOPPED) return@refused
                    if (e.error != Connection.NOT_CONNECTED && e.error != Connection.WENT)
                        return@refused Queue.refused(chat.hostId, chat.sid, id, e.said?.ifBlank { null } ?: Wording.BotBrowser.hostSaidNo)
                    // (its link went: it goes once its host's back, or as the turn ends)
                    chat.queued[chat.queued.indexOf(q)] = Queued(q.text, q.files, id, offline = true)
                    Queue.save(chat)
                }) added@{ whole ->
                if (q !in chat.queued) return@added // (taken out as its files went, or sent as the turn ended)
                q.hosted = 1
                // (what's said of its files in its words too: a head that edits it has only those)
                val text = listOf(q.text, BigFiles.said(q.files)).filter { it.isNotBlank() }.joinToString("\n\n")
                val add = JSONObject().put("id", id).put("text", text).put("content", whole.getJSONObject("message").get("content"))
                c.request(JSONObject().put("op", Op.QUEUE).put("session", chat.sid).put("add", JSONArray().put(add))) { r ->
                    main.post {
                        if (r.optString("op") != Op.QUEUE) { // (not taken: this phone's to send, as its turn ends)
                            if (q.hosted == 1) q.hosted = 0
                            val at = chat.queued.indexOf(q)
                            if (at >= 0 && q.hosted == 0 && Msg.Error.from(r).error == Connection.WENT) { // (its host may
                                // have it: by its own uuid from here, never joined with others, so it's taken once)
                                val again = Queued(q.text, q.files, id, tried = true)
                                chat.queued[at] = again
                                if (chat.queueUpto === q) chat.queueUpto = again
                            }
                            // (its turn over meanwhile: nothing else would send it)
                            if (at >= 0 && isOpen(chat) && !isWorking(chat) && !chat.stopAsked) Queue.flush(chat)
                        } else {
                            val has = r.optJSONObject("queue")?.optJSONArray("turns").list().any { it.optString("id") == id }
                            if (isOpen(chat)) queueIn(chat, r.optJSONObject("queue"))
                            // (its host's queue has no row for it: sent at once, as no turn was going)
                            if (q.hosted == 1) { if (has && !isOpen(chat)) q.hosted = 2 else chat.queued.remove(q) }
                            BigFiles.gone(q.files)
                        }
                    }
                }
                }
            }
        }
    }

    /** Queued messages sent, edited or deleted here: dropped from its host's queue. */
    fun queueDrop(chat: Chat, qs: List<Queued>) {
        val ids = qs.filter { it.hosted != 0 && it in chat.queued }.mapNotNull { it.uuid }
        val c = conns[chat.hostId]
        if (ids.isEmpty() || c == null) return
        chat.dropping.addAll(ids)
        c.request(JSONObject().put("op", Op.QUEUE).put("session", chat.sid).put("drop", JSONArray(ids))) { r ->
            main.post {
                chat.dropping.removeAll(ids.toSet())
                if (isOpen(chat) && r.optString("op") == Op.QUEUE) queueIn(chat, r.optJSONObject("queue"))
            }
        }
    }

    /** ↑ on a message its host has waiting, no turn going: sent by its host, with those before it. */
    fun queueSendNow(chat: Chat, q: Queued) = queueOp(chat, JSONObject().put("upto", q.uuid))

    /** (an interrupt about to be sent) The queued message ↑ was pressed on, its host's: named to its host, which sends it
     * and those before it as the turn ends, not this phone. */
    fun queueUptoHost(chat: Chat) {
        val q = chat.queueUpto ?: return
        if (q.hosted == 0 || q.uuid == null) return
        chat.queueUpto = null
        queueOp(chat, JSONObject().put("upto", q.uuid))
    }

    /** The open chat's queue as its host has it, under the conversation: what's gone from it gone here, what's new in
     * it put in its place, what's being added (and what its host won't take) left as it is. One sent from here that its
     * host queued (its subscription disabled or used up) is a queued one from then on, not a sent one too. */
    fun queueIn(chat: Chat, q: JSONObject?) {
        if (q == null || chat.sender != null) return
        val rev = q.optLong("rev")
        if (rev < chat.queueRev) return
        chat.queueRev = rev
        val turns = q.optJSONArray("turns").list().filter { it.optString("id") !in chat.dropping }
        val ids = turns.map { it.optString("id") }.toSet()
        chat.queued.removeAll { it.hosted == 2 && it.uuid !in ids }
        val sent = chat.sent.filter { it.id in ids }.associateBy { it.id }
        chat.sent.removeAll { it.id in ids }
        var at = 0
        for (t in turns) {
            val id = t.optString("id")
            val here = chat.queued.indexOfFirst { it.uuid == id }
            if (here >= 0) {
                val q = chat.queued[here] // (kept to go again once its host's back, and its host has it: not sent again)
                if (q.offline) chat.queued[here] = Queued(q.text, q.files, id).also { it.hosted = 2 } else q.hosted = 2
                at = here + 1
                continue
            }
            val mine = sent[id]
            if (mine != null) {
                chat.queued.add(at.coerceAtMost(chat.queued.size), Queued(mine.text, mine.files, id).also { it.hosted = 2 })
                at++
                continue
            }
            val files = (t.opt("content") as? JSONArray).list().mapNotNull { b ->
                val src = b.optJSONObject("source")?.takeIf { it.optString("type") == "base64" } ?: return@mapNotNull null
                val bytes = try { java.util.Base64.getDecoder().decode(src.optString("data")) } catch (_: Exception) { return@mapNotNull null }
                when (b.optString("type")) {
                    "image" -> Picked("image", src.optString("media_type"), bytes)
                    "document" -> Picked(b.optString("title").ifBlank { "document.pdf" }, "application/pdf", bytes)
                    else -> null
                }
            }
            chat.queued.add(at.coerceAtMost(chat.queued.size), Queued(t.optString("text"), files, id).also { it.hosted = 2 })
            at++
        }
    }

    /** The chat's sender store fetched from its host, if it lists a newer one than is here: who its messages from
     * others than you are from, by their uuids. A message is drawn as another's only if it's there, never by what it
     * says. */
    fun senders(chat: Chat) {
        val c = conns[chat.hostId] ?: return
        val listed = session(chat.hostId, chat.sid)?.senders?.toLong() ?: 0
        if (listed == chat.sendersRev || chat.fetchingSenders) return
        chat.fetchingSenders = true
        c.request(Msg.SendersOp(session = chat.sid).json()) { r ->
            val reply = Msg.SendersReply.from(r)
            main.post {
                chat.fetchingSenders = false
                val now = reply.senders
                if (r.optString("op") != Op.SENDERS || now == null) return@post
                chat.sendersRev = reply.rev?.toLong() ?: listed
                chat.senders.keys.retainAll(now.keys)
                chat.senders.putAll(now)
            }
        }
    }

    /** More of the chat's transcript read (its last part, the first time: a long one isn't all fetched; what's before
     * it is read as it's scrolled up to, readEarlier). One that's grown by more than a reply holds since it was read
     * (BEHIND) has its last part read in place of what's here, not all it missed; not while you read further up in it,
     * nor while something sent here waits to be seen in it. size: its size, if a reply's said it since it was listed. */
    fun read(chat: Chat, size: Long = 0) {
        if (chat.restoring) return // (read once what's kept is in)
        if (chat.reading) {
            chat.again = true
            return
        }
        val c = conns[chat.hostId] ?: return
        val agent = chat.agentFile
        if (chat.agent != null && agent == null) return // (its file not known yet)
        val now = maxOf(size, if (agent != null) 0 else session(chat.hostId, chat.sid)?.size?.toLong() ?: 0)
        val behind = chat.offset >= 0 && now - chat.offset > BEHIND && (chat.atEnd || !chat.loaded.value) &&
            chat.sent.isEmpty() && chat.queued.none { it.tried }
        val anew = chat.offset < 0 || behind
        // (a subagent's size isn't listed: its end asked for as that, its host having agent_pages)
        val from = if (!anew) chat.offset else if (agent != null) -NEWEST else (now - TAIL).coerceAtLeast(0)
        if (chat.offset < 0 && agent == null && (sessions[chat.hostId] == null ||
                chat.hostId in listingFrom && session(chat.hostId, chat.sid) == null)) return // (its size not known yet: read once it is)
        chat.reading = true
        val era = chat.era
        c.request(Msg.Transcript(session = chat.sid, agent = agent, offset = from).json()) { r ->
            val bytes = carried(r)
            val got = Msg.TranscriptReply.from(r)
            val at = got.offset?.toLong() ?: from.coerceAtLeast(0) // (where it read from: the start, if from's past its end)
            val next = got.next?.toLong() ?: at
            val more = next > at && next < (got.size?.toLong() ?: next) // (none read: its last line's still being written)
            val ok = r.optString("op") == Op.TRANSCRIPT // (r itself, its base64, not held till the main thread has its turn)
            val lines = parse(bytes, cutFirst = anew && at > 0, sidechain = agent != null)
            val first = if (at == 0L) 0L else bytes.indexOf('\n'.code.toByte()).let { if (it < 0) next else at + it + 1 }
            main.post {
                if (!isOpen(chat)) return@post // (closed as it was read: the rest of it not asked for)
                if (chat.era != era) { // (read again from nothing meanwhile: this was of what it was)
                    chat.reading = false
                    chat.again = false
                    read(chat)
                    return@post
                }
                if (ok && behind) { // (its last part in place of what's here, in one go)
                    val failed = chat.turnEnds.filter { it.size == null || it.size > at } // (those in it still to say)
                    restart(chat)
                    chat.turnEnds.addAll(failed)
                }
                if (ok && chat.offset > 0 && chat.offset == from && at != from) {
                    restart(chat) // (its transcript's shorter than what's read: made anew on its host, read anew)
                    chat.reading = false
                    read(chat)
                    return@post
                }
                // (a subagent's last line, longer than what was read, still being written: read once it's whole)
                val cut = chat.offset < 0 && at > 0 && next == at && chat.agent?.status?.value == "running"
                if (ok && !cut && (chat.offset < 0 || chat.offset == from)) {
                    val fresh = chat.start < 0
                    if (fresh) {
                        chat.start = first
                        chat.earlier.value = first > 0
                    }
                    if (agent == null)
                        LinkCache.keep(chat.hostId, chat.sid, if (fresh) first else at, bytes, if (fresh) (first - at).toInt() else 0, fresh)
                    chat.offset = next
                    take(chat, lines, at)
                }
                chat.reading = false
                chat.came = ok
                if (more || chat.again) {
                    chat.again = false
                    read(chat, got.size?.toLong() ?: 0)
                } else {
                    asListed(chat)
                    if (chat.agent == null) runningListed(chat, session(chat.hostId, chat.sid))
                    chat.loaded.value = true
                    if (chat.agent != null) return@post
                    if (ok) sayTurnsFailed(chat, chat.offset, last = true) // (not read: said once it is)
                    if (isOpen(chat) && conns[chat.hostId]?.state == "up" && chat.hostId in live && !isWorking(chat))
                        Queue.resend(chat) // (back, and caught up: what waited for it)
                    tellSeen(chat)
                }
            }
        }
    }

    /** A chat read again from nothing: what was read of it let go of. */
    private fun restart(chat: Chat) {
        chat.stream.clear()
        chat.turnEnds.clear()
        chat.stopped = false
        chat.era++ // (what's before it, being read: let go of, as it's of the transcript as it was)
        chat.readingEarlier = false
        chat.lines.clear()
        chat.calls.byId.clear() // (a call kept from before would take its result from its own, read again with it)
        chat.ends.clear()
        chat.uses.clear()
        chat.orphans.clear()
        chat.rewound.clear()
        chat.offset = -1
        chat.start = -1
        chat.earlier.value = false
    }

    /** Lines of the chat's transcript, in order, taken into what it shows and keeps. at: where in it they were read from. */
    internal fun take(chat: Chat, lines: List<Line>, at: Long = 0) {
        for (line in lines) {
            when (line.kind) {
                "cost" -> line.text.toDoubleOrNull()?.let { chat.chrome.cost.value = it; chat.chrome.costSeen = it }
                "call", "stopped" -> {
                    if (line.kind == "stopped") chat.stopped = true
                    took(chat.calls, chat.lines, line)
                }
                "result", "task" -> {
                    if (chat.start > 0) { // (its call before what's read: kept for it)
                        val id = line.said?.optString(if (line.kind == "result") "id" else "tool_use_id").orEmpty()
                        if (id.isNotEmpty() && chat.calls.byId[id] == null) chat.orphans.add(line)
                    }
                    noted(chat, line)
                    took(chat.calls, chat.lines, line)
                    tasksFrom(chat, line)
                }
                "use", "link" -> noted(chat, line)
                "compact" -> {
                    CompactMarks.dropLive(chat)
                    chat.lines.add(line)
                }
                "compactsum" -> CompactMarks.addSummary(chat, line)
                "record" -> line.uuid?.let { chat.ends[it] = chat.lines.size }
                "rewind" -> { // (what's after the record it keeps last dropped: all of what's read, if
                    val keep = line.uuid?.let { chat.ends[it] } ?: 0 // that's before it)
                    if (chat.start > 0) line.uuid?.let { if (chat.ends[it] == null) chat.rewound.add(it) }
                    while (chat.lines.size > keep) chat.lines.removeAt(chat.lines.size - 1)
                    chat.ends.values.removeAll { it > keep }
                }
                else -> {
                    if (line.kind == "you") {
                        sayTurnsFailed(chat, at + line.from) // (a turn that failed before it: said before it)
                        chat.stopped = false
                        overtaken(chat.calls, chat.lines)
                        for (f in line.files) f.picture?.away()
                        chat.sent.removeAll { it.id == line.uuid }
                        if (line.uuid != null) chat.queued.removeAll { it.tried && it.uuid == line.uuid } // (taken
                    }                                                                                    // as its link went)
                    if (line.kind == "error" && chat.chrome.loginStandsIn && needsLogin(line.text)) {
                        chat.chrome.loginStandsIn = false // (its sign-in card's in its place already)
                        Logins.stoodFor(chat, line.text)
                    }
                    else {
                        chat.lines.add(line)
                        chat.stream.took(line) // (its streamed block let go of in the same change: no gap)
                    }
                }
            }
        }
    }

    /** The part of the chat's transcript before what's read (up to window of it), read (from what LinkCache kept, if it
     * has it, else from its host) and put before its lines, as the desktop's history reads further back as it's scrolled
     * up. */
    fun readEarlier(chat: Chat, window: Long = TAIL, tries: Int = 0) {
        if (chat.readingEarlier || chat.start <= 0) return
        val c = conns[chat.hostId] ?: return
        if (chat.agent != null && c.info?.agentPages != true) return // (an older one now)
        chat.readingEarlier = true
        val era = chat.era
        val until = chat.start
        val from = (until - window).coerceAtLeast(0)
        var got = ByteArray(0)
        fun then(what: () -> Unit) = main.post { if (chat.era == era) what() }
        fun read(begin: Long, bytes: ByteArray, cutFirst: Boolean) { // (its whole lines start at begin; off the main thread)
            val lines = parse(bytes, cutFirst, sidechain = chat.agent != null)
            then { earlierRead(chat, begin, lines) }
        }
        fun again(wait: Long) { // (not read: asked again once its host is up, later each time it fails while up)
            main.postDelayed({
                when {
                    chat.era != era -> {}
                    chat.prepended == null -> chat.readingEarlier = false // (its page gone: asked as it's next scrolled up to)
                    conns[chat.hostId]?.state != "up" -> again(1000)
                    else -> { chat.readingEarlier = false; readEarlier(chat, window, tries + 1) }
                }
            }, wait)
        }
        fun step(at: Long) {
            c.request(Msg.Transcript(session = chat.sid, agent = chat.agentFile, offset = at, limit = until - at).json()) { r ->
                if (chat.era != era) return@request
                val ok = r.optString("op") == Op.TRANSCRIPT
                val bytes = if (ok) carried(r) else ByteArray(0)
                val reply = Msg.TranscriptReply.from(r)
                val next = reply.next?.toLong() ?: at
                val n = minOf(bytes.size.toLong(), until - at).toInt() // (whole lines: the last may go past until)
                got = if (got.isEmpty() && n == bytes.size) bytes else got + bytes.copyOf(n)
                val skip = if (from == 0L) 0 else got.indexOf(JsonBytes.NL).let { if (it < 0) got.size else it + 1 }
                when {
                    !ok -> then { again(1000L shl minOf(tries, 4)) }
                    next in (at + 1) until until -> step(next)
                    from > 0 && skip == got.size -> then { // (a line longer than it: more of it)
                        chat.readingEarlier = false
                        readEarlier(chat, window * 4)
                    }
                    else -> {
                        if (chat.agent == null) LinkCache.keepBefore(chat.hostId, chat.sid, from + skip, got, skip)
                        read(from + skip, got, cutFirst = from > 0)
                    }
                }
            }
        }
        if (chat.agent != null) step(from)
        else LinkCache.chat(chat.hostId, chat.sid, window, until) { kept -> // (read here before: not asked for again)
            if (chat.era != era) return@chat
            if (kept != null) read(kept.first, kept.second, cutFirst = false) else step(from)
        }
    }

    /** What's before the chat's lines, read (readEarlier), from begin in its transcript: taken as a chat of its own would
     * take it, then put before them, with what was waiting on it (a rewind's cut, a result's call) settled. */
    private fun earlierRead(chat: Chat, begin: Long, lines: List<Line>) {
        chat.readingEarlier = false
        val part = Chat(chat.hostId, chat.sid, chat.agent)
        part.start = begin // (its own results and rewinds that go back before it kept, as the chat's are)
        take(part, lines)
        if (chat.rewound.isNotEmpty()) { // (a rewind after it back into it, or before it: what's after its record goes)
            val found = chat.rewound.mapNotNull { part.ends[it] }
            val keep = if (found.size < chat.rewound.size) 0 else found.min()
            chat.rewound.removeAll { it in part.ends }
            while (part.lines.size > keep) part.lines.removeAt(part.lines.size - 1)
            part.ends.values.removeAll { it > keep }
        }
        for (o in chat.orphans.toList()) {
            val id = o.said?.optString(if (o.kind == "result") "id" else "tool_use_id").orEmpty()
            if (part.calls.byId[id] == null) continue
            noted(part, o)
            took(part.calls, part.lines, o)
            tasksFrom(part, o)
            chat.orphans.remove(o)
        }
        chat.rewound.addAll(part.rewound) // (what's still waiting, settled by the parts before it)
        chat.orphans.addAll(part.orphans)
        if (chat.lines.any { it.kind == "you" }) overtaken(part.calls, part.lines)
        asListed(chat, part.calls, if (chat.lines.any { it.kind == "you" }) emptyList() else part.lines)
        val before = itemIndex(chat, chat.lines.size - 1) + 1
        val n = part.lines.size
        chat.calls.byId.putAll(part.calls.byId)
        chat.ends.replaceAll { _, v -> v + n }
        chat.ends.putAll(part.ends)
        chat.lines.addAll(0, part.lines)
        for (a in part.agents) {
            val existing = chat.agents.firstOrNull { it.toolUseId == a.toolUseId }
            if (existing == null) chat.agents.add(a) // (newest first)
            else mergeSubagent(existing, a.description, a.kind, a.prompt, a.agentId.value,
                a.status.value.takeIf { existing.status.value == "running" && it != "running" })
        }
        for ((slug, title) in part.siteTitles) if (slug !in chat.siteTitles) chat.siteTitles[slug] = title
        for (a in part.artifacts) if (chat.artifacts.none { it.url == a.url }) chat.artifacts.add(a)
        // (one whose title's said only in what's before it)
        for ((i, a) in chat.artifacts.toList().withIndex()) if (a.title == unnamedArtifact(a.url))
            (part.artifacts.firstOrNull { it.url == a.url }?.title ?: siteTitle(chat.siteTitles, a.url))
                ?.let { chat.artifacts[i] = a.copy(title = it) }
        for ((id, t) in part.chrome.tasks) chat.chrome.tasks[id]?.let { startedAs(chat.chrome, id, t) }
        val heard = part.chrome.taskOrder.filter { it !in chat.chrome.tasks } // (its background tasks, heard first)
        for (id in heard) chat.chrome.tasks[id] = part.chrome.tasks[id]!!
        chat.chrome.taskOrder.addAll(0, heard)
        chat.start = begin
        val had = chat.earlier.value
        chat.earlier.value = begin > 0
        chat.prepended?.invoke(itemIndex(chat, chat.lines.size - 1) + 1 - before, had)
        if (n == 0 && begin > 0) readEarlier(chat) // (nothing shown from it: on to the part before)
    }

    /** Fill missing details on an existing Subagent without losing live state (agentId, status, activity, usage). */
    private fun mergeSubagent(target: Subagent, description: String, kind: String, prompt: String,
                              agentId: String? = null, status: String? = null) {
        if ((target.description.isBlank() || target.description == Wording.SidePanel.subagent) && description.isNotBlank())
            target.description = description
        if (target.kind.isBlank() && kind.isNotBlank()) target.kind = kind
        if (target.prompt.isBlank() && prompt.isNotBlank()) target.prompt = prompt
        if (!agentId.isNullOrBlank()) target.agentId.value = agentId
        if (!status.isNullOrBlank()) target.status.value = status
    }

    /** A line the pages note, not the chat (parse's use, result, task and link): an artifact published, a subagent
     * started or ended. */
    internal fun noted(chat: Chat, line: Line) {
        val o = line.said ?: return
        when (line.kind) {
            "use" -> {
                val id = o.optString("id")
                chat.uses[id] = o
                siteMade(o)?.let { (slug, title) -> chat.siteTitles[slug] = title }
                if (isAgent(o.optString("name"))) {
                    val input = o.optJSONObject("input") ?: JSONObject()
                    val desc = input.optString("description").ifBlank { Wording.SidePanel.subagent }
                    val kind = input.optString("subagent_type")
                    val prompt = input.optString("prompt")
                    val existing = chat.agents.firstOrNull { it.toolUseId == id }
                    if (existing != null) mergeSubagent(existing, desc, kind, prompt)
                    else chat.agents.add(0, Subagent(id, desc, kind, prompt))
                }
            }
            "result" -> {
                val id = o.optString("id")
                val use = chat.uses.remove(id)
                val text = o.optString("text")
                val agent = chat.agents.firstOrNull { it.toolUseId == id }
                if (use != null && isAgent(use.optString("name")) || agent != null) {
                    val a = agent ?: return
                    val found = o.optString("agent_id").ifBlank { null } ?: findAgentId(text)
                    if (found != null) a.agentId.value = found
                    if (!text.startsWith("Async agent launched"))
                        a.status.value = if (o.optBoolean("is_error")) "failed" else "completed"
                } else if (use != null) artifact(use, text)?.let { added(chat, it) }
            }
            "task" -> {
                val tid = o.optString("task_id")
                val tool = o.optString("tool_use_id")
                val a = chat.agents.firstOrNull {
                    (tid.isNotEmpty() && it.agentId.value == tid) || (tool.isNotEmpty() && it.toolUseId == tool)
                } ?: return
                if (tid.isNotEmpty() && a.agentId.value == null) a.agentId.value = tid
                o.optString("status").ifBlank { null }?.let { a.status.value = it }
            }
            "link" -> for (url in o.optJSONArray("urls").let { a -> (0 until (a?.length() ?: 0)).map { a!!.optString(it) } })
                if (chat.artifacts.none { it.url == url }) chat.artifacts.add(0, Artifact(url, siteTitle(chat.siteTitles, url) ?: unnamedArtifact(url)))
        }
    }

    /** A subagent's task as claude tells of it live (task_started, task_progress, task_updated, task_notification):
     * listed as it starts, its status, what it's doing and what it's used kept. */
    internal fun task(chat: Chat, m: JSONObject) {
        if (!m.optString("subtype").startsWith("task_")) return
        val tool = m.optString("tool_use_id")
        val tid = m.optString("task_id")
        chat.calls.byId[tool]?.let { call ->
            when (m.optString("subtype")) {
                "task_started" -> call.bind(tid, m.optString("task_type"))
                "task_notification" -> call.finish(m.optString("status"), m.optString("summary"), null)
            }
        }
        var a = chat.agents.firstOrNull {
            (tool.isNotEmpty() && it.toolUseId == tool) || (tid.isNotEmpty() && it.agentId.value == tid)
        }
        if (a == null) {
            if (m.optString("subtype") != "task_started" || m.optString("task_type") != "local_agent") return
            a = Subagent(tool, m.optString("description").ifBlank { Wording.SidePanel.subagent }, m.optString("subagent_type"),
                m.optString("prompt"))
            chat.agents.add(0, a)
        } else if (m.optString("subtype") == "task_started") {
            mergeSubagent(a, m.optString("description"), m.optString("subagent_type"), m.optString("prompt"))
        }
        tid.ifBlank { null }?.let { if (a.agentId.value == null) a.agentId.value = it }
        m.optJSONObject("usage")?.let { a.usage.value = it }
        val status = m.optString("status").ifBlank { m.optJSONObject("patch")?.optString("status") }
        when (m.optString("subtype")) {
            "task_progress" -> m.optString("description").ifBlank { null }?.let { a.activity.value = it }
            "task_notification", "task_updated" -> if (!status.isNullOrBlank()) a.status.value = status
        }
    }

    /** An artifact added, or what's known of one updated in its place (a known title never made "Claude artifact" or "ChatGPT Site"). */
    private fun added(chat: Chat, said: Artifact) {
        val unnamed = unnamedArtifact(said.url)
        val a = if (said.title == unnamed) said.copy(title = siteTitle(chat.siteTitles, said.url) ?: unnamed) else said
        val i = chat.artifacts.indexOfFirst { it.url == a.url }
        if (i < 0) chat.artifacts.add(0, a)
        else {
            val was = chat.artifacts[i]
            chat.artifacts[i] = Artifact(a.url, if (a.title == unnamed) was.title else a.title,
                a.version ?: was.version, a.icon ?: was.icon, a.description ?: was.description, a.path ?: was.path)
        }
    }

    /** The id of the host a connection's to (this phone's own host's too), if it's known. */
    fun hostIdOf(connId: String): String? = if (connId == "phone") PhoneHost.id else machine(connId)

    /** The connection a host (its own id, as a listing names it: bot_of's host) is reached on here, if any: hostIdOf's
     * other way round. */
    fun connOfHost(hostId: String): String? = when {
        hostId == PhoneHost.id -> "phone"
        hostId in conns -> hostId
        else -> conns.keys.firstOrNull { hostIdOf(it) == hostId } ?: "mesh:$hostId".takeIf { it in conns }
    }

    /** Is a chat (its connection's id, its session's) in front of you on any machine of the mesh, this phone too, as
     * each host says of its own machine's apps (Info's front, from their telemetry)? Somebody else's front isn't yours. */
    fun inFront(connId: String, sid: String): Boolean {
        val host = hostIdOf(connId) ?: return false
        return conns.values.any { c -> c.state == "up" && c.info?.front.orEmpty().any { it.host == host && it.session == sid &&
            (it.operator == null || Operators.isMe(it.operator, connId)) } }
    }

    /** The machine a connection's to (its id, as the mesh knows it), if it's known: this phone's agents, none. */
    private fun machine(connId: String): String? = when {
        connId == "phone" -> null
        connId.startsWith("mesh:") -> connId.removePrefix("mesh:")
        else -> conns[connId]?.info?.id?.takeIf(::isId) ?: hosts.firstOrNull { it.id == connId }?.let { HostStore.machine(app, it) }
    }

    /** A chat's draft: what's written, its files, and its queue (Queue.draftOf). */
    class Draft(val text: String, val files: List<Picked>, val queue: List<Queued> = emptyList(), val upto: Int? = null,
                val hold: Boolean = false, val dirty: Boolean = false, val epoch: Long = 0L, val base: String = "",
                val before: String? = null) {
        // (dirty: its text written here, its host's answer to its save not come as it was left; epoch: the epoch it
        // was written in, base: what its host had in it as the typing began (Mesh.afterSend); before: HostDraft.before)
        val empty get() = text.isBlank() && files.isEmpty() && queue.isEmpty()
    }
    val drafts = HashMap<String, Draft>() // (a chat left, "host/session": what was written and queued there, as it has them again)

    private val io = java.util.concurrent.Executors.newSingleThreadExecutor()

    /** What you wrote (and the files you chose) sent to the chat at once, as Baude sends it: a user message for its
     * agent, drawn as yours meanwhile (Outgoing). If its host says no, it's taken out and put back in the box, and why
     * said. uuid: the one it's sent by, if it was sent before (a queued message its host may not have taken). taken:
     * once its host has given it its agent. */
    fun send(chat: Chat, text: String, files: List<Picked>, keep: Boolean = true, uuid: String? = null,
             failed: (() -> Unit)? = null, taken: (() -> Unit)? = null) {
        val c = conns[chat.hostId]?.takeIf { it.state == "up" } ?: run { // (its host went as it was written: queued,
            if (keep && isOpen(chat)) Queue.putBackTried(chat, Queued(text, files, uuid ?: java.util.UUID.randomUUID() // to go
                .toString(), tried = uuid != null))                                                             // once it's back)
            else failed?.invoke()
            return
        }
        chat.said.value = null
        // (what it sent, text and files, sent again from a sign-in card, if the turn fails for want of it)
        chat.chrome.turnSent = if (text.isBlank() && files.isEmpty()) null else text to files
        Telemetry.sent(chat)
        Shares.used(chat)
        chat.busy.value = true
        val id = uuid ?: java.util.UUID.randomUUID().toString()
        io.execute {
            val msg = try {
                build(id, text, files)
            } catch (e: Exception) {
                null
            }
            if (msg == null) {
                main.post { chat.busy.value = false }
                return@execute
            }
            val lines = ArrayList<Line>().also { record(JSONObject().put("type", "user").put("message",
                msg.getJSONObject("message")), "user", id, it, sidechain = false) }.filter { it.kind == "you" }
            for (l in lines) for (f in l.files) f.picture?.key // (made of all its base64: here, not as it's first drawn)
            main.post {
                if (chat.queued.any { it.uuid == id && it.hosted == 2 }) { // (its host has it waiting, as it said while
                    chat.busy.value = false                                // this was made: sent by it)
                    return@post
                }
                val kept = keep && isOpen(chat)
                val sent = Outgoing(id, lines, text, files, kept)
                chat.sent.add(sent)
                chat.unacked[id] = true
                if (kept) Queue.save(chat) // (kept on disk as tried till its host takes it: if the app's ended meanwhile,
                                           // it's sent again by its uuid, and taken once)
                fun answered(r: JSONObject) {
                        chat.busy.value = false
                        val went = r.optString("op") == Op.ERROR && Msg.Error.from(r).error.let {
                            it == Connection.NOT_CONNECTED || it == Connection.WENT }
                        if (r.optString("op") != Op.ERROR) {
                            sent.accepted = true
                            if (kept) Queue.taken(chat, id)
                            BigFiles.gone(files)
                            taken?.invoke()
                            // (those written as its files went wait in the queue: the turn it began ends with them)
                        } else if (went && kept) { // (its link went before its host answered: it may have been taken,
                            val here = chat.sent.remove(sent) // so it goes again by its uuid, taken once; not one that's
                            chat.unacked.remove(id)           // in its queue since, or was, and was deleted)
                            if (isOpen(chat) && here) Queue.putBackTried(chat, Queued(text, files, id))
                        } else if (r.optString("op") == Op.ERROR) {
                            val e = Msg.Error.from(r)
                            chat.sent.remove(sent)
                            chat.unacked.remove(id)
                            if (kept) Queue.taken(chat, id)
                            if (keep) Queue.addDraft(chat.hostId, chat.sid, text, files)
                            failed?.invoke()
                            if (e.error != BigFiles.STOPPED) chat.said.value = Wording.HeldSend.notSent(why = when (e.error) {
                                Connection.NOT_CONNECTED, Connection.WENT -> Wording.HostStatus.connectionDropped
                                else -> e.said?.ifBlank { null } ?: Wording.BotBrowser.hostSaidNo
                            })
                            if (keep && files.any { it.big != null } && !isWorking(chat)) Queue.flush(chat) // (what was written behind it as its files went)
                        }
                        if (isOpen(chat)) read(chat)
                }
                filed(chat.hostId, chat.sid, id, text, files, msg, ::answered) { whole ->
                    c.request(Msg.Input(session = chat.sid, msg = whole).json()) { r -> main.post { answered(r) } }
                }
            }
        }
    }

    /** A message (msg, made) given to ask once its chat's host has its files, made again to name them: refused, told why,
     * if it won't have one. */
    private fun filed(hostId: String, sid: String, id: String, text: String, files: List<Picked>, msg: JSONObject,
                      refused: (JSONObject) -> Unit, ask: (JSONObject) -> Unit) {
        if (files.none { it.big != null }) return ask(msg)
        BigFiles.first(hostId, sid, files) { why ->
            if (why != null) refused(why) else io.execute {
                val whole = build(id, text, files) ?: msg
                main.post { ask(whole) }
            }
        }
    }

    /** What a chat not open was left queued, sent to it as its turn ended (Queue.sendLeft): by the uuid it keeps, so its
     * host takes it once if it's sent again; out of its queue once its host takes it (Queue.taken), kept as not sent if
     * its host says no (Queue.refused). */
    fun sendQueued(hostId: String, sid: String, q: Queued) {
        val id = q.uuid ?: return
        val c = conns[hostId]?.takeIf { it.state == "up" } ?: return // (still queued, tried: sent as its host lists it again)
        flying.add(id)
        io.execute {
            val msg = try {
                build(id, q.text, q.files)
            } catch (e: Exception) {
                null
            }
            main.post {
                if (msg == null) { // (nothing in it: dropped)
                    flying.remove(id)
                    return@post Queue.taken(hostId, sid, id)
                }
                fun answered(r: JSONObject) {
                    flying.remove(id)
                    val e = if (r.optString("op") == Op.ERROR) Msg.Error.from(r) else null
                    when {
                        e == null -> {
                            Queue.taken(hostId, sid, id)
                            BigFiles.gone(q.files)
                        }
                        e.error == Connection.NOT_CONNECTED || e.error == Connection.WENT -> {} // (still queued:
                        // sent again as its host lists it again)
                        else -> Queue.refused(hostId, sid, id, e.said?.ifBlank { null } ?: Wording.BotBrowser.hostSaidNo)
                    }
                }
                filed(hostId, sid, id, q.text, q.files, msg, ::answered) { whole ->
                    c.request(Msg.Input(session = sid, msg = whole).json()) { r -> main.post { answered(r) } }
                }
            }
        }
    }

    /** The uuids of queued messages of chats not open being sent (sendQueued): not sent again till their host answers. */
    val flying = HashSet<String>()

    /** A message its host holds for the chat (its held: a subagent's answer that came after its host restarted) sent to
     * its agent (send: ↑) or dropped (✕), as Baude's held_send and held_drop do: by its host, at once, kept if it can't
     * be, and why said. */
    fun held(chat: Chat, id: String, send: Boolean) {
        val c = conns[chat.hostId]
        if (c == null || id in chat.holding) return
        chat.holding.add(id)
        c.request(Msg.HeldOp(session = chat.sid, id = id, send = send).json()) { r ->
            main.post {
                chat.holding.remove(id)
                if (r.optString("op") == Op.ERROR)
                    toast(Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotBrowser.hostSaidNo }
                        .let { if (send) Wording.HeldSend.notSent(why = it) else Wording.HeldSend.notDeleted(why = it) },
                        ctx = app)
                else read(chat)
            }
        }
    }

    /** A chat's resume after a usage limit (its resume_at) cancelled on its host, as Baude's cancel_resume: the line
     * gone as its listing says so; why not, if it isn't. */
    fun resumeCancel(chat: Chat) {
        val c = conns[chat.hostId] ?: return
        c.request(Msg.ResumeCancel(session = chat.sid).json()) { r ->
            main.post {
                if (r.optString("op") == Op.ERROR)
                    toast(Wording.LimitResume.notCancelled(why = Msg.Error.from(r).said.orEmpty()
                        .ifBlank { Wording.BotBrowser.hostSaidNo }), ctx = app)
            }
        }
    }

    /** The message made (base64 and all, off the main thread), with the uuid it's sent by: null if there's nothing
     * in it. Its files its chat's host has been given (BigFiles.first) are named where they are there. */
    private fun build(id: String, text: String, files: List<Picked>): JSONObject? {
        val blocks = fileBlocks(files)
        val notes = StringBuilder()
        BigFiles.said(files).ifEmpty { null }?.let { notes.append("\n\n").append(it) }
        for (f in files) if (f.big == null && f.mime !in IMAGE_TYPES && f.mime != "application/pdf")
            notes.append("\n\n").append(f.name).append(":\n```\n").append(String(f.bytes, Charsets.UTF_8)).append("\n```")
        val all = (text + notes).trim()
        if (all.isNotEmpty()) blocks.put(JSONObject().put("type", "text").put("text", all))
        if (blocks.length() == 0 && files.none { it.big != null }) return null
        return JSONObject().put("type", "user").put("uuid", id)
            .put("message", JSONObject().put("role", "user").put("content", blocks))
    }

    // ---- notifications

    private fun channel() {
        if (Build.VERSION.SDK_INT >= 26) {
            val nm = app.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(NotificationChannel(MESSAGES, Wording.SharedSettings.notifications, NotificationManager.IMPORTANCE_HIGH)
                .apply { lockscreenVisibility = android.app.Notification.VISIBILITY_PRIVATE }) // (locked: who, not what)
            nm.createNotificationChannel(NotificationChannel(LINKED, Wording.BotBrowser.title, NotificationManager.IMPORTANCE_MIN))
        }
    }

    /** A Bot's turn ended: what it said last (the turn's own result), as a notification (none for the chat that's
     * open in front). */
    private fun ended(c: Connection, msg: JSONObject) {
        val turn = Msg.TurnEnded.from(msg)
        val sid = turn.session.orEmpty()
        val here = opened.filter { it.hostId == c.id && it.sid == sid }
        val at = turn.size?.let { Msg.TurnEnd(uuid = turn.uuid, size = it) }
        here.forEach {
            it.endedAt = at
            read(it)
        }
        if (here.isNotEmpty() && shown) return // (on screen in a pane: no notification)
        val contact = contact(c.id, sid)
        if (contact == null && c.id in listingFrom && session(c.id, sid) == null) endedEarly.getOrPut(c.id) { ArrayList() }.add(msg)
        contact ?: return
        val result = turn.result.orEmpty().trim()
        when {
            turn.isError == true -> notify(contact, Wording.Meta.endedError(error = result.ifEmpty { Wording.Meta.errorUnknown }), at)
            result.isNotEmpty() -> notify(contact, result, at)
            else -> main.postDelayed({ // (no result said: its transcript's end, once its new size is listed)
                val size = session(c.id, sid)?.size?.toLong() ?: 0
                last(c, sid, size, at)
            }, 1_200)
        }
    }

    /** Back after a drop: each Bot whose chat grew meanwhile, and is between turns now, notified with what it said
     * last (its transcript's end). */
    private fun missed(c: Connection, before: List<Msg.Session>, now: List<Msg.Session>) {
        for (s in now) {
            if (s.bot == null || s.state.orEmpty() !in setOf("idle", "stopped")) continue
            val old = before.firstOrNull { it.id.orEmpty() == s.id.orEmpty() } ?: continue
            if ((s.size?.toLong() ?: 0) <= (old.size?.toLong() ?: 0)) continue
            if (shown && opened.any { it.hostId == c.id && it.sid == s.id.orEmpty() }) continue
            if (s.ended != null && !unseen(s)) continue // (its turn's end seen meanwhile, elsewhere on the mesh)
            last(c, s.id.orEmpty(), s.size?.toLong() ?: 0, s.ended)
        }
    }

    private fun last(c: Connection, sid: String, size: Long, end: Msg.TurnEnd?) {
        val contact = contact(c.id, sid) ?: return
        c.request(Msg.Transcript(session = sid, offset = (size - 64_000).coerceAtLeast(0)).json()) { r ->
            val last = parse(carried(r), cutFirst = true).lastOrNull { it.kind == "bot" || it.kind == "error" }?.text ?: return@request
            main.post { notify(contact, last, end) }
        }
    }

    private val notified = HashMap<String, Pair<String, Long>>() // (a Bot: what it was last notified for, and when)

    /** end: the turn's end it's of (its uuid, and its transcript's size then, what's seen of it is measured against). */
    private fun notify(contact: Contact, text: String, end: Msg.TurnEnd?) {
        val now = android.os.SystemClock.elapsedRealtime()
        val before = notified[contact.id]
        if (before != null && before.first == text && now - before.second < 120_000) return // (the same turn, told
        notified[contact.id] = text to now                                                  // twice: once)
        post(contact, text, null, end = end)
    }

    // ---- what's been seen (wire's Seen): a turn's end seen on any head of the mesh takes back its notification
    // everywhere, and its dot

    /** Has its last turn's end not been seen yet, anywhere on the mesh (its host's ended and seen)? */
    fun unseen(s: Msg.Session?): Boolean {
        if (s == null) return false
        val end = s.ended?.size?.toLong() ?: return false
        return (s.seen?.size?.toLong() ?: -1) < end
    }

    /** Has a turn's end at end (its transcript's size then) been seen, or one after it? */
    private fun seenPast(s: Msg.Session?, end: Long): Boolean = (s?.seen?.size?.toLong() ?: -1) >= end

    /** A chat's dot, as its host lists it: working or waiting as it says; done (blue) while its last turn's end hasn't
     * been seen anywhere; else none. */
    fun dot(s: Msg.Session): String = when {
        s.state == "working" || s.state == "waiting" -> s.state.orEmpty()
        s.cut != null -> "waiting" // (cut short by a restart: it waits on you to carry it on, BaudeInternal#392)
        unseen(s) -> "done"
        else -> s.state.orEmpty()
    }

    /** The tag of a chat's turn's notification (with TURN_NOTE): what it's taken back by, here or by its host's word. */
    fun turnTag(hostId: String, sid: String) = "chat:$hostId/$sid"

    /** (a host listed its sessions) Each notification of a turn's end it's posted for a chat of it (up now, whether
     * this process posted it or one before it, Android having ended the app since) taken back once that turn's end,
     * or one after it, has been seen: on a head anywhere on the mesh, this one too. */
    private fun withdrawSeen(hostId: String, now: List<Msg.Session>) {
        val nm = app.getSystemService(NotificationManager::class.java) ?: return
        val prefix = turnTag(hostId, "")
        for (n in try { nm.activeNotifications } catch (_: Exception) { return }) {
            val tag = n.tag ?: continue
            if (n.id != TURN_NOTE || !tag.startsWith(prefix)) continue
            val end = n.notification.extras.getLong(TURN_END, -1)
            val s = now.firstOrNull { it.id == tag.removePrefix(prefix) }
            if (end >= 0 && seenPast(s, end)) nm.cancel(tag, TURN_NOTE)
        }
    }

    /** The hosts of yours whose chats have a notification of a turn's end up that their word can take back, as SeenJob
     * looks: one with its turn's end in it (TURN_END), on a host that's still yours. (A member's, reached only through a
     * host's mesh, waits for the app's own start; so does every one while there's no key to reach a host with.) */
    fun turnNotes(): Set<String> {
        val nm = app.getSystemService(NotificationManager::class.java) ?: return emptySet()
        if (key.value == null) return emptySet()
        val yours = HostStore.load(app).map { it.id }.toSet() - HostStore.deactivated(app).toSet()
        return (try { nm.activeNotifications } catch (_: Exception) { return emptySet() })
            .filter { it.id == TURN_NOTE && it.tag?.startsWith("chat:") == true && it.notification.extras.containsKey(TURN_END) }
            .map { it.tag.removePrefix("chat:").substringBeforeLast('/') }.filter { it in yours }.toSet()
    }

    /** (SeenJob) The hosts given reached, for what's been seen there: the app running, those of its links that are
     * down made again; not started (Android ended it), only links to those hosts made, nothing else of the app
     * started (not this phone's own host, nor the mesh's members). The links made here, to close once it's done. */
    fun reachForSeen(ctx: Context, ids: Set<String>): Set<String> {
        if (started) {
            ids.forEach { conns[it]?.resume(fresh = false) }
            return emptySet()
        }
        app = ctx.applicationContext
        if (key.value == null) readKey()
        channel()
        if (key.value == null) return emptySet()
        val made = HashSet<String>()
        for (h in HostStore.load(app)) {
            if (h.id !in ids || conns[h.id]?.state == "up") continue
            conns.remove(h.id)?.stop()
            start(Connection(app, Place.Direct(h), ::identify, { null }, ::heard) { main.post { tick.value++ } })
            made.add(h.id)
        }
        return made
    }

    /** (SeenJob, done) The links it made let go of, unless the app's started since (they're its own then). */
    fun dropForSeen(ids: Set<String>) {
        if (started) return
        for (id in ids) {
            conns.remove(id)?.stop()
            states.remove(id)
        }
    }

    /** When a host (a connection's id) last listed its sessions (elapsedRealtime; 0: not since the app started). */
    fun listedAt(hostId: String): Long = listedAt[hostId] ?: 0

    /** The open chat seen (the app in front, its chat page shown, scrolled to its end): its host told its last turn's
     * end is seen here, once what's read of it reaches that end (once a turn: toldSeen). */
    fun tellSeen(chat: Chat? = open) {
        chat ?: return
        if (!shown || !isOpen(chat) || !chat.inView || !chat.atEnd) return
        val s = session(chat.hostId, chat.sid)
        val end = s?.ended ?: return
        if (!unseen(s) || chat.offset < (end.size?.toLong() ?: Long.MAX_VALUE)) return
        val key = "${chat.hostId}/${chat.sid}"
        if (toldSeen[key] == end.uuid) return
        val c = conns[chat.hostId]?.takeIf { it.state == "up" } ?: return
        toldSeen[key] = end.uuid.orEmpty()
        c.request(Msg.Seen(session = chat.sid, upto = chat.offset).json()) { r ->
            if (r.optString("op") != Op.SEEN_SET) main.post { if (toldSeen[key] == end.uuid) toldSeen.remove(key) }
        }
    }

    /** A notification for a Bot that opens its chat: what it said, its Markdown formatted (one a Bot, each in place of the last), or one of
     * its asks (tag: its own, taken back once it's answered). On the lock screen, only which Bot wrote or is asking:
     * what it said shows once the phone's unlocked. */
    private fun post(contact: Contact, text: String, tag: String?, asked: Boolean = false, end: Msg.TurnEnd? = null) {
        Settings.load(app)
        if (!Settings.notify.value) return // (Settings → Notifications off)
        if (inFront(contact.hostId, contact.id)) return // (in front of you on a machine of the mesh)
        if (end != null && seenPast(session(contact.hostId, contact.id), end.size?.toLong() ?: Long.MAX_VALUE)) return // (seen
        // already, elsewhere)
        if (!asked && contact.session.bot?.picture != null && contact.pictureKey !in pictures) // (its picture first)
            return picture(contact) { post(contact, text, tag, asked = true, end = end) }
        if (Build.VERSION.SDK_INT >= 33 &&
            app.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED
        ) return
        val intent = Intent(app, MainActivity::class.java).putExtra("host", contact.hostId).putExtra("session", contact.id)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val pending = PendingIntent.getActivity(app, (tag ?: contact.id).hashCode(), intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        val plainly = if (tag != null) Wording.Asks.waiting else Wording.Meta.finished
        val said = NotificationText.of(text, plainly)
        val n = NotificationCompat.Builder(app, MESSAGES)
            .setSmallIcon(R.drawable.ic_baude)
            .setContentTitle(contact.name)
            .setContentText(said.line)
            .setStyle(NotificationCompat.BigTextStyle().bigText(said.whole))
            .setLargeIcon(pictures[contact.pictureKey]?.let { notificationPicture(app, it.asAndroidBitmap()) })
            .setContentIntent(pending)
            .setAutoCancel(true)
            .addExtras(android.os.Bundle().apply { // (the turn's end it's of: what's seen is measured against, withdrawSeen)
                end?.size?.let { putLong(TURN_END, it.toLong()) }
                end?.uuid?.let { putString(TURN_UUID, it) }
            })
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(NotificationCompat.Builder(app, MESSAGES)
                .setSmallIcon(R.drawable.ic_baude)
                .setContentTitle(contact.name)
                .setContentText(plainly)
                .build())
            .build()
        try {
            if (tag != null) NotificationManagerCompat.from(app).notify(tag, ASK_NOTE, n)
            else {
                NotificationManagerCompat.from(app).notify(turnTag(contact.hostId, contact.id), TURN_NOTE, n)
                SeenJob.schedule(app) // (taken back by what its host says, the app ended by Android or not)
            }
        } catch (_: SecurityException) {
        }
    }

    const val MESSAGES = "messages"
    private const val ASK_NOTE = 2 // (an ask's notification: its tag says which)
    const val TURN_NOTE = 3 // (a Bot's turn's notification: its tag says whose, turnTag)
    private const val TURN_END = "dev.baude.android.TURN_END" // (its extras': the turn's end, TurnEnd's size and uuid)
    private const val TURN_UUID = "dev.baude.android.TURN_UUID"
    const val LINKED = "linked"
    private const val BEHIND = 1L shl 20 // (as much of a transcript as a host says in one reply)
    private const val TAIL = 400_000L // (a chat's transcript read from its last this much, the first time)
    private const val NEWEST = 32L shl 10 // (a subagent's: its newest shown at once, the TAIL before it as there's room for it)
    val IMAGE_TYPES = setOf("image/png", "image/jpeg", "image/gif", "image/webp")
}

/** A file you picked to send: its bytes, for what goes in the message itself, or (big) one its chat's host is given. */
class Picked(val name: String, val mime: String, val bytes: ByteArray, val big: BigFile? = null) {
    constructor(name: String, big: BigFile) : this(name, "application/octet-stream", ByteArray(0), big)

    fun base64(): String = Base64.getEncoder().encodeToString(bytes)

    /** Its bytes' SHA-1: the name they're kept on disk by (Queue). */
    val sum: String by lazy { hexSha1(bytes) }
}

/** Files' content blocks as a message carries them: each image, and each PDF (a document); others aren't blocks (a
 * chat's message gives their text; an Inbox reply leaves them out). The chat box's and the Inbox reply's (#468). */
fun fileBlocks(files: List<Picked>): JSONArray = JSONArray().also { blocks ->
    for (f in files) when {
        f.big != null -> {}
        f.mime in Mesh.IMAGE_TYPES -> blocks.put(JSONObject().put("type", "image").put("source", JSONObject()
            .put("type", "base64").put("media_type", f.mime).put("data", f.base64())))
        f.mime == "application/pdf" -> blocks.put(JSONObject().put("type", "document").put("title", f.name)
            .put("source", JSONObject().put("type", "base64").put("media_type", "application/pdf").put("data", f.base64())))
    }
}

fun JSONArray?.list(): List<JSONObject> = if (this == null) emptyList() else (0 until length()).map { getJSONObject(it) }

/** A transcript's lines (claude's JSONL) as a chat shows them, by Baude's rules: what you
 * wrote (reminders a client put before it left out), what the agent said and did, notes (the conversation
 * compacted, a background task ended, a turn stopped), and reverts' marks; and those the side pages note, not shown
 * (use: an Artifact, Sites or Agent call, result: a call's result, task: a background task's end, link: artifacts' links
 * said). cutFirst: it starts partway into a line, which is left out. sidechain: a subagent's own (its records are). */
fun parse(bytes: ByteArray, cutFirst: Boolean = false, sidechain: Boolean = false): List<Line> {
    val out = ArrayList<Line>()
    val from = if (cutFirst) bytes.indexOf(JsonBytes.NL).let { if (it < 0) bytes.size else it + 1 } else 0
    fun ends(uuid: String) = out.add(Line("record", "", uuid)) // (where it ends: a revert to it cuts there)
    TranscriptRows.each(bytes, from, whole = whole@{ o, at ->
        val type = o.optString("type")
        if (type == "last-prompt" && o.optBoolean("rewound")) {
            out.add(Line("rewind", "", if (o.isNull("leafUuid")) null else o.optString("leafUuid")))
            return@whole
        }
        if (type == "cost-state") { // (what claude had spent on it when it last exited: a resume counts on from it)
            out.add(Line("cost", o.optDouble("totalCostUSD", 0.0).toString()))
            return@whole
        }
        val uuid = if (o.isNull("uuid")) null else o.optString("uuid").ifBlank { null }
        val had = out.size
        if (!sidechain) queued(o, type)?.let { out.add(it) } // (a message sent while a turn ran)
        record(o, type, uuid, out, sidechain)
        for (i in had until out.size) out[i].from = at
        if (uuid != null) ends(uuid)
    }, headOnly = { if (it.uuid.isNotBlank()) ends(it.uuid) })
    return out
}

/** A message sent while a turn ran, as Claude Code keeps it (an attachment, queued_command), by its own uuid
 * (source_uuid: what it was sent with, what its sender's kept by); null for any other record. */
private fun queued(o: JSONObject, type: String): Line? {
    if (type != "attachment" || o.optBoolean("isSidechain")) return null
    val a = o.optJSONObject("attachment") ?: return null
    if (a.optString("type") != "queued_command" || a.optBoolean("isMeta") ||
        a.optString("commandMode", "prompt") != "prompt" ||
        a.optJSONObject("origin")?.optString("kind") == "task-notification") return null
    val text = when (val p = a.opt("prompt")) {
        is String -> p
        is JSONArray -> p.list().filter { it.optString("type") == "text" }.joinToString("\n\n") { it.optString("text") }
        else -> ""
    }.let { LEADING_REMINDERS.replace(it, "").trim() }
    if (text.isEmpty()) return null
    return Line("you", text, a.optString("source_uuid").ifBlank { o.optString("uuid") }.ifBlank { null })
}

/** The lines one record shows (none, for most). */
private fun record(o: JSONObject, type: String, uuid: String?, out: MutableList<Line>, sidechain: Boolean) {
    run {
        if (type == "system" && o.optString("subtype") == "compact_boundary") { // (where claude compacted it)
            if (sidechain || !o.optBoolean("isSidechain")) out.add(Line("compact",
                JSONObject().put("meta", o.optJSONObject("compactMetadata") ?: JSONObject()).toString(), uuid))
            return
        }
        if (type != "user" && type != "assistant") return
        if (o.optBoolean("isMeta") || o.optBoolean("turnCompanion") || (o.optBoolean("isSidechain") && !sidechain)) return
        if (o.optBoolean("isCompactSummary")) { // (what it wrote for itself: under its mark)
            val content = o.optJSONObject("message")?.opt("content")
            val first = when (content) {
                is String -> content
                is JSONArray -> content.list().firstOrNull { it.optString("type") == "text" }?.optString("text")
                else -> null
            }.orEmpty()
            out.add(Line("compactsum", first, uuid))
            return
        }
        val msg = o.optJSONObject("message") ?: return
        val msgModel = msg.optString("model").ifBlank { null }
        val blocks = when (val content = msg.opt("content")) {
            is JSONArray -> content.list()
            is String -> listOf(JSONObject().put("type", "text").put("text", content))
            else -> emptyList()
        }
        val typed = ArrayList<String>() // (what you wrote in this record, and the files with it: one message)
        val sent = ArrayList<Sent>()
        for (b in blocks) {
            when (b.optString("type")) {
                "thinking" -> if (type == "assistant") b.optString("thinking").trim().takeIf { it.isNotEmpty() }?.let {
                    out.add(Line("thinking", it, uuid, model = msgModel))
                }
                "text" -> {
                    var t = b.optString("text")
                    if (type == "user") {
                        t = LEADING_REMINDERS.replace(t, "").trim()
                        when {
                            t.startsWith("<task-notification") -> out.add(Line("task", "", uuid, said = taskNote(t)))
                            t.startsWith(STOPPED) -> out.add(Line("stopped", "", uuid))
                            t.contains("<command-name>") -> typed.add(command(t))
                            t.isEmpty() || NOT_TYPED.any { t.startsWith(it) } || isImageScaleNote(t) -> {}
                            else -> typed.add(t)
                        }
                    } else if (t.isNotBlank()) {
                        out.add(Line(if (o.optBoolean("isApiErrorMessage")) "error" else "bot", t.trim(), uuid))
                        val urls = ARTIFACT_URL.findAll(t).map { it.value }.toList()
                        if (urls.isNotEmpty()) out.add(Line("link", "", uuid, said = JSONObject().put("urls", JSONArray(urls))))
                    }
                }
                "image" -> if (type == "user") b.optJSONObject("source")?.takeIf { it.optString("type") == "base64" }?.let {
                    sent.add(Sent("image", "image", it.optString("media_type"), HeldPicture(it.optString("data"))))
                }
                "document" -> if (type == "user") sent.add(Sent("file", b.optString("title").ifBlank { "document.pdf" },
                    "application/pdf", null))
                "tool_use", "server_tool_use" -> if (type == "assistant") {
                    val name = b.optString("name")
                    val call = JSONObject().put("id", b.optString("id")).put("name", name)
                        .put("input", b.optJSONObject("input") ?: JSONObject())
                    out.add(Line("call", "", uuid, said = call))
                    if (isAgent(name) || publishes(name)) out.add(Line("use", "", uuid, said = call))
                }
                "tool_result" -> {
                    if (type == "user") {
                        val said = JSONObject().put("id", b.optString("tool_use_id")).put("is_error", b.optBoolean("is_error"))
                            .put("text", resultText(b.opt("content")))
                        if (blocks.count { it.optString("type") == "tool_result" } == 1)
                            o.optJSONObject("toolUseResult")?.optString("agentId")?.ifBlank { null }?.let { said.put("agent_id", it) }
                        out.add(Line("result", "", uuid, said = said,
                            pictures = (b.opt("content") as? JSONArray).objects().filter { it.optString("type") == "image" }
                                .mapNotNull { it.optJSONObject("source")?.optString("data")?.ifEmpty { null } }.map(::HeldPicture)))
                    }
                }
                else -> {
                    if (type == "assistant" && b.optString("type").endsWith("_tool_result")) out.add(Line("result", "", uuid, said = JSONObject()
                        .put("id", b.optString("tool_use_id")).put("server", true)
                        .put("is_error", b.optJSONObject("content")?.optString("type").orEmpty().endsWith("_error"))
                        .put("text", "")))
                }
            }
        }
        if (type == "user" && (typed.isNotEmpty() || sent.isNotEmpty())) out.add(Line("you", typed.joinToString("\n\n"), uuid, sent))
    }
}

/** A slash command as you typed it ("/name args"), from claude's record of it. */
private fun command(t: String): String {
    val name = Regex("<command-name>(.*?)</command-name>", RegexOption.DOT_MATCHES_ALL).find(t)?.groupValues?.get(1)
    val args = Regex("<command-args>(.*?)</command-args>", RegexOption.DOT_MATCHES_ALL).find(t)?.groupValues?.get(1)
    return listOfNotNull(name?.trim()?.let { if (it.startsWith("/")) it else "/$it" }, args?.trim()?.ifBlank { null })
        .joinToString(" ").ifBlank { t }
}

private val LEADING_REMINDERS = Regex("""\A(?:\s*<system-reminder>.*?</system-reminder>)+\s*""", RegexOption.DOT_MATCHES_ALL)
private const val STOPPED = "[Request interrupted by user"
/** Claude Code's own note on an image it scaled down to show, one a line ("[Image: original 1900x2269, displayed at
 *  1758x2100. Multiply coordinates by 1.08 to map to original image.]"): never said. One only mentioned is kept. */
fun isImageScaleNote(text: String): Boolean {
    val lines = text.lines().map { it.trim() }.filter { it.isNotEmpty() }
    return lines.isNotEmpty() && lines.all { it.startsWith("[Image: original ") && it.endsWith("to map to original image.]") }
}

private val NOT_TYPED = listOf("<system-reminder", "<local-command", "<command-", "Caveat:", "<ci-monitor-event")

fun toolLine(b: JSONObject): String {
    val name = b.optString("name")
    val input = b.optJSONObject("input") ?: JSONObject()
    val what = input.optString("description").ifBlank { input.optString("command") }
        .ifBlank { input.optString("file_path") }.ifBlank { input.optString("url") }.ifBlank { input.optString("pattern") }
    return if (what.isBlank()) toolTitle(name) else "${toolTitle(name)} · ${what.lines().first().take(80)}"
}

/** "Server / Tool" for an MCP server's tool (tool_label), any other as it is. */
fun toolTitle(name: String): String = McpNames.label(name)

fun humanize(id: String) =
    id.replace(Regex("([a-z0-9])([A-Z])"), "$1 $2").replace("_", " ").replace("-", " ").trim().split(Regex("\\s+"))
        .joinToString(" ").lowercase()

private fun JSONArray?.objects(): List<JSONObject> =
    if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }
