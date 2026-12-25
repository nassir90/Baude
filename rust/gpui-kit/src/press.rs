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
    App, Bounds, ClickEvent, Div, InteractiveElement, IntoElement, Modifiers, MouseButton, MouseClickEvent, MouseDownEvent, MouseUpEvent,
    ParentElement, Pixels, PlatformInput, Point, Stateful, StatefulInteractiveElement, Styled, Window, WindowId, canvas, px, size,
};

use crate::button::Button;

/// Let go of sooner than this, a press is a click (a hand that slips onto the first item picks nothing).
pub const HOLD: Duration = Duration::from_millis(250);
/// Moved less than this, the pointer is still where it was pressed.
const STILL: f64 = 4.;
/// What was right-clicked, where its place isn't known (a link, words picked) or it's no one row (a whole chat): this
/// far round the pointer.
const NEAR: f32 = 12.;
const ROW: f32 = 96.;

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
    let near = || Bounds::centered_at(at, size(px(NEAR * 2.), px(NEAR * 2.)));
    let on = if button { on } else { Some(on.filter(|b| b.size.height <= px(ROW)).unwrap_or_else(near)) };
    PRESS.set(Some(Press { window, at, began: Instant::now(), on, button, picked: false, over: false }));
}

/// Whether the button that opened a menu in this window is still down (dragging then lights items, nothing else).
pub fn held(window: &Window) -> bool {
    now(window).is_some()
}

fn now(window: &Window) -> Option<Press> {
    PRESS.with_borrow(|p| *p).filter(|p| !p.over && p.window == window.window_handle().window_id())
}

/// A window's own part, whatever its buttons go down and up over: a press is over once its release has been heard, or
/// as the next begins (let go of outside the app, its release never heard).
pub(crate) fn ends_presses() -> impl IntoElement {
    canvas(|_, _, _| (), |_, _, window, _| {
        window.on_mouse_event(|_: &MouseDownEvent, phase, _, _| {
            if phase.capture() {
                PRESS.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.over = true;
                    }
                });
            }
        });
        window.on_mouse_event(|_: &MouseUpEvent, phase, window, cx| {
            if phase.capture() && let Some(press) = now(window) {
                window.defer(cx, move |_, _| mark(press.began, |p| p.over = true));
            }
        });
    })
    .absolute()
    .size_0()
}

/// heard told of every release in the window it's drawn in, before anything else is and whatever's over the window: an
/// element under an open menu hears none.
pub fn any_release(heard: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(|_, _, _| (), move |_, _, window, _| {
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
            if phase.capture() {
                heard(window, cx);
            }
        });
    })
    .absolute()
    .size_0()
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
/// what was pressed. mine: whether that press is this menu's to close on.
fn closes_outside<E: InteractiveElement>(el: E, mine: impl Fn(&Press) -> bool + Clone + 'static, close: impl Fn(&mut Window, &mut App) + 'static) -> E {
    let close = Rc::new(close);
    let out = move |ev: &MouseUpEvent, window: &mut Window, cx: &mut App| {
        let Some(press) = let_go(ev, window, cx).filter(|p| mine(p)) else { return };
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
    /// The item the press that opened this menu is let go of over is picked (clicked). What's under the panel hears
    /// nothing of the pointer while it's over it: a click on an item is the item's alone.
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
        self.occlude().on_mouse_up(MouseButton::Left, pick).on_mouse_up(MouseButton::Right, pick)
    }

    /// This menu closed by close when the press that opened it is let go of outside it.
    fn closes_on_release(self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        closes_outside(self, |_| true, close)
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
        let (measured, on, own) = (bounds.clone(), bounds.clone(), bounds);
        let el = self
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                // (the menu takes the focus as it opens: not taken back by what's pressed)
                window.prevent_default();
                if !open {
                    begin_button(ev.position, on.get(), window);
                }
                let up = MouseUpEvent { button: ev.button, position: ev.position, modifiers: ev.modifiers, click_count: ev.click_count };
                press(&ClickEvent::Mouse(MouseClickEvent { down: ev.clone(), up }), window, cx);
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
        // (nor has another's: a menu's own list opened from it, a right-click on one of its rows)
        let mine = move |p: &Press| p.button && own.get().is_some_and(|b: Bounds<Pixels>| b.contains(&p.at));
        if open { closes_outside(el, mine, move |window, cx| out(&ClickEvent::default(), window, cx)) } else { el }
    }
}

/// A row with a right-click menu.
pub trait OpensOnRightClick: InteractiveElement + ParentElement + Styled + Sized {
    /// open told where the right button went down, and where this is ([`begin`]'s on).
    fn opens_on_right_click(self, open: impl Fn(Point<Pixels>, Option<Bounds<Pixels>>, &mut Window, &mut App) + 'static) -> Self {
        let bounds = Rc::new(Cell::new(None));
        let measured = bounds.clone();
        self.relative()
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| open(ev.position, bounds.get(), window, cx))
            .child(canvas(move |b, _, _| measured.set(Some(b)), |_, _, _, _| {}).absolute().size_full().top_0().left_0())
    }
}

impl OpensOnRightClick for Stateful<Div> {}

impl OpensOnPress for Button {
    fn opens_on_press(self, open: bool, toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.toggles_menu(open, Rc::new(toggle))
    }
}
