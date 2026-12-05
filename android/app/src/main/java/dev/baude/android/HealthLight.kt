package dev.baude.android

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.json.JSONObject
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** A recent notice shown by the app (mirroring desktop widgets.TOAST_LOG). */
data class HealthNotice(val atMs: Long, val text: String)

/** Thread-safe log of the notices (toasts) shown lately by the app, capped at RECENT_MOST (mirroring desktop
 * widgets.TOAST_LOG / healthlight.RECENT_MOST). */
object HealthNotices {
    const val RECENT_MOST = 30
    private val lock = Any()
    private val entries = ArrayDeque<HealthNotice>()
    private val snapshot = mutableStateOf<List<HealthNotice>>(emptyList())

    fun record(text: String, atMs: Long = System.currentTimeMillis()) {
        val clean = text.trim()
        if (clean.isEmpty()) return
        val copy = synchronized(lock) {
            entries.addLast(HealthNotice(atMs, clean))
            while (entries.size > RECENT_MOST) entries.removeFirst()
            entries.asReversed().toList()
        }
        snapshot.value = copy
    }

    /** Recent notices, newest first, up to RECENT_MOST. */
    fun recent(): List<HealthNotice> = snapshot.value

    internal fun clear() {
        synchronized(lock) { entries.clear() }
        snapshot.value = emptyList()
    }
}

/** A short (or long) note, as Baude's toast; recorded in HealthNotices for the Health Light's Recent list unless
 * log is false (hover-style tooltips on long-press). */
fun toast(text: String, long: Boolean = false, log: Boolean = true, ctx: Context = Mesh.app) {
    if (log) HealthNotices.record(text)
    val duration = if (long) Toast.LENGTH_LONG else Toast.LENGTH_SHORT
    val show = { Toast.makeText(ctx, text, duration).show() }
    if (Looper.myLooper() == Looper.getMainLooper()) show() else Handler(Looper.getMainLooper()).post(show)
}

/** One reached host's health snapshot for the Health Light dialog. */
internal data class HostHealth(
    val id: String,
    val name: String,
    val items: List<Msg.HealthItem>,
    val memory: JSONObject?,
) {
    val hasMemory: Boolean get() = (memory?.opt("total") as? Number)?.let { it.toLong() > 0L } == true
}

/** Reached hosts reporting health items or memory totals: hosts with items first, preserving Mesh.reached order. */
internal fun reachedHealth(): List<HostHealth> {
    val out = ArrayList<HostHealth>()
    for ((id, label) in Mesh.reached()) {
        val info = Mesh.conn(id)?.info ?: Mesh.infos[id]
        val health = info?.health ?: continue
        val items = health.items.orEmpty()
        val mem = health.memory
        val host = HostHealth(id, info.name?.ifBlank { null } ?: label, items, mem)
        if (items.isNotEmpty() || host.hasMemory) out.add(host)
    }
    return out.sortedBy { it.items.isEmpty() }
}

/** The muted engine-light button at Home's top-left (matching desktop healthlight.py): warning sign when any reached
 * host has health items, recent-notices sign otherwise; tapping opens the Health / Recent dialog. */
@Composable
fun HealthLight() {
    Mesh.tick.value
    val hosts = reachedHealth()
    val count = hosts.sumOf { it.items.size }
    val tip = if (count > 0) Wording.Health.tipItems(n = count) else Wording.Health.tip
    var open by remember { mutableStateOf(false) }
    IconButton(
        icon = if (count > 0) Adwaita.DialogWarning else Adwaita.DocumentOpenRecent,
        label = tip,
        tip = tip,
        onClick = { open = true },
    )
    if (open) HealthDialog(hosts = hosts, dismiss = { open = false })
}

/** The Health & Recent dialog: each reached host with health items or memory totals, then Recent notices. Opening
 * tells any host with an OOM item that it was seen (health_seen). */
@Composable
internal fun HealthDialog(hosts: List<HostHealth>, dismiss: () -> Unit) {
    val c = LocalBaude.current
    val shown = remember { hosts } // (kept till closed so an acknowledged OOM row stays readable, as desktop's popover)
    LaunchedEffect(Unit) {
        for (h in shown) {
            if (h.items.any { it.kind == "oom" }) {
                Mesh.conn(h.id)?.request(Msg.HealthSeen(kind = "oom").json()) {}
            }
        }
    }
    val recent = HealthNotices.recent()
    AlertDialog(
        onDismissRequest = dismiss,
        confirmButton = { Button(Wording.Common.close, onClick = dismiss) },
        text = {
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 3.dp, vertical = 4.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                shown.forEachIndexed { i, h ->
                    if (i > 0) Spacer(Modifier.height(4.dp))
                    Text(Wording.Health.title(host = h.name), style = Type.bold, color = c.fg)
                    if (h.items.isNotEmpty()) {
                        BoxedList(h.items, "", inset = 0.dp) { item -> HealthItemRow(item) }
                    }
                    if (h.hasMemory) {
                        val mem = h.memory!!
                        Text(
                            Wording.Health.memoryLine(
                                host = formatBytes(mem.opt("host") as? Number, ByteStyle.MEMORY),
                                agents = formatBytes(mem.opt("agents") as? Number, ByteStyle.MEMORY),
                                total = formatBytes(mem.opt("total") as? Number, ByteStyle.MEMORY),
                            ),
                            style = Type.caption,
                            color = c.dim,
                        )
                    }
                }
                if (shown.isNotEmpty()) Spacer(Modifier.height(4.dp))
                Text(Wording.Health.recent, style = Type.bold, color = c.fg)
                if (recent.isEmpty()) {
                    Text(Wording.Health.nothingYet, style = Type.body, color = c.dim)
                } else {
                    BoxedList(recent, "", inset = 0.dp) { notice ->
                        ActionRow(notice.text, formatNoticeWhen(notice.atMs), titleLines = 3)
                    }
                }
            }
        },
        containerColor = c.dialog,
    )
}

@Composable
private fun HealthItemRow(item: Msg.HealthItem) {
    val c = LocalBaude.current
    val kind = item.kind
    val (title, subtitle) = when (kind) {
        "memory" -> Wording.Health.memoryPressure to null
        "disk" -> Wording.Health.diskPressure to Wording.Health.diskFree(free = formatBytes(item.free, ByteStyle.MEMORY))
        else -> Wording.Health.oom(time = item.at?.let { formatOomTime(it.toLong()) }.orEmpty()).trimEnd() to null
    }
    val icon = if (kind == "disk") Adwaita.DriveHarddisk else Adwaita.DialogWarning
    ActionRow(
        title = title,
        subtitle = subtitle,
        titleLines = 2,
        prefix = { Icon(icon, null, tint = c.fg, modifier = Modifier.size(16.dp.icon)) },
    )
}

internal fun formatOomTime(epochSeconds: Long, zone: ZoneId = ZoneId.systemDefault()): String =
    Instant.ofEpochSecond(epochSeconds).atZone(zone).format(DateTimeFormatter.ofPattern("HH:mm", Locale.ENGLISH))

internal fun formatNoticeWhen(atMs: Long, today: LocalDate = LocalDate.now(), zone: ZoneId = ZoneId.systemDefault()): String {
    val zoned = Instant.ofEpochMilli(atMs).atZone(zone)
    val pattern = if (zoned.toLocalDate() == today) "HH:mm" else "d MMM, HH:mm"
    return zoned.format(DateTimeFormatter.ofPattern(pattern, Locale.ENGLISH))
}
