package dev.baude.android

import androidx.test.core.app.ApplicationProvider
import dev.baude.android.scene.Glb
import dev.baude.android.scene.ThemePackage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.ByteArrayOutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/** A theme package installed from its file (a sample, Lanterns): unpacked, its scene's model read
 * with its instances and hook, its colours worked out as a host's theme's, and drawn when it's picked. */
@RunWith(RobolectricTestRunner::class)
class ThemePackageTest {
    private val ctx get() = ApplicationProvider.getApplicationContext<android.content.Context>()

    private fun lanterns() = javaClass.getResourceAsStream("/themes/Lanterns.baudetheme")!!

    @Test fun installsAndReads() {
        val pkg = ThemePackage.install(ctx, lanterns()).getOrThrow()
        assertEquals("Lanterns", pkg.name)
        assertEquals(64, pkg.sha256.length)
        val scene = pkg.scene!!
        val glb = Glb.read(pkg.file(scene.getJSONObject("models").getString("pond"))!!.readBytes())
        val lanterns = glb.nodes.first { it.name == "lanterns" }
        assertEquals(3, lanterns.instances?.count)
        assertEquals("lantern", glb.materials[glb.meshes[lanterns.mesh!!].primitives[0].material].hook)
        assertNotNull(glb.nodeNamed("cube0"))
        assertTrue(pkg.text(scene.getJSONObject("shaders").getString("lantern"))!!.contains("surfaceHook"))
        assertEquals("#d97333", ThemeScene.colours(pkg).dark?.get("libadwaita.accent_bg_color"))
        assertEquals(listOf("Lanterns"), ThemePackage.installed(ctx).map { it.name })
    }

    @Test fun pickedIsDrawn() {
        ThemeScene.io = { it() } // (read in place, its result posted to the main looper)
        val pkg = ThemePackage.install(ctx, lanterns()).getOrThrow()
        Settings.load(ctx)
        ThemeScene.use(ctx, pkg)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
        assertEquals("Lanterns", ThemeScene.active.value?.name)
        assertEquals("glass", ThemeScene.skin.value?.look("search"))
        ThemeScene.remove(ctx, "Lanterns")
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
        assertEquals(null, ThemeScene.active.value)
    }

    @Test fun installedAgainIsTakenUp() {
        ThemeScene.io = { it() }
        Settings.load(ctx)
        val first = ThemePackage.install(ctx, lanterns()).getOrThrow()
        ThemeScene.use(ctx, first)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
        // (the same package with something added: another sha256, over the one drawn)
        val changed = ByteArrayOutputStream().also { out ->
            ZipOutputStream(out).use { z ->
                java.util.zip.ZipInputStream(lanterns()).use { zin ->
                    while (true) { val e = zin.nextEntry ?: break; z.putNextEntry(ZipEntry(e.name)); zin.copyTo(z) }
                }
                z.putNextEntry(ZipEntry("notes.txt")); z.write("again".toByteArray())
            }
        }.toByteArray()
        val second = ThemePackage.install(ctx, changed.inputStream()).getOrThrow()
        assertTrue(first.sha256 != second.sha256) // (each keeps the sha256 it was read with)
        ThemeScene.use(ctx, second)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
        assertEquals(second.sha256, ThemeScene.active.value?.sha256)
        ThemeScene.remove(ctx, "Lanterns")
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
    }

    @Test fun versionsAndBaudeCompat() {
        assertTrue(ThemePackage.newer("2026.11.29.1915", "2025.12.1"))
        assertTrue(ThemePackage.newer("1.10", "1.9"))
        assertTrue(ThemePackage.newer("1", ""))
        assertTrue(!ThemePackage.newer("1", "1"))
        assertTrue(!ThemePackage.newer("", "1"))
        assertTrue(ThemePackage.works(null))
        assertTrue(ThemePackage.works(org.json.JSONObject("""{"wire_min": 1}"""), 55))
        assertTrue(!ThemePackage.works(org.json.JSONObject("""{"wire_min": 56}"""), 55))
        assertTrue(!ThemePackage.works(org.json.JSONObject("""{"wire_max": 54}"""), 55))
    }

    @Test fun newerFormatIsRefused() {
        val bytes = ByteArrayOutputStream().also { out ->
            ZipOutputStream(out).use { z ->
                java.util.zip.ZipInputStream(lanterns()).use { zin ->
                    while (true) {
                        val e = zin.nextEntry ?: break
                        z.putNextEntry(ZipEntry(e.name))
                        if (e.name == "manifest.json") z.write(org.json.JSONObject(zin.readBytes().decodeToString())
                            .put("format", ThemePackage.FORMAT + 1).toString().toByteArray())
                        else zin.copyTo(z)
                    }
                }
            }
        }.toByteArray()
        assertTrue(ThemePackage.install(ctx, bytes.inputStream()).isFailure)
        assertTrue(ThemePackage.installed(ctx).none { it.name == "Lanterns" })
    }

    @Test fun madeForAnotherBaudeIsRefused() {
        val bytes = ByteArrayOutputStream().also { out ->
            ZipOutputStream(out).use { z ->
                java.util.zip.ZipInputStream(lanterns()).use { zin ->
                    while (true) {
                        val e = zin.nextEntry ?: break
                        z.putNextEntry(ZipEntry(e.name))
                        if (e.name == "manifest.json") z.write(org.json.JSONObject(zin.readBytes().decodeToString())
                            .put("baude", org.json.JSONObject().put("wire_min", 100_000)).toString().toByteArray())
                        else zin.copyTo(z)
                    }
                }
            }
        }.toByteArray()
        val r = ThemePackage.install(ctx, bytes.inputStream())
        assertTrue(r.isFailure)
        assertTrue(ThemePackage.installed(ctx).none { it.name == "Lanterns" })
    }

    @Test fun nothingReadWithNoThemePicked() {
        var reads = 0
        ThemeScene.io = { reads++; it() }
        Settings.load(ctx)
        Settings.theme.value = null
        ThemeScene.active.value = null
        ThemeScene.load(ctx, list = false) // (BaudeTheme's, at start)
        assertEquals(0, reads)
    }

    @Test fun refusesFilesOutsideItself() {
        val bytes = ByteArrayOutputStream().also { out ->
            ZipOutputStream(out).use { z ->
                z.putNextEntry(ZipEntry("manifest.json")); z.write("""{"name":"Bad"}""".toByteArray())
                z.putNextEntry(ZipEntry("../escape.txt")); z.write("x".toByteArray())
            }
        }.toByteArray()
        assertTrue(ThemePackage.install(ctx, bytes.inputStream()).isFailure)
        assertTrue(ThemePackage.installed(ctx).none { it.name == "Bad" })
    }

    /** The clock and battery over a scene are light as its header is, whatever its colours; elsewhere, light on a dark ground. */
    @Test fun statusIconsReadOverAScene() {
        val night = androidx.compose.ui.graphics.Color(0xFF0B2A57)
        val pale = androidx.compose.ui.graphics.Color(0xFFEBEBED)
        assertTrue(lightStatusIcons(ground = pale, headerInk = androidx.compose.ui.graphics.Color.White))
        assertEquals(false, lightStatusIcons(ground = night, headerInk = night))
        assertEquals(false, lightStatusIcons(ground = pale, headerInk = null))
        assertTrue(lightStatusIcons(ground = night, headerInk = null))
    }

    /** Home, the Inbox, an ask and a chat show the scene; Settings doesn't. */
    @Test fun screensOverTheScene() {
        assertEquals(listOf("home", "inbox", "inbox", "chat", null),
            listOf("contacts", "inbox", "ask", "chat", "settings").map { ThemeScene.shotOf(listOf(it)) })
    }
}
