//! A person's or a Bot's picture in the round, set into the page as GTK's .picture-shade sets it, or their initials on
//! their colour when there's no picture: Baude's left bar, the Git page's authors and Record's Bots tab draw them so.

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use client_core::{network::Network, operators::{self, Person, Roster}, side_panel::git::text};
use gpui::{AnyElement, Context, Div, FontWeight, Hsla, IntoElement, ParentElement, RenderImage, StyledImage, Styled, div, img, prelude::FluentBuilder, px};

pub fn hex(c: &str) -> Hsla {
    gpui::Rgba::try_from(c).map(Into::into).unwrap_or(gpui::black())
}

/// A picture (or initials) in the round, set into the page (tokens picture-shade.*): three inset shadows over it,
/// its rim darker inward and its middle as it is: a blur all round, one from the top edge, and a hairline ring just
/// inside the edge. inside rounds itself: GPUI's clip is square.
pub fn shaded(inside: impl IntoElement, size_px: f32) -> AnyElement {
    let size = |name: &str| px(client_core::prefs::token_px(&format!("picture-shade.{name}")) as f32);
    let shadow = |color: &str, y: gpui::Pixels, blur: gpui::Pixels, spread: gpui::Pixels| gpui::BoxShadow {
        color: crate::theme::fixed_token(&format!("picture-shade.{color}")).unwrap_or(gpui::transparent_black()),
        offset: gpui::point(px(0.), y),
        blur_radius: blur,
        spread_radius: spread,
        inset: true,
    };
    let none = px(0.);
    div()
        .relative()
        .size(px(size_px))
        .flex_none()
        .rounded_full()
        .overflow_hidden()
        .child(inside)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .shadow(vec![
                    shadow("blur-color", none, size("blur"), none),
                    shadow("top-color", size("top-y"), size("top-blur"), none),
                    shadow("ring-color", none, none, size("ring")),
                ]),
        )
        .into_any_element()
}

/// Someone's or a Bot's initials on their colour, in the round, set into the page (shaded).
pub fn initials(name: &str, size_px: f32) -> AnyElement {
    let (top, bottom, ink) = text::avatar_colors(name);
    let ground = gpui::linear_gradient(180., gpui::linear_color_stop(hex(top), 0.), gpui::linear_color_stop(hex(bottom), 1.));
    lettered(name, ground.into(), hex(ink), size_px)
}

fn lettered(name: &str, ground: gpui::Background, ink: Hsla, size_px: f32) -> AnyElement {
    shaded(
        div()
            .size_full()
            .rounded_full()
            .bg(ground)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(size_px * 0.42))
            .font_weight(FontWeight::BOLD)
            .text_color(ink)
            .child(client_core::desktop::initials(name)),
        size_px,
    )
}

thread_local! {
    /// The operators' pictures, by their SHA-256. The thread's: every window's, and read inside a window's own update.
    static PICTURES: RefCell<BTreeMap<String, Picture>> = const { RefCell::new(BTreeMap::new()) };
}

enum Picture {
    /// Asked of the hosts then: again a minute later, if none had it.
    Asked(std::time::Instant),
    Read(Arc<RenderImage>),
}

const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// An operator's face, the same wherever they're shown: their picture, else their initials on their colour.
pub fn person(person: &Person, size_px: f32) -> AnyElement {
    let picture = person.picture.as_ref().and_then(|sha| PICTURES.with_borrow(|p| match p.get(sha) {
        Some(Picture::Read(image)) => Some(Arc::clone(image)),
        _ => None,
    }));
    if let Some(picture) = picture {
        return shaded(img(picture).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover), size_px);
    }
    let colour = hex(&person.color);
    lettered(&person.name, colour.into(), on(colour), size_px)
}

/// The ink read on a colour: white, or near-black on a light one.
pub fn on(colour: Hsla) -> Hsla {
    let c = gpui::Rgba::from(colour);
    if 0.299 * c.r + 0.587 * c.g + 0.114 * c.b > 0.68 { hex("#0B0B0B") } else { gpui::white() }
}

/// The pictures of the operators known that haven't been read yet, asked for: the window's drawn again as each comes.
pub fn fetch_people<T: 'static>(network: &Network, runtime: &tokio::runtime::Handle, cx: &mut Context<T>) {
    let roster = network.read(Roster::read);
    for id in roster.ids() {
        let Some(sha) = roster.person(id).picture else { continue };
        let wanted = PICTURES.with_borrow_mut(|p| {
            let wanted = match p.get(&sha) {
                None => true,
                Some(Picture::Asked(at)) => at.elapsed() > ASK_AGAIN,
                Some(Picture::Read(_)) => false,
            };
            if wanted {
                p.insert(sha.clone(), Picture::Asked(std::time::Instant::now()));
            }
            wanted
        });
        if !wanted {
            continue;
        }
        let (network, id) = (network.clone(), id.to_owned());
        let read = runtime.spawn(async move { operators::picture(&network, &id).await.and_then(|bytes| crate::skin::decode(&bytes)) });
        cx.spawn(async move |weak, cx| {
            if let Ok(Some(image)) = read.await {
                PICTURES.with_borrow_mut(|p| p.insert(sha, Picture::Read(image)));
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }
}

/// How wide a stack of `n` faces is.
pub fn stack_width(n: usize, size_px: f32) -> f32 {
    if n == 0 { 0. } else { size_px + (n - 1) as f32 * (size_px * 0.6).round() }
}

/// Faces overlapping, the first on top, each ringed in what's behind them (one alone has no ring).
pub fn stack(faces: Vec<AnyElement>, size_px: f32, ground: Hsla) -> Div {
    let (step, ring, n) = ((size_px * 0.6).round(), 1.5, faces.len());
    let mut faces: Vec<_> = faces
        .into_iter()
        .enumerate()
        .map(|(i, face)| {
            div()
                .absolute()
                .top(px(-ring))
                .left(px(i as f32 * step - ring))
                .p(px(ring))
                .rounded_full()
                .when(n > 1, |el| el.bg(ground))
                .child(div().size(px(size_px)).child(face))
        })
        .collect();
    faces.reverse();
    div().relative().flex_none().h(px(size_px)).w(px(stack_width(n, size_px))).children(faces)
}

/// A Bot's face as Baude's left bar draws it: its picture, shaded, else its initials.
pub fn bot_face(name: &str, picture: Option<Arc<RenderImage>>, size_px: f32) -> AnyElement {
    match picture {
        Some(picture) => {
            shaded(img(picture).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover), size_px)
        }
        None => initials(name, size_px),
    }
}
