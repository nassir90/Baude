//! One press used through real windows' events: a button's menu and a right-click's, dragged to an item.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers, MouseButton, ParentElement as _, Pixels, Point, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
};

use crate::{
    WindowExt as _,
    button::Button,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    press::{self, OpensOnPress as _, PicksOnRelease as _},
};

type Picked = Rc<RefCell<Vec<&'static str>>>;

/// A button's menu at the top left, a hand-made one at the right, and a right-click's in the lower half.
struct Menus {
    picked: Picked,
    open: bool,
}

const LABELS: [&str; 3] = ["Rename", "Run Again", "Archive"];

fn filled(menu: PopupMenu, picked: &Picked) -> PopupMenu {
    LABELS.iter().fold(menu, |menu, label| {
        let picked = picked.clone();
        menu.item(PopupMenuItem::new(*label).on_click(move |_, _, _| picked.borrow_mut().push(label)))
    })
}

impl Render for Menus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (one, two, three, under) = (self.picked.clone(), self.picked.clone(), self.picked.clone(), self.picked.clone());
        div()
            .size_full()
            .child(
                div().absolute().top_0().left_0().child(
                    Button::new("menu").w(px(80.)).h(px(20.)).dropdown_menu(move |menu, _, _| filled(menu, &one)),
                ),
            )
            .child(
                // (as a list opened from a row of a menu lies over the menu's other rows)
                gpui::StatefulInteractiveElement::on_click(
                    div().id("under").absolute().top(px(20.)).left(px(200.)).w(px(80.)).h(px(40.)),
                    move |_, _, _| under.borrow_mut().push("under"),
                ),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(200.))
                    .child(div().id("own").w(px(80.)).h(px(20.)).opens_on_press(
                        self.open,
                        cx.listener(|this, _, _, cx| {
                            this.open = !this.open;
                            cx.notify();
                        }),
                    ))
                    .children(self.open.then(|| {
                        div().id("list").picks_on_release().absolute().top(px(20.)).w(px(80.)).h(px(20.)).child(
                            gpui::StatefulInteractiveElement::on_click(div().id("item").size_full(), move |_, _, _| {
                                two.borrow_mut().push("own")
                            }),
                        )
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top(px(200.))
                    .left_0()
                    .w(px(300.))
                    .h(px(30.))
                    .context_menu(move |menu, _, _| filled(menu, &three)),
            )
    }
}

fn window(cx: &mut TestAppContext) -> (Picked, &mut VisualTestContext) {
    cx.update(crate::init);
    let picked = Picked::default();
    let ours = picked.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let menus = gpui::AppContext::new(cx, |_| Menus { picked: ours, open: false });
        crate::Root::new(menus, window, cx)
    });
    cx.simulate_resize(gpui::size(px(800.), px(600.)));
    cx.run_until_parked();
    (picked, cx)
}

fn down(cx: &mut VisualTestContext, at: Point<Pixels>, button: MouseButton) {
    cx.simulate_mouse_down(at, button, Modifiers::default());
    cx.run_until_parked();
}

/// The button held long enough to be more than a click, moved to `to` and let go of.
fn drag_to(cx: &mut VisualTestContext, to: Point<Pixels>, button: MouseButton) {
    press::hold_over();
    up(cx, to, button);
}

fn up(cx: &mut VisualTestContext, to: Point<Pixels>, button: MouseButton) {
    cx.simulate_mouse_move(to, button, Modifiers::default());
    cx.simulate_mouse_up(to, button, Modifiers::default());
    cx.run_until_parked();
}

fn taken(picked: &Picked) -> Vec<&'static str> {
    std::mem::take(&mut picked.borrow_mut())
}

const LEFT: MouseButton = MouseButton::Left;
const RIGHT: MouseButton = MouseButton::Right;

#[gpui::test]
fn a_buttons_menu_is_dragged_through_in_one_press(cx: &mut TestAppContext) {
    let (picked, cx) = window(cx);
    let (button, second) = (point(px(20.), px(10.)), point(px(40.), px(78.)));
    down(cx, button, LEFT);
    drag_to(cx, second, LEFT);
    assert_eq!(taken(&picked), ["Run Again"]);
    // (closed by the pick: a click where the item was is no item's)
    cx.simulate_click(second, Modifiers::default());
    assert!(taken(&picked).is_empty());

    // (a click opens it, and a second one picks, once)
    cx.simulate_click(button, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_click(second, Modifiers::default());
    assert_eq!(taken(&picked), ["Run Again"]);

    // (let go of off it: closed, nothing picked)
    down(cx, button, LEFT);
    drag_to(cx, point(px(500.), px(400.)), LEFT);
    cx.simulate_click(second, Modifiers::default());
    assert!(taken(&picked).is_empty());

    // (let go of on the button after a hold: open still)
    down(cx, button, LEFT);
    drag_to(cx, point(px(60.), px(12.)), LEFT);
    cx.simulate_click(second, Modifiers::default());
    assert_eq!(taken(&picked), ["Run Again"]);
}

#[gpui::test]
fn a_hand_made_list_is_too(cx: &mut TestAppContext) {
    let (picked, cx) = window(cx);
    let (button, item) = (point(px(220.), px(10.)), point(px(220.), px(30.)));
    down(cx, button, LEFT);
    drag_to(cx, item, LEFT);
    assert_eq!(taken(&picked), ["own"]);
    // (open still, as its item leaves it: let go of outside after another press, it's closed)
    cx.simulate_click(button, Modifiers::default());
    cx.run_until_parked();
    down(cx, button, LEFT);
    drag_to(cx, point(px(500.), px(400.)), LEFT);
    cx.simulate_click(item, Modifiers::default());
    assert_eq!(taken(&picked), ["under"], "the list's gone");
}

#[gpui::test]
fn a_right_clicks_menu_is_dragged_through_and_a_slip_picks_nothing(cx: &mut TestAppContext) {
    let (picked, cx) = window(cx);
    let (at, first) = (point(px(20.), px(210.)), point(px(60.), px(230.)));
    down(cx, at, RIGHT);
    up(cx, first, RIGHT);
    assert!(taken(&picked).is_empty(), "a quick press is a click");
    cx.simulate_click(first, Modifiers::default());
    assert_eq!(taken(&picked), ["Rename"], "and leaves it open");
    down(cx, at, RIGHT);
    drag_to(cx, first, RIGHT);
    assert_eq!(taken(&picked), ["Rename"]);
}

#[gpui::test]
fn a_letter_alone_picks_its_item(cx: &mut TestAppContext) {
    let (picked, cx) = window(cx);
    let at = point(px(20.), px(210.));
    // (Rename has the R; Run Again's its A, and Archive's its own next free letter)
    for (key, item) in [("r", "Rename"), ("a", "Run Again"), ("c", "Archive")] {
        down(cx, at, RIGHT);
        up(cx, at, RIGHT);
        cx.simulate_keystrokes(key);
        assert_eq!(taken(&picked), [item]);
    }
    down(cx, at, RIGHT);
    up(cx, at, RIGHT);
    cx.simulate_keystrokes("z");
    cx.simulate_keystrokes("cmd-r");
    assert!(taken(&picked).is_empty());
    cx.simulate_keystrokes("r");
    assert_eq!(taken(&picked), ["Rename"], "open still");
}

#[gpui::test]
fn a_press_ends_with_its_release_whatever_became_of_its_menu(cx: &mut TestAppContext) {
    let (picked, cx) = window(cx);
    let at = point(px(20.), px(210.));
    down(cx, at, RIGHT);
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|window, _| press::held(window)), "the button's still down");
    up(cx, at, RIGHT);
    assert!(!cx.update(|window, _| press::held(window)));
    assert!(taken(&picked).is_empty());
}

#[gpui::test]
fn a_click_on_a_list_isnt_whats_under_its(cx: &mut TestAppContext) {
    let (picked, cx) = window(cx);
    let (button, item, below) = (point(px(220.), px(10.)), point(px(220.), px(30.)), point(px(220.), px(50.)));
    cx.simulate_click(item, Modifiers::default());
    assert_eq!(taken(&picked), ["under"], "nothing over it");
    cx.simulate_click(button, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_click(item, Modifiers::default());
    assert_eq!(taken(&picked), ["own"]);
    cx.simulate_click(below, Modifiers::default());
    assert_eq!(taken(&picked), ["under"], "past the list's end it's still there to click");
}

/// A menu under a button, a submenu's and a dialog's item in it, and a popover, beside a field that has the keys.
struct Beside {
    field: FocusHandle,
    said: FocusHandle,
    picked: Picked,
}

impl Render for Beside {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picked = self.picked.clone();
        div()
            .size_full()
            .child(Button::new("menu").w(px(80.)).h(px(20.)).dropdown_menu(move |menu, window, cx| {
                let picked = picked.clone();
                filled(menu, &picked)
                    .item(PopupMenuItem::new("Name").on_click(|_, window, cx| window.open_dialog(cx, |dialog, _, _| dialog.title("Name"))))
                    .submenu("More", window, cx, move |menu, _, _| filled(menu, &picked))
            }))
            .child(crate::popover::Popover::new("popover").trigger(Button::new("list").w(px(80.)).h(px(20.))).child("A list"))
            .child(div().id("field").w(px(80.)).h(px(20.)).track_focus(&self.field))
            // (as a transcript: pressed, it takes the focus itself)
            .child(div().id("said").w(px(80.)).h(px(20.)).track_focus(&self.said).context_menu({
                let picked = self.picked.clone();
                move |menu, _, _| filled(menu, &picked)
            }))
            .children(crate::Root::render_dialog_layer(window, cx))
    }
}

/// Given something with the keys, when a menu, a popover or a dialog opened from a menu is closed, by its key or by
/// what's picked, then what had the keys has them again (BaudeInternal#834).
#[gpui::test]
fn the_keys_go_back_as_a_menu_closes(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let field = cx.update(|cx| cx.focus_handle());
    let said = cx.update(|cx| cx.focus_handle());
    let view = Beside { field: field.clone(), said, picked: Picked::default() };
    let picked = view.picked.clone();
    let (_, cx) = cx.add_window_view(|window, cx| crate::Root::new(cx.new(|_| view), window, cx));
    cx.update(|window, cx| window.focus(&field, cx));
    cx.run_until_parked();
    for (at, keys, what) in [
        (10., "escape", "a menu closed"),
        (10., "down enter", "an item picked"),
        (10., "up right escape", "closed from a submenu"),
        (10., "up right enter", "a submenu's item picked"),
        (10., "up up enter escape", "a dialog opened from it closed"),
        (30., "escape", "a popover closed"),
    ] {
        cx.simulate_click(point(px(10.), px(at)), Modifiers::default());
        cx.run_until_parked();
        assert!(!cx.update(|window, _| field.is_focused(window)), "{what}: it had the keys while it was open");
        for key in keys.split(' ') {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        }
        assert!(cx.update(|window, _| field.is_focused(window)), "{what}");
    }
    assert_eq!(*picked.borrow(), ["Rename", "Rename"]);

    // A right-click's, twice: the second closes the first.
    for y in [65., 75.] {
        cx.simulate_mouse_down(point(px(10.), px(y)), MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(point(px(10.), px(y)), MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        assert!(!cx.update(|window, _| field.is_focused(window)), "a right-click's menu: it had the keys while it was open");
    }
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.update(|window, _| field.is_focused(window)), "a right-click's menu closed");
}
