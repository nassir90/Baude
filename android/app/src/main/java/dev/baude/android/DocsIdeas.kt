package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

/** PROTOTYPE (fix/docs-changes-ideas, mockups only): ways a Bot's docs changes could be seen without approving them.
 * 'A' Meta's changes bar, 'B' a per-Bot setting, 'C' a feed of changes, 'D' marks on the changed pages; 'E' the owner's
 * take on A: the bar at the bottom, as the daemon restart's snackbar, its buttons in the accent; null: as now. */
var docsIdea: Char? = null

/** 'F' (the owner's second take on A): the bar flush along the bottom, grey; Accept held, its fill partway across. */
var docsHolding = false

/** (PROTOTYPE) the docs list shown at first. */
var docsTree = false

/** The page with the Bot's changes kept, nothing to accept: each change drawn as Record draws one, with the idea's
 * chrome over it. */
@Composable
fun DocsIdeaMemory(a: List<String>, pending: List<Hunk>) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxSize()) {
        when (docsIdea) {
            'A' -> Row(Modifier.fillMaxWidth().padding(horizontal = Gap.chatH, vertical = 6.dp).clip(RoundedCornerShape(8.dp))
                .background(c.accentBg.copy(alpha = 0.12f)).padding(start = 10.dp, end = 2.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Text("3 changes since you last looked · 1 of 3", style = Type.caption, color = c.fg, modifier = Modifier.weight(1f))
                IconButton(Adwaita.GoUp, "Previous change") {}
                IconButton(Adwaita.GoDown, "Next change") {}
                Text("Undo", style = Type.bold, color = c.fg, modifier = Modifier.padding(horizontal = 8.dp))
                Text("Seen", style = Type.bold, color = c.fg, modifier = Modifier.padding(start = 4.dp, end = 8.dp))
            }
            'B' -> Column(Modifier.fillMaxWidth().padding(horizontal = Gap.chatH, vertical = 6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Its changes to its docs", style = Type.bold, color = c.fg, modifier = Modifier.weight(1f))
                    Row(Modifier.clip(RoundedCornerShape(8.dp))) {
                        Text("Keep them", style = Type.bold, color = c.fg, modifier = Modifier.background(c.fg.copy(alpha = 0.22f))
                            .padding(horizontal = 12.dp, vertical = 8.dp))
                        Text("Wait for me", style = Type.bold, color = c.fg, modifier = Modifier.background(c.fg.copy(alpha = 0.10f))
                            .padding(horizontal = 12.dp, vertical = 8.dp))
                    }
                }
                Text("Kept as it wrote them · changed 2 min ago · Undo", style = Type.caption, color = c.dim,
                    modifier = Modifier.padding(top = 4.dp))
            }
            'C' -> Row(Modifier.fillMaxWidth().padding(horizontal = Gap.chatH, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Added 14:02 · from Changes", style = Type.caption, color = c.dim, modifier = Modifier.weight(1f))
                Button("Undo this change") {}
            }
        }
        androidx.compose.foundation.layout.Box(Modifier.weight(1f).fillMaxWidth()) {
        Column(Modifier.fillMaxSize().inside(c)) {
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState())
            .padding(horizontal = Gap.chatH, vertical = Gap.chatV), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (docsIdea == 'B') { Prose(applied(a, pending).joinToString("\n")); return@Column }
            var at = 0
            for (h in pending) {
                if (at < h.from) Prose(a.subList(at, h.from).joinToString("\n"))
                MarkdownView(diffMarkdown(a.subList(h.from, h.to).joinToString("\n"), h.lines.joinToString("\n")), under = c.inside)
                at = h.to
            }
            if (at < a.size) Prose(a.subList(at, a.size).joinToString("\n"))
        }
        if (docsIdea == 'F') ChangesDock()
        }
        if (docsIdea == 'E') ChangesSnackbar(Modifier.align(Alignment.BottomCenter))
        }
    }
}

/** 'E': the Bot's changes as the daemon restart's snackbar says a restart (Home's RestartSnack): how many, ↑ ↓ through
 * them, and accent buttons: Accept + Next and Reject + Next the one shown, Accept All and Reject All every one. */
@Composable
private fun ChangesSnackbar(modifier: Modifier) = androidx.compose.foundation.layout.BoxWithConstraints(modifier.fillMaxWidth()) {
    val short = maxHeight < 420.dp // (the phone on its side, the page beside the chat: a line to say it, the buttons small)
    val fg = androidx.compose.material3.SnackbarDefaults.contentColor
    androidx.compose.material3.Surface(Modifier.padding(if (short) 6.dp else 12.dp).fillMaxWidth(),
        shape = androidx.compose.material3.SnackbarDefaults.shape, color = androidx.compose.material3.SnackbarDefaults.color,
        contentColor = fg, shadowElevation = 6.dp) {
        Column(Modifier.padding(start = if (short) 10.dp else 16.dp, end = 8.dp, top = if (short) 0.dp else 4.dp,
            bottom = if (short) 8.dp else 12.dp), verticalArrangement = Arrangement.spacedBy(if (short) 4.dp else 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(if (short) "3 changes · 1 of 3" else "3 changes since you last looked · 1 of 3",
                    style = if (short) Type.caption else Type.body, modifier = Modifier.weight(1f), color = fg)
                IconButton(Adwaita.GoUp, "Previous change", tint = fg) {}
                IconButton(Adwaita.GoDown, "Next change", tint = fg) {}
            }
            for (pair in listOf("Accept + Next" to "Accept All", "Reject + Next" to "Reject All"))
                Row(Modifier.padding(end = 8.dp), horizontalArrangement = Arrangement.spacedBy(if (short) 4.dp else 8.dp)) {
                    for (label in listOf(pair.first, pair.second)) {
                        if (!short) { Button(label, suggested = true, modifier = Modifier.weight(1f)) {}; continue }
                        Text(label, style = Type.caption.copy(fontWeight = FontWeight.Bold), color = LocalBaude.current.accentFg,
                            maxLines = 1, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                            modifier = Modifier.weight(1f).clip(RoundedCornerShape(6.dp)).background(LocalBaude.current.accentBg)
                                .padding(vertical = 5.dp))
                    }
                }
        }
    }
}

/** 'C': the Bot's changes to its docs, the newest first, in place of the list of pages; 'D': the list of pages, those
 * changed since you last had them open marked with how many. */
@Composable
fun DocsIdeaTree(pages: List<String>, files: Set<String>) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = 6.dp)) {
        if (docsIdea == 'C') {
            val feed = listOf("Today" to null, "memory" to ("14:02" to "Added: UI asks come with mockups"),
                "memory" to ("14:02" to "Keep updates short, one line each"), "memory" to ("14:01" to "Took out: Telemetry follow-up"),
                "Guides › Style" to ("11:40" to "Added: Plain words."), "Yesterday" to null,
                "Deploys" to ("18:15" to "New page"), "memory" to ("09:30" to "Added: Phone fast reconnect"))
            for ((i, e) in feed.withIndex()) {
                val (what, row) = e
                if (row == null) {
                    Text(what, style = Type.folder, color = c.dim, modifier = Modifier.padding(start = Gap.rowStart + Tokens.Rows.start,
                        top = if (i > 0) 14.dp else 4.dp, bottom = 2.dp))
                    continue
                }
                Column(Modifier.fillMaxWidth().padding(top = Tokens.Rows.space).padding(horizontal = 6.dp)
                    .clip(RoundedCornerShape(6.dp)).background(if (i == 1) c.fg.copy(alpha = 0.10f) else c.fg.copy(alpha = 0f))
                    .padding(horizontal = Gap.rowStart + Tokens.Rows.start - 6.dp, vertical = 4.dp)) {
                    Row {
                        Text(what, style = Type.bold, color = c.fg, modifier = Modifier.weight(1f))
                        Text(row.first, style = Type.caption, color = c.dim)
                    }
                    Text(row.second, style = Type.caption, color = c.dim)
                }
            }
            return@Column
        }
        val marked = mapOf("memory" to "edited", "Guides:Style" to "edited", "Deploys" to "added")
        val lines = through(pages.map { p -> p.count { it == ':' } })
        for ((i, p) in pages.withIndex()) {
            val depth = p.count { it == ':' }
            Text(markedName(p.substringAfterLast(':'), marked[p], true), style = Type.body,
                color = if (p == MEMORY_PAGE && marked[p] == null) c.accentBg else if (p in files) c.fg else c.dim,
                modifier = Modifier.fillMaxWidth().treeLines(depth, lines[i], c.fg.copy(alpha = 0.3f), start = Gap.rowStart + Tokens.Rows.start)
                    .padding(top = Tokens.Rows.space).heightIn(min = Gap.row)
                    .then(if (p == MEMORY_PAGE) Modifier.padding(horizontal = 6.dp).clip(RoundedCornerShape(6.dp)).background(c.fg.copy(alpha = 0.10f)).padding(horizontal = -6.dp + 6.dp) else Modifier)
                    .padding(start = Gap.rowStart + Tokens.Rows.start + Tokens.Rows.indent * depth - (if (p == MEMORY_PAGE) 6.dp else 0.dp), end = Gap.rowStart)
                    .wrapContentHeight(Alignment.CenterVertically))
        }
    }
}

/** 'F': the Bot's changes said along the page's bottom, flush and grey (GreyBanner's): how many, ↑ ↓ through them,
 * and Accept and Reject in the accent (the one shown, and on to the next); held, a fill slides across the button and,
 * once it's across, every change is accepted (or rejected). Narrow (the page beside the chat): the buttons under it. */
@Composable
private fun ChangesDock() = androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth()) {
    val c = LocalBaude.current
    val narrow = maxWidth < 360.dp
    val said = if (docsHolding) "Accept all 3 changes…" else if (narrow) "3 changes · 1 of 3" else "3 changes since you last looked · 1 of 3"
    @Composable
    fun act(label: String, held: Float) = androidx.compose.foundation.layout.Box(Modifier.clip(RoundedCornerShape(8.dp))
        .background(c.accentBg).androidx_fill(held, c)) {
        Text(label, style = Type.bold, color = c.accentFg, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
    }
    Column(Modifier.fillMaxWidth().background(c.fg.copy(alpha = 0.14f))
        .padding(start = 12.dp, end = 6.dp, top = 4.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(said, style = Type.caption, color = c.fg.copy(alpha = c.fg.alpha * 0.75f), modifier = Modifier.weight(1f))
            if (!docsHolding) {
                IconButton(Adwaita.GoUp, "Previous change") {}
                IconButton(Adwaita.GoDown, "Next change") {}
            }
            if (!narrow) {
                act("Accept", if (docsHolding) 0.62f else 0f)
                androidx.compose.foundation.layout.Spacer(Modifier.padding(3.dp))
                act("Reject", 0f)
            }
        }
        if (narrow) Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            act("Accept", if (docsHolding) 0.62f else 0f)
            act("Reject", 0f)
        }
    }
}

/** A held button's fill: lighter, from its start, held of the way across. */
private fun Modifier.androidx_fill(held: Float, c: BaudeColors): Modifier = if (held <= 0f) this else
    this.drawBehind { drawRect(androidx.compose.ui.graphics.Color.White.copy(alpha = 0.32f), size = size.copy(width = size.width * held)) }
