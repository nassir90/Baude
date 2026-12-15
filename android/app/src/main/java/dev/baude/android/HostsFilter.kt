package dev.baude.android

import android.content.Context
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** The hosts a Settings page shows, as picked in its Hosts filter (hostfilter.HostsFilter, the desktop's), kept under
 * its key: null, the host picked beside New session; "all", every one; else those picked. */
object HostPicks {
    private fun prefs(ctx: Context) = ctx.getSharedPreferences("host_picks", Context.MODE_PRIVATE)
    fun get(ctx: Context, key: String): Set<String>? = prefs(ctx).getString(key, null)?.let { v ->
        if (v.isEmpty()) emptySet() else v.split("\n").toSet() }
    fun set(ctx: Context, key: String, v: Set<String>?) = prefs(ctx).edit().apply {
        if (v == null) remove(key) else putString(key, v.joinToString("\n")) }.apply()

    /** The hosts shown, of all, as picks says (default: the host picked beside New session). */
    fun shown(picks: Set<String>?, all: List<String>, default: String?, every: Boolean = false): List<String> = when {
        picks == null && every -> all // (nothing picked yet, where every host's the start: the Inbox's Running)
        picks == null -> listOfNotNull(default?.takeIf { it in all } ?: all.firstOrNull())
        "all" in picks -> all
        every && all.none { it in picks } -> all // (those picked all gone: none picked, so all, not an empty list)
        else -> all.filter { it in picks }
    }
}

/** A Settings page's Hosts filter at its top (the desktop's hostfilter.HostsFilter, BaudeInternal#318): the hosts shown
 * (All hosts, or their names), the one host list to pick them (a tap: that host alone; a long-press adds one, the list
 * kept open; none picked, all of them); kept under key.
 * The hosts shown, for the page to draw a section for each. */
@Composable
fun HostsFilter(key: String, all: List<String>, default: String?, every: Boolean = false,
                label: (String) -> String = { Mesh.label(it) }, allWord: String = Wording.Subscriptions.allHosts,
                noneWord: String = Wording.Subscriptions.noHosts, bare: Boolean = false, hosts: Boolean = true,
                hint: String = Wording.Subscriptions.searchHosts,
                changed: (Set<String>?) -> Unit = {}): List<String> {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    var picks by remember(key) { mutableStateOf(HostPicks.get(ctx, key)) }
    val shown = HostPicks.shown(picks, all, default, every)
    fun pick(p: Set<String>?) { picks = p; HostPicks.set(ctx, key, p); changed(p) }
    var open by remember { mutableStateOf(false) }
    Row((if (bare) Modifier else Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp)),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (!bare) Spacer(Modifier.weight(1f))
        Box {
            val everyOne = picks?.contains("all") == true || every && (picks == null || all.none { it in picks!! })
            // (bare, a search's filter (the Inbox's, the sidebar's): its All word, with how many are picked, and ▾, as
            // the desktop's filter_label; else the picked by name)
            if (bare) Row(Modifier.clip(RoundedCornerShape(6.dp)).clickable { open = true }.padding(horizontal = 6.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(if (everyOne) allWord else "$allWord (${shown.size})", style = Type.caption, color = c.dim, maxLines = 1)
                Icon(Adwaita.PanDown, null, tint = c.dim, modifier = Modifier.size(14.dp.icon))
            }
            else Text(if (everyOne) allWord else shown.joinToString(", ") { label(it) }.ifBlank { noneWord },
                style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 200.dp).clip(RoundedCornerShape(6.dp)).clickable { open = true }
                    .padding(horizontal = 8.dp, vertical = 8.dp))
            Popover(open, { open = false }) {
                // (the one host list: a tap shows that host alone, a long-press adds one; none picked, all of them)
                val lit = if (everyOne) emptySet() else shown.toSet()
                HostList(all.map { if (hosts) hostItem(it, label(it)) else HostItem(it, label(it)) }, lit, several = true, hint = hint) { h, more ->
                    val next = pickHost(lit, h, more)
                    pick(if (next.isEmpty() || next.containsAll(all)) setOf("all") else next)
                    if (!more) open = false
                }
            }
        }
    }
    return shown
}
