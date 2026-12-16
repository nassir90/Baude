//! Baude updated from the site (client_core::app_update, GTK's app_update.rs): looked at as it starts and hourly, a
//! newer version downloaded and put in place in the background, then Update at the sidebar's foot (pre-Sayonara's
//! UpdateBar), and with Settings → Auto update on, the app restarted onto it by itself once nobody's used it for a
//! minute and no dialog's open: its window, chat and drafts put back, as ☰ → Restart Baude does.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    time::{Duration, Instant},
};

use client_core::{
    app_update::{self, App, Found},
    copy::say,
    prefs::GeneralSettings,
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use gpui_kit::ActiveTheme;

use super::Shell;

thread_local! {
    static FOUND: RefCell<Found> = const { RefCell::new(Found::UpToDate) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// When someone last used a Baude window (a key, a click, the pointer).
    static USED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The version an automatic restart last went for: not gone for again by itself if that didn't take (Update can).
    static TRIED: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Someone used a window (an automatic restart waits on a minute without).
pub(super) fn used() {
    USED.set(Some(Instant::now()));
}

/// The program the Update restarts onto, if there's one.
fn ready_program() -> Option<PathBuf> {
    FOUND.with_borrow(|f| {
        let ready = f.ready()?;
        // (what the restart goes for, written down first: checked once it's started again, BaudeInternal#701)
        let _ = app_update::record_update_intent(App::Gpui, &app_update::build_info(App::Gpui), ready);
        Some(ready.program.clone())
    })
}

/// The version ready to restart onto, if there's one.
fn ready_code() -> Option<u64> {
    FOUND.with_borrow(|f| f.ready().map(|r| r.code))
}

/// Nobody's used a window for IDLE_S.
fn quiet() -> bool {
    USED.get().is_none_or(|t| t.elapsed() >= Duration::from_secs(app_update::IDLE_S))
}

impl Shell {
    /// Looked at now and every hour (one loop for the whole app), and every 10 s whether an automatic restart can go.
    pub(super) fn watch_updates(&mut self, cx: &mut Context<Self>) {
        if WATCHING.replace(true) {
            return;
        }
        // (a restart onto an update that started this: said how it went, a warning if it isn't what it went for)
        if let Some(outcome) = app_update::verify_after_restart(App::Gpui) {
            self.toast(outcome.said(), cx);
        }
        if !client_core::prefs::updates_allowed() {
            return;
        }
        // (its start counted as use: one found as it opens doesn't restart it at once)
        used();
        let app: &mut gpui::App = cx;
        app.spawn(async move |cx| {
            loop {
                let found = cx.background_executor().spawn(async { app_update::look(App::Gpui) }).await;
                FOUND.set(found);
                let _ = cx.update(|cx| cx.refresh_windows());
                for _ in 0..app_update::LOOK_EVERY_S / 10 {
                    cx.background_executor().timer(Duration::from_secs(10)).await;
                    // (one an automatic restart's gone for already and that didn't take: left to Update)
                    let Some(code) = ready_code().filter(|c| TRIED.get() != Some(*c)) else { continue };
                    if !quiet() {
                        continue;
                    }
                    // (Settings → Auto update on, and no window with a dialog open: the first window restarts onto it)
                    // (a restart that goes doesn't come back here; one that didn't take left this loop looking on)
                    cx.update(|cx| {
                        let shells: Vec<_> = super::meta_page::windows().into_iter().filter_map(|w| w.upgrade()).collect();
                        // (every window put back by the restart: restart_onto)
                        let Some(shell) = shells.first().cloned() else { return };
                        // (never by itself off a checkout's own build: it follows its checkout, BaudeInternal#701)
                        if !shell.read(cx).area.settings.auto_update() || !app_update::can_auto_update(App::Gpui) {
                            return;
                        }
                        let dialogs = shells.iter().any(|s| {
                            let handle = s.read(cx).window;
                            handle.update(cx, |_, window, cx| gpui_kit::WindowExt::has_active_dialog(window, cx)).unwrap_or(true)
                                || s.read(cx).has_overlay()
                        });
                        if dialogs {
                            return;
                        }
                        TRIED.set(Some(code));
                        let handle = shell.read(cx).window;
                        let _ = handle.update(cx, |_, window, cx| shell.update(cx, |s, cx| s.restart_onto(ready_program(), window, cx)));
                        // (back here: the restart didn't go)
                        app_update::forget_update_intent(App::Gpui);
                    });
                }
            }
        })
        .detach();
    }

    /// One of its own overlays open (a menu, the frame picker, the large view): an automatic restart waits.
    fn has_overlay(&self) -> bool {
        self.menu.is_some() || self.pick_frame || self.lightbox.is_some()
    }

    /// The Update bar at the sidebar's foot: a rule, then Update (its tooltip the version), or why a newer version
    /// can't be had, dimmed; nothing while it's up to date.
    pub(super) fn update_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let found = FOUND.with_borrow(Clone::clone);
        let inside: AnyElement = match found {
            Found::UpToDate | Found::AheadOfRelease { .. } => return None,
            Found::Ready(ready) => {
                let tip = say("update_bar.ready_version", &[("version", ready.label().into())]);
                div()
                    .id("update-bar")
                    .mx(px(6.))
                    .my(px(4.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .child(say("update_bar.update_to", &[("version", ready.name.as_str().into())]))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.restart_onto(ready_program(), window, cx);
                        // (back here: the restart didn't go)
                        app_update::forget_update_intent(App::Gpui);
                    }))
                    .into_any_element()
            }
            Found::Failed(why) => div().px(px(12.)).py(px(8.)).text_xs().text_color(theme.muted_foreground).child(why).into_any_element(),
        };
        Some(div().flex().flex_col().flex_shrink_0().border_t_1().border_color(theme.border).child(inside).into_any_element())
    }
}

/// The update-bar scene: a new version shown as ready (nothing downloaded, nothing restarted onto).
pub(super) fn preview() {
    FOUND.set(Found::Ready(app_update::Ready::preview(PathBuf::from("/nonexistent"), "0.1.26", 1_026)));
}
