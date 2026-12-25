use std::{borrow::Cow, rc::Rc};

use std::collections::BTreeMap;

use gpui::{App, Global, Hsla, Rgba, Window};
use gpui_kit::{Theme, ThemeMode, ThemeSet};

/// A theme's package read, a folder or a file; none given, the look without one.
pub fn load(path: Option<&std::path::Path>) -> Result<baude_theme::Theme, baude_theme::Error> {
    let version = client_core::wire::constants::VERSION as i64;
    match path {
        Some(path) if path.is_dir() => baude_theme::Theme::load_directory(path, version),
        Some(path) => baude_theme::Theme::load(path, version),
        None => baude_theme::Theme::from_files(DEFAULT, None, None),
    }
}

/// load, for a theme picked to be drawn: one whose words can't be told from their background isn't.
pub fn load_picked(path: Option<&std::path::Path>) -> Result<baude_theme::Theme, String> {
    let package = load(path).map_err(|e| e.to_string())?;
    if package.legible() { Ok(package) } else { Err(client_core::copy::say("shared_settings.theme_faint", &[])) }
}

/// What's said of a theme that can't be drawn.
pub fn refused(name: &str, why: &str) -> String {
    client_core::copy::say("shared_settings.theme_refused", &[("name", name.into()), ("why", why.into())])
}

/// The theme an app starts in: the one at path; where that's Settings' and it can't be drawn, Default, and why said on
/// stderr (a theme gone bad never keeps an app from starting).
pub fn load_at_start(path: Option<&std::path::Path>, app: &str) -> Result<baude_theme::Theme, baude_theme::Error> {
    or_default(path, client_core::themes::picked().as_deref(), app)
}

fn or_default(path: Option<&std::path::Path>, picked: Option<&std::path::Path>, app: &str) -> Result<baude_theme::Theme, baude_theme::Error> {
    if path.is_none() || path != picked {
        return load(path);
    }
    load_picked(path).or_else(|why| {
        // (its folder's name: a package's file is in one)
        let named = path.and_then(|p| if p.extension().is_some() { p.parent() } else { Some(p) }).and_then(|p| p.file_name());
        eprintln!("{app}: {}", refused(&named.unwrap_or_default().to_string_lossy(), &why));
        load(None)
    })
}

/// What Meta does to the theme this app's windows draw: another shown for a look, its files written.
#[derive(Clone, Default)]
struct Shown {
    /// The theme shown, and Settings' as it was put up: another picked since takes its place.
    preview: Option<(String, Option<String>)>,
    /// How often the files of the theme drawn have been written: drawn again each time.
    written: u64,
}

impl Global for Shown {}

/// The theme an app's windows draw, and how often its files have been written since it started.
#[derive(Clone, Default, PartialEq)]
pub struct Drawn {
    pub name: Option<String>,
    pub written: u64,
}

/// What's drawn now under Settings' theme `picked`: it, unless another's shown for a look.
pub fn drawn(picked: Option<&str>, cx: &App) -> Drawn {
    let shown = cx.try_global::<Shown>().cloned().unwrap_or_default();
    let name = shown.preview.filter(|(_, over)| over.as_deref() == picked).map(|(name, _)| name);
    Drawn { name: name.or_else(|| picked.map(str::to_owned)), written: shown.written }
}

/// The theme shown for a look in place of Settings'.
pub fn previewed(picked: Option<&str>, cx: &App) -> Option<String> {
    cx.try_global::<Shown>()?.preview.clone().filter(|(_, over)| over.as_deref() == picked).map(|(name, _)| name)
}

/// The theme of that name shown in every window in place of Settings' (picked); None: Settings' again.
pub fn preview(name: Option<&str>, picked: Option<&str>, cx: &mut App) {
    let shown = cx.default_global::<Shown>();
    shown.preview = name.map(|name| (name.to_owned(), picked.map(str::to_owned)));
}

/// One shown for a look let go of once another theme's been picked in Settings since. now: Settings' as it's kept, asked
/// only then (a window may not have heard of a pick made just before the look, and isn't to end it).
pub fn preview_over(picked: Option<&str>, now: impl FnOnce() -> Option<String>, cx: &mut App) {
    let over = cx.try_global::<Shown>().and_then(|s| s.preview.as_ref()).map(|(_, over)| over.clone());
    if over.is_some_and(|over| over.as_deref() != picked && now() != over) {
        preview(None, None, cx);
    }
}

/// The files of the theme drawn were written: every window draws it again.
pub fn written(cx: &mut App) {
    cx.default_global::<Shown>().written += 1;
}

/// Told as either changes.
pub fn follow_shown<T: 'static>(cx: &mut gpui::Context<T>, mut changed: impl FnMut(&mut T, &mut gpui::Context<T>) + 'static) {
    cx.observe_global::<Shown>(move |this, cx| changed(this, cx)).detach();
}
/// The look without a theme's package.
const DEFAULT: &str = "Default";

/// A length the tokens give in px (gap.inside), whatever the theme's; 0 if it's none.
pub fn px(path: &str) -> f32 {
    let css = baude_theme::css_template(&format!("{{{path}}}")).ok();
    css.and_then(|v| v.strip_suffix("px")?.parse().ok()).unwrap_or(0.)
}

/// Install the package fonts and both palettes so system appearance can switch between them.
/// Call after gpui-component initialization, whenever the selected package changes.
pub fn apply(
    package: &baude_theme::Theme,
    mode: ThemeMode,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    apply_inner(package, mode, window, None, cx)
}

/// Baude and Record share the code font chosen at launch. Set both
/// palettes so a system appearance or theme change keeps that choice.
pub fn apply_with_code_font(
    package: &baude_theme::Theme,
    mode: ThemeMode,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let name = crate::settings_ui::running_code_font();
    apply_inner(package, mode, window, Some(&name), cx)
}

fn apply_inner(
    package: &baude_theme::Theme,
    mode: ThemeMode,
    window: Option<&mut Window>,
    code_font: Option<&str>,
    cx: &mut App,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut themes: ThemeSet = serde_json::from_value(package.gpui_theme_set())?;
    // (text in the desktop's fonts where the package names none)
    let (ui, mono) = desktop_fonts(cx);
    for config in &mut themes.themes {
        // (the inputs' and lists' text at the size the window's own is: GTK's on this desktop)
        if config.font_size.is_none() {
            config.font_size = Some(body_size(package));
        }
        if config.font_family.is_none()
            && let Some(family) = ui
        {
            config.font_family = Some(family.into());
        }
        if let Some(name) = code_font {
            config.mono_font_family = Some(name.to_owned().into());
            config.mono_font_size = Some(body_size(package) * crate::fonts::code_scale(name));
        } else if config.mono_font_family.is_none()
            && let Some(family) = mono
        {
            config.mono_font_family = Some(family.into());
        }
        // (the text cursor the text's colour, white on dark, as GTK's: not the accent (gpui-kit's own fallback); a
        // package that names a caret keeps its own)
        if config.colors.caret.is_none() {
            config.colors.caret = config.colors.foreground.clone();
        }
    }
    // (the code font and the Nerd Font symbols the app ships, as GTK's fontconfig is given them: client_core::fonts)
    static BUNDLED: std::sync::Once = std::sync::Once::new();
    BUNDLED.call_once(|| {
        let fonts = client_core::fonts::BUNDLED.iter().map(|(_, bytes)| Cow::Borrowed(*bytes)).collect();
        if let Err(error) = cx.text_system().add_fonts(fonts) {
            eprintln!("baude: the bundled fonts: {error}");
        }
        crate::fonts::register_symbols();
    });
    if let Some(name) = code_font {
        static CODE: std::sync::Once = std::sync::Once::new();
        CODE.call_once(|| {
            // Keep the startup faces for the process. GPUI can load borrowed
            // data directly through Core Graphics, including generated faces.
            static FACES: std::sync::OnceLock<Vec<Cow<'static, [u8]>>> = std::sync::OnceLock::new();
            for face in FACES.get_or_init(|| crate::fonts::code_fonts(name)) {
                if let Err(error) = cx.text_system().add_fonts(vec![Cow::Borrowed(face.as_ref())]) {
                    eprintln!("baude: code font {name}: {error}");
                }
            }
        });
    }
    if let Some(artwork) = package.artwork() {
        let mut fonts: Vec<_> = artwork
            .fonts
            .values()
            .filter(|font| !font.families.is_empty())
            .map(|font| Cow::Owned(font.bytes.to_vec()))
            .collect();
        // Core Text draws the original variable weights and rejects synthetic
        // static faces from Claude's Figtree and Source Serif 4.
        if !cfg!(target_os = "macos") {
            let weights: Vec<_> = fonts
                .iter()
                .flat_map(|font| crate::fonts::instances(font))
                .map(Cow::Owned)
                .collect();
            fonts.extend(weights);
        }
        // Register each face independently so one bad font cannot drop a family.
        let text = cx.text_system().clone();
        for (n, error) in add_each(fonts, |font| text.add_fonts(vec![font]).map_err(|e| e.to_string())) {
            eprintln!("baude: the theme {}'s font {n}: {error}", package.name);
        }
    }
    // (its design tokens' colours, light and dark, for what's drawn from them: token)
    cx.set_global(Tokens {
        light: package.palette(baude_theme::Mode::Light).colors.clone(),
        dark: package.palette(baude_theme::Mode::Dark).colors.clone(),
        tree: package.palette(baude_theme::Mode::Light).tokens.clone(),
        terminal: terminal_colours(package),
        name: package.name.clone().into(),
        asked: mode,
        shown: [ThemeMode::Light, ThemeMode::Dark].map(|asked| shown_mode(package, asked)),
    });
    let rule = number_or("markdown.quote-rule", 3., cx);
    let opacity = number_or("markdown.quote-rule-opacity", 0.25, cx);
    let pad = number_or("markdown.quote-pad", 10., cx);
    let (quote, marker) = (number_or("markdown.quote-opacity", 0.85, cx), number_or("markdown.marker-opacity", 0.7, cx));
    let theme = Theme::global_mut(cx);
    (theme.quote_opacity, theme.marker_opacity) = (quote, marker);
    theme.quote_width = rule;
    theme.quote_rule_opacity = opacity;
    theme.quote_padding = pad;
    for config in themes.themes {
        let config = Rc::new(config);
        if config.mode.is_dark() {
            theme.dark_theme = config;
        } else {
            theme.light_theme = config;
        }
    }
    // (its skin's "scrollbars": "classic": gpui-kit's scrollbars always shown, square and bevelled from the face)
    theme.scrollbar_classic = package
        .artwork()
        .and_then(|artwork| artwork.skin.as_ref())
        .and_then(|skin| skin.properties.get("scrollbars"))
        .and_then(|value| value.as_str())
        == Some("classic");
    crate::working::take(package.look().working.clone(), cx);
    Theme::change(shown_mode(package, mode), window, cx);
    crate::accent::theme_loaded(cx);
    Ok(())
}

/// The mode the theme is drawn in when asked for this one (baude_theme's Theme::shown_mode).
fn shown_mode(package: &baude_theme::Theme, asked: ThemeMode) -> ThemeMode {
    let mode = if asked.is_dark() { baude_theme::Mode::Dark } else { baude_theme::Mode::Light };
    match package.shown_mode(mode) {
        baude_theme::Mode::Light => ThemeMode::Light,
        baude_theme::Mode::Dark => ThemeMode::Dark,
    }
}

/// Light or dark as the system (or the command line) asked for it, whatever the theme in use is drawn in: what
/// another theme is put on with.
pub fn asked_mode(cx: &App) -> ThemeMode {
    cx.try_global::<Tokens>().map_or_else(|| Theme::global(cx).mode, |tokens| tokens.asked)
}

/// The package already installed both palettes. Reuse them without loading its
/// fonts or artwork again when the system switches between light and dark.
pub fn follow_appearance(window: &Window) {
    window.observe_window_appearance(|window, cx| {
        appearance_changed(window.appearance(), window, cx);
    }).detach();
}

fn appearance_changed(appearance: gpui::WindowAppearance, window: &mut Window, cx: &mut App) {
    let asked = ThemeMode::from(appearance);
    let mode = match cx.has_global::<Tokens>() {
        true => {
            let tokens = cx.global_mut::<Tokens>();
            tokens.asked = asked;
            tokens.shown[usize::from(asked.is_dark())]
        }
        false => asked,
    };
    if Theme::global(cx).mode != mode {
        gpui_kit::text::forget_parses();
        Theme::change(mode, Some(window), cx);
        crate::accent::theme_loaded(cx);
    }
}

/// The desktop's own font on Linux, as libadwaita's windows draw in: GNOME's font-name where there's a session to
/// ask (libadwaita reads it from the settings portal), else libadwaita's own default, Adwaita Sans 11, if it's
/// installed, else fontconfig's sans at 11pt. (family, size in px); None elsewhere (the system's is used there).
pub fn desktop_font() -> Option<(String, f32)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let px = |pt: f32| pt * 96. / 72.;
    let gnome = std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
        .and_then(|_| run("gsettings", &["get", "org.gnome.desktop.interface", "font-name"]))
        .and_then(|said| {
            let name = said.trim_matches('\'');
            let (family, size) = name.rsplit_once(' ')?;
            let size = size.parse::<f32>().ok()?;
            (!family.trim().is_empty()).then(|| (family.trim().to_string(), px(size)))
        });
    let sans = || run("fc-match", &["-f", "%{family[0]}", "sans"]).filter(|f| !f.is_empty());
    gnome
        .or_else(|| {
            run("fc-list", &["Adwaita Sans", "family"])
                .filter(|f| !f.is_empty())
                .map(|_| ("Adwaita Sans".to_string(), px(11.)))
        })
        .or_else(|| sans().map(|f| (f, px(11.))))
}

/// The size GTK draws the app's text at on this desktop, read once (px): GNOME's font-name's on Linux
/// (desktop_font); on macOS GTK's own default there, ".AppleSystemUIFont 12" at 72 dpi (gdk's macOS settings), the
/// size GTK's text is in on a Mac. None: the tokens' sizes as they are.
/// The text's size as Baude's window draws it: the desktop's (12 on a Mac), else the theme's font.body (15); every
/// other size in proportion (shell's Metrics). Record and the side panel's pages draw their text at it too.
pub fn body_size(theme: &baude_theme::Theme) -> f32 {
    let body = theme.number(baude_theme::Mode::Light, "font.body").unwrap_or(15.);
    desktop_size().unwrap_or(body)
}

/// The ratio of the text's size here to the theme's font.body: the other sizes scaled by it.
pub fn text_scale(theme: &baude_theme::Theme) -> f32 {
    let body = theme.number(baude_theme::Mode::Light, "font.body").unwrap_or(15.);
    body_size(theme) / body
}

pub fn desktop_size() -> Option<f32> {
    static SIZE: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *SIZE.get_or_init(|| {
        if cfg!(target_os = "macos") {
            Some(12.)
        } else {
            desktop_font().map(|(_, size)| size)
        }
    })
}

/// The desktop's interface and monospace families, read once; their variable faces' weights added the first time
/// (before anything's drawn in them: gpui keeps a family's faces once it's looked them up).
fn desktop_fonts(cx: &mut App) -> (Option<&'static str>, Option<&'static str>) {
    static FAMILIES: std::sync::OnceLock<(Option<String>, Option<String>)> =
        std::sync::OnceLock::new();
    let mut first = false;
    let (ui, mono) = FAMILIES.get_or_init(|| {
        first = true;
        crate::fonts::desktop_families()
    });
    if first {
        let families: Vec<&str> = [ui, mono]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let weights = crate::fonts::system_instances(&families);
        if !weights.is_empty()
            && let Err(error) = cx.text_system().add_fonts(weights)
        {
            eprintln!("baude: the desktop font's weights: {error}");
        }
    }
    (ui.as_deref(), mono.as_deref())
}

/// The theme package's design-token colours (schema/tokens, the package's over Baude's), light and dark: what GTK's CSS
/// reads as {group.name}.
struct Tokens {
    light: BTreeMap<String, baude_theme::Color>,
    dark: BTreeMap<String, baude_theme::Color>,
    /// The token tree, for the groups that are the same in light and dark (accent.*, git.*, signal.*, color.*: GTK's
    /// CSS names them by their hex), which the resolved colours leave out.
    tree: serde_json::Value,
    /// A terminal's words and ground, light and dark, under a theme other than Default (terminal).
    terminal: Option<[Ground; 2]>,
    name: gpui::SharedString,
    /// The mode asked for, and the one drawn for each (light, dark): the same but for a theme light or dark in both.
    asked: ThemeMode,
    shown: [ThemeMode; 2],
}

impl Global for Tokens {}

/// A terminal's words and what they're on, where the theme's CSS names either.
type Ground = [Option<baude_theme::Color>; 2];

/// Its CSS's terminal_fg_color and terminal_bg_color; None: Default, whose terminals have their own.
fn terminal_colours(package: &baude_theme::Theme) -> Option<[Ground; 2]> {
    use baude_theme::{Mode, stylesheet::Stylesheet};
    (package.name != DEFAULT).then(|| {
        [Mode::Light, Mode::Dark].map(|mode| {
            // (a long stylesheet isn't read for colours it doesn't name)
            if !package.gtk_stylesheet(mode).contains("terminal_") {
                return [None, None];
            }
            let css = Stylesheet::of_theme(package, mode);
            ["terminal_fg_color", "terminal_bg_color"].map(|name| css.color(name))
        })
    })
}

/// A terminal's words and ground under the theme drawn now: those its CSS names, else the window's. None: Default.
pub fn terminal(cx: &App) -> Option<(Hsla, Hsla)> {
    let theme = gpui_kit::ActiveTheme::theme(cx);
    let [fg, bg] = cx.try_global::<Tokens>()?.terminal?[usize::from(theme.mode.is_dark())];
    Some((fg.map_or(theme.foreground, crate::skin::hsla), bg.map_or(theme.background, crate::skin::hsla)))
}

/// The theme drawn now, by its name; None: Default.
pub fn shown_name(cx: &App) -> Option<gpui::SharedString> {
    cx.try_global::<Tokens>().map(|t| t.name.clone()).filter(|n| n != DEFAULT)
}

/// A design token's colour by its path (`accent.blue`, `diff.removed-line`, `found.match`, `libadwaita.error_color`),
/// for the mode drawn now (its alpha in it): as GTK's CSS has {path}. None: no such colour (or no theme applied yet).
pub fn token(path: &str, cx: &App) -> Option<Hsla> {
    let tokens = cx.try_global::<Tokens>()?;
    let colors = if gpui_kit::ActiveTheme::theme(cx).mode.is_dark() { &tokens.dark } else { &tokens.light };
    if let Some(color) = colors.get(path) {
        let [r, g, b, a] = color.0.map(|c| f32::from(c) / 255.);
        return Some(Rgba { r, g, b, a }.into());
    }
    fixed(&tokens.tree, path)
}

/// A fixed group's colour from the token tree: its $value's components (and alpha), else its hex.
fn fixed(tree: &serde_json::Value, path: &str) -> Option<Hsla> {
    let mut node = tree;
    for part in path.split('.') {
        node = node.get(part)?;
    }
    let value = node.get("$value")?;
    let alpha = value.get("alpha").and_then(serde_json::Value::as_f64).unwrap_or(1.) as f32;
    if let Some([r, g, b]) = value
        .get("components")
        .and_then(serde_json::Value::as_array)
        .and_then(|c| <[f32; 3]>::try_from(c.iter().filter_map(|v| v.as_f64().map(|v| v as f32)).collect::<Vec<_>>()).ok())
    {
        return Some(Rgba { r, g, b, a: alpha }.into());
    }
    let hex = value.get("hex")?.as_str()?.trim_start_matches('#');
    let n = u32::from_str_radix(hex.get(..6)?, 16).ok()?;
    let [_, r, g, b] = n.to_be_bytes().map(|c| f32::from(c) / 255.);
    Some(Rgba { r, g, b, a: alpha }.into())
}

/// A colour the same light and dark in every theme (base.tokens.json's own), where no theme's in hand.
pub fn fixed_token(path: &str) -> Option<Hsla> {
    let value = client_core::prefs::token(path)?.get("$value")?;
    let alpha = value.get("alpha").and_then(client_core::prefs::TokenNode::as_f64).unwrap_or(1.) as f32;
    Some(crate::faces::hex(value.get("hex")?.as_str()?).opacity(alpha))
}

/// token, or fallback where there's no such colour.
pub fn token_or(path: &str, fallback: Hsla, cx: &App) -> Hsla {
    token(path, cx).unwrap_or(fallback)
}

/// A chat's dot, in every list of the desktop's (Sidebar: Status dot): the text's colour fainter as it works, the
/// status tokens as it waits for you or is done; None: no dot.
pub fn dot_colour(dot: client_core::desktop::Dot, cx: &App) -> Option<Hsla> {
    use client_core::desktop::Dot;
    let theme = gpui_kit::ActiveTheme::theme(cx);
    match dot {
        Dot::Working => Some(theme.foreground.opacity(0.55)),
        Dot::Waiting => Some(token_or("status.waiting", theme.warning, cx)),
        Dot::Done => Some(token_or("status.done", theme.primary, cx)),
        Dot::Inactive => None,
    }
}

/// A design token's number by its path (`markdown.quote-opacity`): a plain number's, or a dimension's px.
pub fn number(path: &str, cx: &App) -> Option<f32> {
    let mut node = &cx.try_global::<Tokens>()?.tree;
    for part in path.split('.') {
        node = node.get(part)?;
    }
    let value = node.get("$value")?;
    value.get("value").unwrap_or(value).as_f64().map(|v| v as f32)
}

/// number, or fallback.
pub fn number_or(path: &str, fallback: f32, cx: &App) -> f32 {
    number(path, cx).unwrap_or(fallback)
}

/// The accent as words are drawn in it (libadwaita's accent_color): the picked accent
/// (theme.primary), darker on light, lighter on dark, so it reads on either.
pub fn accent_text(cx: &App) -> Hsla {
    crate::accent::text(cx)
}

/// accent_text, of a theme in hand.
pub fn accent_text_of(theme: &gpui_kit::Theme) -> Hsla {
    accent_ink(theme.primary, theme.mode.is_dark())
}

pub(crate) fn accent_ink(mut c: Hsla, dark: bool) -> Hsla {
    c.l = if dark { c.l.max(0.7) } else { c.l.min(0.48) };
    c
}

/// A colour that means something (added, removed, a pull request's state) as it reads on this ground: itself on the
/// near-white and near-black ones it's picked for, moved toward the theme's ink on one between (IceWM's grey).
pub fn seen_on(c: Hsla, ground: Hsla, ink: Hsla) -> Hsla {
    use crate::accent::color;
    crate::skin::hsla(baude_theme::skin::readable_at(3., color(c), color(ground), color(ink)))
}

/// A colour with a meaning (a pull request's state) as ink on the window's ground, light or dark.
pub(crate) fn meant(c: Hsla, cx: &App) -> Hsla {
    let theme = gpui_kit::ActiveTheme::theme(cx);
    seen_on(accent_ink(c, theme.mode.is_dark()), theme.background, theme.foreground)
}

/// Each font added on its own (add), so one that can't be read doesn't keep the others out: those that couldn't be
/// added, by their place in fonts, with why.
fn add_each<F>(fonts: Vec<F>, mut add: impl FnMut(F) -> Result<(), String>) -> Vec<(usize, String)> {
    fonts.into_iter().enumerate().filter_map(|(n, font)| add(font).err().map(|e| (n, e))).collect()
}

#[cfg(test)]
mod tests {
    use super::add_each;

    #[cfg(feature = "snapshot")]
    #[gpui::test]
    fn appearance_changes_survive_a_light_only_theme(cx: &mut gpui::TestAppContext) {
        use super::{Theme, ThemeMode, appearance_changed, apply, asked_mode, load};
        use gpui::WindowAppearance;

        let root = tempfile::tempdir().unwrap();
        let package = |name| {
            let path = baude_bundled_themes::package(root.path(), name).unwrap();
            load(Some(&path)).unwrap()
        };
        let xp = package("XP");
        let ice = package("IceWM");
        cx.update(|cx| {
            gpui_kit::theme::init(cx);
            apply(&xp, ThemeMode::Light, None, cx).unwrap();
        });
        let handle = cx.add_window(|_, _| gpui::EmptyView);
        handle.update(cx, |_, window, cx| {
            appearance_changed(WindowAppearance::Dark, window, cx);
            assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
            assert_eq!(asked_mode(cx), ThemeMode::Dark);
            // Settings uses the requested mode even when XP could only show light.
            apply(&ice, asked_mode(cx), Some(window), cx).unwrap();
            assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);

            // Baude and standalone Emission use the same appearance handler.
            let dark = Theme::global(cx).background;
            appearance_changed(WindowAppearance::Light, window, cx);
            assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
            assert_ne!(Theme::global(cx).background, dark);
            appearance_changed(WindowAppearance::Dark, window, cx);
            assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
            assert_eq!(Theme::global(cx).background, dark);
        }).unwrap();
    }

    #[gpui::test]
    fn a_terminal_takes_the_themes_colours_but_not_defaults(cx: &mut gpui::TestAppContext) {
        use super::{Theme, ThemeMode, apply, load, shown_name, terminal};

        let paper = |css| baude_theme::Theme::from_files("Paper", Some(css), None).unwrap();
        let plain = paper("@define-color window_bg_color #ffeedd;");
        let named = paper("@define-color terminal_bg_color #102030;");
        cx.update(|cx| {
            gpui_kit::theme::init(cx);
            apply(&load(None).unwrap(), ThemeMode::Light, None, cx).unwrap();
            assert_eq!((terminal(cx), shown_name(cx)), (None, None));
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                apply(&plain, mode, None, cx).unwrap();
                let theme = Theme::global(cx);
                assert_eq!(terminal(cx), Some((theme.foreground, theme.background)));
                assert_eq!(shown_name(cx).as_deref(), Some("Paper"));
                // (the ground it names; its words still the window's)
                apply(&named, mode, None, cx).unwrap();
                let ground = crate::skin::hsla(baude_theme::Color([0x10, 0x20, 0x30, 0xff]));
                assert_eq!(terminal(cx), Some((Theme::global(cx).foreground, ground)));
            }
        });
    }

    #[test]
    fn a_theme_picked_that_cant_be_read_is_default_at_the_start() {
        let root = tempfile::tempdir().unwrap();
        let bad = root.path().join("bad.baudetheme");
        std::fs::write(&bad, "not a package").unwrap();
        assert_eq!(super::or_default(Some(&bad), Some(&bad), "test").unwrap().name, "Default");
        // (one asked for on the command line isn't passed over)
        assert!(super::or_default(Some(&bad), None, "test").is_err());
        // (nor is one whose words are all but its background's colour drawn)
        let faint = root.path().join("Faint");
        std::fs::create_dir(&faint).unwrap();
        let drawn = |words: &str, ground: &str| {
            let colour = |hex: &str| serde_json::json!({"$value": {"hex": hex}});
            // (the window's own ground isn't what the words are drawn on: frame and inside are)
            let light = serde_json::json!({"libadwaita": {"window_fg_color": colour(words), "window_bg_color": colour("#808080")},
                "baude": {"frame": colour(ground), "inside": colour(ground)}});
            let tokens = serde_json::json!({"modifiers": {"theme": {"contexts": {"light": [light]}}}});
            std::fs::write(faint.join("tokens.json"), tokens.to_string()).unwrap();
            super::or_default(Some(&faint), Some(&faint), "test").unwrap().name
        };
        assert_eq!(drawn("#f0f0f0", "#fafafa"), "Default");
        assert_eq!(drawn("#101010", "#202020"), "Default");
        assert_eq!(drawn("#303030", "#fafafa"), "Faint");
        assert_eq!(drawn("#808080", "#fafafa"), "Faint");
    }

    #[gpui::test]
    fn a_theme_shown_for_a_look_goes_as_another_is_picked(cx: &mut gpui::TestAppContext) {
        use super::{drawn, preview, previewed, written};
        cx.update(|cx| {
            assert_eq!(drawn(Some("XP"), cx).name.as_deref(), Some("XP"));
            preview(Some("Sepia"), Some("XP"), cx);
            assert_eq!(previewed(Some("XP"), cx).as_deref(), Some("Sepia"));
            let before = drawn(Some("XP"), cx);
            written(cx);
            assert!(before.name.as_deref() == Some("Sepia") && drawn(Some("XP"), cx) != before);
            assert_eq!((drawn(None, cx).name, previewed(None, cx)), (None, None));
            // (another picked in Settings: the look's over, and doesn't come back with the first)
            super::preview_over(None, || Some("XP".into()), cx);
            assert!(previewed(Some("XP"), cx).is_some(), "a window that hasn't heard yet");
            super::preview_over(None, || None, cx);
            assert_eq!(drawn(Some("XP"), cx).name.as_deref(), Some("XP"));
        });
    }

    #[test]
    fn a_length_is_read_from_the_tokens() {
        assert_eq!((super::px("gap.inside"), super::px("no.such")), (6., 0.));
    }

    #[test]
    fn a_font_that_cant_be_read_leaves_the_others_in() {
        let mut added = Vec::new();
        let failed = add_each(vec!["regular", "bad weight", "bold"], |font| {
            if font == "bad weight" {
                return Err("parse error".into());
            }
            added.push(font);
            Ok(())
        });
        assert_eq!(added, ["regular", "bold"]);
        assert_eq!(failed, [(1, "parse error".to_owned())]);
    }
}
