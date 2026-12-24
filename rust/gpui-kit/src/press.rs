//! A menu used in one press, everywhere: it opens as the button goes down, the item under the pointer is lit while
//! it's held, and letting go over one picks it (pre-Sayonara's widgets.py). A press let go of within HOLD, or where it
//! began, is a click: the menu stays open for a second one. Let go outside the menu and what opened it, it closes.
//!
//! What opens a menu says so with [`OpensOnPress::opens_on_press`] (a right-click's: [`begin`]); the menu's panel takes
//! the release with [`PicksOnRelease::picks_on_release`]. The items are any with an `on_click`: the release is handed
//! to them as a click.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, ClickEvent, Div, InteractiveElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement, Pixels, PlatformInput, Point, Stateful, StatefulInteractiveElement, Styled, Window, WindowId, canvas,
};

use crate::button::Button;

/// Let go of sooner than this, a press is a click (a hand that slips onto the first item picks nothing).
pub const HOLD: Duration = Duration::from_millis(250);
/// Moved less than this, the pointer is still where it was pressed.
const STILL: f64 = 4.;

/// The press that opened a menu.
#[derive(Clone, Copy)]
struct Press {
    window: WindowId,
    at: Point<Pixels>,
    began: Instant,
    /// What was pressed: let go of there, the menu stays open.
    on: Option<Bounds<Pixels>>,
    /// It was a button: a release there is no item's, even one its menu's box reaches over.
    button: bool,
    /// Its release has picked an item.
    picked: bool,
    /// Its button's up.
    over: bool,
}

thread_local! {
    static PRESS: RefCell<Option<Press>> = const { RefCell::new(None) };
}

/// A right-click went down at `at` and is opening a menu there; `on` is what was right-clicked.
pub fn begin(at: Point<Pixels>, on: Option<Bounds<Pixels>>, window: &Window) {
    start(at, on, false, window);
}

/// A menu's button went down at `at`; `on` is where the button is.
pub(crate) fn begin_button(at: Point<Pixels>, on: Option<Bounds<Pixels>>, window: &Window) {
    start(at, on, true, window);
}

fn start(at: Point<Pixels>, on: Option<Bounds<Pixels>>, button: bool, window: &Window) {
    let window = window.window_handle().window_id();
    PRESS.set(Some(Press { window, at, began: Instant::now(), on, button, picked: false, over: false }));
}

/// Whether the button that opened a menu in this window is still down (dragging then lights items, nothing else).
pub fn held(window: &Window) -> bool {
    now(window).is_some()
}

fn now(window: &Window) -> Option<Press> {
    PRESS.with_borrow(|p| *p).filter(|p| !p.over && p.window == window.window_handle().window_id())
}

/// As if the button had been down for HOLD already.
#[cfg(test)]
pub(crate) fn hold_over() {
    PRESS.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.began -= HOLD;
        }
    });
}

/// The press that began at `began`, if it's still the last one, changed.
fn mark(began: Instant, change: impl FnOnce(&mut Press)) {
    PRESS.with_borrow_mut(|p| {
        if let Some(p) = p.as_mut().filter(|p| p.began == began) {
            change(p);
        }
    });
}

/// The press ended by this release, if it was held long and far enough to be more than a click. Every listener of the
/// one release is told the same: it's over once they've all run.
fn let_go(ev: &MouseUpEvent, window: &mut Window, cx: &mut App) -> Option<Press> {
    let press = now(window)?;
    window.defer(cx, move |_, _| mark(press.began, |p| p.over = true));
    let still = (ev.position - press.at).magnitude() < STILL;
    (press.began.elapsed() >= HOLD && !still).then_some(press)
}

/// close run if the press that opened a menu is let go of outside both the menu (whose panel takes it otherwise) and
/// what was pressed.
fn closes_outside<E: InteractiveElement>(el: E, close: impl Fn(&mut Window, &mut App) + 'static) -> E {
    let close = Rc::new(close);
    let out = move |ev: &MouseUpEvent, window: &mut Window, cx: &mut App| {
        let Some(press) = let_go(ev, window, cx) else { return };
        if press.on.is_some_and(|b| b.contains(&ev.position)) {
            return;
        }
        let close = close.clone();
        // (after the panels have had the release: a menu's own submenu is outside it too)
        window.defer(cx, move |window, cx| {
            if !PRESS.with_borrow(|p| p.is_some_and(|p| p.began == press.began && p.picked)) {
                close(window, cx);
            }
        });
    };
    el.on_mouse_up_out(MouseButton::Left, out.clone()).on_mouse_up_out(MouseButton::Right, out)
}

/// A menu's panel.
pub trait PicksOnRelease: InteractiveElement + Sized {
    /// The item the press that opened this menu is let go of over is picked (clicked).
    fn picks_on_release(self) -> Self {
        let pick = |ev: &MouseUpEvent, window: &mut Window, cx: &mut App| {
            let Some(press) = let_go(ev, window, cx) else { return };
            // (picked by a panel in this one already, or let go of on the button)
            if press.picked || press.button && press.on.is_some_and(|b| b.contains(&ev.position)) {
                return;
            }
            mark(press.began, |p| p.picked = true);
            let position = ev.position;
            // (the keys held with a left press are the pick's: Shift adds to a filter)
            let modifiers = if ev.button == MouseButton::Left { ev.modifiers } else { Modifiers::default() };
            window.defer(cx, move |window, cx| {
                let button = MouseButton::Left;
                let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
                let up = MouseUpEvent { button, position, modifiers, click_count: 1 };
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            });
        };
        self.on_mouse_up(MouseButton::Left, pick).on_mouse_up(MouseButton::Right, pick)
    }

    /// This menu closed by close when the press that opened it is let go of outside it.
    fn closes_on_release(self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        closes_outside(self, close)
    }
}

impl<E: InteractiveElement> PicksOnRelease for E {}

/// A button that opens a menu.
pub trait OpensOnPress: Sized {
    /// toggle opens the menu as the button goes down (or, from the keyboard, as it's activated), and closes it when
    /// it's open; open: whether it is, as drawn.
    fn opens_on_press(self, open: bool, toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self;
}

impl OpensOnPress for Stateful<Div> {
    fn opens_on_press(self, open: bool, toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let toggle: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> = Rc::new(toggle);
        let bounds = Rc::new(Cell::new(None));
        let (press, key, out) = (toggle.clone(), toggle.clone(), toggle);
        let (measured, on) = (bounds.clone(), bounds);
        let el = self
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                // (the menu takes the focus as it opens: not taken back by what's pressed)
                window.prevent_default();
                if !open {
                    begin_button(ev.position, on.get(), window);
                }
                press(&ClickEvent::default(), window, cx);
            })
            .on_mouse_up(MouseButton::Left, |ev, window, cx| {
                let_go(ev, window, cx);
            })
            .on_click(move |ev, window, cx| {
                if !matches!(ev, ClickEvent::Mouse(_)) {
                    key(ev, window, cx);
                }
            })
            .child(canvas(move |b, _, _| measured.set(Some(b)), |_, _, _, _| {}).absolute().size_full().top_0().left_0());
        // (only while its menu's drawn: a press that opened nothing has nothing to close)
        if open { closes_outside(el, move |window, cx| out(&ClickEvent::default(), window, cx)) } else { el }
    }
}

impl OpensOnPress for Button {
    fn opens_on_press(self, open: bool, toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.toggles_menu(open, Rc::new(toggle))
    }
}
