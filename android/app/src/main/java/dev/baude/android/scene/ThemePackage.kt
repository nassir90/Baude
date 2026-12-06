package dev.baude.android.scene

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.security.MessageDigest
import java.util.zip.ZipInputStream
import dev.baude.android.WireConstants

/** A theme package (a .baudetheme: a zip) as the phone keeps it: unpacked in files/themes/<name>/, with its
 * manifest.json naming its parts (android/README-themes.md has the format):
 *  - tokens: its colours (tokens.json, as a host's theme has them), worked out into colours.json when it's built;
 *  - skin: skin.json, the look of the app's surfaces (cards, rows, the bottom bar, buttons) and its fonts;
 *  - scene: scene.json, the 3D scene drawn behind the app, its models (glTF), textures and GLSL hooks.
 * Installed from a file (Settings → Theme → Install from file, or opened from another app) or fetched from a host
 * (theme_file). */
class ThemePackage(val dir: File, val manifest: JSONObject) {
    val name: String get() = manifest.optString("name", dir.name)
    val title: String get() = manifest.optString("title", name)
    val version: String get() = manifest.optString("version", "")
    /** The sha256 of the .baudetheme it was unpacked from (what a host's listing is checked against). */
    val sha256: String = File(dir, SHA_FILE).takeIf { it.isFile }?.readText()?.trim().orEmpty() // (as it was when read:
    // a package installed again over it is a new one, told apart from this by it)

    fun file(path: String): File? = File(dir, path).takeIf { it.isFile && it.canonicalPath.startsWith(dir.canonicalPath + File.separator) }

    fun text(path: String?): String? = path?.let(::file)?.readText()

    fun json(path: String?): JSONObject? = text(path)?.let(::JSONObject)

    val scene: JSONObject? by lazy { json(manifest.optString("scene").ifEmpty { null }) }
    val skin: JSONObject? by lazy { json(manifest.optString("skin").ifEmpty { null }) }
    /** {"light": {path: hex}, "dark": {...}}: its colours as a host's listing has them. */
    val colours: JSONObject? by lazy { json(manifest.optString("colours", "colours.json")) }

    companion object {
        const val SHA_FILE = ".sha256"
        /** A .baudetheme's own type (the manifest's open-with filter takes this, or a name ending .baudetheme). */
        const val MIME = "application/x-baudetheme"
        const val TOTAL_MAX = 200L * 1024 * 1024 // (unpacked, at most: a zip that grows past this is stopped)

        fun root(ctx: Context) = File(ctx.filesDir, "themes")

        /** The newest package format this app draws (a manifest's format): 1, the first; 2, refraction (sceneColor),
         * floating slots and slot sources, the blob and orbs skins; 3, plain skins (a skin naming neither surfaces nor
         * cards, its app's own surfaces restyled: an older app would put paper on them) and their keys (fonts.ui, heading,
         * greeting, working, buttons, avatars, shapes). One newer is refused, and never taken as an update:
         * it needs features this app hasn't got, whatever wire version it gives. */
        const val FORMAT = 3

        /** Whether a package of these Baude wire versions (a manifest's baude: {wire_min, wire_max}, either left out)
         * works with this app's (WireConstants.VERSION). */
        fun works(baude: JSONObject?, wire: Int = WireConstants.VERSION.toInt()): Boolean {
            if (baude == null) return true
            val min = baude.optInt("wire_min", 0)
            val max = if (baude.has("wire_max")) baude.optInt("wire_max") else Int.MAX_VALUE
            return wire in min..max
        }

        /** Whether version a is newer than b, their numbers compared in turn ("2026.11.29.1915" > "2025.12.1");
         * any version is newer than none. As baudelib.themes.newer. */
        fun newer(a: String?, b: String?): Boolean {
            fun parts(v: String?) = Regex("\\d+").findAll(v.orEmpty()).map { it.value.toBigInteger() }.toList()
            if (a.isNullOrEmpty()) return false
            val x = parts(a); val y = parts(b)
            for (i in 0 until maxOf(x.size, y.size)) {
                val p = x.getOrNull(i); val q = y.getOrNull(i)
                if (p == null) return false
                if (q == null || p > q) return true
                if (p < q) return false
            }
            return false
        }

        /** The packages installed, by name. */
        fun installed(ctx: Context): List<ThemePackage> =
            root(ctx).listFiles()?.filter { File(it, "manifest.json").isFile }?.mapNotNull { d ->
                runCatching { ThemePackage(d, JSONObject(File(d, "manifest.json").readText())) }.getOrNull()
            }?.sortedBy { it.name.lowercase() }.orEmpty()

        fun named(ctx: Context, name: String): ThemePackage? = installed(ctx).firstOrNull { it.name == name }

        private val NAME = Regex("[A-Za-z0-9][A-Za-z0-9 _-]{0,39}")

        /** A .baudetheme's bytes unpacked and installed (over one of the same name): the package, or why it can't be. */
        fun install(ctx: Context, input: InputStream): Result<ThemePackage> = runCatching {
            val tmp = File(root(ctx), ".incoming-${System.nanoTime()}")
            tmp.mkdirs()
            try {
                val digest = MessageDigest.getInstance("SHA-256")
                val counted = java.security.DigestInputStream(input.buffered(), digest)
                var total = 0L
                ZipInputStream(counted).use { zip ->
                    while (true) {
                        val e = zip.nextEntry ?: break
                        val path = e.name.replace('\\', '/')
                        require(!path.startsWith("/") && path.split('/').none { it == ".." }) { "it names a file outside itself: $path" }
                        val out = File(tmp, path)
                        if (e.isDirectory) { out.mkdirs(); continue }
                        out.parentFile?.mkdirs()
                        out.outputStream().use { o ->
                            val buf = ByteArray(64 * 1024)
                            while (true) {
                                val n = zip.read(buf)
                                if (n < 0) break
                                total += n
                                require(total <= TOTAL_MAX) { "it unpacks to over ${TOTAL_MAX / 1024 / 1024} MB" }
                                o.write(buf, 0, n)
                            }
                        }
                    }
                    while (counted.read() >= 0) Unit // (the rest, for the digest)
                }
                val mf = File(tmp, "manifest.json")
                require(mf.isFile) { "it has no manifest.json: not a theme package" }
                val manifest = JSONObject(mf.readText())
                val name = manifest.optString("name")
                require(NAME.matches(name)) { "its manifest's name isn't 1 to 40 letters, digits, spaces, - or _" }
                require(manifest.optInt("format", 1) <= FORMAT) { // (needs a newer app's engine)
                    dev.baude.android.Wording.ThemePackages.otherBaude(have = WireConstants.VERSION.toString(),
                        wants = "format ${manifest.optInt("format", 1)}") }
                require(works(manifest.optJSONObject("baude"))) { // (made for another Baude: refused, said why)
                    dev.baude.android.Wording.ThemePackages.otherBaude(have = WireConstants.VERSION.toString(),
                        wants = manifest.optJSONObject("baude").toString()) }
                File(tmp, SHA_FILE).writeText(digest.digest().joinToString("") { "%02x".format(it) })
                val dest = File(root(ctx), name)
                val old = File(root(ctx), ".old-${System.nanoTime()}")
                if (dest.exists()) dest.renameTo(old)
                require(tmp.renameTo(dest)) { "it couldn't be put in place" }
                old.deleteRecursively()
                ThemePackage(dest, manifest)
            } finally {
                tmp.deleteRecursively()
            }
        }

        fun remove(ctx: Context, name: String) {
            named(ctx, name)?.dir?.deleteRecursively()
        }
    }
}
