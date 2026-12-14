package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** Meta's shell on the phone (GPUI's Meta shell, ⌘/ there): summoned over any screen by the wrench at a bar's top
 * right, a sheet at the foot: Meta's last reply echoed (three lines, Show more), and a box to ask it; what you sent
 * stays there dim with working dots till it answers. Dragged up, it's Meta in full (its screen); down, or a tap off
 * it, it's put away. */
object MetaShell {
    val open = mutableStateOf(false)
    val sent = mutableStateOf<String?>(null) // (what you asked from the shell, shown dim while Meta works on it)
    val draft = mutableStateOf("") // (what's written in its box: kept while it's put away)

    fun toggle() { open.value = !open.value }
}

/** The bars' wrench (top right, before ☰): the Meta shell shown or put away. */
@Composable
fun MetaShellButton() {
    val c = LocalBaude.current
    IconButton(Adwaita.Meta, Wording.MetaShell.tip,
        background = if (MetaShell.open.value) c.fg.copy(alpha = 0.10f) else null) { MetaShell.toggle() }
}

/** The sheet, over whatever's up (MainActivity's): full opens Meta's own screen; chatHost, the chat that's open's host
 * (Meta run there, where it can be: as MetaPage picks it). */
@Composable
fun BoxScope.MetaShellSheet(chatHost: String?, full: () -> Unit) {
    if (!MetaShell.open.value) return
    val c = LocalBaude.current
    Mesh.tick.value
    val up = Mesh.reached("app_tools")
    LaunchedEffect(up, chatHost) { // (as MetaPage: a host it's on kept; else the chat's, else the first that's up)
        val on = Meta.host.value
        if (on == null || !Meta.hasSession && up.none { it.first == on })
            (up.firstOrNull { it.first == chatHost } ?: up.firstOrNull())?.let { Meta.host.value = it.first }
    }
    LaunchedEffect(Meta.host.value, Meta.version.value) {
        if (Meta.chat.sid.isEmpty()) Meta.host.value?.let { Meta.chat.hostId = it }
    }
    val working = Meta.chat.thinking.value
    LaunchedEffect(working) { if (!working) MetaShell.sent.value = null } // (its turn ended, however: no longer shown)
    val reply = Meta.chat.lines.lastOrNull { it.kind == "bot" }?.text
    var more by remember { mutableStateOf(false) }
    var text by MetaShell.draft
    var pulled by remember { mutableFloatStateOf(0f) } // (px: dragged, up negative)
    val far = with(LocalDensity.current) { 96.dp.toPx() }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val close = { MetaShell.open.value = false; pulled = 0f }
    CloseDictationWith(MetaShell) // (put away mid-dictation: stopped, its words kept in the draft)
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var afterMic by remember { mutableStateOf<(() -> Unit)?>(null) }
    val mic = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) afterMic?.invoke() else toast(Wording.Voice.microphoneDenied)
        afterMic = null
    }
    fun dictate() {
        val go: () -> Unit = { Dictation(ctx, MetaShell, text = { text }, write = { text = it }) { why -> why?.let { toast(it) } }.start(); focus.requestFocus() }
        if (androidx.core.content.ContextCompat.checkSelfPermission(ctx, android.Manifest.permission.RECORD_AUDIO) ==
            android.content.pm.PackageManager.PERMISSION_GRANTED) go()
        else { afterMic = go; mic.launch(android.Manifest.permission.RECORD_AUDIO) }
    }
    androidx.activity.compose.BackHandler { close() } // (Back puts it away, before it goes back a screen)
    val send = {
        val t = text.trim()
        if (t.isNotEmpty() && Meta.host.value == null) toast(Wording.MetaShell.noHost)
        else if (t.isNotEmpty()) {
            Meta.chat.sender?.invoke(t, emptyList())
            MetaShell.sent.value = t
            text = ""
            more = false
        }
    }
    // (off the sheet: a faint shade, a tap there puts it away)
    Box(Modifier.fillMaxSize().background(c.fg.copy(alpha = 0.08f))
        .clickable(remember { MutableInteractionSource() }, indication = null) { close() })
    Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth()
        .offset { IntOffset(0, pulled.coerceAtLeast(0f).roundToInt()) }
        .clip(RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp)).background(c.frame)
        .border(1.dp, c.border, RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp))
        .clickable(remember { MutableInteractionSource() }, indication = null) {} // (a tap on it stays on it)
        // (the keyboard's or the navigation bar's room, whichever's more: never both)
        .windowInsetsPadding(androidx.compose.foundation.layout.WindowInsets.Companion.ime.union(androidx.compose.foundation.layout.WindowInsets.Companion.navigationBars))) {
        // (the handle and the echo: what's dragged; up past far, Meta in full; down past it, away)
        Column(Modifier.fillMaxWidth().draggable(rememberDraggableState { pulled += it }, Orientation.Vertical,
            onDragStopped = {
                when {
                    pulled < -far || it < -2400f -> { close(); full() } // (or flicked up)
                    pulled > far || it > 2400f -> close()
                    else -> pulled = 0f
                }
            })) {
            // (dragged up: the sheet grows under the finger)
            Spacer(Modifier.height(with(LocalDensity.current) { (-pulled).coerceAtLeast(0f).toDp() }))
            Box(Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 4.dp), contentAlignment = Alignment.Center) {
                Box(Modifier.width(36.dp).height(4.dp).clip(RoundedCornerShape(2.dp)).background(c.dim.copy(alpha = 0.4f)))
            }
            if (pulled < 0f) Text(if (pulled < -far) Wording.MetaShell.letGoFull else Wording.MetaShell.dragFull,
                style = Type.caption, color = c.dim, modifier = Modifier.align(Alignment.CenterHorizontally))
            if (reply != null) {
                val line = with(LocalDensity.current) { Tokens.Font.bodyLine.toDp() }
                Box(Modifier.fillMaxWidth().padding(horizontal = 14.dp)
                    .heightIn(max = if (more) 320.dp else line * 3 + 2.dp).clip(RoundedCornerShape(0.dp))
                    .then(if (more) Modifier.verticalScroll(rememberScrollState()) else Modifier)) {
                    MarkdownView(reply, under = c.frame)
                }
                Text(if (more) Wording.Inbox.showLess else Wording.Git.showMore, style = Type.caption, color = c.dim,
                    modifier = Modifier.padding(start = 14.dp, top = 2.dp).clickable { more = !more })
            }
        }
        // (Meta couldn't start or send: said over the box, as a chat's)
        Meta.chat.said.value?.let { Text(it, style = Type.caption, color = c.dim, modifier = Modifier.padding(horizontal = 14.dp)) }
        // (the box: Meta's mark at its left; what you sent dim with the dots till it answers)
        Row(Modifier.fillMaxWidth().padding(10.dp).clip(RoundedCornerShape(Gap.composerRadius)).background(c.card)
            .border(1.dp, c.rule, RoundedCornerShape(Gap.composerRadius)).padding(start = 10.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Adwaita.Meta, null, tint = c.dim, modifier = Modifier.size(16.dp.icon))
            Box(Modifier.weight(1f)) {
                val sent = MetaShell.sent.value
                if (text.isEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(if (working && sent != null) sent else Wording.MetaShell.ask, style = Type.body, color = c.dim,
                        maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    if (working) { Spacer(Modifier.width(6.dp)); WorkingDots(true) }
                }
                BasicTextField(text, { text = it }, textStyle = Type.body.copy(color = c.fg), cursorBrush = SolidColor(c.fg),
                    maxLines = 6, keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { send() }),
                    modifier = Modifier.fillMaxWidth().focusRequester(focus).onPreviewKeyEvent { e ->
                        // (Enter sends, Shift+Enter a line, as GPUI's shell)
                        if (e.key == androidx.compose.ui.input.key.Key.Enter && !e.isShiftPressed) {
                            if (e.type == androidx.compose.ui.input.key.KeyEventType.KeyDown) send(); true
                        } else false
                    })
            }
            HoldSend(enabled = text.isNotBlank() && Meta.host.value != null, tint = c.fg, fill = c.fg.copy(alpha = 0.10f),
                dictating = Dictating.now.value != null, send = { send() }, stopDictating = { Dictating.now.value?.stop() },
                canCall = false, released = { tier -> if (tier == Hold.Dictate) dictate() })
        }
    }
}
