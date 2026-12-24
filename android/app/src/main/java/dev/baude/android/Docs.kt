package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.draw.clip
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

const val MEMORY_PAGE = "Home" // (a Bot's memory: its docs' Home, Home.md, the page every Record notebook has)

private fun docChange(kind: String): String = when (kind) {
    "added" -> Wording.BotMemory.docAdded
    "removed" -> Wording.BotMemory.docRemoved
    "moved" -> Wording.BotMemory.docMoved
    else -> Wording.BotMemory.docEdited
}

data class DocVersion(val text: String, val seen: String, val revision: String?,
                      val change: String? = null, val from: String? = null, val movedTo: String? = null) {
    val missing get() = change == "removed"
}

/** Match the host's line boundaries. A choice resolves overlapping edits only. */
fun mergeDocument(base: String, mine: String, host: String, preferMine: Boolean = false): String? {
    if (mine == host || host == base) return mine
    if (mine == base) return host
    val lines = base.split("\n")
    fun changes(text: String) = hunks(lines, text.split("\n")).flatMap { h ->
        if (h.lines.size == h.to - h.from) h.lines.mapIndexed { i, line ->
            Hunk(h.from + i, h.from + i + 1, listOf(line))
        } else listOf(h)
    }
    val local = changes(mine)
    val result = ArrayList(local)
    for (h in changes(host)) {
        if (h in local) continue
        val collision = local.any { o ->
            if (h.from == h.to || o.from == o.to) h.from <= o.to && o.from <= h.to
            else h.from < o.to && o.from < h.to
        }
        if (!collision) result.add(h)
        else if (!preferMine) return null
    }
    return applied(lines, result).joinToString("\n")
}

class DocPageState {
    var conflict by mutableStateOf<DocVersion?>(null)
    var baseSeen = ""

    fun accept(v: DocVersion) {
        base = v.text
        baseSeen = v.seen
        text = v.text
        seen = v.seen
        revision = v.revision
        change = v.change
        from = v.from
        ready = true
        conflict = null
        edits = 0
    }

    fun reconcile(host: DocVersion, chooseMine: Boolean? = null) {
        if (chooseMine == false) return accept(host)
        if (host.missing) {
            if (chooseMine == null) conflict = host
            else {
                // Recreate only against an absent page, leaving any move destination intact.
                base = ""
                baseSeen = ""
                revision = null
                change = null
                conflict = null
                edits = 1
            }
            return
        }
        if (host.text == text && host.seen == seen) return accept(host)
        val merged = mergeDocument(base, text, host.text, chooseMine == true)
        val accepted = if (host.revision == null) merged else mergeDocument(baseSeen, seen, host.seen, chooseMine == true)
        if (merged == null || accepted == null ||
            (chooseMine == null && (host.change == "added" || host.change == "moved"))) {
            conflict = host
            return
        }
        accept(host)
        text = merged
        seen = accepted
        edits = 1
    }

    fun draft() = listOf(base, baseSeen, text, seen, revision.orEmpty())

    fun restore(fields: List<String>) {
        if (fields.size != 5) return
        accept(DocVersion(fields[0], fields[1], fields[4].ifEmpty { null }))
        text = fields[2]
        seen = fields[3]
        edits = 1
    }

    var base = ""
    var seen by mutableStateOf("")
    var text by mutableStateOf("")
    var ready by mutableStateOf(false)
    var change by mutableStateOf<String?>(null)
    var from by mutableStateOf<String?>(null)
    var saving by mutableStateOf(false)
    var edits by mutableIntStateOf(0)
    var revision: String? = null
    var reading = 0

    val structural get() = change?.takeIf { it != "edited" }
}

/** The docs listing and each opened page's accepted text and revision. */
class DocsState(val hostId: String, val sid: String) {
    var pages by mutableStateOf<List<String>>(emptyList())
    var files by mutableStateOf<Set<String>>(emptySet())
    var marks by mutableStateOf<Map<String, String>>(emptyMap())
    var doc by mutableStateOf<String?>(null)
    private val opened = HashMap<String, DocPageState>()
    private val drafts by lazy {
        val key = android.net.Uri.encode(hostId) + ":" + android.net.Uri.encode(sid)
        Mesh.app.getSharedPreferences("doc-drafts-" + java.util.UUID.nameUUIDFromBytes(key.toByteArray()), 0)
    }

    private fun keep(at: String, page: DocPageState) {
        val edit = drafts.edit()
        if (page.edits == 0) edit.remove(at)
        else edit.putString(at, org.json.JSONArray(page.draft()).toString())
        edit.apply()
    }

    private var review = false
    private var listing = 0

    val current get() = doc?.let(opened::get)

    private fun ask(msg: JSONObject, answered: (JSONObject) -> Unit) =
        Mesh.ask(hostId, msg.put("op", "bot_docs").put("session", sid), answered)

    fun list(fallback: Boolean = true) {
        val asked = ++listing
        val msg = JSONObject().put("action", "list")
        if (fallback) msg.put("review", true)
        ask(msg) { r ->
            if (asked != listing) return@ask
            if (r.optString("op") != "bot_docs") {
                if (fallback) list(false)
                return@ask
            }
            val got = r.optJSONArray("entries") ?: return@ask
            val changes = r.optJSONObject("changes")
            review = changes != null
            val byPath = changes?.keys()?.asSequence()?.associateWith { changes.optString(it) }.orEmpty()
            val (p, f) = docPages((0 until got.length()).map { got.getJSONObject(it) }
                .map { DocEntry(it.optString("path"), it.optBoolean("directory")) } +
                byPath.filterValues { it == "removed" }.keys.map { DocEntry(it, false) })
            pages = docPages((p + drafts.all.keys).map { DocEntry(pagePath(it), false) }).first
            files = f
            marks = byPath.mapKeys { it.key.removeSuffix(".md").replace('/', ':') }
        }
    }

    fun open(page: String, said: (String) -> Unit) {
        if (page == (doc ?: MEMORY_PAGE)) return
        save(said)
        doc = page.takeUnless { it == MEMORY_PAGE }
        refresh(said)
    }

    fun refresh(said: (String) -> Unit) {
        val at = doc ?: return
        val page = opened.getOrPut(at) {
            DocPageState().also { state ->
                drafts.getString(at, null)?.let {
                    val data = org.json.JSONArray(it)
                    state.restore(List(data.length()) { i -> data.getString(i) })
                }
            }
        }
        if (page.saving) return
        if (page.edits > 0) {
            recover(at, page, said, true)
            return
        }
        if (at !in files && !review) { page.ready = true; return }
        val asked = ++page.reading
        val msg = JSONObject().put("action", "read").put("path", pagePath(at))
        if (review) msg.put("review", true)
        ask(msg) { r ->
            if (asked != page.reading || page.edits > 0 || page.saving) return@ask
            if (r.optString("op") == "bot_docs") page.accept(version(r))
            else said(Wording.BotMemory.couldntLoadDoc(why = error(r)))
        }
    }

    private fun version(r: JSONObject): DocVersion {
        val text = r.optString("text")
        return DocVersion(text, r.optString("seen", text), r.optString("revision").takeIf { !r.isNull("revision") && it.isNotEmpty() },
            r.optString("change").takeUnless { r.isNull("change") }, r.optString("from").takeUnless { r.isNull("from") })
    }

    private fun recover(at: String, page: DocPageState, said: (String) -> Unit, retry: Boolean) {
        page.saving = true
        val read = JSONObject().put("action", "read").put("path", pagePath(at))
        if (review || page.revision != null) read.put("review", true)
        fun got(host: DocVersion) {
            page.saving = false
            page.reconcile(host)
            keep(at, page)
            if (retry && page.conflict == null && page.edits > 0) write(at, page, said, null, false)
        }
        ask(read) { r ->
            val host = if (r.optString("op") == "bot_docs") version(r) else null
            if (host != null && !host.missing && host.text.isNotEmpty()) return@ask got(host)
            // A failed plain read alone is not proof of deletion. Review reports a move
            // on its destination, so match its source path before naming it.
            val listing = JSONObject().put("action", "list")
            if (read.optBoolean("review")) listing.put("review", true)
            ask(listing) listingReply@{ answer ->
                val entries = answer.optJSONArray("entries")
                if (entries == null || (0 until entries.length()).any {
                        entries.getJSONObject(it).optString("path") == pagePath(at)
                    }) {
                    if (host != null && !host.missing) got(host)
                    else {
                        page.saving = false
                        said(Wording.BotMemory.couldntLoadDoc(why = error(r)))
                    }
                    return@listingReply
                }
                val missing = DocVersion("", "", null, "removed")
                val changes = answer.optJSONObject("changes") ?: return@listingReply got(missing)
                val moves = changes.keys().asSequence().filter { changes.optString(it) == "moved" }.iterator()
                fun findMove() {
                    if (!moves.hasNext()) return got(missing)
                    val path = moves.next()
                    ask(JSONObject().put("action", "read").put("review", true).put("path", path)) { candidate ->
                        if (candidate.optString("from") == pagePath(at)) got(missing.copy(movedTo = path))
                        else findMove()
                    }
                }
                findMove()
            }
        }
    }

    fun choose(mine: Boolean, said: (String) -> Unit) {
        val at = doc ?: return
        val page = current ?: return
        if (page.saving) return
        val host = page.conflict ?: return
        if (mine && host.revision != null && host.change in listOf("added", "moved")) {
            page.saving = true
            ask(JSONObject().put("action", "review").put("path", pagePath(at))
                .put("revision", host.revision).put("decision", true)) { reply ->
                page.saving = false
                if (reply.optString("op") != "bot_docs") {
                    said(Wording.BotMemory.couldntSave(why = error(reply)))
                    recover(at, page, said, false)
                } else {
                    page.reconcile(version(reply), true)
                    keep(at, page)
                    write(at, page, said, null, true)
                }
            }
            return
        }
        page.reconcile(host, mine)
        if (!mine && host.missing) { doc = null; opened.remove(at) }
        keep(at, page)
        if (mine) save(said) else list()
    }

    fun edit(now: String) {
        val page = current ?: return
        if (page.saving) return
        page.text = editedText(page.seen, page.text, now)
        page.seen = now
        page.edits++
        keep(doc ?: return, page)
    }

    fun decide(index: Int, accept: Boolean, all: Boolean, said: (String) -> Unit) {
        val page = current ?: return
        if (page.saving) return
        if (page.structural != null) return save(said, accept)
        val pending = hunks(page.seen.split("\n"), page.text.split("\n"))
        if (index !in pending.indices) return
        val (seen, text) = decidedText(page.seen, page.text, pending, index, accept, all)
        page.seen = seen
        page.text = text
        if (seen == text) doc?.let { marks = marks - it }
        page.edits++
        keep(doc ?: return, page)
        save(said)
    }

    fun save(said: (String) -> Unit, decision: Boolean? = null) {
        val at = doc ?: return
        val page = current ?: return
        write(at, page, said, decision, true)
    }

    private fun write(at: String, page: DocPageState, said: (String) -> Unit, decision: Boolean?, retry: Boolean) {
        if (page.conflict != null) return
        if ((!page.ready || page.edits == 0) && decision == null || page.saving) return
        val msg = JSONObject().put("action", "write").put("path", pagePath(at)).put("text", page.text)
        if (page.revision == null) msg.put("was", page.base)
        page.revision?.let { revision ->
            msg.put("action", "review").put("seen", page.seen).put("revision", revision)
            decision?.let { msg.put("decision", it) }
        }
        page.saving = true
        ask(msg) { r ->
            page.saving = false
            if (r.optString("op") == "bot_docs") {
                page.accept(version(r))
                keep(at, page)
                list()
            } else {
                if (page.edits > 0 && retry) recover(at, page, said, true)
                else {
                    said(Wording.BotMemory.couldntSave(why = error(r)))
                    if (page.edits == 0 && doc == at) refresh(said)
                }
            }
        }
    }

    private fun error(r: JSONObject) = Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotMemory.noReason }

    companion object {
        private val held = HashMap<String, DocsState>()
        fun of(hostId: String, sid: String) = held.getOrPut("$hostId/$sid") { DocsState(hostId, sid) }
    }
}

@Composable
fun MemoryPage(hostId: String, sid: String, here: Boolean) {
    val ctx = LocalContext.current
    val d = remember(hostId, sid) { DocsState.of(hostId, sid) }
    val m = remember(hostId, sid) { MemoryState.of(hostId, sid) }
    val say = { t: String -> toast(t, ctx = ctx) }
    var tree by remember(hostId, sid) { mutableStateOf(false) }
    LaunchedEffect(here) {
        if (here) { d.list(); d.refresh(say); m.load() }
        else { d.save(say); m.save(said = say) }
    }
    DisposableEffect(d, m) {
        val listener: (String, JSONObject) -> Unit = { at, msg ->
            if (at == hostId && msg.optString("op") == Op.TURN_ENDED && Msg.TurnEnded.from(msg).session.orEmpty() == sid) {
                d.list()
                d.refresh(say)
                m.load()
            }
        }
        Mesh.listeners.add(listener)
        onDispose {
            Mesh.listeners.remove(listener)
            d.save(say)
            m.save(said = say)
        }
    }
    val page = d.current
    LaunchedEffect(page, page?.edits) {
        if ((page?.edits ?: 0) > 0) { delay(600); d.save(say) }
    }
    LaunchedEffect(m.edits) {
        if (m.edits > 0) { delay(600); m.save(said = say) }
    }
    val memoryMark = if (m.base == null) d.marks[MEMORY_PAGE] else if (m.seen != m.text) "edited" else null
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                tree -> DocTree(d, memoryMark) { p -> d.open(p, say); tree = false }
                d.doc == null -> MemoryText(m)
                page == null || !page.ready -> StatusPage(Adwaita.DocumentEdit, Wording.BotMemory.title)
                page.conflict != null -> {
                    val other = page.conflict ?: return@Box
                    val c = LocalBaude.current
                    Column(Modifier.fillMaxSize().padding(16.dp)) {
                        val explanation = when {
                            other.movedTo != null -> Wording.BotMemory.movedConflict(path = other.movedTo)
                            other.missing -> Wording.BotMemory.removedConflict
                            sid == SHARED_SESSION -> Wording.BotMemory.sharedConflict
                            else -> Wording.BotMemory.docConflict
                        }
                        Text(explanation, style = Type.title, color = c.fg)
                        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                            val versions = mutableListOf(Wording.BotMemory.phoneVersion to page.text)
                            if (!other.missing) versions.add(Wording.BotMemory.hostVersion to other.text)
                            for ((label, value) in versions) {
                                Text(label, style = Type.bold, color = c.dim, modifier = Modifier.padding(top = 20.dp))
                                Text(value, style = Type.body, color = c.fg, modifier = Modifier.padding(vertical = 8.dp))
                            }
                        }
                        if (!page.saving) {
                            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(vertical = 12.dp)) {
                                BarButton(if (other.missing) Wording.BotMemory.discardPhone else Wording.BotMemory.takeHost) { d.choose(false, say) }
                                BarButton(if (other.missing) Wording.BotMemory.restorePhone else Wording.BotMemory.keepPhone) { d.choose(true, say) }
                            }
                        }
                    }
                }
                else -> {
                    val status = page.structural?.let { kind ->
                        page.from?.let { Wording.BotMemory.docMovedFrom(path = it) } ?: docChange(kind)
                    }
                    ReviewText(page, page.seen, page.text, !page.saving, status, d::edit) { index, accept, all ->
                        d.decide(index, accept, all, say)
                    }
                }
            }
        }
        if (d.pages.isNotEmpty()) DocsBar(d, tree, { tree = !tree }) { p -> d.open(p, say); tree = false }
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

/** The pages as Record lists them, with tree lines and the shown page picked. */
@Composable
private fun DocTree(d: DocsState, memoryMark: String?, pick: (String) -> Unit) {
    val c = LocalBaude.current
    val shown = d.doc ?: MEMORY_PAGE
    val depths = d.pages.map { it.count { ch -> ch == ':' } }
    val lines = through(depths)
    val start = Gap.rowStart + Tokens.Rows.start
    val rule = c.fg.copy(alpha = 0.30f)
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = 6.dp)) {
        for ((i, page) in d.pages.withIndex()) {
            val depth = depths[i]
            val kind = if (page == MEMORY_PAGE) memoryMark else d.marks[page]
            val picked = page == shown
            val left = start + Tokens.Rows.indent * depth
            val change = kind?.let(::docChange)
            val choose = { pick(page) }
            val clickable = if (change == null) Modifier.clickable(onClick = choose) else Modifier.tip(change, choose)
            val stem = if (depths.getOrNull(i + 1) == depth + 1) Modifier.treeStem(left + 5.dp, rule) { size.height / 2 + 6.dp.toPx() }
                else Modifier
            Box(Modifier.fillMaxWidth().treeLines(depth, lines[i], rule, start = start).then(stem)
                .padding(top = Tokens.Rows.space).padding(horizontal = 6.dp).heightIn(min = Gap.row)
                .clip(RoundedCornerShape(6.dp)).then(if (picked) Modifier.background(c.fg.copy(alpha = 0.10f)) else Modifier)
                .then(clickable).padding(start = left - 6.dp, end = Gap.rowStart),
                contentAlignment = Alignment.CenterStart) {
                Text(markedName(page.substringAfterLast(':'), kind, true),
                    style = if (page in d.files) Type.body else Type.body.copy(fontStyle = androidx.compose.ui.text.font.FontStyle.Italic),
                    color = if (page in d.files || picked) c.fg else c.dim)
            }
        }
    }
}
