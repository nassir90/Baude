//! Baude updated from the site (client_core::app_update, GTK's app_update.rs): looked at as it starts and every 5 minutes, a
//! newer version downloaded and put in place in the background, then Update at the sidebar's
//! foot, and with Settings → Auto update on, the app restarted onto it by itself once nobody's used it for a
//! minute and nothing's open or half done in any window (holds_restart): its window, chat and drafts put back, as
//! ☰ → Restart Baude does.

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
use gpui_kit::{ActiveTheme, Disableable};

use super::Shell;

thread_local! {
    static FOUND: RefCell<Found> = const { RefCell::new(Found::UpToDate) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// When someone last used a Baude window (a key, a click, the pointer).
    static USED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The version an automatic restart last went for, or its person restarted without: not gone for by itself, by the
    /// next process either (RestartState::held_update), but Update can.
    static HELD: Cell<Option<u64>> = const { Cell::new(None) };
    /// A look asked for (Check for Updates, Retry) going on now.
    static CHECKING: Cell<bool> = const { Cell::new(false) };
}

/// The running executable is fixed until restart. Resolve it on the update
/// worker before publishing an offer, never on every sidebar redraw.
pub(super) fn running_build() -> &'static app_update::BuildInfo {
    static BUILD: std::sync::OnceLock<app_update::BuildInfo> = std::sync::OnceLock::new();
    BUILD.get_or_init(|| app_update::build_info(App::Gpui))
}

fn look(asked: bool) -> Found {
    running_build();
    app_update::look(App::Gpui, asked)
}

/// This version kept if its person quits it, before its window's open too.
pub(super) fn keep_at_quit(cx: &mut gpui::App) {
    cx.on_app_quit(|_| {
        client_core::app_start::confirm(App::Gpui);
        async {}
    })
    .detach();
}

/// This start told to app_start.rs, its window open: up in a moment, then kept once it's stayed so.
pub(super) fn watch_start(cx: &mut gpui::App) {
    cx.spawn(async |cx| {
        let timer = |d| cx.background_executor().timer(d);
        timer(Duration::from_millis(client_core::app_start::UP_MS)).await;
        client_core::app_start::up(App::Gpui);
        timer(Duration::from_secs(client_core::app_start::CONFIRM_S)).await;
        cx.background_executor().spawn(async { client_core::app_start::confirm(App::Gpui) }).await;
    })
    .detach();
}

/// What the last look found.
pub(super) fn found() -> Found {
    FOUND.with_borrow(Clone::clone)
}

/// A look asked for is going on.
pub(super) fn checking() -> bool {
    CHECKING.get()
}

/// Someone used a window (an automatic restart waits on a minute without).
pub(super) fn used() {
    USED.set(Some(Instant::now()));
}

/// A window's root, any use of it counted (used).
pub(super) fn counting_use<E: InteractiveElement>(root: E) -> E {
    root.capture_any_mouse_down(|_, _, _| used())
        .capture_key_down(|_, _, _| used())
        .on_scroll_wheel(|_, _, _| used())
        .on_mouse_move(|_, _, _| used())
}

/// The program the Update restarts onto, if there's one.
fn ready_program() -> Option<PathBuf> {
    FOUND.with_borrow(|f| {
        let ready = f.ready()?;
        // (what the restart goes for, written down first: checked once it's started again, BaudeInternal#701)
        if ready.sha256.is_none() { return None; }
        let _ = app_update::record_update_intent(App::Gpui, running_build(), ready);
        Some(ready.program.clone())
    })
}

/// The version ready to restart onto, if there's one.
fn ready_code() -> Option<u64> {
    FOUND.with_borrow(|f| f.ready().map(|r| r.code))
}

/// The version not restarted onto by itself, if any.
pub(super) fn held() -> Option<u64> {
    HELD.get()
}

pub(super) fn hold(code: Option<u64>) {
    HELD.set(code);
}

/// Nobody's used a window for IDLE_S.
fn quiet() -> bool {
    USED.get().is_none_or(|t| t.elapsed() >= Duration::from_secs(app_update::IDLE_S))
}

/// Whether the app may restart by itself now: nobody at it for a minute, and nothing in any window in the way
/// (holds_restart). Turns going on aren't: their hosts run them.
pub(super) fn may_restart(cx: &mut gpui::App) -> bool {
    // (a dialog in a window moved out of one, too)
    let dialog = |w: gpui::AnyWindowHandle, cx: &mut gpui::App| {
        w.downcast::<gpui_kit::Root>()
            .is_some_and(|w| w.update(cx, |root, _, _| root.dialog_open()).unwrap_or(false))
    };
    quiet()
        && !cx.windows().into_iter().any(|w| dialog(w, cx))
        && !super::meta_page::windows().into_iter().filter_map(|w| w.upgrade()).any(|shell| {
            let handle = shell.read(cx).window;
            handle.update(cx, |_, window, cx| shell.update(cx, |s, cx| s.holds_restart(window, cx))).unwrap_or(true)
        })
}

impl Shell {
    /// Looked at now and every 5 minutes (one loop for the whole app), and every 10 s whether an automatic restart can go.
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
                let found = cx.background_executor().spawn(async { look(false) }).await;
                FOUND.set(found);
                let _ = cx.update(|cx| cx.refresh_windows());
                for n in 0.. {
                    if n >= app_update::LOOK_EVERY_S / 10 && !app_update::resting() {
                        break;
                    }
                    cx.background_executor().timer(Duration::from_secs(10)).await;
                    // (one held, or that didn't come up here: left to Update)
                    let Some(code) = ready_code().filter(|c| held() != Some(*c) && !client_core::app_start::failed(App::Gpui, *c)) else { continue };
                    // (Settings → Auto update on, and nothing in its way: the first window restarts onto it)
                    // (a restart that goes doesn't come back here; one that didn't take left this loop looking on)
                    cx.update(|cx| {
                        let shells: Vec<_> = super::meta_page::windows().into_iter().filter_map(|w| w.upgrade()).collect();
                        // (every window put back by the restart: restart_onto)
                        let Some(shell) = shells.first().cloned() else { return };
                        // (never by itself off a checkout's own build: it follows its checkout, BaudeInternal#701)
                        if !shell.read(cx).area.settings.auto_update() || !app_update::can_auto_update(App::Gpui) {
                            return;
                        }
                        if !may_restart(cx) {
                            return;
                        }
                        hold(Some(code));
                        let handle = shell.read(cx).window;
                        let _ = handle.update(cx, |_, window, cx| shell.update(cx, |s, cx| if let Some(program) = ready_program() { s.restart_onto(Some(program), window, cx); }));
                        // (back here: the restart didn't go)
                        app_update::forget_update_intent(App::Gpui);
                    });
                }
            }
        })
        .detach();
    }

    /// Check for Updates (Settings) or Retry (the bar): the site looked at now, off the window's thread, every window
    /// drawn again as it's found (its bar, Settings' status); a version found ready, its confirmation opened.
    pub(super) fn check_updates(&mut self, cx: &mut Context<Self>) {
        if CHECKING.replace(true) {
            return;
        }
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let found = cx
                .background_executor()
                .spawn(async { look(true) })
                .await;
            FOUND.set(found.clone());
            CHECKING.set(false);
            let _ = weak.update(cx, |this, cx| {
                if let Found::Ready(ready) = found {
                    this.ask_update(ready, cx);
                }
                cx.notify();
            });
            let _ = cx.update(|cx| cx.refresh_windows());
        })
        .detach();
    }

    /// Update to <version> pressed: what it'd move from and to asked first (BaudeInternal#701), never a restart unasked.
    pub(super) fn ask_update(&mut self, ready: app_update::Ready, cx: &mut Context<Self>) {
        self.confirm_update(ready, false, cx);
    }

    pub(super) fn confirm_update(&mut self, ready: app_update::Ready, manual: bool, cx: &mut Context<Self>) {
        self.area.overlays.retain(|o| !matches!(o, super::area::Overlay::Update(..)));
        self.area.overlays.push(super::area::Overlay::Update(ready, manual));
        cx.notify();
    }

    /// Later; or, for a restart asked for (manual), the same version started again, and the one offered not gone for by
    /// itself after that, till its person restarts onto it or a newer one comes.
    pub(super) fn decline_update(&mut self, code: u64, manual: bool, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.area.overlays.retain(|o| !matches!(o, super::area::Overlay::Update(..)));
        if manual {
            hold(Some(code));
            self.restart_onto(None, window, cx);
        }
        cx.notify();
    }

    /// Restart & Update: what it goes for written down (checked as it starts again), then restarted onto it; back here,
    /// it didn't go.
    pub(super) fn restart_update(&mut self, ready: app_update::Ready, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.area.overlays.retain(|o| !matches!(o, super::area::Overlay::Update(..)));
        if ready.sha256.is_none() { return; }
        let _ = app_update::record_update_intent(App::Gpui, running_build(), &ready);
        self.restart_onto(Some(ready.program.clone()), window, cx);
        app_update::forget_update_intent(App::Gpui);
        cx.notify();
    }

    /// The update's confirmation (BaudeInternal#701): the build running, the version offered (its commits, when it was
    /// published), that its download's checksum was checked (and its size), what's new with a link to its release, and,
    /// off a checkout's own build, that it moves off it. Manual restart can still relaunch the current build.
    pub(super) fn update_dialog_view(&mut self, i: usize, look: super::prefs_kit::Look, window: &mut gpui::Window, cx: &mut Context<Self>) -> AnyElement {
        use super::prefs_kit::{self as kit, Response};
        let Some(super::area::Overlay::Update(ready, manual)) = self.area.overlays.get(i) else {
            return div().into_any_element();
        };
        let manual = *manual;
        let ready = ready.clone();
        let built = running_build();
        let field = |label: String, value: AnyElement| {
            kit::row()
                .w_full()
                .items_start()
                .gap(px(12.))
                .child(div().w(px(120.)).flex_none().text_color(look.dim).child(label))
                .child(div().flex_1().min_w_0().child(value))
                .into_any_element()
        };
        let mut new_version = vec![div().child(ready.label()).into_any_element()];
        let mut said = Vec::new();
        if let Some(n) = ready.commits_ahead {
            said.push(say("update_bar.commits_ahead", &[("n", (n as i64).into())]));
        }
        if let Some(at) = ready.published_at.as_deref().filter(|a| !a.is_empty()) {
            said.push(at.get(..10).unwrap_or(at).to_owned());
        }
        if let Some(size) = ready.size {
            said.push(client_core::size::said(Some(size as f64), client_core::size::Bytes::Decimal));
        }
        if !said.is_empty() {
            new_version.push(kit::dim(said.join(" · "), look).into_any_element());
        }
        // (what comes with it: every app of the suite, updated together (C-773))
        if let Some(apps) = ready.apps_said() {
            new_version.push(kit::dim(apps, look).into_any_element());
        }
        let mut rows = vec![
            field(say("update_bar.current_build", &[]), div().child(built.label()).into_any_element()),
            field(say("update_bar.new_version", &[]), kit::column().gap(px(2.)).children(new_version).into_any_element()),
        ];
        // (a checksum checked says nothing; one that couldn't be, a red panel: BaudeInternal#705)
        if ready.sha256.is_none() {
            let danger = cx.theme().danger;
            rows.push(
                kit::row()
                    .id("update-unverified")
                    .w_full()
                    .items_start()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(danger.opacity(0.6))
                    .bg(danger.opacity(0.14))
                    .text_color(danger)
                    .child(kit::icon("adwaita/dialog-warning-symbolic.svg", 16.).text_color(danger))
                    .child(div().flex_1().min_w_0().child(say("update_bar.sha_unverified", &[])))
                    .into_any_element(),
            );
        }
        if ready.notes.as_deref().is_some_and(|n| !n.trim().is_empty()) || ready.release_url.is_some() {
            let mut whats = kit::column().gap(px(6.));
            if let Some(notes) = ready.notes.as_deref().filter(|n| !n.trim().is_empty()) {
                whats = whats.child(
                    // (the release's notes as Markdown, as a reply's drawn: BaudeInternal#706)
                    div()
                        .id("update-notes")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .child(
                            gpui_kit::text::TextView::markdown("update-notes-text", notes.trim().to_owned(), window, cx).style(
                                // (headings a step over its text, under the dialog's title: a reply's third and fourth)
                                gpui_kit::text::TextViewStyle::default().heading_font_size({
                                    let steps = [3, 4].map(|level| gpui_kit::text::heading_scale(level, cx));
                                    move |level, text| text * steps[usize::from(level > 2)]
                                }),
                            ),
                        ),
                );
            }
            if let Some(url) = ready.release_url.clone() {
                whats = whats.child(
                    div()
                        .id("update-release-notes")
                        .text_color(look.accent)
                        .cursor_pointer()
                        .child(say("update_bar.release_notes", &[]))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            rows.push(field(say("update_bar.whats_new", &[]), whats.into_any_element()));
        }
        if ready.switches_from_checkout {
            let folder = match &built.source {
                // (home as ~, as a folder's said everywhere else)
                app_update::BuildSource::Checkout { top, .. } => {
                    let top = top.to_string_lossy().into_owned();
                    match std::env::var("HOME").ok().filter(|h| !h.is_empty() && top.starts_with(h.as_str())) {
                        Some(home) => format!("~{}", &top[home.len()..]),
                        None => top,
                    }
                }
                _ => String::new(),
            };
            rows.push(
                kit::row()
                    .w_full()
                    .items_start()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(look.warning.opacity(0.12))
                    .text_color(look.warning)
                    .child(kit::icon("adwaita/dialog-warning-symbolic.svg", 16.).text_color(look.warning))
                    .child(div().flex_1().min_w_0().child(say("update_bar.switch_warning", &[("folder", folder.as_str().into())])))
                    .into_any_element(),
            );
        }
        let (go, code) = (ready.clone(), ready.code);
        let responses = vec![
            kit::response("update-later", say(if manual { "update_bar.restart_current" } else { "update_bar.later" }, &[]), Response::Plain)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.decline_update(code, manual, window, cx);
                }))
                .into_any_element(),
            kit::response("update-go", say("update_bar.restart_update", &[]), Response::Suggested)
                .disabled(go.sha256.is_none())
                .on_click(cx.listener(move |this, _, window, cx| this.restart_update(go.clone(), window, cx)))
                .into_any_element(),
        ];
        kit::alert(
            "update-dialog",
            say("update_bar.dialog_title", &[]),
            None,
            Some(kit::column().w_full().gap(px(12.)).children(rows).into_any_element()),
            responses,
            520.,
            look,
        )
        .into_any_element()
    }

    /// Something open or half done in this window that a restart would take from under you: a dialog of any kind, a
    /// menu, a picture opened large, a capture, a question of Meta's, a message to it being
    /// reverted, an ask being forwarded, a sign-in, a side question being answered, a call, words being dictated.
    fn holds_restart(&self, window: &mut gpui::Window, cx: &mut gpui::App) -> bool {
        !self.area.overlays.is_empty()
            || self.dialog_up(window, cx)
            || self.menu.is_some()
            || self.row_menu_open.is_some()
            || self.pick_frame
            || self.lightbox.is_some()
            || self.area.feedback.capturing
            || self.voice.call.is_some()
            || self.dictation_holds()
            || self.side.tasks.dialog_open()
            || self.meta_asking()
            || self.meta_reverting()
            || self.forwarding_ask()
            || self.signing_in()
            || super::side_panel::side_questions::unfinished(self)
    }

    /// The Update bar at the sidebar's foot: a rule, then Update (its tooltip the version), or why a newer version
    /// can't be had, dimmed; nothing while it's up to date.
    pub(super) fn update_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let found = FOUND.with_borrow(Clone::clone);
        let inside: AnyElement = match found {
            Found::UpToDate | Found::AheadOfRelease { .. } => return None,
            Found::Ready(ready) => {
                // (what it moves to under it, muted: its new commits for a checkout's build, else that its download
                // was checked; its tooltip from what to what)
                let from = running_build().label();
                let tip = format!("{from} → {}", ready.label());
                // (its new commits, muted; a checksum that couldn't be checked, in red; a checked one, nothing)
                let sub = match (ready.commits_ahead, ready.sha256.is_some()) {
                    (_, false) => Some((say("update_bar.sha_unverified", &[]), theme.danger)),
                    (Some(n), true) => Some((say("update_bar.commits_ahead", &[("n", (n as i64).into())]), theme.muted_foreground)),
                    (None, true) => None,
                };
                let asked = ready.clone();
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
                    .child(div().text_color(theme.foreground).child(say("update_bar.update_to", &[("version", ready.name.as_str().into())])))
                    .children(sub.map(|(s, color)| div().text_xs().text_color(color).child(s)))
                    .on_click(cx.listener(move |this, _, _, cx| this.ask_update(asked.clone(), cx)))
                    .into_any_element()
            }
            // (why it couldn't be had, and Retry: looked at again now)
            Found::Failed(why) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(12.))
                .py(px(8.))
                .child(div().text_xs().text_color(theme.muted_foreground).child(why))
                .child(
                    div()
                        .id("update-retry")
                        .text_xs()
                        .text_color(theme.primary)
                        .cursor_pointer()
                        .child(if checking() { say("update_bar.checking", &[]) } else { say("update_bar.retry", &[]) })
                        .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                )
                .into_any_element(),
        };
        Some(div().flex().flex_col().flex_shrink_0().border_t_1().border_color(theme.border).child(inside).into_any_element())
    }
}

/// The update scenes' version shown as ready (nothing downloaded, nothing restarted onto), as a feed says one: its
/// commit, checksum, size, date, page and notes; checkout: off a checkout's own build, its new commits.
pub(super) fn preview_ready(checkout: bool, verified: bool) -> app_update::Ready {
    app_update::Ready {
        commit: Some("9e7909d0d4292f1b77d5d98c0d767d9d1939be0e".into()),
        sha256: verified.then(|| "3f2a91c07be45d1e8a6f0c2b9d7e41a5c6b8f0e2d4a1c3b5e7f9a0b2c4d6e8f0".into()),
        size: Some(48_312_064),
        published_at: Some("2026-12-16T14:02:11Z".into()),
        release_url: Some("https://github.com/nassir90/Baude/releases/tag/rust-v0.1.57".into()),
        notes: Some("## What's changed\n\n- **Tables** in replies wrap inside their columns and scroll sideways when wide\n- A call goes on as you look at other chats\n- Bookmark a passage of a Bot's chat with `⌘D`\n- Record: ☰ → **Send Feedback** (`⌘.`)\n\nFull list on [the release page](https://github.com/nassir90/Baude/releases).".into()),
        commits_ahead: checkout.then_some(12),
        apps: ["Baude", "Record", "Emission", "Multiplex"].map(String::from).to_vec(),
        switches_from_checkout: checkout,
        ..app_update::Ready::preview(PathBuf::from("/nonexistent"), "0.1.57", 1_057)
    }
}

/// The update-bar scene: a new version shown as ready (verified: its checksum checked).
pub(super) fn preview(verified: bool) {
    FOUND.set(Found::Ready(preview_ready(false, verified)));
}

/// The update-failed scene: why one couldn't be had, with Retry.
pub(super) fn preview_failed() {
    FOUND.set(Found::Failed(say("update_bar.why_mismatched", &[("version", "0.1.57".into())])));
}
