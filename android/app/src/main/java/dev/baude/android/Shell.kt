package dev.baude.android

import androidx.compose.ui.unit.sp
import androidx.compose.foundation.layout.height
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.border
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.exclude
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** One of the bottom bar's pages (Baude's side panel's, the chat's own first). */
data class Page(val key: String, val title: String, val icon: ImageVector)

/** Whose memory a chat's Memory page shows, as (its host, its id), or null: a Bot's own; a Bot's subchat's, its
 * Bot's (bot_of), on the Bot's host (none named: the chat's own), BaudeInternal#400; null for a chat of no Bot's. */
fun memoryOf(hostId: String, sid: String, s: Msg.Session?, connOf: ((String) -> String?)? = null,
             selfOf: ((String) -> String?)? = null): Pair<String, String>? =
    if (s?.bot != null) hostId to sid
    else s?.botOf?.let { of ->
        val bot = of.id?.takeIf(::isId) ?: return@let null
        // (its host's own id: the connection it's reached on here (connOf: Mesh.connOfHost), the chat's own where it's
        // that one (selfOf: Mesh.hostIdOf) or none's said)
        val h = of.host?.takeIf(::isId) ?: return@let hostId to bot
        val host = if (h == (selfOf ?: Mesh::hostIdOf)(hostId)) hostId else (connOf ?: Mesh::connOfHost)(h)
        host?.let { it to bot }
    }

/** The pages a chat has, in Baude's side panel's order: a Bot's tasks only while it's a Bot, its memory too (and a
 * Bot's subchat's, its Bot's: memoryHost, the Bot's host); each only where its host takes what it asks of it
 * (takes). */
fun pages(bot: Boolean, hostId: String, memoryHost: String? = if (bot) hostId else null): List<Page> {
    fun has(op: String) = takes(hostId, op)
    return listOfNotNull(
        Page("chat", Wording.Chats.chat, Adwaita.Claude),
        if (memoryHost != null && takes(memoryHost, "memory")) Page("memory", Wording.BotMemory.title, Adwaita.DocumentEdit) else null,
        if (has("emission_watch")) Page("browser", Wording.BotBrowser.title, Adwaita.WebBrowser) else null, // (every
        // chat's: the profile its tools drive, a Bot's own, BaudeInternal#338)
        if (bot && has("tasks")) Page("tasks", Wording.Tasks.title, Adwaita.Alarm) else null,
        Page("agents", Wording.SidePanel.subagents, Adwaita.SystemUsers),
        Page("processes", Wording.SidePanel.processes, Adwaita.UtilitiesTerminal),
        if (has("ephemeral")) Page("btw", Wording.SidePanel.sideQuestions, Adwaita.DialogQuestion) else null,
        Page("artifacts", Wording.SidePanel.artifacts, Adwaita.WebBrowser),
        if (has("list_dir")) Page("files", Wording.Lookup.files, Adwaita.Folder) else null,
        if (has("git")) Page("git", Wording.Git.title, Adwaita.MediaPlaylistShuffle) else null,
        if (has("signal_names")) Page("signal", Wording.SidePanel.signal, Adwaita.InsertLink) else null,
    )
}

/** A chat screen's way to open another chat in its place, the same one however often it's drawn again (Chat.openers). */
private class Opener(var open: (String, String) -> Unit) : (String, String) -> Unit {
    override fun invoke(host: String, sid: String) = open(host, sid)
}

/** A chat open: its bar (its Bot's picture and name, or its title; where it is), its pages to swipe between (the
 * chat's own with Baude's header controls over it; first: the one shown first), and the bottom bar that's Baude's
 * side panel's switcher (a row that scrolls). On its side, the phone has the shown page's pickers in the bar, as
 * Baude's header bar has them, and the bar's side panel toggle, which puts the chat and its other pages side by side
 * as Baude's side panel is: a rule between them to drag, the switcher under the pages on the right. */
@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
fun ChatShell(hostId: String, sid: String, back: () -> Unit, open: (String, String) -> Unit, feedback: () -> Unit,
              first: String = "chat", screen: (String) -> Unit = {}, tool: (String, String) -> Unit = { _, _ -> }) {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val chat = remember(hostId, sid) { Mesh.openChat(hostId, sid) } // (held open while it's shown, in whichever pane)
    val opener = remember(chat) { Opener(open) }
    opener.open = open
    androidx.compose.runtime.DisposableEffect(chat) {
        chat.openers.add(opener)
        onDispose { chat.openers.remove(opener); Mesh.release(chat) }
    }
    val focused = LocalPaneFoot.current?.active ?: true // (the pane touched last's, or the only one)
    if (focused) Meta.opener = open
    val at = chat.hostId // (where it's reached now: a member's chat moves to a host of yours that's its machine)
    Mesh.tick.value
    val s = Mesh.session(at, sid)
    val bot = s?.bot
    val contact = s?.let { Contact(at, it) }
    val name = if (bot != null) contact!!.name else s?.title?.ifBlank { null }?.let { if (it.length > 48) it.take(47) + "…" else it }
        ?: Wording.Sidebar.newSession
    val memory = memoryOf(at, sid, s) // (whose memory: the Bot's, a Bot's subchat's too)
    val all = pages(bot != null, at, memory?.first)
    val sideAll = all.filter { it.key != "chat" }
    val wide = androidx.compose.ui.platform.LocalConfiguration.current.orientation ==
        android.content.res.Configuration.ORIENTATION_LANDSCAPE // (on its side: the pickers in the bar)
    val split = wide && Settings.split.value // (upright, one page at a time: too narrow for two)
    val beside by androidx.compose.runtime.rememberUpdatedState(split)
    // (a page it hasn't, or Meta's "meta" (back to Meta): its chat)
    val opening = first.takeIf { f -> all.any { it.key == f } } ?: "chat"
    var shown by rememberSaveable(hostId, sid) { mutableStateOf(opening) }
    var side by rememberSaveable(hostId, sid) { mutableStateOf(if (opening == "chat") "agents" else opening) } // (the page
    val pager = rememberPagerState(initialPage = all.indexOfFirst { it.key == shown }.coerceAtLeast(0)) { all.size } // beside it)
    val scope = rememberCoroutineScope()
    val show = { key: String -> // (a page shown: beside the chat while they're side by side, else swiped to)
        if (split && key != "chat" && sideAll.any { it.key == key }) side = key
        else all.indexOfFirst { it.key == key }.takeIf { it >= 0 }?.let { scope.launch { pager.animateScrollToPage(it) } }
        Unit
    }
    val toggle = { // (side by side, the page shown beside the chat; else the chat, swiped to, as Baude's closed panel)
        val on = !Settings.split.value
        if (on && shown != "chat") side = shown
        Settings.split.value = on
        Settings.save(ctx)
        if (!on) all.indexOfFirst { it.key == "chat" }.takeIf { it >= 0 }?.let { scope.launch { pager.scrollToPage(it) } }
        Unit
    }
    // (the app's hooks into a chat's pages (Meta's, links'): the focused pane's chat's, whichever pane that is, set
    // once what's gone is disposed; let go of only by the one that holds them)
    val inPane = LocalPaneFoot.current != null // (one of two panes: its bar and model row at the screen's top)
    val me = remember { Any() }
    androidx.compose.runtime.SideEffect {
        if (focused) {
            ShellHooks.owner = me
            Mesh.front = chat
            Meta.pages = { all }
            FileLinks.showFiles = { show("files") }
            Meta.pageOpener = { t -> all.firstOrNull { it.title.equals(t, true) }?.let { show(it.key) } }
            SignalLinks.openPage = show
            SignalLinks.hostId = at
            SignalLinks.sid = sid
            GitPages.showPage = { show("git") }
        }
    }
    androidx.compose.runtime.DisposableEffect(me) {
        onDispose {
            chat.viewers.remove(me)
            chat.inView = chat.viewers.isNotEmpty()
            if (ShellHooks.owner === me) {
                ShellHooks.owner = null
                SignalLinks.open.value = null
                Meta.pages = { emptyList() } // (no chat in front: no pages for Meta to show)
                Meta.pageOpener = {}
                FileLinks.showFiles = {}
                SignalLinks.openPage = {} // (it holds the chat, all it's read with it)
                GitPages.showPage = {}
            }
        }
    }
    val place = ChatPlace(at, s?.cwd, Mesh.conn(at)?.info?.home, chat.artifacts.toList(), sid)
    androidx.compose.runtime.DisposableEffect(chat) { // (its side questions' answers, its chrome, its Signal names heard
        // whichever page is shown: once a chat, however many panes show it)
        if (chat.shells++ == 0) {
            val l = sideQuestions(chat)
            val unsignal = SignalNames.listen(chat)
            val status = chrome(chat)
            Mesh.listeners.add(l)
            Mesh.listeners.add(status)
            chat.unlisten = { Mesh.listeners.remove(l); Mesh.listeners.remove(status); unsignal() }
        }
        Stopping.listen()
        onDispose { if (--chat.shells == 0) { chat.unlisten?.invoke(); chat.unlisten = null } }
    }
    LaunchedEffect(chat.showAgent.value) { // (View on a call's card: the Subagents page)
        if (chat.showAgent.value == null) return@LaunchedEffect
        if (beside) side = "agents"
        else all.indexOfFirst { it.key == "agents" }.takeIf { it >= 0 }?.let { pager.animateScrollToPage(it) }
        kotlinx.coroutines.delay(100) // (the page has read it by now)
        chat.showAgent.value = null
    }
    LaunchedEffect(all.size, TaskLinks.pending) { // (opened from a pending restart's See Thread on a task's run, or a
        // chat's line from one: its Tasks page)
        if (TaskLinks.pending?.let { it[0] == hostId && it[1] == sid } == true) show("tasks")
    }
    LaunchedEffect(pager.currentPage, all.size) { all.getOrNull(pager.currentPage)?.let { shown = it.key } }
    LaunchedEffect(shown, split) { // (its chat page on screen, or not: what's on it seen, Mesh.tellSeen)
        // (in view while any pane shows its chat page)
        if (split || shown == "chat") chat.viewers.add(me) else chat.viewers.remove(me)
        chat.inView = chat.viewers.isNotEmpty()
        Mesh.tellSeen(chat)
    }
    LaunchedEffect(all.size) { // (a Bot no more: its pages gone, Meta shown if one of them was, as Baude does)
        if (sideAll.none { it.key == side }) side = sideAll.firstOrNull()?.key ?: "agents"
        val i = all.indexOfFirst { it.key == shown }
        if (i < 0) pager.scrollToPage(1) else if (i != pager.currentPage) pager.scrollToPage(i)
    }
    val modelSet = { v: String ->
        chat.chrome.outgrown.value = false // (another model's window: as its usage says, its host asking once it's set)
    }
    val chatControls = @Composable { inBar: Boolean -> // (its model, effort and mode: the chat's own, as Baude's
        if (takes(at, "control"))                     // header has them, not its side panel's pages)
            ChatControls(at, sid, said = { chat.said.value = it }, open = opener, modelSet = modelSet, inBar = inBar, chrome = chat.chrome)
    }
    @Composable
    fun Page(key: String, here: Boolean, beside: Boolean) {
        when (key) {
            "chat" -> Column(Modifier.fillMaxSize().watchTouches()) {
                if (!wide && !inPane) chatControls(false)
                ChatBanner(chat, opener, subscriptions = { screen("subscriptions") })
                Box(Modifier.weight(1f)) {
                    ChatPage(chat, name, stop = { interrupt(chat) }, foot = { StatusBar(chat) { show(it) } }, openPage = { show(it) }, open = open)
                    SignalPopovers(chat)
                }
            }
            "meta" -> Column(Modifier.fillMaxSize()) { // (Meta's pickers where the chat's are; beside the chat, over it)
                if (!wide || beside) MetaControls()
                Box(Modifier.weight(1f)) { MetaPage(at, here) }
            }
            "memory" -> memory?.let { (h, id) -> MemoryPage(h, id, here) }
            "browser" -> BrowserPage(at, sid, bot?.name.orEmpty(), here, browserOf(at, sid, bot?.name))
            "tasks" -> TasksPage(at, sid, here)
            "agents" -> SubagentsPage(chat)
            "processes" -> ProcessesPage(chat, here)
            "artifacts" -> ArtifactsPage(chat)
            "btw" -> SideQuestionsPage(chat)
            "files" -> FilesPage(chat)
            "git" -> GitPage(at, sid, here, show)
            "signal" -> SignalPage(at, sid, here)
        }
    }
    // (the keyboard rises over the bottom bar, and the pages' foot, the box you write in, with it once it's past the
    // bar; going down, the box comes down with it till it rests on the bar, which the keyboard uncovers as it goes)
    var barHeight by remember { mutableIntStateOf(0) } // (px: the bottom bar, the phone's own bar under it too)
    val overBar = WindowInsets.ime.exclude(WindowInsets(bottom = barHeight))
    val pane = remember { MenuPane() } // (the model pickers' lists, over the page, down to the bottom bar's top)
    val keyboard = WindowInsets.isImeVisible
    val bar = Modifier.onSizeChanged { barHeight = it.height }
        .onGloballyPositioned { pane.floor = if (keyboard) null else it.positionInWindow().y }
    // (over a theme's scene: the bar see-through, its title in the skin's font; the pages on frosted glass, the scene
    // blurred under them and tinted with the theme's own inside, drawing no ground of their own)
    val over = sceneSkin != null
    val frosted = sceneSkin?.let { Modifier.paneGround(it, c.inside) } ?: Modifier
    val clear = androidx.compose.ui.graphics.Color.Transparent
    val onGlass = if (over) c.copy(frame = clear, inside = clear, window = clear) else c
    androidx.compose.runtime.CompositionLocalProvider(LocalMenuPane provides pane) {
    Box(Modifier.fillMaxSize()) {
    Column(Modifier.fillMaxSize().background(if (over) clear else c.frame)) {
        androidx.compose.runtime.CompositionLocalProvider(LocalOverScene provides over) {
        // (its bar, and upright its model row: with two panes, at the screen's top, the pane touched last's, as
        // the desktop's header is the focused pane's)
        PaneTop { Column {
        Bar(name, start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) },
            lead = if (bot != null) ({ Avatar(name, contact?.let { Mesh.pictures[it.pictureKey] }, size = Tokens.Gap.avatar) }) else null,
            end = {
                PresenceFaces(at, sid, 22.dp.icon, Modifier.padding(end = 4.dp))
                if (wide) when (if (split) "chat" else shown) {
                    "chat" -> chatControls(true)
                    "meta" -> MetaControls(inBar = true)
                }
                if (bot != null) PhoneBrowserButton(at, sid, name) // (Phone Use: a Bot's browser on this phone)
                if (wide) IconButton(Adwaita.SidebarShowRight, Wording.SidePanel.toggleTip,
                    background = if (split) c.fg.copy(alpha = 0.10f) else null, onClick = toggle)
                ChatMenu(at, sid, feedback, screen, writes = Levels.writes(chat),
                    tool = { s, h -> if (h == at) screen(s) else tool(s, h) })
            })
        if (inPane && !wide && shown == "chat") chatControls(false) // (its model row only while its chat's shown: not over its browser)
        } }
        }
        androidx.compose.runtime.CompositionLocalProvider(LocalChatPlace provides place, LocalBaude provides onGlass) {
        if (split) SideBySide(Modifier.weight(1f).fillMaxWidth().then(frosted), close = toggle, chat = { Page("chat", true, false) }) {
            Box(Modifier.weight(1f).windowInsetsPadding(overBar)) { Page(side, true, true) }
            PaneBottom { BottomBar(sideAll, sideAll.indexOfFirst { it.key == side }, bar) { side = sideAll[it].key } }
        } else {
            HorizontalPager(pager, Modifier.weight(1f).fillMaxWidth().then(frosted).windowInsetsPadding(overBar), key = { all[it].key },
                userScrollEnabled = all.getOrNull(pager.currentPage)?.key != "browser") { i ->
                Page(all[i].key, pager.currentPage == i && !pager.isScrollInProgress, false)
            }
            PaneBottom { BottomBar(all, pager.currentPage, bar) { scope.launch { pager.animateScrollToPage(it) } } }
        }
        }
    }
    MenuPaneLayer(pane)
    ViewerOverlay()
    }
    }
}

/** The chat and its pages side by side (Baude's main split): the chat on the left, a 1px rule, the pages on the
 * right at the width the rule was dragged to (Settings' panelWidth), else about a third of the phone. A drag of the
 * rule stops at the pages' least and the chat's; dragged on till the pages would be under 24 wide, they close once
 * it's let go there, and open again at the width they had. */
@Composable
fun SideBySide(modifier: Modifier, close: () -> Unit, chat: @Composable () -> Unit, pages: @Composable ColumnScope.() -> Unit) {
    val c = LocalBaude.current
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val density = androidx.compose.ui.platform.LocalDensity.current
    androidx.compose.foundation.layout.BoxWithConstraints(modifier) {
        val total = maxWidth.value
        val most = (total - CHAT_LEAST - 1f).coerceAtLeast(PANEL_LEAST)
        val kept = Settings.panelWidth.value ?: (total * 0.36f)
        var dragged by remember { mutableStateOf<Float?>(null) } // (where a drag has put it: the width it'd leave)
        val wanted = dragged ?: kept
        val shut = dragged != null && wanted <= CLOSE_WITHIN // (dragged on to close: let go there, it's closed)
        val width = if (shut) 0f else wanted.coerceIn(PANEL_LEAST, most)
        val from by androidx.compose.runtime.rememberUpdatedState(kept.coerceIn(PANEL_LEAST, most)) // (for the drag: as
        val widest by androidx.compose.runtime.rememberUpdatedState(most)                            // they are then)
        Row(Modifier.fillMaxSize()) {
            Box(Modifier.weight(1f).fillMaxHeight() // (clear of the phone's own bar at the foot, as the switcher is, and
                .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime) // of the keyboard)
                    .only(WindowInsetsSides.Bottom))) { chat() }
            Box(Modifier.width(1.dp).fillMaxHeight().background(c.rule))
            if (width > 0f) Column(Modifier.width(width.dp).fillMaxHeight()) { pages() }
        }
        Box(Modifier.offset(x = (total - width - 1f - GRIP / 2).dp).width(GRIP.dp).fillMaxHeight() // (the rule picked
            .pointerInput(Unit) {                                                                 // first: 8 either side)
                detectHorizontalDragGestures(
                    onDragStart = { dragged = from },
                    onDragEnd = {
                        val d = dragged
                        dragged = null
                        if (d != null && d <= CLOSE_WITHIN) close()
                        else if (d != null) {
                            Settings.panelWidth.value = d.coerceIn(PANEL_LEAST, widest)
                            Settings.save(ctx)
                        }
                    },
                    onDragCancel = { dragged = null },
                ) { change, dx ->
                    change.consume()
                    dragged = (dragged ?: from) - with(density) { dx.toDp().value } // (as far as the finger's gone: drawn
                }                                                                   // between the least and most)
            })
    }
}

private const val PANEL_LEAST = 200f  // (dp: the pages beside the chat at their narrowest)
private const val CHAT_LEAST = 160f   // (the chat at its narrowest beside them)
private const val CLOSE_WITHIN = 24f
private const val GRIP = 16f          // (the rule's width to a finger)

/** A row that scrolls sideways (scroll: its horizontalScroll), each item placed with item(i): the current one
 * scrolled into view as it changes, only as far as it takes and not at all if it's in view already (BaudeInternal#535).
 * Its places are inside the row's padding: margin, past it, keeps an item clear of the edge. The bottom bars' and the
 * browser's tab strip's. */
class Strip(val scroll: androidx.compose.foundation.ScrollState, private val margin: Int) {
    internal val spans = HashMap<Int, IntRange>()
    fun item(i: Int): Modifier = Modifier.onPlaced { at ->
        val x = at.positionInParent().x.toInt()
        spans[i] = x..(x + at.size.width)
    }

    suspend fun show(i: Int) {
        val span = spans[i] ?: return
        val from = scroll.value
        val to = from + scroll.viewportSize
        val start = (span.first - margin).coerceAtLeast(0)
        val end = span.last + margin
        if (start < from) scroll.animateScrollTo(start)
        else if (end > to) scroll.animateScrollTo((end - scroll.viewportSize).coerceAtMost(scroll.maxValue))
    }
}

@Composable
fun rememberStrip(current: Int): Strip {
    val margin = with(androidx.compose.ui.platform.LocalDensity.current) { 12.dp.roundToPx() } // (the rows' padding, 6-10 dp, and some)
    val strip = remember { Strip(androidx.compose.foundation.ScrollState(0), margin) }
    LaunchedEffect(current, strip.scroll.maxValue) { strip.show(current) }
    return strip
}

/** Baude's side panel's switcher as a bottom bar (Adw.ViewSwitcher, narrow: each page's icon over its title, the one
 * shown raised), a row that scrolls when it's wider than the phone. */
@Composable
fun BottomBar(pages: List<Page>, current: Int, modifier: Modifier = Modifier, pick: (Int) -> Unit) {
    val c = LocalBaude.current
    val skin = LocalSkin.current?.takeIf { it.look("bottomBar") == "shelf" && it.presents.isNotEmpty() }
    if (skin != null) { ShelfBar(skin, pages, current, modifier, pick); return }
    LocalSkin.current?.takeIf { it.look("bottomBar") == "orbs" }?.let { OrbBar(it, pages, current, modifier, pick); return }
    val strip = rememberStrip(current)
    val over = sceneSkin?.takeIf { c.frame.alpha == 0f } // (the
    // scene behind it, the page's frame clear over it: on the skin's panel)
    Box(modifier.fillMaxWidth().background(if (over != null) androidx.compose.ui.graphics.Color.Transparent else c.frame)
        .navigationBarsPadding(), contentAlignment = Alignment.Center) {
        OnPanel(over, "bottomBar") {
        val c = LocalBaude.current
        Row(Modifier.then(if (over != null) Modifier.padding(horizontal = 6.dp, vertical = 3.dp).panel(over, "bottomBar") else Modifier)
            .horizontalScroll(strip.scroll).padding(horizontal = 6.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            pages.forEachIndexed { i, p ->
                val on = i == current
                Column(Modifier.widthIn(min = 64.dp).then(strip.item(i)).clip(RoundedCornerShape(8.dp))
                    .background(if (on) c.fg.copy(alpha = 0.10f) else c.frame).clickable { pick(i) }
                    .padding(horizontal = 8.dp, vertical = 5.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(p.icon, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
                    Text(p.title, style = Type.caption.copy(fontWeight = if (on) androidx.compose.ui.text.font.FontWeight.Bold
                        else androidx.compose.ui.text.font.FontWeight.Normal), color = c.fg, maxLines = 1,
                        overflow = TextOverflow.Ellipsis)
                }
            }
        }
        }
    }
}

/** The bottom bar as a theme's shelf (Skin.shelf): a present for each page standing on a wooden shelf with snow
 * on it, a tag with the page's name hanging off it; the page shown lifted off the shelf, its tag in the skin's ink. */
@Composable
private fun ShelfBar(skin: Skin, pages: List<Page>, current: Int, modifier: Modifier, pick: (Int) -> Unit) {
    val c = LocalBaude.current
    val strip = rememberStrip(current)
    val tag = Skin.color(skin.shelf.optString("tag"), androidx.compose.ui.graphics.Color(0xFFFBF5E6))
    val ink = Skin.color(skin.shelf.optString("tagInk"), androidx.compose.ui.graphics.Color(0xFFA3141C))
    val twine = Skin.color(skin.shelf.optString("twine"), androidx.compose.ui.graphics.Color(0xFFD8C08A))
    Box(modifier.fillMaxWidth().background(c.frame).navigationBarsPadding()) {
        // (the shelf's board behind the tags, its snow behind the presents' feet)
        Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(30.dp).shelf(skin))
        Row(Modifier.horizontalScroll(strip.scroll).padding(start = 6.dp, end = 6.dp, top = 6.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.Bottom) {
            pages.forEachIndexed { i, p ->
                val on = i == current
                val lift by androidx.compose.animation.core.animateDpAsState(if (on) 7.dp else 0.dp)
                Column(Modifier.width(70.dp).then(strip.item(i)).clip(RoundedCornerShape(8.dp)).clickable { pick(i) },
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    // the present (a picture of it, rendered in 3D), the page's icon on a label on its front, a soft
                    // shadow where it stands
                    Box(Modifier.offset(y = 7.dp - lift), contentAlignment = Alignment.BottomCenter) {
                        Box(Modifier.width(if (on) 58.dp else 53.dp).height(9.dp).offset(y = 3.dp)
                            .background(androidx.compose.ui.graphics.Brush.radialGradient(
                                listOf(androidx.compose.ui.graphics.Color(0x77000000), androidx.compose.ui.graphics.Color.Transparent)),
                                androidx.compose.foundation.shape.CircleShape))
                        Present(skin, i, Modifier.width(if (on) 61.dp else 56.dp), icon = p.icon, ink = ink)
                    }
                    // its name on a tag hanging on the board's front
                    Row(Modifier.padding(top = 4.dp).graphicsLayer { rotationZ = if (i % 2 == 0) -3f else 3f }
                        .background(tag, RoundedCornerShape(3.dp)).border(0.5.dp, twine, RoundedCornerShape(3.dp))
                        .padding(horizontal = 4.dp, vertical = 1.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(p.title, style = Type.caption.skinned(skin, 1.0f).copy(fontSize = 12.sp, lineHeight = 13.sp),
                            color = if (on) ink else ink.copy(alpha = 0.75f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
}

/** The bottom bar as glossy orbs (Skin.orbs): an orb for each page with its icon in it, its name under it, on a strip
 * of liquid glass over the scene; the page shown bigger, brighter and bobbing gently (SkinClock). */
@Composable
private fun OrbBar(skin: Skin, pages: List<Page>, current: Int, modifier: Modifier, pick: (Int) -> Unit) {
    val c = LocalBaude.current
    val strip = rememberStrip(current)
    val ink = Skin.color(skin.orbs.optString("ink"), c.fg)
    val bob = skin.orbs.optDouble("bob", 0.0).toFloat()
    val over = ThemeScene.shot.value != null // (the scene behind it: see-through, on glass; else on the frame)
    Box(modifier.fillMaxWidth().background(if (over) androidx.compose.ui.graphics.Color.Transparent else c.frame).navigationBarsPadding()) {
        Box(Modifier.matchParentSize().padding(horizontal = 6.dp, vertical = 3.dp)
            .then(if (over) Modifier.liquid(skin, 26.dp, seed = 11, fillKey = "bar") else Modifier))
        Row(Modifier.horizontalScroll(strip.scroll).padding(horizontal = 10.dp, vertical = 6.dp).coversScene(),
            horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.Bottom) {
            pages.forEachIndexed { i, p ->
                val on = i == current
                val size by androidx.compose.animation.core.animateDpAsState(if (on) 44.dp else 36.dp)
                Column(Modifier.width(72.dp).then(strip.item(i)).clip(RoundedCornerShape(12.dp)).clickable { pick(i) },
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    Orb(skin, i, on, p.icon, Modifier.size(size).graphicsLayer {
                        translationY = if (on && bob > 0f) kotlin.math.sin(SkinClock.t.floatValue * 2.1f) * bob * density else 0f
                    })
                    Text(p.title, style = Type.caption.skinned(skin, 1.0f).copy(fontWeight = if (on) androidx.compose.ui.text.font.FontWeight.SemiBold
                        else androidx.compose.ui.text.font.FontWeight.Normal), color = ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

/** An empty page's words (a side panel list's placeholder: dim, 24 above and below). */
@Composable
fun Empty(text: String) {
    val c = LocalBaude.current
    Text(text, style = Type.body, color = c.dim, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp))
}

/** A status page (Adw.StatusPage): its icon, its title, what it says under that. */
@Composable
fun StatusPage(icon: ImageVector, title: String, description: String? = null) {
    val c = LocalBaude.current
    androidx.compose.foundation.text.selection.SelectionContainer {  // (what it says, an error or a path: copied)
    Column(Modifier.fillMaxSize().padding(32.dp), verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally) {
        Icon(icon, null, tint = c.dim, modifier = Modifier.size(64.dp.icon))
        Text(title, style = Type.title.copy(fontSize = Type.title.fontSize * 1.4f), color = c.fg,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.padding(top = 18.dp))
        if (description != null) Text(description, style = Type.body, color = c.dim,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.padding(top = 8.dp))
    }
    }
}


/** The browser a chat has: a Bot's own; else the profile its host says its tools drive (its
 * listing's browser); else the chats' shared one. */
fun browserOf(hostId: String, sid: String, botName: String?): Msg.BotRef =
    if (botName != null) Msg.BotRef(id = sid, name = botName)
    else Mesh.session(hostId, sid)?.browser?.takeIf { !it.id.isNullOrBlank() } ?: Msg.BotRef(id = "chats", name = "Chats")

/** Which chat screen holds the app's hooks into a chat's pages (the focused pane's): only it lets go of them. */
object ShellHooks {
    var owner: Any? = null
}
