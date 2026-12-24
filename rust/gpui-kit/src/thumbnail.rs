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

pub fn visible(key: u64, draw: impl FnOnce(Visit, &mut App) -> AnyElement + 'static) -> impl IntoElement + Styled {
    canvas(
        move |bounds, window, cx| {
            let clip = window
                .content_mask()
                .bounds
                .intersect(&Bounds::new(Default::default(), window.viewport_size()));
            let id = window.window_handle().window_id();
            let ticket = WINDOWS.with_borrow_mut(|all| all.entry(id).or_default().request(key, bounds, clip))?;
            let mut child = draw(ticket, cx);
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

/// GPUI tracks loading state only for images with an element ID. The
/// containing tile supplies the unique parent ID for each slot.
pub fn image(source: gpui::ImageSource, cx: &App) -> impl IntoElement + Styled + gpui::StyledImage + use<> {
    use gpui::{InteractiveElement as _, StyledImage as _};
    gpui::img(source).id("thumbnail-image").with_loading(loading(cx))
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
