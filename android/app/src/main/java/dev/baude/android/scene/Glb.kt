package dev.baude.android.scene

import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** A glTF 2.0 binary (.glb) read into what the renderer draws: its meshes' primitives as flat arrays, its materials,
 * its images' bytes and its nodes as a tree with their transforms. Only what a theme's scene needs is read:
 * triangles (indexed or not), POSITION, NORMAL, TEXCOORD_0, COLOR_0 and a vec4 _CUSTOM per vertex; the core PBR
 * material with KHR_materials_emissive_strength and KHR_materials_unlit; EXT_mesh_gpu_instancing (TRANSLATION,
 * ROTATION, SCALE and a vec4 _CUSTOM per instance). A material's extras may name a hook (its shader, in the
 * package's shaders/) and give it four numbers (params). Sparse accessors, skins and morph targets aren't read. */
class Glb private constructor(val json: JSONObject, private val bin: ByteBuffer?) {
    class Primitive(
        val positions: FloatArray,
        val normals: FloatArray?,
        val uvs: FloatArray?,
        val colors: FloatArray?,      // (rgba per vertex)
        val custom: FloatArray?,      // (_CUSTOM: four per vertex)
        val indices: IntArray?,
        val material: Int,
    ) {
        val vertexCount get() = positions.size / 3
        /** The box around it: min x, y, z, then max. */
        val bounds: FloatArray by lazy {
            val b = floatArrayOf(Float.MAX_VALUE, Float.MAX_VALUE, Float.MAX_VALUE, -Float.MAX_VALUE, -Float.MAX_VALUE, -Float.MAX_VALUE)
            for (i in 0 until vertexCount) for (k in 0..2) {
                val v = positions[i * 3 + k]
                if (v < b[k]) b[k] = v
                if (v > b[k + 3]) b[k + 3] = v
            }
            b
        }
    }

    class Mesh(val name: String, val primitives: List<Primitive>)

    class TextureRef(val image: Int, val repeat: Boolean, val scale: Float = 1f)

    class Material(
        val name: String,
        val baseColor: FloatArray,         // (rgba, linear)
        val baseColorTex: TextureRef?,
        val metallic: Float,
        val roughness: Float,
        val metalRoughTex: TextureRef?,    // (g: roughness, b: metallic)
        val normalTex: TextureRef?,
        val emissive: FloatArray,          // (rgb, times its strength)
        val emissiveTex: TextureRef?,
        val blend: Boolean,
        val alphaCutoff: Float?,           // (MASK's cutoff; null: not masked)
        val doubleSided: Boolean,
        val unlit: Boolean,
        val hook: String?,                 // (extras.hook: a shader of the package's, by name)
        val params: FloatArray,            // (extras.params: four numbers for its hook)
        val castsShadow: Boolean,          // (extras.shadow != false)
        val additive: Boolean,             // (extras.blend == "add": added to what's behind, as light is)
        val depthWrite: Boolean,           // (extras.depthWrite: default false for blended, true otherwise)
        val order: Int,                    // (extras.order: drawn after lower ones, among the blended)
        val fog: Boolean,                  // (extras.fog != false: the scene's fog over it)
    )

    /** EXT_mesh_gpu_instancing's: per instance, translation, rotation (x, y, z, w), scale and _CUSTOM. */
    class Instances(val count: Int, val translation: FloatArray?, val rotation: FloatArray?, val scale: FloatArray?,
                    val custom: FloatArray?)

    class Node(
        val name: String,
        val matrix: FloatArray,           // (its own, column-major)
        val mesh: Int?,
        val children: IntArray,
        val instances: Instances?,
        val extras: JSONObject?,
    )

    val meshes: List<Mesh>
    val materials: List<Material>
    val nodes: List<Node>
    /** The scene's roots (the default scene's nodes, else every node no other names as a child). */
    val roots: IntArray
    private val images: List<JSONObject>

    init {
        materials = json.optJSONArray("materials").objects().map(::material)
        meshes = json.optJSONArray("meshes").objects().mapIndexed { i, m ->
            Mesh(m.optString("name", "mesh$i"), m.getJSONArray("primitives").objects().mapNotNull(::primitive))
        }
        nodes = json.optJSONArray("nodes").objects().mapIndexed { i, n -> node(i, n) }
        images = json.optJSONArray("images").objects()
        val scenes = json.optJSONArray("scenes").objects()
        val scene = scenes.getOrNull(json.optInt("scene", 0))
        roots = scene?.optJSONArray("nodes")?.ints() ?: run {
            val kids = nodes.flatMap { it.children.toList() }.toSet()
            nodes.indices.filter { it !in kids }.toIntArray()
        }
    }

    /** An image's bytes (from the binary chunk), or its uri as the package names it, to be read from there. */
    fun imageBytes(i: Int): ByteArray? {
        val img = images.getOrNull(i) ?: return null
        if (img.has("bufferView")) {
            val (buf, _) = view(img.getInt("bufferView"))
            return ByteArray(buf.remaining()).also { buf.get(it) }
        }
        return null
    }

    fun imageUri(i: Int): String? = images.getOrNull(i)?.optString("uri")?.takeIf { it.isNotEmpty() && !it.startsWith("data:") }

    fun nodeNamed(name: String): Int? = nodes.indexOfFirst { it.name == name }.takeIf { it >= 0 }

    private fun texRef(o: JSONObject?, repeatDefault: Boolean = true): TextureRef? {
        if (o == null) return null
        val tex = json.optJSONArray("textures")?.optJSONObject(o.optInt("index", -1)) ?: return null
        val source = tex.optInt("source", -1).takeIf { it >= 0 } ?: return null
        val sampler = json.optJSONArray("samplers")?.optJSONObject(tex.optInt("sampler", -1))
        val repeat = sampler?.let { it.optInt("wrapS", 10497) == 10497 } ?: repeatDefault
        return TextureRef(source, repeat, o.optDouble("scale", 1.0).toFloat())
    }

    private fun material(m: JSONObject): Material {
        val pbr = m.optJSONObject("pbrMetallicRoughness") ?: JSONObject()
        val ext = m.optJSONObject("extensions") ?: JSONObject()
        val strength = ext.optJSONObject("KHR_materials_emissive_strength")?.optDouble("emissiveStrength", 1.0)?.toFloat() ?: 1f
        val extras = m.optJSONObject("extras")
        val mode = m.optString("alphaMode", "OPAQUE")
        return Material(
            name = m.optString("name"),
            baseColor = pbr.optJSONArray("baseColorFactor")?.floats() ?: floatArrayOf(1f, 1f, 1f, 1f),
            baseColorTex = texRef(pbr.optJSONObject("baseColorTexture")),
            metallic = pbr.optDouble("metallicFactor", 1.0).toFloat(),
            roughness = pbr.optDouble("roughnessFactor", 1.0).toFloat(),
            metalRoughTex = texRef(pbr.optJSONObject("metallicRoughnessTexture")),
            normalTex = texRef(m.optJSONObject("normalTexture")),
            emissive = (m.optJSONArray("emissiveFactor")?.floats() ?: floatArrayOf(0f, 0f, 0f)).map { it * strength }.toFloatArray(),
            emissiveTex = texRef(m.optJSONObject("emissiveTexture")),
            blend = mode == "BLEND",
            alphaCutoff = if (mode == "MASK") m.optDouble("alphaCutoff", 0.5).toFloat() else null,
            doubleSided = m.optBoolean("doubleSided", false),
            unlit = ext.has("KHR_materials_unlit"),
            hook = extras?.optString("hook")?.takeIf { it.isNotEmpty() },
            params = extras?.optJSONArray("params")?.floats()?.copyOf(4) ?: FloatArray(4),
            castsShadow = extras?.optBoolean("shadow", mode != "BLEND") ?: (mode != "BLEND"),
            additive = extras?.optString("blend") == "add",
            depthWrite = extras?.optBoolean("depthWrite", mode != "BLEND" && extras.optString("blend") != "add")
                ?: (mode != "BLEND"),
            order = extras?.optInt("order", 0) ?: 0,
            fog = extras?.optBoolean("fog", true) ?: true,
        )
    }

    private fun primitive(p: JSONObject): Primitive? {
        if (p.optInt("mode", 4) != 4) return null // (triangles only)
        val a = p.getJSONObject("attributes")
        val pos = accessor(a.optInt("POSITION", -1)) ?: return null
        return Primitive(
            positions = pos,
            normals = accessor(a.optInt("NORMAL", -1)),
            uvs = accessor(a.optInt("TEXCOORD_0", -1)),
            colors = a.optInt("COLOR_0", -1).takeIf { it >= 0 }?.let { idx ->
                val c = accessor(idx) ?: return@let null
                if (componentsOf(idx) == 3) FloatArray(c.size / 3 * 4) { i -> if (i % 4 == 3) 1f else c[i / 4 * 3 + i % 4] } else c
            },
            custom = accessor(a.optInt("_CUSTOM", -1)),
            indices = p.optInt("indices", -1).takeIf { it >= 0 }?.let(::indexAccessor),
            material = p.optInt("material", -1),
        )
    }

    private fun node(i: Int, n: JSONObject): Node {
        val m = n.optJSONArray("matrix")?.floats() ?: Mat.compose(
            n.optJSONArray("translation")?.floats() ?: floatArrayOf(0f, 0f, 0f),
            n.optJSONArray("rotation")?.floats() ?: floatArrayOf(0f, 0f, 0f, 1f),
            n.optJSONArray("scale")?.floats() ?: floatArrayOf(1f, 1f, 1f))
        val inst = n.optJSONObject("extensions")?.optJSONObject("EXT_mesh_gpu_instancing")?.optJSONObject("attributes")?.let { at ->
            val t = accessor(at.optInt("TRANSLATION", -1))
            val r = accessor(at.optInt("ROTATION", -1))
            val s = accessor(at.optInt("SCALE", -1))
            val c = accessor(at.optInt("_CUSTOM", -1))
            val count = t?.size?.div(3) ?: r?.size?.div(4) ?: s?.size?.div(3) ?: c?.size?.div(4) ?: 0
            Instances(count, t, r, s, c)
        }
        return Node(n.optString("name", "node$i"), m, n.optInt("mesh", -1).takeIf { it >= 0 },
            n.optJSONArray("children")?.ints() ?: IntArray(0), inst, n.optJSONObject("extras"))
    }

    private fun view(index: Int): Pair<ByteBuffer, Int> {
        val v = json.getJSONArray("bufferViews").getJSONObject(index)
        val b = bin ?: error("the glb has no binary chunk")
        val buf = b.duplicate().order(ByteOrder.LITTLE_ENDIAN)
        val off = v.optInt("byteOffset", 0)
        buf.position(off)
        buf.limit(off + v.getInt("byteLength"))
        return buf.slice().order(ByteOrder.LITTLE_ENDIAN) to v.optInt("byteStride", 0)
    }

    private fun componentsOf(index: Int): Int = when (json.getJSONArray("accessors").getJSONObject(index).getString("type")) {
        "SCALAR" -> 1; "VEC2" -> 2; "VEC3" -> 3; "VEC4" -> 4; "MAT4" -> 16; else -> 1
    }

    /** An accessor read as floats (normalised integers made 0..1 or -1..1), or null if there's none. */
    private fun accessor(index: Int): FloatArray? {
        if (index < 0) return null
        val a = json.getJSONArray("accessors").getJSONObject(index)
        val count = a.getInt("count")
        val n = componentsOf(index)
        val type = a.getInt("componentType")
        val normalized = a.optBoolean("normalized", false)
        val out = FloatArray(count * n)
        if (!a.has("bufferView")) return out
        val (buf, stride0) = view(a.getInt("bufferView"))
        val size = when (type) { 5126, 5125 -> 4; 5123, 5122 -> 2; else -> 1 }
        val stride = if (stride0 > 0) stride0 else size * n
        val base = a.optInt("byteOffset", 0)
        for (i in 0 until count) for (k in 0 until n) {
            val at = base + i * stride + k * size
            out[i * n + k] = when (type) {
                5126 -> buf.getFloat(at)
                5125 -> (buf.getInt(at).toLong() and 0xffffffffL).toFloat()
                5123 -> (buf.getShort(at).toInt() and 0xffff).let { if (normalized) it / 65535f else it.toFloat() }
                5122 -> buf.getShort(at).toInt().let { if (normalized) maxOf(it / 32767f, -1f) else it.toFloat() }
                5121 -> (buf.get(at).toInt() and 0xff).let { if (normalized) it / 255f else it.toFloat() }
                5120 -> buf.get(at).toInt().let { if (normalized) maxOf(it / 127f, -1f) else it.toFloat() }
                else -> 0f
            }
        }
        return out
    }

    private fun indexAccessor(index: Int): IntArray {
        val a = json.getJSONArray("accessors").getJSONObject(index)
        val count = a.getInt("count")
        val (buf, _) = view(a.getInt("bufferView"))
        val base = a.optInt("byteOffset", 0)
        return when (a.getInt("componentType")) {
            5125 -> IntArray(count) { buf.getInt(base + it * 4) }
            5123 -> IntArray(count) { buf.getShort(base + it * 2).toInt() and 0xffff }
            else -> IntArray(count) { buf.get(base + it).toInt() and 0xff }
        }
    }

    companion object {
        fun read(bytes: ByteArray): Glb {
            val b = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
            require(bytes.size >= 20 && b.getInt(0) == 0x46546C67) { "not a glb" }
            var at = 12
            var json: JSONObject? = null
            var bin: ByteBuffer? = null
            while (at + 8 <= bytes.size) {
                val len = b.getInt(at)
                val type = b.getInt(at + 4)
                if (type == 0x4E4F534A) json = JSONObject(String(bytes, at + 8, len, Charsets.UTF_8))
                else if (type == 0x004E4942) bin = ByteBuffer.wrap(bytes, at + 8, len).slice().order(ByteOrder.LITTLE_ENDIAN)
                at += 8 + len
            }
            return Glb(json ?: error("the glb has no JSON chunk"), bin)
        }
    }
}

internal fun JSONArray?.objects(): List<JSONObject> =
    if (this == null) emptyList() else List(length()) { getJSONObject(it) }

internal fun JSONArray.floats(): FloatArray = FloatArray(length()) { optDouble(it, 0.0).toFloat() }

internal fun JSONArray.ints(): IntArray = IntArray(length()) { optInt(it) }
