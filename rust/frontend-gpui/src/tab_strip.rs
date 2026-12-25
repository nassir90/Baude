//! The main area's tab bar (as Adw.TabBar), Baude's and Record's alike: each tab its icon and its name,
//! the one in front a shade darker with its ×; the middle button closes one; dragged, it moves to where it's dropped
//! (libadwaita's tab bar's, as Emission's tabs: B-101). A tab that can't be closed (Baude's chat, pinned first) has no
//! × and isn't dragged, nor is one dropped before it. More tabs than fit keep a width their names can be read at and
//! scroll sideways: a touchpad's by its pixels, a wheel's clicks eased; the one in front scrolled into view as it's
//! picked.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render, RenderOnce,
    ScrollDelta, ScrollHandle, ScrollEvent, StatefulInteractiveElement as _, Styled, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::{ActiveTheme as _, menu::{ContextMenuExt as _, PopupMenu}};

/// A tab as the bar draws it.
pub struct TabLook {
    pub label: String,
    /// Its icon's asset path (adwaita/…, baude/…).
    pub icon: &'static str,
    /// Its tip (a file's path, a page's whole name).
    pub tip: String,
    /// Whether it can be closed (and dragged): a pinned one can't.
    pub closable: bool,
}

/// A tab being dragged: where it was, and its name for what's drawn under the pointer.
#[derive(Clone)]
pub struct TabDrag {
    pub from: usize,
    pub label: String,
}

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dragged(self.label.clone(), cx)
    }
}

/// The × at a tab's end (libadwaita's tab bar's), in ink: closing it, not picking it.
pub fn close_button(id: impl Into<gpui::ElementId>, ink: gpui::Hsla, close: impl Fn(&mut gpui::App) + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .right(px(6.))
        .size(px(20.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(move |el| el.bg(ink.opacity(0.1)))
        .child(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg").size(px(14.)).text_color(ink))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            close(cx);
        })
}

/// What's drawn under the pointer as a tab's dragged: its name.
pub fn dragged(label: String, cx: &gpui::App) -> gpui::Div {
    div().px(px(12.)).py(px(6.)).rounded(px(6.)).bg(cx.theme().popover).text_color(cx.theme().foreground).child(label)
}

/// What the bar asks of its window: a tab picked, closed, or moved (from, to); a tab's right-click menu, if its
/// window has one (Record's: Copy Link, Rename…), made for the tab at.
pub struct TabActions<H: 'static> {
    pub pick: fn(&mut H, usize, &mut Context<H>),
    pub close: fn(&mut H, usize, &mut Context<H>),
    pub moved: fn(&mut H, usize, usize, &mut Context<H>),
    pub menu: Option<std::rc::Rc<dyn Fn(PopupMenu, usize, &gpui::App) -> PopupMenu>>,
}

/// A tab's least width, where there are more than fit.
const LEAST: f32 = 120.;
/// How long a click of a wheel takes to scroll what it does.
const EASE: Duration = Duration::from_millis(150);

/// Where a bar's scrolled, kept from frame to frame.
#[derive(Default)]
struct Scrolled {
    row: ScrollHandle,
    /// The tab last brought into view: which, of how many, in how wide a bar.
    seen: Option<(usize, usize, i32)>,
    /// A wheel's click under way: when it began, from where, to where.
    glide: Option<(Instant, f32, f32)>,
}

impl Scrolled {
    /// This frame's place, a click of the wheel's under way; whether there's more to come.
    fn step(&mut self, now: Instant) -> bool {
        let Some((began, from, to)) = self.glide else { return false };
        let done = (now.saturating_duration_since(began).as_secs_f32() / EASE.as_secs_f32()).min(1.);
        let at = from + (to - from) * (1. - (1. - done).powi(3));
        self.row.set_offset(point(px(-at), px(0.)));
        if done >= 1. {
            self.glide = None;
        }
        self.glide.is_some()
    }

    /// The tab in front brought into view, once per tab, number of them and width; whether that's still to do.
    fn show(&mut self, selected: usize, count: usize) -> bool {
        let key = (selected, count, f32::from(self.row.bounds().size.width).round() as i32);
        // (none open: none to show)
        if selected >= count {
            self.seen = None;
        }
        if selected >= count || self.seen == Some(key) {
            return false;
        }
        // (as it's laid out with this many: a tab just opened, from the next frame)
        let shown = self.row.children_count() == count && super::side_pages::bring_in_view(&self.row, selected);
        if shown {
            self.glide = None;
            self.seen = Some(key);
        }
        !shown
    }

    /// A wheel's click, by pixels: on from where the one before it was going, never past either end.
    fn click(&mut self, by: f32, now: Instant) {
        let at = -f32::from(self.row.offset().x);
        let end = f32::from(self.row.max_offset().x);
        let to = (self.glide.map_or(at, |(_, _, to)| to) - by).clamp(0., end.max(0.));
        self.glide = Some((now, at, to));
    }
}

/// The bar's row of tabs in what scrolls it.
#[derive(IntoElement)]
struct Strip {
    id: gpui::ElementId,
    tabs: Vec<AnyElement>,
    selected: usize,
}

impl RenderOnce for Strip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, tabs, selected } = self;
        let scrolled = window.use_keyed_state(id.clone(), cx, |_, _| Scrolled::default());
        let count = tabs.len();
        let (row, more) = scrolled.update(cx, |this, _| {
            let gliding = this.step(Instant::now());
            let unseen = this.show(selected, count);
            (this.row.clone(), gliding || unseen)
        });
        #[cfg(test)]
        tests::ROW.set(Some(row.clone()));
        if more {
            window.request_animation_frame();
        }
        let view = window.current_view();
        div()
            .relative()
            .w_full()
            .h(px(34.))
            .pb(px(3.))
            .child(div().id(id).flex().flex_row().size_full().gap(px(2.)).overflow_x_scroll().track_scroll(&row).children(tabs))
            // (a wheel's clicks taken before the row jumps by them)
            .child(
                canvas(
                    {
                        let scrolled = scrolled.clone();
                        move |bounds, window, cx| {
                            // (another width than the tab in front was brought into view at)
                            if scrolled.read(cx).seen.is_some_and(|(_, _, wide)| wide != f32::from(bounds.size.width).round() as i32) {
                                window.request_animation_frame();
                            }
                            window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                        }
                    },
                    move |_, hitbox, window, _| {
                        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                            let ScrollDelta::Lines(lines) = event.delta else { return };
                            let by = if lines.x == 0. { lines.y } else { lines.x };
                            if phase != gpui::DispatchPhase::Capture || by == 0. || !hitbox.should_handle_scroll(window) {
                                return;
                            }
                            if scrolled.read(cx).row.max_offset().x <= px(0.) {
                                return;
                            }
                            // (the system set to reduce motion: there at once)
                            let still = cx.reduce_motion();
                            let now = Instant::now();
                            let began = if still { now.checked_sub(EASE).unwrap_or(now) } else { now };
                            scrolled.update(cx, |this, _| this.click(by * CLICK, began));
                            cx.stop_propagation();
                            cx.notify(view);
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

/// How far a line of a wheel's click scrolls.
const CLICK: f32 = 24.;

/// The bar: tabs in order, selected the one in front; me the window's entity its actions go to.
pub fn strip<H: 'static>(tabs: Vec<TabLook>, selected: usize, me: Entity<H>, actions: TabActions<H>, cx: &gpui::App) -> AnyElement {
    let ink = cx.theme().foreground;
    let TabActions { pick, close, moved, menu } = actions;
    let id = gpui::ElementId::NamedInteger("main-tabs".into(), me.entity_id().as_u64());
    let mut drawn = Vec::with_capacity(tabs.len());
    for (i, tab) in tabs.into_iter().enumerate() {
        let TabLook { label, icon, tip, closable } = tab;
        let picked = i == selected;
        let (on_pick, on_close, on_middle, on_drop) = (me.clone(), me.clone(), me.clone(), me.clone());
        let drag = TabDrag { from: i, label: label.clone() };
        let tab = div()
                .id(("main-tab", i))
                .flex_1()
                .min_w(px(LEAST))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .relative()
                .rounded(px(6.))
                .px(px(28.))
                .text_color(ink)
                .when(picked, |el| el.bg(ink.opacity(0.1)))
                .hover(|el| el.bg(ink.opacity(0.07)))
                .child(gpui_kit::Icon::empty().path(icon).size(px(14.)))
                .child(div().truncate().child(label))
                .when(picked && closable, |el| {
                    el.child(close_button(("main-tab-close", i), ink, move |cx| on_close.update(cx, |this, cx| close(this, i, cx))))
                })
                .on_click(move |_, _, cx| on_pick.update(cx, |this, cx| pick(this, i, cx)))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .when(closable, |el| {
                    el.on_mouse_down(gpui::MouseButton::Middle, move |_, _, cx| {
                        cx.stop_propagation();
                        on_middle.update(cx, |this, cx| close(this, i, cx));
                    })
                    .on_drag(drag, |d: &TabDrag, _, _, cx| cx.new(|_| d.clone()))
                    .drag_over::<TabDrag>(move |el, _, _, _| el.bg(ink.opacity(0.12)))
                    .on_drop(move |d: &TabDrag, _, cx| on_drop.update(cx, |this, cx| moved(this, d.from, i, cx)))
                });
        // (its right-click menu, where its window has one)
        drawn.push(match menu.clone() {
            Some(menu) => tab.context_menu(move |m, _, cx| menu(m, i, cx)).into_any_element(),
            None => tab.into_any_element(),
        });
    }
    Strip { id, tabs: drawn, selected }.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// The row last drawn.
        pub(super) static ROW: std::cell::RefCell<Option<ScrollHandle>> = const { std::cell::RefCell::new(None) };
    }

    struct Bar(usize, usize);

    impl Render for Bar {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let look = |i| TabLook { label: format!("Page {i}"), icon: "adwaita/text-x-generic-symbolic.svg", tip: String::new(), closable: true };
            let actions = TabActions { pick: |this: &mut Self, at, _| this.1 = at, close: |_, _, _| {}, moved: |_, _, _, _| {}, menu: None };
            div().w(px(600.)).child(strip((0..self.0).map(look).collect(), self.1, cx.entity(), actions, cx))
        }
    }

    #[gpui::test]
    fn more_tabs_than_fit_scroll_and_the_one_in_front_is_in_view(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let (bar, cx) = cx.add_window_view(|_, _| Bar(3, 0));
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..4 {
                bar.update(cx, |_, cx| cx.notify());
                cx.run_until_parked();
            }
            ROW.with_borrow(|row| {
                let row = row.clone().unwrap();
                let at = bar.read_with(cx, |bar, _| bar.1);
                let (tab, view) = (row.bounds_for_item(at).unwrap() + row.offset(), row.bounds());
                (tab.size.width, row.max_offset().x, tab.left() >= view.left() && tab.right() <= view.right())
            })
        };
        // (a few share the bar)
        let (wide, over, seen) = settle(cx);
        assert!(wide > px(190.) && over == px(0.) && seen, "{wide:?} {over:?}");
        // (more than fit: each its least, the one in front in view wherever it is)
        for at in [11, 0, 6] {
            bar.update(cx, |bar, _| *bar = Bar(12, at));
            let (wide, over, seen) = settle(cx);
            assert!(wide == px(LEAST) && over > px(800.) && seen, "{at}: {wide:?} {over:?} {seen}");
        }
    }

    #[test]
    fn a_bar_with_no_tabs_asks_for_no_frames() {
        assert!(!Scrolled::default().show(0, 0));
        assert!(Scrolled::default().show(0, 1));
    }

    #[gpui::test]
    fn a_wheels_clicks_add_up(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let (bar, cx) = cx.add_window_view(|_, _| Bar(12, 0));
        let draw = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..3 {
                bar.update(cx, |_, cx| cx.notify());
                cx.run_until_parked();
            }
            ROW.with_borrow(|row| row.as_ref().unwrap().offset().x)
        };
        assert_eq!(draw(cx), px(0.));
        for _ in 0..2 {
            cx.simulate_event(ScrollEvent { position: point(px(300.), px(10.)), delta: ScrollDelta::Lines(point(0., -3.)), ..Default::default() });
        }
        std::thread::sleep(EASE + Duration::from_millis(20));
        assert_eq!(draw(cx), px(-6. * CLICK));
        // (under the bar: not its)
        cx.simulate_event(ScrollEvent { position: point(px(300.), px(60.)), delta: ScrollDelta::Lines(point(0., -3.)), ..Default::default() });
        std::thread::sleep(EASE + Duration::from_millis(20));
        assert_eq!(draw(cx), px(-6. * CLICK));
    }

    #[test]
    fn a_wheels_click_is_eased() {
        let mut bar = Scrolled::default();
        let start = Instant::now();
        // (nothing to scroll: it stays)
        bar.click(-72., start);
        assert!(!bar.step(start + EASE));
        assert_eq!(bar.row.offset().x, px(0.));
        bar.glide = Some((start, 0., 72.));
        assert!(bar.step(start + EASE / 2));
        let half = -f32::from(bar.row.offset().x);
        assert!(half > 36. && half < 72., "{half}");
        assert!(!bar.step(start + EASE));
        assert_eq!(bar.row.offset().x, px(-72.));
    }
}
