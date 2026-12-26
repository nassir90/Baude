package dev.baude.android

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.border
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import kotlinx.coroutines.launch
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import org.json.JSONObject
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale

/** How the home screen lists (Baude's sidebar settings, kept on this phone): grouped by folder or by date, the
 * sections folded, the groups shown (none picked: every one, unless noGroups: none), the host shown (none kept: picked()); the sessions
 * deleted from the list (hidden, as Baude's unhide_remote brings them back); and the groups
 * as this phone has them (Baude's group_names and chat_groups): those made here, and each chat moved to one. */
object HomePrefs {
    val by = mutableStateOf("folder")
    val collapsed = mutableStateListOf<String>()
    val groups = mutableStateListOf<String>()
    val noGroups = mutableStateOf(false) // (every group unchecked: none listed)
    val inboxOpen = mutableStateOf(false) // (the Inbox's Dismissed, folded till it's opened)
    val inboxPictures = mutableStateOf(false) // (the Inbox showing its Pictures, not its asks: BaudeInternal#491)
    val host = mutableStateOf("") // (the host kept: its connection id; "" or "all" from before: none)
    val hostName = mutableStateOf("") // (its name as it was last said, for when it's no longer listed)
    val hidden = androidx.compose.runtime.mutableStateMapOf<String, JSONObject>() // ("host/session": {updated, dead, at} when it was deleted)
    val made = mutableStateListOf<String>()
    val chatGroups = androidx.compose.runtime.mutableStateMapOf<String, String>() // ("host/session": its group here)
    private var ctx: Context? = null

    /** The groups picked among names, none when they're every one (all shown, as Baude's picked() and filtered()). */
    fun pickedOf(names: List<String>): List<String>? = groups.filter { it in names }.let { p -> if (p.toSet().containsAll(names)) null else p.ifEmpty { null } }

    /** groups cleared if they name every group (and No group): all of them, so groups made later are shown too. */
    fun allIfEvery() {
        if (groups.isNotEmpty() && groups.toSet().containsAll(Groups.names() + "")) groups.clear()
    }

    fun load(c: Context) {
        if (ctx != null) return
        ctx = c.applicationContext
        val p = c.getSharedPreferences("home", Context.MODE_PRIVATE)
        by.value = p.getString("by", "folder").let { if (it == "date") "updated" else it } ?: "folder" // ("date", from
        // before: by when they were last used)
        collapsed.addAll(p.getStringSet("collapsed", setOf("archived")).orEmpty())
        groups.addAll(p.getStringSet("groups", emptySet()).orEmpty())
        noGroups.value = groups.isEmpty() && p.getBoolean("no_groups", false)
        inboxOpen.value = p.getBoolean("inbox_dismissed_open", false)
        inboxPictures.value = p.getBoolean("inbox_pictures", false)
        host.value = p.getString("host", "") ?: ""
        hostName.value = p.getString("host_name", "") ?: ""
        val gone = JSONObject(p.getString("hidden", "{}") ?: "{}")
        for (k in gone.keys()) gone.optJSONObject(k)?.let { hidden[k] = it }
        made.addAll(p.getStringSet("made", emptySet()).orEmpty())
        val moved = org.json.JSONObject(p.getString("chat_groups", "{}") ?: "{}")
        for (k in moved.keys()) chatGroups[k] = moved.optString(k)
    }

    fun save() {
        ctx?.getSharedPreferences("home", Context.MODE_PRIVATE)?.edit()?.putString("by", by.value)
            ?.putStringSet("collapsed", collapsed.toSet())?.putStringSet("groups", groups.toSet())?.putBoolean("no_groups", noGroups.value)
            ?.putBoolean("inbox_dismissed_open", inboxOpen.value)?.putBoolean("inbox_pictures", inboxPictures.value)
            ?.putString("host", host.value)?.putString("host_name", hostName.value)
            ?.putString("hidden", JSONObject(hidden.toMap()).toString())?.putStringSet("made", made.toSet())
            ?.putString("chat_groups", org.json.JSONObject(chatGroups.toMap()).toString())?.apply()
    }

    /** The host picked, by its connection id, and its name. */
    fun pick(id: String) {
        host.value = id
        hostName.value = Mesh.label(id)
        save()
    }

    /** A session deleted from the list (Baude's hide): kept off it till it's used since, or its host's back. */
    fun hide(hostId: String, s: Msg.Session, dead: Boolean) {
        hidden["$hostId/${s.id.orEmpty()}"] = JSONObject().put("updated", s.updated ?: 0).put("dead", dead)
            .put("at", System.currentTimeMillis())
        save()
    }

    /** Sessions shown again (Baude's unhide_remote): one used since it was hidden, at a turn, or whose host is back. */
    fun unhide() {
        var changed = false
        for (k in hidden.keys.toList()) {
            val h = k.substringBefore("/")
            val s = Mesh.sessions[h]?.firstOrNull { it.id == k.substringAfter("/") } ?: continue
            val o = hidden[k] ?: continue
            if ((s.updated ?: 0).toDouble() > o.optDouble("updated", 0.0) + 1 || s.state in listOf("working", "waiting") ||
                o.optBoolean("dead") && Mesh.conn(h)?.state == "up") {
                hidden.remove(k)
                changed = true
            }
        }
        if (changed) save()
    }

    /** The folder a new session on a host starts in, as last given (Baude's remote_folders). */
    fun folder(c: Context, hostId: String): String? =
        c.getSharedPreferences("home", Context.MODE_PRIVATE).getString("folder:$hostId", null)

    fun setFolder(c: Context, hostId: String, folder: String) {
        c.getSharedPreferences("home", Context.MODE_PRIVATE).edit().putString("folder:$hostId", folder).apply()
    }
}

/** A row of the home screen: a session on a host, nested depth deep under the one that forked or started it. */
data class Item(val hostId: String, val s: Msg.Session, val depth: Int, val greyed: Boolean = false) { // (greyed:
    // archived, listed where it was as the chat last open is it or under it, BaudeInternal#406)
    val id: String get() = s.id.orEmpty()
    val bot: Msg.BotListing? get() = s.bot
}

/** A section: a folder, a day, the Bots (no header) or the archived ones. */
data class Section(val key: String, val label: String, val hostId: String?, val folder: String?, val rows: List<Item>,
                   val full: String = label)

/** The group a session's in, as Baude's chat_group has it from a host: Desktop for a Claude Desktop chat; else its
 * group, unless it's the host's own. */
fun groupOf(hostId: String, s: Msg.Session): String {
    HomePrefs.chatGroups["$hostId/${s.id.orEmpty()}"]?.let { return it } // (moved here: this phone's say)
    if (s.desktop == true) return Wording.Sidebar.desktopGroup
    val g = s.group.orEmpty()
    return if (g == Mesh.conn(hostId)?.info?.let { it.group.orEmpty() }) "" else g
}

/** The host whose chats are listed and a new session's made on: the one kept, else your first (Baude's shown_host),
 * none with no host. */
fun picked(): String? = HomePrefs.host.value.takeIf { it != "" && it != "all" } ?: Mesh.hosts.firstOrNull()?.id

/** The host's deactivated (Deactivate): not reached, its chats as last seen. */
fun off(id: String): Boolean = id in Mesh.deactivated

/** The host's gone: it has no connection that's up or being made (and isn't switched off), and hasn't for a while
 * (Mesh.reach: one only away a moment is listed as it was). */
fun dead(id: String): Boolean = !off(id) && Mesh.conn(id)?.state.let { it != "up" && it != "connecting" } && Mesh.reach(id) == "gone"

/** What's said over a host's chats while it isn't reached (Baude's host_state), or null while it is. */
fun hostState(id: String?): String? {
    if (id == null) return null
    val host = Mesh.label(id)
    if (off(id)) return Wording.Hosts.deactivated(host = host)
    val conn = Mesh.conn(id)
    if (id == picked() && Mesh.hosts.none { it.id == id } && id !in Mesh.sessions.keys && conn == null) // (the name's the one picked)
        return Wording.Hosts.looking(host = HomePrefs.hostName.value.ifBlank { id })
    return when (conn?.state) {
        "up" -> null
        "connecting" -> Wording.Hosts.looking(host = host)
        else -> conn?.why?.let { Wording.Hosts.downBecause(host = host, why = it) }
            ?: if (Mesh.key.value == null) Wording.Hosts.downBecause(host = host, why = Wording.PhoneKeys.noKeyYet)
            else Wording.Hosts.down(host = host)
    }
}

/** The group a new session on host h is put in (Baude's new_group): the one group picked, else the one the host's
 * chats listed are all in, else none. */
fun newGroup(h: String): String {
    if (HomePrefs.groups.size == 1) return HomePrefs.groups[0]
    return sections("").flatMap { it.rows }.filter { it.depth == 0 && it.hostId == h }.map { groupOf(it.hostId, it.s) }
        .distinct().singleOrNull().orEmpty()
}

private fun said(s: Msg.Session) = (s.said ?: s.updated)?.toDouble() ?: 0.0

/** A folder as the sidebar says it: home as ~. */
fun shortPath(hostId: String, cwd: String): String {
    val home = Mesh.conn(hostId)?.info?.home.orEmpty()
    return if (home.isNotEmpty() && (cwd == home || cwd.startsWith("$home/"))) "~" + cwd.removePrefix(home) else cwd
}

/** A chat as the list's worked out: what's asked of it again and again found once, and where it's going. */
private class Row(val host: String, val s: Msg.Session) {
    val key = "$host/${s.id.orEmpty()}"
    val said = said(s)
    var agent: Row? = null // (the one that started it, on its host or another)
    var listed = false
    var pulled = false // (listed only as its agent is)
    var kept = false
    var greyed = false
    var archived = false
    var placed = false
    val under = ArrayList<Row>(0)
}

/** Every host's chats, each once whatever its host says (two rows with one key would end the app). */
private fun rows() = Mesh.sessions.flatMap { (h, list) -> list.map { Row(h, it) }.distinctBy { it.key } }

/** Chats by id, and by cli_id where that's no chat's id: on a host, and wherever. */
private class ById(rows: List<Row>) {
    private val hosts = HashMap<String, HashMap<String, Row>>()
    private val all = HashMap<String, Row>()

    init {
        for (r in rows) r.s.cliId?.ifBlank { null }?.let { on(r.host)[it] = r; all.putIfAbsent(it, r) }
        for (r in rows) r.s.id?.ifBlank { null }?.let { on(r.host)[it] = r; all[it] = r }
    }

    private fun on(host: String) = hosts.getOrPut(host) { HashMap() }
    fun on(host: String, id: String): Row? = hosts[host]?.get(id)
    fun anywhere(id: String): Row? = all[id]
}

/** The chats ("host/id") an agent on another host started (spawned_by: a session of another host, none of their own
 * host's; archived, hidden here and those of a gone host too), and those such a chat started in turn there: each is
 * listed only under the agent that started it, never among its own host's chats (Baude's started_elsewhere;
 * schema/ui/Sidebar.region.json). One whose agent is nowhere (deleted, say) is its host's. */
fun startedElsewhere(): Set<String> = rows().let { startedElsewhere(it, ById(it)) }

private fun startedElsewhere(rows: List<Row>, byId: ById): Set<String> {
    fun far(r: Row, seen: Set<String>): Boolean {
        val p = r.s.spawnedBy?.ifBlank { null } ?: return false
        val up = byId.on(r.host, p) ?: return byId.anywhere(p) != null
        return up !== r && up.s.id.orEmpty() !in seen && far(up, seen + r.s.id.orEmpty()) // (a loop of them: its host's own)
    }
    return rows.filter { far(it, emptySet()) }.mapTo(HashSet()) { it.key }
}

/** The sections, as Baude's sidebar makes them (groups()): the Bots first (by folder), then the Desktop group's chats
 * (Claude Desktop's), then each folder by its newest chat, or each day; a chat nested under the one that forked or started it; archived ones last. query: what's
 * searched for (title, folder, host, Bot's name). It's worked out each time Home's drawn, of every chat there is: each
 * is gone over a few times at most, and only those an agent started more. */
fun sections(query: String): List<Section> {
    val q = query.trim()
    HomePrefs.unhide()
    val pick = picked()
    val groups = HomePrefs.groups.toSet()
    // (as Baude's sidebar lists them: each host's sessions that pass the host picked and the groups shown; a chat an
    // agent started, on another host or in another group, pulled in to go under it if that's listed (one an agent on
    // another host started: only so); then the search)
    val every = rows()
    val ids = ById(every)
    val far = startedElsewhere(every, ids) // (only ever under the agent on another host that started it)
    val everywhere = every.filter { it.s.draft != true && it.key !in HomePrefs.hidden }
    val byId = if (everywhere.size == every.size) ids else ById(everywhere)
    for (r in everywhere) {
        r.agent = r.s.spawnedBy?.ifBlank { null }?.let { byId.on(r.host, it) ?: byId.anywhere(it) }?.takeIf { it !== r }
        r.listed = r.host == pick && (if (groups.isEmpty()) !HomePrefs.noGroups.value else groupOf(r.host, r.s) in groups) && r.key !in far
    }
    val started = everywhere.filter { it.agent != null }
    /** Each a chat started by an agent, for which that's so, told so; again while there are more (its own in turn). */
    fun spread(so: (Row) -> Boolean, tell: (Row) -> Unit) {
        do { val more = started.filter(so); more.forEach(tell) } while (more.isNotEmpty())
    }
    spread({ !it.listed && it.agent!!.listed }) { it.listed = true; it.pulled = true }
    val hosts = if (q.isEmpty()) emptySet() else Mesh.sessions.keys.filterTo(HashSet()) { Mesh.label(it).contains(q, ignoreCase = true) }
    for (r in everywhere) r.kept = r.listed && (q.isEmpty() || r.host in hosts ||
        listOf(r.s.title, r.s.cwd, r.s.bot?.name).any { it != null && it.contains(q, ignoreCase = true) })
    // (one pulled in whose agent isn't listed after all (not found by the search, say): nor is it)
    spread({ it.kept && it.pulled && !it.agent!!.kept }) { it.kept = false }
    // (archived chats — including a Bot's archived subchats and forks — go in the archived section, along with any
    // subchats spawned by an archived session, as Baude's sidebar has them)
    // (the chat last open, archived, and those up its spawned_by chain that are too: where they'd be, greyed, till
    // another's opened, as Baude's open_archived)
    Mesh.lastOpen?.let { (h, sid) ->
        val up = LinkedHashSet<Row>()
        var at = byId.on(h, sid)
        while (at != null && up.add(at)) at = at.agent
        if (up.any { it.key == "$h/$sid" && it.s.archived == true }) up.forEach { it.greyed = it.s.archived == true }
    }
    for (r in everywhere) r.archived = r.kept && r.s.archived == true && !r.greyed && metaMark(r.host, r.s.id.orEmpty()) == null
    spread({ it.kept && !it.archived && !it.greyed && it.agent!!.archived }) { it.archived = true }
    // (nested under the one it forked from, on its host, or the agent that started it, wherever that is, if that's
    // in the same bucket; in its own place otherwise)
    fun tree(archived: Boolean): List<Item> {
        val bucket = everywhere.filter { it.kept && it.archived == archived }
        fun Row.here(of: Row) = this !== of && kept && this.archived == archived
        val top = bucket.filter { r ->
            val parent = r.s.forkFrom?.ifBlank { null }?.let { byId.on(r.host, it) }?.takeIf { it.here(r) } ?: r.agent?.takeIf { it.here(r) }
            parent?.under?.add(r)
            parent == null
        }
        val into = ArrayList<Item>(bucket.size)
        fun flat(r: Row, depth: Int) {
            if (r.placed) return // (a loop of parents: each once)
            r.placed = true
            into.add(Item(r.host, r.s, depth, r.greyed))
            for (c in r.under.sortedByDescending { it.said }) flat(c, depth + 1)
        }
        for (r in top.sortedByDescending { it.said }) flat(r, 0)
        for (r in bucket) flat(r, 0) // (in a loop of parents: in its own place)
        return into
    }
    val live = tree(archived = false)
    val archived = tree(archived = true)
    val out = ArrayList<Section>()
    fun runs(items: List<Item>): List<List<Item>> { // (each top-level row with its subtree)
        val r = ArrayList<MutableList<Item>>()
        for (i in items) if (i.depth == 0 || r.isEmpty()) r.add(mutableListOf(i)) else r.last().add(i)
        return r
    }
    // (the Desktop group's chats, Claude Desktop's: apart, first after the Bots, by folder or by day alike)
    val (desktop, rest) = runs(live).partition { groupOf(it[0].hostId, it[0].s) == Wording.Sidebar.desktopGroup }
    val desktopSection = if (desktop.isEmpty()) null
        else Section("desktop", Wording.Sidebar.desktopGroup, null, null, desktop.sortedByDescending { said(it[0].s) }.flatten())
    desktopSection?.let { out.add(it) }
    if (HomePrefs.by.value != "folder") {
        val today = LocalDate.now()
        // (Created: by the day the top one of each was made, the newest made first; Updated: by when it was last used)
        fun day(run: List<Item>) = if (HomePrefs.by.value == "created") run[0].s.created?.toDouble() ?: said(run[0].s) else said(run[0].s)
        val days = rest.sortedByDescending { day(it) }.groupBy { run -> daysAgo(day(run), today) }
        for ((n, group) in days.toSortedMap()) {
            out.add(Section(if (n == 7L) "date:older" else "date:$n", dayLabel(n, today), null, null, group.flatten()))
        }
    } else {
        val (bots, chats) = rest.partition { it[0].bot != null }
        if (bots.isNotEmpty()) out.add(0, Section("bots", Wording.Common.bots, null, null, bots.sortedByDescending { said(it[0].s) }.flatten()))
        val folders = chats.groupBy { it[0].hostId to it[0].s.cwd.orEmpty() }
        for ((key, group) in folders.entries.sortedByDescending { e -> e.value.maxOf { said(it[0].s) } }) {
            val (hostId, cwd) = key
            val name = if (cwd.isEmpty()) Wording.Sidebar.unknownFolder else shortPath(hostId, cwd).trimEnd('/').substringAfterLast('/')
                .ifBlank { "/" }
            out.add(Section("remote:$hostId:$cwd", Wording.Sidebar.folderOnHost(folder = name, host = Mesh.label(hostId)),
                hostId, cwd, group.flatten(),
                full = Wording.Sidebar.folderOnHost(folder = shortPath(hostId, cwd), host = Mesh.label(hostId))))
        }
    }
    if (archived.isNotEmpty()) out.add(Section("archived", Wording.Sidebar.archived, null, null, archived))
    return out
}

/** The home screen: Baude's whole sidebar. New session (on the host picked beside it), the Inbox, search, the sessions of every
 * host (or one) grouped as Baude groups them: Bots first, each folder, archived folded; ⋮ to group by day and pick
 * groups. */
@Composable
fun Home(open: (String, String) -> Unit, feedback: () -> Unit, phone: () -> Unit = {},
         settings: () -> Unit = {}, mesh: () -> Unit = {}, changelog: () -> Unit = {}, fixes: () -> Unit = {},
         tool: (String, String) -> Unit = { _, _ -> }, subscriptions: () -> Unit = {}, inbox: () -> Unit = {},
         meta: () -> Unit = {}, shared: () -> Unit = {}, note: @Composable () -> Unit = {}) {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(Unit) { HomePrefs.load(ctx) }
    Mesh.tick.value // (a host's state changed: drawn again)
    var query by rememberSaveable { mutableStateOf("") }
    var adding by remember { mutableStateOf(false) }
    var foldering by remember { mutableStateOf<String?>(null) } // (the host a new chat's folder is asked for on)
    val snack = remember { SnackbarHostState() }
    // New session, a folder's + and Open folder…: a new chat on host h (none: the one picked), a draft till it's written
    // in, opened at once (Baude's new_chat, start_in_folder): in folder, kept as the host's last; else in the one last
    // given there
    fun newSession(h: String? = picked(), folder: String? = null) {
        val at = h ?: return
        hostState(at)?.let { toast(it); return }
        if (folder == null && HomePrefs.folder(ctx, at) == null && Levels.held(at)) { foldering = at; return } // (its home's
        val group = newGroup(at)                                                                   // not for a held agent)
        val cwd = folder?.trim()?.ifBlank { "~" } ?: HomePrefs.folder(ctx, at) ?: "~"
        val msg = Msg.Start(prompt = "", cwd = cwd, mode = Levels.mode(at), group = group).json().put("draft", true)
        Mesh.ask(at, msg) { r ->
            val id = Msg.Started.from(r).session?.id
            if (r.optString("op") == Op.STARTED && id != null) {
                if (folder != null) HomePrefs.setFolder(ctx, at, cwd)
                Groups.putIn(group)
                open(at, id)
            } else toast(Wording.NewSession.hostRefused(host = Mesh.label(at),
                why = Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotBrowser.hostSaidNo }))
        }
    }
    val skin = sceneSkin
    val over = skin != null
    Box(Modifier.fillMaxSize().background(if (over) androidx.compose.ui.graphics.Color.Transparent else c.frame).sceneTouches()) {
    CompositionLocalProvider(LocalOverScene provides over) {
    Column(Modifier.fillMaxSize()) {
        Bar("Baude", left = true, start = { HealthLight() }, end = {
            IconButton(Adwaita.Phone, Wording.ThisPhone.title, onClick = phone) // (its own agents: PhoneScreen)
            HomeMenu(settings, changelog, mesh, feedback, fixes, tool, subscriptions)
        })
        note()
        // (the top: over a theme's scene it scrolls with the list, under the stage (open ground where the scene's
        // tree and presents show), so the cards ride up over the scene; else it stays put over the list)
        val top = @Composable {
        if (Mesh.hosts.isEmpty()) GreyBanner(Wording.Sidebar.addAHost, onClick = { adding = true })
        // the top: New session and the host it's on, the Inbox, then the search and ⋮ (Baude's sidebar's top box)
        OnPanel(skin, "search") {
        Column(Modifier.padding(start = 8.dp, end = 8.dp, top = 8.dp, bottom = 4.dp)
            .then(if (skin != null) Modifier.panel(skin, "search").padding(6.dp) else Modifier), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                SidebarAction(Adwaita.DocumentNew, Wording.Sidebar.newSession, Modifier.weight(1f)) { newSession() }
                HostPick()
            }
            InboxRow(inbox) // (right over the search: what's waiting on you, Inbox.kt)
            SidebarAction(Adwaita.Meta, Wording.MetaSettings.title, Modifier.fillMaxWidth()) { MetaShell.toggle() } // (its shell, as the wrench: dragged up, Meta in full) // (Meta, under the
            // Inbox, opened full screen: BaudeInternal#428)
            SidebarAction(Adwaita.TextXGeneric, Wording.SharedDocs.title, Modifier.fillMaxWidth()) { shared() } // (the
            // Shared docs, a notebook of their own, under Meta: BaudeInternal#448)
            Row(Modifier.padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                SearchField(query, { query = it }, Wording.Sidebar.search, Modifier.weight(1f))
                ViewMenu(snack)
            }
            // (what's typed looked for in every chat's words too, a tap away: BaudeInternal#629)
            if (query.isNotBlank()) SidebarAction(Adwaita.SystemSearch, Wording.TranscriptSearch.inWords(query = query.trim()),
                Modifier.fillMaxWidth()) { Panes.goMain(listOf("search", query.trim())) }
        }
        }
        val said = hostState(picked())
        val away = picked()?.let { !off(it) && Mesh.reach(it) == "away" } == true && said != null
        AnimatedVisibility(said != null, enter = expandVertically()) { if (away) Away() else HostBanner(said.orEmpty()) }
        }
        if (!over) Column { top() }
        val all = sections(query)
        val update = Update.state.value != ""
        // (kept while the app runs: a chat opened and closed again finds the list where it was: BaudeInternal#647)
        val listState = HomeScroll.list
        LaunchedEffect(over) { // (the stage come: shown, not scrolled past; only when it comes, not each time Home does)
            if (over && !HomeScroll.over) listState.scrollToItem(0)
            HomeScroll.over = over
        }
        val first = all.firstOrNull()?.run { "$key/${rows.firstOrNull()?.run { "$hostId/$id" }}" }
        SideEffect { // (at its top, it stays there as another comes first, while a chat was open over it too: a lazy
            // list keeps to the row it had first, the one just written to out of sight above it)
            if (HomeScroll.first != first && !listState.canScrollBackward) listState.requestScrollToItem(0)
            HomeScroll.first = first
        }
        if (all.isEmpty() && !over) {
            Spacer(Modifier.weight(1f))
        } else LazyColumn(Modifier.fillMaxWidth().weight(1f)
            .then(if (update) Modifier else Modifier.navigationBarsPadding())
            .padding(horizontal = Gap.inside), state = listState) {
            if (over) {
                item(key = "stage") { Spacer(Modifier.fillMaxWidth().height(ThemeScene.stage())) }
                item(key = "top") { Column(Modifier.bleed(Gap.inside)) { top() } }
            }
            for (sec in all) {
                val folded = query.isBlank() && sec.key in HomePrefs.collapsed
                if (sec.key != "bots") item(key = "h:" + sec.key) {
                    Header(sec, folded, plus = sec.hostId?.takeIf { Mesh.conn(it)?.state == "up" }?.let { h ->
                        { newSession(h, sec.folder) } }) {
                        if (sec.key in HomePrefs.collapsed) HomePrefs.collapsed.remove(sec.key) else HomePrefs.collapsed.add(sec.key)
                        HomePrefs.save()
                    }
                }
                if (folded) continue
                val rows = sec.rows
                val through = through(rows.map { it.depth })
                val isBot = { item: Item -> item.bot != null && item.depth == 0 && !dead(item.hostId) }
                var top: Item? = null
                val underBot = rows.map { if (it.depth == 0) top = it; top?.let(isBot) == true }
                // (over a scene: each chat a card, its sub-chats down it; the card's first row starts it)
                val starts = if (skin == null) null else IntArray(rows.size).also { a ->
                    var at = 0; rows.forEachIndexed { k, r -> if (r.depth == 0) at = k; a[k] = at } }
                // (searching: a chat found is on the card its family's on unfiltered)
                val whole = if (skin != null && query.isNotBlank()) wholeCardKinds(skin) else null
                itemsIndexed(rows, key = { _, it -> sec.key + "/" + it.hostId + "/" + it.id }) { i, item ->
                    val kids = rows.getOrNull(i + 1)?.let { it.depth > item.depth } == true
                    CompositionLocalProvider(LocalOpenChat provides open, LocalSearched provides query.trim()) {
                        if (skin != null && starts != null) {
                            val first = starts[i] == i
                            val last = rows.getOrNull(i + 1)?.let { starts[i + 1] != starts[i] } ?: true
                            val head = rows[starts[i]]
                            val kidsOf = (starts[i] + 1 until rows.size).takeWhile { starts[it] == starts[i] }.count()
                            val group = isBot(head) || kidsOf > 0
                            val drawn = skin.cardFor(head.id, kidsOf, isBot(head))
                            val kind = whole?.get(head.id) ?: drawn
                            val paper = skin.paperOf(kind)
                            val stamp = kind == "postcard"
                            val stub = kind == "ticket"
                            Box(Modifier.fillMaxWidth().padding(horizontal = 6.dp).padding(top = if (first) (if (group) 10.dp else 6.dp) else 0.dp)
                                .cardPiece(skin, kind, first, last, head.id.hashCode(), tint = skin.tintOf(head.id))
                                .padding(start = if (kind == "tag") 22.dp else if (kind == "letter") 14.dp else if (kind == "blob") 10.dp else 6.dp, end = if (kind.startsWith("bot:")) 64.dp else if (stamp) 42.dp else if (stub) 38.dp else 4.dp,
                                    top = if (first) (if (group) 8.dp else 1.dp) else 0.dp,
                                    bottom = if (last) (if (group) 8.dp else 1.dp) else 0.dp)) {
                                OnPaper(paper.ink, paper.paper) {
                                    if (isBot(item)) BotRow(item, kids) { open(item.hostId, item.id) }
                                    else SessionRow(item, through[i], underBot[i]) { open(item.hostId, item.id) }
                                }
                            }
                        }
                        else if (isBot(item)) BotRow(item, kids) { open(item.hostId, item.id) }
                        else SessionRow(item, through[i], underBot[i]) { open(item.hostId, item.id) }
                    }
                }
            }
        }
        if (update) UpdateBar()
    }
    }
    // (each host keeping a restart of its daemon: a snackbar, as Baude toasts it)
    val restarts = Mesh.known().mapNotNull { (id, _, up) -> Mesh.conn(id)?.info?.restart?.takeIf { up }?.let { id to it } }
    RestartSnackbar(restarts, Modifier.align(Alignment.BottomCenter).navigationBarsPadding(), open, tool)
    SnackbarHost(snack, Modifier.align(Alignment.BottomCenter).navigationBarsPadding())
    }
    if (adding) AddHost(done = { adding = false })
    foldering?.let { h -> StartFolder(h, done = { foldering = null }) { newSession(h, it) } }
}

/** What's said over the chats of a host that isn't reached: a placeholder in the rule's
 * outline. */
@Composable
private fun HostBanner(text: String) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp).adwCard(c)) {
        Text(text, style = Type.body, color = c.dim, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(12.dp))
    }
}

/** At the foot, under a rule from the chats (Baude's UpdateBar): Update, while a newer build's ready or waiting to be
 * downloaded (Update.kt), how much of it's come while it's downloading; tapped, installed. A newer build that can't be
 * installed over this one: why, instead. */
@Composable
private fun UpdateBar() {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    Column(Modifier.fillMaxWidth().navigationBarsPadding()) {
        HorizontalDivider(color = c.rule)
        if (Update.state.value == "downloading")
            androidx.compose.material3.LinearProgressIndicator({ Update.progress.value }, Modifier.fillMaxWidth(),
                color = c.accentBg, trackColor = c.rule)
        if (Update.state.value == "wrong") // (a newer build that can't be installed over this one: why)
            Text(Update.why.value, style = Type.caption, color = c.dim,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 11.dp))
        else Text(Wording.UpdateBar.update, style = Type.body, color = c.fg, modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp)
            .clip(RoundedCornerShape(6.dp)).clickable { Update.install(ctx) }.padding(horizontal = 10.dp, vertical = 7.dp))
    }
}

/** Which hosts' pending restarts have had their snackbar: each once, till it's gone;
 * held, those a See Thread holds (said till it's dismissed, which lets go of that pause); showing, the one shown. */
internal object RestartSnack {
    val toasted = mutableStateListOf<String>()
    val held = mutableStateListOf<String>()
    var showing by mutableStateOf<String?>(null)
}

/** Each host's pending daemon restart (restarts; named when there's more than one), a snackbar at a time (Baude's
 * toast): what it waits for, kept up as it changes, with Details: what it waits for (RestartBlockers; See Thread on
 * one: its chat, open(host, session), or its terminal, tool("terminal", host)). Each is shown once and goes as a
 * snackbar does (RESTART_SNACK_MS, or dismissed); the restart goes on, as it was. A See Thread holds the restart: the
 * snackbar back, "Daemon restart paused", till it's dismissed (the pause let go of) or Details is tapped again. */
@Composable
private fun RestartSnackbar(restarts: List<Pair<String, Msg.RestartState>>, modifier: Modifier,
                            open: (String, String) -> Unit, tool: (String, String) -> Unit) {
    val c = LocalBaude.current
    val s = RestartSnack
    var blockers by remember { mutableStateOf<String?>(null) } // (the host whose restart's waits are shown)
    val ids = restarts.map { it.first }
    LaunchedEffect(ids, s.showing) { // (gone ones forgotten; none shown: a held one, else one not shown yet)
        s.toasted.retainAll(ids)
        s.held.retainAll(ids)
        if (s.showing != null && s.showing !in ids) s.showing = null
        if (s.showing == null) s.showing = s.held.firstOrNull() ?: ids.firstOrNull { it !in s.toasted }?.also { s.toasted.add(it) }
    }
    val id = s.showing
    val r = restarts.firstOrNull { it.first == id }?.second
    LaunchedEffect(id, id in s.held) {
        if (id != null && id !in s.held) {
            kotlinx.coroutines.delay(RESTART_SNACK_MS)
            if (s.showing == id) s.showing = null
        }
    }
    if (id != null && r != null) {
        val said = if (r.paused == true) Wording.Hosts.restartPaused else Wording.Hosts.restartWaiting(n = r.blockers.orEmpty().size)
        androidx.compose.material3.Snackbar(modifier.padding(12.dp),
            action = {
                androidx.compose.material3.TextButton({ s.showing = null; s.held.remove(id); blockers = id }) {
                    Text(Wording.Hosts.restartDetails)
                }
            },
            dismissAction = {
                IconButton(Adwaita.WindowClose, Wording.Common.close, tint = androidx.compose.material3.SnackbarDefaults.dismissActionContentColor) {
                    s.showing = null
                    if (s.held.remove(id) && Mesh.conn(id)?.info?.restart != null) // (a See Thread's pause: let go of)
                        Mesh.conn(id)?.request(Msg.Restart(`do` = "free").json()) {}
                }
            }) {
            Text(if (restarts.size > 1) Wording.Hosts.restartOn(host = Mesh.label(id), said = said) else said)
        }
    }
    blockers?.let { h ->
        RestartBlockers(h, done = { blockers = null }) { seeBlocker(h, it, open, tool) }
    }
}

/** How long a pending restart's snackbar stays. */
private const val RESTART_SNACK_MS = 10_000L

/** A host's restart, as it says itself (restartOf, the desktop's same dialog): the version waiting, what a restart
 * waits for or one forced would stop (each chat running a command, each task's run, each agent run there for a chat
 * elsewhere, each terminal there), and how many chats' turns it cuts short. A pending restart's held while it's shown (restart pause: every app says it's paused), and again once its connection's back. Restart: it restarts
 * once nothing's running; Force Restart: now, what's running stopped. Closed, or gone from the screen otherwise, the
 * pause is let go of (restart free, only while it's still pending: never a restart of its own). See Thread on a row:
 * see(it), the restart held meanwhile (its snackbar says it's paused; Details, this again). */
@Composable
fun RestartBlockers(hostId: String, done: () -> Unit,
                    see: ((Msg.RestartBlocker) -> Unit)? = null) {
    val c = LocalBaude.current
    Mesh.tick.value
    val conn = Mesh.conn(hostId)
    val up = conn?.state == "up"
    var held by remember(hostId) { mutableStateOf(true) } // (false once it's answered, or left to look at a row)
    val pending = conn?.info?.restart != null
    LaunchedEffect(hostId, up, pending) { if (up && pending) conn?.request(Msg.Restart(`do` = "pause").json()) {} }
    androidx.compose.runtime.DisposableEffect(hostId) {
        // (its connection gone, its pause is too: "free" kept till it's back would restart it once more)
        onDispose {
            Mesh.conn(hostId)?.let { if (held && it.state == "up" && it.info?.restart != null) it.request(Msg.Restart(`do` = "free").json()) {} }
        }
    }
    val host = Mesh.label(hostId)
    val said = restartSaid(restartOf(hostId), conn?.info?.restart, host, up)
    fun answer(now: Boolean) {
        held = false
        Mesh.ask(hostId, Msg.Restart(`do` = if (now) "now" else "free").json()) { r ->
            // (now: it stops at once, so its connection may go before its answer's through)
            val e = if (r.optString("op") == Op.ERROR) Msg.Error.from(r) else null
            if (e != null && !(now && e.error == Connection.WENT)) toast(Wording.Hosts.restartFailed(why = e.said.orEmpty()))
        }
        done()
    }
    AlertDialog(onDismissRequest = { done() }, // (gone from the screen: let go of, above)
        title = { Text(Wording.Hosts.restartHeading(host = host)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                for (line in said.lines) Text(line, style = Type.body, color = c.dim, modifier = Modifier.padding(bottom = 8.dp))
                if (said.rows?.isEmpty() == true) Text(Wording.Hosts.restartNothing, style = Type.body, color = c.dim)
                for (b in said.rows.orEmpty()) Row(Modifier.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    val source = blockerConn(hostId, b)
                    val s = b.session?.let { id -> source?.let { Mesh.session(it, id) } }
                    val bot = when {
                        source == null -> null
                        s?.bot != null -> Contact(source, s)
                        s?.botOf?.id != null -> {
                            val h = s.botOf.host?.ifBlank { null } ?: source
                            Mesh.session(h, s.botOf.id!!)?.takeIf { it.bot != null }?.let { Contact(h, it) }
                        }
                        else -> null
                    }
                    LaunchedEffect(bot?.pictureKey) { bot?.let { Mesh.picture(it) } }
                    if (bot != null) Avatar(bot.name, Mesh.pictures[bot.pictureKey], size = 20.dp.icon)
                    else Icon(when {
                        b.waiting == true -> Adwaita.Waiting // (a task's run waiting for input: as its Tasks page draws it)
                        else -> when (b.kind) {
                        "task" -> Adwaita.MediaPlaybackStart
                        "agent" -> Adwaita.EmblemSystem
                        "terminal" -> Adwaita.InputKeyboard
                        else -> Adwaita.UtilitiesTerminal
                        }
                    }, null, tint = if (b.waiting == true) c.warning else c.fg, modifier = Modifier.size(16.dp.icon))
                    Text(blockerTitle(hostId, b), style = Type.body, color = c.fg, maxLines = 1,
                        overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                    if (see != null && source != null && (!b.session.isNullOrEmpty() || !b.terminal.isNullOrEmpty()))
                        Button(Wording.Hosts.seeThread) { held = false; done(); see(b) }
                }
            }
        },
        confirmButton = {
            if (said.can) Button(Wording.SharedSettings.restart, suggested = true) { answer(false) }
            else Button(Wording.Common.close) { done() }
        },
        dismissButton = { if (said.can) Button(Wording.Hosts.forceRestart, destructive = true) { answer(true) } }, containerColor = c.dialog)
}

/** How many days before today the time at (seconds) is, in local time, 7 for a week or more: the sidebar's day groups,
 * as home and the Inbox's Dismissed have them. */
internal fun daysAgo(at: Double, today: LocalDate = LocalDate.now()): Long {
    val d = Instant.ofEpochMilli((at * 1000).toLong()).atZone(ZoneId.systemDefault()).toLocalDate()
    return ChronoUnit.DAYS.between(d, today).coerceAtLeast(0).let { if (it >= 7) 7L else it }
}

/** A day group's heading: Today, Yesterday, "Oct 20", Older. */
internal fun dayLabel(n: Long, today: LocalDate = LocalDate.now()): String = when (n) {
    0L -> Wording.Sidebar.today
    1L -> Wording.Sidebar.yesterday
    7L -> Wording.Sidebar.older
    else -> today.minusDays(n).format(DateTimeFormatter.ofPattern("MMM d", Locale.ENGLISH))
}

/** A section's header (Baude's header_row): its name (.sidebar-folder), the arrow to fold it, + for a new session
 * there. */
@Composable
private fun Header(sec: Section, folded: Boolean, plus: (() -> Unit)?, toggle: () -> Unit) {
    // (over a theme's scene: its arrow and + in the header's ink, as its name)
    if (LocalOverScene.current) OnScene(LocalSkin.current) { HeaderIn(sec, folded, plus, toggle) }
    else HeaderIn(sec, folded, plus, toggle)
}

@Composable
private fun HeaderIn(sec: Section, folded: Boolean, plus: (() -> Unit)?, toggle: () -> Unit) {
    val c = LocalBaude.current
    // (where the desktop's is, in a row of its list: the row's space and padding over it, its padding and the header's
    // margin before it)
    Row(Modifier.fillMaxWidth().padding(top = Tokens.Rows.space + Tokens.Rows.pad + Gap.headerTop, bottom = Tokens.Rows.pad)
        .clip(RoundedCornerShape(6.dp)).clickable(onClick = toggle)
        .padding(start = Tokens.Rows.padH + Gap.headerStart, end = Tokens.Rows.padH),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
            val skin = LocalSkin.current?.takeIf { LocalOverScene.current }
            // (over a scene: white, in the skin's title face, as the bar's title: no card of its own)
            val style = if (skin != null) Type.folder.copy(fontSize = Tokens.Font.body * 0.85f).skinned(skin, 1.6f).overScene(skin) else Type.folder.copy(fontSize = Tokens.Font.body * 0.85f)
            Text(sec.label, style = style, color = if (skin != null) style.color else c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.alpha(if (skin != null) 1f else 0.6f).weight(1f, fill = false))
            Box(Modifier.size(24.dp).alpha(if (folded || skin != null) 0.75f else 0.4f).overScene(skin), contentAlignment = Alignment.Center) {
                Icon(if (folded) Adwaita.PanEnd else Adwaita.PanDown,
                    if (folded) Wording.Common.expand else Wording.Common.collapse, tint = c.fg, modifier = Modifier.size(16.dp.icon))
            }
        }
        if (plus != null) Box(Modifier.size(24.dp).alpha(0.75f).overScene(LocalSkin.current?.takeIf { LocalOverScene.current }).clip(RoundedCornerShape(6.dp)).clickable(onClick = plus),
            contentAlignment = Alignment.Center) {
            Icon(Adwaita.ListAdd, sec.hostId?.let {
                Wording.Sidebar.newSessionInOn(folder = shortPath(it, sec.folder.orEmpty()), host = Mesh.label(it))
            } ?: Wording.Sidebar.newSessionIn(folder = sec.full), tint = c.fg, modifier = Modifier.size(16.dp.icon))
        }
    }
}

/** A row's long-press, where it was pressed: its menu opens at the finger (Baude's right-click, at the pointer). */
@OptIn(ExperimentalFoundationApi::class)
private fun Modifier.pressed(at: (Offset) -> Unit, onClick: () -> Unit, onLong: () -> Unit): Modifier =
    this.pointerInput(Unit) { awaitEachGesture { at(awaitFirstDown(requireUnconsumed = false).position) } }
        .combinedClickable(onClick = onClick, onLongClick = onLong)

/** Its subscription's disabled, on a host that's reached: nothing's sent to it till it's enabled (BaudeInternal#625). */
internal fun asleep(item: Item): Boolean = item.s.accountDisabled == true && !dead(item.hostId) && !off(item.hostId)

/** Its name's greyed, a Bot's as a chat's (the desktop's row): its host's gone or deactivated; its subscription's
 * disabled; a finished Bot subagent on its archive clock (#382); archived, the chat last open or its agent (#406). */
internal fun dim(item: Item): Boolean = dead(item.hostId) || off(item.hostId) || asleep(item) ||
    item.s.botChildArchiveAt != null || item.greyed

/** What's after a row's name, a Bot's and a chat's alike: a crossed-out cloud with its host gone, else whether
 * messages are held for it, and a zzz with its subscription disabled; its model, its tag; who else is in it; its status dot, none where
 * its host isn't reached. */
@Composable
private fun RowEnd(item: Item, tag: String?, model: String?, mark: Mark?, faces: Dp = 16.dp.icon) {
    val c = LocalBaude.current
    val s = item.s
    val dead = dead(item.hostId)
    val asleep = asleep(item)
    if (dead) Icon(Adwaita.NoConnection, Wording.Sidebar.noConnection, tint = c.dim, modifier = Modifier.size(16.dp.icon))
    else HeldTag(s)
    if (asleep) Icon(Adwaita.Sleeping, Wording.Sidebar.subscriptionDisabled, tint = c.dim, modifier = Modifier.size(16.dp.icon))
    model?.let { ModelTag(s.model.orEmpty(), it) }
    tag?.let { RowTag(it) }
    if (!dead && !off(item.hostId)) PresenceFaces(item.hostId, item.id, faces) // (who else is in it now)
    if (!dead && !off(item.hostId)) StatusDot(Mesh.dot(s), !s.asks.isNullOrEmpty(), muted = asleep)
    MarkNote(mark)
}

/** A chat's row (Baude's session_row): its title on one line, nested under its parent with its parents' lines
 * (underBot: the top one comes down from a Bot's picture), its status dot; a long-press: its menu. A host that's gone or deactivated: its title dim, and a crossed-out cloud if it's gone. */
@Composable
internal fun SessionRow(item: Item, through: Set<Int>, underBot: Boolean, tag: String? = null, model: String? = null,
                        onClick: () -> Unit) {
    val c = LocalBaude.current
    val s = item.s
    var menu by remember { mutableStateOf(false) }
    var pressed by remember { mutableStateOf(Offset.Zero) }
    var height by remember { mutableStateOf(0) }
    Box(Modifier.onSizeChanged { height = it.height }) {
        Row(Modifier.fillMaxWidth().treeLines(item.depth, through, c.fg.copy(alpha = 0.3f), start = ROW_START,
                root = if (underBot) BOT_START else ROW_START)
            .padding(top = Tokens.Rows.space).heightIn(min = Gap.row).clip(RoundedCornerShape(6.dp))
            .pressed({ pressed = it }, onClick) { menu = true }
            .padding(start = ROW_START + Tokens.Rows.indent * item.depth, end = Tokens.Rows.padH + Tokens.Rows.end,
                top = Tokens.Rows.pad, bottom = Tokens.Rows.pad),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Rows.gap)) {
            val title = chatName(s) ?: Wording.Common.untitled
            // (a sub-Bot, a Bot under another: its picture small before its name, a chat row's height, as the
            // desktop's: BaudeInternal#648)
            if (item.bot != null && item.depth > 0 && !dead(item.hostId)) {
                val contact = Contact(item.hostId, s)
                LaunchedEffect(contact.pictureKey) { Mesh.picture(contact) }
                Avatar(contact.name, Mesh.pictures[contact.pictureKey], size = Tokens.Gap.subAvatar.icon)
            }
            val mark = metaMark(item.hostId, item.id)
            FadedLine(foundIn(markedName(title, mark?.how, mark != null)), Type.body, if (dim(item)) c.dim else c.fg, Modifier.weight(1f))
            RowEnd(item, tag, model, mark)
        }
        RowMenu(item, menu, pressed, height) { menu = false }
    }
}

/** A model as a row says what runs it: its family's logo, then its name, quiet, not in a pill
 * (BaudeInternal#557). */
@Composable
fun ModelTag(value: String, name: String) {
    val c = LocalBaude.current
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        modelLogo(value, name)?.let { Icon(it, null, tint = c.dim, modifier = Modifier.size(14.dp.icon)) }
        Text(name, style = Type.caption, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.widthIn(max = 90.dp))  // (the title keeps most of a phone's row)
    }
}

/** Where a row's line starts in (in its row's padding); a Bot's picture (its bot_row's). */
// (a chat's name where its group's name and a Bot's picture start: one line down Home, as the icons above are)
private val ROW_START = Tokens.Rows.padH + Tokens.Rows.botStart
private val BOT_START = Tokens.Rows.padH + Tokens.Rows.botStart

/** A Bot's row (Baude's bot_row): its picture, its name (nothing else of its chat's), its status dot; a long-press: its
 * menu. kids: the line to the chats under it starts under its picture. */
@Composable
internal fun BotRow(item: Item, kids: Boolean, tag: String? = null, model: String? = null, onClick: () -> Unit) {
    val c = LocalBaude.current
    val contact = Contact(item.hostId, item.s)
    var menu by remember { mutableStateOf(false) }
    var pressed by remember { mutableStateOf(Offset.Zero) }
    var height by remember { mutableStateOf(0) }
    LaunchedEffect(contact.pictureKey) { Mesh.picture(contact) }
    Box(Modifier.onSizeChanged { height = it.height }) {
        Row(Modifier.fillMaxWidth()
            .then(if (kids) Modifier.treeStem(BOT_START + 5.dp, c.fg.copy(alpha = 0.3f)) { (size.height + Gap.avatar.toPx()) / 2 }
                  else Modifier)
            .padding(top = Tokens.Rows.space).heightIn(min = Gap.botRow).clip(RoundedCornerShape(6.dp))
            .pressed({ pressed = it }, onClick) { menu = true }
            .padding(start = BOT_START, end = Tokens.Rows.padH + Tokens.Rows.end, top = Tokens.Rows.pad, bottom = Tokens.Rows.pad),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Rows.gap)) {
            Box(Modifier.padding(end = Gap.avatarGap - Tokens.Rows.gap)) { Avatar(contact.name, Mesh.pictures[contact.pictureKey]) }
            val mark = metaMark(item.hostId, item.id)
            FadedLine(foundIn(markedName(contact.name, mark?.how, mark != null)), Type.bold, if (dim(item)) c.dim else c.fg, Modifier.weight(1f))
            RowEnd(item, tag, model, mark, faces = 18.dp.icon)
        }
        RowMenu(item, menu, pressed, height) { menu = false }
    }
}

/** A row's menu, opened where it was pressed (the row's height up from the box's foot, which it hangs from). */
@Composable
private fun RowMenu(item: Item, open: Boolean, pressed: Offset, height: Int, dismiss: () -> Unit) {
    val d = LocalDensity.current
    SessionMenu(item, open, with(d) { DpOffset(pressed.x.toDp(), (pressed.y - height).toDp()) }, dismiss)
}

/** A row's tag (Baude's .row-tag): a word after its title, dim on the raised fill. */
@Composable
private fun RowTag(text: String) {
    val c = LocalBaude.current
    Text(text, style = Type.caption, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
        modifier = Modifier.widthIn(max = 180.dp).clip(RoundedCornerShape(4.dp))
        .background(c.raised).padding(horizontal = 5.dp))
}

/** A row's "held" mark (Baude's held_tag): its host holds messages for the chat, to send or delete in it. */
@Composable
private fun HeldTag(s: Msg.Session) {
    if (s.held.isNullOrEmpty()) return
    RowTag(Wording.Sidebar.held)
}

/** A flat button with an icon and a label, as the sidebar's New session. */
@Composable
fun SidebarAction(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, modifier: Modifier = Modifier,
                  onClick: () -> Unit) {
    val c = LocalBaude.current
    Row(modifier.clip(RoundedCornerShape(6.dp)).clickable(onClick = onClick).heightIn(min = 28.dp).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Icon(icon, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        Text(label, style = Type.body, color = c.fg, maxLines = 1)
    }
}

/** A search entry, as Gtk.SearchEntry's: its icon, rounded, on the faint fill. */
@Composable
fun SearchField(value: String, set: (String) -> Unit, hint: String, modifier: Modifier = Modifier, focus: Boolean = false) {
    val c = LocalBaude.current
    val ask = remember { androidx.compose.ui.focus.FocusRequester() }
    if (focus) LaunchedEffect(Unit) { ask.requestFocus() } // (typed into as it's shown, where it's the screen's own)
    // (its glass and words as a sidebar action's icon and name are: 10 in, 10 between, so on Home they're in line)
    Row(modifier.clip(RoundedCornerShape(Gap.controlRadius)).background(c.fg.copy(alpha = 0.10f)).heightIn(min = 34.dp).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Icon(Adwaita.SystemSearch, null, tint = c.dim, modifier = Modifier.size(16.dp.icon))
        Box(Modifier.weight(1f)) {
            if (value.isEmpty()) Text(hint, style = Type.body, color = c.dim, maxLines = 1)
            BasicTextField(value, set, singleLine = true, textStyle = Type.body.copy(color = c.fg),
                cursorBrush = SolidColor(c.fg), modifier = Modifier.fillMaxWidth().focusRequester(ask))
        }
    }
}

/** The host the home screen shows and a new session's made on (beside New session, as Baude's): its name cut with …
 * in the middle; listed local (this phone) first, then the rest by name; with one to pick, nothing to open. A long-press: its menu (Deactivate, Add Host…). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun HostPick() {
    val c = LocalBaude.current
    var open by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    val pick = picked()
    val ids = newSessionHosts()
    val name = hostName()
    Box {
        Row(Modifier.clip(RoundedCornerShape(6.dp)).combinedClickable(onClick = { if (ids.size > 1) open = true },
            onLongClick = { menu = true }).padding(horizontal = 8.dp, vertical = 7.dp).alpha(if (ids.size > 1) 1f else 0.5f),
            verticalAlignment = Alignment.CenterVertically) {
            Text(pick?.let(name).orEmpty(), style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.MiddleEllipsis,
                modifier = Modifier.widthIn(max = 120.dp))
            Icon(Adwaita.PanDown, Wording.Sidebar.hostPickerTip, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        }
        Popover(open, { open = false }) {
            HostChoices(ids, pick) { id -> HomePrefs.pick(id); open = false }
        }
        HostMenu(menu) { menu = false }
    }
}

/** New session's hosts, as its picker lists them: every host known that takes chats and where you may start one (Baude
 * Write or more), and the one picked, by the name it had, while it isn't known. */
fun newSessionHosts(): List<String> {
    val pick = picked()
    val known = knownHosts()
    return if (pick != null && pick !in known) known + pick else known
}

private fun knownHosts() = (Mesh.hosts.map { it.id } + Mesh.sessions.keys + Mesh.members.keys.map { "mesh:$it" }).distinct()
    .filter { takes(Mesh.conn(it)?.info, "subscribe") && Levels.has(it, Level.BAUDE_WRITE) }

/** A host's name as New session's picker says it (the one picked, while it isn't known, by the name it had). */
fun hostName(): (String) -> String {
    val known = knownHosts()
    return { id -> if (id in known) Mesh.label(id) else HomePrefs.hostName.value.ifBlank { Mesh.label(id) } }
}

/** New session's host list (HostPick's, and ⋮'s family rows' carets): the one host list, ids this phone first, then
 * the rest by name, the one picked lit, one out of reach greyed; pick(id) as one's tapped. */
@Composable
fun ColumnScope.HostChoices(ids: List<String>, picked: String?, pick: (String) -> Unit) {
    val c = LocalBaude.current
    val name = hostName()
    HostList(ids.sortedWith(compareBy<String>({ it != "phone" }, { name(it).lowercase() })).map { hostItem(it, name(it)) },
        setOfNotNull(picked), several = false) { id, _ -> pick(id) }
}

/** ⋮ beside the search: Group by (Folder, Created, Updated), the groups shown (a long-press on one: Rename Group…,
 * Delete Group), New Group… (Baude's sidebar menu). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ViewMenu(snack: SnackbarHostState) {
    var open by remember { mutableStateOf(false) }
    var held by remember { mutableStateOf<String?>(null) } // (a group long-pressed: its menu)
    var naming by remember { mutableStateOf<Pair<Boolean, String>?>(null) } // (GroupName: new?, the one renamed)
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    Box {
        IconButton(Adwaita.ViewMore, Wording.Sidebar.groupByTip) { open = true }
        Popover(open, { open = false }, ticks = Ticks.START) {
            MenuHeading(Wording.Sidebar.groupBy)
            MenuChoice(Wording.Common.folder, HomePrefs.by.value == "folder") { HomePrefs.by.value = "folder"; HomePrefs.save() }
            MenuChoice(Wording.Sidebar.created, HomePrefs.by.value == "created") { HomePrefs.by.value = "created"; HomePrefs.save() }
            MenuChoice(Wording.Sidebar.updated, HomePrefs.by.value == "updated") { HomePrefs.by.value = "updated"; HomePrefs.save() }
            MenuDivider()
            // (Groups: a square check each and one over them all, its label a heading, as the Kubernetes page's Namespaces)
            val names = Groups.names() + ""
            MenuChecks(Wording.Sidebar.groups, names.map { it to it.ifEmpty { Wording.Sidebar.noGroup } },
                if (HomePrefs.noGroups.value) emptyList() else HomePrefs.pickedOf(names), { next ->
                    HomePrefs.groups.clear()
                    if (next != null) HomePrefs.groups.addAll(next)
                    HomePrefs.allIfEvery()
                    HomePrefs.noGroups.value = next?.isEmpty() == true
                    HomePrefs.save()
                }, onLongClick = { g -> if (g.isNotEmpty() && g != Wording.Sidebar.desktopGroup) held = g }, heading = true) // (No group's
            // and Desktop's, Claude Desktop's chats put there by what they are: no menu)
            MenuDivider()
            MenuChoice(Wording.Sidebar.newGroupEllipsis, false) { open = false; naming = true to "" }
        }
        Popover(held != null, { held = null }) {
            val g = held.orEmpty()
            MenuChoice(Wording.Sidebar.renameGroupEllipsis, false) { held = null; open = false; naming = false to g }
            MenuChoice(Wording.Sidebar.deleteGroup, false) {
                held = null
                open = false
                val snap = Groups.delete(g)
                scope.launch {
                    val r = snack.showSnackbar(Wording.Sidebar.groupDeleted(name = g), Wording.Common.undo, duration = SnackbarDuration.Short)
                    if (r == SnackbarResult.ActionPerformed) Groups.restore(snap)
                }
            }
        }
    }
    naming?.let { (new, old) -> GroupName(new, old) { naming = null } }
}

@Composable
fun Heading(text: String) {
    val c = LocalBaude.current
    Text(text, style = Type.folder, color = c.dim, modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
}

/** ☰'s menu of a bar: its items. */
@Composable
fun Menu(items: List<Pair<String, () -> Unit>>) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(Adwaita.OpenMenu, Wording.ChatHeader.menu) { open = true }
        Popover(open, { open = false }) {
            for ((label, go) in items) MenuChoice(label, false) { open = false; go() }
        }
    }
}

/** The card each chat's drawn on with home unfiltered (its family's: a chat and its sub-chats one card), by id. */
private fun wholeCardKinds(skin: Skin): Map<String, String> {
    val out = HashMap<String, String>()
    for (sec in sections("")) {
        val rows = sec.rows
        var k = 0
        while (k < rows.size) {
            val head = rows[k]
            var end = k + 1
            while (end < rows.size && rows[end].depth > 0) end++
            val kind = skin.cardFor(head.id, end - k - 1, head.bot != null && head.depth == 0 && !dead(head.hostId))
            for (j in k until end) out[rows[j].id] = kind
            k = end
        }
    }
    return out
}

/** Where the home list was scrolled to, and whether a theme's stage was over it: kept for as long as the app runs, so
 * coming back from a chat (or anything opened over Home) shows the list as it was left (BaudeInternal#647). */
object HomeScroll {
    var list = androidx.compose.foundation.lazy.LazyListState()
        private set
    var over = false
    var first: String? = null // (the row it began with)

    /** As the app starts (the tests' each scene: none inherits another's scroll). */
    fun reset() {
        list = androidx.compose.foundation.lazy.LazyListState()
        over = false
        first = null
    }
}
