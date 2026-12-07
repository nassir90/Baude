package dev.baude.android

import android.content.Context
import android.net.ConnectivityManager
import androidx.compose.runtime.mutableStateOf
import dev.baude.android.scene.ThemePackage
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** The Baude site as the app's index of what's newer, one way of reading it for everything it lists: the app itself
 * (APP, build_shots.ts's baude-android.json: Update) and the themes (THEMES, its publish_themes's themes.json:
 * SiteThemes). Both are looked at together, as the app starts, comes back in front and every hour (Update.check). */
object SiteIndex {
    const val BASE = "https://mpts.ie/apps/baude/"
    const val APP = BASE + "baude-android.json"
    const val THEMES = BASE + "themes.json"

    /** A JSON document of the site's (off the main thread), not a cached one; IOException if it can't be read. */
    fun json(url: String): JSONObject {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 15_000
        conn.setRequestProperty("Cache-Control", "no-cache")
        return try {
            if (conn.responseCode != 200) throw IOException("$url: HTTP ${conn.responseCode}")
            JSONObject(conn.inputStream.bufferedReader().readText())
        } finally {
            conn.disconnect()
        }
    }

    /** url (beside the index at base) downloaded to file, checked to be the size and sha256 the index gives;
     * IOException (and nothing left at file) if it isn't. progress: how much, 0 to 1. */
    fun download(base: String, url: String, file: File, size: Long, sha256: String, progress: (Float) -> Unit = {}) {
        val conn = URL(URL(base), url).openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 60_000
        val digest = MessageDigest.getInstance("SHA-256")
        try {
            if (conn.responseCode != 200) throw IOException("$url: HTTP ${conn.responseCode}")
            var got = 0L
            file.outputStream().use { out ->
                conn.inputStream.use { inp ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = inp.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n); digest.update(buf, 0, n); got += n
                        if (size > 0) progress(got.toFloat() / size)
                    }
                }
            }
            val hex = digest.digest().joinToString("") { "%02x".format(it) }
            if (got != size || hex != sha256.lowercase()) throw IOException(Wording.ThemePackages.damaged)
        } catch (e: IOException) {
            file.delete()
            throw e
        } finally {
            conn.disconnect()
        }
    }

    /** Whether something found newer may be downloaded by itself now: not on a metered network, unless Settings →
     * Update on metered connections says so (the app's updates and the themes' alike). */
    fun mayDownload(app: Context): Boolean = Settings.meteredUpdates.value ||
        !app.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered
}

/** A theme the site's index lists: the newest version of it that works with this app's wire version. */
data class SiteTheme(val name: String, val title: String, val version: String, val url: String, val size: Long,
                     val sha256: String, val description: String)

/** The themes on the Baude site (SiteIndex.THEMES): listed in Settings → Theme beside the host's, downloaded when one's
 * picked, and each installed here kept up to date: a newer version there that works with this app is downloaded,
 * checked and installed by itself (the one drawn redrawn at once), as the app's own updates are. */
object SiteThemes {
    val listed = mutableStateOf<List<SiteTheme>>(emptyList())

    /** The index read and what it lists taken up (on Update's work thread, with the app's own look). */
    fun look(app: Context) {
        val index = SiteIndex.json(SiteIndex.THEMES)
        val all = index.optJSONArray("themes") ?: return
        val best = LinkedHashMap<String, SiteTheme>()
        for (i in 0 until all.length()) {
            val t = all.optJSONObject(i) ?: continue
            val name = t.optString("name").ifEmpty { null } ?: continue
            if (!ThemePackage.works(t.optJSONObject("baude")) || t.optInt("format", 1) > ThemePackage.FORMAT) continue // (wants another Baude than this)
            val s = SiteTheme(name, t.optString("title", name), t.optString("version"), t.optString("url"),
                t.optLong("size"), t.optString("sha256"), t.optString("description"))
            if (best[name]?.let { ThemePackage.newer(s.version, it.version) } != false) best[name] = s
        }
        android.os.Handler(android.os.Looper.getMainLooper()).post { listed.value = best.values.toList() }
        if (!SiteIndex.mayDownload(app)) return
        for (pkg in ThemePackage.installed(app)) {
            val s = best[pkg.name] ?: continue
            if (!ThemePackage.newer(s.version, pkg.version)) continue
            runCatching { fetch(app, s) }.onFailure { android.util.Log.w("baude", "theme update ${s.name}: $it") }
        }
    }

    /** s downloaded from the site and installed (off the main thread); drawn if it's the theme picked. */
    fun fetch(app: Context, s: SiteTheme, progress: (Float) -> Unit = {}) {
        val tmp = File(app.cacheDir, "site-${s.name}.baudetheme")
        SiteIndex.download(SiteIndex.THEMES, s.url, tmp, s.size, s.sha256, progress)
        try {
            val pkg = tmp.inputStream().use { ThemePackage.install(app, it) }.getOrThrow()
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                if (Settings.theme.value == pkg.name) ThemeScene.use(app, pkg) else ThemeScene.load(app)
            }
        } finally {
            tmp.delete()
        }
    }

    /** Settings → Theme's pick of a site theme not installed (or older here): downloaded, shown as fetched. */
    fun pick(ctx: Context, s: SiteTheme, done: (String?) -> Unit) {
        val app = ctx.applicationContext
        if (s.name in ThemeScene.fetching) return
        ThemeScene.fetching[s.name] = 0f
        Thread {
            val r = runCatching { fetch(app, s) { f -> android.os.Handler(android.os.Looper.getMainLooper()).post { ThemeScene.fetching[s.name] = f } } }
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                ThemeScene.fetching.remove(s.name)
                r.onSuccess {
                    ThemePackage.named(app, s.name)?.let { ThemeScene.use(app, it) }
                    done(null)
                }.onFailure { done(it.message ?: it.toString()) }
            }
        }.start()
    }
}
