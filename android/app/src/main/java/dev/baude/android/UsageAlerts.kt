package dev.baude.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

import java.util.Collections
import java.util.concurrent.ConcurrentHashMap

/** Usage alerts (baudelib.usagealerts, BaudeInternal#543): each reached host's subscriptions at 95% or more of a
 * whole window, not dismissed; listed in the Inbox's Warnings, each new one said once in a toast (as Baude's
 * inboxview.usage_alerts and usage_alert_line). */
object UsageAlerts {
    private val said = Collections.newSetFromMap(ConcurrentHashMap<String, Boolean>()) // (said in a toast, this run: each once)

    fun all(): List<Pair<String, Msg.UsageAlert>> = Mesh.infos.keys.toList().filter { Mesh.reach(it) == "up" }
        .flatMap { h -> Mesh.infos[h]?.usageAlerts.orEmpty().map { h to it } }

    /** Work is at 96% of its weekly limit · resets Fri 06:00 · 2 chats on it. */
    fun line(a: Msg.UsageAlert, chats: Boolean = true): String {
        val words = mutableListOf(if (a.window == "five_hour") Wording.UsageAlerts.fiveHour(name = a.name.orEmpty(), percent = a.percent ?: 0.0)
            else Wording.UsageAlerts.sevenDay(name = a.name.orEmpty(), percent = a.percent ?: 0.0))
        a.resets?.let { at ->
            val zoned = java.time.Instant.ofEpochSecond(at.toLong()).atZone(java.time.ZoneId.systemDefault())
            val clock = if (android.text.format.DateFormat.is24HourFormat(Mesh.app)) "HH:mm" else "h:mm a"
            val today = zoned.toLocalDate() == java.time.LocalDate.now()
            words += Wording.UsageAlerts.resets(time = zoned.format(java.time.format.DateTimeFormatter.ofPattern(if (today) clock else "EEE $clock")))
        }
        if (chats) words += Wording.UsageAlerts.chats(n = a.chats ?: 0)
        return words.joinToString(" · ")
    }

    /** A host's listing in: its new alerts said, once each. */
    fun listed(hostId: String, info: Msg.Info) {
        for (a in info.usageAlerts.orEmpty()) if (said.add("$hostId/${a.key}/${a.window}/${a.resets}")) toast(line(a, chats = false))
    }

    fun dismiss(hostId: String, a: Msg.UsageAlert) {
        Mesh.conn(hostId)?.request(Msg.UsageAlertDismiss(key = a.key.orEmpty(), window = a.window.orEmpty(), resets = a.resets).json()) {}
    }
}

/** A usage alert in the Inbox's Warnings: its sign, its words, Dismiss (gone from every app's Inbox till it resets). */
@Composable
fun UsageAlertRow(hostId: String, a: Msg.UsageAlert) {
    val c = LocalBaude.current
    Row(Modifier.padding(start = Gap.inside + 8.dp, end = Gap.inside, top = 2.dp, bottom = 2.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(Adwaita.DialogWarning, null, tint = c.fg, modifier = Modifier.size(16.dp))
        Text(UsageAlerts.line(a), style = Type.body, color = c.fg, modifier = Modifier.weight(1f))
        Button(Wording.CodeApart.dismiss) { UsageAlerts.dismiss(hostId, a) }
    }
}
