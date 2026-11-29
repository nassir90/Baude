package dev.baude.android

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.mutableStateOf
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.security.MessageDigest
import java.util.zip.ZipFile

/** Theme packages (a .baudetheme: a zip of manifest.json, tokens.json and colours.json, skin/, fonts/ and scene/),
 * installed on this phone from a file (Settings → Theme → Install from File, or one opened or shared to Baude) or
 * fetched from a host that keeps one (its themes listing's package, theme_file in parts). Each is unpacked into the
 * app's own files (themes/<name>/), and picked in Settings → Theme as the host's themes are: its colours drawn over
 * Baude's, its skin on the cards and the bottom bar, its scene (a web page: three.js, its models, textures and code)
 * behind Home and the Inbox (SceneView.kt). The phone runs the package's code: a theme is the owner's to choose. */
object ThemePackages {
    /** One installed: its manifest, where it's unpacked, its colours as Theme.json has them, and where it came from. */
    class Pkg(val name: String, val dir: File, val manifest: JSONObject, val sha256: String, val origin: String) {
        val version: String? get() = manifest.optString("version").ifBlank { null }
        /** Its colours as a host's theme's are (colours.json, worked out as it was packed: light and dark). */
        val colours: Msg.Theme by lazy {
            val c = read("colours.json")?.let { runCatching { JSONObject(it) }.getOrNull() } ?: JSONObject()
            Msg.Theme.from(JSONObject().put("name", name).put("light", c.optJSONObject("light") ?: JSONObject())
                .put("dark", c.optJSONObject("dark") ?: JSONObject()))
        }
        /** Its scene's page (manifest's scene.entry), if it has one. */
        val scene: String? get() = manifest.optJSONObject("scene")?.optString("entry")?.ifBlank { null }
            ?.takeIf { file(it)?.isFile == true }
        val skin: Skin by lazy { Skin.of(this) }

        /** A file of it, by its path in the package; null if it'd be outside it. */
        fun file(path: String): File? {
            val f = File(dir, path).canonicalFile
            return f.takeIf { it.path.startsWith(dir.canonicalPath + File.separator) }
        }
        fun read(path: String): String? = file(path)?.takeIf { it.isFile }?.readText()
    }

    val installed = mutableStateOf<List<Pkg>>(emptyList())
    /** A package being fetched from a host or installed: its name and how far (0–1), for Settings → Theme. */
    val busy = mutableStateOf<Pair<String, Float>?>(null)
    private val NAME = Regex("[A-Za-z0-9][A-Za-z0-9 _-]{0,39}")
    private const val MOST = 64L * 1024 * 1024
    private const val PART = 512 * 1024
    private val main = Handler(Looper.getMainLooper())

    private fun root(ctx: Context) = File(ctx.filesDir, "themes")

    fun load(ctx: Context) {
        val dirs = root(ctx).listFiles()?.filter { it.isDirectory && NAME.matches(it.name) }.orEmpty()
        installed.value = dirs.mapNotNull { d ->
            runCatching {
                val m = JSONObject(File(d, "files/manifest.json").readText())
                val about = runCatching { JSONObject(File(d, "installed.json").readText()) }.getOrNull() ?: JSONObject()
                Pkg(d.name, File(d, "files"), m, about.optString("sha256"), about.optString("origin", "file"))
            }.getOrNull()
        }.sortedBy { it.name.lowercase() }
    }

    fun named(name: String?): Pkg? = name?.let { n -> installed.value.firstOrNull { it.name == n } }

    /** The package drawn now (Settings → Theme's, if it's one installed here). */
    fun active(): Pkg? = named(Settings.theme.value)

    /** A .baudetheme from a file (a content: or file: Uri) installed, then picked; said() with what went wrong. */
    fun installFrom(ctx: Context, uri: Uri, said: (String) -> Unit = { toast(it) }) {
        busy.value = "…" to 0f
        Thread {
            val r = runCatching {
                ctx.contentResolver.openInputStream(uri)?.use { install(ctx, it, "file") }
                    ?: throw IllegalStateException(Wording.Themes.cantRead)
            }
            main.post {
                busy.value = null
                r.onSuccess { pkg -> load(ctx); pick(ctx, pkg.name); said(Wording.Themes.installed(name = pkg.name)) }
                    .onFailure { said(Wording.Themes.notInstalled(why = it.message ?: it.javaClass.simpleName)) }
            }
        }.start()
    }

    /** A package (its bytes) unpacked and kept, replacing one of the same name: what's kept. Throws, saying what's
     * wrong, if it isn't a theme package. Not on the main thread. */
    fun install(ctx: Context, input: InputStream, origin: String): Pkg {
        val themes = root(ctx).apply { mkdirs() }
        val tmp = File.createTempFile("theme", ".zip", ctx.cacheDir)
        try {
            val sha = MessageDigest.getInstance("SHA-256")
            tmp.outputStream().use { out ->
                val buf = ByteArray(1 shl 16)
                var total = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    total += n
                    if (total > MOST) throw IllegalStateException(Wording.Themes.tooBig)
                    sha.update(buf, 0, n)
                    out.write(buf, 0, n)
                }
            }
            val hex = sha.digest().joinToString("") { "%02x".format(it) }
            return unpack(themes, tmp, hex, origin)
        } finally {
            tmp.delete()
        }
    }

    private fun unpack(themes: File, zip: File, sha: String, origin: String): Pkg {
        val zf = runCatching { ZipFile(zip) }.getOrElse { throw IllegalStateException(Wording.Themes.notZip) }
        zf.use { z ->
            val manifest = z.getEntry("manifest.json")?.let { e -> JSONObject(z.getInputStream(e).bufferedReader().readText()) }
                ?: throw IllegalStateException(Wording.Themes.noManifest)
            val name = manifest.optString("name")
            if (!NAME.matches(name)) throw IllegalStateException(Wording.Themes.badName)
            val staging = File(themes, ".new-$name").apply { deleteRecursively() }
            val files = File(staging, "files").apply { mkdirs() }
            val top = files.canonicalPath + File.separator
            var total = 0L
            for (e in z.entries()) {
                val out = File(files, e.name).canonicalFile
                if (!out.path.startsWith(top) && out.path != files.canonicalPath) throw IllegalStateException(Wording.Themes.outside(file = e.name))
                if (e.isDirectory) { out.mkdirs(); continue }
                out.parentFile?.mkdirs()
                z.getInputStream(e).use { i -> out.outputStream().use { o ->
                    val buf = ByteArray(1 shl 16)
                    while (true) {
                        val n = i.read(buf)
                        if (n < 0) break
                        total += n
                        if (total > MOST * 2) throw IllegalStateException(Wording.Themes.tooBig)
                        o.write(buf, 0, n)
                    }
                } }
            }
            File(staging, "installed.json").writeText(JSONObject().put("sha256", sha).put("origin", origin).toString())
            val dest = File(themes, name)
            val old = File(themes, ".old-$name").apply { deleteRecursively() }
            if (dest.exists()) dest.renameTo(old)
            if (!staging.renameTo(dest)) throw IllegalStateException(Wording.Themes.cantRead)
            old.deleteRecursively()
            return Pkg(name, File(dest, "files"), manifest, sha, origin)
        }
    }

    /** A host's theme's package fetched (theme_file, part by part) and installed, unless the one here is the same;
     * then done(it). */
    fun fetch(ctx: Context, hostId: String, theme: Msg.Theme, done: (Pkg?) -> Unit) {
        val name = theme.name ?: return done(null)
        val want = theme.`package` ?: return done(null)
        named(name)?.takeIf { it.sha256 == want.sha256 }?.let { return done(it) }
        val size = want.size?.toLong() ?: 0L
        val tmp = File.createTempFile("fetch", ".zip", ctx.cacheDir)
        val out = tmp.outputStream()
        busy.value = name to 0f
        fun fail(why: String) {
            runCatching { out.close() }
            tmp.delete()
            busy.value = null
            toast(Wording.Themes.notInstalled(why = why))
            done(null)
        }
        fun part(offset: Long) {
            Mesh.ask(hostId, Msg.ThemeFile(name = name, offset = offset, length = PART).json()) { r ->
                if (r.optString("op") != Op.THEME_FILE) return@ask fail(Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotBrowser.hostSaidNo })
                val got = Msg.ThemeFileReply.from(r)
                val bytes = android.util.Base64.decode(got.data.orEmpty(), android.util.Base64.DEFAULT)
                runCatching { out.write(bytes) }.onFailure { return@ask fail(it.message ?: "") }
                val next = offset + bytes.size
                val total = got.size?.toLong() ?: size
                busy.value = name to (if (total > 0) next.toFloat() / total else 1f)
                if (bytes.isNotEmpty() && next < total) return@ask part(next)
                out.close()
                Thread {
                    val r2 = runCatching { tmp.inputStream().use { install(ctx, it, hostId) } }
                    tmp.delete()
                    main.post {
                        busy.value = null
                        r2.onSuccess { load(ctx); done(named(name)) }
                            .onFailure { toast(Wording.Themes.notInstalled(why = it.message ?: "")); done(null) }
                    }
                }.start()
            }
        }
        part(0)
    }

    /** name drawn and kept, as Themes.pick does for a host's: its colours from its colours.json. */
    fun pick(ctx: Context, name: String) {
        val p = named(name) ?: return
        Settings.theme.value = p.name
        Settings.themeColours.value = p.colours
        Settings.save(ctx)
    }

    fun remove(ctx: Context, name: String) {
        File(root(ctx), name).takeIf { NAME.matches(name) }?.deleteRecursively()
        if (Settings.theme.value == name) Themes.pick(ctx, Themes.DEFAULT)
        load(ctx)
    }
}
