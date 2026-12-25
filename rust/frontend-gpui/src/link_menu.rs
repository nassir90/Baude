//! A link's right-click menu, wherever one's drawn (BaudeInternal#816): Open in Your Browser, Open in Internal Browser
//! (Emission, Baude's own) and Copy Link for a web address; only what any other copies. In Markdown the app's own menu
//! has these items (gpui_kit::text::set_link_menu); a link drawn any other way has a menu of
//! them alone (LinkMenu, words); a page's box and a web picture have them in their menus.

use std::{cell::RefCell, ops::Range, rc::Rc};

use client_core::{copy::say, links::Copied};
use gpui::{App, Pixels, Point, AppContext as _, ElementId, InteractiveElement, InteractiveText, IntoElement, MouseButton, ParentElement as _, StyledText, Window, div};
use gpui_kit::menu::PopupMenuItem;

type Shown = Rc<dyn Fn(Vec<PopupMenuItem>, Point<Pixels>, &mut Window, &mut App)>;
type Told = Rc<dyn Fn(String, &mut Window, &mut App)>;

thread_local! {
    static APP: RefCell<Option<(Shown, Told)>> = const { RefCell::new(None) };
}

/// What the app does for links: show a menu of these items at a point of the window; say why a page didn't open.
pub fn install(
    show: impl Fn(Vec<PopupMenuItem>, Point<Pixels>, &mut Window, &mut App) + 'static,
    failed: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    APP.with_borrow_mut(|app| *app = Some((Rc::new(show), Rc::new(failed))));
}

fn show(url: &str, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let Some((show, _)) = APP.with_borrow(Clone::clone) else { return };
    cx.stop_propagation();
    show(items(Copied::Link(url.to_owned())), at, window, cx);
}

/// A link's items.
pub fn items(copied: Copied) -> Vec<PopupMenuItem> {
    let mut items = Vec::new();
    if let Some(url) = copied.web() {
        let (yours, internal) = (url.to_owned(), url.to_owned());
        items.push(PopupMenuItem::new(say("html_links.open_in_your_browser", &[])).on_click(move |_, _, cx| cx.open_url(&yours)));
        items.push(
            PopupMenuItem::new(say("html_links.open_in_internal_browser", &[]))
                .on_click(move |_, window, cx| open_in_internal(internal.clone(), window, cx)),
        );
    }
    items.push(
        PopupMenuItem::new(copied.label())
            .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.text().to_owned()))),
    );
    items
}

/// A web address in Emission, off the window's thread (a running one is asked first); why not, told by the app.
fn open_in_internal(url: String, window: &mut Window, cx: &mut App) {
    let over = window.window_handle();
    let asked = url.clone();
    let opened = cx.background_spawn(async move { client_core::html_links::open_in_emission(&asked) });
    cx.spawn(async move |cx| {
        let Err(why) = opened.await else { return };
        let said = say("html_links.page_not_opened", &[("url", url.as_str().into()), ("why", why.as_str().into())]);
        let _ = over.update(cx, |_, window, cx| {
            if let Some((_, told)) = APP.with_borrow(Clone::clone) {
                told(said, window, cx);
            }
        });
    })
    .detach();
}

/// A link that isn't in Markdown: a button, a row or words that open a web address.
pub trait LinkMenu: InteractiveElement + Sized {
    /// url's items in a menu on a right-click.
    fn link_menu(self, url: impl Into<String>) -> Self {
        let url = url.into();
        self.on_mouse_down(MouseButton::Right, move |e, window, cx| show(&url, e.position, window, cx))
    }
}

impl<E: InteractiveElement> LinkMenu for E {}

/// text with links in it (their bytes, their addresses): a click opens one, a right-click has its menu.
pub fn words(id: impl Into<ElementId>, text: StyledText, links: Vec<(Range<usize>, String)>) -> impl IntoElement {
    let layout = text.layout().clone();
    let (spans, urls): (Vec<_>, Vec<_>) = links.iter().cloned().unzip();
    div()
        .on_mouse_down(MouseButton::Right, move |e, window, cx| {
            let Ok(at) = layout.index_for_position(e.position) else { return };
            if let Some((_, url)) = links.iter().find(|(span, _)| span.contains(&at)) {
                show(url, e.position, window, cx);
            }
        })
        .child(InteractiveText::new(id, text).on_click(spans, move |n, _, cx| cx.open_url(&urls[n])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, point, px};

    fn labels(copied: Copied) -> Vec<String> {
        items(copied)
            .into_iter()
            .map(|item| if let PopupMenuItem::Item { label, .. } = item { label.to_string() } else { panic!("not an item") })
            .collect()
    }

    #[test]
    fn a_web_address_opens_in_either_browser_and_anything_else_is_only_copied() {
        let web = ["Open in Your Browser", "Open in Internal Browser", "Copy Link"];
        assert_eq!(labels(Copied::Link("https://example.com/a".into())), web);
        assert_eq!(labels(Copied::Link("HTTP://example.com".into())), web);
        assert_eq!(labels(Copied::Link("mailto:ann@example.com".into())), ["Copy Link"]);
        assert_eq!(labels(Copied::Link("https://".into())), ["Copy Link"]);
        assert_eq!(labels(Copied::Name("https://example.com".into())), ["Copy Name"]);
        assert_eq!(labels(Copied::Path("/a/b.rs:3".into())).len(), 1);
    }

    #[gpui::test]
    fn a_link_outside_markdown_has_the_same_items(cx: &mut TestAppContext) {
        struct Page;
        impl gpui::Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                use gpui::Styled as _;
                let words = words("words", StyledText::new("see the map here"), vec![(4..11, "https://example.com/map".into())]);
                div()
                    .size_full()
                    // (what's around them has a menu of its own: not asked for over a link)
                    .on_mouse_down(MouseButton::Right, |_, _, _| ASKED.with_borrow_mut(|a| a.push("around".into())))
                    .child(div().h(px(40.)).w(px(200.)).link_menu("https://example.com/button"))
                    .child(div().debug_selector(|| "words".into()).flex().child(words))
            }
        }
        thread_local!(static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
        cx.update(gpui_kit::init);
        install(
            |items, _, window, cx| {
                // (its Copy Link: which link it's for)
                let Some(PopupMenuItem::Item { handler: Some(copy), .. }) = items.last() else { panic!("no Copy Link") };
                copy(&gpui::ClickEvent::default(), window, cx);
                ASKED.with_borrow_mut(|a| a.extend(cx.read_from_clipboard().and_then(|c| c.text())));
            },
            |_, _, _| {},
        );
        let (_, cx) = cx.add_window_view(|_, _| Page);
        cx.run_until_parked();
        let right = |at, cx: &mut gpui::VisualTestContext| {
            cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
            ASKED.take()
        };
        assert_eq!(right(point(px(20.), px(20.)), cx), ["https://example.com/button"]);
        let words = cx.debug_bounds("words").expect("the words");
        assert_eq!(right(words.center(), cx), ["around"], "past the words, which are short");
        let mut found = Vec::new();
        for x in 0..40 {
            found.extend(right(point(words.left() + px(4. * x as f32), words.center().y), cx));
        }
        found.dedup();
        assert_eq!(found, ["around", "https://example.com/map", "around"]);
    }
}
