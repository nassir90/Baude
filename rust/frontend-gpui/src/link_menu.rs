//! A link's right-click menu, wherever one's drawn (BaudeInternal#816): Open in Your Browser, Open in Internal Browser
//! (Emission, Baude's own) and Copy Link for a web address; only what any other copies. In Markdown the app's own menu
//! has these items (gpui_kit::text::set_link_menu); a link drawn any other way asks for that menu too (LinkMenu); a
//! page's box and a web picture have them in their menus.

use std::{cell::RefCell, rc::Rc};

use client_core::{copy::say, links::Copied};
use gpui::{App, AppContext as _, InteractiveElement, MouseButton, Window};
use gpui_kit::menu::PopupMenuItem;

type Told = Rc<dyn Fn(String, &mut Window, &mut App)>;

thread_local! {
    static FAILED: RefCell<Option<Told>> = const { RefCell::new(None) };
}

/// How the app says why a page didn't open, in the window its link was in.
pub fn set_failed(told: impl Fn(String, &mut Window, &mut App) + 'static) {
    FAILED.with_borrow_mut(|f| *f = Some(Rc::new(told)));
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
            if let Some(told) = FAILED.with_borrow(Clone::clone) {
                told(said, window, cx);
            }
        });
    })
    .detach();
}

/// A link that isn't in Markdown: a button, a row or words that open a web address.
pub trait LinkMenu: InteractiveElement + Sized {
    /// url's menu on a right-click, the app's as for a link in a reply.
    fn link_menu(self, url: impl Into<String>) -> Self {
        let url = url.into();
        self.on_mouse_down(MouseButton::Right, move |e, window, cx| {
            if gpui_kit::text::link_menu(&url, e.position, window, cx) {
                cx.stop_propagation();
            }
        })
    }
}

impl<E: InteractiveElement> LinkMenu for E {}
