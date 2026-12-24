//! Layout can visit every row, including rows clipped by an inner scroll area.
//! Build the actual image (which starts GPUI's asset load at layout) only in prepaint.
use gpui::{AnyElement, App, AvailableSpace, Bounds, IntoElement, Pixels, Styled, WindowId, canvas};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Default)]
pub struct Visit(Arc<AtomicBool>);
impl Visit {
    pub fn current(&self) -> bool {
        !self.0.load(Ordering::Acquire)
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Default)]
struct Visible {
    items: HashMap<u64, (Visit, bool)>,
}
impl Visible {
    fn request(&mut self, key: u64, bounds: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Visit> {
        if bounds.intersect(&clip).is_empty() {
            return None;
        }
        let (ticket, seen) = self.items.entry(key).or_default();
        *seen = true;
        Some(ticket.clone())
    }
    fn finish(&mut self) {
        self.items.retain(|_, (ticket, seen)| {
            let keep = std::mem::take(seen);
            if !keep {
                ticket.0.store(true, Ordering::Release);
            }
            keep
        });
    }
}
impl Drop for Visible {
    fn drop(&mut self) {
        for (ticket, _) in self.items.values() {
            ticket.0.store(true, Ordering::Release);
        }
    }
}

thread_local!(static WINDOWS: RefCell<HashMap<WindowId,Visible>> = RefCell::default());

/// Called once per root frame. Deferred until all the prepaints, so a second
/// occurrence in another visible row keeps a shared request alive.
pub fn frame(id: WindowId, open: &[WindowId], cx: &mut App) {
    WINDOWS.with_borrow_mut(|all| all.retain(|w, _| *w == id || open.contains(w)));
    cx.defer(move |_| {
        WINDOWS.with_borrow_mut(|all| {
            if let Some(window) = all.get_mut(&id) {
                window.finish();
            }
        })
    });
}

fn slot<T>(view: &mut Visible, key: u64, bounds: Bounds<Pixels>, mut clip: Bounds<Pixels>, height: Pixels, draw: impl FnOnce(Visit) -> T) -> Option<T> {
    // A clipped descendant below a scroller can have a zero-height mask
    // whose origin is the descendant's own top. Expanding it would make
    // every such tile eligible, however far away.
    if clip.is_empty() || bounds.is_empty() { return None; }
    let margin = height.min(clip.size.height) * 0.5;
    clip.origin.y -= margin;
    clip.size.height += margin * 2.;
    view.request(key, bounds, clip).map(draw)
}

/// Inline alternative text and block images share the same clip, margin and lifetime.
pub(crate) fn visit(key: u64, bounds: Bounds<Pixels>, window: &gpui::Window) -> Option<Visit> {
    let clip = window
        .content_mask()
        .bounds
        .intersect(&Bounds::new(Default::default(), window.viewport_size()));
    let id = window.window_handle().window_id();
    let height = window.viewport_size().height;
    WINDOWS.with_borrow_mut(|all| {
        slot(all.entry(id).or_default(), key, bounds, clip, height, |visit| visit)
    })
}

pub fn visible(key: u64, draw: impl FnOnce(Visit, &mut gpui::Window, &mut App) -> AnyElement + 'static) -> impl IntoElement + Styled {
    canvas(
        move |bounds, window, cx| {
            let ticket = visit(key, bounds, window)?;
            let mut child = draw(ticket, window, cx);
            child.prepaint_as_root(bounds.origin, bounds.size.map(AvailableSpace::Definite), window, cx);
            Some(child)
        },
        |_, child, window, cx| {
            if let Some(mut item) = child {
                item.paint(window, cx)
            }
        },
    )
}

pub(crate) type PixelsReady = Option<Result<Arc<gpui::RenderImage>, gpui::ImageCacheError>>;
type Load = fn(&gpui::Resource, &mut gpui::Window, &mut App) -> PixelsReady;
static LOAD: std::sync::OnceLock<Load> = std::sync::OnceLock::new();
pub fn set_loader(loader: Load) {
    let _ = LOAD.set(loader);
}

pub fn resolve(source: gpui::ImageSource, window: &mut gpui::Window, cx: &mut App) -> PixelsReady {
    match source {
        gpui::ImageSource::Custom(load) => load(window, cx),
        gpui::ImageSource::Resource(r) => match LOAD.get() {
            Some(load) => load(&r, window, cx),
            None => window.use_asset::<gpui::ImgResourceLoader>(&r, cx),
        },
        gpui::ImageSource::Render(data) => Some(Ok(data)),
        _ => unreachable!("thumbnail inputs are paths, URLs or custom decoders"),
    }
}

pub fn unavailable(label: &str, cx: &App) -> AnyElement {
    use crate::ActiveTheme as _;
    use gpui::ParentElement as _;
    gpui::div().size_full().overflow_hidden().text_color(cx.theme().muted_foreground)
        .child(format!("⊠ {label}")).into_any_element()
}

/// GPUI delays with_loading by 200ms. Keep the placeholder through decode as well as fetch.
pub fn image(source: gpui::ImageSource, label: &str, fit: gpui::ObjectFit, radius: Pixels, window: &mut gpui::Window, cx: &mut App) -> AnyElement {
    use gpui::{ParentElement as _, StyledImage as _};
    match resolve(source, window, cx) {
        // An in-flow image contributes its intrinsic aspect to layout. Fit
        // against the reserved rectangle instead, including its four corners.
        Some(Ok(data)) => gpui::div().relative().size_full().overflow_hidden().child(
            gpui::img(data).absolute().inset_0().size_full().object_fit(fit).rounded(radius)
        ).into_any_element(),
        Some(Err(_)) => unavailable(label, cx),
        None => loading(cx)(),
    }
}

pub fn loading(cx: &App) -> impl Fn() -> gpui::AnyElement + use<> {
    use gpui::{IntoElement as _, ParentElement as _, Styled as _};
    use crate::ActiveTheme as _;
    let color = cx.theme().muted_foreground;
    move || {
        gpui::div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(color.opacity(0.08))
            .text_color(color)
            .child("…")
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};
    fn rect(y: i32, h: i32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(y as f32)), size(px(80.), px(h as f32)))
    }
    #[test]
    fn only_intersecting_tiles_request_images() {
        let mut view = Visible::default();
        for top in [0, 1500, 29700] {
            let loaded: Vec<_> = (0..300)
                .filter(|i| view.request(*i, rect(*i as i32 * 100, 100), rect(top, 300)).is_some())
                .collect();
            let first = top as u64 / 100;
            assert_eq!(loaded, vec![first, first + 1, first + 2]);
            view.finish();
            assert_eq!(view.items.len(), 3);
        }
    }
    #[test]
    fn offscreen_slots_do_not_call_the_loader() {
        let mut view = Visible::default();
        let mut calls = Vec::new();
        for row in 0..300 {
            slot(&mut view, row, rect(row as i32*100,100), rect(1000,300), px(300.), |_| calls.push(row));
        }
        assert_eq!(calls, [8,9,10,11,12,13,14]);
        let far = rect(25000, 100);
        let clipped = far.intersect(&rect(1000,300));
        assert!(slot(&mut view, 250, far, clipped, px(300.), |_| panic!("empty mask expanded")).is_none());
    }

    #[test]
    fn stale_thumbnail_cannot_replace_the_next_visit() {
        let mut view = Visible::default();
        let tile = rect(0, 100);
        let old = view.request(1, tile, tile).unwrap();
        view.finish();
        assert!(view.request(1, tile, rect(100, 50)).is_none());
        view.finish();
        let new = view.request(1, tile, rect(99, 50)).unwrap();
        assert!(!old.current());
        assert!(new.current());
        assert!(!old.same(&new));
    }
}
