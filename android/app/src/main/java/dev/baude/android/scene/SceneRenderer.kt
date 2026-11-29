package dev.baude.android.scene

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.opengl.GLES30.*
import android.opengl.GLSurfaceView
import android.os.SystemClock
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10
import kotlin.math.atan
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tan

/** A theme package's scene drawn with OpenGL ES 3: its scene.json's models placed, lit by the moon (soft shadows), a
 * hemisphere, the sky's light and point lights; HDR, multisampled, bloom over what's brighter than white, then
 * ACES-filmic tone mapping. Its slots bound to the app's things (presents for chats), tapped and dragged about.
 * Everything in here runs on the GL thread; SceneView talks to it through queueEvent and the volatile fields. */
class SceneRenderer(private val pkg: ThemePackage, private val events: Events) : GLSurfaceView.Renderer {
    interface Events {
        fun tapped(key: String)
        fun stats(s: Stats)
        fun failed(why: String)
        /** The first frame's drawn (what stood in for it can go). */
        fun drawn() {}
    }

    data class Stats(val fps: Float, val frameMs: Float, val worstMs: Float, val draws: Int, val triangles: Int,
                     val width: Int, val height: Int, val samples: Int, val hdr: Boolean)

    /** One thing a slot is bound to (a chat, a Bot, an ask): its key, what its tag says, its kind ("chat", "bot",
     * "ask": the slot's `kinds` may give each its own variants) and a picture for its tag (a Bot's). */
    data class SlotItem(val key: String, val label: String, val kind: String = "chat", val picture: Bitmap? = null)

    // ---- what the GL thread draws

    private class Prim(val vao: Int, val count: Int, val indexed: Boolean, val bounds: FloatArray, val triangles: Int,
                       val has: BooleanArray /* normal, uv, color, custom */)

    private class Surf(val m: Glb.Material, val base: Int, val mr: Int, val normal: Int, val emissive: Int, val hook: String?)

    private class Draw(val prim: Prim, val mat: Surf, var model: FloatArray, val instVbo: Int, val instCount: Int,
                       val node: String) {
        var tex: Int = 0 // (a base colour texture of its own: a tag's words)
        var visible = true
        var lastShadow = false
    }

    private class Anim(val type: String, val o: JSONObject, val draws: List<Draw>, val base: List<FloatArray>, val pivot: FloatArray)

    private class Light(val pos: FloatArray, val color: FloatArray, val intensity: Float, val range: Float, val cycle: JSONObject?)

    private class Slot(val key: String, val spec: JSONObject) {
        val draws = ArrayList<Draw>()
        val local = ArrayList<FloatArray>() // (each draw's matrix within its present)
        var body: Physics.Body? = null
        var item: SlotItem? = null
        var model: FloatArray = Mat.identity()
        var lift = 0f
    }

    private val start = SystemClock.elapsedRealtime()
    @Volatile var timeScale = 1f
    @Volatile var still = false
    private var time = 0.0
    private var last = 0L

    private var width = 1
    private var height = 1
    private var rw = 1 // (the scene's own size: the screen's times renderScale)
    private var rh = 1
    var renderScale = 0.75f

    private val draws = ArrayList<Draw>()
    private val anims = ArrayList<Anim>()
    private val lights = ArrayList<Light>()
    private val slots = ArrayList<Slot>()
    private val programs = HashMap<String, Program>()
    private val hooks = HashMap<String, String>()
    private var scene = JSONObject()
    private var physics: Physics? = null
    private val slotTemplates = HashMap<String, List<Pair<Draw, FloatArray>>>()
    @Volatile private var pending: List<SlotItem>? = null
    private var fontFace: android.graphics.Typeface? = null

    private var white = 0
    private var flatNormal = 0
    private var black = 0
    private var quadVao = 0

    // targets
    private var hdrInternal = GL_RGBA16F
    private var hdrType = GL_HALF_FLOAT
    private var hdr = true
    private var samples = 0
    private var msFbo = 0
    private var msColor = 0
    private var msDepth = 0
    private var sceneFbo = 0
    private var sceneTex = 0
    private var sceneDepth = 0
    private val bloomTex = IntArray(6)
    private val bloomFbo = IntArray(6)
    private val bloomW = IntArray(6)
    private val bloomH = IntArray(6)
    private var bloomLevels = 0
    /** A copy of the opaque scene, for hooks that refract what's behind them (sceneColor): made and filled only when
     * one of the package's hooks names it. */
    private var grab = false
    private var grabFbo = 0
    private var grabTex = 0
    private val blurTex = IntArray(4) // (the scene halved and halved again, and back up: frosted glass's blur)
    private val blurFbo = IntArray(4)
    private val blurW = IntArray(4)
    private val blurH = IntArray(4)
    private var blurLevels = 0
    /** The UI's glass panes over it (left, top, right, bottom, corner radius, in the view's px): the scene's blurred
     * under each, as frosted glass. */
    @Volatile var frost: List<FloatArray> = emptyList()
    private var shadowFbo = 0
    private var shadowTex = 0
    private var shadowSize = 1024
    private lateinit var bright: Program
    private lateinit var down: Program
    private lateinit var up: Program
    private lateinit var composite: Program
    private lateinit var stringProgram: Program
    private var stringVao = 0
    private var stringVbo = 0

    // camera
    private val camPos = floatArrayOf(0f, 2.9f, 8.6f)
    private val camAt = floatArrayOf(0f, 3.1f, 0f)
    private var camFov = 40f
    @Volatile var shot = "home"
    private var view = Mat.identity()
    private var proj = Mat.identity()
    private var viewProj = Mat.identity()
    private var lightVP = Mat.identity()
    private var sunDir = floatArrayOf(0f, 1f, 0f)
    /** The camera's matrices as last drawn, for touches on the UI thread. */
    @Volatile private var pickViewProj = Mat.identity()
    @Volatile private var pickCam = floatArrayOf(0f, 0f, 0f)
    /** Each present's box on the screen as last drawn (left, top, right, bottom in px): the UI asks whether a touch is
     * on one before giving it to the scene. */
    @Volatile var hitRects: List<FloatArray> = emptyList()
        private set

    // stats
    private var frames = 0
    private var frameMsSum = 0f
    private var worst = 0f
    private var statsAt = 0L
    private var drawCount = 0
    private var triCount = 0
    private var ready = false
    private var announced = false
    /** Frames drawn since it was last asked to be still (a still frame's drawn a few times, to settle, then stops). */
    @Volatile var drawnFrames = 0

    override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
        try {
            programs.clear()
            draws.clear(); anims.clear(); lights.clear(); slots.clear(); slotTemplates.clear()
            val ext = glGetString(GL_EXTENSIONS).orEmpty()
            hdr = "GL_EXT_color_buffer_float" in ext || "GL_EXT_color_buffer_half_float" in ext
            if (!hdr) { hdrInternal = GL_RGBA8; hdrType = GL_UNSIGNED_BYTE }
            if ("GL_EXT_texture_filter_anisotropic" in ext) {
                val a = FloatArray(1); glGetFloatv(0x84FF, a, 0); Gl.anisotropy = a[0]
            }
            white = Gl.solidTexture(255, 255, 255)
            black = Gl.solidTexture(0, 0, 0)
            flatNormal = Gl.solidTexture(128, 128, 255)
            quadVao = quad()
            bright = Gl.program(Shaders.QUAD_VS, Shaders.BRIGHT_FS)
            down = Gl.program(Shaders.QUAD_VS, Shaders.DOWN_FS)
            up = Gl.program(Shaders.QUAD_VS, Shaders.UP_FS)
            composite = Gl.program(Shaders.QUAD_VS, Shaders.COMPOSITE_FS)
            stringProgram = Gl.program(Shaders.STRING_VS, Shaders.STRING_FS)
            stringVao = Gl.gen(::glGenVertexArrays)
            glBindVertexArray(stringVao)
            stringVbo = Gl.gen(::glGenBuffers)
            glBindBuffer(GL_ARRAY_BUFFER, stringVbo)
            glBufferData(GL_ARRAY_BUFFER, STRING_SEGMENTS * 2 * 4 * 4 + 64, null, GL_DYNAMIC_DRAW)
            glEnableVertexAttribArray(0)
            glVertexAttribPointer(0, 4, GL_FLOAT, false, 0, 0)
            glBindVertexArray(0)
            load()
            renderScale = scene.optDouble("renderScale", renderScale.toDouble()).toFloat().coerceIn(0.3f, 1f)
            ready = true
        } catch (e: Throwable) {
            Log.e(Gl.TAG, "the scene couldn't be loaded", e)
            ready = false
            events.failed(e.message ?: e.toString())
        }
    }

    override fun onSurfaceChanged(gl: GL10?, w: Int, h: Int) {
        width = max(1, w); height = max(1, h)
        rw = max(1, (width * renderScale).toInt()); rh = max(1, (height * renderScale).toInt())
        if (ready) targets()
    }

    // ---- loading

    private fun load() {
        scene = pkg.scene ?: error("the package has no scene")
        scene.optJSONObject("shaders")?.let { s -> s.keys().forEach { k -> hooks[k] = pkg.text(s.getString(k)) ?: error("no ${s.getString(k)}") } }
        grab = hooks.values.any { "sceneColor" in it }
        pkg.skin?.optJSONObject("fonts")?.optString("label")?.let { f ->
            pkg.file(f)?.let { fontFace = android.graphics.Typeface.createFromFile(it) }
        }
        scene.optJSONObject("tagFont")?.let { }
        val models = HashMap<String, Pair<Glb, List<Surf>>>()
        val prims = HashMap<String, List<List<Prim>>>()
        val sm = scene.optJSONObject("models") ?: JSONObject()
        for (k in sm.keys()) {
            val bytes = pkg.file(sm.getString(k))?.readBytes() ?: error("no ${sm.getString(k)}")
            val glb = Glb.read(bytes)
            val texCache = HashMap<String, Int>()
            val mats = glb.materials.map { material(glb, it, texCache) }
            models[k] = glb to mats
            prims[k] = glb.meshes.map { m -> m.primitives.map(::upload) }
        }
        val defaultMat = Surf(Glb.Material("default", floatArrayOf(0.8f, 0.8f, 0.8f, 1f), null, 0f, 0.8f, null, null,
            floatArrayOf(0f, 0f, 0f), null, false, null, false, false, null, FloatArray(4), true, false, true, 0, true),
            white, white, flatNormal, white, null)

        fun place(model: String, at: FloatArray, only: String?, hook: String?): List<Pair<Draw, FloatArray>> {
            val (glb, mats) = models[model] ?: error("no model $model")
            val out = ArrayList<Pair<Draw, FloatArray>>()
            fun walk(i: Int, parent: FloatArray, inside: Boolean) {
                val n = glb.nodes[i]
                val m = Mat.mul(parent, n.matrix)
                val take = inside || only == null || n.name == only
                if (take && n.mesh != null) {
                    for ((pi, prim) in prims[model]!![n.mesh].withIndex()) {
                        val src = glb.meshes[n.mesh].primitives[pi]
                        val mat0 = mats.getOrNull(src.material) ?: defaultMat
                        val mat = if (hook != null && mat0.hook == null) Surf(mat0.m, mat0.base, mat0.mr, mat0.normal, mat0.emissive, hook) else mat0
                        val inst = n.instances
                        val vbo = if (inst != null && inst.count > 0) instanceBuffer(inst) else 0
                        out += Draw(prim, mat, m, vbo, inst?.count ?: 0, n.name) to n.matrix
                    }
                }
                for (c in n.children) walk(c, m, take && only != null)
            }
            val root = if (only != null) glb.nodeNamed(only) else null
            if (root != null) {
                // (a node by itself: placed with its own transform taken off, at the place's)
                walk(root, at.let { Mat.mul(it, Mat.invert(glb.nodes[root].matrix)) }, true)
            } else for (r in glb.roots) walk(r, at, false)
            return out
        }

        for (p in (scene.optJSONArray("place") ?: JSONArray()).objects()) {
            val at = placeMatrix(p)
            val made = place(p.getString("model"), at, p.optString("node").ifEmpty { null }, p.optString("hook").ifEmpty { null })
            draws += made.map { it.first }
            for (a in (p.optJSONArray("animate") ?: JSONArray()).objects()) {
                val node = a.optString("node").ifEmpty { null }
                val ds = made.map { it.first }.filter { node == null || it.node == node }
                val pivot = a.optJSONArray("pivot")?.floats() ?: ds.firstOrNull()?.let { d ->
                    val b = d.prim.bounds
                    Mat.transform(d.model, (b[0] + b[3]) / 2, (b[1] + b[4]) / 2, (b[2] + b[5]) / 2).copyOf(3)
                } ?: floatArrayOf(0f, 0f, 0f)
                anims += Anim(a.getString("type"), a, ds, ds.map { it.model.copyOf() }, pivot)
            }
        }
        for (l in (scene.optJSONArray("pointLights") ?: JSONArray()).objects()) {
            lights += Light(l.getJSONArray("position").floats(), color(l.optString("color", "#ffffff")),
                l.optDouble("intensity", 1.0).toFloat(), l.optDouble("distance", 5.0).toFloat(), l.optJSONObject("cycle"))
        }
        scene.optJSONObject("physics")?.let { ph ->
            physics = Physics(ph.optDouble("ground", 0.0).toFloat(), ph.optJSONArray("pillar")?.floats(), ph.optJSONArray("bounds")?.floats()).apply {
                gravity = ph.optDouble("gravity", 9.8).toFloat()
                round = ph.optString("shape") == "ball"
                hover = ph.optJSONObject("hover")?.let { hv ->
                    Physics.Hover(hv.optDouble("spring", 2.0).toFloat(), hv.optDouble("damping", 1.6).toFloat(),
                        hv.optDouble("wander", 0.25).toFloat(), hv.optDouble("upright", 1.5).toFloat())
                }
            }
        }
        for (s in (scene.optJSONArray("slots") ?: JSONArray()).objects()) {
            val names = HashSet<String>()
            s.getJSONArray("variants").let { a -> for (v in 0 until a.length()) names += a.getString(v) }
            s.optJSONObject("kinds")?.let { k -> k.keys().forEach { kk -> k.optJSONArray(kk)?.let { a -> for (v in 0 until a.length()) names += a.getString(v) } } }
            for (name in names) slotTemplates[name] = place(s.getString("model"), Mat.identity(), name, null)
            s.optJSONObject("drag")?.optJSONObject("string")?.let { st ->
                stringCalm = color(st.optString("color", "#f9e8b4")); stringTaut = color(st.optString("tautColor", "#e05a55"))
                physics?.apply {
                    stretch = st.optDouble("stretch", 1.4).toFloat(); force = st.optDouble("force", 42.0).toFloat()
                    damping = st.optDouble("damping", 3.2).toFloat(); snap = st.optDouble("snap", 2.4).toFloat()
                }
            }
            scene.put("_slot", s)
        }
        scene.optJSONObject("shadow")?.let { shadowSize = it.optInt("size", 1024) }
        look = readLook()
        shadowMap()
        scene.optJSONObject("camera")?.let { c -> shotOf(c, true) }
        pending?.let { applyItems(it) }
    }

    private fun placeMatrix(p: JSONObject): FloatArray {
        val pos = p.optJSONArray("position")?.floats() ?: floatArrayOf(0f, 0f, 0f)
        val rot = p.optJSONArray("rotation")?.floats()
            ?: Physics.yaw(p.optDouble("rotationY", 0.0).toFloat())
        val s = p.optJSONArray("scale")?.floats() ?: p.optDouble("scale", 1.0).toFloat().let { floatArrayOf(it, it, it) }
        val m = Mat.compose(pos, rot, s)
        val off = p.optJSONArray("offset")?.floats() ?: return m
        return Mat.mul(m, Mat.translate(off[0], off[1], off[2]))
    }

    private fun color(hex: String): FloatArray {
        val c = android.graphics.Color.parseColor(hex)
        fun lin(v: Int) = Math.pow(v / 255.0, 2.2).toFloat()
        return floatArrayOf(lin(android.graphics.Color.red(c)), lin(android.graphics.Color.green(c)), lin(android.graphics.Color.blue(c)))
    }

    private val colors = HashMap<String, FloatArray>()
    private fun colorCached(hex: String) = colors.getOrPut(hex) { color(hex) }

    private fun linearArray(o: JSONObject, key: String, fallback: FloatArray): FloatArray {
        val v = o.opt(key) ?: return fallback
        return when (v) {
            is String -> color(v)
            is JSONArray -> v.floats()
            else -> fallback
        }
    }

    private fun material(glb: Glb, m: Glb.Material, cache: HashMap<String, Int>): Surf {
        fun tex(ref: Glb.TextureRef?, srgb: Boolean, fallback: Int): Int {
            if (ref == null) return fallback
            val key = "${ref.image}/$srgb/${ref.repeat}"
            return cache.getOrPut(key) {
                val bytes = glb.imageBytes(ref.image) ?: glb.imageUri(ref.image)?.let { pkg.file(it)?.readBytes() }
                    ?: return@getOrPut fallback
                val opts = BitmapFactory.Options().apply { inPremultiplied = false; inScaled = false }
                val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts) ?: return@getOrPut fallback
                upload(bmp, ref.repeat, srgb).also { bmp.recycle() }
            }
        }
        return Surf(m, tex(m.baseColorTex, true, white), tex(m.metalRoughTex, false, white), tex(m.normalTex, false, flatNormal),
            tex(m.emissiveTex, true, white), m.hook)
    }

    /** A bitmap as a mipmapped texture: sRGB (colours) or linear (normals, roughness). */
    private fun upload(bmp0: Bitmap, repeat: Boolean, srgb: Boolean): Int {
        val bmp = if (bmp0.config == Bitmap.Config.ARGB_8888) bmp0 else bmp0.copy(Bitmap.Config.ARGB_8888, false)
        val buf = ByteBuffer.allocateDirect(bmp.byteCount).order(ByteOrder.nativeOrder())
        bmp.copyPixelsToBuffer(buf)
        buf.position(0)
        val t = Gl.gen(::glGenTextures)
        glBindTexture(GL_TEXTURE_2D, t)
        glPixelStorei(GL_UNPACK_ALIGNMENT, 1)
        glTexImage2D(GL_TEXTURE_2D, 0, if (srgb) GL_SRGB8_ALPHA8 else GL_RGBA8, bmp.width, bmp.height, 0, GL_RGBA, GL_UNSIGNED_BYTE, buf)
        glGenerateMipmap(GL_TEXTURE_2D)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR_MIPMAP_LINEAR)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR)
        val wrap = if (repeat) GL_REPEAT else GL_CLAMP_TO_EDGE
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, wrap)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, wrap)
        if (Gl.anisotropy > 1f) glTexParameterf(GL_TEXTURE_2D, 0x84FE, min(Gl.anisotropy, 8f))
        if (bmp !== bmp0) bmp.recycle()
        return t
    }

    private fun upload(p: Glb.Primitive): Prim {
        val vao = Gl.gen(::glGenVertexArrays)
        glBindVertexArray(vao)
        fun attr(loc: Int, data: FloatArray?, n: Int): Boolean {
            if (data == null) { glDisableVertexAttribArray(loc); return false }
            Gl.arrayBuffer(data)
            glEnableVertexAttribArray(loc)
            glVertexAttribPointer(loc, n, GL_FLOAT, false, 0, 0)
            return true
        }
        attr(0, p.positions, 3)
        val has = booleanArrayOf(attr(1, p.normals, 3), attr(2, p.uvs, 2), attr(3, p.colors, 4), attr(4, p.custom, 4))
        val idx = p.indices
        if (idx != null) {
            val b = Gl.gen(::glGenBuffers)
            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, b)
            glBufferData(GL_ELEMENT_ARRAY_BUFFER, idx.size * 4, Gl.ints(idx), GL_STATIC_DRAW)
        }
        glBindVertexArray(0)
        val count = idx?.size ?: p.vertexCount
        return Prim(vao, count, idx != null, p.bounds, count / 3, has)
    }

    /** EXT_mesh_gpu_instancing's instances as a buffer of matrices and _CUSTOM (20 floats each). */
    private fun instanceBuffer(inst: Glb.Instances): Int {
        val data = FloatArray(inst.count * 20)
        for (i in 0 until inst.count) {
            val t = inst.translation?.let { floatArrayOf(it[i * 3], it[i * 3 + 1], it[i * 3 + 2]) } ?: floatArrayOf(0f, 0f, 0f)
            val r = inst.rotation?.let { floatArrayOf(it[i * 4], it[i * 4 + 1], it[i * 4 + 2], it[i * 4 + 3]) } ?: floatArrayOf(0f, 0f, 0f, 1f)
            val s = inst.scale?.let { floatArrayOf(it[i * 3], it[i * 3 + 1], it[i * 3 + 2]) } ?: floatArrayOf(1f, 1f, 1f)
            Mat.compose(t, r, s).copyInto(data, i * 20)
            inst.custom?.copyInto(data, i * 20 + 16, i * 4, i * 4 + 4)
        }
        return Gl.arrayBuffer(data)
    }

    private fun quad(): Int {
        val vao = Gl.gen(::glGenVertexArrays)
        glBindVertexArray(vao)
        Gl.arrayBuffer(floatArrayOf(-1f, -1f, 3f, -1f, -1f, 3f))
        glEnableVertexAttribArray(0)
        glVertexAttribPointer(0, 2, GL_FLOAT, false, 0, 0)
        glBindVertexArray(0)
        return vao
    }

    private fun program(hook: String?, shadow: Boolean): Program = programs.getOrPut("${hook.orEmpty()}|$shadow") {
        val src = hook?.let { hooks[it] ?: error("no shader $it") }
        if (shadow) Gl.program(Shaders.vertex(src, true), Shaders.shadowFragment(src))
        else Gl.program(Shaders.vertex(src, false), Shaders.surfaceFragment(src, MAX_LIGHTS))
    }

    // ---- targets

    private fun shadowMap() {
        shadowTex = Gl.gen(::glGenTextures)
        glBindTexture(GL_TEXTURE_2D, shadowTex)
        glTexImage2D(GL_TEXTURE_2D, 0, GL_DEPTH_COMPONENT24, shadowSize, shadowSize, 0, GL_DEPTH_COMPONENT, GL_UNSIGNED_INT, null)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_COMPARE_MODE, GL_COMPARE_REF_TO_TEXTURE)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_COMPARE_FUNC, GL_LEQUAL)
        shadowFbo = Gl.gen(::glGenFramebuffers)
        glBindFramebuffer(GL_FRAMEBUFFER, shadowFbo)
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_TEXTURE_2D, shadowTex, 0)
        glDrawBuffers(1, intArrayOf(GL_NONE), 0)
        glReadBuffer(GL_NONE)
        glBindFramebuffer(GL_FRAMEBUFFER, 0)
    }

    private fun targets() {
        fun del(vararg fbo: Int) { glDeleteFramebuffers(fbo.size, fbo, 0) }
        if (sceneFbo != 0) {
            del(msFbo, sceneFbo); glDeleteRenderbuffers(3, intArrayOf(msColor, msDepth, sceneDepth), 0)
            glDeleteTextures(1, intArrayOf(sceneTex), 0)
            glDeleteFramebuffers(bloomLevels, bloomFbo, 0); glDeleteTextures(bloomLevels, bloomTex, 0)
            if (grabFbo != 0) { del(grabFbo); glDeleteTextures(1, intArrayOf(grabTex), 0); grabFbo = 0 }
            glDeleteFramebuffers(blurLevels, blurFbo, 0); glDeleteTextures(blurLevels, blurTex, 0)
        }
        val format = if (hdr) GL_RGBA else GL_RGBA
        sceneTex = Gl.targetTexture(rw, rh, hdrInternal, format, hdrType)
        sceneFbo = Gl.framebuffer(sceneTex)
        sceneDepth = Gl.gen(::glGenRenderbuffers)
        glBindRenderbuffer(GL_RENDERBUFFER, sceneDepth)
        glRenderbufferStorage(GL_RENDERBUFFER, GL_DEPTH_COMPONENT24, rw, rh)
        glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_RENDERBUFFER, sceneDepth)
        // (multisampled, where it can be: 4×)
        val most = IntArray(1)
        glGetIntegerv(GL_MAX_SAMPLES, most, 0)
        samples = min(scene.optInt("samples", 4), most[0])
        msFbo = 0
        if (samples > 1) {
            msFbo = Gl.gen(::glGenFramebuffers)
            glBindFramebuffer(GL_FRAMEBUFFER, msFbo)
            msColor = Gl.gen(::glGenRenderbuffers)
            glBindRenderbuffer(GL_RENDERBUFFER, msColor)
            glRenderbufferStorageMultisample(GL_RENDERBUFFER, samples, hdrInternal, rw, rh)
            glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, msColor)
            msDepth = Gl.gen(::glGenRenderbuffers)
            glBindRenderbuffer(GL_RENDERBUFFER, msDepth)
            glRenderbufferStorageMultisample(GL_RENDERBUFFER, samples, GL_DEPTH_COMPONENT24, rw, rh)
            glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_RENDERBUFFER, msDepth)
            if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) {
                Log.w(Gl.TAG, "no multisampling at $samples×")
                samples = 0; msFbo = 0
            }
        }
        if (grab) { grabTex = Gl.targetTexture(rw, rh, hdrInternal, format, hdrType); grabFbo = Gl.framebuffer(grabTex) }
        var w = max(1, rw / 2); var h = max(1, rh / 2)
        bloomLevels = 0
        while (bloomLevels < 6 && w >= 4 && h >= 4) {
            bloomTex[bloomLevels] = Gl.targetTexture(w, h, hdrInternal, format, hdrType)
            bloomFbo[bloomLevels] = Gl.framebuffer(bloomTex[bloomLevels])
            bloomW[bloomLevels] = w; bloomH[bloomLevels] = h
            bloomLevels++
            w /= 2; h /= 2
        }
        w = max(1, rw / 2); h = max(1, rh / 2)
        blurLevels = 0
        while (blurLevels < 4 && w >= 4 && h >= 4) {
            blurTex[blurLevels] = Gl.targetTexture(w, h, hdrInternal, format, hdrType)
            blurFbo[blurLevels] = Gl.framebuffer(blurTex[blurLevels])
            blurW[blurLevels] = w; blurH[blurLevels] = h
            blurLevels++
            w /= 2; h /= 2
        }
        glBindFramebuffer(GL_FRAMEBUFFER, 0)
        Gl.check("targets")
    }

    // ---- what the UI asks for

    fun setItems(items: List<SlotItem>) { pending = items }

    /** A touch, in the view's px: on a present, it's held (a tap opens it, a drag pulls it on its string). */
    private var held: Slot? = null
    private var downAt = floatArrayOf(0f, 0f)
    private var moved = false
    private var planePoint = floatArrayOf(0f, 0f, 0f)
    private var planeNormal = floatArrayOf(0f, 0f, 1f)

    fun touch(action: Int, x: Float, y: Float) {
        when (action) {
            0 -> { // down
                val (o, d) = ray(x, y)
                var best: Slot? = null
                var bestT = Float.MAX_VALUE
                var bestLocal = floatArrayOf(0f, 0f, 0f)
                for (s in slots) {
                    val b = s.body ?: continue
                    // (the ray in the box's own space, against its box)
                    val inv = Physics.conj(b.q)
                    val lo = Physics.rotate(inv, floatArrayOf(o[0] - b.p[0], o[1] - b.p[1], o[2] - b.p[2]))
                    val ld = Physics.rotate(inv, d)
                    var t0 = -Float.MAX_VALUE; var t1 = Float.MAX_VALUE
                    var hit = true
                    for (k in 0..2) {
                        val hk = b.half[k] * 1.15f + 0.05f
                        if (kotlin.math.abs(ld[k]) < 1e-6f) { if (kotlin.math.abs(lo[k]) > hk) hit = false; continue }
                        var a = (-hk - lo[k]) / ld[k]; var c = (hk - lo[k]) / ld[k]
                        if (a > c) { val tt = a; a = c; c = tt }
                        t0 = max(t0, a); t1 = min(t1, c)
                    }
                    if (hit && t0 <= t1 && t1 > 0 && t0 < bestT) {
                        bestT = t0; best = s
                        bestLocal = floatArrayOf(lo[0] + ld[0] * t0, lo[1] + ld[1] * t0, lo[2] + ld[2] * t0)
                    }
                }
                held = best
                moved = false
                downAt = floatArrayOf(x, y)
                if (best != null) {
                    val b = best.body!!
                    planePoint = b.world(bestLocal)
                    planeNormal = Mat.norm(floatArrayOf(pickCam[0] - planePoint[0], 0f, pickCam[2] - planePoint[2]))
                    physics?.pull = Physics.Pull(b, bestLocal).also { planePoint.copyInto(it.target) }
                    b.wake()
                }
            }
            2 -> { // move
                val s = held ?: return
                if (!moved && kotlin.math.hypot(x - downAt[0], y - downAt[1]) < 14f) return
                moved = true
                val (o, d) = ray(x, y)
                val denom = d[0] * planeNormal[0] + d[1] * planeNormal[1] + d[2] * planeNormal[2]
                if (kotlin.math.abs(denom) < 1e-5f) return
                val t = ((planePoint[0] - o[0]) * planeNormal[0] + (planePoint[1] - o[1]) * planeNormal[1] +
                    (planePoint[2] - o[2]) * planeNormal[2]) / denom
                val p = physics?.pull ?: return
                if (p.body !== s.body) return
                p.target[0] = o[0] + d[0] * t
                p.target[1] = max(o[1] + d[1] * t, (physics?.groundY ?: 0f) + 0.04f)
                p.target[2] = o[2] + d[2] * t
            }
            1, 3 -> { // up, cancel
                val s = held
                held = null
                physics?.pull = null
                if (action == 1 && s != null && !moved) {
                    s.item?.key?.let(events::tapped)
                    s.body?.let { it.v[1] += 2.2f; it.wake() }
                }
            }
        }
    }

    private fun ray(x: Float, y: Float): Pair<FloatArray, FloatArray> {
        val inv = Mat.invert(pickViewProj)
        val nx = x / width * 2 - 1
        val ny = 1 - y / height * 2
        val a = Mat.transform(inv, nx, ny, -1f)
        val b = Mat.transform(inv, nx, ny, 1f)
        val p0 = floatArrayOf(a[0] / a[3], a[1] / a[3], a[2] / a[3])
        val p1 = floatArrayOf(b[0] / b[3], b[1] / b[3], b[2] / b[3])
        return p0 to Mat.norm(floatArrayOf(p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]))
    }

    // ---- slots

    private fun applyItems(items: List<SlotItem>) {
        val spec = scene.optJSONObject("_slot") ?: return
        val max = spec.optInt("max", 12)
        val want = items.take(max)
        val keep = slots.associateBy { it.key }
        val next = ArrayList<Slot>()
        for ((i, it) in want.withIndex()) {
            val s = keep[it.key] ?: newSlot(spec, it.key, i, it.kind)
            if (s.item != it) { s.item = it; tag(s, spec) }
            next += s
        }
        for (old in slots) if (old !in next) {
            old.draws.forEach { d -> if (d.tex != 0) glDeleteTextures(1, intArrayOf(d.tex), 0) }
            old.body?.let { physics?.bodies?.remove(it) }
        }
        slots.clear(); slots += next
    }

    private fun newSlot(spec: JSONObject, key: String, index: Int, kind: String): Slot {
        val s = Slot(key, spec)
        val variants = spec.optJSONObject("kinds")?.optJSONArray(kind)?.takeIf { it.length() > 0 } ?: spec.getJSONArray("variants")
        val h = key.hashCode()
        val variant = variants.getString(Math.floorMod(h, variants.length()))
        val template = slotTemplates[variant].orEmpty()
        val box = floatArrayOf(Float.MAX_VALUE, Float.MAX_VALUE, Float.MAX_VALUE, -Float.MAX_VALUE, -Float.MAX_VALUE, -Float.MAX_VALUE)
        for ((d, _) in template) {
            val nd = Draw(d.prim, d.mat, d.model.copyOf(), d.instVbo, d.instCount, d.node)
            s.draws += nd
            s.local += d.model.copyOf()
            if (d.node.startsWith("box") || d.node == variant || template.size == 1) {
                val b = d.prim.bounds
                for (cx in 0..1) for (cy in 0..1) for (cz in 0..1) {
                    val p = Mat.transform(d.model, b[cx * 3], b[1 + cy * 3], b[2 + cz * 3])
                    for (k in 0..2) { box[k] = min(box[k], p[k]); box[k + 3] = max(box[k + 3], p[k]) }
                }
            }
        }
        if (box[0] > box[3]) for (k in 0..2) { box[k] = -0.3f; box[k + 3] = 0.3f }
        // (its matrices made about the box's centre, so the body turns it about that)
        val c = floatArrayOf((box[0] + box[3]) / 2, (box[1] + box[4]) / 2, (box[2] + box[5]) / 2)
        for (i in s.local.indices) s.local[i] = Mat.mul(Mat.translate(-c[0], -c[1], -c[2]), s.local[i])
        val half = floatArrayOf((box[3] - box[0]) / 2, (box[4] - box[1]) / 2, (box[5] - box[2]) / 2)
        val layout = spec.optJSONObject("layout") ?: JSONObject()
        val at = if (layout.optString("type") == "scatter") scatter(index, layout) else null
        val (x, z, yaw) = if (at != null) Triple(at[0], at[2], 0f) else arcs(index, layout)
        physics?.let { ph ->
            val b = Physics.Body(half, spec.optDouble("mass", 1.0).toFloat())
            b.p[0] = x; b.p[2] = z
            b.p[1] = ph.groundY + half[1] + (if (ready && slots.isNotEmpty()) 1.6f else 0.02f)
            if (at != null && ph.hover != null) {
                // (a floating one's home is its place; a new one rises to it from the ground, the first ones are there)
                b.home = at; b.phase = hash(key)
                if (!ready || slots.isEmpty()) b.p[1] = at[1]
            } else if (at != null) b.p[1] = at[1]
            Physics.yaw(yaw).copyInto(b.q)
            ph.bodies += b
            s.body = b
        }
        if (physics == null) s.model = Mat.mul(Mat.translate(x, at?.get(1) ?: half[1], z), Mat.rotateY(yaw))
        return s
    }

    /** The index'th place scattered through layout's box ([x0, x1, y0, y1, z0, z1]), evenly (an R3 low-discrepancy
     * sequence, from the front), so a chat keeps its place as others come and go after it. */
    private fun scatter(index: Int, l: JSONObject): FloatArray {
        val b = l.optJSONArray("box")?.floats() ?: floatArrayOf(-3f, 3f, 1f, 5f, -1f, 1f)
        val g = floatArrayOf(0.8191725f, 0.6710436f, 0.5497005f)
        return FloatArray(3) { k -> val u = (0.5f + g[k] * (index + 1)) % 1f; b[k * 2] + (b[k * 2 + 1] - b[k * 2]) * u }
    }

    private fun hash(key: String) = (Math.floorMod(key.hashCode() * 2654435761L.toInt(), 1000)) / 1000f

    /** The index'th place in front-facing arcs round the tree (rings out from radius r0, dr apart). */
    private fun arcs(index: Int, l: JSONObject): Triple<Float, Float, Float> {
        val r0 = l.optDouble("r0", 1.75).toFloat()
        val dr = l.optDouble("dr", 0.85).toFloat()
        val gap = l.optDouble("spacing", 0.95).toFloat()
        var left = index
        var ring = 0
        while (true) {
            val r = r0 + dr * ring
            val span = (Math.PI * max(0.8, 1.3 - 0.1 * ring)).toFloat()
            val fits = max(3, floor(r * span / gap).toInt())
            if (left < fits) {
                val a = (Math.PI / 2).toFloat() + ((left + 0.5f) / fits - 0.5f) * span
                return Triple(cos(a) * r, sin(a) * r, sin(index * 2.3f) * 0.4f)
            }
            left -= fits
            ring++
        }
    }

    /** A present's tag: its chat's name written on the tag's paper, as a texture of its own. */
    private fun tag(s: Slot, spec: JSONObject) {
        val t = spec.optJSONObject("tag") ?: return
        val node = t.optString("node", "tag")
        val label = s.item?.label.orEmpty()
        val w = t.optInt("width", 320); var h = t.optInt("height", 96)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val cv = android.graphics.Canvas(bmp)
        val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        paint.color = android.graphics.Color.parseColor(t.optString("paper", "#f7f1e3"))
        cv.drawRoundRect(0f, 0f, w.toFloat(), h.toFloat(), h * 0.19f, h * 0.19f, paint)
        // (a hole for its string, unless "hole" is "none"; its words centred with "align": "center", a soft glow of
        // "glow" behind them, in up to "lines" lines)
        val hole = t.optString("hole", "#c9b98f")
        val left = if (hole == "none") h * 0.15f else h * 0.44f
        if (hole != "none") { paint.color = android.graphics.Color.parseColor(hole); cv.drawCircle(h * 0.23f, h / 2f, h * 0.075f, paint) }
        paint.color = android.graphics.Color.parseColor(t.optString("ink", "#2a1d14"))
        paint.typeface = fontFace ?: android.graphics.Typeface.create(android.graphics.Typeface.SERIF, android.graphics.Typeface.BOLD)
        var lines = t.optInt("lines", 1).coerceIn(1, 3)
        val centre = t.optString("align") == "center"
        val room = w - left - h * 0.15f
        // (a picture of its own (a Bot's), round, over its words, which then keep to one line under it)
        val pic = s.item?.picture
        if (pic != null && centre) {
            val d = h * 0.6f
            val shader = android.graphics.BitmapShader(pic, android.graphics.Shader.TileMode.CLAMP, android.graphics.Shader.TileMode.CLAMP)
            val m = android.graphics.Matrix(); val sc = d / minOf(pic.width, pic.height)
            m.setScale(sc, sc); m.postTranslate(w / 2f - pic.width * sc / 2, h * 0.04f + d / 2 - pic.height * sc / 2)
            shader.setLocalMatrix(m)
            val pp = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply { this.shader = shader }
            t.optString("glow").ifEmpty { null }?.let { g ->
                cv.drawCircle(w / 2f, h * 0.04f + d / 2, d / 2 + h * 0.02f, android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply { color = android.graphics.Color.parseColor(g) }) }
            cv.drawCircle(w / 2f, h * 0.04f + d / 2, d / 2, pp)
            cv.translate(0f, h * 0.64f); h = (h * 0.36f).toInt(); lines = 1
        }
        val glow = t.optString("glow").ifEmpty { null }?.let(android.graphics.Color::parseColor)
        if (glow != null) paint.setShadowLayer(h * 0.08f / lines, 0f, h * 0.012f, glow)
        var size = h * (if (pic != null && centre) 0.78f else 0.5f) / lines.coerceAtMost(2) * (if (lines > 1) 1.25f else 1f)
        paint.textSize = size
        fun split(): List<String> {
            if (lines == 1 || paint.measureText(label) <= room) return listOf(label)
            val words = label.split(' ')
            val out = ArrayList<String>(); var line = ""
            for (wd in words) {
                val next = if (line.isEmpty()) wd else "$line $wd"
                if (paint.measureText(next) <= room || line.isEmpty()) line = next else { out += line; line = wd }
            }
            if (line.isNotEmpty()) out += line
            return if (out.size <= lines) out else out.take(lines - 1) + out.drop(lines - 1).joinToString(" ")
        }
        var rows = split()
        while (rows.any { paint.measureText(it) > room } && size > h * 0.16f) { size -= 1f; paint.textSize = size; rows = split() }
        rows = rows.map { r -> var x = r; while (paint.measureText(x) > room && x.length > 1) x = x.dropLast(2) + "…"; x }
        val fm = paint.fontMetrics
        val lh = (fm.descent - fm.ascent) * 1.02f
        val top = h / 2f - lh * rows.size / 2f
        if (centre) paint.textAlign = android.graphics.Paint.Align.CENTER
        for ((i, r) in rows.withIndex())
            cv.drawText(r, if (centre) left + room / 2 else left, top + lh * i - fm.ascent, paint)
        val tex = upload(bmp, false, true)
        bmp.recycle()
        for (d in s.draws) if (d.node == node) { if (d.tex != 0) glDeleteTextures(1, intArrayOf(d.tex), 0); d.tex = tex }
    }

    // ---- each frame

    override fun onDrawFrame(gl: GL10?) {
        val t0 = SystemClock.elapsedRealtimeNanos()
        if (!ready) { glClearColor(0.01f, 0.03f, 0.1f, 1f); glClear(GL_COLOR_BUFFER_BIT); return }
        pending?.let { pending = null; applyItems(it) }
        val now = SystemClock.elapsedRealtime()
        val dt = if (last == 0L) 1f / 60f else min((now - last) / 1000f, 1f / 15f)
        last = now
        if (still) time = scene.optDouble("stillTime", 4.0) else time += dt * timeScale
        val t = time.toFloat()
        // (still: the presents settled at once, in one go, unless one's being pulled about)
        physics?.let { ph -> if (!still || ph.pull != null) ph.step(dt) else if (drawnFrames < 3) repeat(90) { ph.step(1 / 60f) } }
        camera(dt)
        physics?.face = camPos.copyOf()
        animate(t)
        slotsFrame(t)
        // (the shadows drawn again only while something casting one moves: a present awake, else every 4th frame for
        // the needles' stirring; a still frame draws them once)
        lightCount = lightsNow(t)
        val moving = physics?.bodies?.any { !it.asleep && it.home == null } == true || physics?.pull != null
        if (moving || still || frameNo % 4 == 0) shadowPass(t)
        frameNo++
        mainPass(t)
        post()
        drawnFrames++
        if (!announced) { announced = true; events.drawn() }
        stats(t0)
    }

    private fun shotOf(c: JSONObject, jump: Boolean) {
        val portrait = height > width
        val shots = c.optJSONObject("shots")
        val base = shots?.optJSONObject(shot) ?: c
        val s = if (portrait) base.optJSONObject("portrait") ?: base else base
        val p = s.optJSONArray("position")?.floats() ?: return
        val a = s.optJSONArray("target")?.floats() ?: return
        camFov = s.optDouble("fov", c.optDouble("fov", 40.0)).toFloat()
        if (jump) { p.copyInto(camPos); a.copyInto(camAt) }
        else { p.copyInto(goalPos); a.copyInto(goalAt) }
    }

    private val goalPos = FloatArray(3)
    private val goalAt = FloatArray(3)

    private fun camera(dt: Float) {
        val c = scene.optJSONObject("camera") ?: JSONObject()
        shotOf(c, false)
        val k = if (still) 1f else 1f - exp(-3.2f * dt)
        for (i in 0..2) { camPos[i] += (goalPos[i] - camPos[i]) * k; camAt[i] += (goalAt[i] - camAt[i]) * k }
        val aspect = width.toFloat() / height
        // (a tall screen widens the view so the scene's width still fits)
        val fov = Math.toDegrees(2 * atan(tan(Math.toRadians(camFov / 2.0)) * max(1.0, c.optDouble("fitAspect", 1.55) / aspect))).toFloat()
        view = Mat.lookAt(camPos, camAt)
        proj = Mat.perspective(min(fov, 100f), aspect, c.optDouble("near", 0.1).toFloat(), c.optDouble("far", 1200.0).toFloat())
        viewProj = Mat.mul(proj, view)
        camRight[0] = view[0]; camRight[1] = view[4]; camRight[2] = view[8]
        camUp[0] = view[1]; camUp[1] = view[5]; camUp[2] = view[9]
        pickViewProj = viewProj.copyOf()
        pickCam = camPos.copyOf()
        val sun = scene.optJSONObject("sun") ?: JSONObject()
        sunDir = Mat.norm(sun.optJSONArray("direction")?.floats() ?: floatArrayOf(-12f, 18f, 8f))
        val sh = scene.optJSONObject("shadow") ?: JSONObject()
        val centre = sh.optJSONArray("center")?.floats() ?: floatArrayOf(0f, 2f, 0f)
        val e = sh.optDouble("extent", 10.0).toFloat()
        val eye = floatArrayOf(centre[0] + sunDir[0] * 30, centre[1] + sunDir[1] * 30, centre[2] + sunDir[2] * 30)
        lightVP = Mat.mul(Mat.ortho(-e, e, -e, e, 1f, 60f), Mat.lookAt(eye, centre, floatArrayOf(0f, 1f, 0f)))
    }

    private fun animate(t: Float) {
        for (a in anims) {
            val o = a.o
            val speed = o.optDouble("speed", 1.0).toFloat()
            val amount = o.optDouble("amount", 0.0).toFloat()
            val p = a.pivot
            val m: FloatArray = when (a.type) {
                "faceCamera" -> {
                    val yaw = atan2(camPos[0] - p[0], camPos[2] - p[2]) + sin(t * speed) * amount
                    Mat.mul(Mat.translate(p[0], p[1], p[2]), Mat.mul(Mat.rotateY(yaw), Mat.translate(-p[0], -p[1], -p[2])))
                }
                "spin" -> Mat.mul(Mat.translate(p[0], p[1], p[2]), Mat.mul(Mat.rotateY(t * speed), Mat.translate(-p[0], -p[1], -p[2])))
                "sway" -> Mat.mul(Mat.translate(p[0], p[1], p[2]), Mat.mul(Mat.rotateY(sin(t * speed) * amount), Mat.translate(-p[0], -p[1], -p[2])))
                "bob" -> Mat.translate(0f, sin(t * speed) * amount, 0f)
                "pulse" -> {
                    val s = 1f + sin(t * speed) * amount
                    Mat.mul(Mat.translate(p[0], p[1], p[2]), Mat.mul(Mat.scale(s), Mat.translate(-p[0], -p[1], -p[2])))
                }
                else -> continue
            }
            for ((i, d) in a.draws.withIndex()) d.model = Mat.mul(m, a.base[i])
        }
    }

    private fun slotsFrame(t: Float) {
        val rects = ArrayList<FloatArray>(slots.size)
        for (s in slots) {
            val m = s.body?.matrix() ?: s.model
            for ((i, d) in s.draws.withIndex()) d.model = Mat.mul(m, s.local[i])
            s.body?.let { b ->
                // (its box on the screen, for the UI's touches)
                var l = Float.MAX_VALUE; var tp = Float.MAX_VALUE; var r = -Float.MAX_VALUE; var bt = -Float.MAX_VALUE
                for (cx in -1..1 step 2) for (cy in -1..1 step 2) for (cz in -1..1 step 2) {
                    val w = b.world(floatArrayOf(cx * b.half[0], cy * b.half[1], cz * b.half[2]))
                    val c = Mat.transform(viewProj, w[0], w[1], w[2])
                    if (c[3] <= 0f) continue
                    val sx = (c[0] / c[3] * 0.5f + 0.5f) * width
                    val sy = (0.5f - c[1] / c[3] * 0.5f) * height
                    l = min(l, sx); r = max(r, sx); tp = min(tp, sy); bt = max(bt, sy)
                }
                if (l < r) rects += floatArrayOf(l, tp, r, bt)
            }
        }
        hitRects = rects
    }

    private fun bindDraw(p: Program, d: Draw) {
        p.m4("uModel", d.model)
        glBindVertexArray(d.prim.vao)
        val has = d.prim.has
        if (!has[0]) glVertexAttrib4f(1, 0f, 1f, 0f, 0f)
        if (!has[1]) glVertexAttrib4f(2, 0f, 0f, 0f, 0f)
        if (!has[2]) glVertexAttrib4f(3, 1f, 1f, 1f, 1f)
        if (!has[3]) glVertexAttrib4f(4, 0f, 0f, 0f, 0f)
        if (d.instVbo != 0) {
            glBindBuffer(GL_ARRAY_BUFFER, d.instVbo)
            for (k in 0..4) {
                glEnableVertexAttribArray(5 + k)
                glVertexAttribPointer(5 + k, 4, GL_FLOAT, false, 80, k * 16)
                glVertexAttribDivisor(5 + k, 1)
            }
        } else {
            for (k in 0..4) glDisableVertexAttribArray(5 + k)
            glVertexAttrib4f(5, 1f, 0f, 0f, 0f); glVertexAttrib4f(6, 0f, 1f, 0f, 0f)
            glVertexAttrib4f(7, 0f, 0f, 1f, 0f); glVertexAttrib4f(8, 0f, 0f, 0f, 1f)
            glVertexAttrib4f(9, 0f, 0f, 0f, 0f)
        }
    }

    private fun submit(d: Draw) {
        val prim = d.prim
        if (d.instVbo != 0) {
            if (prim.indexed) glDrawElementsInstanced(GL_TRIANGLES, prim.count, GL_UNSIGNED_INT, 0, d.instCount)
            else glDrawArraysInstanced(GL_TRIANGLES, 0, prim.count, d.instCount)
        } else {
            if (prim.indexed) glDrawElements(GL_TRIANGLES, prim.count, GL_UNSIGNED_INT, 0)
            else glDrawArrays(GL_TRIANGLES, 0, prim.count)
        }
        drawCount++
        triCount += prim.triangles * max(1, d.instCount)
    }

    /** A draw's own uniforms, and the frame's once a frame on each program it uses. */
    private fun common(p: Program, t: Float, mat: Surf) {
        if (stamped[p] != frameNo) { stamped[p] = frameNo; frameUniforms(p, t) }
        p.v4("uParams", mat.m.params)
    }

    private fun allDraws(): Sequence<Draw> = draws.asSequence() + slots.asSequence().flatMap { it.draws.asSequence() }

    private fun shadowPass(t: Float) {
        glBindFramebuffer(GL_FRAMEBUFFER, shadowFbo)
        glViewport(0, 0, shadowSize, shadowSize)
        glEnable(GL_DEPTH_TEST)
        glDepthMask(true)
        glDisable(GL_BLEND)
        glClear(GL_DEPTH_BUFFER_BIT)
        glEnable(GL_POLYGON_OFFSET_FILL)
        glPolygonOffset(1.5f, 3f)
        for (d in allDraws()) {
            val m = d.mat.m
            if (!d.visible || !m.castsShadow || m.blend || m.additive || m.unlit) continue
            val p = program(d.mat.hook, true)
            p.use()
            common(p, t, d.mat)
            p.tex("uBaseTex", 0, if (d.tex != 0) d.tex else d.mat.base)
            p.v4("uBase", m.baseColor)
            p.f("uCutoff", m.alphaCutoff ?: -1f)
            if (m.doubleSided || m.alphaCutoff != null) glDisable(GL_CULL_FACE) else glEnable(GL_CULL_FACE)
            bindDraw(p, d)
            submit(d)
        }
        glDisable(GL_POLYGON_OFFSET_FILL)
    }

    private fun mainPass(t: Float) {
        glBindFramebuffer(GL_FRAMEBUFFER, if (msFbo != 0) msFbo else sceneFbo)
        glViewport(0, 0, rw, rh)
        val bg = look.background
        glClearColor(bg[0], bg[1], bg[2], 1f)
        glDepthMask(true)
        glClear(GL_COLOR_BUFFER_BIT or GL_DEPTH_BUFFER_BIT)
        glEnable(GL_DEPTH_TEST)
        glDepthFunc(GL_LEQUAL)
        drawCount = 0; triCount = 0
        val opaque = ArrayList<Draw>()
        val blended = ArrayList<Pair<Draw, Float>>()
        for (d in allDraws()) {
            if (!d.visible) continue
            val m = d.mat.m
            if (m.blend || m.additive) {
                val b = d.prim.bounds
                val c = Mat.transform(d.model, (b[0] + b[3]) / 2, (b[1] + b[4]) / 2, (b[2] + b[5]) / 2)
                val dx = c[0] - camPos[0]; val dy = c[1] - camPos[1]; val dz = c[2] - camPos[2]
                blended += d to (dx * dx + dy * dy + dz * dz)
            } else opaque += d
        }
        opaque.sortWith(compareBy({ it.mat.m.order }, { it.mat.hook.orEmpty() }))
        blended.sortWith(compareBy({ it.first.mat.m.order }, { -it.second }))
        glDisable(GL_BLEND)
        var current: Program? = null
        for (d in opaque) current = drawSurface(d, t, current)
        if (grabFbo != 0 && blended.isNotEmpty()) {
            // (what's opaque copied (resolved, if multisampled) for the see-through to refract)
            val target = if (msFbo != 0) msFbo else sceneFbo
            glBindFramebuffer(GL_READ_FRAMEBUFFER, target)
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, grabFbo)
            glBlitFramebuffer(0, 0, rw, rh, 0, 0, rw, rh, GL_COLOR_BUFFER_BIT, GL_NEAREST)
            glBindFramebuffer(GL_FRAMEBUFFER, target)
        }
        glEnable(GL_BLEND)
        for ((d, _) in blended) {
            if (d.mat.m.additive) glBlendFunc(GL_ONE, GL_ONE) else glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA)
            current = drawSurface(d, t, current)
        }
        drawString()
        glDisable(GL_BLEND)
        glDepthMask(true)
        if (msFbo != 0) {
            glBindFramebuffer(GL_READ_FRAMEBUFFER, msFbo)
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, sceneFbo)
            glBlitFramebuffer(0, 0, rw, rh, 0, 0, rw, rh, GL_COLOR_BUFFER_BIT, GL_NEAREST)
        }
    }

    /** The string from where a present's held to the finger, pinched in the middle as it's stretched. */
    private fun drawString() {
        val ph = physics ?: return
        val pl = ph.pull ?: return
        val a = pl.body.world(pl.local)
        val b = pl.target
        val d = floatArrayOf(b[0] - a[0], b[1] - a[1], b[2] - a[2])
        val len = sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
        if (len < 1e-3f) return
        val taut = min(len / ph.stretch, 1f)
        val pinch = 0.85f * taut
        val data = FloatArray(STRING_SEGMENTS * 2 * 4)
        for (i in 0 until STRING_SEGMENTS) {
            val t = i / (STRING_SEGMENTS - 1f)
            val sag = (1 - taut) * 0.25f * len * 4 * t * (1 - t)
            val p = floatArrayOf(a[0] + d[0] * t, a[1] + d[1] * t - sag, a[2] + d[2] * t)
            val v = floatArrayOf(camPos[0] - p[0], camPos[1] - p[1], camPos[2] - p[2])
            val side = Mat.norm(Physics.cross(d, v))
            val sp = sin(Math.PI.toFloat() * t)
            val r = 0.022f * (1 - pinch * sp * sp) + 0.004f
            for ((k, sgn) in listOf(-1f, 1f).withIndex()) {
                val o = (i * 2 + k) * 4
                data[o] = p[0] + side[0] * r * sgn; data[o + 1] = p[1] + side[1] * r * sgn; data[o + 2] = p[2] + side[2] * r * sgn
                data[o + 3] = sgn
            }
        }
        glBindBuffer(GL_ARRAY_BUFFER, stringVbo)
        glBufferSubData(GL_ARRAY_BUFFER, 0, data.size * 4, Gl.floats(data))
        stringProgram.use()
        stringProgram.m4("uViewProj", viewProj)
        stringProgram.f("uTaut", taut)
        stringProgram.v3("uCalm", stringCalm)
        stringProgram.v3("uTautColor", stringTaut)
        glEnable(GL_BLEND)
        glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA)
        glDepthMask(false)
        glDisable(GL_CULL_FACE)
        glBindVertexArray(stringVao)
        glDrawArrays(GL_TRIANGLE_STRIP, 0, STRING_SEGMENTS * 2)
        glBindVertexArray(0)
    }

    private var stringCalm = floatArrayOf(0.95f, 0.82f, 0.45f)
    private var stringTaut = floatArrayOf(0.75f, 0.12f, 0.1f)

    private val pointPos = FloatArray(MAX_LIGHTS * 4)
    private val pointCol = FloatArray(MAX_LIGHTS * 4)

    private fun lightsNow(t: Float): Int {
        var n = 0
        for (l in lights) {
            if (n >= MAX_LIGHTS) break
            var c = l.color
            l.cycle?.let { cy ->
                val pal = cy.getJSONArray("colors")
                val period = cy.optDouble("period", 0.8).toFloat()
                val phase = cy.optDouble("phase", 0.0).toFloat()
                val k = t / period + phase
                val step = floor(k).toInt()
                val f = k - step
                val a = colorCached(pal.getString(Math.floorMod(step, pal.length())))
                val b = colorCached(pal.getString(Math.floorMod(step + 1, pal.length())))
                val x = ((f - 0.82f) / 0.18f).coerceIn(0f, 1f).let { it * it * (3 - 2 * it) }
                c = FloatArray(3) { a[it] + (b[it] - a[it]) * x }
            }
            l.pos.copyInto(pointPos, n * 4); pointPos[n * 4 + 3] = l.range
            for (k in 0..2) pointCol[n * 4 + k] = c[k] * l.intensity
            n++
        }
        return n
    }

    private var lightCount = 0
    private var frameNo = 0

    private fun drawSurface(d: Draw, t: Float, was: Program?): Program {
        val m = d.mat.m
        val p = program(d.mat.hook, false)
        if (p !== was) p.use()
        common(p, t, d.mat)
        p.tex("uBaseTex", 0, if (d.tex != 0) d.tex else d.mat.base)
        p.tex("uMrTex", 1, d.mat.mr)
        p.tex("uNormalTex", 2, d.mat.normal)
        p.tex("uEmissiveTex", 3, d.mat.emissive)
        p.v4("uBase", m.baseColor)
        p.f("uMetallic", m.metallic)
        p.f("uRoughness", m.roughness)
        p.f("uNormalScale", m.normalTex?.scale ?: 1f)
        p.f("uHasNormal", if (m.normalTex != null) 1f else 0f)
        p.v3("uEmissive", if (m.emissiveTex != null && m.emissive.all { it == 0f }) floatArrayOf(1f, 1f, 1f) else m.emissive)
        p.f("uCutoff", m.alphaCutoff ?: -1f)
        p.f("uUnlit", if (m.unlit) 1f else 0f)
        p.f("uFogOn", if (m.fog && look.fog) 1f else 0f)
        glDepthMask(m.depthWrite)
        if (m.doubleSided) glDisable(GL_CULL_FACE) else { glEnable(GL_CULL_FACE); glCullFace(GL_BACK) }
        bindDraw(p, d)
        submit(d)
        return p
    }

    /** The scene's lighting as numbers, read from scene.json once (Look.of). */
    private class Look(val sun: FloatArray, val sky: FloatArray, val ground: FloatArray, val zenith: FloatArray,
                       val horizon: FloatArray, val envGround: FloatArray, val envIntensity: Float, val fogColor: FloatArray,
                       val fogDensity: Float, val fog: Boolean, val bloomStrength: Float, val bloomRadius: Float,
                       val threshold: Float, val exposure: Float, val background: FloatArray)

    private lateinit var look: Look

    private fun readLook(): Look {
        val sun = scene.optJSONObject("sun") ?: JSONObject()
        val sc = color(sun.optString("color", "#c4d4ff")); val si = sun.optDouble("intensity", 1.5).toFloat()
        val hemi = scene.optJSONObject("hemisphere") ?: JSONObject()
        val hi = hemi.optDouble("intensity", 0.55).toFloat()
        val sky = color(hemi.optString("sky", "#3a4f8f")); val ground = color(hemi.optString("ground", "#c8d4f0"))
        val env = scene.optJSONObject("environment") ?: JSONObject()
        val fog = scene.optJSONObject("fog") ?: JSONObject()
        val bloom = scene.optJSONObject("bloom") ?: JSONObject()
        return Look(FloatArray(3) { sc[it] * si }, FloatArray(3) { sky[it] * hi }, FloatArray(3) { ground[it] * hi },
            linearArray(env, "zenith", floatArrayOf(0.01f, 0.02f, 0.07f)), linearArray(env, "horizon", floatArrayOf(0.05f, 0.08f, 0.17f)),
            linearArray(env, "ground", floatArrayOf(0.42f, 0.45f, 0.52f)), env.optDouble("intensity", 0.8).toFloat(),
            linearArray(fog, "color", floatArrayOf(0.01f, 0.03f, 0.12f)), fog.optDouble("density", 0.0).toFloat(), scene.has("fog"),
            bloom.optDouble("strength", 0.85).toFloat(), bloom.optDouble("radius", 0.5).toFloat(),
            bloom.optDouble("threshold", 1.0).toFloat(), scene.optDouble("exposure", 1.0).toFloat(),
            linearArray(scene, "background", floatArrayOf(0.002f, 0.004f, 0.02f)))
    }

    /** What's the same for every draw of a frame, set once a frame on each program. */
    private fun frameUniforms(p: Program, t: Float) {
        val l = look
        p.v3("uSunColor", l.sun)
        p.tex("uShadowMap", 4, shadowTex)
        p.tex("uSceneColor", 5, if (grabFbo != 0) grabTex else black)
        p.f("uShadowOn", 1f)
        p.v2("uShadowTexel", 1f / shadowSize, 1f / shadowSize)
        p.v3("uSkyColor", l.sky)
        p.v3("uGroundColor", l.ground)
        p.v3("uEnvZenith", l.zenith)
        p.v3("uEnvHorizon", l.horizon)
        p.v3("uEnvGround", l.envGround)
        p.f("uEnvIntensity", l.envIntensity)
        p.v3("uFogColor", l.fogColor)
        p.f("uFogDensity", l.fogDensity)
        p.i("uPointCount", lightCount)
        p.v4a("uPointPos", pointPos, lightCount)
        p.v4a("uPointColor", pointCol, lightCount)
        p.f("uTime", t)
        p.v3("uCamPos", camPos)
        p.v3("uCamRight", camRight)
        p.v3("uCamUp", camUp)
        p.m4("uView", view)
        p.m4("uViewProj", viewProj)
        p.m4("uProj", proj)
        p.v2("uViewport", rw.toFloat(), rh.toFloat())
        p.v3("uLight", sunDir)
        p.m4("uLightVP", lightVP)
    }

    private val camRight = FloatArray(3)
    private val camUp = FloatArray(3)
    private val stamped = HashMap<Program, Int>()

    private fun post() {
        glDisable(GL_DEPTH_TEST)
        glDisable(GL_CULL_FACE)
        glDisable(GL_BLEND)
        glBindVertexArray(quadVao)
        val strength = look.bloomStrength
        if (bloomLevels > 0 && strength > 0f) {
            bright.use()
            glBindFramebuffer(GL_FRAMEBUFFER, bloomFbo[0])
            glViewport(0, 0, bloomW[0], bloomH[0])
            bright.tex("uTex", 0, sceneTex)
            bright.v2("uTexel", 1f / rw, 1f / rh)
            bright.f("uThreshold", look.threshold * (if (hdr) 1f else 0.8f))
            glDrawArrays(GL_TRIANGLES, 0, 3)
            down.use()
            for (i in 1 until bloomLevels) {
                glBindFramebuffer(GL_FRAMEBUFFER, bloomFbo[i])
                glViewport(0, 0, bloomW[i], bloomH[i])
                down.tex("uTex", 0, bloomTex[i - 1])
                down.v2("uTexel", 1f / bloomW[i - 1], 1f / bloomH[i - 1])
                glDrawArrays(GL_TRIANGLES, 0, 3)
            }
            up.use()
            glEnable(GL_BLEND)
            glBlendFunc(GL_ONE, GL_ONE)
            up.f("uRadius", 0.5f + look.bloomRadius * 1.5f)
            for (i in bloomLevels - 1 downTo 1) {
                glBindFramebuffer(GL_FRAMEBUFFER, bloomFbo[i - 1])
                glViewport(0, 0, bloomW[i - 1], bloomH[i - 1])
                up.tex("uTex", 0, bloomTex[i])
                up.v2("uTexel", 1f / bloomW[i], 1f / bloomH[i])
                glDrawArrays(GL_TRIANGLES, 0, 3)
            }
            glDisable(GL_BLEND)
        }
        val panes = frost.take(8)
        if (panes.isNotEmpty() && blurLevels > 1) { // (down from the scene, then back up, each level written over)
            down.use()
            var src = sceneTex; var sw = rw; var sh = rh
            for (i in 0 until blurLevels) {
                glBindFramebuffer(GL_FRAMEBUFFER, blurFbo[i])
                glViewport(0, 0, blurW[i], blurH[i])
                down.tex("uTex", 0, src)
                down.v2("uTexel", 1f / sw, 1f / sh)
                glDrawArrays(GL_TRIANGLES, 0, 3)
                src = blurTex[i]; sw = blurW[i]; sh = blurH[i]
            }
            up.use()
            up.f("uRadius", 1.5f)
            for (i in blurLevels - 1 downTo 1) {
                glBindFramebuffer(GL_FRAMEBUFFER, blurFbo[i - 1])
                glViewport(0, 0, blurW[i - 1], blurH[i - 1])
                up.tex("uTex", 0, blurTex[i])
                up.v2("uTexel", 1f / blurW[i], 1f / blurH[i])
                glDrawArrays(GL_TRIANGLES, 0, 3)
            }
        }
        glBindFramebuffer(GL_FRAMEBUFFER, 0)
        glViewport(0, 0, width, height)
        composite.use()
        val frosting = panes.isNotEmpty() && blurLevels > 1
        composite.i("uFrostCount", if (frosting) panes.size else 0)
        if (frosting) {
            // (the panes in the surface's px, from its foot, as gl_FragCoord has them)
            val rects = FloatArray(32); val radii = FloatArray(8)
            for ((i, r) in panes.withIndex()) {
                rects[i * 4] = r[0]; rects[i * 4 + 1] = height - r[3]; rects[i * 4 + 2] = r[2]; rects[i * 4 + 3] = height - r[1]
                radii[i] = r[4]
            }
            composite.tex("uFrost", 2, blurTex[0])
            composite.v4a("uFrostRect", rects, panes.size)
            composite.fa("uFrostRadius", radii, panes.size)
        }
        composite.tex("uScene", 0, sceneTex)
        composite.tex("uBloom", 1, if (bloomLevels > 0) bloomTex[0] else black)
        composite.f("uBloomStrength", if (bloomLevels > 0) strength / max(1, bloomLevels - 1).toFloat() * 2f else 0f)
        composite.f("uExposure", look.exposure)
        glDrawArrays(GL_TRIANGLES, 0, 3)
        glBindVertexArray(0)
    }

    private fun stats(t0: Long) {
        val ms = (SystemClock.elapsedRealtimeNanos() - t0) / 1e6f
        frames++
        frameMsSum += ms
        worst = max(worst, ms)
        val now = SystemClock.elapsedRealtime()
        if (statsAt == 0L) statsAt = now
        if (now - statsAt >= 2000) {
            val s = Stats(frames * 1000f / (now - statsAt), frameMsSum / frames, worst, drawCount, triCount, rw, rh, samples, hdr)
            events.stats(s)
            frames = 0; frameMsSum = 0f; worst = 0f; statsAt = now
        }
    }

    companion object {
        const val MAX_LIGHTS = 8
        const val STRING_SEGMENTS = 24
    }
}
