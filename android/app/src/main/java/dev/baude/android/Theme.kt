package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em

/** Baude's colours (libadwaita's, as GTK resolves them, light and dark; the frame, inside, rule and
 * raised colours made of them; schema/tokens', Tokens.light and Tokens.dark), so the app looks as Baude does. */
data class BaudeColors(
    val frame: Color,      // (sidebar_bg_color: the frame, where the chats are listed)
    val inside: Color,     // (view_bg_color: where a chat's read and written)
    val window: Color,     // (window_bg_color)
    val fg: Color,         // (window_fg_color)
    val rule: Color,       // (borders at 0.9: every edge)
    val border: Color,     // (borders: GPUI's theme.border, a card's and the chat's edge)
    val raised: Color,     // (view_fg_color at 0.06: a code block, a table's head)
    val card: Color,       // (card_bg_color)
    val accentBg: Color,   // (accent_bg_color: a suggested button)
    val accentFg: Color,   // (accent_fg_color)
    val accent: Color,     // (accent_color: accent as text)
    val destructive: Color,
    val error: Color,      // (error_color: the context bar past 85%)
    val warning: Color,
    val success: Color,
    val dialog: Color,     // (dialog_bg_color)
    val removed: Color,    // (diff.removed: a diff's line taken out, red)
    val added: Color,      // (diff.added: one put in, green)
    val dark: Boolean,     // (drawn for dark: Tokens.dark's)
) {
    val dim: Color get() = fg.copy(alpha = fg.alpha * 0.55f)       // (.sysnote, .dim-label; GPUI's muted foreground)
    val bubble: Color get() = accentBg.copy(alpha = 0.15f)          // (.user-bubble)
    val quiet: Color get() = fg.copy(alpha = fg.alpha * 0.07f)      // (.queued-bubble, .sender-bubble)
    val quietFg: Color get() = fg.copy(alpha = fg.alpha * 0.55f)    // (.queued-bubble's text)
    val rowSelected: Color get() = fg.copy(alpha = 0.10f)           // (a navigation sidebar's selected row)
}

private fun baudeColors(t: ThemeTokens, dark: Boolean) = with(t.libadwaita) {
    BaudeColors(
        frame = t.baude.frame, inside = t.baude.inside, window = windowBgColor, fg = windowFgColor, rule = t.baude.rule, border = borders,
        raised = t.baude.raised, card = cardBgColor, accentBg = accentBgColor, accentFg = accentFgColor,
        accent = accentColor, destructive = destructiveColor, error = errorColor, warning = warningColor, success = successColor,
        dialog = dialogBgColor, removed = t.diff.removed, added = t.diff.added, dark = dark,
    )
}

val LightBaude = baudeColors(Tokens.light, false)

val DarkBaude = baudeColors(Tokens.dark, true)

/** These colours with a theme's over them (Settings → Theme: its host's, worked out there: Theme.json's light or
 * dark, each of schema/tokens' libadwaita and baude colours that isn't Baude's own, by its token's path). A theme's
 * accent is taken only while Accent Colour is System, as the desktop's is (one picked is drawn over it), and
 * accent_color is made of its accent_bg_color if the theme doesn't give one. */
fun BaudeColors.themed(theme: Msg.Theme?): BaudeColors {
    val accents = setOf("libadwaita.accent_bg_color", "libadwaita.accent_color", "libadwaita.accent_fg_color")
    val over = (if (dark) theme?.dark else theme?.light).orEmpty()
        .filterKeys { Settings.accent.value == null || it !in accents }
    if (over.isEmpty()) return this
    fun c(path: String, was: Color) = over[path]?.let(::hexColor) ?: was
    val accentBg = c("libadwaita.accent_bg_color", accentBg)
    return copy(
        frame = c("baude.frame", frame), inside = c("baude.inside", inside), window = c("libadwaita.window_bg_color", window),
        fg = c("libadwaita.window_fg_color", fg), rule = c("baude.rule", rule), border = c("libadwaita.borders", border), raised = c("baude.raised", raised),
        card = c("libadwaita.card_bg_color", card), accentBg = accentBg, accentFg = c("libadwaita.accent_fg_color", accentFg),
        accent = over["libadwaita.accent_color"]?.let(::hexColor)
            ?: if ("libadwaita.accent_bg_color" in over) Settings.standalone(accentBg, dark) else accent,
        destructive = c("libadwaita.destructive_color", destructive), error = c("libadwaita.error_color", error),
        warning = c("libadwaita.warning_color", warning), success = c("libadwaita.success_color", success),
        dialog = c("libadwaita.dialog_bg_color", dialog),
    )
}

/** #rrggbb or #rrggbbaa as a Color; null if it isn't one. */
fun hexColor(hex: String): Color? {
    if (!Regex("#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?").matches(hex)) return null
    val rgb = hex.substring(1, 7).toLong(16)
    val a = if (hex.length == 9) hex.substring(7, 9).toLong(16) else 0xFF
    return Color((a shl 24 or rgb).toInt())
}

/** Baude's measures (schema/tokens'), in dp. */
object Gap {
    // (a compact list's row, the desktop's (schema/tokens' rows: .session-sidebar's rows, the Files page's): its whole
    // height in its padding, a Bot's; Home's chats, the Files tree, a Bot's docs)
    val row = Tokens.Rows.row + Tokens.Rows.pad * 2
    val botRow = Tokens.Rows.bot + Tokens.Rows.pad * 2
    val rowStart = Tokens.Rows.margin + Tokens.Rows.padH  // (a row's line: in from the list's side, as the desktop's
    // row's margin and padding, before the line's own start)
    // (bot_row's Adw.Avatar and its box spacing, as icons are (Dp.icon): the picture keeps the desktop's size against
    // the name beside it)
    val avatar get() = Tokens.Gap.avatar.icon
    val avatarGap get() = Tokens.Gap.avatarGap.icon
    val headerTop = Tokens.Rows.headerTop           // (header_row's margins, top and start)
    val headerStart = Tokens.Rows.headerStart
    val chatH = Tokens.Gap.chatH                    // (the chat's box: its margins, start and end, top and bottom)
    val chatV = Tokens.Gap.chatV
    val messageGap = Tokens.Gap.message             // (spacing between a chat's parts)
    val bubbleRadius = Tokens.Radius.bubble         // (.user-bubble: its radius and padding)
    val bubbleV = Tokens.Gap.bubbleV
    val bubbleH = Tokens.Gap.bubbleH
    val composerRadius get() = ThemeScene.skin.value?.composerRadius ?: Tokens.Radius.composer // (.composer-box: a 1px
    // ring of the rule; a skin's shapes.composer)
    val barButton = Tokens.Gap.barButton            // (a flat button in a bar: IconButton)
    val composerButton = Tokens.Composer.button     // (.composer-actions button: + and send)
    val composerInset = Tokens.Composer.inset       // (those buttons, in from the box's edges)
    val cardRadius get() = ThemeScene.skin.value?.cardRadius ?: Tokens.Radius.card // (.tool-card: border 1px, its
    // radius and padding; a skin's shapes.card)
    val controlRadius get() = ThemeScene.skin.value?.controlRadius ?: 8.dp // (a button's, a field's: libadwaita's 8; a
    // skin's shapes.control, a menu's rows rounded so too)
    val cardV = Tokens.Gap.cardV
    val cardH = Tokens.Gap.cardH
    val codeRadius = Tokens.Radius.code             // (.codeblock)
    val inside = Tokens.Gap.inside                  // (the inside set this far into the frame)
    val bar = Tokens.Gap.bar                        // (an Adw.HeaderBar's height)
    val dot = Tokens.Gap.dot                        // (StatusDot's)
}

val LocalBaude = staticCompositionLocalOf { LightBaude }
/** The theme's own palette before OnPaper overrides LocalBaude (restored inside popovers over dark dialog grounds). */
val LocalThemeBaude = staticCompositionLocalOf { LightBaude }

/** Text as Baude's is: libadwaita's 11pt body (about 15sp), .caption and .sysnote smaller, .heading bold. Under a
 * skin with fonts.ui its words are in that font, and a page's and a dialog's titles in fonts.heading at its
 * headingWeight (Skin.ui, Skin.heading): read as they're drawn, so a theme picked restyles what's shown. */
object Type {
    // (a skin's fonts.ui, else Inter: GPUI's face on a Mac is the system's, SF, which only Apple's platforms may carry;
    // Inter is drawn to sit with it)
    private val ui: FontFamily get() = ThemeScene.skin.value?.ui ?: UiFont.family
    /** A title's style made of style: in the skin's heading font at its weight, else as it is. */
    private fun heading(style: TextStyle): TextStyle = ThemeScene.skin.value?.takeIf { it.heading != null }
        ?.let { style.copy(fontFamily = it.heading, fontWeight = androidx.compose.ui.text.font.FontWeight(it.headingWeight)) } ?: style
    val body get() = TextStyle(fontSize = Tokens.Font.body, lineHeight = Tokens.Font.bodyLine, fontFamily = ui)
    val bold get() = body.copy(fontWeight = Tokens.Font.semibold)  // (.bot-name)
    val caption get() = TextStyle(fontSize = Tokens.Font.caption, lineHeight = Tokens.Font.captionLine, fontFamily = ui)
    val folder get() = TextStyle(fontSize = Tokens.Font.caption, fontWeight = Tokens.Font.bold, fontFamily = ui)  // (.sidebar-folder, at 0.6)
    val title get() = heading(TextStyle(fontSize = Tokens.Font.body, fontWeight = Tokens.Font.bold, fontFamily = ui))
    val dialogTitle get() = heading(TextStyle(fontSize = Tokens.Font.title, fontWeight = Tokens.Font.bold, fontFamily = ui))  // (Adw.AlertDialog's heading)
    val mono = TextStyle(fontSize = Tokens.Font.mono, fontFamily = CodeFont.family)  // (.mono: Settings → Code Font's, from the next start)
    val deviceCode = TextStyle(fontSize = Tokens.Font.deviceCode, fontFamily = CodeFont.family, fontWeight = Tokens.Font.bold,
        letterSpacing = 0.08.em)  // (.device-code: a device-code sign-in's one-time code)
}

/** The clock and the icons in Android's bars, light over a dark page (ground) and dark over a light one: the app's look may
 * not be the system's (Appearance, a theme's colours), which is what Android goes by unless it's told. */
@Composable
private fun BarIcons(ground: Color) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val view = androidx.compose.ui.platform.LocalView.current
    androidx.compose.runtime.SideEffect {
        val window = generateSequence(ctx) { (it as? android.content.ContextWrapper)?.baseContext }
            .filterIsInstance<android.app.Activity>().firstOrNull()?.window ?: return@SideEffect
        val light = ground.luminance() > 0.5f
        androidx.core.view.WindowCompat.getInsetsController(window, view).apply {
            isAppearanceLightStatusBars = light
            isAppearanceLightNavigationBars = light
        }
    }
}

/** The app's look as Settings has it: light or dark (Appearance: the system's, or one of them), the accent (Accent
 * Colour: accent_bg_color, and accent_color made of it), the theme's colours over them (Theme), and the sizes (Text Scale: the text's, Global Scale:
 * everything's, as the density's). overScene: whether the screen up is drawn over the theme's scene. */
@Composable
fun BaudeTheme(overScene: () -> Boolean = { false }, content: @Composable () -> Unit) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    Settings.load(ctx)
    androidx.compose.runtime.LaunchedEffect(Settings.theme.value) { ThemeScene.load(ctx, list = false) } // (none picked: nothing read)
    val dark = when (Settings.appearance.value) {
        "light" -> false
        "dark" -> true
        else -> isSystemInDarkTheme()
    }
    val accent = Settings.accentBg(ctx)
    val c = (if (dark) DarkBaude else LightBaude).copy(accentBg = accent, accent = Settings.standalone(accent, dark))
        .themed(Settings.themeColours.value)
    BarIcons(c.frame)
    val skin = ThemeScene.skin.value
    BarIcons(c.frame, skin?.takeIf { !it.plain && ThemeScene.active.value?.scene != null }, overScene)
    val scheme = (if (dark) darkColorScheme() else lightColorScheme()).copy(
        primary = c.accentBg, onPrimary = c.accentFg, background = c.inside, onBackground = c.fg,
        surface = c.inside, onSurface = c.fg, surfaceVariant = c.frame, onSurfaceVariant = c.dim,
        surfaceContainer = c.frame, surfaceContainerHigh = c.dialog, surfaceContainerHighest = c.dialog,
        surfaceContainerLow = c.window, outline = c.rule, outlineVariant = c.rule, error = c.destructive,
        secondaryContainer = c.rowSelected, onSecondaryContainer = c.fg,
    )
    val density = androidx.compose.ui.platform.LocalDensity.current
    CompositionLocalProvider(LocalBaude provides c, LocalThemeBaude provides c, LocalSkin provides ThemeScene.skin.value,
        androidx.compose.ui.platform.LocalDensity provides
        androidx.compose.ui.unit.Density(density.density * Settings.BASE_SCALE * Settings.globalScale.value,
            density.fontScale * Settings.textScale.value * UiFont.SCALE)) {
        // (Material's own text (a menu's, a button's) in the skin's fonts.ui too, and its shapes the skin's: fields and
        // the small ones its control's, menus, cards and sheets its card's)
        val type = Typography(bodyLarge = Type.body, bodyMedium = Type.body).let { t ->
            val ui = skin?.ui ?: UiFont.family
            Typography(displayLarge = t.displayLarge.copy(fontFamily = ui), displayMedium = t.displayMedium.copy(fontFamily = ui),
                displaySmall = t.displaySmall.copy(fontFamily = ui), headlineLarge = t.headlineLarge.copy(fontFamily = ui),
                headlineMedium = t.headlineMedium.copy(fontFamily = ui), headlineSmall = t.headlineSmall.copy(fontFamily = ui),
                titleLarge = t.titleLarge.copy(fontFamily = ui), titleMedium = t.titleMedium.copy(fontFamily = ui),
                titleSmall = t.titleSmall.copy(fontFamily = ui), bodyLarge = t.bodyLarge, bodyMedium = t.bodyMedium,
                bodySmall = t.bodySmall.copy(fontFamily = ui), labelLarge = t.labelLarge.copy(fontFamily = ui),
                labelMedium = t.labelMedium.copy(fontFamily = ui), labelSmall = t.labelSmall.copy(fontFamily = ui))
        }
        val shapes = androidx.compose.material3.Shapes().let { m ->
            val control = skin?.controlRadius?.let { androidx.compose.foundation.shape.RoundedCornerShape(it) }
            val card = skin?.cardRadius?.let { androidx.compose.foundation.shape.RoundedCornerShape(it) }
            m.copy(extraSmall = control ?: m.extraSmall, small = control ?: m.small, medium = card ?: m.medium, large = card ?: m.large)
        }
        MaterialTheme(colorScheme = scheme, typography = type, shapes = shapes) {
            SkinTicker(ThemeScene.skin.value) // (a skin that moves: its clock, while it's shown)
            // (turned on its side: kept clear of the phone's buttons and a camera cut-out at either edge, on every screen)
            // (a theme's scene behind: nothing drawn over it here, each screen its own ground)
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .background(if (ThemeScene.active.value?.scene != null) Color.Transparent else c.frame)
                .windowInsetsPadding(androidx.compose.foundation.layout.WindowInsets.systemBars
                    .union(androidx.compose.foundation.layout.WindowInsets.displayCutout)
                    .only(androidx.compose.foundation.layout.WindowInsetsSides.Horizontal))) { content() }
        }
    }
}

/** The phone's own bars' icons (the clock, the battery) light where the app's ground under them is dark, whatever the
 * phone's own mode or Settings → Appearance (a theme may be dark in both); the status bar's as the header's ink over a
 * theme's scene (skin's), and light over a picture opened large. (The screen that's up is read here, so that going to
 * another draws only this again.) */
@Composable
private fun BarIcons(frame: Color, skin: Skin?, overScene: () -> Boolean) {
    val large = Viewer.state.value != null // (on black: ViewerOverlay)
    val view = androidx.compose.ui.platform.LocalView.current
    val window = (view.context as? android.app.Activity)?.window ?: return
    val ground = if (large) Color.Black else frame
    val light = lightStatusIcons(ground, skin?.headerInk?.takeIf { !large && overScene() })
    androidx.compose.runtime.SideEffect {
        androidx.core.view.WindowCompat.getInsetsController(window, view).apply {
            isAppearanceLightStatusBars = !light
            // (Android 9 and older: its buttons are on a scrim of the phone's own light or dark, enableEdgeToEdge's)
            if (android.os.Build.VERSION.SDK_INT >= 29) isAppearanceLightNavigationBars = !lightStatusIcons(ground, null)
        }
    }
}

/** Whether the status bar's icons are light: over a scene (headerInk: what its header's drawn in) as the header is,
 * else on a dark ground. */
internal fun lightStatusIcons(ground: Color, headerInk: Color?): Boolean =
    if (headerInk != null) headerInk.luminance() > 0.4f else ground.luminance() < 0.4f

/** libadwaita's avatar colours (AdwAvatar's .color1 to .color14, Tokens.avatar: a gradient's two ends, and its
 * initials'), picked as it picks them: g_str_hash of the name, mod 14. Under a skin with avatars.colors, a flat one
 * of those (both ends) for that colorN, as the desktop maps them (colors[(N - 1) mod their count]), its initials in
 * avatars.ink. */
fun avatarColors(name: String, flat: List<Color> = ThemeScene.skin.value?.avatarFills.orEmpty(),
                 ink: Color = ThemeScene.skin.value?.avatarInk ?: Color.White): Triple<Color, Color, Color> {
    var h = 5381u
    for (b in name.toByteArray(Charsets.UTF_8)) h = (h shl 5) + h + b.toInt().toUInt()  // (glib: signed char)
    val n = (h % Tokens.avatar.size.toUInt()).toInt()
    if (flat.isNotEmpty()) return flat[n % flat.size].let { Triple(it, it, ink) }
    val (top, bottom, fg) = Tokens.avatar[n]
    return Triple(top, bottom, fg)
}

/** Initials as AdwAvatar makes them: the first letter of the first word and of the last. */
fun initials(name: String): String {
    val words = name.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (words.isEmpty()) return ""
    val first = words.first().first().uppercase()
    return if (words.size > 1) first + words.last().first().uppercase() else first
}

/** The app's text face where a skin names none: Inter (fonts/Inter, as res/font/inter: build.gradle.kts's UiFontRes; its
 * weights from its one variable file), and the size it's drawn at: GPUI's way, the tokens' every size in proportion to a smaller body
 * (theirs is 15 for libadwaita's 11pt; GPUI draws 12 on a Mac, the phone 13, held closer). */
object UiFont {
    const val SCALE = 13f / 15f

    /** Inter for what's drawn on a canvas (a theme scene's initials, the Git graph's measures), bold if asked: the
     * system's face never, where a skin names none. */
    fun typeface(ctx: android.content.Context, bold: Boolean = false): android.graphics.Typeface {
        val base = try { androidx.core.content.res.ResourcesCompat.getFont(ctx, R.font.inter) } catch (_: Exception) { null }
            ?: android.graphics.Typeface.DEFAULT
        return if (bold) android.graphics.Typeface.create(base, android.graphics.Typeface.BOLD) else base
    }

    @OptIn(androidx.compose.ui.text.ExperimentalTextApi::class)
    val family: FontFamily by lazy {
        fun font(res: Int, weight: Int, style: androidx.compose.ui.text.font.FontStyle) =
            androidx.compose.ui.text.font.Font(res, androidx.compose.ui.text.font.FontWeight(weight), style,
                variationSettings = androidx.compose.ui.text.font.FontVariation.Settings(
                    androidx.compose.ui.text.font.FontVariation.weight(weight),
                    // (its text cut, as SF's at a UI's sizes)
                    androidx.compose.ui.text.font.FontVariation.Setting("opsz", 14f)))
        FontFamily(listOf(400, 500, 600, 700).flatMap { w ->
            listOf(font(R.font.inter, w, androidx.compose.ui.text.font.FontStyle.Normal),
                font(R.font.inter_italic, w, androidx.compose.ui.text.font.FontStyle.Italic))
        })
    }
}
