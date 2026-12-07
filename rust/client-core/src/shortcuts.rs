//! The main window's keys and the chat's zoom (Shortcuts.region; baudewindow.BaudeWindow.__init__, widgets.zoom_keys,
//! first_keys, windowview.set_zoom, windowproc.on_ctrl_scroll): one table both frontends read a key press through, so
//! Esc, Ctrl+N, Ctrl+B / F9, Ctrl+Alt+B, Ctrl+F, Ctrl +/−/0, Ctrl+W and the Alt arrows do the same in each. On a Mac
//! ⌘ stands for Ctrl where the schema says (Settings, Feedback, zoom, find, palette, close tab) and the Alt arrows are
//! ⌥⌘. Window keys a text box binds itself (macOS's Emacs keys: Ctrl+B, Ctrl+F) are taken before the box sees them.

use crate::copy::say;

pub const ZOOM_MIN: f64 = 0.6;
pub const ZOOM_MAX: f64 = 2.5;
pub const ZOOM_STEP: f64 = 0.1;
/// A burst of zoom presses lays the chat out once, a held key every 60 ms.
pub const ZOOM_APPLY_MS: u64 = 60;
/// The zoom toast's time.
pub const ZOOM_TOAST_S: u64 = 1;

/// What a key does in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shortcut {
    /// Esc: stop the running turn (in the box), else close what's open over the chat (the find bar).
    Escape,
    Send,
    NewChat,
    /// Ctrl+O: the sidebar shown, its search focused.
    FocusSearch,
    ToggleSidebar,
    TogglePanel,
    Meta,
    MetaShell,
    Rename,
    Settings,
    Feedback,
    Palette,
    Find,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    CloseTab,
    Back,
    Forward,
    Up,
    /// Ctrl+Shift+Enter: the chat alone, and back.
    Maximise,
}

/// A key press, as both frontends say it: the key's name lowercased ("n", "f9", "plus", "equal", "minus", "0",
/// "kp_add", "left", "return", "escape", "slash", "comma", "period"), and the modifiers held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Press<'a> {
    pub key: &'a str,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// ⌘ (GTK calls it Meta; GPUI, platform).
    pub meta: bool,
    /// Running on a Mac.
    pub mac: bool,
    /// The focus is on a sidebar row (F2 renames it).
    pub on_row: bool,
    /// The focus is in the chat's box (Ctrl+Enter sends there).
    pub in_box: bool,
}

/// What a key press does, if anything (the window's shortcuts).
pub fn resolve(press: &Press) -> Option<Shortcut> {
    use Shortcut::*;
    let key = press.key;
    // ⌘ on a Mac where stated, Ctrl everywhere else (and Ctrl on a Mac too for those GTK binds with Control)
    let primary = press.ctrl || press.mac && press.meta;
    let plain = !press.ctrl && !press.alt && !press.meta;
    match key {
        "escape" if plain => return Some(Escape),
        "f9" if plain => return Some(ToggleSidebar),
        "f2" if plain && press.on_row => return Some(Rename),
        _ => {}
    }
    // the Alt arrows (⌥⌘ on a Mac)
    let alt_arrows = if press.mac {
        press.alt && press.meta
    } else {
        press.alt && !press.ctrl
    };
    if alt_arrows {
        match key {
            "left" => return Some(Back),
            "right" => return Some(Forward),
            "up" => return Some(Up),
            _ => {}
        }
    }
    if !primary {
        return None;
    }
    Some(match key {
        "return" | "kp_enter" if press.shift => Maximise,
        "return" | "kp_enter" if press.in_box => Send,
        "b" if press.alt && press.ctrl => TogglePanel,
        "b" if press.ctrl && !press.alt => ToggleSidebar,
        "n" if press.ctrl => NewChat,
        "o" if press.ctrl => FocusSearch,
        "m" if press.ctrl => Meta,
        "slash" if press.ctrl => MetaShell,
        "comma" => Settings,
        "period" => Feedback,
        "k" => Palette,
        "f" => Find,
        "w" => CloseTab,
        "plus" | "equal" | "kp_add" => ZoomIn,
        "minus" | "underscore" | "kp_subtract" => ZoomOut,
        "0" | "kp_0" => ZoomReset,
        _ => return None,
    })
}

/// The keys taken before the focused widget sees them (widgets.first_keys): those a text box binds itself.
pub fn taken_first(shortcut: Shortcut) -> bool {
    matches!(shortcut, Shortcut::ToggleSidebar | Shortcut::Find)
}

/// A zoom factor as the toast writes it, its trailing zeros dropped but one: 1.0, 1.2, 1.25.
pub fn fmt_scale(zoom: f64) -> String {
    let text = format!("{zoom:.2}");
    let text = text.trim_end_matches('0');
    if text.ends_with('.') {
        format!("{text}0")
    } else {
        text.to_owned()
    }
}

/// The zoom toast's words.
pub fn zoom_toast(zoom: f64) -> String {
    format!("Chat zoom {}", fmt_scale(zoom))
}

/// The chat's zoom, kept in settings.json ("zoom"; Ctrl+0 goes back to "zoom_default", else 1.0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom {
    pub zoom: f64,
    pub default: f64,
    /// Touchpad deltas adding up to a step.
    wheel: f64,
    /// Its key in settings.json ("zoom"; a code tab's "code_zoom").
    key: &'static str,
    /// A touchpad's pixels a step (the chat's 60; code's 50: CodeView.zoom_scroll).
    per_step: f64,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            default: 1.0,
            wheel: 0.0,
            key: "zoom",
            per_step: 60.0,
        }
    }
}

fn clamp(zoom: f64) -> f64 {
    (zoom.clamp(ZOOM_MIN, ZOOM_MAX) * 100.0).round() / 100.0
}

impl Zoom {
    pub fn from_settings(settings: &crate::state::Settings) -> Self {
        let get = |k: &str| settings.0.get(k).and_then(serde_json::Value::as_f64);
        let default = get("zoom_default").map_or(1.0, clamp);
        Self {
            zoom: get("zoom").map_or(default, clamp),
            default,
            ..Self::default()
        }
    }

    /// Code tabs' zoom, every one's, apart from the chat's (CodeView.set_zoom: "code_zoom"; Ctrl+0 back to 100%).
    pub fn code(settings: &crate::state::Settings) -> Self {
        let zoom = settings.0.get("code_zoom").and_then(serde_json::Value::as_f64).map_or(1.0, clamp);
        Self { zoom, key: "code_zoom", per_step: 50.0, ..Self::default() }
    }

    /// Set to zoom (clamped); whether it changed.
    pub fn set(&mut self, zoom: f64) -> bool {
        let zoom = clamp(zoom);
        let changed = zoom != self.zoom;
        self.zoom = zoom;
        changed
    }

    /// A zoom key; whether it changed.
    pub fn key(&mut self, shortcut: Shortcut) -> bool {
        match shortcut {
            Shortcut::ZoomIn => self.set(self.zoom + ZOOM_STEP),
            Shortcut::ZoomOut => self.set(self.zoom - ZOOM_STEP),
            Shortcut::ZoomReset => self.set(self.default),
            _ => false,
        }
    }

    /// Ctrl + scroll: a wheel click a step, a touchpad's deltas (pixels) adding up to steps (60 px a step); down zooms
    /// out. Whether it changed.
    pub fn scroll(&mut self, dy: f64, wheel_unit: bool) -> bool {
        if dy == 0.0 {
            return false;
        }
        let per_step = if wheel_unit { 1.0 } else { self.per_step };
        if self.wheel * dy < 0.0 {
            self.wheel = 0.0;
        }
        self.wheel += dy / per_step;
        let steps = (self.wheel * 1e6).round() / 1e6;
        let steps = steps.trunc();
        if steps == 0.0 {
            return false;
        }
        self.wheel -= steps;
        self.set(self.zoom - steps * ZOOM_STEP)
    }

    /// The change to settings.json that keeps it.
    pub fn saved(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut changes = serde_json::Map::new();
        changes.insert(self.key.into(), serde_json::json!(self.zoom));
        changes
    }
}

/// The window's title: "Baude", or "Baude — <chat name>".
pub fn window_title(chat: Option<&str>) -> String {
    match chat.filter(|t| !t.is_empty()) {
        Some(title) => format!("Baude — {title}"),
        None => "Baude".into(),
    }
}

/// The tooltips that name a key (the sidebar's and the side panel's toggles).
pub fn sidebar_tip() -> String {
    say("window.sidebar_tip", &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &str) -> Press<'_> {
        Press {
            key,
            ..Default::default()
        }
    }

    #[test]
    fn keys() {
        assert_eq!(
            resolve(&Press {
                ctrl: true,
                ..press("n")
            }),
            Some(Shortcut::NewChat)
        );
        assert_eq!(
            resolve(&Press {
                ctrl: true,
                alt: true,
                ..press("b")
            }),
            Some(Shortcut::TogglePanel)
        );
        assert_eq!(resolve(&press("f9")), Some(Shortcut::ToggleSidebar));
        assert_eq!(resolve(&press("escape")), Some(Shortcut::Escape));
        assert_eq!(
            resolve(&Press {
                meta: true,
                mac: true,
                ..press("f")
            }),
            Some(Shortcut::Find)
        );
        assert_eq!(
            resolve(&Press {
                meta: true,
                mac: true,
                ..press("equal")
            }),
            Some(Shortcut::ZoomIn)
        );
        assert_eq!(
            resolve(&Press {
                alt: true,
                ..press("left")
            }),
            Some(Shortcut::Back)
        );
        assert_eq!(
            resolve(&Press {
                alt: true,
                meta: true,
                mac: true,
                ..press("right")
            }),
            Some(Shortcut::Forward)
        );
        assert_eq!(resolve(&press("f2")), None);
        assert_eq!(
            resolve(&Press {
                on_row: true,
                ..press("f2")
            }),
            Some(Shortcut::Rename)
        );
        assert!(taken_first(Shortcut::Find));
    }

    #[test]
    fn zoom_steps_and_clamps() {
        let mut zoom = Zoom::default();
        assert!(zoom.key(Shortcut::ZoomIn));
        assert_eq!(zoom.zoom, 1.1);
        for _ in 0..30 {
            zoom.key(Shortcut::ZoomIn);
        }
        assert_eq!(zoom.zoom, ZOOM_MAX);
        zoom.key(Shortcut::ZoomReset);
        assert_eq!(zoom.zoom, 1.0);
        assert!(!zoom.scroll(30.0, false));
        assert!(zoom.scroll(30.0, false));
        assert_eq!(zoom.zoom, 0.9);
        assert!(zoom.scroll(-1.0, true));
        assert_eq!(zoom.zoom, 1.0);
        assert_eq!(fmt_scale(1.0), "1.0");
        assert_eq!(fmt_scale(1.25), "1.25");
        assert_eq!(zoom_toast(1.4), "Chat zoom 1.4");
        assert_eq!(window_title(Some("x")), "Baude — x");
    }
}
