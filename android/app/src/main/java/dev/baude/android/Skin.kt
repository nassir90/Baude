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
import androidx.compose.foundation.layout.size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.ui.Alignment
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.isSpecified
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
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.currentStateAsState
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
 *  - header: titles in the theme's font, white, with a shadow to stand out of the scene;
 *  - blob: liquid glass, see-through, its outline wobbling slowly, a gloss over its top and a bright rim;
 *  - orbs: (the bottom bar) a glossy orb for each page, its icon in it, the page shown bigger and bobbing. */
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
    val blobPaper by lazy { paper("blob", Color(0xB8FFFFFF), Color(0xFF0B2A57)) }
    val foil = o.optJSONObject("foil") ?: JSONObject()
    val glass = o.optJSONObject("glass") ?: JSONObject()
    /** A full-screen pane's ground over the scene (a chat's pages, the Inbox): the scene frosted under it, tinted with
     * the theme's own inside this opaque (glass.pane; 0.55 if none, 0: left clear, the scene sharp behind it). */
    val pane = glass.optDouble("pane", 0.55).toFloat().coerceIn(0f, 1f)
    val shelf = o.optJSONObject("shelf") ?: JSONObject()
    val wood: ImageBitmap? = image(shelf.optString("wood"))
    val presents: List<ImageBitmap> = (shelf.optJSONArray("presents") ?: JSONArray()).let { a -> (0 until a.length()).mapNotNull { image(a.getString(it)) } }
    val header = o.optJSONObject("header") ?: JSONObject()
    val cards = o.optJSONObject("cards") ?: JSONObject()
    val blob = o.optJSONObject("blob") ?: JSONObject()
    val orbs = o.optJSONObject("orbs") ?: JSONObject()
    val orbPictures: List<ImageBitmap> = (orbs.optJSONArray("pictures") ?: JSONArray()).let { a -> (0 until a.length()).mapNotNull { image(a.getString(it)) } }
    /** The accent of what's drawn on its cards (links, a switch on): the skin's, else Christmas's red. */
    val accent = color(o.optString("accent"), Color(0xFFA3141C))
    /** How much bigger titles are drawn in its title font than the app's (fonts.titleScale; 1.18 if none). */
    val titleScale = o.optJSONObject("fonts")?.optDouble("titleScale", 1.18)?.toFloat() ?: 1.18f
    /** Whether something of it moves (a blob's wobble, an orb's bob): then SkinClock runs while it's shown. */
    val animated = blob.optDouble("wobble", 0.0) > 0 || orbs.optDouble("bob", 0.0) > 0
    val leafCards: List<String> = cards.optJSONArray("leaf")?.let { a -> (0 until a.length()).map { a.getString(it) } }
        ?.takeIf { it.isNotEmpty() } ?: listOf("note", "tag", "kraft", "ticket", "airmail", "evergreen")

    /** Whether it's a plain skin: one naming neither `surfaces` nor `cards`, so none of the looks above (paper cards,
     * foil, glass, the shelf, blobs, orbs) are put on the app's surfaces, over a scene or not. Baude's own surfaces are
     * drawn, in the theme's colours, with only what the keys below (fonts, greeting, working, buttons, avatars,
     * shapes) say; those work under a paper skin too. */
    val plain = !o.has("surfaces") && !o.has("cards")

    /** The app's words (fonts.ui) and its titles (fonts.heading: a page's, a dialog's, the greeting), each a font file
     * of the package, else null: the app's own. A variable font's drawn at the weight asked of it (its wght axis), at
     * fonts.headingWeight for titles (500 if none). */
    val headingWeight: Int = o.optJSONObject("fonts")?.optInt("headingWeight", 500)?.coerceIn(1, 1000) ?: 500
    val ui: FontFamily? = font("ui", listOf(400, 500, 600, 700))
    val heading: FontFamily? = font("heading", listOf(headingWeight, 700))

    /** An empty chat's greeting (skin.json's welcome): the hour's words in the heading font at size sp (40 if none),
     * picture before them at their height; null: no greeting. */
    class Greeting(val picture: ImageBitmap?, val size: Float)
    val greets: Greeting? = o.optJSONObject("welcome")?.let { g -> Greeting(image(g.optString("picture")), g.optDouble("size", 40.0).toFloat()) }

    /** A turn at work (skin.json's working): picture, spun once a period (s) and/or breathing, as motion says ("spin",
     * "pulse", "spin pulse"); null (or no picture): the app's dots and spinner. */
    class Working(val picture: ImageBitmap, val spin: Boolean, val pulse: Boolean, val period: Float)
    val working: Working? = o.optJSONObject("working")?.let { w ->
        val words = w.optString("motion", "spin").split(Regex("\\s+")).toSet()
        image(w.optString("picture"))?.let { Working(it, "spin" in words, "pulse" in words, w.optDouble("period", 2.4).toFloat().coerceAtLeast(0.1f)) }
    }

    /** A button's colours (skin.json's buttons): fill, its words' ink, and its fill hovered; a null one is the app's.
     * themeInk: "ink", drawn in the theme's text colour, its words in the window's. */
    class Button(val fill: Color?, val ink: Color?, val hover: Color?, val themeInk: Boolean = false)
    private val buttons = o.optJSONObject("buttons") ?: JSONObject()
    val primary: Button? = when (val p = buttons.opt("primary")) {
        "ink" -> Button(null, null, null, themeInk = true)
        is JSONObject -> button(p)
        else -> null
    }
    val send: Button? = buttons.optJSONObject("send")?.let(::button)

    /** A picture-less avatar's flat colours (skin.json's avatars.colors), picked as libadwaita's are, and its initials'
     * ink; empty: libadwaita's own. */
    val avatarFills: List<Color> = o.optJSONObject("avatars")?.optJSONArray("colors")
        ?.let { a -> (0 until a.length()).mapNotNull { k -> runCatching { Color(android.graphics.Color.parseColor(a.getString(k))) }.getOrNull() } }.orEmpty()
    val avatarInk: Color = color(o.optJSONObject("avatars")?.optString("ink"), Color.White)

    /** Corner radii (skin.json's shapes, dp): control (buttons, fields, menu rows), card (cards, menus, popovers), the
     * composer's; null: the app's. */
    private val shapes = o.optJSONObject("shapes") ?: JSONObject()
    val controlRadius: Dp? = shapes.optDouble("control").takeIf { !it.isNaN() }?.dp
    val cardRadius: Dp? = shapes.optDouble("card").takeIf { !it.isNaN() }?.dp
    val composerRadius: Dp? = shapes.optDouble("composer").takeIf { !it.isNaN() }?.dp

    private fun button(b: JSONObject) = Button(b.optString("fill").ifEmpty { null }?.let { color(it, Color.Unspecified) }?.takeIf { it.isSpecified },
        b.optString("ink").ifEmpty { null }?.let { color(it, Color.Unspecified) }?.takeIf { it.isSpecified },
        b.optString("hover").ifEmpty { null }?.let { color(it, Color.Unspecified) }?.takeIf { it.isSpecified })

    /** The look a surface is given (skin.json's surfaces), or null: as the app has it. */
    fun look(surface: String): String? = o.optJSONObject("surfaces")?.optString(surface)?.ifEmpty { null }

    fun c(o: JSONObject, key: String, fallback: Color) = color(o.optString(key), fallback)

    private fun paper(key: String, paper: Color, ink: Color): Paper {
        val p = o.optJSONObject(key) ?: JSONObject()
        return Paper(color(p.optString("paper"), paper), color(p.optString("ink"), ink), color(p.optString("dim"), ink.copy(alpha = 0.7f)),
            p.optDouble("radius", 4.0).dp, image(p.optString("texture")), p)
    }

    /** fonts[key], a font file of the package, as a family: with weights, one face for each (a variable font's wght
     * axis set to it; a static font's the same face at each, as it is); a face its axis can't be set on is the plain
     * file's. */
    private fun font(key: String, weights: List<Int> = emptyList()): FontFamily? =
        o.optJSONObject("fonts")?.optString(key)?.ifEmpty { null }?.let(pkg::file)?.let { f ->
            if (weights.isEmpty()) return@let FontFamily(androidx.compose.ui.text.font.Font(f))
            FontFamily(weights.distinct().map { w ->
                val weight = androidx.compose.ui.text.font.FontWeight(w)
                runCatching { androidx.compose.ui.text.font.Font(f, weight, variationSettings =
                    androidx.compose.ui.text.font.FontVariation.Settings(androidx.compose.ui.text.font.FontVariation.weight(w))) }
                    .getOrElse { androidx.compose.ui.text.font.Font(f, weight) }
            })
        }

    private fun image(path: String?): ImageBitmap? = path?.takeIf { it.isNotEmpty() }?.let(pkg::file)?.let {
        BitmapFactory.decodeFile(it.path)?.asImageBitmap()
    }

    companion object {
        fun of(pkg: ThemePackage): Skin? = pkg.skin?.let { Skin(pkg, it) }

        /** #rrggbb or #aarrggbb (Android's), else fallback. */
        fun color(hex: String?, fallback: Color): Color = runCatching { Color(android.graphics.Color.parseColor(hex)) }.getOrDefault(fallback)

        /** One of options picked by key, the same every time and in every app (crc32):
         * a chat's short card or tint by its id, an ask's card by its Bot's. */
        fun <T> pick(key: String?, options: List<T>): T =
            options[(java.util.zip.CRC32().apply { update((key ?: "").toByteArray()) }.value % options.size).toInt()]
    }

    /** The tint (an index into blob.tints, at most 8 as the desktop's) a blob card's given, picked by key. */
    fun tintOf(key: String?): Int {
        val n = minOf(blob.optJSONArray("tints")?.length() ?: 0, 8)
        return if (n == 0) 0 else pick(key, (0 until n).toList())
    }

    /** The cards an ask may be drawn on: the group card (a postcard), then the leaf cards. */
    val askCards: List<String> get() = (listOf(cards.optString("group", "postcard")) + leafCards)
        .filter { it in setOf("postcard", "note", "tag", "kraft", "ticket", "airmail", "evergreen", "letter", "greeting") }
        .distinct().ifEmpty { listOf("postcard") }

    /** The card an ask's drawn on, picked by askKey, so an ask's on the same card in every
     * app and a Bot's asks look alike. */
    fun askCard(a: Msg.InboxAsk): String = pick(askKey(a), askCards)

    /** What picks an ask's card: its Bot's id (the Bot's chat's), else its own. */
    fun askKey(a: Msg.InboxAsk): String = a.session?.takeIf { (a.bot != null || a.run != null) && it.isNotEmpty() } ?: a.id.orEmpty()
}

val LocalSkin = staticCompositionLocalOf<Skin?> { null }

/** The skin that dresses a screen over the theme's scene (Home, the Inbox, a pane over them): one with a scene to be
 * over, and not plain (Skin.plain: a plain skin's app draws its own surfaces, opaque, in the theme's colours). */
val sceneSkin: Skin? @Composable get() = LocalSkin.current?.takeIf { !it.plain && ThemeScene.active.value?.scene != null }

/** Whether what's drawn is over a theme's scene (Home, the Inbox): bars see-through, surfaces in the skin's looks. */
val LocalOverScene = androidx.compose.runtime.compositionLocalOf { false }

/** A title in the skin's font (Instrument Serif in Christmas's), else as it was. */
fun TextStyle.skinned(skin: Skin?, scale: Float = 1.18f): TextStyle =
    if (skin?.title == null) this else copy(fontFamily = skin.title, fontWeight = androidx.compose.ui.text.font.FontWeight.Normal,
        fontSize = fontSize * scale * skin.titleScale / 1.18f, letterSpacing = 0.sp)

/** The ink of what's drawn straight on the scene (skin.json's header.ink): white if it names none. */
val Skin.headerInk: Color get() = Skin.color(header.optString("ink"), Color.White)

/** Words drawn over the scene (the header's, a folder's name): white, with a shadow. */
fun TextStyle.overScene(skin: Skin?): TextStyle = if (skin == null) this else copy(
    color = skin.headerInk,
    shadow = Shadow(skin.headerShadow, Offset(0f, 2f), 12f))

/** The shadow under what's drawn straight on the scene (skin.json's header.shadow). */
private val Skin.headerShadow: Color get() = Skin.color(header.optString("shadow"), Color(0x73000000))

/** The header's icons over the scene with the shadow its words have (overScene), a few faint copies of them under
 * them; nothing without a skin. */
fun Modifier.overScene(skin: Skin?): Modifier = if (skin == null) this else drawWithContent {
    val r = 1.2.dp.toPx()
    val paint = androidx.compose.ui.graphics.Paint().apply {
        colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(skin.headerShadow.copy(alpha = 1f))
        alpha = skin.headerShadow.alpha * 0.4f
    }
    val room = Rect(Offset.Zero, size).inflate(2 * r)
    for (o in listOf(Offset(0f, r), Offset(-r, 0f), Offset(r, 0f), Offset(0f, -r), Offset(0f, 2 * r))) {
        drawContext.canvas.saveLayer(room, paint)
        translate(o.x, o.y) { this@drawWithContent.drawContent() }
        drawContext.canvas.restore()
    }
    drawContent()
}

/** Content drawn straight on the scene (a bar's buttons, a folder's arrow and +) in the header's ink, as its words
 * are (overScene): not the scheme's, dark in light mode; without a skin, as it is. */
@Composable
fun OnScene(skin: Skin?, content: @Composable () -> Unit) {
    if (skin == null) return content()
    CompositionLocalProvider(LocalBaude provides LocalBaude.current.copy(fg = skin.headerInk), content = content)
}

/** The fill a form's fields have on the paper what's drawn is on (its boxed list's card), or null: on no paper. A
 * Markdown table there sits on it, as the desktop's (BaudeInternal#555). */
val LocalPaperField = staticCompositionLocalOf<Color?> { null }

/** Content drawn on a paper: the app's colours made the paper's ink, and its grounds (a panel's, a view's) the paper
 * itself, so what's in it reads and draws no ground of its own over the paper. */
@Composable
fun OnPaper(ink: Color, paper: Color = Color.Transparent, dark: Boolean = false, content: @Composable () -> Unit) {
    val c = LocalBaude.current
    val accent = (LocalSkin.current?.accent ?: Color(0xFFA3141C)).let { if (paper.alpha > 0f) readable(it, paper, ink) else it }
    val field = ink.copy(alpha = 0.06f)
    CompositionLocalProvider(LocalBaude provides c.copy(fg = ink, rule = ink.copy(alpha = 0.18f), card = field,
        raised = ink.copy(alpha = 0.07f), accent = accent, inside = paper, frame = paper, window = paper,
        dark = dark), LocalPaperField provides field, content = content)
}

/** fg (a link's, the accent) as it reads on bg (a card's paper): itself if it's ratio:1 against it (WCAG's for text),
 * else moved toward ink (the paper's text colour) only as far as that takes (the desktop's). */
fun readable(fg: Color, bg: Color, ink: Color, ratio: Float = 4.5f): Color {
    val lb = bg.luminance()
    for (step in 0..10) {
        val c = androidx.compose.ui.graphics.lerp(fg.copy(alpha = 1f), ink.copy(alpha = 1f), step / 10f)
        val lc = c.luminance()
        if ((maxOf(lc, lb) + 0.05f) / (minOf(lc, lb) + 0.05f) >= ratio) return c
    }
    return ink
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
    bot -> botLook(id) ?: cards.optString("bot", "greeting")
    kids >= 3 -> cards.optString("big", "letter")
    kids > 0 -> cards.optString("group", "postcard")
    else -> Skin.pick(id, leafCards)
}

/** A Bot's own card: its paper, trim and ornament, one of [BOT_LOOKS] picked by its id, so it keeps
 * them and has them in every app; as a kind, "bot:paper:trim:ornament". None where the skin's Bots are on a blob. */
val BOT_LOOKS: List<List<String>> = listOf("bauble", "holly", "star", "none").flatMap { orn ->
    listOf("rule", "ribbon", "stamp").flatMap { trim -> listOf("greeting", "evergreen", "postcard", "kraft").map { listOf(it, trim, orn) } }
}

fun Skin.botLook(id: String): String? =
    if (cards.optString("bot", "greeting") == "blob") null else "bot:" + Skin.pick(id, BOT_LOOKS).joinToString(":")

/** One piece of a card (the rows of one card are pieces sharing its edges): top rounds its top corners and carries
 * the stamp (a postcard's) or the hole (a tag's); bottom rounds its bottom and casts its shadow. */
fun Modifier.cardPiece(skin: Skin, kind: String, top: Boolean, bottom: Boolean, seed: Int = 0, tint: Int = seed, plain: Boolean = false): Modifier {
    if (kind == "blob") return this.coversScene().liquid(skin, top = top, bottom = bottom, seed = seed, tint = tint)
    if (kind.startsWith("bot:")) return botPiece(skin, kind.split(":"), top, bottom)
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
        if (!plain) when (kind) {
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

/** A Bot's own card's piece (botLook): its paper, plain, then its trim and, on its top piece, its ornament, gold on
 * the dark papers and the stamp's red on the light. */
private fun Modifier.botPiece(skin: Skin, look: List<String>, top: Boolean, bottom: Boolean): Modifier {
    val (paper, trim, orn) = Triple(look[1], look[2], look[3])
    val red = skin.c(skin.postcard.o, "stamp", Color(0xFFC8261D))
    val tone = if (paper == "greeting" || paper == "evergreen") skin.gold else red
    val stampInk = skin.c(skin.postcard.o, "stampInk", Color(0xFFFFE9B0))
    val divider = skin.c(skin.postcard.o, "divider", Color(0x473C1E5A))
    return cardPiece(skin, paper, top, bottom, plain = true).drawBehind {
        val w = size.width; val h = size.height
        when (trim) {
            "rule" -> {
                val i = 4.dp.toPx(); val sw = 1.dp.toPx(); val gold = skin.gold.copy(alpha = 0.85f)
                drawLine(gold, Offset(i, if (top) i else 0f), Offset(i, if (bottom) h - i else h), sw)
                drawLine(gold, Offset(w - i, if (top) i else 0f), Offset(w - i, if (bottom) h - i else h), sw)
                if (top) drawLine(gold, Offset(i, i), Offset(w - i, i), sw)
                if (bottom) drawLine(gold, Offset(i, h - i), Offset(w - i, h - i), sw)
            }
            "ribbon" -> {
                val x = w - 22.dp.toPx(); val bw = 9.dp.toPx()
                drawRect(Color(0x40000000), Offset(x - 1, 0f), Size(bw + 2, h))
                drawRect(tone, Offset(x, 0f), Size(bw, h))
                if (top) { // (a bow: two loops, two tails, a knot)
                    val c = Offset(x + bw / 2, 9.dp.toPx())
                    val dk = Color(tone.red * 0.7f, tone.green * 0.7f, tone.blue * 0.7f)
                    for (side in listOf(-1f, 1f)) {
                        val loop = Path().apply {
                            moveTo(c.x, c.y)
                            cubicTo(c.x + side * 6.dp.toPx(), c.y - 9.dp.toPx(), c.x + side * 17.dp.toPx(), c.y - 8.dp.toPx(), c.x + side * 15.dp.toPx(), c.y)
                            cubicTo(c.x + side * 14.dp.toPx(), c.y + 6.dp.toPx(), c.x + side * 6.dp.toPx(), c.y + 5.dp.toPx(), c.x, c.y)
                        }
                        drawPath(loop, tone)
                        drawPath(loop, dk, style = Stroke(0.8.dp.toPx()))
                        drawPath(Path().apply { moveTo(c.x, c.y + 1.dp.toPx()); lineTo(c.x + side * 7.dp.toPx(), c.y + 16.dp.toPx())
                            lineTo(c.x + side * 3.dp.toPx(), c.y + 14.dp.toPx()); lineTo(c.x + side * 1.dp.toPx(), c.y + 16.dp.toPx()); close() }, tone)
                    }
                    drawCircle(dk, 3.2.dp.toPx(), c)
                }
            }
            "stamp" -> {
                val pad = 8.dp.toPx(); val sw = 24.dp.toPx(); val sh = sw * 1.18f; val x0 = w - pad - sw
                drawLine(divider, Offset(x0 - 10.dp.toPx(), if (top) pad else 0f), Offset(x0 - 10.dp.toPx(), if (bottom) h - pad else h), 1.dp.toPx())
                if (top) {
                    val at = Offset(x0, pad)
                    drawRect(Color.White.copy(alpha = 0.9f), at - Offset(3.dp.toPx(), 3.dp.toPx()), Size(sw + 6.dp.toPx(), sh + 6.dp.toPx()))
                    drawRect(red, at, Size(sw, sh))
                    star(Offset(at.x + sw / 2, at.y + sh / 2), sw * 0.26f, stampInk)
                }
            }
        }
        if (top) {
            val x = w - 54.dp.toPx()
            when (orn) {
                "bauble" -> {
                    drawLine(skin.gold, Offset(x, 0f), Offset(x, 10.dp.toPx()), 0.8.dp.toPx())
                    drawRect(skin.gold, Offset(x - 2.5.dp.toPx(), 9.dp.toPx()), Size(5.dp.toPx(), 3.5.dp.toPx()))
                    val c = Offset(x, 21.5.dp.toPx())
                    drawCircle(Brush.radialGradient(listOf(androidx.compose.ui.graphics.lerp(tone, Color.White, 0.45f),
                        Color(tone.red * 0.6f, tone.green * 0.6f, tone.blue * 0.6f)),
                        c - Offset(2.5.dp.toPx(), 4.5.dp.toPx()), 10.dp.toPx()), 8.dp.toPx(), c)
                }
                "holly" -> {
                    val leaf = Color(0xFF1F6B38)
                    for ((dx, turn) in listOf(-4f to -28f, 4f to 28f)) rotate(turn, Offset(x + dx.dp.toPx(), 12.dp.toPx())) {
                        drawOval(leaf, Offset(x + dx.dp.toPx() - 7.dp.toPx(), 9.dp.toPx()), Size(14.dp.toPx(), 6.dp.toPx()))
                    }
                    for ((bx, by) in listOf(-1.5f to 15f, 1.5f to 15f, 0f to 17.5f)) {
                        drawCircle(tone, 2.4.dp.toPx(), Offset(x + bx.dp.toPx(), by.dp.toPx()))
                        drawCircle(Color.White.copy(alpha = 0.6f), 0.7.dp.toPx(), Offset(x + (bx - 0.8f).dp.toPx(), (by - 0.8f).dp.toPx()))
                    }
                }
                "star" -> star(Offset(x, 14.dp.toPx()), 9.5.dp.toPx(), tone)
            }
        }
    }
}

/** The ink and paper of a card's kind, for what's drawn on it (OnPaper). */
fun Skin.paperOf(kind: String): Skin.Paper = if (kind.startsWith("bot:")) paperOf(kind.split(":")[1]) else when (kind) {
    "kraft", "tag" -> kraft
    "evergreen" -> evergreen
    "greeting" -> greeting
    "blob" -> blobPaper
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

/** A full-screen pane's ground over a theme's scene (skin.pane): frosted glass, the scene blurred under it, tinted with
 * inside (the theme's own); nothing if the skin leaves its panes clear. */
fun Modifier.paneGround(skin: Skin, inside: Color): Modifier =
    if (skin.pane <= 0f) this else this.sceneGlass().background(inside.copy(alpha = skin.pane))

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


// ---------------------------------------------------------------------------------------------- liquid glass --

/** The skin's clock (seconds), for what of it moves: a blob's wobble, an orb's bob. It ticks at 30 fps only while a
 * screen over the scene is shown, the app's in front, the skin has something that moves and the phone allows motion
 * (no Battery Saver, animations on); otherwise it stands still, and nothing's drawn again for it. Read in a draw
 * lambda (or graphicsLayer), so a tick redraws, never recomposes. */
object SkinClock {
    val t = androidx.compose.runtime.mutableFloatStateOf(0f)
}

/** SkinClock's ticking, put once where the skin's provided. */
@Composable
fun SkinTicker(skin: Skin?) {
    if (skin == null || !skin.animated) return
    val shown = ThemeScene.shot.value != null
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    val resumed = owner.lifecycle.currentStateAsState().value.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)
    val ctx = androidx.compose.ui.platform.LocalContext.current
    if (!shown || !resumed) return
    androidx.compose.runtime.LaunchedEffect(skin) {
        val pm = ctx.getSystemService(android.content.Context.POWER_SERVICE) as android.os.PowerManager
        var last = 0L
        var stillChecked = 0L
        var still = false
        while (true) {
            androidx.compose.runtime.withFrameNanos { now ->
                if (now - stillChecked > 1_000_000_000L) { // (Battery Saver or animations off: still)
                    stillChecked = now
                    still = motionStill(ctx, pm)
                }
                if (!still && now - last >= 33_000_000L) { if (last != 0L) SkinClock.t.floatValue += ((now - last) / 1e9f).coerceAtMost(0.1f); last = now }
                if (still) last = 0L
            }
            if (still) kotlinx.coroutines.delay(500)
        }
    }
}

/** Whether the phone wants things still: Battery Saver on, or Remove animations (animator duration scale 0). */
fun motionStill(ctx: android.content.Context, pm: android.os.PowerManager? = null): Boolean =
    (pm ?: ctx.getSystemService(android.content.Context.POWER_SERVICE) as android.os.PowerManager).isPowerSaveMode ||
        android.provider.Settings.Global.getFloat(ctx.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f

/** A turn at work drawn as the skin's working picture, side tall: turned once a period ("spin") and/or breathing
 * ("pulse": opacity 1 to 0.55, size 1 to 0.88 and back, once a period), on its own clock while it's drawn (a frame
 * clock: none while the app's behind); still, upright and whole while the phone wants things still (motionStill,
 * looked at again each second). Its time is read in its layer, so a frame redraws it and never recomposes. */
@Composable
fun WorkingPicture(w: Skin.Working, side: Dp, modifier: Modifier = Modifier, label: String? = null) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val t = androidx.compose.runtime.remember { androidx.compose.runtime.mutableFloatStateOf(0f) }
    if (w.spin || w.pulse) androidx.compose.runtime.LaunchedEffect(w) {
        val pm = ctx.getSystemService(android.content.Context.POWER_SERVICE) as android.os.PowerManager
        var last = 0L
        var stillChecked = 0L
        var still = motionStill(ctx, pm)
        while (true) {
            androidx.compose.runtime.withFrameNanos { now ->
                if (now - stillChecked > 1_000_000_000L) { stillChecked = now; still = motionStill(ctx, pm) }
                if (still) { t.floatValue = 0f; last = 0L }
                else { if (last != 0L) t.floatValue = (t.floatValue + ((now - last) / 1e9f).coerceAtMost(0.1f)) % w.period; last = now }
            }
            if (still) kotlinx.coroutines.delay(500)
        }
    }
    Image(w.picture, label, modifier.size(side).graphicsLayer {
        val phase = t.floatValue / w.period // (0 to 1 through a period)
        if (w.spin) rotationZ = phase * 360f
        if (w.pulse) {
            val k = (1f - cos(phase * 2f * PI.toFloat())) / 2f // (0 at the period's ends, 1 at its middle)
            alpha = 1f - 0.45f * k
            scaleX = 1f - 0.12f * k; scaleY = scaleX
        }
    })
}

/** The words an empty chat greets you with at hour (0 to 23; chat_greeting's): before noon, before six in the
 * evening, after. */
fun greetingFor(hour: Int): String = when {
    hour < 12 -> Wording.ChatGreeting.morning
    hour < 18 -> Wording.ChatGreeting.afternoon
    else -> Wording.ChatGreeting.evening
}

/** An empty chat's greeting (Skin.greets): the hour's words in the heading font (the app's if the skin has none) at
 * its size, its picture before them at their height, in the theme's text colour; on one line, made smaller (never
 * bigger) to fit across a narrow screen. */
@Composable
fun ChatGreeting(skin: Skin, g: Skin.Greeting, modifier: Modifier = Modifier) {
    val c = LocalBaude.current
    val hour = androidx.compose.runtime.remember { java.util.Calendar.getInstance().get(java.util.Calendar.HOUR_OF_DAY) }
    val words = greetingFor(hour)
    val style = TextStyle(fontSize = g.size.sp, fontFamily = skin.heading ?: skin.ui,
        fontWeight = androidx.compose.ui.text.font.FontWeight(skin.headingWeight))
    val measurer = androidx.compose.ui.text.rememberTextMeasurer()
    val density = androidx.compose.ui.platform.LocalDensity.current
    androidx.compose.foundation.layout.BoxWithConstraints(modifier) {
        // (the words' width and the picture's, with the gap between: 1.3 of the size beside the words)
        val wide = measurer.measure(words, style).size.width + with(density) { g.size.sp.toPx() } * (if (g.picture != null) 1.3f else 0f)
        val k = if (constraints.hasBoundedWidth && wide > 0) minOf(1f, constraints.maxWidth / wide) else 1f
        val size = (g.size * k).sp
        val tall = with(density) { size.toDp() }
        androidx.compose.foundation.layout.Row(verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(tall * 0.3f)) {
            g.picture?.let { Image(it, null, Modifier.size(tall)) }
            androidx.compose.material3.Text(words, color = c.fg, maxLines = 1, softWrap = false,
                style = style.copy(fontSize = size, lineHeight = size * 1.15f))
        }
    }
}

/** A rounded rect (radius r) whose outline wobbles by up to amp along its normal, slowly with time t: liquid. Only the
 * edges it has wobble: a piece without its top (or bottom) has a straight cut there, its sides straight past its corners
 * so pieces stacked into one card meet. */
internal fun liquidPath(w: Float, h: Float, r0: Float, amp: Float, t: Float, seed: Int, top: Boolean, bottom: Boolean): Path {
    val path = Path()
    val r = minOf(r0, w / 2, h / 2)
    val ph = (Math.floorMod(seed, 997)) / 997f * 6.2831f
    fun wob(u: Float) = amp * (0.6f * sin(u * 6.2831f * 3 + t * 0.9f + ph) + 0.4f * sin(u * 6.2831f * 5 - t * 0.63f + ph * 2.1f))
    val pts = ArrayList<Offset>(96)
    fun add(x: Float, y: Float, nx: Float, ny: Float, u: Float, k: Float) { val o = wob(u) * k; pts += Offset(x + nx * o, y + ny * o) }
    val n = 14 // (points along each edge and each corner)
    // top edge, left to right, then the top right corner
    if (top) {
        for (i in 0..n) { val f = i / n.toFloat(); add(r + (w - 2 * r) * f, 0f, 0f, -1f, f * 0.25f, 1f) }
        for (i in 1..n) { val a = (i / n.toFloat()) * (PI.toFloat() / 2); add(w - r + r * sin(a), r - r * cos(a), sin(a), -cos(a), 0.25f + i / n.toFloat() * 0.05f, 1f) }
    } else { pts += Offset(0f, 0f); pts += Offset(w, 0f) }
    // right side
    if (bottom) {
        add(w, h - r, 1f, 0f, 0.5f, 0f)
        for (i in 1..n) { val a = (i / n.toFloat()) * (PI.toFloat() / 2); add(w - r + r * cos(a), h - r + r * sin(a), cos(a), sin(a), 0.5f + i / n.toFloat() * 0.05f, 1f) }
        for (i in 1..n) { val f = i / n.toFloat(); add(w - r - (w - 2 * r) * f, h, 0f, 1f, 0.55f + f * 0.25f, 1f) }
        for (i in 1..n) { val a = (i / n.toFloat()) * (PI.toFloat() / 2); add(r - r * sin(a), h - r + r * cos(a), -sin(a), cos(a), 0.8f + i / n.toFloat() * 0.05f, 1f) }
    } else { pts += Offset(w, h); pts += Offset(0f, h) }
    if (top) for (i in 0 until n) { val a = (i / n.toFloat()) * (PI.toFloat() / 2); add(r - r * cos(a), r - r * sin(a), -cos(a), -sin(a), 0.95f + i / n.toFloat() * 0.05f, 1f) }
    path.moveTo(pts[0].x, pts[0].y)
    for (i in 1 until pts.size) path.lineTo(pts[i].x, pts[i].y)
    path.close()
    return path
}

/** Liquid glass behind what's in it (skin.json's `blob`): see-through `fill` (top to bottom), its tint one of `tints`
 * picked by tint (Skin.tintOf; else by seed, or none), a soft `shadow` under it, a gloss over its top (`gloss`), a bright `rim` (strong at the
 * top) and a spark of light at its top left, its outline wobbling by `wobble` dp (with SkinClock). top/bottom: which
 * ends of a card this piece has; seed: its wobble's phase. */
fun Modifier.liquid(skin: Skin, radius: Dp? = null, top: Boolean = true, bottom: Boolean = true, seed: Int = 0,
                    fillKey: String = "fill", tint: Int = seed): Modifier {
    val b = skin.blob
    val fills = b.optJSONArray(fillKey)?.let { a -> (0 until a.length()).map { Skin.color(a.optString(it), Color(0xB8FFFFFF)) } }
        ?.takeIf { it.isNotEmpty() } ?: listOf(Color(0xC8FFFFFF), Color(0xA0E6F6FF))
    val tints = b.optJSONArray("tints")?.let { a -> (0 until a.length()).map { Skin.color(a.optString(it), Color.Transparent) } }.orEmpty()
    val tinted = tints.takeIf { it.isNotEmpty() }?.let { it[Math.floorMod(tint, it.size)] }
    val shadow = skin.c(b, "shadow", Color(0x33104A8C))
    val rim = skin.c(b, "rim", Color(0xE6FFFFFF))
    val gloss = skin.c(b, "gloss", Color(0x8CFFFFFF))
    val wobble = b.optDouble("wobble", 0.0).toFloat()
    val rad = radius ?: b.optDouble("radius", 20.0).dp
    return this.drawBehind {
        val t = if (wobble > 0f) SkinClock.t.floatValue else 0f
        val r = rad.toPx()
        val amp = wobble.dp.toPx()
        val body = liquidPath(size.width, size.height, r, amp, t, seed, top, bottom)
        if (bottom) {
            translate(0f, 4.dp.toPx()) { drawPath(body, shadow.copy(alpha = shadow.alpha * 0.5f)) }
            translate(0f, 2.dp.toPx()) { drawPath(body, shadow) }
        }
        drawPath(body, Brush.verticalGradient(fills))
        if (tinted != null) drawPath(body, Brush.verticalGradient(listOf(tinted.copy(alpha = tinted.alpha * 0.5f), tinted)))
        clipPath(body) {
            if (top) { // (the gloss: a bright band over its top, fading down)
                val gh = minOf(size.height * 0.5f, 30.dp.toPx())
                drawRoundRect(Brush.verticalGradient(listOf(gloss, gloss.copy(alpha = 0f)), 0f, gh),
                    Offset(3.dp.toPx(), 2.dp.toPx()), Size(size.width - 6.dp.toPx(), gh), CornerRadius(maxOf(r - 3.dp.toPx(), 0f)))
                drawOval(Brush.radialGradient(listOf(Color.White.copy(alpha = 0.85f), Color.Transparent),
                    Offset(r + 26.dp.toPx(), 5.dp.toPx()), 34.dp.toPx()), Offset(r * 0.5f, 1.dp.toPx()), Size(64.dp.toPx(), 9.dp.toPx()))
            }
            if (bottom) // (light gathered at its bottom edge, as in a drop of water)
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, Color.White.copy(alpha = 0.28f)), size.height - 14.dp.toPx(), size.height),
                    Offset(0f, size.height - 14.dp.toPx()), Size(size.width, 14.dp.toPx()))
        }
        drawPath(body, Brush.verticalGradient(listOf(rim, rim.copy(alpha = rim.alpha * 0.35f))), style = Stroke(1.dp.toPx()))
    }
}

/** A panel over the scene for a surface (skin.json's surfaces[role]): liquid glass if it's "blob", else the dark glass. */
fun Modifier.panel(skin: Skin, role: String, radius: Dp? = null, seed: Int = 0): Modifier =
    if (skin.look(role) == "blob") this.coversScene().liquid(skin, radius, seed = seed) else this.glass(skin, radius)

/** What's on a panel over the scene (Modifier.panel's, for a surface) drawn in its ink: liquid glass's (blob's paper's),
 * else the dark glass's (the skin's own ink, light), whichever scheme the app's in; without a skin, as it is. */
@Composable
fun OnPanel(skin: Skin?, role: String, content: @Composable () -> Unit) {
    if (skin == null) return content()
    if (skin.look(role) == "blob") OnPaper(skin.blobPaper.ink, content = content)
    else OnPaper(skin.ink, dark = true, content = content)
}

// ------------------------------------------------------------------------------------------------------ orbs --

/** A glossy orb (skin.json's `orbs`): a body lit from inside low down (`colors`, rim to middle; `idle` for a page not
 * shown), a soft shadow under it, the icon in it (white, `icon`), a gloss over its top half and a rim. A picture of
 * the skin's (`pictures`, by i) stands in for the body if it has one. */
@Composable
fun Orb(skin: Skin, i: Int, on: Boolean, icon: androidx.compose.ui.graphics.vector.ImageVector?, modifier: Modifier = Modifier) {
    val o = skin.orbs
    fun list(key: String, fallback: List<Color>) = o.optJSONArray(key)?.let { a -> (0 until a.length()).map { Skin.color(a.optString(it), Color.Gray) } }
        ?.takeIf { it.size >= 2 } ?: fallback
    val body = if (on) list("colors", listOf(Color(0xFF0B4FC4), Color(0xFF2E9BF0), Color(0xFF8FE6FF)))
        else list("idle", listOf(Color(0xFF3E83C9), Color(0xFF7DBDEB), Color(0xFFD2F0FF)))
    val iconInk = skin.c(o, "icon", Color.White)
    val glow = skin.c(o, "shadow", Color(0x55003C8C))
    val pic = skin.orbPictures.takeIf { it.isNotEmpty() }?.let { it[Math.floorMod(i, it.size)] }
    val painter = icon?.let { androidx.compose.ui.graphics.vector.rememberVectorPainter(it) }
    androidx.compose.foundation.Canvas(modifier) {
        val d = size.minDimension
        val c = Offset(size.width / 2, size.height / 2)
        val r = d / 2 * 0.9f
        drawOval(Brush.radialGradient(listOf(glow, Color.Transparent), Offset(c.x, c.y + r * 0.98f), r), Offset(c.x - r, c.y + r * 0.7f), Size(2 * r, r * 0.55f))
        if (pic != null) drawImage(pic, dstOffset = androidx.compose.ui.unit.IntOffset((c.x - r).toInt(), (c.y - r).toInt()),
            dstSize = androidx.compose.ui.unit.IntSize((2 * r).toInt(), (2 * r).toInt()))
        else {
            drawCircle(Brush.radialGradient(body.reversed(), Offset(c.x, c.y + r * 0.45f), r * 1.5f), r, c)
            drawCircle(Brush.radialGradient(listOf(body.last().copy(alpha = 0.9f), Color.Transparent), Offset(c.x, c.y + r * 0.8f), r * 0.7f), r, c)
        }
        if (painter != null) {
            val s = r * 1.0f
            translate(c.x - s / 2, c.y - s / 2 + r * 0.04f) {
                translate(0f, r * 0.05f) { with(painter) { draw(Size(s, s), alpha = 0.35f, colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(body.first())) } }
                with(painter) { draw(Size(s, s), colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(iconInk)) }
            }
        }
        // (the gloss over its top half, and its rim)
        drawOval(Brush.verticalGradient(listOf(Color.White.copy(alpha = 0.9f), Color.White.copy(alpha = 0.08f)), c.y - r * 0.94f, c.y - r * 0.05f),
            Offset(c.x - r * 0.66f, c.y - r * 0.94f), Size(r * 1.32f, r * 0.86f))
        drawCircle(Color.White.copy(alpha = 0.55f), r, c, style = Stroke(1.dp.toPx()))
    }
}
