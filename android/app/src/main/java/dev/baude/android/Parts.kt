package dev.baude.android

import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.AbsoluteAlignment
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextDirection
import android.text.TextDirectionHeuristics
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.composed
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.sqrt

/** Someone's or a Bot's picture, or their initials on libadwaita's gradient for their name (as AdwAvatar draws one),
 * set into the page under .picture-shade. */
@Composable
fun Avatar(name: String, picture: ImageBitmap?, size: Dp = Gap.avatar, color: Color? = null) { // (color: an operator's own)
    if (picture != null) {
        Image(picture, null, Modifier.size(size).clip(CircleShape).pictureShade(), contentScale = ContentScale.Crop)
        return
    }
    val (top, bottom, fg) = color?.let { Triple(it, it, if (it.luminance() > 0.45f) Color.Black.copy(alpha = 0.8f) else Color.White) }
        ?: avatarColors(name)
    Box(
        Modifier.size(size).clip(CircleShape).background(Brush.verticalGradient(listOf(top, bottom))).pictureShade(),
        contentAlignment = Alignment.Center,
    ) {
        // (centred in its circle at any size: sized by the circle, not the reader's font scale; its line box the
        // letters' own height, no font padding over or under them, as AdwAvatar centres its initials)
        val said = initials(name)
        val two = said.length > 1  // (two letters a little smaller: clear of the circle's edge)
        val px = with(androidx.compose.ui.platform.LocalDensity.current) { (size * if (two) 0.36f else 0.4f).toSp() }
        Text(said, color = fg, maxLines = 1, softWrap = false, style = androidx.compose.ui.text.TextStyle(
            fontFamily = Type.body.fontFamily, fontWeight = FontWeight.Bold, fontSize = px, lineHeight = px,
            platformStyle = androidx.compose.ui.text.PlatformTextStyle(includeFontPadding = false),
            lineHeightStyle = androidx.compose.ui.text.style.LineHeightStyle(
                androidx.compose.ui.text.style.LineHeightStyle.Alignment.Center,
                androidx.compose.ui.text.style.LineHeightStyle.Trim.Both)))
    }
}

/** .picture-shade over a round picture: CSS's three inset shadows (Tokens.PictureShade), each a radial gradient that
 * fades as a Gaussian blur does (sigma half the blur) from the edge of its circle, moved down by its offset. */
private fun Modifier.pictureShade() = drawWithContent {
    drawContent()
    val s = Tokens.PictureShade
    val r = size.minDimension / 2
    fun inset(dy: Float, blur: Float, colour: Color) {
        val sigma = (blur / 2).coerceAtLeast(0.01f)
        val reach = r + abs(dy) + 1f // (as far as the picture's farthest point from the moved circle's middle)
        val from = (r - 3 * sigma).coerceAtLeast(0f)
        val stops = (0..12).map { i ->
            val at = from + (reach - from) * i / 12
            at / reach to colour.copy(alpha = colour.alpha * gaussTail((r - at) / sigma))
        }
        val all = (if (from > 0f) listOf(0f to Color.Transparent) else emptyList()) + stops
        drawCircle(Brush.radialGradient(*all.toTypedArray(), center = center + Offset(0f, dy), radius = reach), r)
    }
    inset(0f, s.blur.toPx(), s.blurColor)
    inset(s.topY.toPx(), s.topBlur.toPx(), s.topColor)
    val w = s.ring.toPx()
    drawCircle(s.ringColor, r - w / 2, style = Stroke(w))
}

/** How much of a unit Gaussian lies beyond x (1 - its CDF): Abramowitz and Stegun's 7.1.26 for erf. */
private fun gaussTail(x: Float): Float {
    val z = abs(x) / sqrt(2f)
    val t = 1f / (1f + 0.3275911f * z)
    val erf = 1f - (((((1.061405429f * t - 1.453152027f) * t) + 1.421413741f) * t - 0.284496736f) * t + 0.254829592f) * t * exp(-z * z)
    return if (x >= 0) (1f - erf) / 2 else (1f + erf) / 2
}

/** How far in from the cut a line's fade begins (the desktop's CUT_FADE). */
private val CUT_FADE = 28.dp

/** Text on one line, never "…": too long for its place, it's cut and fades out there, whatever's behind it showing
 * through (the desktop's fade_text); right-to-left text from the right, cut and faded at its left. */
@Composable
internal fun FadedLine(text: AnnotatedString, style: TextStyle, color: Color, modifier: Modifier = Modifier) {
    val rtl = remember(text) { TextDirectionHeuristics.FIRSTSTRONG_LTR.isRtl(text, 0, text.length) }
    val line = remember(text) { AnnotatedString(text.text.replace('\n', ' '), text.spanStyles, text.paragraphStyles) }
    var wide by remember { mutableIntStateOf(0) }
    Box(modifier.clipToBounds()
        .graphicsLayer { if (wide > size.width) compositingStrategy = CompositingStrategy.Offscreen }
        .drawWithContent {
            drawContent()
            if (wide > size.width) {
                val w = CUT_FADE.toPx().coerceAtMost(size.width / 3)
                val (from, to) = if (rtl) w to 0f else size.width - w to size.width
                drawRect(Brush.horizontalGradient(listOf(Color.Black, Color.Transparent), startX = from, endX = to),
                    topLeft = Offset(minOf(from, to), 0f), size = Size(w, size.height), blendMode = BlendMode.DstIn)
            }
        }) {
        Text(line, style = style.copy(textDirection = if (rtl) TextDirection.Rtl else TextDirection.Ltr), color = color, maxLines = 1, softWrap = false, onTextLayout = { wide = it.size.width },
            modifier = Modifier.fillMaxWidth()
                .wrapContentWidth(if (rtl) AbsoluteAlignment.Right else AbsoluteAlignment.Left, unbounded = true))
    }
}

/** A chat's state, as Baude's StatusDot: working (grey, pulsing), waiting (asking: yellow), done (blue: where it's
 * said, a run's Started); nothing between turns. muted: still, in the muted ink (its subscription's disabled). */
@Composable
fun StatusDot(state: String, asking: Boolean, muted: Boolean = false) {
    val c = LocalBaude.current
    val colour = when {
        asking || state == "waiting" -> Tokens.Status.waiting
        state == "working" -> c.fg.copy(alpha = 0.55f)
        state == "done" -> Tokens.Status.done
        else -> return
    }.let { if (muted) c.dim else it }
    val pulse by rememberInfiniteTransition(label = "dot").animateFloat(
        1f, if (state == "working" && !asking && !muted) 0.35f else 1f,
        infiniteRepeatable(tween(Tokens.Motion.pulseMs), RepeatMode.Reverse), label = "pulse",
    )
    Box(Modifier.size(Gap.dot).alpha(pulse).clip(CircleShape).background(colour))
}

/** A bar as Adw.HeaderBar is: 46 tall, the frame's colour, its title in the middle (at the start: left, as the app's
 * own name on its home screen is, with no window's buttons beside it). */
@Composable
fun Bar(title: String, start: (@Composable RowScope.() -> Unit)? = null, end: (@Composable RowScope.() -> Unit)? = null,
        subtitle: String? = null, lead: (@Composable () -> Unit)? = null, left: Boolean = false) {
    // (with two panes: any screen's bar at the screen's top, the pane touched last's (PaneTop); over a theme's
    // scene: its buttons in the header's ink, as its title)
    val over = LocalOverScene.current // (its screen's: read here, not where the header's drawn)
    val skin = LocalSkin.current
    PaneTop {
        if (over) OnScene(skin) { BarIn(title, start, end, subtitle, lead, left) }
        else BarIn(title, start, end, subtitle, lead, left)
    }
}

@Composable
private fun BarIn(title: String, start: (@Composable RowScope.() -> Unit)?, end: (@Composable RowScope.() -> Unit)?,
                  subtitle: String?, lead: (@Composable () -> Unit)?, left: Boolean) {
    val c = LocalBaude.current
    val over = LocalOverScene.current // (over a theme's scene: see-through, its title the skin's, white)
    val skin = LocalSkin.current
    val shade = Modifier.overScene(skin.takeIf { over }) // (its buttons with the title's shadow)
    val bar = Modifier.fillMaxWidth().background(if (over) androidx.compose.ui.graphics.Color.Transparent else c.frame)
        .statusBarsPadding().height(Gap.bar).padding(horizontal = 6.dp)
    val titleStyle = if (over) Type.title.skinned(skin, 1.5f).overScene(skin) else Type.title
    if (lead == null && !left) { // (in the middle of the bar, as Adw.HeaderBar's; an end too wide for that: pushed
                                 // aside, between the two ends)
        androidx.compose.ui.layout.Layout({
            Row(shade, verticalAlignment = Alignment.CenterVertically) { if (start != null) start() }
            Column(Modifier.padding(horizontal = 6.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(title, style = titleStyle, color = if (over) titleStyle.color else c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (subtitle != null) Text(subtitle, style = Type.caption, color = c.dim, maxLines = 1,
                    overflow = TextOverflow.Ellipsis)
            }
            Row(shade, verticalAlignment = Alignment.CenterVertically) { if (end != null) end() }
        }, bar) { (s, m, e), k ->
            val loose = k.copy(minWidth = 0, minHeight = 0)
            val sp = s.measure(loose)
            val ep = e.measure(loose)
            val mp = m.measure(loose.copy(maxWidth = (k.maxWidth - sp.width - ep.width).coerceAtLeast(0)))
            val x = ((k.maxWidth - mp.width) / 2).coerceAtMost(k.maxWidth - ep.width - mp.width).coerceAtLeast(sp.width)
            layout(k.maxWidth, k.maxHeight) {
                sp.place(0, (k.maxHeight - sp.height) / 2)
                mp.place(x, (k.maxHeight - mp.height) / 2)
                ep.place(k.maxWidth - ep.width, (k.maxHeight - ep.height) / 2)
            }
        }
        return
    }
    Row(bar, verticalAlignment = Alignment.CenterVertically) {
        if (start != null) Row(shade, verticalAlignment = Alignment.CenterVertically) { start() }
        Row(Modifier.weight(1f).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = if (lead == null && !left) Arrangement.Center else Arrangement.Start) {
            if (lead != null) {
                lead()
                Spacer(Modifier.width(Tokens.Gap.avatarGap))
            }
            Column(horizontalAlignment = if (lead == null && !left) Alignment.CenterHorizontally else Alignment.Start) {
                Text(title, style = titleStyle, color = if (over) titleStyle.color else c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (subtitle != null) Text(subtitle, style = Type.caption, color = c.dim, maxLines = 1,
                    overflow = TextOverflow.Ellipsis)
            }
        }
        if (end != null) Row(shade, verticalAlignment = Alignment.CenterVertically) { end() }
    }
}

/** A flat button as libadwaita's in a bar: an icon, 34 square (side: the box you write in's are smaller), rounded. */
@Composable
fun IconButton(icon: ImageVector, label: String, enabled: Boolean = true, tint: androidx.compose.ui.graphics.Color? = null,
               background: androidx.compose.ui.graphics.Color? = null, tip: String? = null,
               side: androidx.compose.ui.unit.Dp = Gap.barButton, hover: androidx.compose.ui.graphics.Color? = null,
               onClick: () -> Unit) {
    val c = LocalBaude.current
    // (hover: its ground while a pointer's over it, a skin's Send's)
    val pointer = androidx.compose.runtime.remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
    val over = hover != null && enabled && pointer.collectIsHoveredAsState().value
    val ground = if (over) hover else background
    Box(
        Modifier.size(side).clip(RoundedCornerShape(Gap.controlRadius))
            .then(if (hover != null) Modifier.hoverable(pointer) else Modifier)
            .then(if (ground != null) Modifier.background(ground) else Modifier)
            .then(if (tip != null) Modifier.tip(tip) { if (enabled) onClick.tapping(label, tip)() } else Modifier.clickable(enabled = enabled, onClick = onClick.tapping(label))),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, label, tint = (tint ?: c.fg).copy(alpha = if (enabled) 1f else 0.4f), modifier = Modifier.size(16.dp.icon))
    }
}

/** A grey line across the top, as the Memory page's can't-connect banner is. */
@Composable
fun GreyBanner(text: String, onClick: (() -> Unit)? = null) {
    val c = LocalBaude.current
    Text(
        text, style = Type.caption, color = c.fg.copy(alpha = c.fg.alpha * 0.75f),
        modifier = Modifier.fillMaxWidth().background(c.fg.copy(alpha = 0.08f))
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(horizontal = 12.dp, vertical = 8.dp),
    )
}

/** A skin's buttons.primary as (fill, ink) over the theme's colours c: "ink", the theme's text colour with the
 * window's for its words; else its own, the accent's where it gives none (Button's, an Inbox ask's primary). */
fun Skin.Button.colours(c: BaudeColors): Pair<Color, Color> =
    if (themeInk) c.fg to (c.window.copy(alpha = 1f).takeIf { c.window.alpha > 0f } ?: c.inside.copy(alpha = 1f))
    else (fill ?: c.accentBg) to (ink ?: c.accentFg)

/** A button as libadwaita's pill-less ones: suggested (the accent; a skin's buttons.primary: the theme's text colour
 * with the window's words, or its own fill, ink and hover), or plain (raised). */
@Composable
fun Button(label: String, suggested: Boolean = false, destructive: Boolean = false, enabled: Boolean = true,
           modifier: Modifier = Modifier, onClick: () -> Unit) {
    val c = LocalBaude.current
    val primary = LocalSkin.current?.primary?.takeIf { suggested }
    val pointer = androidx.compose.runtime.remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
    val over = primary?.hover != null && enabled && pointer.collectIsHoveredAsState().value
    val fill = when {
        !suggested -> c.fg.copy(alpha = 0.10f)
        primary == null -> c.accentBg
        over -> primary.hover!!
        else -> primary.colours(c).first
    }
    val ink = primary?.colours(c)?.second ?: c.accentFg
    Box(
        modifier.clip(RoundedCornerShape(Gap.controlRadius))
            .background(fill.let { if (enabled) it else it.copy(alpha = it.alpha * 0.4f) })
            .then(if (primary?.hover != null) Modifier.hoverable(pointer) else Modifier)
            .clickable(enabled = enabled, onClick = onClick.tapping(label)).padding(horizontal = 16.dp, vertical = 9.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, style = Type.bold, maxLines = 1, overflow = TextOverflow.Ellipsis, color = when {
            suggested -> ink
            destructive -> c.destructive
            else -> c.fg
        }.let { if (enabled) it else it.copy(alpha = it.alpha * 0.4f) })
    }
}

/** Set into the frame as Baude's inside is (.baude-inside): Gap.inside in from the frame's sides and
 * bottom, square, its 1px edge the rule, the inside's fill. */
fun Modifier.inside(c: BaudeColors): Modifier = composed {
    val g = LocalInsideGap.current
    padding(start = g, end = g, bottom = g)
        .border(1.dp, c.border, RoundedCornerShape(4.dp)).clip(RoundedCornerShape(4.dp)).background(c.inside).padding(1.dp)
}

/** The inside's margins from the frame: Gap.inside; none in a pane, whose frame (PaneFrame) lays the cards out. */
val LocalInsideGap = androidx.compose.runtime.staticCompositionLocalOf { Gap.inside }

/** A box with Baude's one edge (.tool-card's: a 1px rule, rounded 8). */
fun Modifier.card(c: BaudeColors): Modifier =
    this.border(1.dp, c.border, RoundedCornerShape(Gap.cardRadius)).padding(horizontal = Gap.cardH, vertical = Gap.cardV)

/** libadwaita's card (.card, list.boxed-list): card_bg_color rounded 12, and its shadows instead of an edge (a 1px ring
 * of RGB 0 0 6 at 3%, 0 1px 3px 1px at 7%, 0 2px 6px 2px at 3%; light and dark alike), drawn round it only, so a
 * dark card's see-through fill doesn't take them in. */
fun Modifier.adwCard(c: BaudeColors, radius: Dp = ThemeScene.skin.value?.cardRadius ?: 12.dp): Modifier = this.drawBehind {
    val r = radius.toPx()
    val card = androidx.compose.ui.graphics.Path().apply {
        addRoundRect(androidx.compose.ui.geometry.RoundRect(0f, 0f, size.width, size.height, r, r))
    }
    clipPath(card, androidx.compose.ui.graphics.ClipOp.Difference) {
        drawIntoCanvas { canvas ->
            for ((y, blur, spread, alpha) in ADW_CARD_SHADOWS) {
                val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
                    color = android.graphics.Color.argb((alpha * 255).toInt(), 0, 0, 6)
                    if (blur > 0f) maskFilter = android.graphics.BlurMaskFilter(blur.dp.toPx(), android.graphics.BlurMaskFilter.Blur.NORMAL)
                }
                val s = spread.dp.toPx()
                canvas.nativeCanvas.drawRoundRect(-s, y.dp.toPx() - s, size.width + s, size.height + y.dp.toPx() + s, r + s, r + s, paint)
            }
        }
    }
}.clip(RoundedCornerShape(radius)).background(c.card)

/** libadwaita's card shadows (box-shadow's y, blur, spread, alpha), in its px as dp. */
private val ADW_CARD_SHADOWS = listOf(
    listOf(0f, 0f, 1f, 0.03f),
    listOf(1f, 3f, 1f, 0.07f),
    listOf(2f, 6f, 2f, 0.03f),
)

/** Each row's levels whose parent has a child further down (its line runs on past the row, top to bottom): a level
 * is open from a row at depth level + 1 up to the first row above that's at that depth or less. */
fun through(depths: List<Int>): List<Set<Int>> {
    val open = HashSet<Int>()
    val out = ArrayList<Set<Int>>(depths.size)
    for (depth in depths.asReversed()) {
        out.add(open.filter { it < depth }.toSet())
        open.removeAll { it >= depth }
        if (depth > 0) open.add(depth - 1)
    }
    return out.asReversed()
}

/** A nested row's part of its parents' lines, as Baude's TreeList draws them, one joined line per parent: down from
 * under the parent's title to its last child's middle, then a corner across to just short of that child's title;
 * through: the levels whose line runs on past this row. start: where the row's titles start in; lineX: how far into
 * a parent's title its line runs; root: where the top-level parent's anchor starts in (a Bot's picture is further
 * out than a title). */
fun Modifier.treeLines(depth: Int, through: Set<Int>, color: Color, start: Dp = 6.dp, lineX: Dp = 5.dp,
                       root: Dp = start): Modifier =
    if (depth == 0) this else drawBehind {
        val w = 1.dp.toPx()
        val mid = (1.dp.toPx() + size.height) / 2 // (the title's middle: under the 1dp gap above the row)
        for (k in 0 until depth) {
            val x = ((if (k == 0) root else start + Tokens.Rows.indent * k) + lineX).toPx()
            if (k in through) drawRect(color, Offset(x, 0f), Size(w, size.height))
            else if (k == depth - 1) {
                drawRect(color, Offset(x, 0f), Size(w, mid + w))
                drawRect(color, Offset(x + w, mid), Size((start + Tokens.Rows.indent * depth - 4.dp).toPx() - x - w, w))
            }
        }
    }

/** The top of a parent row's line to its children (TreeList's): down at x from 1dp under its anchor (the title, a
 * Bot's picture) to the row's foot, where the first child's part of it carries on. under: the anchor's foot. */
fun Modifier.treeStem(x: Dp, color: Color, under: DrawScope.() -> Float): Modifier = drawBehind {
    val top = under() + 1.dp.toPx()
    if (top < size.height) drawRect(color, Offset(x.toPx(), top), Size(1.dp.toPx(), size.height - top))
}

/** For a row that scrolls sideways over pages a swipe turns: what's left of a swipe that has scrolled it to its end goes
 * no further, so reaching for its last button doesn't turn the page. (One with all of it in view leaves swipes alone.) */
fun Modifier.keepsSwipes(row: ScrollState): Modifier = nestedScroll(object : NestedScrollConnection {
    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource) =
        if (row.maxValue > 0) Offset(available.x, 0f) else Offset.Zero
    override suspend fun onPostFling(consumed: Velocity, available: Velocity) =
        if (row.maxValue > 0) Velocity(available.x, 0f) else Velocity.Zero
})

/** A sheet over the screen (the Meta shell's, Open in Other Pane's): rounded at the top, on the dialogs' ground with a
 * shadow and an edge, so it stands off the page under it. */
val SheetShape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)

fun Modifier.sheet(c: BaudeColors): Modifier =
    this.shadow(12.dp, SheetShape).clip(SheetShape).background(c.dialog).border(1.dp, c.border, SheetShape)

/** What's under a sheet, greyed (as a dialog's scrim is): darker in dark mode, where a light shade wouldn't show. */
fun sheetScrim(c: BaudeColors) = androidx.compose.ui.graphics.Color.Black.copy(alpha = if (c.dark) 0.5f else 0.32f)
