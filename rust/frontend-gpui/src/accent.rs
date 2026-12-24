//! A theme belongs to the GPUI app. All its windows share one accent and
//! one transition, even when several settings watchers report the same save.
use std::time::Duration;

use gpui::{App, Global, Hsla, Task};
use gpui_kit::{ActiveTheme, Theme, theme::ThemeColor};

use crate::settings_ui::accent_hsla;

const FADE: Duration = Duration::from_millis(200);

struct Accent {
    system: ThemeColor,
    picked: Option<Hsla>,
    status: Hsla,
    ink: Hsla,
    // Dropping this cancels the previous fade on a new pick or a theme reload.
    fade: Option<Task<()>>,
}

impl Global for Accent {}

pub(crate) fn system_primary(cx: &App) -> Hsla {
    cx.try_global::<Accent>()
        .map_or(cx.theme().primary, |a| a.system.primary)
}

pub(crate) fn text(cx: &App) -> Hsla {
    cx.try_global::<Accent>()
        .map_or_else(|| crate::theme::accent_text_of(cx.theme()), |a| a.ink)
}

pub fn status_text(cx: &App) -> Hsla {
    cx.try_global::<Accent>()
        .map_or_else(|| system_status(cx.theme().primary, cx), |a| a.status)
}

fn system_status(primary: Hsla, cx: &App) -> Hsla {
    crate::theme::token("libadwaita.accent_color", cx)
        .unwrap_or_else(|| crate::theme::accent_ink(primary, cx.theme().mode.is_dark()))
}

pub(crate) fn color(c: Hsla) -> baude_theme::Color {
    let c = c.to_rgb();
    baude_theme::Color([c.r, c.g, c.b, c.a].map(|x| (x * 255.).round() as u8))
}

// Light yellows and greens in particular can disappear on a light sidebar.
// Both the page and its surrounding frame use this ink, the fill stays exact.
fn link_ink(primary: Hsla, system: ThemeColor, dark: bool) -> Hsla {
    use baude_theme::skin::readable_color;
    let ink = color(system.foreground);
    let link = color(crate::theme::accent_ink(primary, dark));
    let link = readable_color(link, color(system.background), ink);
    crate::skin::hsla(readable_color(link, color(system.sidebar), ink))
}

/// Only change the roles derived from the accent. Neutral hover surfaces,
/// fixed status indicators and custom skin art keep their own colours.
fn palette(system: ThemeColor, picked: Option<Hsla>, dark: bool) -> ThemeColor {
    let Some(primary) = picked else { return system };
    let link = link_ink(primary, system, dark);
    let list_active = system.background.blend(primary.opacity(0.1));
    let list_active_border = system.background.blend(primary.opacity(0.6));
    ThemeColor {
        primary,
        primary_hover: system.background.blend(primary.opacity(0.9)),
        primary_active: Hsla {
            l: primary.l * if dark { 0.8 } else { 0.9 },
            ..primary
        },
        ring: primary,
        link,
        link_hover: link,
        link_active: link,
        drag_border: primary.opacity(0.65),
        drop_target: primary.opacity(0.2),
        progress_bar: primary,
        selection: primary.opacity(system.selection.a.min(0.4)),
        sidebar_primary: primary,
        slider_bar: primary,
        list_active,
        list_active_border,
        table_active: list_active,
        table_active_border: list_active_border,
        ..system
    }
}

// Cross-fade rendered colours, without taking a detour through intermediate hues.
fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    if t >= 1. || from == to {
        return to;
    }
    let mut color = from.blend(Hsla { a: t, ..to });
    color.a = from.a + (to.a - from.a) * t;
    color
}

/// A new theme or a switch between light and dark supplies a fresh System palette.
pub(crate) fn theme_loaded(cx: &mut App) {
    if let Some(state) = cx.try_global::<Accent>() {
        install(state.picked, cx);
    }
}

fn install(picked: Option<Hsla>, cx: &mut App) {
    let system = cx.theme().colors;
    let colors = palette(system, picked, cx.theme().mode.is_dark());
    let status = if picked.is_some() {
        colors.link
    } else {
        system_status(system.primary, cx)
    };
    cx.set_global(Accent {
        system,
        picked,
        status,
        ink: if picked.is_some() {
            colors.link
        } else {
            crate::theme::accent_text_of(cx.theme())
        },
        fade: None,
    });
    Theme::global_mut(cx).colors = colors;
    cx.refresh_windows();
}

/// Apply the watched setting. Return true once per change for the app's logo.
pub fn apply(name: Option<&str>, cx: &mut App) -> bool {
    let picked = accent_hsla(name);
    let Some(state) = cx.try_global::<Accent>() else {
        install(picked, cx);
        return picked.is_some();
    };
    if state.picked == picked {
        return false;
    }
    let system = state.system;
    let from = cx.theme().colors;
    let to = palette(system, picked, cx.theme().mode.is_dark());
    let old_status = state.status;
    let old_ink = state.ink;
    let ink = if picked.is_some() {
        to.link
    } else {
        crate::theme::accent_ink(system.primary, cx.theme().mode.is_dark())
    };
    let status = if picked.is_some() {
        to.link
    } else {
        system_status(system.primary, cx)
    };
    let start = cx.background_executor().now();
    let fade = cx.spawn(async move |cx| {
        loop {
            let elapsed = cx.background_executor().now().duration_since(start);
            let t = (elapsed.as_secs_f32() / FADE.as_secs_f32()).min(1.);
            if t > 0. {
                cx.update(|cx| {
                    let colors = &mut Theme::global_mut(cx).colors;
                    macro_rules! tween {
                        ($($field:ident),*) => {
                            $(colors.$field = mix(from.$field, to.$field, t);)*
                        };
                    }
                    tween!(
                        primary,
                        primary_hover,
                        primary_active,
                        ring,
                        link,
                        link_hover,
                        link_active,
                        drag_border,
                        drop_target,
                        progress_bar,
                        selection,
                        sidebar_primary,
                        slider_bar,
                        list_active,
                        list_active_border,
                        table_active,
                        table_active_border
                    );
                    let state = cx.global_mut::<Accent>();
                    state.status = mix(old_status, status, t);
                    state.ink = mix(old_ink, ink, t);
                    cx.refresh_windows();
                });
            }
            if elapsed >= FADE {
                break;
            }
            cx.background_executor()
                .timer((FADE - elapsed).min(Duration::from_millis(16)))
                .await;
        }
    });
    let state = cx.global_mut::<Accent>();
    state.picked = picked;
    state.fade = Some(fade);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_nine_accents_reach_links_and_controls_but_keep_status_colours() {
        for (system, dark) in [(*ThemeColor::light(), false), (*ThemeColor::dark(), true)] {
            for name in client_core::prefs::ACCENTS {
                let primary = accent_hsla(Some(name)).unwrap();
                let colors = palette(system, Some(primary), dark);
                assert_eq!(colors.link, link_ink(primary, system, dark));
                assert_eq!(colors.primary, primary);
                assert_eq!(colors.ring, primary);
                assert_eq!(colors.progress_bar, primary);
                assert_eq!(colors.selection.h, primary.h);
                assert_eq!(colors.danger, system.danger);
                assert_eq!(colors.foreground, system.foreground);
            }
        }
        let mid = mix(Hsla::blue(), Hsla::red(), 0.5).to_rgb();
        assert!(mid.g < 0.001 && (mid.r - 0.5).abs() < 0.001 && (mid.b - 0.5).abs() < 0.001);
    }

    #[test]
    fn light_accents_read_on_white_and_on_the_sidebar() {
        use baude_theme::skin::readable_color;
        let mut system = *ThemeColor::light();
        system.sidebar = gpui::rgb(0xebebed).into();
        system.background = gpui::white();
        system.foreground = gpui::rgb(0x282828).into();
        for name in ["yellow", "green"] {
            let fill = accent_hsla(Some(name)).unwrap();
            let link = color(palette(system, Some(fill), false).link);
            assert_ne!(link, color(fill));
            for bg in [system.sidebar, system.background] {
                // Already at 4.5:1 or better.
                assert_eq!(
                    readable_color(link, color(bg), color(system.foreground)),
                    link
                );
            }
        }
    }

    #[cfg(feature = "snapshot")]
    #[gpui::test]
    fn changes_share_a_clock_and_system_tracks_the_latest_theme(cx: &mut gpui::TestAppContext) {
        let start = *ThemeColor::light();
        cx.update(|cx| {
            cx.set_global(Theme::from(&start));
            assert!(!apply(None, cx));
            assert!(apply(Some("green"), cx));
            assert!(!apply(Some("green"), cx));
        });
        let advance = |ms| {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
        };
        advance(100);
        cx.update(|cx| {
            assert_ne!(cx.theme().primary, start.primary);
            assert_ne!(cx.theme().primary, accent_hsla(Some("green")).unwrap());
            assert!(apply(Some("red"), cx));
        });
        advance(200);
        let mut next = *ThemeColor::dark();
        next.ring = Hsla::green();
        cx.update(|cx| {
            let red = accent_hsla(Some("red")).unwrap();
            assert_eq!(cx.theme().primary, red);
            assert!(apply(Some("purple"), cx));
            Theme::global_mut(cx).colors = next;
            Theme::global_mut(cx).mode = gpui_kit::ThemeMode::Dark;
            theme_loaded(cx);
            assert_eq!(cx.theme().primary, accent_hsla(Some("purple")).unwrap());
            assert_eq!(system_primary(cx), next.primary);
            assert!(apply(None, cx));
        });
        advance(200);
        cx.update(|cx| {
            assert_eq!(cx.theme().primary, next.primary);
            assert_eq!(cx.theme().ring, next.ring);
            assert_eq!(cx.theme().link, next.link);
            assert_eq!(cx.theme().selection, next.selection);
        });
    }
}

/// Settings watchers in multiple windows can receive the same save. Update the
/// Dock once per application and keep expensive launcher writes in order.
struct Logos {
    accent: Option<String>,
    redraw: std::sync::mpsc::Sender<Option<String>>,
}

impl Global for Logos {}

pub fn apply_with_logo(icon: &'static str, name: Option<&str>, cx: &mut App) {
    apply(name, cx);
    if let Some(logos) = cx.try_global::<Logos>() {
        if logos.accent.as_deref() == name {
            return;
        }
    } else {
        let (redraw, changes) = std::sync::mpsc::channel::<Option<String>>();
        std::thread::spawn(move || {
            while let Ok(first) = changes.recv() {
                let latest = changes.try_iter().last().unwrap_or(first);
                client_core::app_list::redraw_logos(latest.as_deref());
            }
        });
        cx.set_global(Logos { accent: None, redraw });
    }
    let logos = cx.global_mut::<Logos>();
    logos.accent = name.map(str::to_owned);
    let _ = logos.redraw.send(logos.accent.clone());
    client_core::dock::set_icon(&client_core::app_list::logo(icon, name));
}

/// X11 stores an unpremultiplied ARGB icon on each individual window.
/// Wayland compositors resolve the desktop entry by application ID.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct WindowLogo(Option<Option<String>>);

#[cfg(target_os = "linux")]
impl WindowLogo {
    pub fn sync(&mut self, icon: &str, name: Option<&str>, window: &gpui::Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use x11rb::{connection::Connection, protocol::xproto::{AtomEnum, ConnectionExt, PropMode}, wrapper::ConnectionExt as _};
        if self.0.as_ref().is_some_and(|last| last.as_deref() == name) {
            return;
        }
        self.0 = Some(name.map(str::to_owned));
        let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
        let id = match handle.as_raw() {
            RawWindowHandle::Xcb(h) => h.window.get(),
            RawWindowHandle::Xlib(h) => h.window as u32,
            _ => return,
        };
        let svg = client_core::app_list::logo(icon, name);
        let Some(png) = client_core::app_list::icon_png(&svg, 128, false) else { return };
        let Ok(image) = image::load_from_memory(&png) else { return };
        let mut words = vec![128, 128];
        words.extend(image.into_rgba8().pixels().map(|pixel| {
            let [r, g, b, a] = pixel.0;
            u32::from_be_bytes([a, r, g, b])
        }));
        let Ok((conn, _)) = x11rb::connect(None) else { return };
        let Ok(cookie) = conn.intern_atom(false, b"_NET_WM_ICON") else { return };
        let Ok(atom) = cookie.reply() else { return };
        let _ = conn.change_property32(PropMode::REPLACE, id, atom.atom, AtomEnum::CARDINAL, &words);
        let _ = conn.flush();
    }
}
