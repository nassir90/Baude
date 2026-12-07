//! An Inbox ask's pictures in its card in GPUI (inboxview.WidePicture, PicturePart, PictureGrid, Previews), as GTK's
//! ask_media.rs draws them: a picture between paragraphs as wide as the text and as tall as its shape (at most TALLEST
//! of the window), picture buttons in a grid over the buttons, a cut ask's taste of them in a row by its Show more (a
//! button's numbered, "+n" on the last); a GIF's frames advanced (gpui's img plays them); each fetched from its host
//! once (inbox_picture, Shell::fetch_ask_media as the rows are made ready) and opened large on a click, the large view
//! stepping through the ask's pictures. A video has no player here: its place is kept, a play sign in it.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    sync::Arc,
};

use client_core::{
    ask_card::{self, Media, PICTURE_TALL, PICTURES_KEPT, PREVIEW_TALL, Shown, TALLEST, TALLEST_LEAST},
    copy::say,
    transcript::Picture,
};
use gpui::{
    AnyElement, Div, InteractiveElement, IntoElement, ObjectFit, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Window, canvas, div, img, prelude::FluentBuilder, px,
};

use super::{Act, Ctx, column, icon, image_source, row_box};

type Key = (String, String, i64, String);

thread_local! {
    /// Pictures' bytes by (host, ask, version, name), the latest PICTURES_KEPT; what's being fetched; what couldn't be.
    static KEPT: RefCell<Vec<(Key, Arc<[u8]>, Arc<gpui::Image>)>> = const { RefCell::new(Vec::new()) };
    static WAITING: RefCell<HashSet<Key>> = RefCell::new(HashSet::new());
    static FAILED: RefCell<HashSet<Key>> = RefCell::new(HashSet::new());
    /// The window's height as the rows were made ready (a picture's at most TALLEST of it).
    static WINDOW_H: Cell<f32> = const { Cell::new(800.) };
    /// Each ask's picture grid's width, as last laid out.
    static GRID_W: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
}

fn key(shown: &Shown, m: &Media) -> Key {
    (shown.host.clone(), shown.ask.id.clone(), m.version, m.name.clone())
}

fn kept(shown: &Shown, m: &Media) -> Option<(Arc<[u8]>, Arc<gpui::Image>)> {
    let k = key(shown, m);
    KEPT.with_borrow(|kept| kept.iter().find(|(key, ..)| *key == k).map(|(_, d, i)| (Arc::clone(d), Arc::clone(i))))
}

/// The most a picture between paragraphs is drawn tall (WidePicture.tallest).
fn tallest() -> f32 {
    TALLEST_LEAST.max((WINDOW_H.get() * TALLEST).round())
}

/// Its shape, width over height (a picture whose host didn't say its size: 4:3).
fn shape(m: &Media) -> f32 {
    if m.width > 0 && m.height > 0 { m.width as f32 / m.height as f32 } else { 4. / 3. }
}

fn aspect(mut el: Div, ratio: f32) -> Div {
    el.style().aspect_ratio = Some(ratio);
    el
}

impl super::super::Shell {
    /// The chat's asks' pictures fetched from their hosts, those not here yet (inboxview.picture): the transcript drawn
    /// again as each comes.
    pub(super) fn fetch_ask_media(&mut self, shown: &[Shown], window: &Window, cx: &mut gpui::Context<Self>) {
        WINDOW_H.set(f32::from(window.viewport_size().height));
        for s in shown {
            for m in s.all_media() {
                let k = key(s, &m);
                if m.video()
                    || kept(s, &m).is_some()
                    || WAITING.with_borrow(|w| w.contains(&k))
                    || FAILED.with_borrow(|f| f.contains(&k))
                {
                    continue;
                }
                let Some(client) = self.network.client(&s.host) else { continue };
                WAITING.with_borrow_mut(|w| w.insert(k.clone()));
                let (ask, media) = (s.ask.id.clone(), m.clone());
                let task = self.runtime.spawn(async move { ask_card::picture(&client, &ask, &media).await });
                let mime = m.mime.clone();
                cx.spawn(async move |weak, cx| {
                    let data = task.await.ok().flatten();
                    WAITING.with_borrow_mut(|w| w.remove(&k));
                    match data {
                        Some(data) => {
                            let image = image_source(&data, Some(&mime));
                            KEPT.with_borrow_mut(|kept| {
                                kept.push((k, data.into(), image));
                                let over = kept.len().saturating_sub(PICTURES_KEPT);
                                kept.drain(..over);
                            });
                        }
                        None => {
                            FAILED.with_borrow_mut(|f| f.insert(k));
                        }
                    }
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
    }
}

/// The ask's still pictures there are, and where the one named is among them (what the large view steps through).
fn large(shown: &Shown, name: &str) -> (Vec<Picture>, usize) {
    let mut at = 0;
    let mut all = Vec::new();
    for m in shown.all_media().into_iter().filter(|m| !m.video()) {
        if let Some((data, _)) = kept(shown, &m) {
            if m.name == name {
                at = all.len();
            }
            all.push(Picture { data, path: None, media_type: Some(m.mime.clone()) });
        }
    }
    (all, at)
}

/// One of its pictures in a frame: drawn once its bytes are here (fit as said), a video's place a play sign; a click
/// opens it large.
fn media(id: SharedString, shown: &Shown, m: &Media, fit: ObjectFit, ctx: &Ctx) -> gpui::Stateful<Div> {
    let look = &ctx.look;
    let frame = div().id(id).relative().overflow_hidden();
    if m.video() {
        return frame.bg(look.fg.opacity(0.06)).flex().items_center().justify_center().child(
            icon("adwaita/media-playback-start-symbolic.svg").size(px(32.)).text_color(look.fg.opacity(0.55)),
        );
    }
    let Some((_, image)) = kept(shown, m) else { return frame };
    let (shown, name) = (shown.clone(), m.name.clone());
    frame
        .cursor_pointer()
        .child(img(image).size_full().object_fit(fit))
        .on_click(ctx.on(move || {
            let (all, at) = large(&shown, &name);
            Act::View(all, at)
        }))
}

/// A picture between paragraphs: as wide as the text (or, a tall one, as its shape is at its tallest), as tall as its
/// shape, rounded.
pub fn wide(shown: &Shown, m: &Media, ctx: &Ctx) -> AnyElement {
    let ratio = shape(m);
    aspect(div(), ratio)
        .w_full()
        .max_w(px((tallest() * ratio).round()))
        .rounded(px(12.))
        .overflow_hidden()
        .child(
            media(SharedString::from(format!("ask/{}/pic/{}", shown.ask.id, m.name)), shown, m, ObjectFit::Fill, ctx)
                .size_full(),
        )
        .into_any_element()
}

/// A picture button: its picture (as wide as it, PICTURE_TALL times that at most, shown whole) over its button.
pub fn picture_button(shown: &Shown, m: &Media, button: AnyElement, ctx: &Ctx) -> AnyElement {
    let ratio = shape(m).max(1. / PICTURE_TALL);
    column()
        .gap(px(6.))
        .child(
            aspect(div(), ratio)
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(ctx.look.fg.opacity(0.12))
                .overflow_hidden()
                .child(
                    media(
                        SharedString::from(format!("ask/{}/button-pic/{}", shown.ask.id, m.name)),
                        shown,
                        m,
                        ObjectFit::Contain,
                        ctx,
                    )
                    .size_full()
                    .hover(|el| el.opacity(0.94)),
                ),
        )
        .child(button)
        .into_any_element()
}

/// An ask's picture buttons, as many to a row as fit PICTURE_BUTTON wide each (PICTURE_ROW at most), each as wide as
/// the row shares out, a picture button wrapping whole (PictureGrid).
pub fn grid(shown: &Shown, units: Vec<AnyElement>) -> AnyElement {
    use ask_card::{PICTURE_BUTTON, PICTURE_GAP, PICTURE_ROW};
    let id = shown.ask.id.clone();
    let width = GRID_W.with_borrow(|g| g.get(&id).copied()).unwrap_or(PICTURE_BUTTON * PICTURE_ROW as f32);
    let (n, w) = ask_card::grid_cells(width, PICTURE_BUTTON, PICTURE_ROW, PICTURE_GAP);
    let mut rows = column().gap(px(PICTURE_GAP));
    let mut units = units.into_iter().peekable();
    while units.peek().is_some() {
        let mut row = div().flex().flex_row().items_start().gap(px(PICTURE_GAP));
        for unit in units.by_ref().take(n) {
            row = row.child(div().w(px(w)).flex_none().child(unit));
        }
        rows = rows.child(row);
    }
    div()
        .relative()
        .w_full()
        .child(rows)
        .child(
            canvas(
                move |bounds, window, _| {
                    let w = f32::from(bounds.size.width);
                    let was = GRID_W.with_borrow_mut(|g| g.insert(id.clone(), w));
                    if was.is_none_or(|was| (was - w).abs() > 0.5) {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

/// A number's round badge (number_badge): what ties a preview to its button.
pub fn number_badge(n: usize, ctx: &Ctx) -> Div {
    div()
        .flex_none()
        .size(px(20.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().opacity(0.6))
        .text_color(gpui::white())
        .text_size(px(ctx.look.body * 0.85))
        .font_weight(gpui::FontWeight::BOLD)
        .child(n.to_string())
}

/// A cut ask's taste of its pictures in a row, its Show more at the row's end (Previews).
pub fn previews(shown: &Shown, show: AnyElement, ctx: &Ctx) -> AnyElement {
    let numbers = shown.numbers();
    let (strip, more) = ask_card::preview_strip(&shown.previews());
    let last = strip.len().saturating_sub(1);
    let mut row = row_box().gap(px(8.));
    for (i, (m, width)) in strip.iter().enumerate() {
        let frame = media(SharedString::from(format!("ask/{}/preview/{}", shown.ask.id, m.name)), shown, m, ObjectFit::Cover, ctx)
            .flex_none()
            .w(px(*width))
            .h(px(PREVIEW_TALL))
            .rounded(px(10.))
            .border_1()
            .border_color(ctx.look.fg.opacity(0.12))
            .when_some(numbers.get(&m.name), |el, n| {
                el.child(number_badge(*n, ctx).absolute().top(px(5.)).left(px(5.)))
            })
            .when(i == last && more > 0, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::black().opacity(0.5))
                        .text_color(gpui::white())
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_size(px(ctx.look.body * 1.2))
                        .child(say("git.added", &[("n", more.into())])),
                )
            });
        row = row.child(frame);
    }
    row.child(show).into_any_element()
}
