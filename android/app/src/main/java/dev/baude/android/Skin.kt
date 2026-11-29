package dev.baude.android

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** A theme package's skin (its manifest's skin): how Baude's own surfaces are drawn under it, each by its role, and
 * the type and pictures they take. Roles: glass (what sits over the scene: Home's top), section (a folder of chats
 * on Home), bot (a Bot's row), inbox (an Inbox item), ask (one waiting on you), tool (a tool's card in a chat), page
 * (a chat's ground). A surface: its fill (or two, a radial gradient), a grain tiled over it, its ink, corners, a
 * border, rings inside it, a shadow under it, twine round it (across, dp from its top; down, a fraction of its width),
 * a rule down its right with a stamp in that column (a postage stamp: its avatar's, or a star), its titles in the
 * skin's serif. The bar: a wooden shelf of presents (pictures), each page's icon on its present's tag, its name on a
 * label under it. Anything a skin leaves out is drawn as Baude's own. */
class Skin(val surfaces: Map<String, SkinSurface>, val serif: FontFamily?, val bar: SkinBar?) {
    companion object {
        val NONE = Skin(emptyMap(), null, null)

        fun of(pkg: ThemePackages.Pkg): Skin = runCatching {
            val s = pkg.manifest.optJSONObject("skin") ?: return NONE
            val serif = s.optJSONObject("fonts")?.optString("serif")?.ifBlank { null }?.let { pkg.file(it) }
                ?.takeIf { it.isFile }?.let { runCatching { FontFamily(Font(it)) }.getOrNull() }
            val surfaces = s.optJSONObject("surfaces")?.let { o ->
                o.keys().asSequence().mapNotNull { k -> o.optJSONObject(k)?.let { k to SkinSurface.of(it, pkg) } }.toMap()
            }.orEmpty()
            Skin(surfaces, serif, s.optJSONObject("bar")?.let { SkinBar.of(it, pkg) })
        }.getOrDefault(NONE)
    }
}

private fun colour(o: JSONObject, key: String): Color? = o.optString(key).ifBlank { null }?.let(::hexColor)

private val pictures = HashMap<String, ImageBitmap?>()

/** A package's picture, decoded once. */
fun skinPicture(f: File?): ImageBitmap? = f?.let { file ->
    pictures.getOrPut(file.path + ":" + file.lastModified()) {
        runCatching { BitmapFactory.decodeFile(file.path)?.asImageBitmap() }.getOrNull()
    }
}

class SkinSurface(
    val fill: Color?, val fill2: Color?, val grain: ImageBitmap?, val ink: Color, val radius: Dp, val border: Color?,
    val insets: List<Pair<Color, Dp>>, val shadow: Dp, val twine: Twine?, val rule: Dp?, val stamp: String?,
    val stampFill: Color, val stampInk: Color, val serif: Boolean, val accent: Color?,
) {
    class Twine(val colour: Color, val across: Dp?, val down: Float?)

    companion object {
        fun of(o: JSONObject, pkg: ThemePackages.Pkg) = SkinSurface(
            fill = colour(o, "fill"), fill2 = colour(o, "fill2"),
            grain = o.optString("grain").ifBlank { null }?.let { skinPicture(pkg.file(it)) },
            ink = colour(o, "ink") ?: Color.Black, radius = o.optDouble("radius", 0.0).toFloat().dp,
            border = colour(o, "border"),
            insets = (o.optJSONArray("insets") ?: JSONArray()).let { a ->
                (0 until a.length()).mapNotNull { i -> a.optJSONArray(i)?.let { p ->
                    hexColor(p.optString(0))?.let { it to p.optDouble(1, 1.0).toFloat().dp } } }
            },
            shadow = o.optDouble("shadow", 0.0).toFloat().dp,
            twine = o.optJSONObject("twine")?.let { t ->
                Twine(colour(t, "colour") ?: Color(0xFFE3C99A), t.optDouble("across", -1.0).takeIf { it >= 0 }?.toFloat()?.dp,
                    t.optDouble("down", -1.0).takeIf { it >= 0 }?.toFloat())
            },
            rule = o.optDouble("rule", -1.0).takeIf { it > 0 }?.toFloat()?.dp,
            stamp = o.optString("stamp").ifBlank { null },
            stampFill = colour(o, "stamp_fill") ?: Color(0xFFC8261D), stampInk = colour(o, "stamp_ink") ?: Color(0xFFFFE9B0),
            serif = o.optString("title") == "serif", accent = colour(o, "accent"),
        )
    }

    /** Baude's colours with this surface's ink over them, for what's drawn on it. */
    fun colours(c: BaudeColors): BaudeColors = c.copy(fg = ink, rule = ink.copy(alpha = 0.22f), raised = ink.copy(alpha = 0.07f),
        accent = accent ?: c.accent, inside = fill ?: c.inside, card = fill ?: c.card, frame = Color.Transparent)
}

class SkinBar(val shelf: ImageBitmap?, val presents: List<ImageBitmap>, val tagX: Float, val tagY: Float, val tagSize: Float,
              val ink: Color, val label: Color, val labelInk: Color, val snow: Color) {
    companion object {
        fun of(o: JSONObject, pkg: ThemePackages.Pkg): SkinBar? {
            val presents = (o.optJSONArray("presents") ?: JSONArray()).let { a ->
                (0 until a.length()).mapNotNull { skinPicture(pkg.file(a.optString(it))) }
            }
            if (presents.isEmpty()) return null
            val tag = o.optJSONArray("tag")
            return SkinBar(o.optString("shelf").ifBlank { null }?.let { skinPicture(pkg.file(it)) }, presents,
                tag?.optDouble(0, 0.5)?.toFloat() ?: 0.5f, tag?.optDouble(1, 0.55)?.toFloat() ?: 0.55f,
                tag?.optDouble(2, 0.24)?.toFloat() ?: 0.24f,
                colour(o, "ink") ?: Color(0xFFA3141C), colour(o, "label") ?: Color(0xFFFBF5E6),
                colour(o, "label_ink") ?: Color(0xFF2A1D14), colour(o, "snow") ?: Color.White)
        }
    }
}

/** The skin drawn now (the active package's), or none. */
fun activeSkin(): Skin? = ThemePackages.active()?.skin?.takeIf { it !== Skin.NONE }

/** A role's surface in the skin drawn now; null under Baude's own look. */
fun skinSurface(role: String): SkinSurface? = activeSkin()?.surfaces?.get(role)

/** The surface a skinned area's titles are on (its serif, if it takes one). */
val LocalSkinSurface = staticCompositionLocalOf<SkinSurface?> { null }

/** A title's style on the surface it's on: in the skin's serif, a little larger, where the surface takes it. */
@Composable
fun skinTitle(style: TextStyle): TextStyle {
    val s = LocalSkinSurface.current ?: return style
    val serif = activeSkin()?.serif ?: return style
    if (!s.serif) return style
    return style.copy(fontFamily = serif, fontWeight = FontWeight.Normal, fontSize = style.fontSize * 1.22f)
}

/** The surface's drawing: shadow, fill, grain, border, rings, rule and twine. */
fun Modifier.skinSurface(s: SkinSurface, top: Boolean = true, bottom: Boolean = true): Modifier {
    val shape = RoundedCornerShape(topStart = if (top) s.radius else 0.dp, topEnd = if (top) s.radius else 0.dp,
        bottomStart = if (bottom) s.radius else 0.dp, bottomEnd = if (bottom) s.radius else 0.dp)
    return this
        .then(if (s.shadow > 0.dp && top && bottom) Modifier.shadow(s.shadow, shape, clip = false) else Modifier)
        .drawBehind {
            val r = s.radius.toPx()
            val corner = CornerRadius(r, r)
            val path = androidx.compose.ui.graphics.Path().apply {
                addRoundRect(androidx.compose.ui.geometry.RoundRect(0f, 0f, size.width, size.height,
                    if (top) corner else CornerRadius.Zero, if (top) corner else CornerRadius.Zero,
                    if (bottom) corner else CornerRadius.Zero, if (bottom) corner else CornerRadius.Zero))
            }
            val fill = s.fill
            if (fill != null && s.fill2 != null) drawPath(path, Brush.radialGradient(listOf(fill, s.fill2),
                center = Offset(size.width * 0.2f, 0f), radius = maxOf(size.width, size.height) * 1.2f))
            else if (fill != null) drawPath(path, fill)
            s.grain?.let { drawPath(path, ShaderBrush(ImageShader(it, TileMode.Repeated, TileMode.Repeated))) }
            var inset = 0f
            for ((col, w) in s.insets) {
                val px = w.toPx()
                drawRoundRect(col, Offset(inset + px / 2, inset + px / 2), Size(size.width - 2 * inset - px, size.height - 2 * inset - px),
                    CornerRadius(maxOf(0f, r - inset)), style = Stroke(px))
                inset += px
            }
            s.border?.let { drawPath(path, it, style = Stroke(1.dp.toPx())) }
            s.rule?.let { w ->
                val x = size.width - w.toPx()
                drawLine(Color(0x47_5A3C1E), Offset(x, 0f), Offset(x, size.height), 1.dp.toPx())
            }
            s.twine?.let { t ->
                val w = 3.dp.toPx()
                val shade = Color(0x73_3C2814)
                val tall = !bottom || size.height > 84.dp.toPx() // (a card too short for it: its twine down only)
                t.across?.let { y0 -> if (top && tall) {
                    val y = y0.toPx()
                    drawLine(shade, Offset(0f, y + 1.dp.toPx()), Offset(size.width, y + 1.dp.toPx()), w)
                    drawLine(t.colour, Offset(0f, y), Offset(size.width, y), w)
                } }
                t.down?.let { f ->
                    val x = size.width * f
                    drawLine(shade, Offset(x + 1.dp.toPx(), 0f), Offset(x + 1.dp.toPx(), size.height), w)
                    drawLine(t.colour, Offset(x, 0f), Offset(x, size.height), w)
                    if (top && tall) t.across?.let { y0 -> // (tied off where they cross: a knot and two loose ends)
                        val y = y0.toPx()
                        drawCircle(t.colour, 4.5.dp.toPx(), Offset(x, y))
                        drawLine(t.colour, Offset(x, y), Offset(x - 12.dp.toPx(), y + 16.dp.toPx()), w * 0.8f)
                        drawLine(t.colour, Offset(x, y), Offset(x + 9.dp.toPx(), y + 18.dp.toPx()), w * 0.8f)
                    }
                }
            }
        }
}

/** content on role's surface (the skin drawn now's), its ink for Baude's colours; as it was with no skin or no such
 * role. stamp: what goes in a postcard's stamp, if the surface has one (a Bot's picture). */
@Composable
fun Skinned(role: String, modifier: Modifier = Modifier, top: Boolean = true, bottom: Boolean = true,
            pad: androidx.compose.foundation.layout.PaddingValues? = null,
            stamp: (@Composable () -> Unit)? = null, content: @Composable BoxScope.() -> Unit) {
    val s = skinSurface(role)
    if (s == null) { Box(modifier, content = content); return }
    val c = LocalBaude.current
    CompositionLocalProvider(LocalBaude provides s.colours(c), LocalSkinSurface provides s) {
        Box(modifier.skinSurface(s, top, bottom).then(if (pad != null) Modifier.padding(pad) else Modifier)) {
            Box(Modifier.padding(end = s.rule ?: 0.dp)) { content() }
            if (s.rule != null && s.stamp != null && top) Box(Modifier.align(Alignment.TopEnd).padding(top = 8.dp, end = 10.dp)) {
                Stamp(s, stamp)
            }
        }
    }
}

/** A postage stamp: a perforated cream frame round its picture (a Bot's avatar), or a star on the stamp's red; a
 * postmark struck across its corner. */
@Composable
fun Stamp(s: SkinSurface, picture: (@Composable () -> Unit)?) {
    Box(Modifier.size(44.dp, 50.dp).rotate(3f)) {
        Box(Modifier.matchParentSize().drawBehind {
            drawRect(Color(0xFFF6EEDB))
            val hole = 2.2.dp.toPx()
            var x = hole
            while (x < size.width) { drawCircle(Color(0x33_000000), hole / 2, Offset(x, 0f)); drawCircle(Color(0x33_000000), hole / 2, Offset(x, size.height)); x += hole * 2.2f }
            var y = hole
            while (y < size.height) { drawCircle(Color(0x33_000000), hole / 2, Offset(0f, y)); drawCircle(Color(0x33_000000), hole / 2, Offset(size.width, y)); y += hole * 2.2f }
        })
        Box(Modifier.padding(4.dp).matchParentSize().background(if (picture == null || s.stamp != "avatar") s.stampFill else Color(0xFFEDE3CC)),
            contentAlignment = Alignment.Center) {
            if (s.stamp == "avatar" && picture != null) picture()
            else Text("★", color = s.stampInk, fontSize = 18.sp)
        }
        Box(Modifier.offset(x = (-16).dp, y = 28.dp).size(30.dp).rotate(-12f).drawBehind {
            drawCircle(Color(0x66_282850), size.minDimension / 2, style = Stroke(1.5.dp.toPx()))
            for (i in 0..3) {
                val y = size.height * (0.3f + i * 0.13f)
                drawLine(Color(0x4D_282850), Offset(size.width * 0.55f, y), Offset(size.width * 1.4f, y), 1.5.dp.toPx())
            }
        })
    }
}


/** The bottom bar as the skin's wooden shelf of presents: each page a present (a picture of the skin's, in turn), its
 * icon on the present's tag in the skin's ink, its name on a cream label under it; the page shown lifted off the shelf.
 * A row that scrolls when it's wider than the phone, as Baude's own bar. */
@Composable
fun ShelfBar(bar: SkinBar, pages: List<Page>, current: Int, modifier: Modifier = Modifier, pick: (Int) -> Unit) {
    val scroll = rememberScrollState()
    LaunchedEffect(current, scroll.maxValue) {
        if (pages.size > 1) scroll.animateScrollTo(scroll.maxValue * current / (pages.size - 1))
    }
    Box(modifier.fillMaxWidth().drawBehind {
        // (the shelf: a plank of wood under the presents, snow along its back edge, its front lip in shadow)
        val plankTop = size.height * 0.52f
        drawRect(Color(0xFF3B2414), Offset(0f, plankTop), Size(size.width, size.height - plankTop))
        bar.shelf?.let { img ->
            drawRect(ShaderBrush(ImageShader(img, TileMode.Repeated, TileMode.Repeated)), Offset(0f, plankTop),
                Size(size.width, size.height - plankTop), alpha = 0.85f)
        }
        drawRect(Brush.verticalGradient(listOf(Color(0x00_000000), Color(0x8C_000000)), startY = plankTop, endY = size.height),
            Offset(0f, plankTop), Size(size.width, size.height - plankTop))
        drawRect(Brush.verticalGradient(listOf(bar.snow, bar.snow.copy(alpha = 0.7f)), startY = plankTop - 3.dp.toPx(), endY = plankTop + 2.dp.toPx()),
            Offset(0f, plankTop - 3.dp.toPx()), Size(size.width, 5.dp.toPx()))
    }.navigationBarsPadding(), contentAlignment = Alignment.Center) {
        Row(Modifier.horizontalScroll(scroll).padding(horizontal = 6.dp).padding(top = 4.dp, bottom = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.Bottom) {
            pages.forEachIndexed { i, p ->
                val on = i == current
                Column(Modifier.width(64.dp).clickable { pick(i) }.offset(y = if (on) (-5).dp else 0.dp),
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(Modifier.size(52.dp)) {
                        Image(bar.presents[i % bar.presents.size], p.title, Modifier.size(52.dp), contentScale = ContentScale.Fit)
                        val tag = 52.dp * bar.tagSize
                        Icon(p.icon, null, tint = bar.ink, modifier = Modifier.size(tag)
                            .offset(x = 52.dp * bar.tagX - tag / 2, y = 52.dp * bar.tagY - tag / 2))
                    }
                    Text(p.title, style = Type.caption.copy(fontSize = 11.sp, fontWeight = if (on) FontWeight.Bold else FontWeight.Normal),
                        color = bar.labelInk, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(top = 1.dp).background(bar.label, RoundedCornerShape(3.dp))
                            .then(if (on) Modifier.border(1.dp, bar.ink, RoundedCornerShape(3.dp)) else Modifier)
                            .padding(horizontal = 5.dp, vertical = 1.dp))
                }
            }
        }
    }
}
