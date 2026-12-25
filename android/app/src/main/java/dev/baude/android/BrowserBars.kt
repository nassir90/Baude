package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// An Emission window's bars, as the phone's browser has them: back, forward, reload (a stop while
// a page loads), the address, a new tab and the profile, in an Adw.HeaderBar's place on the frame; under it the tabs'
// strip (Adw.TabBar's: every tab, each as wide as the others, the one in front raised with its close), a page's
// progress along its foot. The window's own close is the phone's back.

/** The bar: Emission's own, its parts in its order. go: the address typed (activated, as its entry is). */
@Composable
fun EmissionBar(b: Browser, profile: String, profileMenu: () -> Unit, menu: @Composable () -> Unit, exitNode: @Composable () -> Unit, go: (String) -> Unit, nav: (String) -> Unit, newTab: () -> Unit) {
    val c = LocalBaude.current
    Row(
        Modifier.fillMaxWidth().background(c.frame).statusBarsPadding().height(Gap.bar).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        IconButton(Adwaita.GoPrevious, Wording.Browser.back, enabled = b.canBack.value) { nav("back") }
        IconButton(Adwaita.GoNext, Wording.Browser.forward, enabled = b.canForward.value) { nav("forward") }
        if (b.loading.value) IconButton(Adwaita.WindowClose, Wording.Common.stop) { nav("stop") }
        else IconButton(Adwaita.ViewRefresh, Wording.Browser.reload) { nav("reload") }
        AddressField(b.shownUrl.value, go, Modifier.weight(1f))
        IconButton(Adwaita.TabNew, Wording.Browser.newTab, onClick = newTab)
        exitNode()
        Box { // (menu: the profile's, dropped from its name)
        menu()
        Row(Modifier.heightIn(min = Gap.barButton).clickable(onClick = profileMenu).padding(horizontal = 8.dp), // (who: the profile's, the Bot's
            verticalAlignment = Alignment.CenterVertically) {                        // own, shown not changed here)
            Text(profile, style = Type.bold, color = c.fg.copy(alpha = c.fg.alpha * 0.5f), maxLines = 1,
                overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 96.dp))
            Icon(Adwaita.PanDown, null, tint = c.fg.copy(alpha = c.fg.alpha * 0.5f),
                modifier = Modifier.size(16.dp.icon))
        }
        }
    }
}

/** Shared Cmd+L / Ctrl+L dispatch for whichever Emission AddressField is currently active on screen (BrowserActivity or
 * MainActivity's BrowserPage), even while a WebView or non-focusable streamed page is shown (BaudeInternal#550). */
object AddressShortcut {
    private val targets = mutableListOf<() -> Unit>()

    fun push(action: () -> Unit) { targets += action }
    fun pop(action: () -> Unit) { targets.remove(action) }

    fun handle(event: android.view.KeyEvent): Boolean {
        val target = targets.lastOrNull() ?: return false
        if (event.action == android.view.KeyEvent.ACTION_DOWN && event.keyCode == android.view.KeyEvent.KEYCODE_L &&
            (event.isMetaPressed || event.isCtrlPressed) && !event.isAltPressed && !event.isShiftPressed) {
            target()
            return true
        }
        return false
    }
}

/** Shared Emission address entry (used by EmissionBar and BrowserPage): shows the tab's URL until focused, selects all
 * on focus (and on repeat Cmd+L / Ctrl+L while already focused), and clears focus on Go/Enter. */
@Composable
fun AddressField(url: String, go: (String) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val c = LocalBaude.current
    val focus = LocalFocusManager.current
    val requester = remember { FocusRequester() }
    var typing by remember { mutableStateOf(false) }
    var value by remember { mutableStateOf(TextFieldValue(url)) }
    LaunchedEffect(url, typing) { if (!typing && value.text != url) value = TextFieldValue(url) }
    DisposableEffect(enabled) {
        val action: () -> Unit = {
            value = value.copy(selection = TextRange(0, value.text.length))
            runCatching { requester.requestFocus() }
        }
        if (enabled) AddressShortcut.push(action)
        onDispose { AddressShortcut.pop(action) }
    }
    Box(modifier.widthIn(min = 74.dp).height(Gap.barButton).clip(RoundedCornerShape(8.dp))
        .background(c.fg.copy(alpha = 0.09f)).padding(horizontal = 9.dp), contentAlignment = Alignment.CenterStart) {
        if (value.text.isEmpty()) Text(Wording.Browser.address, style = Type.body, color = c.dim, maxLines = 1,
            overflow = TextOverflow.Ellipsis)
        BasicTextField(value, { value = it }, enabled = enabled, singleLine = true, textStyle = Type.body.copy(color = c.fg),
            cursorBrush = SolidColor(c.accentBg),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = {
                if (value.text.isNotBlank()) go(value.text.trim())
                focus.clearFocus()
            }),
            modifier = Modifier.fillMaxWidth().focusRequester(requester)
                .onFocusChanged {
                    val now = it.isFocused
                    if (now && !typing) value = value.copy(selection = TextRange(0, value.text.length))
                    typing = now
                })
    }
}

/** The tabs' strip (Adw.TabBar's: clean borderless pills, each as wide as the others and at least TAB_MIN, scrolled
 * sideways once they don't fit; active tab filled with a close button, optional loading progress bar along the foot). */
@Composable
fun TabStrip(
    tabs: List<Shown>,
    selected: String?,
    pick: (String) -> Unit,
    close: (String) -> Unit,
    enabled: Boolean = true,
    loading: Boolean = false,
    progress: Float = 0f,
    autohide: Boolean = false,
) {
    if (autohide && tabs.size <= 1) return
    val c = LocalBaude.current
    val ink = if (enabled) c.fg else c.fg.copy(alpha = 0.45f)
    BoxWithConstraints(Modifier.fillMaxWidth().background(c.frame)) {
        val n = tabs.size.coerceAtLeast(1)
        val wide = maxOf(TAB_MIN, (maxWidth - 12.dp - 6.dp * (n - 1)) / n)
        val strip = rememberStrip(tabs.indexOfFirst { it.id == selected }) // (the tab in front in view)
        Row(Modifier.fillMaxWidth().horizontalScroll(strip.scroll).padding(horizontal = 6.dp, vertical = 3.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            tabs.forEachIndexed { i, t ->
                val front = t.id == selected
                Row(
                    Modifier.width(wide).then(strip.item(i)).height(Gap.barButton).clip(RoundedCornerShape(8.dp))
                        .then(if (front) Modifier.background(c.fg.copy(alpha = 0.1f)) else Modifier)
                        .then(if (t.acting) Modifier.agentGlow(c.accentBg) else Modifier)
                        .clickable(enabled = enabled) { pick(t.id) }.padding(start = 8.dp, end = 3.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (t.loading) CircularProgressIndicator(Modifier.size(14.dp.icon), color = ink, strokeWidth = 1.5.dp)
                    else Spacer(Modifier.size(14.dp.icon))
                    Text(t.label, style = Type.caption.copy(fontSize = 13.sp), color = ink, maxLines = 1,
                        overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center,
                        modifier = Modifier.weight(1f).padding(horizontal = 4.dp))
                    if (front) Box(Modifier.size(26.dp).clip(RoundedCornerShape(13.dp))
                        .clickable(enabled = enabled) { close(t.id) },
                        contentAlignment = Alignment.Center) {
                        Icon(Adwaita.WindowClose, Wording.BotBrowser.closeTab, tint = ink, modifier = Modifier.size(16.dp.icon))
                    } else Spacer(Modifier.size(26.dp))
                }
            }
        }
        if (loading) Box(Modifier.align(Alignment.BottomStart).fillMaxWidth(progress.coerceIn(0.05f, 1f))
            .height(3.dp).background(c.accentBg)) // (the osd progress bar: over the strip's foot, the page not moved)
    }
}

@Composable
fun TabStrip(b: Browser, pick: (String) -> Unit, close: (String) -> Unit) = TabStrip(
    tabs = b.strip,
    selected = b.selected.value,
    pick = pick,
    close = close,
    loading = b.loading.value,
    progress = b.progress.value,
)

/** The tab a Bot's at its tools in: a glow inside its edge in the accent, as the page's edges glow
 * (.tab-agent-glow, BaudeInternal#483): a faint line at the edge and a few softer ones in from it. */
private fun Modifier.agentGlow(accent: Color) = drawWithContent {
    drawContent()
    val r = 8.dp.toPx()
    for ((i, a) in listOf(0.6f, 0.32f, 0.16f, 0.07f).withIndex()) {
        val inset = i * 1.5.dp.toPx() + 0.5.dp.toPx()
        drawRoundRect(accent.copy(alpha = a), topLeft = androidx.compose.ui.geometry.Offset(inset, inset),
            size = androidx.compose.ui.geometry.Size(size.width - inset * 2, size.height - inset * 2),
            cornerRadius = androidx.compose.ui.geometry.CornerRadius(maxOf(0f, r - inset)),
            style = androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx()))
    }
}

private val TAB_MIN = 120.dp // (a tab's least width, as Adw.TabBar's)

/** What the pages wait on, each a card: answered here, or by the Bot. */
@Composable
fun PromptCards(b: Browser, answer: (org.json.JSONObject) -> Unit) {
    val c = LocalBaude.current
    if (b.asking.isEmpty()) return
    Column(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        for (p in b.prompts(null)) {
            val kind = p.optString("kind")
            val fields = remember(p.optString("id")) {
                when (kind) {
                    "prompt" -> linkedMapOf("text" to mutableStateOf(p.optString("default")))
                    "sign_in" -> linkedMapOf("user" to mutableStateOf(""), "password" to mutableStateOf(""))
                    else -> linkedMapOf()
                }
            }
            Column(Modifier.padding(top = 4.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.card)
                .padding(horizontal = 8.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                val text = when (kind) {
                    "sign_in" -> p.optString("host").ifBlank { Wording.Browser.aSite }.let { host ->
                        p.optString("realm").let { if (it.isNotBlank()) Wording.Browser.signInRealm(host = host, realm = it)
                            else Wording.Browser.signIn(host = host) } }
                    "files" -> Wording.BotBrowser.asksForFiles
                    else -> p.optString("message")
                }
                Text(text, style = Type.body, color = c.fg)
                for ((k, v) in fields) Box(Modifier.fillMaxWidth().height(Gap.barButton).clip(RoundedCornerShape(8.dp))
                    .background(c.fg.copy(alpha = 0.1f)).padding(horizontal = 9.dp), contentAlignment = Alignment.CenterStart) {
                    if (v.value.isEmpty() && k != "text") Text(if (k == "user") Wording.Browser.userName else Wording.Browser.password, style = Type.body,
                        color = c.dim)
                    BasicTextField(v.value, { v.value = it }, singleLine = true, textStyle = Type.body.copy(color = c.fg),
                        visualTransformation = if (k == "password") androidx.compose.ui.text.input.PasswordVisualTransformation()
                        else androidx.compose.ui.text.input.VisualTransformation.None,
                        cursorBrush = SolidColor(c.accentBg), modifier = Modifier.fillMaxWidth())
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.End)) {
                    if (kind != "alert") Button(Wording.Common.cancel) { answer(org.json.JSONObject().put("id", p.optString("id")).put("accept", false)) }
                    if (kind != "files") Button(Wording.Common.ok, suggested = true) {
                        answer(org.json.JSONObject().put("id", p.optString("id")).put("accept", true).apply {
                            for ((k, v) in fields) put(k, v.value)
                        })
                    }
                }
            }
        }
    }
}
