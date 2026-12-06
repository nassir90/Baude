//! The app-wide guarantees the chat's chrome rests on, shared by both frontends: what the desktop's GTK theme says
//! (GTK_THEME: its colours, corners and title bar kept, #199, #216, #225, #274, #285), whether popovers draw flat for an
//! X11 compositor's own shadow (#181), menus that open on press and pick on release (#196, #509), animation frames
//! shared and stopped at rest (#559), still pictures decoded once, shared and scaled (#742), and the process's memory
//! for the debug report (#435). The banners, find, update bar, menus, dialogs, tiles, tabs, shortcuts and
//! notifications have modules of their own: banners, find, update_bar, session_menu, groups, dialogs, tiles, tabs,
//! shortcuts, notify.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// One request to a host and its first reply (an error reply is a reply too), within 30 s.
pub async fn ask(
    client: &crate::connection::Client,
    request: serde_json::Value,
) -> Result<serde_json::Value, crate::connection::Error> {
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut replies = client.request(request).await?;
        replies.recv().await
    })
    .await
    .map_err(|_| crate::connection::Error::Timeout)?
}

/// The GTK theme asked for (GTK_THEME, its ":dark" variant split off), if any but Adwaita's own.
pub fn gtk_theme() -> Option<(String, bool)> {
    let theme = std::env::var("GTK_THEME").ok()?;
    let (name, variant) = theme.split_once(':').unwrap_or((&theme, ""));
    (!name.is_empty()
        && !name.eq_ignore_ascii_case("adwaita")
        && !name.eq_ignore_ascii_case("default"))
    .then(|| (name.to_owned(), variant.eq_ignore_ascii_case("dark")))
}

/// Where a GTK theme's GTK 4 stylesheet is (~/.themes, ~/.local/share/themes, the data dirs' themes).
pub fn gtk_theme_css(name: &str, dark: bool) -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".themes"));
        roots.push(home.join(".local/share/themes"));
    }
    let data =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    roots.extend(
        data.split(':')
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join("themes")),
    );
    let files: &[&str] = if dark {
        &["gtk-4.0/gtk-dark.css", "gtk-4.0/gtk.css"]
    } else {
        &["gtk-4.0/gtk.css"]
    };
    roots
        .iter()
        .flat_map(|root| files.iter().map(move |f| root.join(name).join(f)))
        .find(|p| p.is_file())
}

/// A theme's named colours (@define-color name value;), as hex or rgb()/rgba() text resolved to (r, g, b, a) in 0..1;
/// colours named after others resolved through them.
pub fn theme_colors(css: &str) -> HashMap<String, [f32; 4]> {
    let mut raw: HashMap<String, String> = HashMap::new();
    for line in css.split(';') {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("@define-color") {
            let mut parts = rest.trim().splitn(2, char::is_whitespace);
            if let (Some(name), Some(value)) = (parts.next(), parts.next()) {
                raw.insert(name.to_owned(), value.trim().to_owned());
            }
        }
    }
    let mut out = HashMap::new();
    for name in raw.keys() {
        let mut value = raw[name].as_str();
        for _ in 0..8 {
            match value.strip_prefix('@').and_then(|n| raw.get(n)) {
                Some(next) => value = next,
                None => break,
            }
        }
        if let Some(rgba) = parse_color(value) {
            out.insert(name.clone(), rgba);
        }
    }
    out
}

/// "#rgb", "#rrggbb", "#rrggbbaa", "rgb(…)", "rgba(…)" as (r, g, b, a) in 0..1.
pub fn parse_color(text: &str) -> Option<[f32; 4]> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let n = |s: &str| u8::from_str_radix(s, 16).ok().map(|v| v as f32 / 255.0);
        return match hex.len() {
            3 => {
                let d: Vec<f32> = hex.chars().filter_map(|c| n(&format!("{c}{c}"))).collect();
                (d.len() == 3).then(|| [d[0], d[1], d[2], 1.0])
            }
            6 | 8 => Some([
                n(&hex[0..2])?,
                n(&hex[2..4])?,
                n(&hex[4..6])?,
                if hex.len() == 8 { n(&hex[6..8])? } else { 1.0 },
            ]),
            _ => None,
        };
    }
    let inner = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    match parts.as_slice() {
        [r, g, b] => Some([r / 255.0, g / 255.0, b / 255.0, 1.0]),
        [r, g, b, a] => Some([r / 255.0, g / 255.0, b / 255.0, *a]),
        _ => None,
    }
}

/// libadwaita's colour names mapped to a GTK theme's (#216): what each of Adwaita's is called in a theme written for
/// GTK 3 (theme_bg_color…), so views, dialogs and accents take the theme's colours.
pub const ADW_TO_GTK: [(&str, &str); 12] = [
    ("window_bg_color", "theme_bg_color"),
    ("window_fg_color", "theme_fg_color"),
    ("view_bg_color", "theme_base_color"),
    ("view_fg_color", "theme_text_color"),
    ("accent_bg_color", "theme_selected_bg_color"),
    ("accent_fg_color", "theme_selected_fg_color"),
    ("accent_color", "theme_selected_bg_color"),
    ("headerbar_bg_color", "theme_bg_color"),
    ("headerbar_fg_color", "theme_fg_color"),
    ("card_bg_color", "theme_base_color"),
    ("dialog_bg_color", "theme_bg_color"),
    ("popover_bg_color", "theme_base_color"),
];

/// The stylesheet that maps Adwaita's colour names to the theme's (only those the theme defines), for GTK.
pub fn adw_mapping_css(colors: &HashMap<String, [f32; 4]>) -> String {
    ADW_TO_GTK
        .iter()
        .filter(|(_, theirs)| colors.contains_key(*theirs))
        .map(|(ours, theirs)| format!("@define-color {ours} @{theirs};\n"))
        .collect()
}

/// Whether the theme's window background is dark (light/dark follows the theme).
pub fn is_dark(rgba: [f32; 4]) -> bool {
    0.2126 * rgba[0] + 0.7152 * rgba[1] + 0.0722 * rgba[2] < 0.5
}

/// X11 with a compositor that draws its own popup shadows (picom, compton, xcompmgr): popovers drawn flat, square,
/// with a 1px edge, so its shadow fits (#181). names: the processes running.
pub fn flat_popovers<'a>(x11: bool, names: impl IntoIterator<Item = &'a str>) -> bool {
    x11 && names
        .into_iter()
        .any(|n| matches!(n.trim(), "picom" | "compton" | "xcompmgr"))
}

/// The processes running (their names, from /proc), for flat_popovers; none where there's no /proc.
pub fn process_names() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .chars()
                .all(|c| c.is_ascii_digit())
        })
        .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
        .map(|s| s.trim().to_owned())
        .collect()
}

/// Running under X11 (not Wayland).
pub fn x11() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_some()
}

/// A menu or dropdown opened on press (#196): held, the item under the pointer lit; let go over an item, it's
/// picked; let go where it was pressed (a click), it stays open for a pick by click.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PressPick {
    pressed_at: Option<(f32, f32)>,
    pub lit: Option<usize>,
    /// Dragged past the slop since the press: a release picks.
    dragged: bool,
}

/// What a release does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// Stays open (a click on the button).
    Stay,
    Pick(usize),
    /// Let go outside any item after a drag: shut.
    Close,
}

impl PressPick {
    const SLOP: f32 = 4.0;

    /// The button pressed: open now.
    pub fn press(&mut self, x: f32, y: f32) {
        *self = Self {
            pressed_at: Some((x, y)),
            lit: None,
            dragged: false,
        };
    }

    /// The pointer moved while held, over item (if any).
    pub fn motion(&mut self, x: f32, y: f32, item: Option<usize>) {
        if let Some((px, py)) = self.pressed_at
            && ((x - px).powi(2) + (y - py).powi(2)).sqrt() > Self::SLOP
        {
            self.dragged = true;
        }
        if self.pressed_at.is_some() {
            self.lit = item;
        }
    }

    pub fn release(&mut self, item: Option<usize>) -> Release {
        let held = self.pressed_at.take().is_some();
        let out = match (item, self.dragged) {
            (Some(i), true) if held => Release::Pick(i),
            (None, true) if held => Release::Close,
            _ => Release::Stay,
        };
        self.dragged = false;
        out
    }
}

/// How fast what shows something working moves (#559): a working dot's pulse 10 a second, a spinner 20.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Motion {
    Dots,
    Spinner,
}

impl Motion {
    pub fn every(self) -> Duration {
        match self {
            Self::Dots => Duration::from_millis(100),
            Self::Spinner => Duration::from_millis(50),
        }
    }
}

/// Shared animation frames (#559): a frame is wanted only while something on screen moves, the window's in front and
/// someone's at the machine; at rest nothing's drawn frame after frame.
#[derive(Debug, Default)]
pub struct Frames {
    movers: HashMap<Motion, usize>,
    last: HashMap<Motion, Option<Instant>>,
}

impl Frames {
    /// Something moving of this kind came on screen (or went: on false).
    pub fn moving(&mut self, motion: Motion, on: bool) {
        let n = self.movers.entry(motion).or_default();
        if on {
            *n += 1;
        } else {
            *n = n.saturating_sub(1);
        }
    }

    /// Whether to draw a frame now for motion: something of it's on screen, the window shown and in front, someone
    /// there, and its time's come.
    pub fn due(&mut self, motion: Motion, visible: bool, now: Instant) -> bool {
        if self.movers.get(&motion).copied().unwrap_or(0) == 0 || !visible {
            return false;
        }
        let last = self.last.entry(motion).or_default();
        if last.is_some_and(|at| now.duration_since(at) < motion.every()) {
            return false;
        }
        *last = Some(now);
        true
    }

    /// Whether any timer's wanted at all (none at rest).
    pub fn wanted(&self, visible: bool) -> bool {
        visible && self.movers.values().any(|n| *n > 0)
    }
}

/// The longest side a still is kept at (Inbox stills, Bot pictures: #742).
pub const STILL_MAX: u32 = 1100;

/// A still decoded: RGBA pixels and size.
#[derive(Debug)]
pub struct Still {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Stills decoded once, shared and scaled to at most STILL_MAX (#742), by the bytes' key (a URL, a hash).
#[derive(Debug, Default, Clone)]
pub struct Stills {
    cache: Arc<Mutex<HashMap<String, Arc<Still>>>>,
}

impl Stills {
    /// The still for key, decoded (off the main loop) the first time from bytes().
    pub fn get(&self, key: &str, bytes: impl FnOnce() -> Option<Vec<u8>>) -> Option<Arc<Still>> {
        if let Some(still) = self.cache.lock().ok()?.get(key) {
            return Some(Arc::clone(still));
        }
        let img = image::load_from_memory(&bytes()?).ok()?;
        let img = if img.width().max(img.height()) > STILL_MAX {
            img.resize(STILL_MAX, STILL_MAX, image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let rgba = img.to_rgba8();
        let still = Arc::new(Still {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        });
        self.cache
            .lock()
            .ok()?
            .insert(key.to_owned(), Arc::clone(&still));
        Some(still)
    }

    pub fn len(&self) -> usize {
        self.cache.lock().map_or(0, |c| c.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Those no window shows any more let go of.
    pub fn keep(&self, keys: &std::collections::HashSet<String>) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|k, _| keys.contains(k));
        }
    }
}

/// The process's resident memory in bytes, for the debug report (#435).
pub fn resident_memory() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * 4096)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .ok()?;
        let kb: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(kb * 1024)
    }
}

/// The debug report's memory line.
pub fn memory_line() -> String {
    match resident_memory() {
        Some(bytes) => format!("memory: {:.1} MB resident", bytes as f64 / 1_048_576.0),
        None => "memory: unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_colours_resolve() {
        let css = "@define-color theme_bg_color #c0c0c0; @define-color theme_base_color @theme_bg_color;\
                   @define-color theme_selected_bg_color rgb(0, 0, 128);";
        let colors = theme_colors(css);
        let g = 192.0 / 255.0;
        assert_eq!(colors["theme_base_color"], [g, g, g, 1.0]);
        assert!(is_dark(colors["theme_selected_bg_color"]));
        let mapping = adw_mapping_css(&colors);
        assert!(mapping.contains("@define-color window_bg_color @theme_bg_color;"));
        assert!(!mapping.contains("theme_fg_color"));
    }

    #[test]
    fn compositors_flatten_popovers() {
        assert!(flat_popovers(true, ["bash", "picom"]));
        assert!(!flat_popovers(false, ["picom"]));
        assert!(!flat_popovers(true, ["mutter"]));
    }

    #[test]
    fn press_then_release() {
        let mut pick = PressPick::default();
        pick.press(0.0, 0.0);
        assert_eq!(pick.release(None), Release::Stay);
        pick.press(0.0, 0.0);
        pick.motion(0.0, 30.0, Some(2));
        assert_eq!(pick.lit, Some(2));
        assert_eq!(pick.release(Some(2)), Release::Pick(2));
    }

    #[test]
    fn no_frames_at_rest() {
        let mut frames = Frames::default();
        let now = Instant::now();
        assert!(!frames.wanted(true));
        assert!(!frames.due(Motion::Dots, true, now));
        frames.moving(Motion::Dots, true);
        assert!(frames.due(Motion::Dots, true, now));
        assert!(!frames.due(Motion::Dots, true, now + Duration::from_millis(50)));
        assert!(frames.due(Motion::Dots, true, now + Duration::from_millis(120)));
        assert!(!frames.due(Motion::Dots, false, now + Duration::from_millis(400)));
        frames.moving(Motion::Dots, false);
        assert!(!frames.wanted(true));
    }

    #[test]
    fn stills_are_scaled_and_shared() {
        let img = image::RgbaImage::new(2200, 100);
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let bytes = png.into_inner();
        let stills = Stills::default();
        let a = stills.get("k", || Some(bytes.clone())).unwrap();
        assert_eq!(a.width, STILL_MAX);
        let b = stills.get("k", || None).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(resident_memory().is_some_and(|m| m > 0));
    }
}
