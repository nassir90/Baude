package dev.baude.android

import kotlinx.coroutines.launch
import org.json.JSONObject
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.clickable
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.input.key.type
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.input.nestedscroll.nestedScroll
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first

// ------------------------------------------------------------------------------------------------------ a chat --


/** A chat's page: what it and you have said, what it did, and a box to write in (files too: pictures and PDFs as
 * Baude sends them, text files in the message). stop: the button that ends a turn while it runs and nothing's
 * written; foot: what's under the box; over: what's drawn over the conversation (its list, its sides' padding). */
@Composable
fun ChatPage(chat: Chat, name: String, attach: Boolean = true, stop: (() -> Unit)? = null,
             foot: (@Composable () -> Unit)? = null, overBox: (@Composable () -> Unit)? = null, own: OwnRevert? = null,
             sendTip: String? = null, openPage: (String) -> Unit = {}, open: (String, String) -> Unit = { _, _ -> },
             over: (@Composable androidx.compose.foundation.layout.BoxScope.(androidx.compose.foundation.lazy.LazyListState,
                                                                             androidx.compose.ui.unit.Dp) -> Unit)? = null) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    val sid = chat.sid
    val at = chat.hostId // (where it's reached now: a member's chat moves to a host of yours that's its machine)
    val session = Mesh.session(at, sid)
    val working = isWorking(chat)
    val can = if (chat.sender == null) Levels.can(session) else ShareLevel.WRITE // (what you may do with it, as it's shared)
    val asks = can == ShareLevel.ASK // (its box asks on the side: nothing written in it enters the chat)
    val readOnly = Settings.isReadOnly(sid) || isArchived(at, sid) || // (archived: till it's unarchived)
        session?.elsewhere == true || // (Claude Desktop's, Desktop writing it now: till it's done, ChatBanner says so)
        !chat.chrome.writes.value && !asks // (its host lets this phone only read it)
    // (the chat's own, whatever host or session it's on now: one moved to another host keeps what's written, #815)
    var text by chat.box
    val files = chat.files
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        take(ctx, chat, uris)
    }
    LaunchedEffect(chat.edit.value) { // (a queued message taken back: before what's written)
        val back = chat.edit.value ?: return@LaunchedEffect
        text = back + (if (text.isBlank()) "" else "\n\n" + text)
        chat.edit.value = null
    }
    LaunchedEffect(text, chat.queued.size, files.size) { // (the draft kept on disk as it changes)
        kotlinx.coroutines.delay(400)
        Queue.save(chat)
    }
    LaunchedEffect(chat, chat.draft.value, chat.boxText.value) { // (shared from another app: after what's written)
        if (chat.boxText.value != null) return@LaunchedEffect // (its host's draft goes in first)
        val shared = chat.draft.value ?: return@LaunchedEffect
        val now = if (chat.draftRestoring) shared // (what was kept here: the whole box, not added to what's in it, #415)
            else if (text.isBlank()) shared else text.trimEnd() + "\n" + shared
        if (chat.draftRestoring) chat.putText = toMarkdown(now) // (what was kept here, put back: not written now)
        chat.draftRestoring = false
        text = now
        chat.draft.value = null
    }
    LaunchedEffect(chat, text) { // (its host's draft: dirty as it's written, saved a moment after typing stops, at once
        // as the box empties)
        val markdown = toMarkdown(text)
        if (chat.sender != null || chat.reverting != null) return@LaunchedEffect
        if (text.isBlank()) Presences.stopped(at, sid)
        else if (chat.boxText.value == null && markdown != chat.putText && can == ShareLevel.WRITE) Presences.typed(at, sid) // (written, not put in)
        if (chat.boxText.value != null) return@LaunchedEffect // (its host's draft not in the box yet: what's there isn't it)
        chat.sync.typed(markdown) // (every box's rules: HostDraft)
    }
    androidx.compose.runtime.DisposableEffect(chat) {
        onDispose { // (left: saved now; Meta's is this phone's alone, and its chat's never let go of)
            Mesh.flushDraft(chat)
            Presences.stopped(at, sid)
            if (chat.sender != null) Queue.save(chat)
        }
    }
    var revealed by remember(chat) { mutableStateOf<String?>(null) } // (the message whose revert button's shown)
    val placeKey = if (chat.sender == null) "${chat.hostId}/${chat.sid}" else null // (a host's chat's place is kept)
    val left = remember(chat) { // (where it was left; none: at its end. This page in another's place, its pages put beside
        chat.keepPlace?.invoke() // it: the other goes only once this is made, and says where it is now)
        placeKey?.let { ChatPlaces.left(it) }
    }
    // (at its end from the first: begun at its top, the first messages are drawn too, and thrown away. An index past the
    // last is the last, and it's kept till there are lines)
    val list = remember(chat) { androidx.compose.foundation.lazy.LazyListState(if (left == null) PAST_LAST else 0) }
    var follow by remember(chat) { mutableStateOf(left == null) }
    var placed by remember(chat) { mutableStateOf(left == null) } // (put back where it was left, or never left)
    val bench = butterBenchProbe(list) // (ButterBench, if asked: on the list, writing each layout of it)
    var restored by remember(chat) { mutableStateOf(left == null) } // (the kept place put back, or no longer wanted)
    var settled by remember(chat) { mutableStateOf(false) } // (read to its end a moment ago: new things glide in)
    var touched by remember(chat) { mutableStateOf(false) } // (moved by the reader: a drag, or its fling)
    val spots = remember(chat) { FindSpots() }
    val reader = remember(chat) { object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
        override fun onPreScroll(available: androidx.compose.ui.geometry.Offset,
                                 source: androidx.compose.ui.input.nestedscroll.NestedScrollSource): androidx.compose.ui.geometry.Offset {
            if (list.isScrollInProgress && !spots.bringing) { // (the list's own, not a code block's scrolling inside it)
                touched = true
                revealed = null
            }
            return androidx.compose.ui.geometry.Offset.Zero
        }
    } }
    var reverting by chat::reverting
    val canRevert = own?.can?.invoke() ?: (takes(at, "control") && chat.sender == null && can == ShareLevel.WRITE && Levels.owns(at, session))
    val focus = remember { androidx.compose.ui.focus.FocusRequester() }
    var field by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(text,
        androidx.compose.ui.text.TextRange(text.length))) }
    if (field.text != text) { // (put in from outside: its bullets made as typed ones are)
        field = makeBullets(androidx.compose.ui.text.input.TextFieldValue(text, androidx.compose.ui.text.TextRange(text.length)))
        if (field.text != text) text = field.text
    }
    LaunchedEffect(chat, chat.boxText.value) { // (its host's draft, in place of what's written: the caret and
        val put = chat.boxText.value ?: return@LaunchedEffect // selection carried over the change)
        val was = field
        val at = { o: Int -> Mesh.movedOffset(was.text, put, o) }
        field = makeBullets(androidx.compose.ui.text.input.TextFieldValue(put,
            androidx.compose.ui.text.TextRange(at(was.selection.start), at(was.selection.end)), null))
        text = field.text
        chat.putText = toMarkdown(field.text)
        chat.boxText.value = null
    }
    val host = chat.sender == null // (Baude's own commands, the / and @ lists: a host's chat's)
    val marks = remember(chat) { Marks() }
    val composer = remember(chat) { ComposerState() }
    val slashLit = remember(chat) { Lit() }
    val mentionLit = remember(chat) { Lit() }
    var marksVersion by remember(chat) { mutableStateOf(0) } // (a list left without the text changing)
    marksVersion
    val cwd = session?.cwd.orEmpty()
    val hasAt = host && '@' in field.text
    LaunchedEffect(hasAt, cwd, at) { if (hasAt) Catalogue.soon(at, cwd) }
    // (the @ list's names, and the set of them the box colours, made again only as the chats listed or the folder's
    // catalogue change: not with each key, which made typing slow once an @name was in the box, BaudeInternal#534)
    val allRefs = remember(chat) { androidx.compose.runtime.derivedStateOf { MentionList.items(chat) } }
    val refs = if (hasAt) allRefs.value else emptyList()
    val known = remember(refs) { MentionList.known(refs) }
    val slash = if (host && !readOnly && marks.dismissed != field.text) SlashList.view(chat, field.text, field.selection.end, marks.typed, marks.typedIn) else null
    LaunchedEffect(slash != null) { if (slash != null) SlashCommands.ask(chat) }
    val mention = if (hasAt && slash == null) MentionList.word(field.text, marks.at, field.selection.end)
        ?.takeIf { !SlashList.inCode(field.text, it.first) } else null
    val found = mention?.let { MentionList.search(refs, it.second) }
    val mentionShown = if (mention != null && found!!.first.isEmpty() && " " in mention.second) { marks.at = -1; null } else mention
    val caretLine = field.text.substring(0, field.selection.end.coerceIn(0, field.text.length)).count { it == '\n' }
    val atRange = mentionShown?.let { it.first until field.selection.end }
    val look = rememberComposerLook(field.text, caretLine, known, atRange)
    var layout by remember { mutableStateOf<androidx.compose.ui.text.TextLayoutResult?>(null) }
    var fieldX by remember { mutableStateOf(0f) }
    var boxFocused by remember { mutableStateOf(false) }
    var boxX by remember { mutableStateOf(0f) }
    var composerWidth by remember { mutableStateOf(0) }
    fun apply(v: androidx.compose.ui.text.input.TextFieldValue) {
        marks.edited(field.text, v.text)
        field = v
        text = v.text
    }
    fun forgetAt() { marks.at = -1; marksVersion++ }
    fun dismissSlash() { marks.dismissed = field.text; marksVersion++ }
    fun cancelRevert() {
        val r = reverting ?: return
        if (r.asked) return // (asked of claude: its answer's waited for)
        text = r.draft
        reverting = null
    }
    androidx.activity.compose.BackHandler(enabled = reverting != null) { cancelRevert() } // (consumed while asked too: Back does nothing then)
    LaunchedEffect(chat.clearBox.value) {
        if (chat.clearBox.value) {
            text = ""
            chat.clearBox.value = false
        }
    }
    LaunchedEffect(reverting?.uuid) { if (reverting != null) focus.requestFocus() }
    // (kept at the end while it's there: what it said last, or what it asks, a tall one's foot too, what it's writing
    // as it grows, and as what's drawn takes its size (pictures, code, an ask's card) or the keyboard takes room;
    // scrolled up to read, left where it is. Only the reader's own scrolling decides which: never the page's.)
    LaunchedEffect(chat) { // (the reader let go and it came to rest: where it rests decides)
        androidx.compose.runtime.snapshotFlow { touched && !list.isScrollInProgress }.collect { rested ->
            if (!rested) return@collect
            touched = false
            placed = true
            restored = true
            follow = !list.canScrollForward
        }
    }
    LaunchedEffect(chat) { // (scrolled to its end, its last line drawn, or not: what's on screen seen, Mesh.tellSeen)
        androidx.compose.runtime.snapshotFlow {
            chat.loaded.value && list.layoutInfo.totalItemsCount > 0 && !list.canScrollForward && !list.isScrollInProgress
        }.collect { end ->
            chat.atEnd = end
            if (end) Mesh.tellSeen(chat)
        }
    }
    LaunchedEffect(chat, chat.loaded.value) {
        if (!chat.loaded.value && chat.sender == null) return@LaunchedEffect
        kotlinx.coroutines.delay(1000)
        settled = true
    }
    LaunchedEffect(chat) { // (opened where it was left, once it's read to its end and laid out: measured from its end)
        val at = left ?: return@LaunchedEffect
        suspend fun restore() {
            androidx.compose.runtime.snapshotFlow { chat.loaded.value && chat.lines.isNotEmpty() }.first { it }
            repeat(2) { androidx.compose.runtime.withFrameNanos { } } // (its last lines in the list)
            val n = list.layoutInfo.totalItemsCount
            if (restored || n == 0) return
            val row = (n - at.fromEnd).coerceIn(0, n - 1)
            // (drawn wider or narrower than it was, its pages put beside it or the phone turned: as far into it as then)
            if (at.size > 0) list.scrollToItem(row)
            val tall = list.rowAt(row)?.size?.takeIf { at.size > 0 } ?: 1
            list.scrollToItem(row, (at.offset.toLong() * tall / maxOf(at.size, 1)).toInt())
            follow = false
            restored = true
        }
        kotlinx.coroutines.withTimeoutOrNull(2000) { restore() }
        placed = true
        if (!restored) { // (no lines yet, a host down or slow: its end shown, the place kept and put back when they come)
            follow = true
            restore()
        }
    }
    LaunchedEffect(chat) {
        while (true) {
            androidx.compose.runtime.snapshotFlow { follow && placed && !touched && list.canScrollForward && !list.isScrollInProgress }
                .first { it }
            try {
                toEnd(list, glide = settled)
            } catch (e: kotlinx.coroutines.CancellationException) { // (a glide cut off by another scroll: the next goes on)
                kotlinx.coroutines.currentCoroutineContext().ensureActive()
            }
            androidx.compose.runtime.withFrameNanos { } // (what grew meanwhile is still below: taken to next)
        }
    }
    LaunchedEffect(chat) { // (what you send brought into view, as Baude's send does, wherever the chat was)
        var was = chat.sent.size
        androidx.compose.runtime.snapshotFlow { chat.sent.size }.collect { n ->
            if (n > was) {
                placed = true
                restored = true
                follow = true
            }
            was = n
        }
    }
    androidx.compose.runtime.DisposableEffect(chat) {
        val keep = { if (placed && restored && placeKey != null) ChatPlaces.keep(placeKey, list, follow) }
        chat.keepPlace = keep
        onDispose {
            if (chat.keepPlace === keep || chat.keepPlace == null) keep() // (else another page has it now: its place is that one's)
            if (chat.keepPlace === keep) chat.keepPlace = null
        }
    }
    LaunchedEffect(chat.jump.value) { // (Made by this chat: the call it names, its group opened)
        val id = chat.jump.value ?: return@LaunchedEffect
        val found = itemOf(chat.lines, chat.calls, id)
        chat.jump.value = null
        if (found == null) return@LaunchedEffect
        found.second?.let { chat.calls.opened[it] = true }
        follow = false
        list.animateScrollToItem(found.first + earlierRows(chat))
    }
    ReadsEarlier(chat, list, placed)
    Mesh.tick.value
    val density = androidx.compose.ui.platform.LocalDensity.current
    androidx.compose.runtime.DisposableEffect(chat) { onDispose { Sounds.leave() } }
    val openImage = remember(chat) { { key: String -> Viewer.openFrom(chat, key) } }
    val findKey = Find.key(chat)
    val finding = Find.open[findKey] == true && chat.sender == null
    val findQuery = if (finding) Find.query[findKey].orEmpty() else ""
    var findBarHeight by remember { mutableStateOf(0.dp) } // (what the bar covers at the top: the chat begins below it)
    val chatPlace = LocalChatPlace.current
    val matches = remember(findQuery, chat.lines.size, chat.senders.size, chatPlace) { findMatches(chat, findQuery, chatPlace) }
    val rtl = androidx.compose.ui.platform.LocalLayoutDirection.current == androidx.compose.ui.unit.LayoutDirection.Rtl
    val findAt = (Find.at[findKey] ?: 0).coerceIn(0, maxOf(0, matches.size - 1))
    LaunchedEffect(findQuery, findAt, matches.size) { // (stepped to: its message in view, then the match itself in it)
        spots.current = null
        val match = matches.getOrNull(findAt) ?: return@LaunchedEffect
        androidx.compose.runtime.snapshotFlow { placed }.first { it } // (put back where it was left first, if it was)
        restored = true
        follow = false
        repeat(3) { // (cut off by a scroll that's not the reader's, what's before it put above: again)
            try {
                val at = chat.lines.indexOfFirst { it === match.line }
                if (at < 0) return@LaunchedEffect
                val row = itemIndex(chat, at) + earlierRows(chat)
                if (list.layoutInfo.visibleItemsInfo.none { it.index == row }) list.animateScrollToItem(row)
                if (spots.mark(match.nth, rtl)) spots.bring(list, with(density) { findBarHeight.toPx() }) else list.animateScrollToItem(row)
                return@LaunchedEffect
            } catch (e: kotlinx.coroutines.CancellationException) {
                kotlinx.coroutines.currentCoroutineContext().ensureActive()
            }
            if (touched) {
                spots.mark(match.nth, rtl)
                return@LaunchedEffect
            }
        }
    }
    androidx.compose.runtime.CompositionLocalProvider(LocalImageOpener provides openImage,
        LocalImageItem provides { key: String -> Viewer.item(chat, key) }, LocalFind provides findQuery,
        LocalFindCurrent provides matches.getOrNull(findAt)?.line, LocalFindSpots provides spots) {
    Column(Modifier.fillMaxSize().inside(c)) {
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().onGloballyPositioned { boxX = it.positionInRoot().x; spots.view = it }) {
        val side = if (Settings.fullWidth.value) 0.dp else (maxWidth - chatColumn(maxWidth)) / 2
        Conversation(chat, name, session, working, list, side, if (finding) findBarHeight else 0.dp, Modifier.then(bench).alpha(if (placed) 1f else 0f).nestedScroll(reader),
            follow = { follow = it }, revealed = revealed, reveal = { revealed = it }, revert = if (!canRevert) null else { line ->
                revealed = null
                if (chat.reverting?.asked != true) {
                    chat.reverting = Reverting(line.uuid.orEmpty(), chat.reverting?.draft ?: text)
                    text = line.text
                }
            })
        SummaryPin(list, Gap.chatH + side, Modifier.align(Alignment.TopStart))
        // (an empty chat, under a skin with a greeting (skin.json's welcome): the hour's, in the middle of where its
        // lines go; read to its end first, unless it has no transcript at all (a new chat, never read: never loaded))
        val greeter = LocalSkin.current
        val greets = greeter?.greets
        if (greets != null && (chat.loaded.value || (session?.size?.toLong() ?: 0L) == 0L) && chat.lines.isEmpty() && chat.sent.isEmpty() && chat.stream.parts.isEmpty() &&
            chat.asks.isEmpty() && chat.queued.isEmpty() && !chat.earlier.value)
            ChatGreeting(greeter, greets, Modifier.align(Alignment.Center).padding(horizontal = Gap.chatH + side))
        if (placed && !follow) EndStrip(list, Gap.chatH + side, Modifier.align(Alignment.BottomCenter)) {
            placed = true; restored = true; follow = true // (back at its newest, following them again: the follow loop)
        }
        over?.invoke(this, list, Gap.chatH + side)
        if (finding) FindBar(chat, matches, Modifier.align(Alignment.TopCenter).onSizeChanged { findBarHeight = with(density) { it.height.toDp() } })
        // the / list or the @ list over the box: its left side on the / or @ that started it, a gap above the box
        val listWidth = if (composerWidth > 0) minOf(Tokens.Picklist.width, with(density) { composerWidth.toDp() } - 10.dp) else Tokens.Picklist.width
        fun left(at: Int): androidx.compose.ui.unit.Dp {
            val x = layout?.let { l -> if (at in 0..l.layoutInput.text.length) l.getHorizontalPosition(look.mapped(at).coerceAtMost(l.layoutInput.text.length), true) else 0f } ?: 0f
            return with(density) { (x + fieldX - boxX).toDp() }.coerceIn(0.dp, (maxWidth - listWidth).coerceAtLeast(0.dp))
        }
        if (slash != null) {
            val keys = slash.matches.map { it.optString("name") }
            PickList(slash.matches.map { SlashList.row(it) }, slashLit.at(keys, slash.query),
                if (keys.isNotEmpty()) Wording.Meta.found(n = keys.size) else Wording.Meta.nothingFound, false, listWidth, true,
                Modifier.align(Alignment.BottomStart).padding(start = left(slash.start), bottom = Tokens.Picklist.gap)) { i ->
                apply(SlashList.accept(field, slash, keys[i]))
                focus.requestFocus()
            }
        } else if (mentionShown != null) {
            val (shown, matched) = found!!
            val keys = shown.map { it.surface }
            PickList(shown.map { MentionList.row(it) }, mentionLit.at(keys, mentionShown.second),
                if (matched > 0) Wording.Meta.found(n = matched) else Wording.Meta.nothingFound, Catalogue.busy(at, cwd), listWidth, false,
                Modifier.align(Alignment.BottomStart).padding(start = left(mentionShown.first), bottom = Tokens.Picklist.gap)) { i ->
                val from = marks.at
                forgetAt()
                apply(MentionList.accept(field, from, keys[i]))
                focus.requestFocus()
            }
        }
        }
        val waitingMode = chat.chrome.waitingMode.value
        val status = modeStatus(session, chat.said.value, waitingMode)
        if (waitingMode != null && status.waiting == null) androidx.compose.runtime.SideEffect {
            if (chat.chrome.waitingMode.value == waitingMode) chat.chrome.waitingMode.value = null
        }
        // A live refusal is separate from the saved next launch and any send error.
        val refusal = chat.chrome.modeRefusal.value
        val reason = refusal?.forListing(session)
        if (refusal != null && reason == null) androidx.compose.runtime.SideEffect {
            if (chat.chrome.modeRefusal.value === refusal) chat.chrome.modeRefusal.value = null
        }
        if (reason != null) Text(reason, style = Type.caption, color = c.dim, modifier = Modifier.padding(horizontal = Gap.chatH))
        for (line in status.lines) {
            Text(line, style = Type.caption, color = c.dim, modifier = Modifier.padding(horizontal = Gap.chatH))
        }
        if (chat.sender == null && exhausted(chat)) Text(Wording.ContextUsage.exhausted, style = Type.caption, color = c.dim,
            modifier = Modifier.padding(horizontal = Gap.chatH))
        overBox?.invoke()
        if (chat.sender == null) TypingLine(chat)
        if (can == ShareLevel.READ) Text(Wording.Operators.readOnly, style = Type.caption, color = c.dim, textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth().padding(horizontal = Gap.chatH, vertical = 10.dp))
        if (asks && !readOnly) Text(Wording.Operators.askInstead, style = Type.caption, color = c.dim, modifier = Modifier.padding(horizontal = Gap.chatH))
        val keyboard = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
        // (the box's focus as the hold began: the keyboard given back after it if it was up, though the microphone's
        // prompt or the system took it meanwhile; never brought up if it wasn't)
        var typing by remember { mutableStateOf(false) }
        fun keyboardBack() {
            if (!typing) return
            focus.requestFocus()
            keyboard?.show()
        }
        // the composer: rounded 12, a ring of the rule, its files over what's written, + and send/stop beside it; a
        // line tall, it's wrapped close round them (their inset above and below), and grows with what's written
        if (!readOnly && can != ShareLevel.READ) Column(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp).onSizeChanged { composerWidth = it.width }
                .clip(RoundedCornerShape(Gap.composerRadius)).background(c.card)
                .border(1.dp, c.rule, RoundedCornerShape(Gap.composerRadius)).padding(Gap.composerInset),
        ) {
            if (files.isNotEmpty()) Row(Modifier.padding(start = 2.dp, top = 2.dp, end = 2.dp, bottom = 6.dp)
                .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                for (f in files.toList()) Attached(f, { files.remove(f); BigFiles.gone(listOf(f)) }) { openImage("picked:${System.identityHashCode(f)}") }
            }
            val line = with(LocalDensity.current) { Tokens.Font.bodyLine.toDp() }
            // (a line and the buttons each centred in a band as tall as the taller: a line's centred on the buttons,
            // its last line's as it grows, at any text size)
            val pad = ((Gap.composerButton - line) / 2).coerceAtLeast(0.dp)
            val lift = ((line - Gap.composerButton) / 2).coerceAtLeast(0.dp)
            val busy = isWorking(chat)
            val gone = chat.sender == null && Stopping.line(chat.hostId) != null // (its host not reached: what's sent waits
                                                                                  // in its queue till it is)
            // (its subscription out, disabled or exhausted: what's sent waits in its queue, sent once it's back by its
            // host, under the fuel banner, BaudeInternal#424)
            val paused = chat.sender == null && (exhausted(chat) || subscriptionOff(chat))
            val ready = (!chat.busy.value || chat.sender == null && chat.filing) && chat.taking.isEmpty() && !gone && !chat.chrome.missing.value &&
                reverting?.asked != true
            val sendable = ready || asks || (chat.sender == null && isLocal(text)) ||
                Replying.of(chat) != null && reverting == null // (an ask answered while its chat's at work, #499)
            val reply = Replying.of(chat)
            val ordinary = host && reply == null && reverting == null
            val voice = rememberVoiceInput(reply ?: reverting ?: chat, chat, name, follows = ordinary,
                text = { text }, write = { text = it }, restoreFocus = { keyboardBack() }) send@{ now ->
                if (text.isBlank() && files.isEmpty()) {
                    if (now && ordinary) chat.queued.lastOrNull()?.let { Queue.sendNow(chat, it) }
                    return@send
                }
                if (!sendable || reply !== Replying.of(chat)) return@send
                val typed = text.trim().let { if (asks && it.isNotEmpty() && !it.startsWith("/btw")) "/btw $it" else it }
                val local = host && localCommand(chat, typed, busy, { Mesh.boxSent(chat); text = ""; marks.at = -1 }, openPage, open)
                if (!local) {
                    val r = reverting
                    val markdown = toMarkdown(text)
                    if (Replying.of(chat) != null && r == null && !typed.startsWith("/")) {
                        Replying.send(chat, markdown)
                        Mesh.boxSent(chat)
                        text = ""
                    } else if (r != null && own != null) {
                        own.commit(r, markdown)
                        text = ""
                    } else if (r != null) commitRevert(chat, r, markdown, files.toList()) { ok -> if (ok) text = "" }
                    else {
                        Queue.submit(chat, isWorking(chat) || paused, markdown, files.toList(), now && ordinary && !paused)
                        Mesh.boxSent(chat) // (a send of its own: its host's draft emptied, and nothing from before it back)
                        text = ""
                        files.clear()
                    }
                }
            }
            val dictation = voice.active?.takeIf { it.listening }
            fun key(e: androidx.compose.ui.input.key.KeyEvent): Boolean { // (the lists' keys, the box's, then Ctrl+Enter sends)
                if (voice.sendShortcut(e.nativeKeyEvent)) return true
                if (e.type != KeyEventType.KeyDown) return false
                val sends = e.key == Key.Enter && (e.isCtrlPressed || e.isMetaPressed)
                val steps = mapOf(Key.DirectionUp to -1, Key.DirectionDown to 1, Key.PageUp to -10, Key.PageDown to 10)
                val sideways = e.key == Key.DirectionLeft || e.key == Key.DirectionRight
                if (slash != null) {
                    val names = slash.matches.map { it.optString("name") }
                    when {
                        e.isShiftPressed && (e.key in steps || sideways) -> { dismissSlash(); return false }
                        e.key in steps -> { slashLit.move(names, slash.query, steps.getValue(e.key)); return true }
                        sends -> dismissSlash()
                        e.key == Key.Tab || e.key == Key.Enter -> if (names.isNotEmpty()) {
                            apply(SlashList.accept(field, slash, names[slashLit.at(names, slash.query)]))
                            return true
                        }
                        e.key == Key.Escape -> { dismissSlash(); return names.isNotEmpty() }
                    }
                } else if (mentionShown != null) {
                    val shown = found!!.first
                    val names = shown.map { it.surface }
                    when {
                        e.key == Key.Enter && (sends || e.isShiftPressed || !mentionLit.moved && " " in mentionShown.second.trim()) -> forgetAt()
                        e.key == Key.Escape -> { forgetAt(); return shown.isNotEmpty() }
                        e.isShiftPressed && (e.key in steps || sideways) -> { forgetAt(); return false }
                        e.key in steps -> { mentionLit.move(names, mentionShown.second, steps.getValue(e.key)); return true }
                        e.key == Key.Tab || e.key == Key.Enter -> if (names.isNotEmpty()) {
                            val from = marks.at
                            val i = mentionLit.at(names, mentionShown.second)
                            forgetAt()
                            apply(MentionList.accept(field, from, names[i]))
                            return true
                        }
                    }
                }
                composerKey(e, field, composer)?.let { apply(it); return true }
                if (sends && sendable) voice.submit() // (while a turn runs it queues)
                return sends
            }
            // Anchor voice updates at the bottom even when the keyboard is hidden.
            // Scroll offsets measured from the end also survive reflow on rotation.
            val scroll = rememberScrollState()
            var followTail by remember(chat) { mutableStateOf(false) }
            LaunchedEffect(dictation, text) {
                if (dictation != null) {
                    followTail = true
                    scroll.scrollTo(0)
                } else if (text.isEmpty()) followTail = false
            }
            val call = Voice.call?.takeIf { it.chat === chat }
            var spill by remember { mutableIntStateOf(0) }
            // (two places, whatever voice is doing: the microphone is on the right while it's on, as the desktop's, and
            // what there is to send or stop takes the ＋'s place, there being no Enter to send with; a box with no ＋ has the
            // one, its microphone stopped before it's sent)
            @Composable fun actions() {
                val empty = text.isBlank() && files.isEmpty()
                val stopping = busy && stop != null && empty && !asks
                val own = LocalSkin.current?.send
                val sendInk = if (stopping) c.destructive else own?.ink ?: c.fg
                val sendFill = if (stopping) c.destructive.copy(alpha = 0.14f) else own?.fill ?: c.fg.copy(alpha = 0.10f)
                BoxButtons(if (attach && !asks) 2 else 1, { spill = it }) {
                    if (attach && !asks && (dictation != null || (call != null && (stopping || !empty))))
                        BoxButton(if (stopping) Adwaita.MediaPlaybackStop else Adwaita.Return,
                            if (stopping) Wording.Composer.stop else Wording.Common.send, sendInk, sendFill,
                            enabled = stopping || (sendable && !empty),
                            hold = if (stopping) null else Wording.HeldSend.sendNow to { voice.submit(true) }) {
                            if (stopping) stop() else voice.submit()
                        }
                    else if (attach && !asks) IconButton(Adwaita.ListAdd, Wording.Attachments.attachTip, side = Gap.composerButton) {
                        pick.launch(arrayOf("*/*"))
                    }
                    if (dictation != null) return@BoxButtons DictatingMic(dictation)
                    val mic = call != null || (ordinary && empty && !stopping && !asks)
                    val ink = if (!mic) sendInk else if (call?.receiving == true) c.accent else c.dim
                    // (sent, its last words still to come: not again)
                    HoldSend(voice, enabled = voice.active?.sending != true && (stopping || mic || (sendable && !empty)),
                        pressed = { typing = boxFocused }, tint = ink, canCall = ordinary,
                        fill = if (mic) ink.copy(alpha = 0.14f) else sendFill,
                        label = when {
                            mic -> if (call != null) Wording.Voice.stopTip else Wording.Voice.startTip
                            stopping -> Wording.Composer.stop
                            else -> Wording.Common.send
                        },
                        icon = when {
                            mic -> Adwaita.AudioInputMicrophone
                            stopping -> Adwaita.MediaPlaybackStop
                            else -> Adwaita.Return
                        }) {
                        when {
                            mic && call != null -> Voice.stop()
                            mic -> if (voice.active == null && !Dictating.justOver()) voice.request(Hold.Call)
                            stopping -> stop()
                            else -> voice.submit()
                        }
                    }
                }
            }
            ReplyBar(chat) // (replying to one of its asks: what's sent goes to it, #499)
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Box(Modifier.weight(1f).heightIn(min = Gap.composerButton, max = line * 9 + pad * 2)
                    .under({ spill }, line).padding(vertical = pad)) {
                    if (call != null && text.isEmpty()) CallCaption(call)
                    Column(Modifier.verticalScroll(scroll, reverseScrolling = followTail)) {
                        BasicTextField(field, { v -> // (made over as the desktop's box is: bullets, lists, wraps; a soft keyboard's Enter taken by a list)
                            val names = slash?.matches?.map { it.optString("name") }.orEmpty()
                            when {
                                isNewline(field, v) && names.isNotEmpty() ->
                                    apply(SlashList.accept(field, slash!!, names[slashLit.at(names, slash.query)]))
                                isNewline(field, v) && mentionShown != null && found!!.first.isNotEmpty() &&
                                    (mentionLit.moved || " " !in mentionShown.second.trim()) -> {
                                    val shown = found.first.map { it.surface }
                                    val from = marks.at
                                    val i = mentionLit.at(shown, mentionShown.second)
                                    forgetAt()
                                    apply(MentionList.accept(field, from, shown[i]))
                                }
                                else -> {
                                    if (isNewline(field, v) && mentionShown != null) forgetAt()
                                    apply(composerEdit(field, v, composer))
                                }
                            }
                        }, textStyle = Type.body.copy(color = c.fg), cursorBrush = SolidColor(c.fg),
                            visualTransformation = look, onTextLayout = { layout = it },
                            modifier = Modifier.fillMaxWidth().heightIn(min = line)
                                .drawBehind { look.drawBlocks(this, layout, c.fg.copy(alpha = c.fg.alpha * 0.07f), Tokens.Radius.code, 2.dp,
                                    c.fg.copy(alpha = c.fg.alpha * Tokens.Markdown.quoteRuleOpacity.toFloat()), 6.dp) }
                                .padding(horizontal = 6.dp)
                                .onGloballyPositioned { fieldX = it.positionInRoot().x }
                                .focusRequester(focus)
                                .onFocusChanged { boxFocused = it.isFocused }
                                .onPreviewKeyEvent { e -> key(e) }.onKeyEvent {
                                    if (it.key == androidx.compose.ui.input.key.Key.Escape && reverting != null) {
                                        if (it.type == androidx.compose.ui.input.key.KeyEventType.KeyUp) cancelRevert()
                                        true
                                    } else false
                                })
                    }
                }
                Box(Modifier.padding(bottom = lift)) { actions() }
            }
        }
        if (readOnly) Voice.call?.takeIf { it.chat === chat }?.let { CallRow(it) } // (no box to be in)
        foot?.invoke()
    }
    }
}

/** An index past any chat's last item (not Int.MAX_VALUE: the list adds to it). */
private const val PAST_LAST = 1_000_000

/** How many times a conversation's been composed (ConversationSkipsTest: not as you type). */
internal var conversationsDrawn = 0

/** A chat's conversation: its lines, what's being said, what's asked and what's queued. On its own, so that a key pressed
 * in the box, which the page is composed again for, isn't a reason to compose this. revert: a message of yours taken
 * back, if it can be; revealed: the one whose button for it is shown; top: what a bar covers of it. */
@Composable
private fun Conversation(chat: Chat, name: String, session: Msg.Session?, working: Boolean, list: androidx.compose.foundation.lazy.LazyListState,
                         side: androidx.compose.ui.unit.Dp, top: androidx.compose.ui.unit.Dp, modifier: Modifier, follow: (Boolean) -> Unit, revealed: String?,
                         reveal: (String?) -> Unit, revert: ((Line) -> Unit)?) {
    androidx.compose.runtime.SideEffect { conversationsDrawn++ }
    val density = LocalDensity.current
    LazyColumn(modifier.fillMaxSize().selectionAutoScroll(list, follow).onSizeChanged {
        CodeBlocks.maxHeight = CodeBlocks.forChat(with(density) { it.height.toDp() })
    }, state = list,
        contentPadding = androidx.compose.foundation.layout.PaddingValues(Gap.chatH + side, Gap.chatV + top, Gap.chatH + side, Gap.chatV),
        verticalArrangement = Arrangement.spacedBy(Gap.messageGap)) {
        val taken = chat.reverting?.let { r -> chat.lines.indexOfFirst { it.kind == "you" && it.uuid == r.uuid }.takeIf { it >= 0 } }
        val shown = if (taken != null) chat.lines.take(taken) else chat.lines
        if (earlierRows(chat) > 0) item(key = "earlier") { EarlierRow(chat) }
        val askName = if (session?.bot != null) name else "Claude" // (a Bot's question: its name's)
        drawn(shown, chat.calls, asking = { call -> chat.asks.firstOrNull { it.toolUseId == call.id } },
            answer = { AskButtons(chat, it, askName) }, view = { chat.showAgent.value = it.id },
            background = if (working && program(session?.model) == "claude") { call -> moveToBackground(chat, call) } else null) { line ->
            val uuid = line.uuid
            androidx.compose.runtime.CompositionLocalProvider(LocalFindLine provides line) {
            Said(line, uuid?.let { chat.senders[it] }.takeIf { line.kind == "you" },
                waits = uuid != null && session?.taskAsks.orEmpty().contains(uuid), revert = if (revert != null && line.kind == "you" && uuid != null)
                    RevertOffer(revealed == uuid, { on -> reveal(if (on) uuid else null) }) { revert(line) } else null, unacked = uuid != null && chat.unacked[uuid] == true)
            }
        }
        if (taken == null) items(chat.sent.flatMap { it.lines }) { line ->
            Said(line, unacked = line.uuid != null && chat.unacked[line.uuid] == true)
        }
        if (taken == null) items(chat.sent.filter { s -> !s.accepted && s.files.any { it.big != null } }, key = { "going:" + it.id }) { s ->
            FilesGoing(s.files.filter { it.big != null && it.big.there == null })
        }
        if (taken == null) items(chat.stream.parts.filter { it.shown }, key = { "streamed:" + System.identityHashCode(it) }) { part ->
            if (part.kind == "text") SelectionContainer { Prose(part.text) }
            else SelectionContainer { Thinking(part.text) }
        }
        items(chat.asks.filter { a -> a.toolUseId == null || chat.calls.byId[a.toolUseId] == null }, key = { it.rid }) { ask ->
            Asked(chat, ask, askName) // (one with no card of its own: this phone's own agents', as claude's)
        }
        val held = session?.held.orEmpty().filter { it.id.orEmpty() !in chat.holding }
        items(held, key = { "held:" + it.id.orEmpty() }) { h -> Held(chat, h, working) }
        items(chat.queued.toList(), key = { "queued:" + System.identityHashCode(it) }) { QueuedRow(chat, it) }
        items(Replies.ofChat(chat), key = { "reply:" + it.id }) { RepliesGoing(listOf(it)) }
        if (session?.cut != null && chat.sender == null) item(key = "cut-short") { CutShortLine(chat) }
        if (session?.resumeAt != null && chat.sender == null) item(key = "limit-resume") { ResumeLine(chat) }
    }
}

/** A file attached in the box (attachment_widget): a picture a square thumbnail, centre-cropped, a tap on it opens the
 * viewer; any other a logo and its name (the middle left out past 22 characters); and a small × to take it off. */
@Composable
internal fun Attached(f: Picked, remove: () -> Unit, view: () -> Unit) {
    val c = LocalBaude.current
    val px = with(LocalDensity.current) { Tokens.Composer.thumb.toPx() }.toInt()
    val key = "picked:" + System.identityHashCode(f)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        if (f.mime.startsWith("image/")) {
            val bmp = drawnPicture(thumbnails, key, px, ::minOf) { f.bytes }?.picture
            bmp?.let {
                androidx.compose.foundation.Image(it, f.name, contentScale = androidx.compose.ui.layout.ContentScale.Crop,
                    modifier = Modifier.size(Tokens.Composer.thumb).clip(RoundedCornerShape(6.dp)).clickable { view() })
            } ?: Box(Modifier.size(Tokens.Composer.thumb))
        } else {
            androidx.compose.material3.Icon(if (f.mime == "application/pdf") Adwaita.XOfficeDocument else Adwaita.TextXGeneric, null,
                tint = c.fg, modifier = Modifier.size(16.dp.icon))
            Text(if (f.name.length > 22) f.name.take(10) + "…" + f.name.takeLast(11) else f.name, style = Type.body, color = c.fg, maxLines = 1)
            f.big?.let { Text(formatBytes(it.size), style = Type.caption, color = c.dim, maxLines = 1) }
        }
        IconButton(Adwaita.WindowClose, Wording.Common.remove, onClick = remove)
    }
}

/** Files picked (or shared from another app) attached to the chat's message: read, and pictures made small, off the
 * main thread; why one can't be, said. */
fun take(ctx: Context, chat: Chat, uris: List<Uri>) {
    if (uris.isEmpty()) return // (a picker closed with nothing picked)
    val going = Taking(chat, uris.size)
    chat.taking.add(going)
    take(ctx, uris) { picked ->
        if (picked != null) going.chat.files.add(picked)
        if (--going.left == 0) going.chat.taking.remove(going)
    }
}

/** Files being read for a chat's message: how many still are, and the chat they go to (another, its box carried there
 * meanwhile: Mesh.carryBox). */
class Taking(var chat: Chat, left: Int) {
    var left by mutableStateOf(left)
}

/** Files read for any box (an Inbox reply's too, BaudeInternal#468), each given to put as it's in: null, one that
 * couldn't be. */
fun take(ctx: Context, uris: List<Uri>, put: (Picked?) -> Unit) {
    val main = android.os.Handler(android.os.Looper.getMainLooper())
    kotlin.concurrent.thread(name = "pick", isDaemon = true) { // (read, and pictures made small, off the main thread)
        for (uri in uris) {
            val (picked, why) = try {
                read(ctx, uri)
            } catch (e: Throwable) { // (too big to hold, say: said, not a crash)
                null to Wording.Attachments.fileUnread
            }
            main.post {
                put(picked)
                if (why != null) toast(why, ctx = ctx)
            }
        }
    }
}

/** What a Bot asks to do where its call has no card (Baude's own permission box): amber-edged, what it would run as a
 * call's input is shown, and Allow, Always allow (for Claude Code's models), Deny; claude's own questions
 * (AskUserQuestion) as a form. */
@Composable
fun Asked(chat: Chat, ask: Ask, name: String = "Claude") {
    val c = LocalBaude.current
    val questions = ask.input.optJSONArray("questions")
    Column(Modifier.fillMaxWidth().border(1.dp, c.warning, RoundedCornerShape(Gap.cardRadius))
        .padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (ask.tool == "AskUserQuestion" && questions != null) {
            Text(Wording.Asks.hasQuestion(name = name), style = Type.bold, color = c.fg)
        } else {
            val said = summary(ask.tool, ask.input)
            val (tool, input) = McpNames.normalizeCall(ask.tool, ask.input) // (one kept by its title: the tool its input says)
            SelectionContainer {
                Text(androidx.compose.ui.text.buildAnnotatedString {
                    withStyle(androidx.compose.ui.text.SpanStyle(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold)) {
                        append(Wording.Asks.allowTool(tool = McpNames.permissionTitle(ask.tool, ask.input)))
                    }
                    if (said.isNotEmpty()) withStyle(androidx.compose.ui.text.SpanStyle(color = c.fg.copy(alpha = c.fg.alpha * 0.6f))) {
                        append("  $said")
                    }
                }, style = Type.body, color = c.fg)
            }
            SelectionContainer { InputView(tool, input) }
        }
        AskButtons(chat, ask, name)
    }
}

/** The buttons of a permission (Baude's, under a call's card or in its box): Allow, Always allow (for Claude Code's
 * models), Deny; claude's questions (AskUserQuestion) as a form, answered or skipped. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun AskButtons(chat: Chat, ask: Ask, name: String = "Claude") {
    Mesh.tick.value // (what its host takes, known as it connects: the conversation isn't drawn again for that)
    val always = alwaysOffered(Mesh.session(chat.hostId, chat.sid)?.let { it.model.orEmpty() }, chat.hostId)
    val c = LocalBaude.current
    val questions = ask.input.optJSONArray("questions")
    val writes = Levels.writes(chat) // (its host lets this phone only read it: nothing to answer with)
    if (ask.tool == "AskUserQuestion" && questions != null) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Questions(questions, answer = { Mesh.answer(chat, ask, allow = true, answers = it) },
                skip = { Mesh.answer(chat, ask, allow = false) }, enabled = writes)
        }
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Button(Wording.Common.allow, suggested = true, enabled = writes) { Mesh.answer(chat, ask, allow = true) }
            // (a plan's agreed to each time)
            if (always && ask.tool != "ExitPlanMode" && !Levels.held(chat.hostId)) Button(Wording.Asks.alwaysAllow(tool = toolTitle(McpNames.normalizeCall(ask.tool, ask.input).first)),
                enabled = writes) {
                Mesh.answer(chat, ask, allow = true, always = true)
            }
            Button(Wording.Common.deny, destructive = true, enabled = writes) { Mesh.answer(chat, ask, allow = false) }
            if (circumventable(chat)) CircumventButton(chat, ask, enabled = writes)
        }
    }
}

/** Whether a permission can be handed to a chat on another model (Circumvent, BaudeInternal#632): its host takes
 * circumvent and lists models (any program's, on any chat's: Codex's too). */
fun circumventable(chat: Chat): Boolean = takes(chat.hostId, "circumvent") && models(chat.hostId).isNotEmpty()

/** Circumvent (BaudeInternal#632, as the desktop's): tapped, the model picker's list over the chat's host's models, the
 * chat's own ticked, asks which; picked, the permission's handed to a chat on it. */
@Composable
fun CircumventButton(chat: Chat, ask: Ask, enabled: Boolean) {
    var open by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var anchor by remember { mutableStateOf(androidx.compose.ui.geometry.Rect.Zero) }
    Box(Modifier.onGloballyPositioned { anchor = it.boundsInWindow() }) {
        Button(Wording.Circumvent.button, enabled = enabled) { open = true; query = "" }
        val choices = models(chat.hostId)
        val own = Mesh.session(chat.hostId, chat.sid)?.model?.ifBlank { null } ?: defaultModel(chat.hostId)
        ModelMenu(open, anchor, query, { query = it }, choices, chosen(choices, own)?.value, close = { open = false }) { v ->
            open = false
            Mesh.circumvent(chat, ask, v)
        }
    }
}

/** claude's questions (AskUserQuestion), as Baude's QuestionForm: each its options (one picked, or several if it
 * says so) and Other, to write your own. Answer sends {question: what's picked, comma-joined}; Skip, none. */
@Composable
fun Questions(questions: org.json.JSONArray, answer: (org.json.JSONObject) -> Unit, skip: () -> Unit, enabled: Boolean = true) {
    val c = LocalBaude.current
    val qs = (0 until questions.length()).mapNotNull { questions.optJSONObject(it) }.filter { it.optString("question").isNotBlank() }
    val picked = remember { mutableStateListOf<Set<String>>().apply { repeat(qs.size) { add(emptySet()) } } }
    val other = remember { mutableStateListOf<String?>().apply { repeat(qs.size) { add(null) } } }
    fun answers() = org.json.JSONObject().apply {
        qs.forEachIndexed { i, q ->
            val all = picked[i].toList() + listOfNotNull(other[i]?.trim()?.ifBlank { null })
            put(q.optString("question"), all.joinToString(", "))
        }
    }
    fun ready() = qs.indices.all { picked[it].isNotEmpty() || !other[it].isNullOrBlank() }
    qs.forEachIndexed { i, q ->
        val multi = q.optBoolean("multiSelect")
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            val head = q.optString("header")
            Text(androidx.compose.ui.text.buildAnnotatedString { // (the header and the question, one wrapping line)
                if (head.isNotBlank()) {
                    withStyle(androidx.compose.ui.text.SpanStyle(color = c.fg.copy(alpha = c.fg.alpha * 0.6f))) { append("$head  ") }
                }
                withStyle(androidx.compose.ui.text.SpanStyle(fontWeight = Tokens.Font.semibold)) { append(q.optString("question")) }
            }, style = Type.body, color = c.fg)
            val options = q.optJSONArray("options")
            for (j in 0 until (options?.length() ?: 0)) {
                val o = options!!.opt(j)
                val label = (o as? org.json.JSONObject)?.optString("label") ?: o.toString()
                val about = (o as? org.json.JSONObject)?.optString("description").orEmpty()
                val on = label in picked[i]
                Choice(on, multi, label, about) {
                    picked[i] = if (multi) (if (on) picked[i] - label else picked[i] + label) else setOf(label)
                    if (!multi) other[i] = null
                }
            }
            Choice(other[i] != null, multi, Wording.Common.other, "") {
                other[i] = if (other[i] != null) null else ""
                if (!multi && other[i] != null) picked[i] = emptySet()
            }
            other[i]?.let { NameField(it, { v -> other[i] = v }, Wording.Asks.ownAnswer, { if (ready()) answer(answers()) }) }
        }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Button(Wording.Asks.answer, suggested = true, enabled = enabled && ready()) { if (ready()) answer(answers()) }
        Button(Wording.Asks.skip, enabled = enabled, onClick = skip)
    }
}

@Composable
private fun Choice(on: Boolean, multi: Boolean, label: String, about: String, toggle: () -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(6.dp)).clickable(onClick = toggle).padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(18.dp).clip(if (multi) RoundedCornerShape(4.dp) else androidx.compose.foundation.shape.CircleShape)
            .background(if (on) c.accentBg else c.inside)
            .border(1.5.dp, if (on) c.accentBg else c.dim, if (multi) RoundedCornerShape(4.dp)
                else androidx.compose.foundation.shape.CircleShape),
            contentAlignment = Alignment.Center) {
            if (on && multi) androidx.compose.material3.Icon(Adwaita.ObjectSelect, null, tint = c.accentFg,
                modifier = Modifier.size(14.dp.icon))
            else if (on) Box(Modifier.size(6.dp).clip(androidx.compose.foundation.shape.CircleShape).background(c.accentFg))
        }
        Spacer(Modifier.width(8.dp))
        Column {
            Text(label, style = Type.body, color = c.fg)
            if (about.isNotBlank()) Text(about, style = Type.body, color = c.dim)
        }
    }
}

/** Who a message is from, as its bubble's head says it: "Ada, a Bot on lab-mac". */
fun senderName(s: Msg.Sender): String = senderName(s.kind, s.name, s.hostName)

/** The same of a sender as its host's sender store keeps it. */
fun senderName(s: Msg.StoredSender): String = senderName(s.kind, s.name, s.hostName)

private fun senderName(kind: String?, name0: String?, hostName: String?): String {
    val name = name0.orEmpty()
    val who = when (kind.orEmpty()) {
        "bot" -> if (name.isBlank()) Wording.Senders.botUnnamed else Wording.Senders.bot(name = name)
        "chat" -> if (name.isBlank()) Wording.Senders.chatUnnamed else Wording.Senders.chat(name = name)
        "subagent" -> if (name.isBlank()) Wording.Senders.subagentUnnamed else Wording.Senders.subagent(name = name)
        "host" -> name.ifBlank { Wording.Senders.hostUnnamed }
        else -> name.ifBlank { Wording.Senders.another } // (a kind of a newer host's: by its name)
    }
    val where = hostName.orEmpty()
    return if (where.isNotBlank() && kind.orEmpty() != "host") Wording.Senders.on(who = who, where = where) else who
}

/** The row at index as it's drawn, if it is. */
private fun androidx.compose.foundation.lazy.LazyListState.rowAt(index: Int) = layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }

/** Where each host's chat was left, as Baude keeps it (WindowView.PLACES): by its host and session, measured from its
 * end (items after the one at the top, how far into that one, and how tall it was), for opening it there again; one left at its end
 * isn't kept (opened at its end, as one never opened is). The 500 last left. */
object ChatPlaces {
    class Left(val fromEnd: Int, val offset: Int, val size: Int)

    private var places: LinkedHashMap<String, Left>? = null

    private fun prefs() = Mesh.app.getSharedPreferences("places", android.content.Context.MODE_PRIVATE)

    /** All of them, read from the phone's storage once: they survive the app being closed, as the desktop's do a restart. */
    private fun all(): LinkedHashMap<String, Left> = places ?: LinkedHashMap<String, Left>().also { m ->
        runCatching {
            val a = org.json.JSONArray(prefs().getString("places", null) ?: "[]")
            for (i in 0 until a.length()) a.getJSONArray(i).let { m[it.getString(0)] = Left(it.getInt(1), it.getInt(2), it.optInt(3)) }
        }
        places = m
    }

    fun left(key: String): Left? = all()[key]

    fun keep(key: String, list: androidx.compose.foundation.lazy.LazyListState, atEnd: Boolean) {
        val places = all()
        places.remove(key)
        val n = list.layoutInfo.totalItemsCount
        if (!atEnd && list.canScrollForward && n > 0) {
            places[key] = Left(n - list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset,
                list.rowAt(list.firstVisibleItemIndex)?.size ?: 0)
            while (places.size > 500) places.remove(places.keys.first())
        }
        runCatching {
            val a = org.json.JSONArray()
            for ((k, v) in places) a.put(org.json.JSONArray().put(k).put(v.fromEnd).put(v.offset).put(v.size))
            prefs().edit().putString("places", a.toString()).apply()
        }
    }
}

/** Over the foot of a chat scrolled up past half a screen from its end, as Discord's and Slack's are: a fade from the
 * chat's own colour and "End", in its text colour; tapped, the chat's at its newest and follows them again
 * (BaudeInternal#472; the phone's alone: a desktop has its scrollbar, #558). Not while the chat follows its end (go: what follows it again). */
@Composable
fun EndStrip(list: androidx.compose.foundation.lazy.LazyListState, end: androidx.compose.ui.unit.Dp, modifier: Modifier = Modifier,
             go: () -> Unit) {
    val c = LocalBaude.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val away by remember(list) {
        androidx.compose.runtime.derivedStateOf {
            val info = list.layoutInfo
            val last = info.visibleItemsInfo.lastOrNull() ?: return@derivedStateOf false
            val view = info.viewportEndOffset - info.viewportStartOffset
            last.index < info.totalItemsCount - 1 ||
                last.offset + last.size + info.afterContentPadding - info.viewportEndOffset > view / 2
        }
    }
    if (!away) return
    Row(modifier.fillMaxWidth().background(androidx.compose.ui.graphics.Brush.verticalGradient(
        0f to c.inside.copy(alpha = 0f), 0.6f to c.inside)).padding(top = 18.dp, end = end - 8.dp, bottom = 2.dp),
        horizontalArrangement = Arrangement.End) {
        Row(Modifier.clip(RoundedCornerShape(6.dp)).clickable(onClickLabel = Wording.ChatTurns.endTip) {
            go()
            scope.launch { toEnd(list, glide = true) } // (there now, whatever the follow loop's waiting on)
        }
            .padding(horizontal = 8.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(Wording.ChatTurns.end, style = Type.caption, color = c.fg, fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold)
            androidx.compose.material3.Icon(Adwaita.GoBottom, null, Modifier.padding(start = 2.dp).size(16.dp.icon), tint = c.fg)
        }
    }
}

/** A chat's list taken to its end: a line or two, or a whole chat, there at once; between, a
 * glide over 200 ms, easing out (not glide: there at once, as a chat opening is). */
suspend fun toEnd(list: androidx.compose.foundation.lazy.LazyListState, glide: Boolean) {
    val info = list.layoutInfo
    val last = info.visibleItemsInfo.lastOrNull()
    val page = info.viewportEndOffset - info.viewportStartOffset
    val gap = if (last != null && last.index == info.totalItemsCount - 1)
        (last.offset + last.size + info.afterContentPadding - info.viewportEndOffset).toFloat() else Float.MAX_VALUE
    if (gap <= 0.5f) return
    if (!glide || gap <= page / 3f || gap > page * 4f) {
        if (gap == Float.MAX_VALUE) list.scrollToItem(info.totalItemsCount - 1)
        list.scrollBy(1e6f)
    } else list.animateScrollBy(gap, androidx.compose.animation.core.tween(200,
        easing = androidx.compose.animation.core.CubicBezierEasing(0.33f, 1f, 0.68f, 1f)))
}

/** A message's text without the line its host put at its head for its agent, for one its sender
 * store says is another's. */
val SAID_BY = Regex("""\A<baude-sender(?: [a-z_]+="[^"<>]*")*>[^<]*</baude-sender>(?:\n\n|\n|\z)""")

/** What a line says as it's shown: another's message (from) without that line, or as its store says to show it. */
fun shownOf(line: Line, from: Msg.StoredSender?) = if (from == null) line.text else SAID_BY.replace(from.shown ?: line.text, "").trim()

/** A line of the chat: from (a message of yours) who it's from instead, if its host's sender store says it's
 * another's: where yours are, grey, as Baude draws it, with "from <who>" small at its top (a link to that chat, if it
 * names one: a task's, to its run on its Bot's Tasks page), and what the store says is shown of it in place of its
 * text if it says (shown: a held answer sent, drawn as the held one was). waits: a task's ask whose run waits for its
 * answer (its Bot's task_asks), said on its from line. */
@Composable
fun Said(line: Line, from: Msg.StoredSender? = null, waits: Boolean = false, revert: RevertOffer? = null,
         unacked: Boolean = false) {
    val c = LocalBaude.current
    when {
        from?.kind == "operator" && from.operator != null -> if (Operators.isMe(from.operator, LocalChatPlace.current?.hostId))
            SaidLine(line.copy(text = SAID_BY.replace(line.text, "").trim()), revert, unacked) // (yours, from any machine)
            else OperatorBubble(People.of(from.operator, from.name), line)
        from != null -> AgentBubble(false, from.session?.ifBlank { null }?.let { sid ->
            from.host?.ifBlank { null }?.let { h -> (Mesh.connOfHost(h) ?: h).let { cid -> Mesh.session(cid, sid)
                ?.takeIf { it.bot != null }?.let { Contact(cid, it) } } } },
            from.name.takeIf { !from.session.isNullOrBlank() && from.kind == "bot" }, // (a Bot's only: #568 #570)
            head = { FromLine(from, waits) }) {
            SelectionContainer {
                val shown = shownOf(line, from)
                val reply = inboxReply(shown) // (an Inbox answer: a card, not its markup)
                if (reply != null) InboxReplyCard(reply, under = c.raised.compositeOver(c.inside))
                else Prose(shown, under = c.raised.compositeOver(c.inside))
            }
        }
        else -> SaidLine(line, revert, unacked)
    }
}

/** Another operator's message: where yours are, tinted with their colour, their face and "From <name>" at its top. */
@Composable
private fun OperatorBubble(p: Person, line: Line) {
    val c = LocalBaude.current
    val ground = p.color.copy(alpha = if (c.dark) 0.24f else 0.14f)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
        Column(Modifier.padding(start = 48.dp).clip(RoundedCornerShape(Gap.bubbleRadius)).background(ground)
            .padding(horizontal = Gap.bubbleH, vertical = Gap.bubbleV), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Face(p, 18.dp.icon)
                Text(Wording.Operators.from(name = p.name), style = Type.caption, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (line.files.isNotEmpty()) Attachments(line.files, line.uuid)
            val shown = SAID_BY.replace(line.text, "").trim()
            if (shown.isNotEmpty()) MessageBubbleMarkdown(shown, ground.compositeOver(c.inside))
        }
    }
}

/** A message between agents, the same at both ends (BaudeInternal#427, as Baude's AgentBubble): grey, as a message
 * from another than you is; at its top the other's picture (face's, a Bot's; else faceName's initials; neither: none)
 * and who (head); its words cut CUT down, Show more under them, as they run long. outgoing: the sender's, at the left,
 * where its agent's words are; else at the right, where yours are. */
@Composable
fun AgentBubble(outgoing: Boolean, face: Contact?, faceName: String?, head: @Composable () -> Unit,
                body: @Composable () -> Unit) {
    val c = LocalBaude.current
    var open by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) } // (kept as it scrolls away)
    val whole = open || steppedTo() // (a match in it may be past the cut)
    var tall by remember { mutableStateOf(false) }
    val cut = with(androidx.compose.ui.platform.LocalDensity.current) { 160.dp.roundToPx() }
    LaunchedEffect(face?.pictureKey) { face?.let { Mesh.picture(it) } }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = if (outgoing) Arrangement.Start else Arrangement.End) {
        Column(Modifier.padding(start = if (outgoing) 0.dp else 48.dp, end = if (outgoing) 48.dp else 0.dp)
            .clip(RoundedCornerShape(Gap.bubbleRadius)).background(c.raised)
            .padding(horizontal = Gap.bubbleH, vertical = Gap.bubbleV),
            horizontalAlignment = if (outgoing) Alignment.Start else Alignment.End) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (faceName != null) Avatar(faceName, face?.let { Mesh.pictures[it.pictureKey] }, size = 18.dp.icon)
                head()
            }
            Box(Modifier.clipToBounds().layout { m, cons ->
                val p = m.measure(cons.copy(maxHeight = androidx.compose.ui.unit.Constraints.Infinity))
                if ((p.height > cut) != tall) tall = p.height > cut
                val h = if (!whole && p.height > cut) cut else p.height
                layout(p.width, h) { p.place(0, 0) }
            }) { body() }
            if (tall) Text(if (whole) Wording.Inbox.showLess else Wording.Git.showMore, style = Type.bold, color = c.fg,
                modifier = Modifier.padding(top = 6.dp).clickable { open = !whole })
        }
    }
}

/** A message's from line (SenderTurn's): "from <who>", a link to that chat if it names one (a task's: to its run);
 * a chat a task's run started, then " · <task> run" (a link to the run, on its Bot's Tasks page) and " · finished"
 * (or stopped, failed); a task's ask whose run waits for its answer (waits), then
 * " · its run is waiting for this answer" (a link to the run), while it waits. */
@Composable
fun FromLine(from: Msg.StoredSender, waits: Boolean = false) {
    val c = LocalBaude.current
    val host = from.host?.ifBlank { null }
    val session = from.session?.ifBlank { null }
    val run = from.run?.ifBlank { null }
    val bot = from.bot?.ifBlank { null } ?: session
    val link = TextLinkStyles(SpanStyle(color = c.dim)) // (drawn as text, a link all the same: as Baude's, #378/#427)
    val text = buildAnnotatedString {
        val who = Wording.Common.fromWho(author = senderName(from))
        if (host != null && session != null) {
            withLink(LinkAnnotation.Clickable("sender", link) {
                if (from.bot.isNullOrBlank()) openSender(host, session, from.task, run) else openSender(host, session, null, null)
            }) { append(who) }
        } else append(who)
        val task = from.taskName?.ifBlank { null }
        if (task != null && run != null) {
            append(" · ")
            if (host != null && bot != null) withLink(LinkAnnotation.Clickable("run", link) {
                openSender(host, bot, from.task, run)
            }) { append(Wording.Senders.taskRun(task = task)) }
            else append(Wording.Senders.taskRun(task = task))
        }
        when (from.over) {
            "stopped" -> Wording.TaskNotes.stopped // (finishing's the usual end: not said)
            "failed" -> Wording.TaskNotes.failed
            else -> null
        }?.let { append(" · "); append(it) }
        if (waits && run != null) {
            append(" · ")
            if (host != null && bot != null) withLink(LinkAnnotation.Clickable("waiting", link) {
                openSender(host, bot, from.task, run)
            }) { append(Wording.Senders.runWaiting) }
            else append(Wording.Senders.runWaiting)
        }
    }
    Text(text, style = Type.caption, color = c.dim, textAlign = TextAlign.End)
}

@Composable
private fun SaidLine(line: Line, revert: RevertOffer? = null, unacked: Boolean = false) {
    val c = LocalBaude.current
    when (line.kind) {
        "you" -> UserTurn(line, revert, unacked)
        "thinking" -> SelectionContainer { Thinking(line.text) }
        "tool" -> Text(line.text, style = Type.caption, color = c.dim, maxLines = 2, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth().card(c))
        "tasknote" -> TaskNoteLine(line.text)
        "compact" -> CompactMark(line)
        "compactsum" -> LoneSummary(line)
        "rows" -> MetaRows(line.text)
        "metacall" -> MetaCallLine(line.text)
        "action" -> MetaAction(line.text)
        "login" -> Logins.all[line.text]?.let { LoginCard(it) }
        "note", "error" -> Found(remember(line.text) { AnnotatedString(line.text) }) { shown, spot, laid -> // (.sysnote: 0.85em, faded)
            Text(shown, style = Type.caption, color = c.dim, textAlign = TextAlign.Center, onTextLayout = laid,
                modifier = Modifier.fillMaxWidth().then(spot))
        }
        "gitnote" -> GitNote(line.text)
        else -> SelectionContainer { androidx.compose.runtime.CompositionLocalProvider(LocalShowsLinked provides true) { Prose(line.text) } }
    }
}

/** A note that the repository changed (repositoryChanged), as the others are, with Show in Git: the Git page, at the
 * branch it names, in the folder it names (another repository's or worktree's), if any. */
@Composable
private fun GitNote(json: String) {
    val c = LocalBaude.current
    val o = try { JSONObject(json) } catch (_: Exception) { return }
    val branch = o.optString("branch").ifBlank { null }
    val folder = o.optString("folder").ifBlank { null }
    val text = buildAnnotatedString {
        append(o.optString("text"))
        append("  ")
        withLink(LinkAnnotation.Clickable("git", TextLinkStyles(SpanStyle(color = c.accent,
            textDecoration = TextDecoration.Underline))) {
            GitPages.focus(SignalLinks.hostId, SignalLinks.sid, branch, null, folder)
        }) { append(Wording.Signal.showInGit) }
    }
    Found(text) { shown, spot, laid ->
        Text(shown, style = Type.caption, color = c.dim, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().then(spot), onTextLayout = laid)
    }
}

/** What was picked, as it's sent (a picture as Baude makes one: prepare), or why it can't be read. A picture or a PDF the
 * model reads, and a short text, go in the message; anything else, of any kind and size, to the chat's host as a file
 * (BigFile). */
internal fun read(ctx: Context, uri: Uri): Pair<Picked?, String?> {
    val r = ctx.contentResolver
    var name = "file"
    var size = -1L
    r.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { cur ->
        if (cur.moveToFirst()) {
            name = cur.getString(0) ?: name
            if (!cur.isNull(1)) size = cur.getLong(1)
        }
    }
    val mime = r.getType(uri) ?: "application/octet-stream"
    val text = mime.startsWith("text/") || mime in setOf("application/json", "application/xml", "application/x-yaml")
    val most = when {
        mime.startsWith("image/") -> MAX_PICTURE
        mime == "application/pdf" -> MAX_PDF
        text -> MAX_TEXT
        else -> 0
    }
    try {
        val bytes = if (most == 0 || size > most) null else r.openInputStream(uri)?.use { atMost(it, most) }
        if (bytes != null && mime.startsWith("image/")) prepare(bytes, mime)?.let { (type, data) -> return Picked(name, type, data) to null }
        else if (bytes != null) return Picked(name, mime, bytes) to null
        val input = r.openInputStream(uri) ?: return null to unreadable(name)
        return Picked(name, input.use { BigFiles.keep(ctx.filesDir, name, size, it) }) to null
    } catch (e: java.io.FileNotFoundException) {
        return null to unreadable(name)
    } catch (e: java.io.IOException) {
        return null to (e.message ?: unreadable(name))
    } catch (e: SecurityException) {
        return null to unreadable(name)
    }
}

/** All of it, if it's this many bytes or fewer. */
private fun atMost(input: java.io.InputStream, most: Int): ByteArray? {
    val out = java.io.ByteArrayOutputStream()
    val part = ByteArray(64 * 1024)
    while (true) {
        val n = input.read(part)
        if (n < 0) return out.toByteArray()
        out.write(part, 0, n)
        if (out.size() > most) return null
    }
}

/** Why a file isn't attached: it's gone, or not as it was. */
internal fun unreadable(name: String) = Wording.Attachments.unreadNamed(name = name)

/** A picture as Baude sends one (prepare_image): a type the API takes, at most MAX_EDGE across and MAX_BYTES big
 * (5 MB once base64'd), made smaller where it isn't. One that was a PNG (a screenshot, its text sharp) or has
 * see-through parts stays a PNG if that's small enough; a photo is a JPEG. */
internal fun prepare(bytes: ByteArray, mime: String): Pair<String, ByteArray>? {
    val (wide, high) = pictureSize(bytes) ?: return null
    val turn = try { // (a camera's picture, upright as it was taken: its EXIF orientation)
        when (android.media.ExifInterface(java.io.ByteArrayInputStream(bytes)).getAttributeInt(
            android.media.ExifInterface.TAG_ORIENTATION, android.media.ExifInterface.ORIENTATION_NORMAL)) {
            android.media.ExifInterface.ORIENTATION_ROTATE_90 -> 90f
            android.media.ExifInterface.ORIENTATION_ROTATE_180 -> 180f
            android.media.ExifInterface.ORIENTATION_ROTATE_270 -> 270f
            else -> 0f
        }
    } catch (_: Exception) {
        0f
    }
    if (turn == 0f && mime in Mesh.IMAGE_TYPES && maxOf(wide, high) <= MAX_EDGE &&
        bytes.size <= MAX_BYTES) return mime to bytes
    var bmp = decodeAt(bytes, MAX_EDGE, ::maxOf) ?: return null // (a 50 MP photo isn't held whole)
    if (turn != 0f) {
        bmp = android.graphics.Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height,
            android.graphics.Matrix().apply { postRotate(turn) }, false)
    }
    if (mediaType(bytes)?.first == "image/png" || seeThrough(bmp)) {
        val png = java.io.ByteArrayOutputStream().also { bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
        if (png.size() <= MAX_BYTES) return "image/png" to png.toByteArray()
    }
    if (bmp.hasAlpha()) { // (a JPEG has no see-through: on white, as Baude puts it)
        val flat = android.graphics.Bitmap.createBitmap(bmp.width, bmp.height, android.graphics.Bitmap.Config.ARGB_8888)
        android.graphics.Canvas(flat).apply { drawColor(android.graphics.Color.WHITE); drawBitmap(bmp, 0f, 0f, null) }
        bmp = flat
    }
    for (quality in intArrayOf(90, 80, 70, 60, 50)) {
        val jpg = java.io.ByteArrayOutputStream().also { bmp.compress(android.graphics.Bitmap.CompressFormat.JPEG, quality, it) }
        if (jpg.size() <= MAX_BYTES) return "image/jpeg" to jpg.toByteArray()
    }
    return null
}

/** Has it a see-through pixel? (hasAlpha says only that it could.) */
internal fun seeThrough(b: android.graphics.Bitmap): Boolean {
    if (!b.hasAlpha()) return false
    val row = IntArray(b.width)
    return (0 until b.height).any { y ->
        b.getPixels(row, 0, b.width, 0, y, b.width, 1)
        row.any { it ushr 24 != 255 }
    }
}

private const val MAX_EDGE = WireConstants.IMAGE_EDGE_MAX
private const val MAX_BYTES = WireConstants.IMAGE_BYTES_MAX
private const val MAX_PICTURE = 20 * 1024 * 1024 // (one read whole to be made small; a bigger one goes as a file)
private const val MAX_PDF = 10 * 1024 * 1024
private const val MAX_TEXT = 256 * 1024

@Composable
fun Field(value: String, set: (String) -> Unit, hint: String) {
    val c = LocalBaude.current
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(Gap.controlRadius)).background(c.fg.copy(alpha = 0.08f))
        .padding(horizontal = 10.dp, vertical = 9.dp)) {
        if (value.isEmpty()) Text(hint, style = Type.body, color = c.dim)
        BasicTextField(value, set, singleLine = true, textStyle = Type.body.copy(color = c.fg),
            cursorBrush = SolidColor(c.accentBg), modifier = Modifier.fillMaxWidth())
    }
}

/** Field with its cursor: what's in it, and where the cursor is, as a form's card sets it. */
@Composable
fun Field(value: TextFieldValue, set: (TextFieldValue) -> Unit, hint: String) {
    val c = LocalBaude.current
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(Gap.controlRadius)).background(c.fg.copy(alpha = 0.08f))
        .padding(horizontal = 10.dp, vertical = 9.dp)) {
        if (value.text.isEmpty()) Text(hint, style = Type.body, color = c.dim)
        BasicTextField(value, set, singleLine = true, textStyle = Type.body.copy(color = c.fg),
            cursorBrush = SolidColor(c.accentBg), modifier = Modifier.fillMaxWidth())
    }
}
