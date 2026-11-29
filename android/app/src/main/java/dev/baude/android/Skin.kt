package dev.baude.android

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.ui.Alignment
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.baude.android.scene.ThemePackage
import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/** A theme package's skin (skin.json): how the app's surfaces look over its scene. Each surface (a Bot's row, a
 * folder of chats, the Inbox, a tool's card, the search, the bottom bar, the header) is given one of the looks the
 * app draws, with the package's colours, papers and fonts:
 *  - postcard: cream card stock, a stamp at the top right (a Bot's picture in it) and a postmark over it, a rule;
 *  - kraft: brown paper with its grain, tied with twine (one strand across, one down);
 *  - foil: red foil card, a gold rule inset;
 *  - glass: the night seen through dark glass;
 *  - shelf: (the bottom bar) a wooden shelf with snow on it, a present for each page and a tag with its name;
 *  - header: titles in the theme's font, white, with a shadow to stand out of the scene. */
class Skin(val pkg: ThemePackage, private val o: JSONObject) {
    val title: FontFamily? = font("title")
    val ink = color(o.optString("ink"), Color(0xFFF6F1E6))
    val inkDim = color(o.optString("inkDim"), ink.copy(alpha = 0.72f))
    val gold = color(o.optString("gold"), Color(0xFFFFD36B))

    class Paper(val paper: Color, val ink: Color, val dim: Color, val radius: Dp, val texture: ImageBitmap?, val o: JSONObject)

    val postcard = paper("postcard", Color(0xFFF6EEDB), Color(0xFF2A1D14))
    val kraft = paper("kraft", Color(0xFFC4A074), Color(0xFF3A2614))
    val evergreen = paper("evergreen", Color(0xFF1E4634), Color(0xFFF6EEDB))
    val greeting = paper("greeting", Color(0xFF8E1520), Color(0xFFFBEFD5))
    val foil = o.optJSONObject("foil") ?: JSONObject()
    val glass = o.optJSONObject("glass") ?: JSONObject()
    val shelf = o.optJSONObject("shelf") ?: JSONObject()
    val wood: ImageBitmap? = image(shelf.optString("wood"))
    val presents: List<ImageBitmap> = (shelf.optJSONArray("presents") ?: JSONArray()).let { a -> (0 until a.length()).mapNotNull { image(a.getString(it)) } }
    val header = o.optJSONObject("header") ?: JSONObject()
    val cards = o.optJSONObject("cards") ?: JSONObject()
    val leafCards: List<String> = cards.optJSONArray("leaf")?.let { a -> (0 until a.length()).map { a.getString(it) } }
        ?.takeIf { it.isNotEmpty() } ?: listOf("note", "tag", "kraft", "ticket", "airmail", "evergreen")

    /** The look a surface is given (skin.json's surfaces), or null: as the app has it. */
    fun look(surface: String): String? = o.optJSONObject("surfaces")?.optString(surface)?.ifEmpty { null }

    fun c(o: JSONObject, key: String, fallback: Color) = color(o.optString(key), fallback)

    private fun paper(key: String, paper: Color, ink: Color): Paper {
        val p = o.optJSONObject(key) ?: JSONObject()
        return Paper(color(p.optString("paper"), paper), color(p.optString("ink"), ink), color(p.optString("dim"), ink.copy(alpha = 0.7f)),
            p.optDouble("radius", 4.0).dp, image(p.optString("texture")), p)
    }

    private fun font(key: String): FontFamily? = o.optJSONObject("fonts")?.optString(key)?.let(pkg::file)?.let {
        FontFamily(androidx.compose.ui.text.font.Font(it))
    }

    private fun image(path: String?): ImageBitmap? = path?.takeIf { it.isNotEmpty() }?.let(pkg::file)?.let {
        BitmapFactory.decodeFile(it.path)?.asImageBitmap()
    }

    companion object {
        fun of(pkg: ThemePackage): Skin? = pkg.skin?.let { Skin(pkg, it) }

        /** #rrggbb or #aarrggbb (Android's), else fallback. */
        fun color(hex: String?, fallback: Color): Color = runCatching { Color(android.graphics.Color.parseColor(hex)) }.getOrDefault(fallback)
    }
}

val LocalSkin = staticCompositionLocalOf<Skin?> { null }

/** Whether what's drawn is over a theme's scene (Home, the Inbox): bars see-through, surfaces in the skin's looks. */
val LocalOverScene = androidx.compose.runtime.compositionLocalOf { false }

/** A title in the skin's font (Instrument Serif in Christmas's), else as it was. */
fun TextStyle.skinned(skin: Skin?, scale: Float = 1.18f): TextStyle =
    if (skin?.title == null) this else copy(fontFamily = skin.title, fontWeight = androidx.compose.ui.text.font.FontWeight.Normal,
        fontSize = fontSize * scale, letterSpacing = 0.sp)

/** Words drawn over the scene (the header's, a folder's name): white, with a shadow. */
fun TextStyle.overScene(skin: Skin?): TextStyle = if (skin == null) this else copy(
    color = Skin.color(skin.header.optString("ink"), Color.White),
    shadow = Shadow(Skin.color(skin.header.optString("shadow"), Color(0x73000000)), Offset(0f, 2f), 12f))

/** Content drawn on a paper: the app's colours made the paper's ink, and its grounds (a panel's, a view's) the paper
 * itself, so what's in it reads and draws no ground of its own over the paper. */
@Composable
fun OnPaper(ink: Color, paper: Color = Color.Transparent, content: @Composable () -> Unit) {
    val c = LocalBaude.current
    CompositionLocalProvider(LocalBaude provides c.copy(fg = ink, rule = ink.copy(alpha = 0.18f), card = ink.copy(alpha = 0.06f),
        raised = ink.copy(alpha = 0.07f), accent = Color(0xFFA3141C), inside = paper, frame = paper, window = paper,
        dark = false), content = content)
}

private fun tiled(img: ImageBitmap?) = img?.let { ShaderBrush(ImageShader(it, TileMode.Repeated, TileMode.Repeated)) }

/** A postcard: its paper (and grain), a soft shadow, a rule down near its right edge, a stamp in the top right
 * with a perforated edge (picture: what's in it, else a star) and a postmark over the stamp's edge. Its content
 * keeps clear of the stamp. */
@Composable
fun Postcard(skin: Skin, modifier: Modifier = Modifier, stampSize: Dp = 34.dp, picture: (@Composable BoxScope.() -> Unit)? = null,
             content: @Composable BoxScope.() -> Unit) {
    val p = skin.postcard
    val stampColor = skin.c(p.o, "stamp", Color(0xFFC8261D))
    val stampInk = skin.c(p.o, "stampInk", Color(0xFFFFE9B0))
    val postmark = skin.c(p.o, "postmark", Color(0x662828A0))
    val divider = skin.c(p.o, "divider", Color(0x473C1E5A))
    val brush = tiled(p.texture)
    val sw = stampSize
    val sh = stampSize * 1.18f
    Box(modifier.coversScene().drawBehind {
        val r = CornerRadius(p.radius.toPx())
        drawRoundRect(Color(0x55000000), Offset(0f, 3.dp.toPx()), size, r)
        drawRoundRect(p.paper, cornerRadius = r)
        if (brush != null) drawRoundRect(brush, cornerRadius = r, alpha = 0.55f)
        val pad = 8.dp.toPx()
        val x0 = size.width - pad - sw.toPx()
        drawLine(divider, Offset(x0 - 10.dp.toPx(), pad), Offset(x0 - 10.dp.toPx(), size.height - pad), 1.dp.toPx())
        // the stamp: its paper ring, perforations bitten out of it, its colour inside
        val s = Size(sw.toPx(), sh.toPx())
        val at = Offset(x0, pad)
        drawRect(Color.White.copy(alpha = 0.9f), at - Offset(3.dp.toPx(), 3.dp.toPx()), Size(s.width + 6.dp.toPx(), s.height + 6.dp.toPx()))
        drawRect(stampColor, at, s)
        val hole = 1.6.dp.toPx()
        val step = 4.5.dp.toPx()
        var x = at.x - 3.dp.toPx() + step / 2
        while (x < at.x + s.width + 3.dp.toPx()) {
            drawCircle(p.paper, hole, Offset(x, at.y - 3.dp.toPx())); drawCircle(p.paper, hole, Offset(x, at.y + s.height + 3.dp.toPx()))
            x += step
        }
        var y = at.y - 3.dp.toPx() + step / 2
        while (y < at.y + s.height + 3.dp.toPx()) {
            drawCircle(p.paper, hole, Offset(at.x - 3.dp.toPx(), y)); drawCircle(p.paper, hole, Offset(at.x + s.width + 3.dp.toPx(), y))
            y += step
        }
        if (picture == null) star(Offset(at.x + s.width / 2, at.y + s.height / 2), s.width * 0.26f, stampInk)
    }.drawWithCache {
        onDrawWithContent {
            drawContent()
            // the postmark, over the stamp's left edge, on top of whatever's in it
            val pad = 8.dp.toPx()
            val c = Offset(size.width - pad - sw.toPx() - 2.dp.toPx(), pad + sh.toPx() * 0.72f)
            val rr = 13.dp.toPx()
            drawCircle(postmark, rr, c, style = Stroke(1.6.dp.toPx()))
            drawCircle(postmark, rr * 0.72f, c, style = Stroke(1.dp.toPx()))
            rotate(-12f, c) {
                for (k in 0..3) {
                    val yy = c.y - rr * 0.6f + k * rr * 0.4f
                    val path = Path()
                    path.moveTo(c.x + rr * 1.1f, yy)
                    for (i in 1..12) path.lineTo(c.x + rr * 1.1f + i * rr * 0.22f, yy + sin(i * 1.4f) * 1.4.dp.toPx())
                    drawPath(path, postmark, style = Stroke(1.2.dp.toPx()))
                }
            }
        }
    }.padding(end = sw + 22.dp)) {
        OnPaper(p.ink, p.paper) { content() }
    }
    if (picture != null) Box(Modifier) // (the picture's laid by the caller in the stamp's place: see StampPicture)
}

private fun DrawScope.star(c: Offset, r: Float, color: Color) {
    val path = Path()
    for (i in 0 until 10) {
        val a = -PI / 2 + i * PI / 5
        val rr = if (i % 2 == 0) r else r * 0.42f
        val p = Offset(c.x + (cos(a) * rr).toFloat(), c.y + (sin(a) * rr).toFloat())
        if (i == 0) path.moveTo(p.x, p.y) else path.lineTo(p.x, p.y)
    }
    path.close()
    drawPath(path, color)
}

/** Home's cards over a scene, by what's in them (skin.json's `cards`): a Bot on a `bot` card (a greeting card); a
 * chat with sub-chats on a `group` card (a postcard), or a `big` one (a ruled letter) with three or more; a chat on
 * its own on a short card of one of the `leaf` looks, picked by its id so it keeps it. */
fun Skin.cardFor(id: String, kids: Int, bot: Boolean): String = when {
    bot -> cards.optString("bot", "greeting")
    kids >= 3 -> cards.optString("big", "letter")
    kids > 0 -> cards.optString("group", "postcard")
    else -> leafCards.let { it[Math.floorMod(id.hashCode(), it.size)] }
}

/** One piece of a card (the rows of one card are pieces sharing its edges): top rounds its top corners and carries
 * the stamp (a postcard's) or the hole (a tag's); bottom rounds its bottom and casts its shadow. */
fun Modifier.cardPiece(skin: Skin, kind: String, top: Boolean, bottom: Boolean): Modifier {
    val p = skin.paperOf(kind)
    val brush = tiled(p.texture)
    val cream = kind == "postcard" || kind == "note" || kind == "ticket" || kind == "airmail" || kind == "letter"
    val o = skin.postcard.o
    val stampColor = skin.c(o, "stamp", Color(0xFFC8261D))
    val stampInk = skin.c(o, "stampInk", Color(0xFFFFE9B0))
    val divider = skin.c(o, "divider", Color(0x473C1E5A))
    val twine = skin.c(skin.kraft.o, "twine", Color(0xFFE3C99A))
    return this.coversScene().drawBehind {
        val r = (if (kind == "postcard" || kind == "greeting" || kind == "letter") p.radius else 4.dp).toPx()
        fun shape(dy: Float) = Path().apply {
            addRoundRect(androidx.compose.ui.geometry.RoundRect(0f, dy, size.width, size.height + dy,
                topLeftCornerRadius = CornerRadius(if (top) r else 0f), topRightCornerRadius = CornerRadius(if (top) r else 0f),
                bottomLeftCornerRadius = CornerRadius(if (bottom) r else 0f), bottomRightCornerRadius = CornerRadius(if (bottom) r else 0f)))
        }
        if (bottom) drawPath(shape(3.dp.toPx()), Color(0x55000000))
        val body = shape(0f)
        drawPath(body, p.paper)
        if (brush != null) drawPath(body, brush, alpha = if (cream) 0.55f else if (kind == "kraft" || kind == "tag") 0.9f else 0.25f)
        when (kind) {
            "postcard" -> {
                val pad = 8.dp.toPx()
                val sw = 24.dp.toPx(); val sh = sw * 1.18f
                val x0 = size.width - pad - sw
                drawLine(divider, Offset(x0 - 10.dp.toPx(), if (top) pad else 0f), Offset(x0 - 10.dp.toPx(), if (bottom) size.height - pad else size.height), 1.dp.toPx())
                if (top) {
                    val at = Offset(x0, pad)
                    drawRect(Color.White.copy(alpha = 0.9f), at - Offset(3.dp.toPx(), 3.dp.toPx()), Size(sw + 6.dp.toPx(), sh + 6.dp.toPx()))
                    drawRect(stampColor, at, Size(sw, sh))
                    star(Offset(at.x + sw / 2, at.y + sh / 2), sw * 0.26f, stampInk)
                }
            }
            "note" -> drawRect(skin.gold.copy(alpha = 0.8f), Offset(0f, 0f), Size(4.dp.toPx(), size.height))
            "ticket" -> { // (a stub at its right, past a perforated line, a notch bitten out at either end)
                val x = size.width - 34.dp.toPx()
                var y = 3.dp.toPx()
                while (y < size.height - 2.dp.toPx()) { drawLine(divider, Offset(x, y), Offset(x, y + 3.dp.toPx()), 1.2.dp.toPx()); y += 6.dp.toPx() }
                drawCircle(stampColor, 3.5.dp.toPx(), Offset(size.width - 17.dp.toPx(), size.height / 2))
            }
            "airmail" -> { // (red and blue stripes round its edge)
                val w = 4.dp.toPx(); val step = 10.dp.toPx()
                val red = Color(0xFFC8261D); val blue = Color(0xFF2B4C9A)
                fun stripes(x0: Float, y0: Float, len: Float, horizontal: Boolean) {
                    var k = 0; var t = 0f
                    while (t < len) {
                        val c = if (k % 2 == 0) red else blue
                        if (horizontal) drawRect(c, Offset(x0 + t, y0), Size(minOf(step / 2, len - t), w)) else drawRect(c, Offset(x0, y0 + t), Size(w, minOf(step / 2, len - t)))
                        t += step / 2; k++
                    }
                }
                if (top) stripes(r, 0f, size.width - 2 * r, true)
                if (bottom) stripes(r, size.height - w, size.width - 2 * r, true)
                stripes(0f, if (top) r else 0f, size.height - (if (top) r else 0f) - (if (bottom) r else 0f), false)
                stripes(size.width - w, if (top) r else 0f, size.height - (if (top) r else 0f) - (if (bottom) r else 0f), false)
            }
            "evergreen", "greeting" -> { // (a gold rule inset round it)
                val i = 4.dp.toPx()
                val gold = skin.gold.copy(alpha = 0.85f)
                val sw = 1.dp.toPx()
                drawLine(gold, Offset(i, if (top) i else 0f), Offset(i, if (bottom) size.height - i else size.height), sw)
                drawLine(gold, Offset(size.width - i, if (top) i else 0f), Offset(size.width - i, if (bottom) size.height - i else size.height), sw)
                if (top) drawLine(gold, Offset(i, i), Offset(size.width - i, i), sw)
                if (bottom) drawLine(gold, Offset(i, size.height - i), Offset(size.width - i, size.height - i), sw)
            }
            "letter" -> { // (ruled, a red margin down its left)
                val rule = Color(0x332B4C9A)
                var y = if (top) 22.dp.toPx() else 6.dp.toPx()
                while (y < size.height - (if (bottom) 8.dp.toPx() else 0f)) { drawLine(rule, Offset(0f, y), Offset(size.width, y), 1f); y += 19.dp.toPx() }
                drawLine(Color(0x77C8261D), Offset(16.dp.toPx(), 0f), Offset(16.dp.toPx(), size.height), 1.dp.toPx())
            }
            "tag" -> if (top) {
                val c = Offset(12.dp.toPx(), size.height / 2)
                drawCircle(Color(0x66000000), 4.dp.toPx(), c + Offset(0.5f, 1f))
                drawCircle(twine, 4.5.dp.toPx(), c, style = Stroke(1.6.dp.toPx()))
                drawLine(twine, c - Offset(4.dp.toPx(), 0f), Offset(0f, c.y - 6.dp.toPx()), 1.6.dp.toPx())
            }
        }
    }
}

/** The ink and paper of a card's kind, for what's drawn on it (OnPaper). */
fun Skin.paperOf(kind: String): Skin.Paper = when (kind) {
    "kraft", "tag" -> kraft
    "evergreen" -> evergreen
    "greeting" -> greeting
    else -> postcard
}

/** A red foil card with a gold rule inset. */
fun Modifier.foil(skin: Skin): Modifier {
    val f = skin.foil
    val from = skin.c(f, "from", Color(0xFFA3141C))
    val to = skin.c(f, "to", Color(0xFF5E0B10))
    val rule = skin.c(f, "rule", Color(0xFFE6BD5A))
    val ruleDark = skin.c(f, "ruleDark", Color(0xFF8A6418))
    return this.coversScene().drawBehind {
        val r = CornerRadius(f.optDouble("radius", 6.0).dp.toPx())
        drawRoundRect(Color(0x66000000), Offset(0f, 4.dp.toPx()), size, r)
        drawRoundRect(Brush.radialGradient(listOf(from, to), Offset(size.width * 0.2f, 0f), size.maxDimension * 1.2f), cornerRadius = r)
        val i1 = 5.dp.toPx()
        drawRoundRect(rule, Offset(i1, i1), Size(size.width - 2 * i1, size.height - 2 * i1), CornerRadius(2.dp.toPx()), style = Stroke(1.6.dp.toPx()))
        val i2 = i1 + 2.dp.toPx()
        drawRoundRect(ruleDark, Offset(i2, i2), Size(size.width - 2 * i2, size.height - 2 * i2), CornerRadius(1.dp.toPx()), style = Stroke(0.8.dp.toPx()))
    }
}

/** The night through dark glass: see-through navy, a faint light edge. */
fun Modifier.glass(skin: Skin, radius: Dp? = null): Modifier {
    val g = skin.glass
    val fill = skin.c(g, "fill", Color(0x94091430))
    val edge = skin.c(g, "edge", Color(0x24FFFFFF))
    return this.coversScene().drawBehind {
        val r = CornerRadius((radius ?: g.optDouble("radius", 14.0).dp).toPx())
        drawRoundRect(fill, cornerRadius = r)
        drawRoundRect(edge, cornerRadius = r, style = Stroke(1.dp.toPx()))
    }
}

/** The bottom bar's shelf: wood (its grain tiled, tinted), a lip of snow along its back, brackets underneath. */
fun Modifier.shelf(skin: Skin): Modifier {
    val s = skin.shelf
    val tint = skin.c(s, "tint", Color(0xFFD8B48C))
    val snow = skin.c(s, "snow", Color(0xFFF2F6FF))
    val brush = tiled(skin.wood)
    return this.coversScene().drawBehind {
        val board = 18.dp.toPx()
        val top = size.height - board - 6.dp.toPx()
        // brackets
        for (x in listOf(size.width * 0.12f, size.width * 0.88f)) {
            drawRect(Color(0xFF4A2E1A), Offset(x - 5.dp.toPx(), top + board), Size(10.dp.toPx(), 6.dp.toPx()))
        }
        // the board: its top face (lighter), its front edge (darker)
        val face = 7.dp.toPx()
        if (brush != null) {
            drawRect(brush, Offset(0f, top), Size(size.width, board))
            drawRect(tint.copy(alpha = 0.35f), Offset(0f, top), Size(size.width, board))
        } else drawRect(tint, Offset(0f, top), Size(size.width, board))
        drawRect(Color.White.copy(alpha = 0.10f), Offset(0f, top), Size(size.width, face))
        drawRect(Color.Black.copy(alpha = 0.28f), Offset(0f, top + face), Size(size.width, board - face))
        drawRect(Color.Black.copy(alpha = 0.35f), Offset(0f, top + board), Size(size.width, 1.dp.toPx()))
        // snow lying along its back edge, in drifts
        val path = Path()
        path.moveTo(0f, top + 2.dp.toPx())
        var x = 0f
        var i = 0
        while (x <= size.width) {
            val h = (2f + 4.5f * kotlin.math.abs(sin(1.3f * i) * sin(0.41f * i)) + if (i % 4 == 0) 2f else 0f).dp.toPx()
            path.lineTo(x, top - h + 2.dp.toPx())
            x += 18.dp.toPx(); i++
        }
        path.lineTo(size.width, top + 3.dp.toPx())
        path.close()
        drawPath(path, snow)
    }
}

/** A present on the shelf: one of the skin's pictures (by i), lifted a little when it's the page shown. */
@Composable
fun Present(skin: Skin, i: Int, modifier: Modifier = Modifier, icon: androidx.compose.ui.graphics.vector.ImageVector? = null,
            ink: Color = Color(0xFFA3141C)) {
    val n = maxOf(1, skin.presents.size)
    val k = Math.floorMod(i, n)
    val img = skin.presents.getOrNull(k) ?: return
    // (its label's place, as the theme's renderer worked it out: skin.json's shelf.faces[k], a white plate on the box's
    // front face (a square of paper, a corner folded) as four corners in the picture (shares of its width and height: top left, top right, bottom right,
    // bottom left), and `out`, where a point a tenth of the plate's side off the face toward the eye moves)
    val face = skin.shelf.optJSONArray("faces")?.optJSONObject(k)
    val painter = icon?.let { androidx.compose.ui.graphics.vector.rememberVectorPainter(it) }
    Box(modifier.aspectRatio(img.width.toFloat() / img.height)) {
        Image(img, null, Modifier.fillMaxSize())
        if (painter != null && face != null) androidx.compose.foundation.Canvas(Modifier.fillMaxSize()) {
            val plate = face.optJSONArray("plate") ?: return@Canvas
            val dst = FloatArray(8) { j -> plate.optJSONArray(j / 2)?.optDouble(j % 2)?.toFloat()?.times(if (j % 2 == 0) size.width else size.height) ?: 0f }
            val out = face.optJSONArray("out")
            val ox = (out?.optDouble(0) ?: 0.0).toFloat() * size.width
            val oy = (out?.optDouble(1) ?: 0.0).toFloat() * size.height
            val s = 100f
            val m = android.graphics.Matrix().apply { setPolyToPoly(floatArrayOf(0f, 0f, s, 0f, s, s, 0f, s), 0, dst, 0, 4) }
            // a layer of it k tenths of the plate's side off the face, drawn in the plate's own square (0 to s)
            fun layer(k: Float, draw: DrawScope.() -> Unit) {
                drawContext.canvas.nativeCanvas.save()
                drawContext.canvas.nativeCanvas.translate(ox * k, oy * k)
                drawContext.canvas.nativeCanvas.concat(m)
                draw()
                drawContext.canvas.nativeCanvas.restore()
            }
            // the label: a square of white paper, its top right corner folded over (the flap darker, its shadow
            // under it), lying a little off the face
            val fold = s * 0.26f
            val sheet = Path().apply { moveTo(0f, 0f); lineTo(s - fold, 0f); lineTo(s, fold); lineTo(s, s); lineTo(0f, s); close() }
            layer(0.12f) { drawPath(sheet, Color(0x40000000)) }
            layer(0.3f) {
                drawPath(sheet, Brush.linearGradient(listOf(Color(0xFFFFFEFA), Color(0xFFEFEADF)), Offset.Zero, Offset(s, s)))
                drawPath(sheet, Color(0x22000000), style = Stroke(0.8f))
                // the flap, folded down onto the paper, and the shadow it casts
                val shade = Path().apply { moveTo(s - fold, 0f); lineTo(s, fold); lineTo(s - fold - 4f, fold + 4f); close() }
                drawPath(shade, Color(0x30000000))
                val flap = Path().apply { moveTo(s - fold, 0f); lineTo(s, fold); lineTo(s - fold, fold); close() }
                drawPath(flap, Brush.linearGradient(listOf(Color(0xFFDCD5C6), Color(0xFFF7F3EA)), Offset(s - fold, fold), Offset(s - fold / 2, fold / 2)))
                drawPath(flap, Color(0x26000000), style = Stroke(0.8f))
            }
            val iw = s * 0.76f
            val at = (s - iw) / 2
            val side = Color(ink.red * 0.5f, ink.green * 0.5f, ink.blue * 0.5f, 1f)
            var t = 0.3f
            while (t < 1.2f) {
                layer(t) { translate(at, at) { with(painter) { draw(Size(iw, iw), colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(side)) } } }
                t += 0.15f
            }
            layer(1.25f) { translate(at, at) { with(painter) { draw(Size(iw, iw), colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(ink)) } } }
        }
    }
}
