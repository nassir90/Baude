//! What a feature shows in its place while a program it needs isn't on its host: Databases, Docker, Kubernetes and the
//! Git page alike.

use client_core::{
    copy::say,
    deps_page::{self, DepEnd},
    wire::types::Dep,
};
use gpui::{AnyElement, App, ClickEvent, ClipboardItem, Div, FontWeight, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div, px, svg};
use gpui_kit::{ActiveTheme as _, button::Button};

use crate::{prefs_kit as kit, words::words};

/// dep missing for feature (its name's copy key: window.docker): "Kubernetes needs kubectl", the command that installs
/// it with Copy (copied: the window's to say) or, with none for the host's system, its install page, then Try Again
/// (again).
pub fn missing(
    dep: &Dep,
    feature: &str,
    copied: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    again: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let how = match deps_page::dep_end(dep) {
        DepEnd::Fix(fix) => Some(command("missing-fix", fix, copied, cx)),
        DepEnd::Link(url) => {
            Some(kit::text_button("missing-page", say("deps.install_page", &[])).on_click(move |_, _, cx| cx.open_url(&url)).into_any_element())
        }
        DepEnd::Said(_) | DepEnd::Nothing => None,
    };
    kit::column()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .p(px(24.))
        .child(svg().path("adwaita/package-x-generic-symbolic.svg").size(px(32.)).text_color(theme.muted_foreground))
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::BOLD)
                .text_center()
                .child(words("missing-title", deps_page::title(dep, feature))),
        )
        .children(how)
        .child(try_again(again))
}

/// A command to copy, with Copy (copied: then, for the window to say so).
pub fn command(id: &'static str, text: String, copied: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let theme = cx.theme();
    kit::row()
        .max_w_full()
        .gap(px(4.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .bg(theme.foreground.opacity(0.06))
        .child(div().min_w_0().font_family(theme.mono_font_family.clone()).text_size(px(12.)).child(words(id, text.clone())))
        .child(
            kit::icon_button(SharedString::from(format!("{id}-copy")), "adwaita/edit-copy-symbolic.svg", say("common.copy", &[])).on_click(
                move |e, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    copied(e, window, cx);
                },
            ),
        )
        .into_any_element()
}

/// The button under what a view couldn't show, which reads it again.
pub fn try_again(again: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Button {
    kit::dialog_button("try-again", say("common.try_again", &[])).on_click(again)
}
