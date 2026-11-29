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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
data class DocEntry(val path: String, val directory: Boolean) {
    val name get() = path.substringAfterLast('/')
    val parent get() = path.substringBeforeLast('/', "")
}

/** What's in a folder of docs ("" its top): folders first, then by name. */
fun docChildren(entries: List<DocEntry>, folder: String) =
    entries.filter { it.parent == folder }.sortedWith(compareBy({ !it.directory }, { it.path.lowercase() }))

/** Every doc and folder in tree order, each with its depth. */
fun docTree(entries: List<DocEntry>): List<Pair<DocEntry, Int>> {
    val out = ArrayList<Pair<DocEntry, Int>>()
    fun walk(folder: String, depth: Int) {
        for (e in docChildren(entries, folder)) {
            out.add(e to depth)
            if (e.directory) walk(e.path, depth + 1)
        }
    }
    walk("", 0)
    return out
}

/** The breadcrumb's folders down to a doc or folder: "" (docs), then each folder above it. */
fun docLevels(path: String, isFolder: Boolean): List<String> {
    val folder = if (isFolder) path else path.substringBeforeLast('/', "")
    val parts = if (folder.isEmpty()) emptyList() else folder.split('/')
    return listOf("") + parts.indices.map { parts.subList(0, it + 1).joinToString("/") }
}

const val MEMORY_DOC = "memory.md"

/** A Bot's docs as this phone has them: the tree (its host's bot_docs list; empty where its host has none), the doc
 * shown (null: the memory, MemoryPage's), a folder opened in the breadcrumb, and the doc shown's text, saved whole
 * 600 ms after a change. */
class DocsState(val hostId: String, val sid: String) {
    var entries by mutableStateOf<List<DocEntry>>(emptyList())
    var doc by mutableStateOf<String?>(null)
    var atDir by mutableStateOf<String?>(null)
    var text by mutableStateOf<String?>(null)
    var edits by mutableIntStateOf(0)
    private var base: String? = null

    private fun ask(msg: JSONObject, answered: (JSONObject) -> Unit) =
        Mesh.ask(hostId, msg.put("op", "bot_docs").put("session", sid), answered)

    fun list() = ask(JSONObject().put("action", "list")) { r ->
        if (r.optString("op") != "bot_docs") { entries = emptyList(); return@ask }
        val got = r.optJSONArray("entries") ?: return@ask
        entries = (0 until got.length()).map { got.getJSONObject(it) }
            .map { DocEntry(it.optString("path"), it.optBoolean("directory")) }
    }

    fun open(path: String, said: (String) -> Unit) {
        atDir = null
        if (path == (doc ?: MEMORY_DOC)) return
        save(said)
        doc = if (path == MEMORY_DOC) null else path
        text = null
        base = null
        edits = 0
        if (doc == null) return
        val at = path
        ask(JSONObject().put("action", "read").put("path", at)) { r ->
            if (doc != at) return@ask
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
        ask(JSONObject().put("action", "write").put("path", at).put("text", now)) { r ->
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
    var tree by remember(hostId, sid) { mutableStateOf(false) }
    LaunchedEffect(here) { if (here) d.list() else d.save(say) }
    DisposableEffect(d) { onDispose { d.save(say) } }
    LaunchedEffect(d.edits) {
        if (d.edits == 0) return@LaunchedEffect
        delay(600)
        d.save(say)
    }
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                tree -> DocTree(d) { e -> if (e.directory) d.atDir = e.path else d.open(e.path, say); if (!e.directory) tree = false }
                d.doc == null -> MemoryText(hostId, sid, here)
                else -> DocText(d)
            }
        }
        if (d.entries.isNotEmpty()) DocsBar(d, tree, { tree = !tree }) { e ->
            if (e.directory) d.atDir = e.path else { d.open(e.path, say); tree = false }
        }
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

/** docs › folder › … › doc along the bottom, scrolling sideways, and the tree's button at its end. */
@Composable
private fun DocsBar(d: DocsState, tree: Boolean, toggle: () -> Unit, pick: (DocEntry) -> Unit) {
    val c = LocalBaude.current
    val shown = d.atDir ?: (d.doc ?: MEMORY_DOC)
    val levels = docLevels(shown, d.atDir != null)
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
            for ((i, level) in levels.withIndex()) {
                if (i > 0) Text("›", style = Type.body, color = c.dim)
                var open by remember(level) { mutableStateOf(false) }
                Box {
                    Text(if (level.isEmpty()) Wording.BotMemory.docs else level.substringAfterLast('/'), style = Type.body,
                        color = c.fg, modifier = Modifier.clickable { open = true }.padding(horizontal = 8.dp, vertical = 10.dp))
                    Popover(open, { open = false }) {
                        val kids = docChildren(d.entries, level)
                        if (kids.isEmpty()) MenuChoice(Wording.BotMemory.emptyFolder, false) { open = false }
                        for (e in kids) MenuChoice(if (e.directory) e.name + "/" else e.name, e.path == shown) { open = false; pick(e) }
                    }
                }
            }
            if (d.atDir == null) {
                Text("›", style = Type.body, color = c.dim)
                Text(shown.substringAfterLast('/'), style = Type.title, color = c.fg, modifier = Modifier.padding(horizontal = 8.dp))
            }
        }
        IconButton(Adwaita.ViewList, Wording.BotMemory.allDocs, tint = if (tree) c.accentBg else null) { toggle() }
    }
}

/** Every doc and folder, indented by depth: a doc shown, a folder opened in the breadcrumb. */
@Composable
private fun DocTree(d: DocsState, pick: (DocEntry) -> Unit) {
    val c = LocalBaude.current
    val shown = d.doc ?: MEMORY_DOC
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = 6.dp)) {
        for ((e, depth) in docTree(d.entries)) Row(Modifier.fillMaxWidth().clickable { pick(e) }
            .padding(start = (14 + 16 * depth).dp, end = 14.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(if (e.directory) Adwaita.Folder else Adwaita.TextXGeneric, null, tint = c.dim, modifier = Modifier.size(16.dp))
            Text(e.name, style = Type.body, color = if (e.path == shown) c.accentBg else c.fg)
        }
    }
}
