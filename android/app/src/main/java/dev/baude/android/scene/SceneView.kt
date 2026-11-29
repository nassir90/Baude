package dev.baude.android.scene

import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.opengl.GLSurfaceView
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.view.Choreographer
import javax.microedition.khronos.egl.EGL10
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.egl.EGLContext
import javax.microedition.khronos.egl.EGLDisplay

/** A theme's scene as a view: a GLSurfaceView (behind the window, the app's UI drawn over it) that draws only while
 * it's shown and the app's in front. It draws a still frame (a few times, till it's settled) and stops while Battery
 * Saver is on or animations are off (Settings → Accessibility → Remove animations); otherwise as fast as the screen asks, at most fps (30
 * at rest, 60 while a present's held). */
@SuppressLint("ViewConstructor")
class SceneView(ctx: Context, val pkg: ThemePackage, events: SceneRenderer.Events) : GLSurfaceView(ctx), Choreographer.FrameCallback {
    val renderer = SceneRenderer(pkg, events)
    private var running = false
    private var attached = false
    private var lastFrame = 0L
    var restFps = 30
    var activeFps = 60
    @Volatile var active = false

    init {
        // (its context made for GLES 3, and as it goes, everything it made deleted first: Gl.release, with the
        // context current on no surface (EGL_KHR_surfaceless_context; without it, left to the driver))
        setEGLContextFactory(object : EGLContextFactory {
            override fun createContext(egl: EGL10, display: EGLDisplay, config: EGLConfig): EGLContext =
                egl.eglCreateContext(display, config, EGL10.EGL_NO_CONTEXT, intArrayOf(0x3098 /* EGL_CONTEXT_CLIENT_VERSION */, 3, EGL10.EGL_NONE))

            override fun destroyContext(egl: EGL10, display: EGLDisplay, context: EGLContext) {
                if (egl.eglMakeCurrent(display, EGL10.EGL_NO_SURFACE, EGL10.EGL_NO_SURFACE, context)) {
                    runCatching { Gl.release() }
                    egl.eglMakeCurrent(display, EGL10.EGL_NO_SURFACE, EGL10.EGL_NO_SURFACE, EGL10.EGL_NO_CONTEXT)
                }
                egl.eglDestroyContext(display, context)
            }
        })
        setEGLConfigChooser(8, 8, 8, 8, 16, 0)
        preserveEGLContextOnPause = true
        setRenderer(renderer)
        renderMode = RENDERMODE_WHEN_DIRTY
    }

    /** Still (one frame, no motion) when the phone asks for less: Battery Saver, or animations off. */
    fun stillWanted(): Boolean {
        val pm = context.getSystemService(Context.POWER_SERVICE) as PowerManager
        val scale = Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
        return pm.isPowerSaveMode || scale == 0f
    }

    private val power = object : BroadcastReceiver() {
        override fun onReceive(c: Context?, i: Intent?) = refresh()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        attached = true
        context.registerReceiver(power, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED))
        refresh()
    }

    override fun onDetachedFromWindow() {
        attached = false
        stop()
        runCatching { context.unregisterReceiver(power) }
        super.onDetachedFromWindow()
    }

    /** The app's gone to the background, or come back. */
    fun shown(yes: Boolean) {
        if (yes) { onResume(); refresh() } else { stop(); onPause() }
    }

    fun refresh() {
        val still = stillWanted()
        renderer.still = still
        renderer.drawnFrames = 0
        start() // (still: till a few frames are drawn, then it stops)
    }

    private fun start() {
        if (running || !attached) return
        running = true
        Choreographer.getInstance().postFrameCallback(this)
    }

    private fun stop() {
        if (!running) return
        running = false
        Choreographer.getInstance().removeFrameCallback(this)
    }

    override fun doFrame(frameTimeNanos: Long) {
        if (!running) return
        if (renderer.still && !active && renderer.drawnFrames >= 3) { running = false; return }
        val fps = if (active) activeFps else restFps
        val interval = 1_000_000_000L / fps
        if (frameTimeNanos - lastFrame >= interval - 4_000_000L) {
            lastFrame = frameTimeNanos
            requestRender()
        }
        Choreographer.getInstance().postFrameCallback(this)
    }

    /** A touch from the UI over it, in this view's px: action 0 down, 1 up, 2 move, 3 cancel. */
    fun touch(action: Int, x: Float, y: Float) {
        active = action == 0 || action == 2
        queueEvent { renderer.touch(action, x, y) }
        if (renderer.still) { renderer.drawnFrames = 0; start() } // (a present moved while still: drawn till it rests)
    }

    fun items(list: List<SceneRenderer.SlotItem>) {
        renderer.setItems(list)
        if (renderer.still) { renderer.drawnFrames = 0; start() } else requestRender()
    }

    /** The UI's glass panes over it (left, top, right, bottom, corner radius, in this view's px): frosted. */
    fun frost(panes: List<FloatArray>) {
        renderer.frost = panes
        if (renderer.still) { renderer.drawnFrames = 0; start() } else requestRender()
    }

    fun shot(name: String) {
        renderer.shot = name
        if (renderer.still) { renderer.drawnFrames = 0; start() } else requestRender()
    }

    /** Whether a present is under (x, y), as last drawn. */
    fun onPresent(x: Float, y: Float): Boolean =
        renderer.hitRects.any { r -> x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3] }

    companion object {
        fun log(s: SceneRenderer.Stats) = Log.i(Gl.TAG, "fps %.1f frame %.2f ms (worst %.2f) draws %d tris %d at %dx%d msaa %d hdr %b"
            .format(s.fps, s.frameMs, s.worstMs, s.draws, s.triangles, s.width, s.height, s.samples, s.hdr))
    }
}
