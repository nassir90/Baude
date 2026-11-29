package dev.baude.android

import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

/** One of a Bot's docs or folders (BaudeInternal#356), by its path in docs/. */
data class DocEntry(val path: String, val directory: Boolean)

/** The pages a docs listing has, as Record's are (recordstore.page_paths: Work.md and Work/Plans.md are Work and its
 * sub-page Work:Plans): each .md file's and each folder's (a parent with nothing written yet when it has no file),
 * sorted as Record sorts them; and those with a file. */
fun docPages(entries: List<DocEntry>): Pair<List<String>, Set<String>> {
    val files = entries.filter { !it.directory && it.path.endsWith(".md") }.map { it.path.removeSuffix(".md").replace('/', ':') }.toSet()
    val names = HashSet(files + entries.filter { it.directory }.map { it.path.replace('/', ':') })
    for (n in names.toList()) {
        var p = n
        while (':' in p) { p = p.substringBeforeLast(':'); names.add(p) }
    }
    return names.sortedWith(compareBy<String> { it.split(':').joinToString("\u0000") { s -> s.lowercase() } }) to files
}

/** The pages right under one ("" for the top). */
fun pagesUnder(pages: List<String>, page: String) = pages.filter { it.substringBeforeLast(':', "") == page && it != page }

/** A page's file in docs/ (Work:Plans: Work/Plans.md). */
fun pagePath(page: String) = page.replace(':', '/') + ".md"

const val MEMORY_PAGE = "memory"

/** A Bot's docs as this phone has them: the tree (its host's bot_docs list; empty where its host has none), the doc
 * shown (null: the memory, MemoryPage's), a folder opened in the breadcrumb, and the doc shown's text, saved whole
 * 600 ms after a change. */
class DocsState(val hostId: String, val sid: String) {
    var pages by mutableStateOf<List<String>>(emptyList())
    var files by mutableStateOf<Set<String>>(emptySet())
    var doc by mutableStateOf<String?>(null)
    var text by mutableStateOf<String?>(null)
    var edits by mutableIntStateOf(0)
    private var base: String? = null

    private fun ask(msg: JSONObject, answered: (JSONObject) -> Unit) =
        Mesh.ask(hostId, msg.put("op", "bot_docs").put("session", sid), answered)

    fun list() = ask(JSONObject().put("action", "list")) { r ->
        if (r.optString("op") != "bot_docs") { pages = emptyList(); return@ask }
        val got = r.optJSONArray("entries") ?: return@ask
        val (p, f) = docPages((0 until got.length()).map { got.getJSONObject(it) }
            .map { DocEntry(it.optString("path"), it.optBoolean("directory")) })
        pages = p
        files = f
    }

    fun open(page: String, said: (String) -> Unit) {
        if (page == (doc ?: MEMORY_PAGE)) return
        save(said)
        doc = if (page == MEMORY_PAGE) null else page
        text = null
        base = null
        edits = 0
        if (doc == null) return
        if (page !in files) { base = ""; text = ""; return } // (nothing written in it yet: made as it's written in)
        ask(JSONObject().put("action", "read").put("path", pagePath(page))) { r ->
            if (doc != page) return@ask
            if (r.optString("op") != "bot_docs") {
                said(Wording.BotMemory.couldntLoadDoc(why = Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotMemory.noReason }))
                return@ask
            }
            base = r.optString("text")
            text = base
        }
    }

    fun edit(now: String) { text = now; edits++ }

    fun save(said: (String) -> Unit) {
        val at = doc ?: return
        val now = text ?: return
        if (now == base) return
        base = now
        edits = 0
        files = files + at
        ask(JSONObject().put("action", "write").put("path", pagePath(at)).put("text", now)) { r ->
            if (r.optString("op") != "bot_docs")
                said(Wording.BotMemory.couldntSave(why = Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotMemory.noReason }))
        }
    }

    companion object {
        private val held = HashMap<String, DocsState>()
        fun of(hostId: String, sid: String) = held.getOrPut("$hostId/$sid") { DocsState(hostId, sid) }
    }
}

/** A Bot's memory and its other docs (BaudeInternal#356): the doc shown over a breadcrumb along the bottom (docs ›
 * folder › … › doc, scrolling sideways; a folder's segment opens a menu of what's in it, upward) with the tree at its
 * end; a host without docs shows only the memory, as before. */
@Composable
fun MemoryPage(hostId: String, sid: String, here: Boolean) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    val d = remember(hostId, sid) { DocsState.of(hostId, sid) }
    val say = { t: String -> Toast.makeText(ctx, t, Toast.LENGTH_SHORT).show() }
    var tree by remember(hostId, sid) { mutableStateOf(docsIdea == 'C' || docsIdea == 'D' || docsTree) }  // (PROTOTYPE)
    LaunchedEffect(here) { if (docsIdea != null) return@LaunchedEffect; if (here) d.list() else d.save(say) }
    DisposableEffect(d) { onDispose { d.save(say) } }
    LaunchedEffect(d.edits) {
        if (d.edits == 0) return@LaunchedEffect
        delay(600)
        d.save(say)
    }
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                tree && (docsIdea == 'C' || docsIdea == 'D' || docsIdea == 'F') -> DocsIdeaTree(d.pages, d.files)  // (PROTOTYPE)
                tree -> DocTree(d) { p -> d.open(p, say); tree = false }
                d.doc == null -> MemoryText(hostId, sid, here)
                else -> DocText(d)
            }
        }
        if (d.pages.isNotEmpty()) DocsBar(d, tree, { tree = !tree }) { p -> d.open(p, say); tree = false }
    }
}

/** A doc other than the memory: read as it renders; Edit, or a tap, for its text. */
@Composable
private fun DocText(d: DocsState) {
    val c = LocalBaude.current
    val text = d.text ?: return StatusPage(Adwaita.DocumentEdit, Wording.BotMemory.title)
    var editing by remember(d.doc) { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().inside(c)) {
        Row(Modifier.fillMaxWidth().padding(horizontal = Gap.chatH, vertical = 4.dp), horizontalArrangement = Arrangement.End) {
            Button(if (editing) Wording.Common.done else Wording.BotMemory.edit, suggested = editing) { editing = !editing }
        }
        if (editing) BasicTextField(text, { d.edit(it) }, textStyle = Type.body.copy(color = c.fg),
            cursorBrush = SolidColor(c.accentBg), modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState())
                .padding(horizontal = Gap.chatH, vertical = Gap.chatV))
        else Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { editing = true }
            .padding(horizontal = Gap.chatH, vertical = Gap.chatV)) { Prose(text) }
    }
}

/** docs / a page / … / the page shown along the bottom, scrolling sideways (each a menu, upward, of the pages under
 * it), and the list of pages' button at its end. */
@Composable
private fun DocsBar(d: DocsState, tree: Boolean, toggle: () -> Unit, pick: (String) -> Unit) {
    val c = LocalBaude.current
    val shown = d.doc ?: MEMORY_PAGE
    val parts = shown.split(':')
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
            for (i in 0..parts.size) {
                val here = parts.take(i).joinToString(":")
                if (i > 0) Text("/", style = Type.body, color = c.dim)
                val under = pagesUnder(d.pages, here)
                val last = i == parts.size
                var open by remember(here) { mutableStateOf(false) }
                Box {
                    Text(if (i == 0) Wording.BotMemory.docs else parts[i - 1], style = if (last) Type.title else Type.body,
                        color = c.fg, modifier = (if (under.isNotEmpty()) Modifier.clickable { open = true } else Modifier)
                            .padding(horizontal = 8.dp, vertical = 10.dp))
                    Popover(open, { open = false }) {
                        for (p in under) MenuChoice(p.substringAfterLast(':'), p == shown,
                            textColor = if (p in d.files) null else c.dim) { open = false; pick(p) }
                    }
                }
            }
        }
        IconButton(Adwaita.ViewList, Wording.BotMemory.allDocs, tint = if (tree) c.accentBg else null) { toggle() }
    }
}

/** The pages as Record lists them: each sub-page indented under its parent; one with nothing written in it yet grey
 * and italic; the one shown in the accent. */
@Composable
private fun DocTree(d: DocsState, pick: (String) -> Unit) {
    val c = LocalBaude.current
    val shown = d.doc ?: MEMORY_PAGE
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = 6.dp)) {
        for (p in d.pages) Text(p.substringAfterLast(':'), style = if (p in d.files) Type.body
            else Type.body.copy(fontStyle = androidx.compose.ui.text.font.FontStyle.Italic),
            color = if (p == shown) c.accentBg else if (p in d.files) c.fg else c.dim,
            modifier = Modifier.fillMaxWidth().padding(top = Tokens.Rows.space).heightIn(min = Gap.row).clickable { pick(p) }
                .padding(start = Gap.rowStart + Tokens.Rows.start + Tokens.Rows.indent * p.count { it == ':' },
                    end = Gap.rowStart).wrapContentHeight(Alignment.CenterVertically))  // (the desktop's docs tree's rows)
    }
}
