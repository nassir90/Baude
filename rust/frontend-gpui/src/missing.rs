//! What a feature shows in its place while a program it needs isn't on its host: Databases, Docker, Kubernetes and the
//! Git page alike.

use client_core::{
    copy::say,
    deps_page::{self, DepEnd},
    wire::types::Dep,
};
use gpui::{AnyElement, App, ClickEvent, ClipboardItem, Div, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div, px, svg};
use gpui_kit::ActiveTheme as _;

use crate::link_menu::LinkMenu as _;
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
            let page = kit::text_button("missing-page", say("deps.install_page", &[])).link_menu(url.as_str()).on_click(move |_, _, cx| cx.open_url(&url));
            Some(div().debug_selector(|| "page".into()).child(page).into_any_element())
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
            div().debug_selector(|| "copy".into()).child(
                kit::icon_button(SharedString::from(format!("{id}-copy")), "adwaita/edit-copy-symbolic.svg", say("common.copy", &[])).on_click(
                    move |e, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        copied(e, window, cx);
                    },
                ),
            ),
        )
        .into_any_element()
}

/// The button under what a view couldn't show, which reads it again.
pub fn try_again(again: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div().debug_selector(|| "again".into()).child(kit::dialog_button("try-again", say("common.try_again", &[])).on_click(again))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use client_core::wire::types::Dep;
    use gpui::{AppContext as _, Context, IntoElement, Modifiers, Render, TestAppContext, VisualTestContext, Window};

    use super::missing;

    struct View(Dep, Rc<RefCell<Vec<&'static str>>>);

    impl Render for View {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (copied, again) = (self.1.clone(), self.1.clone());
            missing(
                &self.0,
                "window.database_schemas",
                move |_, _, _| copied.borrow_mut().push("copied"),
                move |_, _, _| again.borrow_mut().push("again"),
                cx,
            )
        }
    }

    fn open(cx: &mut TestAppContext, dep: serde_json::Value) -> (Rc<RefCell<Vec<&'static str>>>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let pressed = Rc::<RefCell<Vec<&'static str>>>::default();
        let view = View(serde_json::from_value(dep).unwrap(), pressed.clone());
        let (_, cx) = cx.add_window_view(|window, cx| gpui_kit::Root::new(cx.new(|_| view), window, cx));
        cx.run_until_parked();
        (pressed, cx)
    }

    fn click(cx: &mut VisualTestContext, what: &'static str) {
        let at = cx.debug_bounds(what).unwrap_or_else(|| panic!("no {what}")).center();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn copy_takes_the_command_and_try_again_asks_again(cx: &mut TestAppContext) {
        let dep = serde_json::json!({"dep": "docker", "name": "Docker", "present": false, "fix": "sudo apt install docker.io", "link": "https://example.org"});
        let (pressed, cx) = open(cx, dep);
        assert!(cx.debug_bounds("page").is_none(), "a command, so no page");
        click(cx, "copy");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("sudo apt install docker.io"));
        click(cx, "again");
        assert_eq!(*pressed.borrow(), ["copied", "again"]);
    }

    #[gpui::test]
    fn with_no_command_its_page_is_opened(cx: &mut TestAppContext) {
        let dep = serde_json::json!({"dep": "docker", "name": "Docker", "present": false, "link": "https://example.org"});
        let (_, cx) = open(cx, dep);
        assert!(cx.debug_bounds("copy").is_none());
        click(cx, "page");
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.org"));
    }
}
