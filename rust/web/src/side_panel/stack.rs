//! A list whose rows open into pages of their own: the row goes up to be its page's header, the rows over it pushed
//! off the top and those under it off the foot; Back puts it back. The list keeps its scroll and what's open in it.

use std::time::Duration;

use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

/// How long a row takes to open into its page, and its page to close into it (the stylesheet's panel-move).
const MOVE: Duration = Duration::from_millis(260);

#[component]
pub fn Stack(
    /// The row whose page is open.
    open: Memo<Option<String>>,
    children: Children,
    /// A row's page, by the row's id.
    page: impl Fn(String) -> AnyView + Send + Sync + 'static,
) -> impl IntoView {
    let stack = NodeRef::<html::Div>::new();
    // (the page drawn: still there as it closes)
    let shown = RwSignal::new(None::<String>);
    let moving = RwSignal::new(None::<bool>);
    let count = StoredValue::new(0u32);
    // Each row told where it goes, from where the one that moves is in the list now.
    let mark = move |id: &str| -> Option<HtmlElement> {
        let stack = stack.get_untracked()?;
        let list = stack.query_selector(".panel-list").ok()??;
        let rows = list.query_selector_all("[data-row]").ok()?;
        let rows: Vec<HtmlElement> = (0..rows.length()).filter_map(|i| rows.item(i)?.dyn_into().ok()).collect();
        let at = rows.iter().position(|r| r.dataset().get("row").as_deref() == Some(id))?;
        for (i, row) in rows.iter().enumerate() {
            let _ = row.class_list().add_1(match i.cmp(&at) {
                std::cmp::Ordering::Less => "goes-up",
                std::cmp::Ordering::Equal => "is-it",
                std::cmp::Ordering::Greater => "goes-down",
            });
        }
        let top = rows[at].get_bounding_client_rect().top() - list.get_bounding_client_rect().top();
        let _ = HtmlElement::style(&stack).set_property("--row-top", &format!("{top}px"));
        Some(rows[at].clone())
    };
    let unmark = move || {
        let Some(rows) = stack.get_untracked().and_then(|s| s.query_selector_all("[data-row]").ok()) else { return };
        for row in (0..rows.length()).filter_map(|i| rows.item(i)?.dyn_into::<Element>().ok()) {
            let _ = row.class_list().remove_3("goes-up", "is-it", "goes-down");
        }
    };
    let focus = |el: Option<Element>| {
        if let Some(el) = el.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            let _ = el.focus();
        }
    };
    Effect::new(move |was: Option<Option<String>>| {
        let now = open.get();
        let was = match was {
            // (as it was left, or one page straight into another: no move)
            None => {
                shown.set(now.clone());
                return now;
            }
            Some(was) if was == now => return now,
            Some(was) => was,
        };
        let opening = now.is_some();
        let turn = count.try_update_value(|n| { *n += 1; *n }).unwrap_or_default();
        unmark();
        let row = match (&was, &now) {
            (Some(_), Some(_)) => None,
            (Some(id), None) | (None, Some(id)) => mark(id),
            (None, None) => None,
        };
        let end = {
            let row = row.clone().map(send_wrapper::SendWrapper::new);
            let now = now.clone();
            move || {
                if count.try_get_value() != Some(turn) { return; }
                unmark();
                moving.set(None);
                shown.set(now);
                if !opening {
                    focus(row.and_then(|r| r.query_selector("button").ok().flatten()));
                }
            }
        };
        if opening {
            shown.set(now.clone());
            request_animation_frame(move || {
                focus(stack.try_get_untracked().flatten().and_then(|s| s.query_selector(".page-back button").ok().flatten()));
            });
        }
        if row.is_none() || super::still() {
            end();
        } else {
            moving.set(Some(opening));
            set_timeout(end, MOVE);
        }
        now
    });
    let covered = move || shown.with(Option::is_some) && moving.get().is_none();
    view! {
        <div class="panel-stack" node_ref=stack class:opening=move || moving.get() == Some(true) class:closing=move || moving.get() == Some(false)>
            <div class="panel-list" class:covered=covered>{children()}</div>
            {move || shown.get().map(|id| view! { <section class="panel-detail">{page(id)}</section> })}
        </div>
    }
}
