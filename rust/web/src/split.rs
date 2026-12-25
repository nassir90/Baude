//! The edge of a bar at the window's side, dragged to size it: with the pointer, or the arrow keys once it has them.
//! It says how wide the bar's wanted as it's dragged; whose bar it is keeps that within its least and most, and saves
//! it once the drag's over. Nothing at a phone's width (its stylesheet's), where a bar is the whole window.

use leptos::{
    ev::{KeyboardEvent, PointerEvent},
    html,
    prelude::*,
};

/// How far an arrow key moves the edge.
const STEP: i32 = 16;

/// Which side of the window the bar is at.
#[derive(Clone, Copy, PartialEq)]
#[allow(dead_code)] // (the left bar's is its own to put in)
pub enum Side {
    Left,
    Right,
}

#[component]
pub fn Split(
    side: Side,
    /// The bar's name, for a screen reader.
    label: String,
    #[prop(into)] width: Signal<i32>,
    #[prop(into)] least: Signal<i32>,
    #[prop(into)] most: Signal<i32>,
    /// The width wanted, past the least and most too.
    on_drag: impl Fn(i32) + Clone + 'static,
    /// The drag's over.
    on_end: impl Fn() + Clone + 'static,
) -> impl IntoView {
    let edge = NodeRef::<html::Div>::new();
    // (where the pointer went down, and how wide the bar was)
    let from = RwSignal::new(None::<(i32, i32)>);
    let down = move |e: PointerEvent| {
        if e.button() != 0 {
            return;
        }
        e.prevent_default();
        if let Some(edge) = edge.get_untracked() {
            let _ = edge.set_pointer_capture(e.pointer_id());
        }
        from.set(Some((e.client_x(), width.get_untracked())));
    };
    let moved = {
        let on_drag = on_drag.clone();
        move |e: PointerEvent| {
            let Some((x, was)) = from.get_untracked() else { return };
            let by = e.client_x() - x;
            on_drag(if side == Side::Left { was + by } else { was - by });
        }
    };
    let done = {
        let on_end = on_end.clone();
        move |_: PointerEvent| {
            if from.get_untracked().is_some() {
                from.set(None);
                on_end();
            }
        }
    };
    let key = move |e: KeyboardEvent| {
        let by = match e.key().as_str() {
            "ArrowLeft" => -STEP,
            "ArrowRight" => STEP,
            _ => return,
        };
        e.prevent_default();
        let want = width.get_untracked() + if side == Side::Left { by } else { -by };
        on_drag(want.min(most.get_untracked()).max(least.get_untracked()));
        on_end();
    };
    view! {
        <div node_ref=edge class="split-edge" class:left=side == Side::Left class:right=side == Side::Right
            class:dragged=move || from.with(Option::is_some)
            role="separator" aria-orientation="vertical" tabindex="0" aria-label=label
            aria-valuenow=move || width.get() aria-valuemin=move || least.get() aria-valuemax=move || most.get()
            on:pointerdown=down on:pointermove=moved on:pointerup=done.clone() on:pointercancel=done on:keydown=key></div>
    }
}
