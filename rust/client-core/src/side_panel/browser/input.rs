//! What's done on a streamed page, as the Browser page sends it (browserpane.BrowserPane.input and friends): one
//! gesture for press, move and let go (a click or a drag, as it turns out), presses counted into double and triple
//! clicks, keys made text or key presses, a wheel's turns merged, points of the picture made the page's.

use std::collections::BTreeMap;

use serde::Serialize;

/// A typed Emission browser call sent from the Browser pane.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PaneCall {
    /// The page in front as a PDF, its bytes sent back (data: Control.save_pdf, as Emission's own Save as PDF…).
    SavePdf { tab: Option<String>, data: bool },
    ExitNodes,
    ExitNode { node: String },
    Hover {
        tab: Option<String>,
        x: f64,
        y: f64,
        css: bool,
    },
    Click {
        tab: Option<String>,
        x: f64,
        y: f64,
        css: bool,
        press: u32,
        button: &'static str,
        modifiers: Vec<&'static str>,
    },
    Drag {
        tab: Option<String>,
        path: Vec<[f64; 2]>,
        css: bool,
    },
    Scroll {
        tab: Option<String>,
        x: f64,
        y: f64,
        css: bool,
        dx: i64,
        dy: i64,
    },
    Navigate {
        url: String,
        tab: Option<String>,
    },
    NewTab {
        url: String,
    },
    SelectTab {
        tab: String,
    },
    CloseTab {
        tab: String,
    },
    AnswerPrompt {
        id: String,
        accept: bool,
        #[serde(flatten)]
        fields: BTreeMap<String, String>,
    },
    Resize {
        #[serde(skip_serializing_if = "Option::is_none")]
        width: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        height: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fit: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        restore: Option<bool>,
    },
    Copy {
        tab: Option<String>,
        cut: bool,
    },
    Key {
        tab: Option<String>,
        keys: String,
    },
    Paste {
        tab: Option<String>,
        text: String,
    },
    Type {
        tab: Option<String>,
        text: String,
        anywhere: bool,
    },
}

impl PaneCall {
    pub fn op(&self) -> &'static str {
        match self {
            PaneCall::SavePdf { .. } => "save_pdf",
            PaneCall::ExitNodes => "exit_nodes",
            PaneCall::ExitNode { .. } => "exit_node",
            PaneCall::Hover { .. } => "hover",
            PaneCall::Click { .. } => "click",
            PaneCall::Drag { .. } => "drag",
            PaneCall::Scroll { .. } => "scroll",
            PaneCall::Navigate { .. } => "navigate",
            PaneCall::NewTab { .. } => "new_tab",
            PaneCall::SelectTab { .. } => "select_tab",
            PaneCall::CloseTab { .. } => "close_tab",
            PaneCall::AnswerPrompt { .. } => "answer_prompt",
            PaneCall::Resize { .. } => "resize",
            PaneCall::Copy { .. } => "copy",
            PaneCall::Key { .. } => "key",
            PaneCall::Paste { .. } => "paste",
            PaneCall::Type { .. } => "type",
        }
    }
}

/// The pointer still this long over the page: it hovers there.
pub const HOVER_MS: u64 = 300;
/// Characters typed this close together: sent as one.
pub const TYPE_MS: u64 = 60;
/// A wheel's or a trackpad's turns this close together: one scroll.
pub const SCROLL_MS: u64 = 50;
/// The page shown at a new size: the frames asked for at it this long after.
pub const SIZE_MS: u64 = 250;
/// A press moved this far before it's let go: a drag, not a click.
pub const DRAG_PX: f64 = 5.;
/// A press again this soon, this near: counted with the last (a double or triple click).
pub const CLICK_S: f64 = 0.45;
pub const CLICK_PX: f64 = 6.;

/// Where a frame of fw by fh pixels is drawn in a picture pw by ph (kept in proportion, centred): its offset and
/// scale.
pub fn fit(frame: (f64, f64), picture: (f64, f64)) -> Option<(f64, f64, f64)> {
    let ((fw, fh), (pw, ph)) = (frame, picture);
    if fw <= 0. || fh <= 0. || pw <= 0. || ph <= 0. {
        return None;
    }
    let s = (pw / fw).min(ph / fh);
    Some(((pw - fw * s) / 2., (ph - fh * s) / 2., s))
}

/// A point of the picture as the page's (CSS pixels), or None off it (BrowserPane.to_page).
pub fn to_page(
    point: (f64, f64),
    frame: (f64, f64),
    picture: (f64, f64),
    view: Option<(f64, f64)>,
) -> Option<(f64, f64)> {
    let (ox, oy, s) = fit(frame, picture)?;
    let (fx, fy) = ((point.0 - ox) / s, (point.1 - oy) / s);
    if !(0. ..=frame.0).contains(&fx) || !(0. ..=frame.1).contains(&fy) {
        return None;
    }
    let (vw, vh) = view.unwrap_or(frame);
    let round = |v: f64| (v * 10.).round() / 10.;
    Some((round(fx * vw / frame.0), round(fy * vh / frame.1)))
}

/// Which mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    pub fn name(self) -> &'static str {
        match self {
            Button::Left => "left",
            Button::Middle => "middle",
            Button::Right => "right",
        }
    }
}

/// Modifiers held, as Emission names them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

impl Mods {
    pub fn names(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (on, name) in [
            (self.shift, "shift"),
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.cmd, "cmd"),
        ] {
            if on {
                out.push(name);
            }
        }
        out
    }

    fn without_shift(self) -> Vec<&'static str> {
        Mods {
            shift: false,
            ..self
        }
        .names()
    }
}

/// One press, as it moves, till it's let go (Gtk.GestureDrag's): its path, picture points.
#[derive(Clone, Debug)]
pub struct Press {
    pub path: Vec<(f64, f64)>,
    pub button: Button,
    pub mods: Mods,
}

impl Press {
    pub fn new(at: (f64, f64), button: Button, mods: Mods) -> Self {
        Self {
            path: vec![at],
            button,
            mods,
        }
    }

    /// Moved to at: a point of a drag's path once it's gone more than DRAG_PX.
    pub fn moved(&mut self, at: (f64, f64)) {
        let (x0, y0) = self.path[0];
        if self.path.len() > 1 || (at.0 - x0).abs() > DRAG_PX || (at.1 - y0).abs() > DRAG_PX {
            self.path.push(at);
        }
    }

    pub fn is_drag(&self) -> bool {
        self.path.len() > 1 && self.button == Button::Left
    }

    /// A drag's path, at most about 20 points of it (its shape kept), as the page's points.
    pub fn drag_path(&self, to_page: impl Fn((f64, f64)) -> Option<(f64, f64)>) -> Vec<(f64, f64)> {
        let step = (self.path.len() / 20).max(1);
        let mut points: Vec<(f64, f64)> = self.path.iter().step_by(step).copied().collect();
        points.push(*self.path.last().unwrap());
        points.into_iter().filter_map(to_page).collect()
    }
}

/// Presses counted: a second or third in one place, quickly, is a double or triple click.
#[derive(Clone, Debug, Default)]
pub struct Clicks {
    last: Option<(f64, (f64, f64), u32)>,
}

impl Clicks {
    /// A press at (picture point) at time now (seconds): its count.
    pub fn press(&mut self, at: (f64, f64), now: f64) -> u32 {
        let n = match self.last {
            Some((when, where_, count))
                if (where_.0 - at.0).abs() < CLICK_PX
                    && (where_.1 - at.1).abs() < CLICK_PX
                    && now - when < CLICK_S =>
            {
                count + 1
            }
            _ => 1,
        };
        self.last = Some((now, at, n));
        n
    }
}

/// The calls a press makes once it's let go: a drag, a click, or nothing (off the page).
pub fn release_call(
    press: &Press,
    clicks: &mut Clicks,
    now: f64,
    tab: Option<&str>,
    to_page: impl Fn((f64, f64)) -> Option<(f64, f64)>,
) -> Option<PaneCall> {
    if press.is_drag() {
        let points = press.drag_path(&to_page);
        if points.len() >= 2 {
            let path = points.into_iter().map(|(x, y)| [x, y]).collect();
            return Some(PaneCall::Drag {
                tab: tab.map(str::to_owned),
                path,
                css: true,
            });
        }
        return None;
    }
    let at = press.path[0];
    let (x, y) = to_page(at)?;
    let n = clicks.press(at, now);
    Some(PaneCall::Click {
        tab: tab.map(str::to_owned),
        x,
        y,
        css: true,
        press: n,
        button: press.button.name(),
        modifiers: press.mods.names(),
    })
}

/// What a key press on the page is (BrowserPane.keyed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// Text, batched with what's typed close by.
    Text(String),
    /// A key press: Emission's combo ("ctrl+a", "Enter").
    Press(String),
    /// Copy, cut or paste with this machine's clipboard ('c', 'x', 'v').
    Clipboard(char),
    /// Not the page's: let it go on.
    Pass,
}

/// The primary modifier (what copies, cuts and pastes with C, X and V).
pub fn primary_is_cmd() -> bool {
    cfg!(target_os = "macos")
}

/// Emission's name for a named key (GDK's names), or None.
pub fn named(name: &str) -> Option<&'static str> {
    Some(match name {
        "Return" | "KP_Enter" | "enter" => "Enter",
        "BackSpace" | "backspace" => "Backspace",
        "Delete" | "delete" => "Delete",
        "Escape" | "escape" => "Escape",
        "Tab" | "ISO_Left_Tab" | "tab" => "Tab",
        "Left" | "left" => "Left",
        "Right" | "right" => "Right",
        "Up" | "up" => "Up",
        "Down" | "down" => "Down",
        "Home" | "home" => "Home",
        "End" | "end" => "End",
        "Page_Up" | "pageup" => "PageUp",
        "Page_Down" | "pagedown" => "PageDown",
        "space" => "Space",
        _ => return None,
    })
}

/// A key: its name (GDK's, or GPUI's), the character it types (if any), the modifiers held, and whether text's being
/// typed already (a lone space is the Space key, one after text is text).
pub fn key(name: &str, ch: Option<char>, mods: Mods, typing: bool) -> Key {
    let held = mods.without_shift();
    if let Some(c) = ch
        && !c.is_control()
        && held.is_empty()
        && (name != "space" || typing)
    {
        return Key::Text(c.to_string());
    }
    let key = named(name).map(str::to_owned).or_else(|| {
        ch.filter(|_| !held.is_empty())
            .map(|c| c.to_lowercase().to_string())
    });
    let Some(key) = key else {
        return Key::Pass;
    };
    let primary = if primary_is_cmd() { "cmd" } else { "ctrl" };
    if held == [primary] && !mods.shift && matches!(key.as_str(), "c" | "x" | "v") {
        return Key::Clipboard(key.chars().next().unwrap());
    }
    let parts = if named(name).is_some() {
        mods.names()
    } else {
        held
    };
    let mut combo: Vec<&str> = parts;
    combo.push(&key);
    Key::Press(combo.join("+"))
}

/// A wheel's turns since the last scroll was sent.
#[derive(Clone, Debug, Default)]
pub struct Scroll {
    due: (f64, f64),
}

impl Scroll {
    /// A turn: (dx, dy), in lines (wheel: 50 px each) or pixels (a trackpad's).
    pub fn add(&mut self, dx: f64, dy: f64, wheel: bool) {
        let unit = if wheel { 50. } else { 1. };
        self.due.0 += dx * unit;
        self.due.1 += dy * unit;
    }

    /// What's due, taken: the scroll's call at the page point, or None (nothing to scroll, or off the page).
    pub fn take(&mut self, tab: Option<&str>, at: Option<(f64, f64)>) -> Option<PaneCall> {
        let (dx, dy) = (self.due.0.round() as i64, self.due.1.round() as i64);
        self.due = (0., 0.);
        let (x, y) = at?;
        (dx != 0 || dy != 0).then(|| PaneCall::Scroll {
            tab: tab.map(str::to_owned),
            x,
            y,
            css: true,
            dx,
            dy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_map_to_the_page() {
        // (a 800x600 frame in a 400x400 picture: scale 0.5, 100 px bars above and below)
        assert_eq!(
            to_page((200., 200.), (800., 600.), (400., 400.), None),
            Some((400., 300.))
        );
        assert_eq!(to_page((200., 40.), (800., 600.), (400., 400.), None), None);
        assert_eq!(
            to_page((0., 50.), (800., 600.), (400., 400.), Some((400., 300.))),
            Some((0., 0.))
        );
    }

    #[test]
    fn a_short_move_is_a_click_a_long_one_a_drag() {
        let page = |p: (f64, f64)| Some(p);
        let mut clicks = Clicks::default();
        let mut press = Press::new((10., 10.), Button::Left, Mods::default());
        press.moved((12., 13.));
        let call = release_call(&press, &mut clicks, 0., Some("1"), page).unwrap();
        assert_eq!(call.op(), "click");
        let mut press = Press::new((10., 10.), Button::Left, Mods::default());
        for i in 0..100 {
            press.moved((10. + i as f64, 10.));
        }
        let call = release_call(&press, &mut clicks, 1., Some("1"), page).unwrap();
        assert_eq!(call.op(), "drag");
        match call {
            PaneCall::Drag { path, .. } => assert!(path.len() < 45),
            other => panic!("expected drag, got {other:?}"),
        }
    }

    #[test]
    fn presses_count() {
        let mut clicks = Clicks::default();
        assert_eq!(clicks.press((5., 5.), 0.), 1);
        assert_eq!(clicks.press((6., 5.), 0.2), 2);
        assert_eq!(clicks.press((6., 6.), 0.4), 3);
        assert_eq!(clicks.press((6., 6.), 2.0), 1);
        assert_eq!(clicks.press((60., 6.), 2.1), 1);
    }

    #[test]
    fn keys() {
        let none = Mods::default();
        let ctrl = Mods { ctrl: true, ..none };
        assert_eq!(key("a", Some('a'), none, false), Key::Text("a".into()));
        assert_eq!(
            key("space", Some(' '), none, false),
            Key::Press("Space".into())
        );
        assert_eq!(key("space", Some(' '), none, true), Key::Text(" ".into()));
        assert_eq!(
            key("Return", Some('\r'), none, false),
            Key::Press("Enter".into())
        );
        if !primary_is_cmd() {
            assert_eq!(key("c", Some('c'), ctrl, false), Key::Clipboard('c'));
            let shifted = Mods {
                shift: true,
                ..ctrl
            };
            assert_eq!(
                key("C", Some('C'), shifted, false),
                Key::Press("ctrl+c".into())
            );
        }
        assert_eq!(
            key("a", Some('a'), ctrl, false),
            Key::Press("ctrl+a".into())
        );
        assert_eq!(key("F13", None, none, false), Key::Pass);
    }

    #[test]
    fn scroll_merges() {
        let mut s = Scroll::default();
        s.add(0., 1., true);
        s.add(0., 0.5, true);
        let call = s.take(None, Some((1., 2.))).unwrap();
        match call {
            PaneCall::Scroll { dy, .. } => assert_eq!(dy, 75),
            other => panic!("expected scroll, got {other:?}"),
        }
        assert!(s.take(None, Some((1., 2.))).is_none());
    }
}
