package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Open in Other Pane… (GPUI's ⌘P pane picker, on a phone): a sheet of what the other pane can show: the chat up's
 * pages, a terminal on each host (a second one beside a first), Meta, the Inbox, Home, and every chat, each with its
 * browser to show instead (two Bots' browsers side by side). The pick shown in the other pane (split if it's one). */
object PanePicker {
    val open = mutableStateOf(false)
}

@Composable
fun BoxScope.PanePickerSheet() {
    if (!PanePicker.open.value) return
    val c = LocalBaude.current
    val close = { PanePicker.open.value = false }
    androidx.activity.compose.BackHandler { close() }
    fun pick(route: List<String>) {
        close()
        Panes.split(route)?.let { toast(it) }
    }
    var query by remember { mutableStateOf("") }
    Mesh.tick.value
    val now = Panes.activeRoute() // (the pages of the chat in the pane touched last)
    Box(Modifier.fillMaxSize().background(c.fg.copy(alpha = 0.08f))
        .clickable(remember { MutableInteractionSource() }, indication = null) { close() })
    Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().heightIn(max = 560.dp).imePadding()
        .clip(RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp)).background(c.dialog)
        .border(1.dp, c.border, RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp))
        .clickable(remember { MutableInteractionSource() }, indication = null) {}
        .navigationBarsPadding().padding(vertical = 8.dp)) {
        Text(Wording.Panes.openIn.trimEnd('…'), style = Type.title, color = c.fg, modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp))
        SearchField(query, { query = it }, Wording.Panes.search, Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp))
        val q = query.trim().lowercase()
        val chats = Mesh.hosts.flatMap { h -> Mesh.sessions[h.id].orEmpty().map { h.id to it } }
            .filter { (_, s) -> s.id.orEmpty().isNotEmpty() && (q.isEmpty() || chatTitle(s).lowercase().contains(q)) }
            .sortedByDescending { (_, s) -> s.said?.toDouble() ?: s.updated?.toDouble() ?: 0.0 }
            .take(60)
        LazyColumn(Modifier.fillMaxWidth()) {
            if (q.isEmpty()) {
                if (now[0] == "chat" && now.size >= 3) {
                    item { Head(Wording.Panes.thisChat) }
                    val bot = Mesh.session(now[1], now[2])?.bot != null
                    for (p in pages(bot, now[1])) item(key = "page:" + p.key) {
                        Row2(p.icon, p.title) { pick(listOf("chat", now[1], now[2], p.key)) }
                    }
                }
                item { Head(Wording.Multiplex.terminalMenu) }
                for (h in Mesh.hosts) item(key = "term:" + h.id) {
                    Row2(Adwaita.UtilitiesTerminal, Wording.Panes.terminalOn(host = Mesh.label(h.id))) { pick(Panes.terminal(h.id)) }
                }
                item { Head(Wording.Panes.places) }
                item { Row2(Adwaita.Meta, Wording.MetaSettings.title) { pick(listOf("meta")) } }
                item { Row2(Adwaita.MailUnread, Wording.Inbox.title) { pick(listOf("inbox")) } }
            }
            item { Head(Wording.ThisPhone.chats) }
            for ((h, s) in chats) item(key = "chat:$h/${s.id}") {
                Row(Modifier.fillMaxWidth().clickable { pick(listOf("chat", h, s.id.orEmpty())) }.padding(start = 16.dp, end = 6.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                        Text(chatTitle(s), style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(Mesh.label(h), style = Type.caption, color = c.dim, maxLines = 1)
                    }
                    IconButton(Adwaita.WebBrowser, Wording.Panes.itsBrowser) { pick(listOf("chat", h, s.id.orEmpty(), "browser")) }
                }
            }
        }
    }
}

private fun chatTitle(s: Msg.Session) = s.bot?.name?.ifBlank { null } ?: s.title?.ifBlank { null } ?: Wording.Sidebar.newSession

@Composable
private fun Head(text: String) {
    Text(text, style = Type.folder.copy(fontSize = Tokens.Font.body * 0.85f), color = LocalBaude.current.dim,
        modifier = Modifier.padding(start = 16.dp, top = 10.dp, bottom = 2.dp))
}

@Composable
private fun Row2(icon: ImageVector, label: String, onClick: () -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Icon(icon, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
        Text(label, style = Type.body, color = c.fg, maxLines = 1)
    }
}
