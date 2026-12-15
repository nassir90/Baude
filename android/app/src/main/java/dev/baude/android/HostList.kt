package dev.baude.android

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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

/** One host (or a filter's item) in the host list: its key, its name, its icon (none: a filter's value), greyed. */
data class HostItem(val key: String, val name: String, val icon: ImageVector? = null, val dim: Boolean = false)

/** A host's item: this phone's icon for this phone, a server's for another host; greyed while it's out of reach. */
fun hostItem(id: String, name: String = Mesh.label(id)): HostItem =
    HostItem(id, name, if (id == "phone") Adwaita.Phone else Adwaita.NetworkServer, dead(id))

/** The picks after key's tapped (several: a long-press adds or takes it out, the desktop's Shift/⌘-click; a tap picks
 * it alone, or, the only one picked, none: all), as the desktop's filter lists pick (desktop::pick_filter). */
fun pickHost(picks: Set<String>, key: String, additive: Boolean): Set<String> = when {
    additive -> if (key in picks) picks - key else picks + key
    picks == setOf(key) -> emptySet()
    else -> setOf(key)
}

/** The one host list (the desktop's host_list, frontend-gpui host_list.rs, its measures: its Hosts filter, New session's
 * host, ☰'s carets, a browser's host, a subscription's), in a popover 236 wide: a search over the hosts always at its
 * top, each row its icon and name, lit while it's picked (the accent at 0.18); no ticks, no All row. A tap picks one
 * (and the popover's closed by its caller); where several may be (a filter), a long-press adds one (the desktop's
 * Shift/⌘). pick(key, additive). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ColumnScope.HostList(items: List<HostItem>, picked: Set<String>, several: Boolean, hint: String = Wording.Subscriptions.searchHosts,
                         pick: (String, Boolean) -> Unit) {
    val c = LocalBaude.current
    var query by remember { mutableStateOf("") }
    Column(Modifier.width(236.dp).padding(horizontal = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        SearchField(query, { query = it }, hint, Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 4.dp))
        val q = query.trim().lowercase()
        for (item in items.filter { q.isEmpty() || q in it.name.lowercase() }) {
            val lit = item.key in picked
            Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(6.dp))
                .background(if (lit) c.accentBg.copy(alpha = 0.18f) else androidx.compose.ui.graphics.Color.Transparent)
                .combinedClickable(onClick = { pick(item.key, false) }.tapping(item.name, kind = "menu"), onLongClick = if (several) ({ pick(item.key, true) }) else null)
                .padding(horizontal = 8.dp, vertical = 7.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                item.icon?.let { Icon(it, null, tint = if (item.dim) c.dim else c.fg, modifier = Modifier.size(16.dp.icon)) }
                Text(item.name, style = Type.body, color = if (item.dim) c.dim else c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f))
            }
        }
    }
}
