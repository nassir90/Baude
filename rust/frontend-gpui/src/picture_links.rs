//! Where a picture shown in a chat is from: its path (or its web address) over it, a link that opens it, and the menu a
//! right-click on one Markdown draws itself has (a web one's; in Record, a file's too). A tool's pictures and a reply's
//! files have the large view's own menu (large_view).

use std::{path::PathBuf, rc::Rc};

use client_core::copy::say;
use gpui::{
    AnyElement, App, AppContext as _, ElementId, InteractiveElement, IntoElement, ParentElement, Stateful, prelude::FluentBuilder as _,
    StatefulInteractiveElement, Styled, Window, div,
};
use gpui_kit::{ActiveTheme as _, menu::PopupMenuItem};

use crate::link_menu::{self, LinkMenu as _};

/// text (a picture's path or address) as the link over it, cut in its middle where it doesn't fit (its start and its name
/// are what tell it); its click is the caller's. tip: what a click does.
pub fn line(id: impl Into<ElementId>, text: &str, tip: String, cx: &App) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .max_w_full()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .text_color(cx.theme().link)
        .underline()
        .cursor_pointer()
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(text.to_owned())
}

/// A Markdown picture's source: on the web, or a file here.
#[derive(Clone)]
enum From {
    Web(String),
    File(PathBuf),
}

impl From {
    fn of(src: &str) -> Option<Self> {
        if client_core::links::web_image_ok(src) {
            return Some(Self::Web(src.to_owned()));
        }
        client_core::linked_media::whole_path(src).map(Self::File)
    }

    /// Its bytes (blocking).
    fn read(&self) -> Result<Vec<u8>, String> {
        match self {
            Self::Web(url) => client_core::links::fetch_web_image(url).and_then(|data| {
                crate::picture::is_picture(&data).then_some(data).ok_or_else(|| say("images.not_a_picture", &[("url", url.as_str().into())]))
            }),
            Self::File(path) => std::fs::read(path).map_err(|e| e.to_string()),
        }
    }
}

/// The line over a picture Markdown draws (gpui_kit::text::set_picture_line): a web one opens in the browser, a file in
/// its default app.
pub fn over(src: &str, cx: &mut App) -> Option<AnyElement> {
    let from = From::of(src)?;
    let (tip, text) = match &from {
        From::Web(url) => (say("images.open_in_browser", &[]), url.clone()),
        From::File(path) => (say("images.open_with_default_app", &[]), path.to_string_lossy().into_owned()),
    };
    Some(
        line("picture-line", &text, tip, cx)
            .when(matches!(from, From::Web(_)), |line| line.link_menu(src))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                match &from {
                    From::Web(url) => cx.open_url(url),
                    From::File(path) => cx.open_with_system(path),
                }
            })
            .into_any_element(),
    )
}

/// What a menu's View does, where the app has a large view.
pub type View = Rc<dyn Fn(&mut Window, &mut App)>;

/// The menu of a picture Markdown draws: View (view: the app's large view, if it has one), the items of the link it is
/// (link; else a web one's own address's), Copy image, Open with default app, Open in folder. A web one's fetched as it's asked for; copied: told once it is; failed: told
/// why it couldn't be had.
pub fn menu(
    src: &str,
    link: Option<&str>,
    view: Option<View>,
    copied: impl Fn(&mut Window, &mut App) + 'static,
    failed: impl Fn(String, &mut Window, &mut App) + 'static,
) -> Vec<PopupMenuItem> {
    let Some(from) = From::of(src) else { return Vec::new() };
    let failed: Rc<dyn Fn(String, &mut Window, &mut App)> = Rc::new(failed);
    let mut items = Vec::new();
    if let Some(view) = view {
        items.push(PopupMenuItem::new(say("common.view", &[])).on_click(move |_, window, cx| view(window, cx)));
    }
    let own = if let From::Web(url) = &from { Some(url.as_str()) } else { None };
    if let Some(url) = link.or(own) {
        items.extend(link_menu::items(client_core::links::Copied::Link(url.to_owned())));
    }
    let read = |label: &str, then: Rc<dyn Fn(Vec<u8>, &mut Window, &mut App)>| {
        let (from, failed) = (from.clone(), Rc::clone(&failed));
        PopupMenuItem::new(say(label, &[])).on_click(move |_, window, cx| {
            let over = window.window_handle();
            let (from, failed, then) = (from.clone(), Rc::clone(&failed), Rc::clone(&then));
            let read = cx.background_spawn(async move { from.read() });
            cx.spawn(async move |cx| {
                let read = read.await;
                let _ = over.update(cx, |_, window, cx| match read {
                    Ok(data) => then(data, window, cx),
                    Err(why) => failed(why, window, cx),
                });
            })
            .detach();
        })
    };
    items.push(read(
        "images.copy_image",
        Rc::new(move |data, window, cx| {
            crate::picture::copy(data, cx);
            copied(window, cx);
        }),
    ));
    match &from {
        From::File(path) => {
            let (open, folder) = (path.clone(), path.clone());
            items.push(PopupMenuItem::new(say("images.open_with_default_app", &[])).on_click(move |_, _, cx| cx.open_with_system(&open)));
            items.push(PopupMenuItem::new(say("images.open_in_folder", &[])).on_click(move |_, _, cx| cx.reveal_path(&folder)));
        }
        From::Web(_) => {
            items.push(read("images.open_with_default_app", Rc::new(|data, _, cx| {
                if let Some(path) = crate::picture::kept(&data) {
                    cx.open_with_system(&path);
                }
            })));
            items.push(read("images.open_in_folder", Rc::new(|data, _, cx| {
                if let Some(path) = crate::picture::kept(&data) {
                    cx.reveal_path(&path);
                }
            })));
        }
    }
    items
}
