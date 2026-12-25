//! For a scripted run (Baude's --snapshot), whose windows are off the screen: its pointer is the script's alone, and what
//! it presses is found by name, wherever it's drawn. Nothing here does anything in a run begin wasn't called in.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use gpui::{AnyElement, App, Bounds, Context, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Styled as _, Window, WindowId, canvas, point, px};

#[derive(Clone, Copy)]
struct Pointer {
    at: Point<Pixels>,
    held: Option<MouseButton>,
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static POINTERS: RefCell<HashMap<WindowId, Pointer>> = RefCell::default();
    static PLACES: RefCell<HashMap<(WindowId, String), Bounds<Pixels>>> = RefCell::default();
}

/// This run is a script's, before its first window.
pub fn begin() {
    ON.set(true);
}

/// The script's pointer heard as it's moved and pressed: over the whole window, under everything.
pub(crate) fn hears_pointer() -> Option<impl IntoElement> {
    ON.get().then(|| {
        canvas(
            |_, _, _| {},
            |_, _, window, _| {
                // (as each is first handed round, before what it's over sees it)
                window.on_mouse_event(|ev: &MouseMoveEvent, phase, window, cx| if phase.capture() { keep(window, cx, ev.position, ev.pressed_button) });
                window.on_mouse_event(|ev: &MouseDownEvent, phase, window, cx| if phase.capture() { keep(window, cx, ev.position, Some(ev.button)) });
                window.on_mouse_event(|ev: &MouseUpEvent, phase, window, cx| if phase.capture() { keep(window, cx, ev.position, None) });
            },
        )
        .absolute()
        .size_full()
    })
}

fn keep(window: &mut Window, cx: &mut App, at: Point<Pixels>, held: Option<MouseButton>) {
    let was = POINTERS.with_borrow_mut(|p| p.insert(window.window_handle().window_id(), Pointer { at, held }));
    // (BAUDE_SCENE_JOLT=1: the machine's own read in after everything the script's does, as it otherwise is now and then,
    // to see that a scene doesn't lean on where that is)
    if was.is_none_or(|was| was.at != at || was.held != held) && std::env::var_os("BAUDE_SCENE_JOLT").is_some() {
        window.defer(cx, |window, cx| window.bounds_changed(cx));
    }
}

/// The machine's own pointer is read into a window as it opens and whenever its bounds or its being in front may have
/// changed: the script's put back, or, before it has one, none over the window.
pub(crate) fn keeps_pointer<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    if !ON.get() {
        return;
    }
    put_back(window, cx);
    cx.observe_window_bounds(window, |_, window, cx| put_back(window, cx)).detach();
}

fn put_back(window: &mut Window, cx: &mut App) {
    // (once whatever's being updated is let go of: before the next draw)
    window.defer(cx, |window, cx| {
        let none = Pointer { at: point(px(-1.), px(-1.)), held: None };
        let Pointer { at, held } = POINTERS.with_borrow(|p| p.get(&window.window_handle().window_id()).copied()).unwrap_or(none);
        if window.mouse_position() != at {
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: held, modifiers: window.modifiers() }), cx);
        }
    });
}

/// A child of what a script may press, for place to find it by this name.
pub fn named(name: impl std::fmt::Display) -> Option<AnyElement> {
    ON.get().then(|| {
        let name = name.to_string();
        canvas(
            move |bounds, window, _| {
                PLACES.with_borrow_mut(|p| p.insert((window.window_handle().window_id(), name), bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    })
}

/// Where what has this name was last drawn in the window.
pub fn place(name: &str, window: &Window) -> Option<Bounds<Pixels>> {
    PLACES.with_borrow(|p| p.get(&(window.window_handle().window_id(), name.to_owned())).copied())
}

/// Every name's place forgotten: place finds what's drawn from now on.
pub fn forget_places() {
    PLACES.with_borrow_mut(HashMap::clear);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, InteractiveElement as _, ParentElement as _, Render, StatefulInteractiveElement as _, TestAppContext, div};

    struct Page(bool);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // (it moves once it's pressed)
            div().size_full().pt(px(if self.0 { 90. } else { 30. })).child(
                div().id("b").relative().w(px(40.)).h(px(20.)).children(named("the button")).on_click(cx.listener(|this, _, _, cx| {
                    this.0 = !this.0;
                    cx.notify();
                })),
            )
        }
    }

    /// The script's pointer is where it was put, held as it was, whenever the machine's own is read; what has a name is
    /// found where it is now.
    #[gpui::test]
    fn the_scripts_pointer_is_its_own(cx: &mut TestAppContext) {
        begin();
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let page = cx.new(|_| Page(false));
            crate::Root::new(page, window, cx)
        });
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        draw(cx);
        cx.update(|window, _| assert_eq!(window.mouse_position(), point(px(-1.), px(-1.)), "none till it has one"));
        for top in [30., 90.] {
            forget_places();
            cx.update(|window, _| window.refresh());
            draw(cx);
            let at = cx.update(|window, _| place("the button", window)).expect("the button's place");
            assert_eq!((at.top(), at.size.height), (px(top), px(20.)));
            cx.simulate_click(at.center(), Default::default());
        }
        let held = point(px(200.), px(140.));
        cx.simulate_mouse_move(held, MouseButton::Left, Default::default());
        cx.update(|window, cx| window.bounds_changed(cx));
        cx.run_until_parked();
        cx.update(|window, _| assert_eq!(window.mouse_position(), held));
        let kept = POINTERS.with_borrow(|p| p.values().next().copied()).unwrap();
        assert_eq!(kept.held, Some(MouseButton::Left));
    }
}
