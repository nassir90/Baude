package dev.baude.android

import android.annotation.SuppressLint
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileInputStream

/** A theme package's scene, behind the app's own views: its page (manifest's scene.entry: three.js and the rest, the
 * package's code) in one WebView, transparent, kept while the theme's drawn and shown behind the screens the scene
 * names (scene.screens: Home and the Inbox). Its files are served from the package's own folder at
 * https://appassets.androidplatform.net/theme/<name>/ (WebViewAssetLoader's address, answered here), nothing else
 * reached. Kotlin tells the page what to show (window.baude.update: the chats as presents, the screen, light or dark,
 * the stage it's framed in, paused or still) and the page answers through BaudeScene (openChat, haptic, stats, ready).
 * It's paused when it isn't on screen or the app's in the background, and drawn still (settled, then left as a picture)
 * with battery saver on or animations off. Touches the app's views don't take reach it only on the stage (SceneStage):
 * Home's open ground under its bar, where the tree and its presents are. */
object SceneView {
    private const val ORIGIN = "https://appassets.androidplatform.net/theme/"
    private var web: WebView? = null
    private var loaded: String? = null  // (the package and its SHA-256 the page is of)
    private var ready = false
    private var loadStarted = 0L
    private val main = Handler(Looper.getMainLooper())

    /** The screen shown (MainActivity's), for whether the scene's behind it. */
    val screen = mutableStateOf("contacts")
    private var resumed = true
    private var stage: Pair<Float, Float>? = null  // (CSS px from the page's top: the stage's top and bottom)
    /** The chats as the scene's presents (Home's: Bots, then the newest), each {host, id, name, state, bot}. */
    var chats: List<JSONObject> = emptyList()
        set(v) { if (v.map { it.toString() } != field.map { it.toString() }) { field = v; push() } }
    /** A present tapped: its chat opened (MainActivity's). */
    var open: (String, String) -> Unit = { _, _ -> }
    /** What the page last measured (fps, CPU ms a frame, the worst frame, draw calls, heap): logged as BaudeScene. */
    val stats = mutableStateOf<String?>(null)

    /** The screens package p's scene is behind. */
    fun screensOf(p: ThemePackages.Pkg): Set<String> = p.manifest.optJSONObject("scene")?.optJSONArray("screens")
        ?.let { a -> (0 until a.length()).map { a.optString(it) }.map { if (it == "home") "contacts" else it }.toSet() }
        ?: setOf("contacts")

    /** The package whose scene is behind the screen shown, if any. */
    fun showing(): ThemePackages.Pkg? = ThemePackages.active()?.takeIf { it.scene != null && screen.value in screensOf(it) }

    /** Where the scene frames its tree, as a fraction of the screen's height (its manifest's scene.stage). */
    fun stageShare(p: ThemePackages.Pkg): Float = p.manifest.optJSONObject("scene")?.optDouble("stage", 0.4)?.toFloat() ?: 0.4f

    private fun still(ctx: Context): Boolean {
        val power = (ctx.getSystemService(Context.POWER_SERVICE) as? PowerManager)?.isPowerSaveMode == true
        val scale = android.provider.Settings.Global.getFloat(ctx.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
        return power || scale == 0f
    }

    /** The page told the state now. */
    fun push() {
        val w = web ?: return
        if (!ready) return
        val shown = showing() != null
        val s = JSONObject()
            .put("chats", JSONArray(chats))
            .put("screen", if (screen.value == "contacts") "home" else screen.value)
            .put("dark", Settings.appearance.value == "dark")
            .put("paused", !resumed || !shown)
            .put("still", still(w.context))
        s.put("stage", stage?.let { (top, bottom) -> JSONObject().put("top", top.toDouble()).put("bottom", bottom.toDouble()) }
            ?: JSONObject.NULL) // (none: the screen has no stage, and the scene frames itself)
        w.evaluateJavascript("window.baude&&window.baude.update($s)", null)
    }

    private class Bridge {
        @JavascriptInterface fun openChat(host: String, id: String) { main.post { open(host, id) } }
        @JavascriptInterface fun haptic(kind: String) {
            main.post { web?.performHapticFeedback(if (kind == "confirm") HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.CLOCK_TICK) }
        }
        @JavascriptInterface fun stats(json: String) { Log.i("BaudeScene", json); main.post { stats.value = json } }
        @JavascriptInterface fun ready() {
            main.post {
                ready = true
                Log.i("BaudeScene", "{\"firstLoadMs\":${android.os.SystemClock.elapsedRealtime() - loadStarted}}")
                push()
            }
        }
    }

    private fun mime(path: String) = when (path.substringAfterLast('.').lowercase()) {
        "html" -> "text/html"; "js", "mjs" -> "text/javascript"; "css" -> "text/css"; "json" -> "application/json"
        "png" -> "image/png"; "jpg", "jpeg" -> "image/jpeg"; "webp" -> "image/webp"; "ktx2" -> "image/ktx2"
        "glb" -> "model/gltf-binary"; "gltf" -> "model/gltf+json"; "bin" -> "application/octet-stream"
        "wasm" -> "application/wasm"; "ttf" -> "font/ttf"; "woff2" -> "font/woff2"; "mp3" -> "audio/mpeg"; "ogg" -> "audio/ogg"
        "hdr" -> "image/vnd.radiance"; "svg" -> "image/svg+xml"
        else -> "application/octet-stream"
    }

    /** The scene's WebView for package p: made, or kept if it's already of p. */
    @SuppressLint("SetJavaScriptEnabled")
    fun view(ctx: Context, p: ThemePackages.Pkg): WebView {
        val key = p.name + "@" + p.sha256
        web?.let { if (loaded == key) return it }
        destroy()
        val w = WebView(ctx.applicationContext)
        // (its ground till its first frame's drawn: the scene's own colour, else see-through)
        w.setBackgroundColor(p.manifest.optJSONObject("scene")?.optString("ground")?.let(::hexColor)?.toArgb()
            ?: android.graphics.Color.TRANSPARENT)
        w.settings.javaScriptEnabled = true
        w.settings.allowFileAccess = false
        w.settings.allowContentAccess = false
        w.settings.mediaPlaybackRequiresUserGesture = true
        w.isVerticalScrollBarEnabled = false
        w.isHorizontalScrollBarEnabled = false
        w.overScrollMode = WebView.OVER_SCROLL_NEVER
        w.isHapticFeedbackEnabled = true
        w.addJavascriptInterface(Bridge(), "BaudeScene")
        val prefix = ORIGIN + android.net.Uri.encode(p.name) + "/"
        w.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                val url = request.url.toString().substringBefore('?').substringBefore('#')
                val f = if (url.startsWith(prefix)) p.file(android.net.Uri.decode(url.removePrefix(prefix))) else null
                if (f == null || !f.isFile) return WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), null)
                return WebResourceResponse(mime(f.name), if (mime(f.name).startsWith("text/")) "utf-8" else null, 200, "OK",
                    mapOf("Cache-Control" to "no-cache", "Access-Control-Allow-Origin" to "*"), FileInputStream(f))
            }
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true // (it stays on its page)
        }
        w.webChromeClient = object : android.webkit.WebChromeClient() { // (the page's console, in the log)
            override fun onConsoleMessage(m: android.webkit.ConsoleMessage): Boolean {
                if (m.messageLevel() == android.webkit.ConsoleMessage.MessageLevel.ERROR || m.messageLevel() == android.webkit.ConsoleMessage.MessageLevel.WARNING)
                    Log.w("BaudeScene", "${m.message()} (${m.sourceId().substringAfterLast('/')}:${m.lineNumber()})")
                return true
            }
        }
        ready = false
        loaded = key
        web = w
        loadStarted = android.os.SystemClock.elapsedRealtime()
        w.loadUrl(prefix + p.scene)
        return w
    }

    fun destroy() {
        web?.let { (it.parent as? ViewGroup)?.removeView(it); it.destroy() }
        web = null
        loaded = null
        ready = false
    }

    /** The scene, filling what it's in: behind the screen's own views. */
    @Composable
    fun Background(p: ThemePackages.Pkg) {
        val ctx = LocalContext.current
        val owner = LocalLifecycleOwner.current
        DisposableEffect(owner) {
            val watch = LifecycleEventObserver { _, e ->
                when (e) {
                    Lifecycle.Event.ON_RESUME -> { resumed = true; web?.onResume(); push() }
                    Lifecycle.Event.ON_PAUSE -> { resumed = false; push(); web?.onPause() }
                    else -> {}
                }
            }
            owner.lifecycle.addObserver(watch)
            onDispose { owner.lifecycle.removeObserver(watch); push() }
        }
        LaunchedEffect(screen.value, Settings.appearance.value) { push() }
        AndroidView({ view(ctx, p).also { (it.parent as? ViewGroup)?.removeView(it) } }, Modifier.fillMaxSize())
    }

    /** The stage: the open ground where the scene takes touches (a present dragged on its string, one tapped open,
     * the tree shaken). Its place is told to the page, which frames the tree in it. */
    @Composable
    fun Stage(modifier: Modifier) {
        val ctx = LocalContext.current
        val density = ctx.resources.displayMetrics.density
        var at = androidx.compose.ui.geometry.Offset.Zero
        DisposableEffect(Unit) { onDispose { stage = null; push() } }
        Box(modifier
            .onGloballyPositioned { coords ->
                at = coords.positionInWindow()
                val w = web ?: return@onGloballyPositioned
                val loc = IntArray(2).also { w.getLocationInWindow(it) }
                val top = (at.y - loc[1]) / density
                val bottom = top + coords.size.height / density
                if (stage != top to bottom) { stage = top to bottom; push() }
            }
            // (the stage's touches are the scene's: passed to its page as a touchscreen's, and taken from the list
            // the stage scrolls in)
            .pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    val downAt = android.os.SystemClock.uptimeMillis()
                    fun send(action: Int, p: androidx.compose.ui.geometry.Offset) {
                        val w = web ?: return
                        val loc = IntArray(2).also { w.getLocationInWindow(it) }
                        val ev = MotionEvent.obtain(downAt, android.os.SystemClock.uptimeMillis(), action,
                            p.x + at.x - loc[0], p.y + at.y - loc[1], 0)
                        ev.source = android.view.InputDevice.SOURCE_TOUCHSCREEN
                        w.dispatchTouchEvent(ev)
                        ev.recycle()
                    }
                    send(MotionEvent.ACTION_DOWN, down.position)
                    down.consume()
                    while (true) {
                        val e = awaitPointerEvent()
                        val c = e.changes.firstOrNull { it.id == down.id } ?: e.changes.first()
                        if (c.pressed) { send(MotionEvent.ACTION_MOVE, c.position); e.changes.forEach { it.consume() } }
                        else { send(MotionEvent.ACTION_UP, c.position); e.changes.forEach { it.consume() }; break }
                    }
                }
            })
    }
}

/** The screen's ground: see-through where the scene's behind it, else colour. */
fun sceneGround(colour: Color): Color = if (SceneView.showing() != null) Color.Transparent else colour
