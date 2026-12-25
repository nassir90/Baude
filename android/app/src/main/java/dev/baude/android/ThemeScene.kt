package dev.baude.android

import android.content.Context
import android.net.Uri
import android.util.Base64
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.foundation.background
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.dp
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.baude.android.scene.SceneRenderer
import dev.baude.android.scene.SceneView
import dev.baude.android.scene.ThemePackage
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

/** Theme packages on the phone (scene.ThemePackage): installed from a file or fetched from the host whose themes
 * Settings → Theme lists, and the one picked drawn: its colours (as a host's theme's are), its skin (Skin) and its
 * scene behind Home and the Inbox, chats as presents under its tree. */
object ThemeScene {
    /** The package of the theme picked, if it's one installed here. */
    val active = mutableStateOf<ThemePackage?>(null)
    val skin = mutableStateOf<Skin?>(null)
    /** The installed packages, by name (Settings → Theme lists them with the host's). */
    val installed = mutableStateOf<List<ThemePackage>>(emptyList())
    /** A host's package being fetched: its name → how far (0 to 1). */
    val fetching = mutableStateMapOf<String, Float>()
    /** Whether the scene's first frame is drawn: till then, its sky stands in for it. */
    val drawn = mutableStateOf(false)
    var view: SceneView? = null
    /** Whether a screen that shows the scene is up, and which shot of it. */
    val shot = mutableStateOf<String?>(null)
    /** The shot a screen (MainActivity's screen) shows the scene at, or null: it shows none. */
    fun shotOf(screen: List<String>): String? = when (screen[0]) { "contacts" -> "home"; "inbox", "ask" -> "inbox"; "chat" -> "chat"; else -> null }
    /** What the UI covers (cards, bars): a touch there isn't the scene's. */
    private val covers = HashMap<Any, Rect>()

    /** Where the packages are read (off the main thread; tests run it in place). */
    internal var io: (() -> Unit) -> Unit = { Thread(it, "theme-load").start() }
    private val main = android.os.Handler(android.os.Looper.getMainLooper())

    /** The installed packages read again, and the theme picked's drawn if it's one of them: read off the main thread,
     * then put in place on it. With no theme picked and none asked for (Settings → Theme lists them), nothing's read. */
    fun load(ctx: Context, list: Boolean = true) {
        if (!list && Settings.theme.value == null && active.value == null) return
        val want = Settings.theme.value
        io {
            val all = ThemePackage.installed(ctx)
            val pkg = want?.let { n -> all.firstOrNull { it.name == n } }
            val changed = pkg?.dir != active.value?.dir || pkg?.sha256 != active.value?.sha256
            val sk = if (changed) pkg?.let { runCatching { Skin.of(it) } } else null
            main.post {
                installed.value = all
                if (changed && Settings.theme.value == want) {
                    // (a plain skin draws over no scene, as the desktop: its package drawn without one)
                    active.value = if (sk?.getOrNull()?.plain == true && pkg?.scene != null)
                        ThemePackage(pkg.dir, JSONObject(pkg.manifest.toString()).apply { remove("scene") }) else pkg
                    skin.value = sk?.getOrNull()
                    sk?.exceptionOrNull()?.let { e -> toast(Wording.ThemePackages.sceneFailed(why = e.message ?: e.toString())) }
                }
            }
        }
    }

    /** A package's colours as a host's listing gives a theme's (Msg.Theme), from its colours.json. */
    fun colours(pkg: ThemePackage): Msg.Theme {
        fun side(o: JSONObject?): Map<String, String> = o?.let { j -> j.keys().asSequence().associateWith { j.getString(it) } }.orEmpty()
        val c = pkg.colours
        return Msg.Theme(name = pkg.name, light = side(c?.optJSONObject("light")), dark = side(c?.optJSONObject("dark")))
    }

    /** A .baudetheme opened or picked (a content: or file: uri) installed and drawn; what's said of it. */
    fun installFrom(ctx: Context, uri: Uri, done: (String) -> Unit) {
        Thread {
            val r = runCatching { ctx.contentResolver.openInputStream(uri)!!.use { ThemePackage.install(ctx, it).getOrThrow() } }
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                r.onSuccess { pkg -> use(ctx, pkg); done(Wording.ThemePackages.installed(name = pkg.title)) }
                    .onFailure { e -> done(Wording.ThemePackages.notInstalled(why = e.message ?: e.toString())) }
            }
        }.start()
    }

    /** pkg drawn and kept as Settings → Theme's. */
    fun use(ctx: Context, pkg: ThemePackage) {
        Settings.theme.value = pkg.name
        Settings.themeColours.value = colours(pkg)
        Settings.save(ctx)
        load(ctx)
    }

    /** A host's theme with a package: fetched (theme_file, a MiB at a time) unless the one here is the same, then
     * installed and drawn. */
    fun fetch(ctx: Context, hostId: String, theme: Msg.Theme, done: (String?) -> Unit = {}) {
        val name = theme.name ?: return
        val want = theme.`package` ?: return
        val here = ThemePackage.named(ctx, name)
        if (here != null && here.sha256 == want.sha256) { use(ctx, here); done(null); return }
        if (name in fetching) return
        fetching[name] = 0f
        val tmp = File(ctx.cacheDir, "theme-$name.baudetheme")
        tmp.delete()
        val total = want.size?.toLong() ?: 0L
        fun next(offset: Long) {
            Mesh.ask(hostId, Msg.ThemeFile(name = name, offset = offset).json()) { r ->
                if (r.optString("op") == Op.ERROR) {
                    fetching.remove(name); done(Msg.Error.from(r).said ?: r.optString("error")); return@ask
                }
                val piece = Base64.decode(Msg.ThemeFileReply.from(r).data.orEmpty(), Base64.DEFAULT)
                tmp.appendBytes(piece)
                val at = offset + piece.size
                fetching[name] = if (total > 0) at.toFloat() / total else 1f
                if (piece.isNotEmpty() && at < total) next(at)
                else Thread {
                    val digest = MessageDigest.getInstance("SHA-256").digest(tmp.readBytes()).joinToString("") { "%02x".format(it) }
                    val res = if (digest != want.sha256) Result.failure(IllegalStateException(Wording.ThemePackages.damaged))
                        else tmp.inputStream().use { ThemePackage.install(ctx, it) }
                    tmp.delete()
                    android.os.Handler(android.os.Looper.getMainLooper()).post {
                        fetching.remove(name)
                        res.onSuccess { use(ctx, it); done(null) }.onFailure { done(it.message) }
                    }
                }.start()
            }
        }
        next(0)
    }

    fun remove(ctx: Context, name: String) {
        ThemePackage.remove(ctx, name)
        if (Settings.theme.value == name) { Settings.theme.value = null; Settings.themeColours.value = null; Settings.save(ctx) }
        load(ctx)
    }

    // ---- touches: the UI over the scene gives it those that land on a present and nothing of its own

    fun cover(key: Any, r: Rect?) { if (r == null) covers.remove(key) else covers[key] = r }

    fun covered(p: Offset) = covers.values.any { it.contains(p) }

    /** What the scene's slot stands for, by its `bind`: "chats" (Bots and the newest chats, as Home lists them), or
     * a list of sources taken in turn, each up to `take`'s count for it, till `max`: "bots" (with their pictures),
     * "asks" (what waits on you in the Inbox) and "recent" (the newest chats that aren't Bots). */
    fun items(spec: JSONObject?): List<SceneRenderer.SlotItem> {
        val rows = sections("").flatMap { it.rows }.filter { it.depth == 0 && it.s.archived != true }
        fun chat(it: Item, kind: String = "chat") = SceneRenderer.SlotItem("${it.hostId}\u0000${it.id}", chatName(it.s) ?: Wording.Common.untitled, kind)
        val bind = spec?.optJSONArray("bind") ?: return rows.take(14).map { chat(it) }
        val max = spec.optInt("max", 12)
        val take = spec.optJSONObject("take")
        val out = ArrayList<SceneRenderer.SlotItem>()
        for (i in 0 until bind.length()) {
            val src = bind.optString(i)
            val n = minOf(take?.optInt(src, max) ?: max, max - out.size)
            if (n <= 0) continue
            out += when (src) {
                "bots" -> rows.filter { it.bot != null && !dead(it.hostId) }.take(n).map { r ->
                    val c = Contact(r.hostId, r.s)
                    Mesh.picture(c)
                    chat(r, "bot").copy(picture = Mesh.pictures[c.pictureKey]?.asAndroidBitmap() ?: initials(c.name))
                }
                "asks" -> Inbox.all().filter { (_, a) -> a.status == "waiting" }.take(n).mapNotNull { (h, a) ->
                    val v = a.versions?.lastOrNull() ?: return@mapNotNull null
                    SceneRenderer.SlotItem("ask\u0000$h\u0000${a.id}", askTitle(v), "ask")
                }
                "recent" -> rows.filter { it.bot == null }.sortedByDescending { (it.s.said ?: it.s.updated)?.toDouble() ?: 0.0 }
                    .filter { r -> out.none { it.key == "${r.hostId}\u0000${r.id}" } }.take(n).map { chat(it) }
                else -> emptyList()
            }
        }
        return out
    }

    /** The UI's glass panes over the scene, each its bounds in the window and its corners' radius (px): the scene's
     * blurred under them (SceneRenderer.frost). */
    private val glass = HashMap<Any, Pair<Rect, Float>>()

    fun glass(key: Any, r: Rect?, radius: Float = 0f) {
        if (r == null) glass.remove(key) else glass[key] = r to radius
        frostNow()
    }

    /** The glass panes told to the scene's view (again: a new view's told them as it comes). */
    fun frostNow() { view?.frost(glass.values.map { (b, rad) -> floatArrayOf(b.left, b.top, b.right, b.bottom, rad) }) }


    var open: (String, String) -> Unit = { _, _ -> }

    private val faces = HashMap<String, android.graphics.Bitmap>()

    /** A Bot without a picture's face for the scene, as its avatar has it: its initials on its colours (avatarColors). */
    private fun initials(name: String): android.graphics.Bitmap = faces.getOrPut(name) {
        val (top, bottom, fg) = avatarColors(name)
        val n = 128
        val bmp = android.graphics.Bitmap.createBitmap(n, n, android.graphics.Bitmap.Config.ARGB_8888)
        val cv = android.graphics.Canvas(bmp)
        val p = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        p.shader = android.graphics.LinearGradient(0f, 0f, 0f, n.toFloat(), top.toArgb(), bottom.toArgb(), android.graphics.Shader.TileMode.CLAMP)
        cv.drawRect(0f, 0f, n.toFloat(), n.toFloat(), p)
        p.shader = null; p.color = fg.toArgb(); p.textSize = n * 0.42f; p.textAlign = android.graphics.Paint.Align.CENTER
        p.typeface = UiFont.typeface(Mesh.app, bold = true)
        val text = dev.baude.android.initials(name)
        cv.drawText(text, n / 2f, n / 2f - (p.descent() + p.ascent()) / 2, p)
        bmp
    }
}

/** Home's stage over the scene: the open ground at the top of its list, where the tree and its presents show, as
 * scene.json's "stage" (a share of the screen's height, 0.45 if it gives none) less the bar's. */
@Composable
fun ThemeScene.stage(): androidx.compose.ui.unit.Dp {
    val share = active.value?.scene?.optDouble("stage", 0.45) ?: 0.45
    val h = with(androidx.compose.ui.platform.LocalDensity.current) { // (in the app's own dp: Settings' scale)
        androidx.compose.ui.platform.LocalWindowInfo.current.containerSize.height.toDp() }
    return (h * share.toFloat() - Gap.bar).coerceAtLeast(0.dp)
}

/** Out past the padding its parent gives it, by `by` at either side (Home's top, in the list over the scene, as wide
 * as it is over the list). */
fun Modifier.bleed(by: androidx.compose.ui.unit.Dp): Modifier = layout { m, c ->
    val extra = by.roundToPx() * 2
    val p = m.measure(c.copy(minWidth = c.minWidth + extra, maxWidth = c.maxWidth + extra))
    layout(p.width - extra, p.height) { p.place(-extra / 2, 0) }
}

/** Covers the scene where it's drawn: touches there are the UI's. */
fun Modifier.coversScene(): Modifier = if (ThemeScene.active.value == null) this else this.then(androidx.compose.ui.Modifier.composed {
    val key = remember { Any() }
    DisposableEffect(key) { onDispose { ThemeScene.cover(key, null) } }
    Modifier.onGloballyPositioned { ThemeScene.cover(key, it.boundsInWindow()) }
})

/** Frosted glass over the scene: the scene's blurred under it (while a scene's drawn; nothing otherwise). */
fun Modifier.sceneGlass(radius: androidx.compose.ui.unit.Dp = 0.dp): Modifier =
    if (ThemeScene.active.value?.scene == null) this else this.then(androidx.compose.ui.Modifier.composed {
        val key = remember { Any() }
        val px = with(androidx.compose.ui.platform.LocalDensity.current) { radius.toPx() }
        DisposableEffect(key) { onDispose { ThemeScene.glass(key, null) } }
        Modifier.onGloballyPositioned { ThemeScene.glass(key, it.boundsInWindow(), px) }
    })

/** Over the scene: a press on a present (and on nothing of the UI's) goes to the scene, the whole gesture; the rest
 * as before. */
fun Modifier.sceneTouches(): Modifier = if (ThemeScene.active.value?.scene == null) this else this.pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) {
            val e = awaitPointerEvent(PointerEventPass.Initial)
            val v = ThemeScene.view ?: continue
            val first = e.changes.firstOrNull() ?: continue
            if (e.type != PointerEventType.Press) continue
            if (ThemeScene.shot.value == null) continue // (not drawn, as with two panes: nothing of it to touch)
            val at = first.position
            if (ThemeScene.covered(at) || !v.onPresent(at.x, at.y)) continue
            first.consume()
            v.touch(0, at.x, at.y)
            while (true) {
                val m = awaitPointerEvent(PointerEventPass.Initial)
                val c = m.changes.firstOrNull { it.id == first.id } ?: break
                c.consume()
                if (!c.pressed) { v.touch(1, c.position.x, c.position.y); break }
                v.touch(2, c.position.x, c.position.y)
            }
        }
    }
}


/** The scene, behind everything (a SurfaceView under the window: the UI over it draws where it isn't see-through).
 * It draws while a screen that shows it is up and the app's in front; its presents are Home's chats. */
@Composable
fun SceneBackdrop() {
    val pkg = ThemeScene.active.value ?: return
    if (pkg.scene == null) return
    val ctx = LocalContext.current
    val shot = ThemeScene.shot.value
    val owner = LocalLifecycleOwner.current
    val view = remember(pkg.dir, pkg.sha256) {
        ThemeScene.drawn.value = false
        SceneView(ctx, pkg, object : SceneRenderer.Events {
            override fun tapped(key: String) {
                android.os.Handler(android.os.Looper.getMainLooper()).post {
                    val parts = key.split('\u0000')
                    if (parts[0] == "ask") Inbox.openAsk?.invoke(parts.getOrElse(1) { "" }, parts.getOrElse(2) { "" })
                    else ThemeScene.open(parts[0], parts.getOrElse(1) { "" })
                }
            }
            override fun stats(s: SceneRenderer.Stats) { SceneView.log(s) }
            override fun drawn() {
                android.os.Handler(android.os.Looper.getMainLooper()).post { ThemeScene.drawn.value = true }
            }
            override fun failed(why: String) {
                android.os.Handler(android.os.Looper.getMainLooper()).post { toast(Wording.ThemePackages.sceneFailed(why = why)) }
            }
        })
    }
    DisposableEffect(view, owner) {
        val obs = LifecycleEventObserver { _, ev ->
            when (ev) {
                Lifecycle.Event.ON_RESUME -> view.shown(ThemeScene.shot.value != null)
                Lifecycle.Event.ON_PAUSE -> view.shown(false)
                else -> Unit
            }
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs); view.shown(false) }
    }
    DisposableEffect(view) { ThemeScene.view = view; ThemeScene.frostNow(); onDispose { if (ThemeScene.view === view) ThemeScene.view = null } }
    LaunchedEffect(shot) {
        if (shot != null) { view.shot(shot); if (owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) view.shown(true) }
        else view.shown(false)
    }
    Mesh.tick.value
    val items = ThemeScene.items(pkg.scene?.optJSONArray("slots")?.optJSONObject(0))
    LaunchedEffect(items) { view.items(items) }
    androidx.compose.runtime.key(view) { AndroidView({ view }, Modifier.fillMaxSize()) } // (a new view, a new AndroidView: its factory runs once)
    // (while it loads, a few seconds the first time: the scene's loading colours (scene.json's "loading", top to
    // bottom; else the theme's ground), fading out once it's drawn)
    val veil by androidx.compose.animation.core.animateFloatAsState(if (ThemeScene.drawn.value) 0f else 1f,
        androidx.compose.animation.core.tween(600))
    if (veil > 0f) {
        val frame = LocalBaude.current.frame
        val colours = remember(pkg.dir, pkg.sha256) {
            pkg.scene?.optJSONArray("loading")?.let { a -> (0 until a.length()).map { Skin.color(a.optString(it), frame) } }
                ?.takeIf { it.size >= 2 } ?: listOf(frame, frame)
        }
        androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().alpha(veil)
            .background(androidx.compose.ui.graphics.Brush.verticalGradient(colours)))
    }
}
