package dev.baude.android

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import androidx.activity.compose.BackHandler
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Base64

/** Whether Files shows its folders as a gallery, kept for the next start (settings' files_gallery). */
object FilesPrefs {
    val gallery = mutableStateOf(false)
    private var loaded = false

    fun load(ctx: Context) {
        if (loaded) return
        loaded = true
        gallery.value = ctx.getSharedPreferences("files", Context.MODE_PRIVATE).getBoolean("gallery", false)
    }

    fun save(ctx: Context) {
        ctx.getSharedPreferences("files", Context.MODE_PRIVATE).edit().putBoolean("gallery", gallery.value).apply()
    }
}

/** What a chat's Files page keeps while other pages show: its root, each folder's entries as read, the folders
 * opened, what's picked, the folder its gallery shows (none: the tree), the file opened. */
class FilesState {
    val root = mutableStateOf<String?>(null)
    val entries = mutableStateMapOf<String, List<Msg.DirEntry>>()
    val open = mutableStateMapOf<String, Boolean>()
    val selected = mutableStateOf<String?>(null)
    val gallery = mutableStateOf<String?>(null)
    val file = mutableStateOf<String?>(null)
    val line = mutableStateOf<Int?>(null)
    var started = false
    val asking = HashSet<String>()
    val treeScroll = LazyListState()
    val galleryScroll = HashMap<String, LazyListState>()
}

private val fileStates = java.util.WeakHashMap<Chat, FilesState>()

fun filesState(chat: Chat): FilesState = fileStates.getOrPut(chat) { FilesState() }

private class TreeNode(val path: String, val name: String, val dir: Boolean, val ignored: Boolean, val depth: Int)

private fun parent(path: String) = path.trimEnd('/').substringBeforeLast('/').ifEmpty { "/" }

private fun nameOf(path: String) = path.trimEnd('/').substringAfterLast('/').ifEmpty { "/" }

private fun inside(root: String, path: String) = path == root || path.startsWith(root.trimEnd('/') + "/")

/** A folder's entries read from the chat's host (list_dir), kept; `.git` isn't shown. */
private fun list(chat: Chat, st: FilesState, path: String) {
    Mesh.ask(chat.hostId, Msg.ListDir(path = path).json()) { r ->
        st.asking.remove(path)
        val d = Msg.Dir.from(r)
        if (r.optString("op") == Op.DIR && d.error.isNullOrBlank()) st.entries[path] = d.entries.orEmpty().filter { it.name != ".git" }
    }
}

private fun ensure(chat: Chat, st: FilesState, path: String) {
    if (path in st.entries || !st.asking.add(path)) return
    list(chat, st, path)
}

/** The chat's folder as Baude's Files page has it: a tree of folders to open (the long-press's menu: its gallery, its
 * path), or a gallery of one folder at a time; a file read (its text; a picture shown). Read from its host (list_dir,
 * read_file). */
@Composable
fun FilesPage(chat: Chat) {
    val ctx = LocalContext.current
    FilesPrefs.load(ctx)
    val cwd = Mesh.session(chat.hostId, chat.sid)?.cwd?.ifBlank { null }
        ?: Mesh.conn(chat.hostId)?.info?.home?.ifBlank { null } ?: "/"
    val st = filesState(chat)
    val root = st.root.value ?: cwd
    if (!st.started) {
        st.started = true
        if (FilesPrefs.gallery.value) st.gallery.value = root
    }
    LaunchedEffect(FileLinks.wanted.value) { // (a link in the chat to a file or folder of this host's: shown here)
        val w = FileLinks.wanted.value ?: return@LaunchedEffect
        if (w.hostId != chat.hostId) return@LaunchedEffect
        val at = if (w.dir) w.path else parent(w.path)
        var top = root
        if (!inside(root, at)) {
            top = at
            st.root.value = at
            st.open.clear()
        }
        st.gallery.value = null
        var p = at
        val chain = ArrayList<String>()
        while (inside(top, p)) {
            chain.add(p)
            if (p == top) break
            p = parent(p)
        }
        for (f in chain) st.open[f] = true
        if (w.dir) {
            st.file.value = null
            st.selected.value = w.path
        } else {
            st.selected.value = w.path
            st.file.value = w.path
            st.line.value = w.line
        }
        FileLinks.wanted.value = null
    }
    val shown = st.gallery.value
    val wanted = HashSet<String>().apply { add(root); shown?.let { add(it) }; st.open.filter { it.value }.keys.forEach { add(it) } }
    LaunchedEffect(wanted) { wanted.forEach { ensure(chat, st, it) } }
    st.file.value?.let { f -> return FileView(chat.hostId, f, st.line.value, chat.sid) { st.file.value = null; st.line.value = null } }
    Column(Modifier.fillMaxSize()) {
        FilesHeader(chat, st, root, shown)
        Crossfade(shown, Modifier.weight(1f).fillMaxWidth(), label = "files") { folder ->
            if (folder == null) FileTree(chat, st, root) else Gallery(chat, st, folder)
        }
    }
}

@Composable
private fun FilesHeader(chat: Chat, st: FilesState, root: String, shown: String?) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    val at = shown ?: root
    Row(Modifier.fillMaxWidth().padding(start = 10.dp, end = 8.dp, top = 8.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        if (shown != null) IconButton(Adwaita.GoUp, Wording.CodeView.upFolder, enabled = shown.trimEnd('/') != root.trimEnd('/')) {
            st.gallery.value = parent(shown)
        }
        Column(Modifier.weight(1f)) {
            Text(nameOf(at), style = Type.title, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(shortPath(chat.hostId, parent(at)), style = Type.caption, color = c.dim, maxLines = 1,
                overflow = TextOverflow.StartEllipsis)
        }
        if (shown == null) IconButton(Adwaita.ViewGrid, Wording.CodeView.showGallery) {
            val picked = st.selected.value
            st.gallery.value = picked?.let { p -> if (isFolder(st, p)) p else parent(p) } ?: root
            FilesPrefs.gallery.value = true
            FilesPrefs.save(ctx)
        } else IconButton(Adwaita.ViewList, Wording.CodeView.showTree) {
            st.gallery.value = null
            FilesPrefs.gallery.value = false
            FilesPrefs.save(ctx)
        }
        IconButton(Adwaita.ViewRefresh, Wording.CodeView.readFoldersAgain) {
            if (shown != null) list(chat, st, shown)
            else {
                list(chat, st, root)
                st.open.filter { it.value }.keys.forEach { list(chat, st, it) }
            }
        }
    }
}

private fun isFolder(st: FilesState, path: String): Boolean =
    st.entries[parent(path)]?.firstOrNull { it.name == nameOf(path) }?.dir == true

private fun rowsOf(st: FilesState, root: String): List<TreeNode> {
    val out = ArrayList<TreeNode>()
    fun walk(dir: String, depth: Int) {
        for (e in st.entries[dir].orEmpty()) {
            val name = e.name.orEmpty()
            val path = dir.trimEnd('/') + "/" + name
            val folder = e.dir == true
            out.add(TreeNode(path, name, folder, e.ignored == true, depth))
            if (folder && st.open[path] == true) walk(path, depth + 1)
        }
    }
    walk(root, 0)
    return out
}

@Composable
private fun FileTree(chat: Chat, st: FilesState, root: String) {
    val c = LocalBaude.current
    val rows = rowsOf(st, root)
    val through = through(rows.map { it.depth })
    LazyColumn(Modifier.fillMaxSize(), st.treeScroll, contentPadding = PaddingValues(vertical = 6.dp)) {
        items(rows.size, key = { rows[it].path }) { i ->
            val n = rows[i]
            TreeRow(chat, st, n, through[i], c)
        }
    }
}

/** A row's long-press, where it was pressed: its menu opens at the finger. */
@OptIn(ExperimentalFoundationApi::class)
private fun Modifier.pressed(at: (Offset) -> Unit, onClick: () -> Unit, onLong: () -> Unit): Modifier =
    this.pointerInput(Unit) { awaitEachGesture { at(awaitFirstDown(requireUnconsumed = false).position) } }
        .combinedClickable(onClick = onClick, onLongClick = onLong)

@Composable
private fun TreeRow(chat: Chat, st: FilesState, n: TreeNode, through: Set<Int>, c: BaudeColors) {
    val opened = st.open[n.path] == true
    val selected = st.selected.value == n.path
    var menu by remember { mutableStateOf(false) }
    var pressed by remember { mutableStateOf(Offset.Zero) }
    var height by remember { mutableStateOf(0) }
    Box(Modifier.onSizeChanged { height = it.height }) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp).padding(top = 1.dp).clip(RoundedCornerShape(6.dp))
            .then(if (selected) Modifier.background(c.rowSelected) else Modifier)
            .treeLines(n.depth, through, c.fg.copy(alpha = 0.3f), start = 6.dp, lineX = 10.dp)
            .pressed({ pressed = it }, {
                st.selected.value = n.path
                if (n.dir) {
                    st.open[n.path] = !opened
                    ensure(chat, st, n.path)
                } else {
                    st.file.value = n.path
                    st.line.value = null
                }
            }) { menu = true }
            .heightIn(min = Gap.row)  // (the desktop's file tree's rows, a chat's in the list)
            .padding(start = 6.dp + Tokens.Rows.indent * n.depth, end = 6.dp, top = Tokens.Rows.pad, bottom = Tokens.Rows.pad),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.width(20.dp).alpha(if (n.ignored) 0.55f else 1f), contentAlignment = Alignment.Center) {
                Icon(if (!n.dir) Adwaita.TextXGeneric else if (opened) Adwaita.FolderOpen else Adwaita.Folder, null,
                    tint = c.fg, modifier = Modifier.size(16.dp.icon))
            }
            Text(n.name, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.MiddleEllipsis,
                modifier = Modifier.weight(1f).alpha(if (n.ignored) 0.55f else 1f))
        }
        val d = LocalDensity.current
        Popover(menu, { menu = false }, with(d) { DpOffset(pressed.x.toDp(), (pressed.y - height).toDp()) }) {
            RowMenu(chat, st, n.path, n.dir) { menu = false }
        }
    }
}

/** A row's menu: a folder's gallery, and its path copied. */
@Composable
private fun RowMenu(chat: Chat, st: FilesState, path: String, dir: Boolean, close: () -> Unit) {
    val ctx = LocalContext.current
    if (dir) MenuChoice(Wording.CodeView.showGallery, false) {
        close()
        st.gallery.value = path
        FilesPrefs.gallery.value = true
        FilesPrefs.save(ctx)
    }
    MenuChoice(Wording.CodeView.copyPath, false) {
        close()
        ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Path", path))
        toast(Wording.CodeView.pathCopied)
    }
}

// ---- the gallery

private class Tile(val node: TreeNode, val shape: Float)

private val pictures = PictureCache("files.pictures", 24 * 1024 * 1024, fetched = true)

private val shapes = HashMap<String, Float>()

private fun isPicture(path: String) = MediaKind.of(path) == MediaKind.IMAGE

/** A picture's shape (its width over its height, 0.25 to 4) from the head of its file (read_file), 1 if it can't be
 * told. */
private suspend fun shapeOf(hostId: String, path: String): Float = shapes.getOrPut("$hostId:$path") {
    hostFile(hostId, path, 65536, whole = false)?.let(::pictureSize)?.let { (w, h) -> (w.toFloat() / h).coerceIn(0.25f, 4f) } ?: 1f
}

private const val TILE = 120f // (a row's height at most, dp: its tiles' widths make up the page's)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Gallery(chat: Chat, st: FilesState, folder: String) {
    val c = LocalBaude.current
    val entries = st.entries[folder]
    val nodes = entries.orEmpty().map {
        TreeNode(folder.trimEnd('/') + "/" + it.name.orEmpty(), it.name.orEmpty(), it.dir == true, it.ignored == true, 0)
    }
    val dirs = nodes.filter { it.dir }
    val files = nodes.filter { !it.dir }
    val pics = files.filter { isPicture(it.path) }
    val known = remember(folder) { mutableStateMapOf<String, Float>() }
    LaunchedEffect(folder, entries) {
        for (p in pics) if (p.path !in known) known[p.path] = shapeOf(chat.hostId, p.path)
    }
    val ready = pics.all { it.path in known }
    val order = pics + files.filter { !isPicture(it.path) }
    val state = st.galleryScroll.getOrPut(folder) { LazyListState() }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val width = maxOf(120.dp, maxWidth - 16.dp)
        val rows = ArrayList<Pair<List<Tile>, Float>>()
        if (ready) {
            var line = ArrayList<Tile>()
            var sum = 0f
            for (n in order) {
                val shape = known[n.path] ?: 1f
                line.add(Tile(n, shape))
                sum += shape
                if (sum * TILE + 4 * (line.size - 1) >= width.value) {
                    rows.add(line to (width.value - 4 * (line.size - 1)) / sum)
                    line = ArrayList()
                    sum = 0f
                }
            }
            if (line.isNotEmpty()) rows.add(line to TILE)
        }
        LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (entries != null && dirs.isEmpty() && files.isEmpty()) item { Empty(Wording.CodeView.emptyFolder) }
            if (dirs.isNotEmpty()) item {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    for (d in dirs) Row(Modifier.clip(RoundedCornerShape(6.dp)).background(c.fg.copy(alpha = 0.10f))
                        .tip(d.name) { st.gallery.value = d.path }.padding(horizontal = 10.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Icon(Adwaita.Folder, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
                        Text(if (d.name.length > 18) d.name.take(8) + "…" + d.name.takeLast(9) else d.name, style = Type.body,
                            color = c.fg, maxLines = 1)
                    }
                }
            }
            items(rows.size) { i ->
                val (tiles, height) = rows[i]
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    for (t in tiles) GalleryTile(chat, st, t, t.shape * height, height)
                }
            }
        }
    }
}

@Composable
private fun GalleryTile(chat: Chat, st: FilesState, t: Tile, w: Float, h: Float) {
    val c = LocalBaude.current
    val d = LocalDensity.current
    val n = t.node
    val picture = if (!isPicture(n.path)) null else drawnPicture(pictures, "${chat.hostId}:${n.path}", with(d) { TILE.dp.roundToPx() },
        ::minOf) { hostFile(chat.hostId, n.path, sid = chat.sid) }?.picture // (its shorter side a row's height: it's cropped to its tile)
    // (a video's first frame, a PDF's first page: as a reply that links one shows it)
    val kind = MediaKind.of(n.path)
    val entry = if (kind == MediaKind.VIDEO || kind == MediaKind.PDF) st.entries[n.path.substringBeforeLast('/').ifEmpty { "/" }]?.firstOrNull { it.name == n.name } else null
    val shown = if (kind == null || entry == null) null else previewOf(remember(n.path, entry) {
        LinkedFile(kind, chat.hostId, chat.sid, n.path, entry.size?.toLong(), "${entry.size}:${entry.modified ?: ""}") }, with(d) { TILE.dp.roundToPx() })?.picture
    Box(Modifier.size(w.dp, h.dp).clip(RoundedCornerShape(6.dp)).background(c.fg.copy(alpha = 0.06f))
        .tip(n.name) { st.selected.value = n.path; st.file.value = n.path; st.line.value = null },
        contentAlignment = Alignment.Center) {
        if (picture != null) Image(picture, n.name, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        else if (shown != null) {
            Image(shown, n.name, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
            if (kind == MediaKind.VIDEO) PlayBadge(36)
        } else if (isPicture(n.path)) Icon(Adwaita.ImageXGeneric, null, tint = c.dim, modifier = Modifier.size(32.dp.icon))
        else Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Icon(kind?.let(::iconOf) ?: Adwaita.TextXGeneric, null, tint = c.dim, modifier = Modifier.size(32.dp.icon))
            Text(n.name, style = Type.caption, color = c.fg, maxLines = 1, overflow = TextOverflow.MiddleEllipsis,
                textAlign = TextAlign.Center, modifier = Modifier.widthIn(max = (w - 8).dp))
        }
    }
}

// ---- a file

private val ARCHIVES = setOf("zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst", "apk", "jar", "war", "whl")
private const val DOWNLOAD_CHUNK = 512 * 1024

internal fun guessMime(name: String): String {
    val ext = name.substringAfterLast('.', "").lowercase()
    return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
}

/** Stream a remote file across the mesh in chunks into the phone's Downloads folder. Returns (uri, mime) or throws. */
private suspend fun downloadRemoteFile(
    ctx: Context,
    hostId: String,
    path: String,
    sid: String?,
    first: ByteArray?,
    knownSize: Long?,
    onProgress: (Long, Long?) -> Unit,
): Pair<Uri, String> = withContext(Dispatchers.IO) {
    val name = path.substringAfterLast('/').ifBlank { "download" }
    val mime = guessMime(name)
    var uri: Uri? = null
    var fallbackFile: java.io.File? = null
    val out = if (Build.VERSION.SDK_INT >= 29) {
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, mime)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val inserted = ctx.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: throw java.io.IOException("Couldn't create download entry")
        uri = inserted
        ctx.contentResolver.openOutputStream(inserted) ?: throw java.io.IOException("Couldn't open download stream")
    } else {
        val dir = ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
            ?: java.io.File(ctx.cacheDir, "downloads").apply { mkdirs() }
        dir.mkdirs()
        var target = java.io.File(dir, name)
        var i = 1
        val stem = name.substringBeforeLast('.')
        val ext = if ('.' in name) "." + name.substringAfterLast('.') else ""
        while (target.exists()) target = java.io.File(dir, "$stem ($i)$ext").also { i++ }
        fallbackFile = target
        target.outputStream()
    }
    try {
        out.use { stream ->
            var pos = 0L
            var total = knownSize
            if (first != null && first.isNotEmpty()) {
                stream.write(first)
                pos = first.size.toLong()
                onProgress(pos, total)
            }
            while (total == null || pos < total) {
                coroutineContext.ensureActive()
                val r = asked(hostId, Msg.ReadFile(path = path, limit = DOWNLOAD_CHUNK, offset = pos, session = sid).json())
                val f = Msg.File.from(r)
                if (r.optString("op") != Op.FILE || !f.error.isNullOrBlank()) {
                    throw java.io.IOException(said(r, f.error).ifBlank { Wording.FileView.notText })
                }
                val chunk = Base64.getDecoder().decode(f.data.orEmpty())
                f.size?.toLong()?.let { total = it }
                if (chunk.isNotEmpty()) {
                    stream.write(chunk)
                    pos += chunk.size
                    onProgress(pos, total)
                }
                if (f.truncated != true || chunk.isEmpty() || (total != null && pos >= total)) break
            }
            stream.flush()
        }
        if (Build.VERSION.SDK_INT >= 29 && uri != null) {
            ctx.contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
            uri to mime
        } else {
            val f = fallbackFile!!
            androidx.core.content.FileProvider.getUriForFile(ctx, "${ctx.packageName}.images", f) to mime
        }
    } catch (e: Throwable) {
        if (Build.VERSION.SDK_INT >= 29 && uri != null) try { ctx.contentResolver.delete(uri, null, null) } catch (_: Exception) {}
        fallbackFile?.delete()
        throw e
    }
}

/** A file of the host's, read (read_file): its text in the code's type, a picture shown, or a download card for
 * binary / archive / large files (plus a Download button in the bar for any file). */
@Composable
private fun FileView(hostId: String, path: String, line: Int? = null, sid: String? = null, back: () -> Unit) {
    val c = LocalBaude.current
    val ctx = LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    BackHandler(onBack = back)
    var data by remember(path) { mutableStateOf<ByteArray?>(null) }
    var fileSize by remember(path) { mutableStateOf<Long?>(null) }
    var why by remember(path) { mutableStateOf<String?>(null) }
    var cut by remember(path) { mutableStateOf(false) }
    var downloadJob by remember(path) { mutableStateOf<kotlinx.coroutines.Job?>(null) }
    var dlDone by remember(path) { mutableStateOf(0L) }
    var dlTotal by remember(path) { mutableStateOf<Long?>(null) }
    var savedUri by remember(path) { mutableStateOf<Pair<Uri, String>?>(null) }
    var dlError by remember(path) { mutableStateOf<String?>(null) }

    val name = path.substringAfterLast('/')
    val ext = name.substringAfterLast('.', "").lowercase()
    // (a Markdown file shown rendered, as a reply is (BaudeInternal#642, GPUI's markdown_file); its source a tap away,
    // and from a link to one of its lines, the source at that line)
    val markdown = ext in setOf("md", "markdown", "mdx", "mdown")
    var source by remember(path) { mutableStateOf(line != null) }
    val hostLabel = Mesh.label(hostId)

    // (a video, a sound or a PDF played or paged through, a picture shown whole, each read as it's needed: HostFile)
    val kind = MediaKind.of(name)
    val media = remember(path) { mutableStateOf<LinkedFile?>(null) }
    if (kind != null && media.value == null) {
        val hit = PathCheck.find(ChatPlace(hostId, null, null, emptyList(), sid), path)
        val size = fileSize
        LaunchedEffect(hit, size) {
            if (hit != null) media.value = LinkedFile(kind, hostId, sid, hit.path, hit.size, hit.stamp)
            else if (size != null) media.value = LinkedFile(kind, hostId, sid, path, size, "$size:")
        }
    }

    LaunchedEffect(path) {
        Mesh.ask(hostId, Msg.ReadFile(path = path, limit = if (kind == null) 1_000_000 else 1, offset = 0, session = sid).json()) { r ->
            val f = Msg.File.from(r)
            if (r.optString("op") == Op.FILE && f.error.isNullOrBlank()) {
                data = Base64.getDecoder().decode(f.data.orEmpty())
                fileSize = f.size?.toLong() ?: data?.size?.toLong()
                cut = f.truncated == true || (fileSize ?: 0L) > (data?.size ?: 0)
            } else why = said(r, f.error).ifBlank { Wording.FileView.notText }
        }
    }

    fun startDownload() {
        if (downloadJob != null) return
        dlError = null
        savedUri = null
        dlDone = 0L
        dlTotal = fileSize
        downloadJob = scope.launch {
            try {
                val res = downloadRemoteFile(ctx, hostId, path, sid, data, fileSize) { done, total ->
                    dlDone = done
                    dlTotal = total
                }
                savedUri = res
                toast(Wording.FileView.saved(name = name))
            } catch (_: kotlinx.coroutines.CancellationException) {
            } catch (e: Exception) {
                dlError = e.message ?: Wording.FileView.notText
                toast(Wording.FileView.downloadFailed(name = name, why = dlError.orEmpty()))
            } finally {
                downloadJob = null
            }
        }
    }

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(name, style = Type.title, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(Wording.FileView.onHost(host = hostLabel) + if (cut && kind == null) " · its first part" else "", style = Type.caption, color = c.dim)
            }
            if (why == null && data != null && markdown) IconButton(Adwaita.TextXGeneric, // (lit while its source is shown)
                if (source) Wording.FileView.showRendered else Wording.FileView.showSource,
                background = if (source) c.fg.copy(alpha = 0.10f) else null) { source = !source }
            if (why == null && data != null) {
                IconButton(Adwaita.GoBottom, Wording.FileView.download, enabled = downloadJob == null) { startDownload() }
            }
            IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back)
        }
        Box(Modifier.fillMaxSize().padding(top = 6.dp).inside(c)) {
            val d = data
            val isBinary = remember(d) { d != null && (0 until minOf(d.size, 8192)).any { d[it] == 0.toByte() } }
            when {
                why != null -> Empty(Wording.FileView.unreadable(path = path, host = hostLabel, why = why!!))
                d == null -> {}
                kind == MediaKind.IMAGE -> media.value?.let { f ->
                    // (decoded once, as big as the screen shows it whole)
                    val screen = ctx.resources.displayMetrics
                    val got = previewOf(f, maxOf(screen.widthPixels, screen.heightPixels), asked = true)
                    if (got?.picture != null) Image(got.picture, path, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize().padding(8.dp))
                    else if (got != null) Empty(Wording.Images.cannotShow)
                }
                kind != null -> media.value?.let { f ->
                    HostPage(f, true, 0.dp, Modifier.fillMaxSize().then(if (kind == MediaKind.VIDEO) Modifier.background(androidx.compose.ui.graphics.Color.Black) else Modifier),
                        ink = if (kind == MediaKind.VIDEO) androidx.compose.ui.graphics.Color.White else c.fg, starts = false)
                }
                isBinary -> {
                    Column(
                        Modifier.fillMaxSize().padding(24.dp),
                        verticalArrangement = Arrangement.Center,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Icon(if (ext in ARCHIVES) Adwaita.PackageXGeneric else Adwaita.TextXGeneric, null,
                            tint = c.dim, modifier = Modifier.size(48.dp.icon))
                        Text(name, style = Type.title, color = c.fg, textAlign = TextAlign.Center,
                            modifier = Modifier.padding(top = 12.dp))
                        Text("${formatBytes(fileSize)} · ${Wording.FileView.onHost(host = hostLabel)}",
                            style = Type.caption, color = c.dim, modifier = Modifier.padding(top = 4.dp, bottom = 16.dp))
                        val job = downloadJob
                        val saved = savedUri
                        when {
                            job != null -> {
                                val frac = dlTotal?.takeIf { it > 0 }?.let { (dlDone.toFloat() / it).coerceIn(0f, 1f) }
                                if (frac != null) androidx.compose.material3.LinearProgressIndicator({ frac },
                                    Modifier.fillMaxWidth(0.75f).padding(bottom = 8.dp), color = c.accent, trackColor = c.rule)
                                Text("${formatBytes(dlDone)} / ${formatBytes(dlTotal)}", style = Type.caption, color = c.dim,
                                    modifier = Modifier.padding(bottom = 12.dp))
                                Button(Wording.Common.cancel) { job.cancel() }
                            }
                            saved != null -> {
                                Text(Wording.FileView.savedToDownloads, style = Type.caption, color = c.success,
                                    modifier = Modifier.padding(bottom = 12.dp))
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(Wording.Common.open, suggested = true) {
                                        try {
                                            ctx.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(saved.first, saved.second)
                                                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
                                        } catch (_: Exception) {
                                            toast(Wording.FileView.savedToDownloads)
                                        }
                                    }
                                    Button(Wording.FileView.share) {
                                        try {
                                            ctx.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND)
                                                .setType(saved.second).putExtra(Intent.EXTRA_STREAM, saved.first)
                                                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), name)
                                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                                        } catch (_: Exception) {}
                                    }
                                }
                            }
                            else -> {
                                if (dlError != null) Text(dlError!!, style = Type.caption, color = c.destructive,
                                    textAlign = TextAlign.Center, modifier = Modifier.padding(bottom = 12.dp))
                                Button(Wording.FileView.download, suggested = true) { startDownload() }
                            }
                        }
                    }
                }
                markdown && !source -> { // (rendered, as a reply's Markdown is: headings, lists, tables, code, links)
                    val text = remember(d) { String(d, Charsets.UTF_8) }
                    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = Gap.chatH, vertical = 12.dp)) {
                        MarkdownView(text, under = c.inside)
                    }
                }
                else -> {
                    val scroll = rememberScrollState()
                    Text(String(d, Charsets.UTF_8), style = Type.mono, color = c.fg, modifier = Modifier.fillMaxSize()
                        .verticalScroll(scroll).horizontalScroll(rememberScrollState()).padding(12.dp),
                        onTextLayout = { layout -> // (a link's line: scrolled to, a line from the top)
                            if (line != null && line > 1 && line <= layout.lineCount && scroll.value == 0) scope.launch {
                                scroll.scrollTo(maxOf(0f, layout.getLineTop(line - 2)).toInt())
                            }
                        })
                }
            }
        }
    }
}

