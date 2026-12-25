//! What opens over the page, one of each for every part of it: a menu (a button's or a right-click's, with
//! submenus), a popover (a filter's list, a picker's), a dialog, the two small questions (a name; yes or no), and
//! the quiet status line that says what happened. Menus and popovers are the browser's own popovers, so nothing they
//! open from clips them; dialogs are its modal ones, so the page behind takes no keys.
//!
//! A menu's used in one press, as the desktop's (gpui-kit's press): it opens as the button goes down, and letting go
//! over an item picks it; let go sooner than HOLD it stays open for a second click. On a phone a submenu opens in the
//! menu's place, a row to go back first.

use std::sync::Arc;

use client_core::{copy::say, rt};
use leptos::{
    ev::{KeyboardEvent, MouseEvent, PointerEvent},
    html,
    prelude::*,
};
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use crate::widgets::{Icon, IconButton};

/// Something an item, a button or a dialog does.
pub type Act = Arc<dyn Fn() + Send + Sync>;

/// Let go of sooner than this, a press is a click.
const HOLD: std::time::Duration = std::time::Duration::from_millis(250);
/// How far from the window's edges what's opened stays.
const EDGE: f64 = 8.0;

/// A menu's items, a rule before each section but the first.
#[derive(Clone, Default)]
pub struct Section {
    pub heading: Option<String>,
    pub items: Vec<Item>,
}

impl Section {
    pub fn of(items: impl IntoIterator<Item = Item>) -> Self {
        Self { heading: None, items: items.into_iter().collect() }
    }

    pub fn headed(heading: String, items: impl IntoIterator<Item = Item>) -> Self {
        Self { heading: Some(heading), items: items.into_iter().collect() }
    }
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    pub enabled: bool,
    /// One of several to pick from: whether it's the one picked.
    pub ticked: Option<bool>,
    pub does: Does,
}

#[derive(Clone)]
pub enum Does {
    Act(Act),
    Submenu(Vec<Section>),
}

impl Item {
    pub fn new(label: String, act: impl Fn() + Send + Sync + 'static) -> Self {
        Self { label, enabled: true, ticked: None, does: Does::Act(Arc::new(act)) }
    }

    pub fn submenu(label: String, sections: Vec<Section>) -> Self {
        Self { label, enabled: true, ticked: None, does: Does::Submenu(sections) }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn ticked(mut self, ticked: bool) -> Self {
        self.ticked = Some(ticked);
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Bounds {
    fn of(el: &Element) -> Self {
        let r = el.get_bounding_client_rect();
        Self { left: r.left(), top: r.top(), right: r.right(), bottom: r.bottom() }
    }
}

/// Where something opens.
#[derive(Clone, Copy, PartialEq)]
enum At {
    /// At the pointer.
    Point(f64, f64),
    /// Under a button, from its start (or, `end`, its end); over it where there's no room under.
    Under { button: Bounds, end: bool },
    /// Beside the item it's the submenu of.
    Beside(Bounds),
}

/// Puts el, already shown, where it's to be, all of it in the window.
fn place(el: &HtmlElement, at: At) {
    let Some(window) = web_sys::window() else { return };
    let size = |v: Result<wasm_bindgen::JsValue, _>| v.ok().and_then(|v: wasm_bindgen::JsValue| v.as_f64()).unwrap_or(0.0);
    let (wide, tall) = (size(window.inner_width()), size(window.inner_height()));
    let r = el.get_bounding_client_rect();
    let (w, h) = (r.width(), r.height());
    let (x, y) = match at {
        At::Point(x, y) => (
            if x + w > wide - EDGE { x - w } else { x },
            if y + h > tall - EDGE { y - h } else { y },
        ),
        At::Under { button, end } => (
            if end { button.right - w } else { button.left },
            if button.bottom + 4.0 + h > tall - EDGE && button.top - 4.0 - h >= EDGE { button.top - 4.0 - h } else { button.bottom + 4.0 },
        ),
        At::Beside(item) => (
            if item.right + w > wide - EDGE { item.left - w } else { item.right },
            item.top - 6.0,
        ),
    };
    let x = x.min(wide - EDGE - w).max(EDGE);
    let y = y.min(tall - EDGE - h).max(EDGE);
    let style = el.style();
    let _ = style.set_property("left", &format!("{x}px"));
    let _ = style.set_property("top", &format!("{y}px"));
}

/// Whether the page is a phone's: one pane at a time, submenus in their menu's place (baude.css's same width).
pub fn narrow() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(max-width: 700px)").ok().flatten())
        .is_some_and(|m| m.matches())
}

fn focused() -> Option<SendWrapper<HtmlElement>> {
    web_sys::window()?.document()?.active_element()?.dyn_into().ok().map(SendWrapper::new)
}

fn within(target: Option<web_sys::EventTarget>, selector: &str) -> Option<Element> {
    target?.dyn_into::<Element>().ok()?.closest(selector).ok().flatten()
}

/// A question asked over the page.
#[derive(Clone)]
pub enum Ask {
    /// A name: its field's label, what's in it at first, the button that takes it.
    Name { heading: String, label: String, value: String, go: String, act: Arc<dyn Fn(String) + Send + Sync> },
    /// Yes or no, the yes in red.
    Confirm { heading: String, body: String, go: String, act: Act },
}

/// What the status line says, and what it offers (Undo).
#[derive(Clone)]
struct Said {
    text: String,
    offer: Option<(String, Act)>,
}

#[derive(Clone)]
struct OpenMenu {
    label: String,
    sections: Vec<Section>,
    at: At,
    /// Opened with the keys: its first item takes them.
    keys: bool,
    /// What opened it: a press on it is its own, and it has the keys back as the menu closes.
    from: Option<SendWrapper<HtmlElement>>,
    back: Option<SendWrapper<HtmlElement>>,
    /// The mouse button that opened it, still down since.
    pressed: Option<rt::Instant>,
}

/// The page's one menu, question and status line (in context for the whole window; Overlays draws them).
#[derive(Clone, Copy)]
pub struct Over {
    menu: RwSignal<Option<OpenMenu>>,
    ask: RwSignal<Option<Ask>>,
    said: RwSignal<Option<Said>>,
}

impl Over {
    pub fn new() -> Self {
        Self { menu: RwSignal::new(None), ask: RwSignal::new(None), said: RwSignal::new(None) }
    }

    /// A right-click's menu, at the pointer; nothing for one with no items. e.current_target is what was right-clicked.
    pub fn menu_at(&self, e: &MouseEvent, label: String, sections: Vec<Section>) {
        e.prevent_default();
        e.stop_propagation();
        // (the menu key, Shift+F10: under what has the keys, there being no pointer)
        let keys = e.button() != 2 && !e.ctrl_key();
        let on = e.current_target().and_then(|t| t.dyn_into::<HtmlElement>().ok());
        let at = match &on {
            Some(on) if keys => At::Under { button: Bounds::of(on), end: false },
            _ => At::Point(e.client_x() as f64, e.client_y() as f64),
        };
        self.open(label, sections, at, on, keys, !keys);
    }

    /// A finger held on something: its menu, at the finger.
    pub fn menu_held(&self, x: f64, y: f64, label: String, sections: Vec<Section>) {
        self.open(label, sections, At::Point(x, y), None, false, false);
    }

    fn open(&self, label: String, sections: Vec<Section>, at: At, from: Option<HtmlElement>, keys: bool, pressed: bool) {
        if sections.iter().all(|s| s.items.is_empty()) {
            return;
        }
        self.menu.set(Some(OpenMenu {
            label,
            sections,
            at,
            keys,
            from: from.map(SendWrapper::new),
            back: focused(),
            pressed: pressed.then(rt::Instant::now),
        }));
    }

    pub fn close_menu(&self) {
        let Some(open) = self.menu.try_update(Option::take).flatten() else { return };
        if let Some(back) = open.back {
            let _ = back.focus();
        }
    }

    pub fn ask(&self, ask: Ask) {
        self.ask.set(Some(ask));
    }

    /// Says what happened in the status line.
    pub fn say(&self, text: String) {
        self.said.set(Some(Said { text, offer: None }));
    }

    /// say, with something to do about it (Undo).
    pub fn say_with(&self, text: String, offer: String, act: impl Fn() + Send + Sync + 'static) {
        self.said.set(Some(Said { text, offer: Some((offer, Arc::new(act))) }));
    }

    /// Takes the last thing said away.
    pub fn hush(&self) {
        if self.said.with_untracked(Option::is_some) {
            self.said.set(None);
        }
    }
}

pub fn over() -> Over {
    expect_context::<Over>()
}

/// A finger held on something, a phone's right-click: its act, where the finger is; the tap it ends in isn't one.
#[derive(Clone, Copy)]
pub struct Hold {
    act: StoredValue<Arc<dyn Fn(f64, f64)>, LocalStorage>,
    /// Which press this is: one let go of, or moved, before it's held is over.
    press: StoredValue<u32>,
    at: StoredValue<(i32, i32)>,
    took: StoredValue<bool>,
}

impl Hold {
    pub fn new(act: impl Fn(f64, f64) + 'static) -> Self {
        Self {
            act: StoredValue::new_local(Arc::new(act)),
            press: StoredValue::new(0),
            at: StoredValue::new((0, 0)),
            took: StoredValue::new(false),
        }
    }

    pub fn down(&self, e: &PointerEvent) {
        let hold = *self;
        self.took.set_value(false);
        self.up();
        if e.pointer_type() == "mouse" {
            return;
        }
        let (mine, at) = (self.press.get_value(), (e.client_x(), e.client_y()));
        self.at.set_value(at);
        set_timeout(
            move || {
                if hold.press.try_get_value() == Some(mine) {
                    hold.took.set_value(true);
                    let act = hold.act.get_value();
                    act(at.0 as f64, at.1 as f64);
                }
            },
            std::time::Duration::from_millis(500),
        );
    }

    /// The finger's moved: a scroll, not a hold.
    pub fn moved(&self, e: &PointerEvent) {
        let (x, y) = self.at.get_value();
        if (e.client_x() - x).abs() > 8 || (e.client_y() - y).abs() > 8 {
            self.up();
        }
    }

    pub fn up(&self) {
        self.press.update_value(|p| *p += 1);
    }

    /// Whether this press was a hold: the click or right-click the browser ends it in is no other.
    pub fn took(&self) -> bool {
        self.took.get_value()
    }
}

/// Where the page's menu and question are drawn: once, in the window.
#[component]
pub fn Overlays() -> impl IntoView {
    let over = over();
    let outside = window_event_listener(leptos::ev::pointerdown, move |e| {
        let Some(open) = over.menu.get_untracked() else { return };
        let own = e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok());
        let on_button = open.from.as_ref().is_some_and(|f| e.button() == 0 && f.class_list().contains("menu-button") && f.contains(own.as_ref()));
        if within(e.target(), ".menu-panel").is_none() && !on_button {
            over.close_menu();
        }
    });
    // (the press that opened it let go of: over an item, that one's picked; off the menu and what opened it, closed)
    let release = window_event_listener(leptos::ev::pointerup, move |e| {
        let Some(open) = over.menu.get_untracked() else { return };
        let Some(began) = open.pressed else { return };
        over.menu.update_untracked(|m| if let Some(m) = m { m.pressed = None });
        if e.pointer_type() != "mouse" || began.elapsed() < HOLD {
            return;
        }
        if let Some(item) = within(e.target(), ".menu-panel button") {
            if let Ok(item) = item.dyn_into::<HtmlElement>() {
                item.click();
            }
        } else if within(e.target(), ".menu-panel").is_none() {
            let own = e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok());
            if !open.from.as_ref().is_some_and(|f| f.contains(own.as_ref())) {
                over.close_menu();
            }
        }
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| over.close_menu());
    on_cleanup(move || {
        outside.remove();
        release.remove();
        resized.remove();
    });
    view! {
        {move || over.menu.get().map(|open| {
            view! { <Panel label=open.label sections=open.sections at=open.at keys=open.keys leave=None/> }
        })}
        {move || over.ask.get().map(|ask| view! { <AskDialog ask=ask/> })}
    }
}

/// One menu's panel, its open submenu's beside it. leave: a submenu's way back to its item.
#[component]
fn Panel(label: String, sections: Vec<Section>, at: At, keys: bool, leave: Option<Act>) -> AnyView {
    let over = over();
    let panel = NodeRef::<html::Div>::new();
    // (a phone's: the submenu shown in the menu's place)
    let inside = RwSignal::new(None::<(String, Vec<Section>)>);
    let sub = RwSignal::new(None::<(String, Vec<Section>, Bounds, bool, SendWrapper<HtmlElement>)>);
    // (a pointer crossing other items on its way to the submenu doesn't close it at once)
    let crossing = StoredValue::new(0u32);
    let items = move || -> Vec<HtmlElement> {
        let Some(panel) = panel.get_untracked() else { return vec![] };
        let Ok(found) = panel.query_selector_all("button:not(:disabled)") else { return vec![] };
        (0..found.length()).filter_map(|i| found.item(i)?.dyn_into().ok()).collect()
    };
    Effect::new(move |_| {
        inside.track();
        let Some(el) = panel.get() else { return };
        let _ = el.show_popover();
        place(&el, at);
        match items().first().filter(|_| keys || inside.with(Option::is_some)) {
            Some(first) => drop(first.focus()),
            None => drop(el.focus()),
        }
    });
    let leave_keys = leave.clone();
    let on_key = move |e: KeyboardEvent| {
        let all = items();
        let on = focused().and_then(|f| all.iter().position(|i| i.is_same_node(Some(&f))));
        let go = |i: usize| {
            if let Some(item) = all.get(i) {
                let _ = item.focus();
            }
        };
        let last = all.len().saturating_sub(1);
        let key = e.key();
        match key.as_str() {
            "ArrowDown" => go(on.map_or(0, |i| if i == last { 0 } else { i + 1 })),
            "ArrowUp" => go(on.map_or(last, |i| if i == 0 { last } else { i - 1 })),
            "Home" => go(0),
            "End" => go(last),
            "ArrowRight" => match on.and_then(|i| all.get(i)).filter(|i| i.has_attribute("aria-haspopup")) {
                Some(item) => item.click(),
                None => return,
            },
            "ArrowLeft" | "Escape" if inside.with_untracked(Option::is_some) => inside.set(None),
            "ArrowLeft" => match &leave_keys {
                Some(leave) => leave(),
                None => return,
            },
            "Escape" => match &leave_keys {
                Some(leave) => leave(),
                None => over.close_menu(),
            },
            "Tab" => over.close_menu(),
            // (an item's first letter pressed alone picks it; several share it: each in turn is lit)
            letter if letter.chars().count() == 1 && letter != " " && !(e.ctrl_key() || e.meta_key() || e.alt_key()) => {
                let letter = letter.to_lowercase();
                let named: Vec<usize> = (0..all.len())
                    .filter(|i| all[*i].text_content().unwrap_or_default().trim().to_lowercase().starts_with(&letter))
                    .collect();
                match named.as_slice() {
                    [] => return,
                    [one] => all[*one].click(),
                    several => go(several.iter().copied().find(|i| on.is_some_and(|on| *i > on)).unwrap_or(several[0])),
                }
            }
            _ => return,
        }
        e.prevent_default();
        e.stop_propagation();
    };
    let draw = move |sections: Vec<Section>| {
        sections
            .into_iter()
            .filter(|s| !s.items.is_empty())
            .enumerate()
            .map(|(n, section)| {
                let heading = section.heading.map(|h| view! { <span class="menu-heading" role="presentation">{h}</span> });
                let rows = section.items.into_iter().map(|item| view! { <Row item=item inside=inside sub=sub crossing=crossing/> }).collect_view();
                view! {
                    {(n > 0).then(|| view! { <div class="menu-rule" role="separator"></div> })}
                    {heading}
                    {rows}
                }
            })
            .collect_view()
    };
    let back = move |name: String| {
        view! {
            <button type="button" role="menuitem" class="flat menu-item menu-back" on:click=move |_| inside.set(None)>
                <Icon name="go-previous-symbolic"/>
                <span class="row-title">{name}</span>
            </button>
            <div class="menu-rule" role="separator"></div>
        }
    };
    view! {
        <div popover="manual" class="popover menu menu-panel" role="menu" tabindex="-1" aria-label=label node_ref=panel
            on:keydown=on_key
            on:contextmenu=|e| e.prevent_default()
            on:pointerenter=move |_| crossing.update_value(|c| *c += 1)>
            {move || match inside.get() {
                Some((name, sections)) => view! { {back(name)} {draw(sections)} }.into_any(),
                None => draw(sections.clone()).into_any(),
            }}
        </div>
        {move || sub.get().map(|(name, sections, beside, keys, item)| {
            let leave: Act = Arc::new(move || {
                sub.set(None);
                let _ = item.focus();
            });
            view! { <Panel label=name sections=sections at=At::Beside(beside) keys=keys leave=Some(leave)/> }
        })}
    }
    .into_any()
}

type Sub = (String, Vec<Section>, Bounds, bool, SendWrapper<HtmlElement>);

#[component]
fn Row(item: Item, inside: RwSignal<Option<(String, Vec<Section>)>>, sub: RwSignal<Option<Sub>>, crossing: StoredValue<u32>) -> impl IntoView {
    let over = over();
    let Item { label, enabled, ticked, does } = item;
    let has_sub = matches!(does, Does::Submenu(_));
    let opened = {
        let label = label.clone();
        move || has_sub && sub.with(|s| s.as_ref().is_some_and(|s| s.0 == label))
    };
    let el = NodeRef::<html::Button>::new();
    let name = StoredValue::new(label.clone());
    let open_sub = {
        let does = does.clone();
        move |keys: bool| {
            let (Does::Submenu(sections), Some(el)) = (&does, el.get_untracked()) else { return };
            let name = name.get_value();
            if narrow() {
                return inside.set(Some((name, sections.clone())));
            }
            let el: HtmlElement = el.into();
            sub.set(Some((name, sections.clone(), Bounds::of(&el), keys, SendWrapper::new(el))));
        }
    };
    let entered = {
        let open_sub = open_sub.clone();
        move |e: PointerEvent| {
            if e.pointer_type() != "mouse" || narrow() {
                return;
            }
            crossing.update_value(|c| *c += 1);
            let mine = crossing.get_value();
            let shown = sub.with_untracked(|s| s.as_ref().map(|s| s.0.clone()));
            if shown.is_some_and(|s| s == name.get_value()) || (!has_sub && sub.with_untracked(Option::is_none)) {
                return;
            }
            let open_sub = open_sub.clone();
            set_timeout(
                move || {
                    if crossing.try_get_value() != Some(mine) {
                        return;
                    }
                    if has_sub { open_sub(false) } else { sub.set(None) }
                },
                std::time::Duration::from_millis(150),
            );
        }
    };
    let pick = move |e: MouseEvent| match &does {
        Does::Act(act) => {
            let act = act.clone();
            over.close_menu();
            act();
        }
        // (detail 0: the keys, or a release's click)
        Does::Submenu(_) => open_sub(e.detail() == 0),
    };
    view! {
        <button type="button" class="flat menu-item" node_ref=el disabled=!enabled
            role=if ticked.is_some() { "menuitemradio" } else { "menuitem" }
            aria-checked=ticked.map(|t| t.to_string())
            aria-haspopup=has_sub.then_some("menu")
            aria-expanded=move || has_sub.then(|| opened().to_string())
            on:pointerenter=entered
            on:click=pick>
            <span class="row-title">{label}</span>
            {has_sub.then(|| view! { <Icon name="pan-end-symbolic"/> })}
        </button>
    }
}

/// A button that opens a menu: as it goes down for a mouse, on a tap, and with the keys. sections: read as it opens.
#[component]
pub fn MenuButton(
    #[prop(into)] tip: Signal<String>,
    sections: impl Fn() -> Vec<Section> + Clone + 'static,
    #[prop(optional, into)] class: String,
    /// Opens from the button's end, for one at the window's right.
    #[prop(optional)]
    end: bool,
    /// Only an icon: named by its tooltip.
    #[prop(optional)]
    bare: bool,
    children: Children,
) -> impl IntoView {
    let over = over();
    let el = NodeRef::<html::Button>::new();
    let open = move || over.menu.with(|m| m.as_ref().and_then(|m| m.from.as_ref()).is_some_and(|f| el.get().is_some_and(|b| f.is_same_node(Some(&b)))));
    let toggle = move |keys: bool, pressed: bool| {
        if untrack(open) {
            return over.close_menu();
        }
        let Some(b) = el.get_untracked() else { return };
        let b: HtmlElement = b.into();
        let at = At::Under { button: Bounds::of(&b), end };
        over.open(tip.get_untracked(), sections(), at, Some(b), keys, pressed);
    };
    // (the click after the press that opened it isn't another)
    let took = StoredValue::new(false);
    let (press, click) = (toggle.clone(), toggle);
    view! {
        <button type="button" class=format!("flat menu-button {class}") node_ref=el
            title=move || tip.get()
            aria-label=move || bare.then(|| tip.get())
            aria-haspopup="menu"
            aria-expanded=move || open().to_string()
            on:pointerdown=move |e: PointerEvent| {
                took.set_value(false);
                if e.pointer_type() == "mouse" && e.button() == 0 && !e.ctrl_key() {
                    took.set_value(true);
                    // (the keys go to the menu, not to the button as the press ends)
                    e.prevent_default();
                    press(false, true);
                }
            }
            on:mousedown=|e| e.prevent_default()
            on:click=move |e| {
                if !took.try_update_value(std::mem::take).unwrap_or(false) || e.detail() == 0 {
                    click(e.detail() == 0, false);
                }
            }>
            {children()}
        </button>
    }
}

/// A panel under the button before it, in the same .menu-anchor: a filter's list, a picker's. A press outside it or
/// Escape closes it, its button having the keys back.
#[component]
pub fn Popover(
    open: RwSignal<bool>,
    #[prop(optional, into)] class: String,
    #[prop(optional)] end: bool,
    children: Children,
) -> impl IntoView {
    let el = NodeRef::<html::Div>::new();
    let anchor = move || el.get_untracked().and_then(|el| el.parent_element());
    Effect::new(move |_| {
        let Some(el) = el.get() else { return };
        if open.get() {
            let _ = el.show_popover();
            if let Some(anchor) = anchor() {
                place(&el, At::Under { button: Bounds::of(&anchor), end });
            }
        } else {
            let _ = el.hide_popover();
        }
    });
    let outside = window_event_listener(leptos::ev::pointerdown, move |e| {
        let own = e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok());
        if open.try_get_untracked() == Some(true)
            // (one in a menu or dialog opened over it isn't outside it; one elsewhere in the dialog it's in is)
            && within(e.target(), ".menu-panel, dialog").is_none_or(|over| anchor().is_some_and(|a| over.contains(Some(&a))))
            && !anchor().is_some_and(|a| a.contains(own.as_ref()))
        {
            open.set(false);
        }
    });
    on_cleanup(move || outside.remove());
    view! {
        <div popover="manual" class=format!("popover {class}") hidden=move || !open.get() node_ref=el
            on:keydown=move |e: KeyboardEvent| if e.key() == "Escape" {
                e.stop_propagation();
                open.set(false);
                if let Some(button) = anchor().and_then(|a| a.query_selector("button").ok().flatten()).and_then(|b| b.dyn_into::<HtmlElement>().ok()) {
                    let _ = button.focus();
                }
            }>
            {children()}
        </div>
    }
}

/// A dialog's heading's id, no two alike.
fn next_dialog() -> String {
    thread_local!(static MADE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
    MADE.set(MADE.get() + 1);
    format!("dialog-heading-{}", MADE.get())
}

/// A dialog over the page, its heading first; closed by Escape or a press outside it (on_close: take it away).
#[component]
pub fn Dialog(heading: String, on_close: impl Fn() + Clone + 'static, #[prop(optional, into)] class: String, children: Children) -> impl IntoView {
    let el = NodeRef::<html::Dialog>::new();
    let back = focused();
    // (its own: one may open over another)
    let id = next_dialog();
    let labelled = id.clone();
    Effect::new(move |_| {
        if let Some(el) = el.get()
            && !el.open()
        {
            let _ = el.show_modal();
        }
    });
    on_cleanup(move || {
        if let Some(back) = &back {
            let _ = back.focus();
        }
    });
    let cancelled = on_close.clone();
    // (a press begun and ended on the backdrop; words picked by dragging out of a field don't close it)
    let off = StoredValue::new(false);
    let outside = move |e: &MouseEvent| {
        el.get_untracked().is_some_and(|d| {
            let (b, x, y) = (Bounds::of(&d), e.client_x() as f64, e.client_y() as f64);
            e.detail() > 0 && (x < b.left || x > b.right || y < b.top || y > b.bottom)
        })
    };
    view! {
        <dialog class=format!("dialog {class}") aria-labelledby=labelled node_ref=el
            on:cancel=move |e: web_sys::Event| { e.prevent_default(); cancelled() }
            on:mousedown=move |e: MouseEvent| off.set_value(outside(&e))
            on:click=move |e: MouseEvent| if off.get_value() && outside(&e) { on_close() }>
            <h2 id=id>{heading}</h2>
            {children()}
        </dialog>
    }
}

#[component]
fn AskDialog(ask: Ask) -> impl IntoView {
    let over = over();
    let close = move || over.ask.set(None);
    match ask {
        Ask::Name { heading, label, value, go, act } => {
            let field = NodeRef::<html::Input>::new();
            // (all of it picked, so typing replaces it)
            Effect::new(move |_| if let Some(f) = field.get() { f.select() });
            let submit = move |e: web_sys::SubmitEvent| {
                e.prevent_default();
                let typed = field.get_untracked().map(|f| f.value()).unwrap_or_default();
                close();
                act(typed);
            };
            view! {
                <Dialog heading=heading on_close=close class="ask-name">
                    <form on:submit=submit>
                        <input type="text" class="dialog-field" autofocus aria-label=label.clone() placeholder=label value=value node_ref=field/>
                        <div class="dialog-actions">
                            <button type="button" class="pill" on:click=move |_| close()>{say("common.cancel", &[])}</button>
                            <button type="submit" class="pill suggested-action">{go}</button>
                        </div>
                    </form>
                </Dialog>
            }
            .into_any()
        }
        Ask::Confirm { heading, body, go, act } => view! {
            <Dialog heading=heading on_close=close>
                <p>{body}</p>
                <div class="dialog-actions">
                    <button type="button" class="pill" autofocus on:click=move |_| close()>{say("common.cancel", &[])}</button>
                    <button type="button" class="pill destructive-action" on:click=move |_| { close(); act() }>{go}</button>
                </div>
            </Dialog>
        }
        .into_any(),
    }
}

/// The status line: what last happened (a host's refusal, a group deleted), quiet, till it's dismissed, or something
/// else is said, or, offering something, ten seconds have gone.
#[component]
pub fn StatusLine() -> impl IntoView {
    let over = over();
    Effect::new(move |turn: Option<u32>| {
        let turn = turn.unwrap_or(0) + 1;
        let offers = over.said.with(|s| s.as_ref().is_some_and(|s| s.offer.is_some()));
        let text = over.said.with(|s| s.as_ref().map(|s| s.text.clone()));
        if offers {
            set_timeout(
                move || {
                    if over.said.try_with_untracked(|s| s.as_ref().map(|s| s.text.clone())).flatten() == text {
                        over.said.set(None);
                    }
                },
                std::time::Duration::from_secs(10),
            );
        }
        turn
    });
    view! {
        <div class="status-line" role="status">
            {move || over.said.get().map(|said| {
                let offer = said.offer.map(|(label, act)| view! {
                    <button type="button" class="flat link-button" on:click=move |_| { over.said.set(None); act() }>{label}</button>
                });
                view! {
                    <span class="status-words">{said.text}</span>
                    {offer}
                    <IconButton icon="window-close-symbolic" tip=say("common.close", &[]) on_click=move || over.said.set(None)/>
                }
            })}
        </div>
    }
}
