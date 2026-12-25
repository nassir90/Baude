//! An update's confirmation, the one way every app has it: Baude's (Update, and ☰ → Restart Baude with a newer version in
//! place) and Record's (☰ → Restart Record with one).

use client_core::{app_update::{self, Ready}, copy::say};
use gpui::{AnyElement, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, px};
use gpui_kit::{ActiveTheme, Disableable};

use crate::link_menu::LinkMenu as _;
use crate::prefs_kit::{self as kit, Look, Response};

/// The build running, the version offered (its commits, when it was published), that its download's checksum was checked
/// (and its size), what's new with a link to its release, and, off a checkout's own build, that it moves off it
/// (BaudeInternal#701). later: its other button, Later, or for a restart asked for (manual) Restart without updating;
/// go: Restart & Update, which can't be pressed for a version whose checksum couldn't be checked.
pub fn update_dialog<H: 'static>(
    ready: &Ready,
    manual: bool,
    look: Look,
    window: &mut Window,
    cx: &mut Context<H>,
    later: impl Fn(&mut H, &mut Window, &mut Context<H>) + 'static,
    go: impl Fn(&mut H, Ready, &mut Window, &mut Context<H>) + 'static,
) -> AnyElement {
    let built = app_update::running_build();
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
                    .link_menu(url.as_str())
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
    let going = ready.clone();
    let responses = vec![
        kit::response("update-later", say(if manual { "update_bar.restart_current" } else { "update_bar.later" }, &[]), Response::Plain)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| later(this, window, cx)))
            .into_any_element(),
        kit::response("update-go", say("update_bar.restart_update", &[]), Response::Suggested)
            .disabled(ready.sha256.is_none())
            .on_click(cx.listener(move |this, _, window, cx| go(this, going.clone(), window, cx)))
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
