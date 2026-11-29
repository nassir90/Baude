package dev.baude.android.screenshots

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.github.takahirom.roborazzi.captureRoboImage
import dev.baude.android.ActionRow
import dev.baude.android.Adwaita
import dev.baude.android.Bar
import dev.baude.android.BaudeTheme
import dev.baude.android.BoxedList
import dev.baude.android.IconButton
import dev.baude.android.LocalBaude
import dev.baude.android.Mesh
import dev.baude.android.Settings
import dev.baude.android.SwitchRow
import dev.baude.android.Type
import dev.baude.android.modelLogo
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import kotlin.math.floor
import androidx.compose.material3.Icon
import androidx.compose.foundation.layout.size
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Mockups for many subscriptions (the owner's "cope with a large amount of subs"): mockups/subs_ideas.py's four
 * directions on the phone, drawn with the app's own parts (Bar, BoxedList, ActionRow, SwitchRow, its colours and
 * type). A render rig, not tests: app/build/screenshots/dark/subs-<n>.png. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h1800dp-night-xxhdpi")
class SubsIdeas {
    private lateinit var activity: ComponentActivity

    @Before fun up() {
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Settings.appearance.value = "dark"
        Settings.textScale.value = 1f
        Settings.globalScale.value = 1f
    }

    private fun render(name: String, page: @Composable () -> Unit) {
        activity.setContent {
            BaudeTheme {
                val c = LocalBaude.current
                Column(Modifier.fillMaxSize().background(c.frame)) {
                    Bar("Settings", start = { IconButton(Adwaita.GoPrevious, "Back") {} })
                    Column(Modifier.fillMaxWidth()) { page() }
                }
            }
        }
        settle()
        activity.window.decorView.captureRoboImage("build/screenshots/dark/$name.png")
    }

    @Test fun ledger() = render("subs-a") { Ledger() }
    @Test fun pools() = render("subs-b") { Pools() }
    @Test fun resetAware() = render("subs-c") { ResetAware() }
    @Test fun lanes() = render("subs-d") { Lanes() }
}

private data class Sub(val p: String, val name: String, val host: String, val five: Int, val week: Int, val resets: String)

private val TITLE = mapOf("claude" to "Claude", "codex" to "Codex", "antigravity" to "Antigravity")
private val SUBS = listOf(
    Sub("claude", "Work", "workshop", 92, 71, "40 min"), Sub("claude", "Home", "workshop", 12, 38, "3 h"),
    Sub("claude", "Team A", "lab", 100, 64, "1 h 12 min"), Sub("claude", "Team B", "lab", 45, 88, "2 h"),
    Sub("claude", "Spare", "studio", 3, 9, "4 h"), Sub("claude", "Night", "studio", 0, 22, "5 h"),
    Sub("codex", "Personal", "workshop", 30, 40, "4 h"), Sub("codex", "Pro", "lab", 100, 100, "3 h"),
    Sub("antigravity", "Ultra", "studio", 20, 35, "5 h"), Sub("antigravity", "CLI default", "lab", 55, 60, "2 h"))
private fun named(vararg n: String) = n.map { w -> SUBS.first { it.name == w } }

@Composable
private fun Track(fraction: Float, modifier: Modifier = Modifier) {
    val c = LocalBaude.current
    Box(modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(50)).background(c.fg.copy(alpha = 0.15f))) {
        Box(Modifier.fillMaxWidth(fraction.coerceIn(0f, 1f)).fillMaxHeight().clip(RoundedCornerShape(50)).background(c.accentBg))
    }
}

@Composable
private fun MiniBar(name: String, pct: Int, modifier: Modifier = Modifier) {
    val c = LocalBaude.current
    Column(modifier, verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Row { Text(name, style = Type.caption, color = c.fg, modifier = Modifier.weight(1f)); Text("$pct%", style = Type.caption, color = c.dim) }
        Track(pct / 100f)
    }
}

@Composable
private fun Tag(text: String, accent: Boolean = false) {
    val c = LocalBaude.current
    Text(text, style = Type.caption, color = if (accent) c.accent else c.dim)
}

/** A subscription as a compact row: name and tag, host · provider · resets, two short bars side by side. */
@Composable
private fun SubRow(s: Sub, tag: String? = null, accent: Boolean = false, provider: Boolean = true) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxWidth().padding(start = 12.dp, top = 6.dp, bottom = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(s.name, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (tag != null) Tag(tag, accent)
                }
                Text(listOfNotNull(s.host, TITLE[s.p].takeIf { provider }, "resets in ${s.resets}").joinToString(" · "),
                    style = Type.caption, color = c.dim, maxLines = 1)
            }
            IconButton(Adwaita.ViewMore, "More") {}
        }
        Row(Modifier.padding(end = 14.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            MiniBar("5 h", s.five, Modifier.weight(1f))
            MiniBar("Week", s.week, Modifier.weight(1f))
        }
    }
}

@Composable
private fun Heading(text: String, sub: String? = null) {
    val c = LocalBaude.current
    Column(Modifier.padding(start = 14.dp, end = 10.dp, top = 10.dp)) {
        Text(text, style = Type.bold, color = c.fg)
        if (sub != null) Text(sub, style = Type.caption, color = c.dim)
    }
}

@Composable
private fun Caption(title: String, line: String) {
    val c = LocalBaude.current
    Column(Modifier.padding(start = 14.dp, end = 14.dp, top = 8.dp, bottom = 4.dp)) {
        Text(title, style = Type.dialogTitle, color = c.fg)
        Text(line, style = Type.caption, color = c.dim)
    }
}

/** Subscriptions' own top row (SubscriptionsPage's): the views as a segmented control, the hosts at the right. */
@Composable
private fun TopRow(vararg views: String) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))) {
            views.forEachIndexed { i, v ->
                Box(Modifier.background(if (i == 0) c.fg.copy(alpha = 0.15f) else Color.Transparent)
                    .padding(horizontal = 12.dp, vertical = 8.dp)) { Text(v, style = Type.bold, color = c.fg) }
            }
        }
        Spacer(Modifier.weight(1f))
        Text("All hosts", style = Type.body, color = c.fg, modifier = Modifier.padding(8.dp))
    }
}

@Composable
private fun Stats(vararg stats: Pair<String, String>) {
    val c = LocalBaude.current
    val shape = RoundedCornerShape(12.dp)
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp).clip(shape).background(c.card).border(1.dp, c.rule, shape)
        .padding(12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        for ((n, what) in stats) Column(Modifier.weight(1f)) {
            Text(n, style = Type.dialogTitle, color = c.fg)
            Text(what, style = Type.caption, color = c.dim)
        }
    }
}

@Composable
private fun Segments(vararg names: String) {
    val c = LocalBaude.current
    Row(Modifier.padding(horizontal = 10.dp, vertical = 4.dp).clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))) {
        names.forEachIndexed { i, v ->
            Box(Modifier.background(if (i == 0) c.fg.copy(alpha = 0.15f) else Color.Transparent)
                .padding(horizontal = 10.dp, vertical = 6.dp)) { Text(v, style = Type.caption, color = c.fg) }
        }
    }
}

/** Antigravity's four limits (its Gemini models' and the Claude models it runs): name, percent, resets in. */
private val AG = mapOf(
    "Ultra" to listOf(Triple("Neon 5h", 20, "5 h"), Triple("Neon Week", 35, "6 days"), Triple("Claude 5h", 64, "2 h"), Triple("Claude Week", 41, "6 days")),
    "CLI default" to listOf(Triple("Neon 5h", 55, "2 h"), Triple("Neon Week", 60, "2 days"), Triple("Claude 5h", 100, "50 min"), Triple("Claude Week", 73, "2 days")))
private val WEEK = mapOf("Work" to "2 days", "Home" to "9 h", "Team A" to "3 days", "Team B" to "1 day", "Spare" to "5 days",
    "Night" to "6 h", "Personal" to "4 days", "Pro" to "3 days")

/** The context bar (ContextMeter) as a limit's: as wide as it's given, its percentage at its left, over the fill in the
 * window's colour and after it in the text's; amber past 60%, red past 85%. */
@Composable
private fun UsageMeter(pct: Int) {
    val c = LocalBaude.current
    val value = (pct / 100f).coerceIn(0f, 1f)
    val fill = when { value > 0.85f -> c.error; value > 0.6f -> c.warning; else -> c.accentBg }
    val small = Type.caption.copy(fontSize = Type.caption.fontSize * 0.8f, fontFeatureSettings = "tnum")
    Box(Modifier.fillMaxWidth().height(16.dp).clip(RoundedCornerShape(4.dp)).background(c.fg.copy(alpha = 0.10f))
        .drawBehind { drawRect(fill, Offset.Zero, Size(floor(size.width * value), size.height)) },
        contentAlignment = Alignment.CenterStart) {
        for (onFill in listOf(true, false)) Text("$pct%", style = small, color = if (onFill) c.window else c.fg, maxLines = 1,
            modifier = Modifier.fillMaxWidth().drawWithContent {
                val edge = floor(size.width * value)
                if (onFill) clipRect(right = edge) { this@drawWithContent.drawContent() }
                else clipRect(left = edge) { this@drawWithContent.drawContent() }
            }.padding(horizontal = 4.dp))
    }
}

@Composable
private fun LimitBar(name: String, pct: Int, resets: String, modifier: Modifier = Modifier) {
    val c = LocalBaude.current
    Column(modifier, verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Row {
            Text(name, style = Type.caption, color = c.fg, modifier = Modifier.weight(1f), maxLines = 1)
            Text("resets in $resets", style = Type.caption, color = c.dim, maxLines = 1)
        }
        UsageMeter(pct)
    }
}

/** A ledger row: the provider's logo, the name and (not this machine's) its host's tag (HostTag), ⋮; its limits, 5h
 * and Week on a line, each with when it resets (Antigravity's under a heading for each model family: Neon, Claude). */
@Composable
private fun LedgerRow(s: Sub) {
    val c = LocalBaude.current
    val groups = AG[s.name]?.let { ag -> listOf("Neon", "Claude").map { f -> f to ag.filter { it.first.startsWith(f) }
        .map { (n, pct, r) -> Triple(n.substringAfter(' '), pct, r) } } }
        ?: listOf(null to listOf(Triple("5h", s.five, s.resets), Triple("Week", s.week, WEEK.getValue(s.name))))
    Column(Modifier.fillMaxWidth().padding(start = 12.dp, top = 2.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            modelLogo(when (s.p) { "claude" -> "claude"; "codex" -> "gpt"; else -> "gemini" }, TITLE.getValue(s.p))?.let {
                Icon(it, null, tint = c.fg, modifier = Modifier.size(16.dp))
            }
            Text(s.name, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (s.host != "workshop") dev.baude.android.HostTag(s.host, c.dim)
            Spacer(Modifier.weight(1f))
            IconButton(Adwaita.ViewMore, "More") {}
        }
        for ((family, limits) in groups) {
            if (family != null) Text(family, style = Type.caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = c.fg)
            Row(Modifier.padding(end = 14.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                for ((n, pct, r) in limits) LimitBar(n, pct, r, Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun Ledger() {
    Caption("A · Ledger", "One compact list for every host, sorted by what's left.")
    TopRow("By Host", "By Provider")
    Segments("Most Left", "Resets Soonest", "Host", "Name")
    BoxedList(named("Spare", "Night", "Home", "Ultra", "Personal", "Team B", "Work"), "") { LedgerRow(it) }
    Heading("Exhausted")
    BoxedList(named("Team A", "Pro", "CLI default"), "") { LedgerRow(it) }
}

@Composable
private fun Pools() {
    val c = LocalBaude.current
    Caption("B · Pools", "A chat runs on a pool; the member with most room takes it, and the next when it runs out.")
    TopRow("Pools", "By Host", "By Provider")
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp).clip(shape).background(c.card).border(1.dp, c.rule, shape)
        .padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row { Text("Claude", style = Type.bold, color = c.fg, modifier = Modifier.weight(1f)); Text("6 on 3 hosts", style = Type.body, color = c.dim) }
        MiniBar("The Pool's Five Hours", 42)
        MiniBar("The Pool's Week", 49)
        Text("New chats go to Spare on studio · the most room of 5", style = Type.caption, color = c.dim)
    }
    BoxedList(named("Spare", "Night", "Home", "Team B", "Work", "Team A"), "") {
        SubRow(it, tag = if (it.name == "Spare") "Next" else if (it.five >= 100) "Resting" else null, accent = it.name == "Spare", provider = false)
    }
    Heading("How the Pool Picks")
    BoxedList(listOf(0, 1, 2), "") { i ->
        when (i) {
            0 -> SwitchRow("Most Room First", "a new chat takes the member with most left", true) {}
            1 -> SwitchRow("Move Chats When One Runs Out", "goes on with the next member", true) {}
            else -> SwitchRow("Keep a Chat Where It Started", "only new chats are spread", false) {}
        }
    }
}

@Composable
private fun ResetAware() {
    val c = LocalBaude.current
    Caption("C · Use It Before It Resets", "New chats go where limits would otherwise be lost at the reset.")
    TopRow("By Host", "By Provider")
    Stats("31%" to "of this week's limits would go unused", "Home" to "resets in 9 h, 62% left")
    BoxedList(listOf(0), "") { SwitchRow("Send New Chats Where They'd Be Wasted", "most unused at its reset first", true, titleLines = 2) {} }
    Heading("Claude, Till Each Weekly Reset")
    data class F(val name: String, val host: String, val week: Int, val reset: String, val said: String, val tag: String?, val accent: Boolean)
    BoxedList(listOf(F("Home", "workshop", 38, "9 h", "62% unused at reset", "Use first", true),
        F("Night", "studio", 22, "6 h", "78% unused at reset", "Use first", true),
        F("Spare", "studio", 9, "5 days", "on pace: 40% unused", null, false),
        F("Work", "workshop", 71, "2 days", "on pace", null, false),
        F("Team A", "lab", 64, "3 days", "resting 1 h 12 min", "Resting", false),
        F("Team B", "lab", 88, "1 day", "runs out tomorrow 10:00", "Saving", false)), "") { f ->
        Column(Modifier.fillMaxWidth().padding(start = 12.dp, end = 14.dp, top = 10.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(f.name, style = Type.body, color = c.fg)
                if (f.tag != null) Tag(f.tag, f.accent)
                Spacer(Modifier.weight(1f))
                Text(f.said, style = Type.caption, color = c.dim)
            }
            Text("${f.host} · Week ${f.week}% · resets in ${f.reset}", style = Type.caption, color = c.dim)
            Track(f.week / 100f)
        }
    }
}

@Composable
private fun Lanes() {
    val c = LocalBaude.current
    Caption("D · Lanes", "Flat-rate first, the next lane when it's out, billed keys last with a cap.")
    TopRow("Lanes", "By Host", "By Provider")
    Heading("Use First", "flat-rate, the one with most left taken")
    BoxedList(named("Home", "Spare", "Night", "Personal"), "") { SubRow(it) }
    Heading("Then", "once every one in Use First is out")
    BoxedList(named("Work", "Team A", "Team B"), "") { SubRow(it) }
    Heading("Billed, Last Resort", "API keys: only when both lanes are out")
    BoxedList(listOf(0), "") {
        Column(Modifier.fillMaxWidth().padding(start = 12.dp, end = 14.dp, top = 10.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("Team API key", style = Type.body, color = c.fg)
            Text("lab · Claude · billed per token", style = Type.caption, color = c.dim)
            MiniBar("Today: \$4.20 of \$10.00 cap", 42)
        }
    }
    Heading("Who Uses Which")
    BoxedList(listOf("My Chats" to "Use First, then the rest", "Bots and Their Tasks" to "Then only"), "") { (t, v) ->
        ActionRow(t, null, suffix = { Text(v, style = Type.body, color = c.dim) })
    }
}
