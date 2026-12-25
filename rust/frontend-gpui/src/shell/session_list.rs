//! The left bar's list of chats: what it draws at each place (a group's heading, a chat's row, a skin's card of a chat
//! and those under it), only what's in sight laid out, as the chat's own list does (gpui::list). Which chats there are
//! and how they're nested is client_core::desktop's (sidebar_groups).

use std::{cell::Cell, collections::{BTreeSet, HashMap}, ops::Range, rc::Rc};

use baude_theme::{skin::BotLook, stylesheet::Node};
use client_core::{
    copy::say,
    desktop::{self, Dot, SidebarGroup},
    state::HostItem,
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, ListAlignment,
    ListOffset, ListState, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div,
    img, prelude::FluentBuilder, px,
};
use gpui_kit::ActiveTheme;

use super::{
    Shell,
    row_menu::{ChatDrag, MoveBadge},
    sidebar_tree as tree,
    skin::{Skin, hsla},
    view::{FRAME, Metrics, SIDEBAR, column, dress, row, session_highlight, tinted},
};

/// The room measured past what's in sight, each way.
const BEYOND: f32 = 300.;
/// The room above the first row, and under the last.
const ABOVE: f32 = 8.;
const BELOW: f32 = 12.;
/// Between a skin's cards.
const CARDS_APART: f32 = 8.;

/// What's drawn at a place of the list: of the group at `group` of the frame's.
enum Item {
    Heading { group: usize },
    Row { group: usize, row: usize },
    /// A top-level chat and those under it on one of the skin's cards, of this kind.
    Card { group: usize, rows: Range<usize>, kind: String, bot: Option<BotLook> },
}

/// Which item it is, whatever's before it: its group's key, and its chat (a card's first).
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    group: String,
    chat: Option<HostItem>,
}

impl Item {
    /// Its group's key and its chat's host and id.
    fn named<'a>(&self, groups: &'a [SidebarGroup]) -> (&'a str, Option<(&'a str, &'a str)>) {
        let (group, row) = match self {
            Item::Heading { group } => (&groups[*group], None),
            Item::Row { group, row } => (&groups[*group], Some(*row)),
            Item::Card { group, rows, .. } => (&groups[*group], Some(rows.start)),
        };
        (&group.key, row.map(|row| (group.rows[row].host.as_str(), group.rows[row].chat.id.as_str())))
    }

    fn key(&self, groups: &[SidebarGroup]) -> Key {
        let (group, chat) = self.named(groups);
        Key { group: group.to_owned(), chat: chat.map(|(host, id)| HostItem { host: host.to_owned(), id: id.to_owned() }) }
    }
}

impl Key {
    fn is(&self, (group, chat): (&str, Option<(&str, &str)>)) -> bool {
        self.group == group && self.chat.as_ref().map(|c| (c.host.as_str(), c.id.as_str())) == chat
    }
}

/// Where the list is, and what it held as last drawn.
pub(super) struct SessionList {
    list: ListState,
    keys: Vec<Key>,
    /// Each heading's arrow's focus, by its group: kept while it's scrolled out of sight.
    focus: HashMap<String, FocusHandle>,
    /// The width the heights are guessed for: GPUI forgets them all at another.
    wide: Cell<Pixels>,
}

impl Default for SessionList {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(BEYOND)),
            keys: Vec::new(),
            focus: HashMap::new(),
            wide: Cell::default(),
        }
    }
}

impl SessionList {
    /// The list told what it holds now. What was in sight stays where it was: a chat that comes up to the top as it's
    /// written in, or goes, moves nothing under the pointer. A list at its top stays there.
    fn holds(&mut self, keys: Vec<Key>, focus: impl Fn() -> FocusHandle) {
        let (at, down) = self.held(&keys);
        let head = self.keys.iter().zip(&keys).take_while(|(a, b)| a == b).count();
        let tail = self.keys[head..].iter().rev().zip(keys[head..].iter().rev()).take_while(|(a, b)| a == b).count();
        self.focus.retain(|group, _| keys.iter().any(|k| k.chat.is_none() && k.group == *group));
        let handles: Vec<_> = keys[head..keys.len() - tail]
            .iter()
            .map(|k| k.chat.is_none().then(|| self.focus.entry(k.group.clone()).or_insert_with(&focus).clone()))
            .collect();
        self.list.splice_focusable(head..self.keys.len() - tail, handles);
        self.keys = keys;
        self.guess();
        self.list.scroll_to(ListOffset { item_ix: at, offset_in_item: px(0.) });
        self.list.scroll_by(-down);
    }

    /// What's not been drawn yet taken to be as tall as a chat's row, so the list's about as long as it is and a wheel
    /// goes as far down as it's turned.
    fn guess(&self) {
        let _ = self.list.clone().with_uniform_item_height(px(tree::SPACE + tree::ROW));
        self.wide.set(self.list.viewport_bounds().size.width);
    }

    /// Where an item in sight goes among these, and how far under the list's top it is: the first in sight that's still
    /// followed by what it was (one that isn't has moved, or what's after it has).
    fn held(&self, keys: &[Key]) -> (usize, Pixels) {
        let top = self.list.logical_scroll_top();
        if top.item_ix == 0 && top.offset_in_item <= px(0.) {
            return (0, px(0.));
        }
        let now: HashMap<&Key, usize> = keys.iter().enumerate().map(|(n, k)| (k, n)).collect();
        let before: std::collections::HashSet<&Key> = self.keys.iter().collect();
        let seen = self.list.viewport_bounds();
        let mut first = None;
        for (n, key) in self.keys.iter().enumerate().skip(top.item_ix) {
            let down = if n == top.item_ix {
                -top.offset_in_item
            } else {
                match self.list.bounds_for_item(n) {
                    Some(at) if at.top() < seen.bottom() => at.top() - seen.top(),
                    _ => break,
                }
            };
            let Some(&at) = now.get(key) else { continue };
            first = first.or(Some((at, down)));
            let was_next = self.keys[n + 1..].iter().find(|k| now.contains_key(k));
            let next = keys[at + 1..].iter().find(|k| before.contains(k));
            if was_next == next {
                return (at, down);
            }
        }
        first.unwrap_or((top.item_ix.min(keys.len()), px(0.)))
    }

    /// The heading after the one whose arrow has the focus, or before it: its place and its arrow's focus.
    fn heading_beside(&self, after: bool, window: &Window) -> Option<(usize, FocusHandle)> {
        let mut headings = self.keys.iter().enumerate().filter(|(_, k)| k.chat.is_none());
        let focused = |(_, k): &(usize, &Key)| self.focus.get(&k.group).is_some_and(|f| f.is_focused(window));
        let (at, key) = if after {
            headings.find(focused)?;
            headings.next()?
        } else {
            let mut headings = headings.rev();
            headings.find(focused)?;
            headings.next()?
        };
        Some((at, self.focus.get(&key.group)?.clone()))
    }

    /// Scrolled to an item, if any of it's out of sight.
    fn show(&self, at: usize) {
        let seen = self.list.viewport_bounds();
        if !self.list.bounds_for_item(at).is_some_and(|b| b.top() >= seen.top() && b.bottom() <= seen.bottom()) {
            self.list.scroll_to(ListOffset { item_ix: at, offset_in_item: px(0.) });
        }
    }
}

/// What every row drawn in a frame is drawn by.
struct Look {
    items: Vec<Item>,
    skin: Rc<Skin>,
    metrics: Metrics,
    dressed: bool,
    /// Headings' ink over a skin's paper.
    folder_ink: Option<Hsla>,
    /// What's searched for, shaded in the names.
    found: Option<(String, Hsla)>,
    searching: bool,
    picked: Rc<Vec<HostItem>>,
    /// The chats open in the window's wells besides the active one.
    in_panes: Vec<HostItem>,
    /// The one picked in ⌘K or the @ list.
    lit: Option<HostItem>,
    /// Hosts deactivated: their chats greyed, no crossed-out cloud: it's not a lost connection.
    off_hosts: BTreeSet<String>,
    /// Each row's place kept (the row-menu and drag scenes).
    places: bool,
}

impl Shell {
    /// The chats' list in the left bar, told what it holds now.
    pub(super) fn session_list_view(&mut self, skin: &Rc<Skin>, metrics: Metrics, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dressed = skin.look.dressed();
        let searching = !self.view.sidebar_query.trim().is_empty();
        let items = self.session_items(skin, searching);
        let groups = &self.frame.groups;
        let same = self.sessions.keys.len() == items.len()
            && self.sessions.keys.iter().zip(&items).all(|(key, item)| key.is(item.named(groups)));
        if !same {
            let keys = items.iter().map(|item| item.key(groups)).collect();
            self.sessions.holds(keys, || cx.focus_handle().tab_stop(true).tab_index(0));
        } else if self.sessions.list.viewport_bounds().size.width != self.sessions.wide.get() {
            self.sessions.guess();
        }
        let active = self.active_well();
        let wells = self.wells.iter().map(|w| w.id).chain([super::wells::MAIN]);
        let look = Look {
            items,
            skin: skin.clone(),
            metrics,
            dressed,
            folder_ink: skin.header_ink().filter(|_| dressed),
            found: session_highlight(&self.view.sidebar_query, cx),
            searching,
            picked: Rc::new(self.picks.picked.clone()),
            in_panes: wells.filter(|id| *id != active).filter_map(|id| self.well_chat(id)).collect(),
            lit: self.lit_chat().cloned(),
            off_hosts: self.network.read(|app| {
                app.hosts.remotes.iter().filter(|(_, r)| r.deactivated).map(|(k, _)| k.clone()).collect()
            }),
            places: self.scene_row_menu.is_some()
                || (cfg!(feature = "snapshot")
                    && self.area.scene.as_ref().is_some_and(|(s, _)| matches!(s.as_str(), "sidebar-pick" | "sidebar-drop"))),
        };
        let draw = cx.processor(move |this, at: usize, _, cx| this.session_item(&look, at, cx));
        div().id("session-list").flex_1().min_h_0().child(gpui::list(self.sessions.list.clone(), draw).size_full())
    }

    /// What the list holds: each group's heading, then its rows unless it's folded; under a skin each top-level chat
    /// and the sub-chats under it one card, its paper picked for it.
    fn session_items(&self, skin: &Skin, searching: bool) -> Vec<Item> {
        let look = &skin.look;
        let dressed = look.dressed();
        let mut items = Vec::new();
        for (group, of) in self.frame.groups.iter().enumerate() {
            // (the Bots have no heading of their own: their pictures say it)
            if !of.bots {
                items.push(Item::Heading { group });
                if self.view.folded_groups.contains(&of.key) && !searching {
                    continue;
                }
            }
            if !dressed {
                items.extend((0..of.rows.len()).map(|row| Item::Row { group, row }));
                continue;
            }
            let mut at = 0;
            while at < of.rows.len() {
                let kids = of.rows[at + 1..].iter().take_while(|r| r.depth > 0).count();
                let rows = at..at + 1 + kids;
                at = rows.end;
                // (its paper by how many hang under it, a Bot's its own look's; while searching, what it was before
                // (the rows under it may be hidden))
                let first = &of.rows[rows.start];
                let id = &first.chat.id;
                let bot = ((of.bots && first.depth == 0) || first.bot_row()) && !first.dead;
                let bot_look = look.bot_look(id).filter(|_| bot);
                let picked = bot_look.map_or_else(|| look.card_for(id, kids, bot), |l| l.0.to_owned());
                let mut kept = self.cards_kept.borrow_mut();
                let kind = if searching {
                    kept.get(id).cloned().unwrap_or(picked)
                } else {
                    for r in &of.rows[rows.clone()] {
                        if kept.get(&r.chat.id) != Some(&picked) {
                            kept.insert(r.chat.id.clone(), picked.clone());
                        }
                    }
                    picked
                };
                // (a kind that isn't a card this skin draws: its rows plain, as GTK leaves them)
                if !baude_theme::skin::KINDS.contains(&kind.as_str()) || kind == "blob" && look.blob.is_none() {
                    items.extend(rows.map(|row| Item::Row { group, row }));
                } else {
                    // (a Bot's look kept for its trims while its paper's the one picked; searching, its paper alone)
                    let bot = bot_look.filter(|l| l.0 == kind);
                    items.push(Item::Card { group, rows, kind, bot });
                }
            }
        }
        items
    }

    fn session_item(&self, look: &Look, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let of = |group: usize| self.frame.groups.get(group);
        let drawn = match look.items.get(at) {
            Some(Item::Heading { group }) => of(*group).map(|g| self.group_heading(g, look, look.items[..at].iter().all(|i| !matches!(i, Item::Heading { .. })), cx)),
            Some(Item::Row { group, row }) => of(*group).map(|g| self.session_row(g, *row, look, None, cx)),
            Some(Item::Card { group, rows, kind, bot }) => of(*group).map(|g| {
                let ink = look.skin.look.paper_of(kind).map_or(cx.theme().foreground, |p| hsla(p.ink));
                let all = rows.clone().map(|row| self.session_row(g, row, look, Some((ink, row == rows.start)), cx)).collect();
                dress(&look.skin, kind, &g.rows[rows.start].chat.id, all, *bot).mx(px(12.)).into_any_element()
            }),
            None => None,
        };
        // (a navigation list's own padding above its first row, as GTK's; a skin's cards apart)
        let above = match (look.dressed, at) {
            (true, 0) => 0.,
            (true, _) => CARDS_APART,
            (false, 0) => ABOVE,
            (false, _) => 0.,
        };
        column()
            .w_full()
            .pt(px(above))
            .when(at + 1 == look.items.len(), |el| el.pb(px(BELOW)))
            .children(drawn)
            .into_any_element()
    }

    /// Tab from a heading's arrow to the next heading's, or Shift+Tab to the one before, the list scrolled to it. False:
    /// the focus isn't on one, or there's none that way.
    pub(super) fn heading_tab(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((at, focus)) = self.sessions.heading_beside(forward, window) else { return false };
        self.sessions.show(at);
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    /// A chat's row; on a skin's card: the card's ink, and whether it's the card's first.
    fn session_row(&self, group: &SidebarGroup, at: usize, look: &Look, card: Option<(Hsla, bool)>, cx: &mut Context<Self>) -> AnyElement {
        let chat_row = &group.rows[at];
        let theme = cx.theme().clone();
        let (dressed, skin, dim) = (look.dressed, &look.skin, theme.muted_foreground);
        let target_ink = theme.primary.opacity(0.32);
        let ancestors = Rc::new(above(&group.rows, at));
        let chat = &chat_row.item();
        let active = self.view.selected_chat.as_ref() == Some(chat) && !self.view.inbox_open && self.aside.is_none();
        // (open in another of the window's wells, or a frame's: a fainter shade of the selected row's, no edge)
        let in_pane = !active && look.in_panes.contains(chat);
        // (picked in ⌘K or the @ list: which of these it is)
        let lit = look.lit.as_ref() == Some(chat);
        const SELECTED: &[&str] = &["selected"];
        let list = Node::new("list", &["navigation-sidebar"]);
        let chat_node = Node::new("row", &["chat-row"]).with_states(if active { SELECTED } else { &[] });
        let title = desktop::chat_title(&chat_row.chat);
        let depth = chat_row.depth;
        let is_bot = (group.bots && depth == 0) || chat_row.bot_row();
        let a_bot = chat_row.chat.bot.as_ref().and_then(Option::as_ref);
        let sub_bot = a_bot.is_some() && depth > 0;
        let picture = a_bot
            .filter(|_| is_bot || sub_bot)
            .and_then(|b| b.picture.as_ref()?.as_ref())
            .map(|p| p.to_string())
            .and_then(|stamp| self.bot_pictures.get(&(chat.host.clone(), chat.id.clone(), stamp)).cloned());
        let geometry = tree::Geometry::of(&group.rows, at, group.bots);
        let item = chat.clone();
        let ink = if chat_row.asleep { dim } else { theme.foreground };
        let line_colour = ink.opacity(0.35);
        let avatar = |size: f32| -> AnyElement {
            match picture.clone() {
                // (set into the page, as GTK's picture-frame and its shade)
                Some(picture) => frontend_gpui::faces::shaded(
                    img(picture).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover),
                    size,
                ),
                None => super::prefs_kit::avatar(&title, size),
            }
        };
        // (its line: Title ··· [cloud] [zzz] [dot]; a Bot's picture and name in its place)
        let mut line = row()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr(px(tree::END))
            .gap(px(if is_bot { tree::AVATAR_GAP } else { tree::GAP }));
        line = if is_bot {
            line.pl(px(tree::BOT_START)).child(avatar(tree::AVATAR))
        } else {
            line.pl(px(tree::start(depth)))
                .when(sub_bot, |el| el.child(avatar(tree::SUB_AVATAR)))
        };
        let dot = match chat_row.dot {
            Dot::Working => Some((theme.foreground.opacity(0.55), say("common.working", &[]))),
            Dot::Waiting => Some((gpui::rgb(0xe5a50a).into(), say("asks.waiting", &[]))),
            Dot::Done => Some((gpui::rgb(0x3584e4).into(), say("sidebar.finished", &[]))),
            Dot::Inactive => None,
        };
        let line = line
            .child(
                // (cut where it's too long, faded out there, never "…")
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .when(is_bot, |el| el.font_weight(FontWeight::SEMIBOLD))
                    .when(depth > 0, |el| el.opacity(if chat_row.asleep { 0.55 } else { 0.85 }))
                    // (greyed as a whole with its subscription disabled, in the theme's muted ink)
                    .when(chat_row.asleep, |el| el.text_color(dim))
                    // (greyed, as GTK's dim-label: its host out of reach or deactivated; a Bot's finished
                    // child on its archive clock; archived, and open (or up the open one's chain), where it was)
                    .when(
                        chat_row.dead
                            || chat_row.chat.bot_child_archive_at.as_ref().is_some_and(Option::is_some)
                            || (chat_row.chat.archived == Some(true) && group.key != "archived"),
                        |el| el.text_color(dim),
                    )
                    // XP sets the selection background on the row and its ink on the child label.
                    .when(active && !dressed, |el| {
                        let label = skin.css(&[FRAME, SIDEBAR, list, chat_node, Node::new("label", &[])]);
                        el.when_some(label.color, |el, color| el.text_color(hsla(color)))
                    })
                    // (what's searched for shaded in its name, found.match's tint)
                    .child(super::fade_text::fade_text_found(title.clone(), look.found.clone())),
            )
            .when(chat_row.dead && !look.off_hosts.contains(&chat.host), |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("dead:{}:{}", chat.host, chat.id)))
                        .child(tinted("baude/baude-no-connection-symbolic.svg", dim))
                        .tooltip(|window, cx| {
                            gpui_kit::tooltip::Tooltip::new(say("sidebar.no_connection", &[])).build(window, cx)
                        }),
                )
            })
            // (the chat a call's on (BaudeInternal#667): its waves, in the accent, wherever the window's looking)
            .when(self.voice_owner() == Some(chat), |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("voice:{}:{}", chat.host, chat.id)))
                        .flex_shrink_0()
                        .child(tinted("adwaita/audio-volume-high-symbolic.svg", theme.primary))
                        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("voice.on_here_tip", &[])).build(window, cx)),
                )
            })
            // (answers held for it (P314-1): a small "held" tag, dim)
            .when(client_core::held::has_held(&chat_row.chat) || (!self.scene_held.is_empty() && self.view.selected_chat.as_ref() == Some(chat)), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.))
                        .rounded(px(4.))
                        .bg(theme.foreground.opacity(0.08))
                        .text_size(px(11.))
                        .text_color(dim)
                        .child(say("sidebar.held", &[])),
                )
            })
            // (its subscription disabled: a zzz in the muted ink the row is greyed in, as GTK's: BaudeInternal#625)
            .when(chat_row.asleep, |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("asleep:{}:{}", chat.host, chat.id)))
                        .child(tinted("baude/baude-sleeping-symbolic.svg", dim))
                        .tooltip(|window, cx| {
                            gpui_kit::tooltip::Tooltip::new(say("sidebar.subscription_disabled", &[]))
                                .build(window, cx)
                        }),
                )
            })
            .children(dot.map(|(colour, tip)| {
                let colour = if chat_row.asleep { dim } else { colour };
                // (a working chat's pulsing: a view of its own, so its frames draw it
                // alone, not the window)
                let pulsing = chat_row.dot == Dot::Working && !chat_row.asleep;
                let drawn: AnyElement = if pulsing {
                    let still = self.scene_still;
                    let pulse = self
                        .pulse_dots
                        .borrow_mut()
                        .entry(chat.clone())
                        .or_insert_with(|| gpui::AppContext::new(cx, |_| super::fade_text::PulseDot::new(colour, still)))
                        .clone();
                    pulse.update(cx, |p, _| p.colour = colour);
                    pulse.into_any_element()
                } else {
                    tinted("baude/baude-dot-symbolic.svg", colour).into_any_element()
                };
                div()
                    .id(SharedString::from(format!("dot:{}:{}", chat.host, chat.id)))
                    .flex_shrink_0()
                    .child(drawn)
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            }));
        let tip = self.frame.row_tips.get(chat).cloned();
        let height = if is_bot { tree::BOT_ROW } else { tree::ROW };
        let (picked, cut) = (self.picks.picked.contains(chat), self.picks.cut.contains(chat));
        let menu_item = chat.clone();
        let down = chat.clone();
        // (a right-click → New session not sent yet: grey where it'll be, nothing to open or right-click)
        let pending = chat.id.is_empty() || chat_row.unsaved;
        let marked = self.meta.marked.contains(chat);
        let drag = ChatDrag { item: chat.clone(), title: title.clone(), picked: look.picked.clone() };
        let (over, target, name) = (chat.clone(), chat.clone(), title.clone());
        let hover_parents = ancestors.clone();
        let live_drag = self.chat_drag.clone();
        let rowed = |el: gpui::Stateful<Div>| {
            if pending {
                return el.opacity(0.5);
            }
            el.when_some(tip.clone(), |el, tip| {
                el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            })
            .cursor_pointer()
            // (lit while it's picked, dimmed while it's cut: waiting to be pasted under a Bot)
            .when(picked, |el| el.bg(theme.primary.opacity(0.22)))
            .when(cut, |el| el.opacity(0.45))
            // (pointed out by Meta (highlight_chats): its words in the accent till the next, as GTK's .accent)
            .when(marked, |el| el.text_color(theme.primary))
            // (its place kept only for the row-menu scene)
            .when(look.places, |el| el.child(super::row_menu::place(menu_item.clone())))
            .on_drag(drag, move |drag: &ChatDrag, offset, _, cx| {
                live_drag.set(true);
                gpui::AppContext::new(cx, |_| MoveBadge(drag.label(), live_drag.clone(), offset))
            })
            .when(!chat_row.dead, |el| el
                .drag_over::<ChatDrag>(move |style, drag, _, _| {
                    if drag.can_nest(&over, &hover_parents) { style.bg(target_ink) } else { style }
                })
                .on_drop(cx.listener(move |this, drag: &ChatDrag, _, cx| {
                    this.drop_chats(drag, &target, &name, &ancestors, cx);
                })))
            // (its menu: client_core::row_menu)
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    if super::row_menu::control_click(ev.modifiers.control) {
                        this.pick_click(&menu_item, true, ev.modifiers.shift, cx);
                    } else {
                        this.open_row_menu(menu_item.clone(), depth, ev.position, window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                let m = ev.modifiers;
                if m.secondary(cx) || m.control || m.shift {
                    this.pick_click(&down, m.secondary(cx) || m.control, m.shift, cx);
                }
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                // GPUI's modifiers() reports mouse-up. Releasing Ctrl
                // before the button must not open the row as well.
                if let ClickEvent::Mouse(click) = ev {
                    let m = click.down.modifiers;
                    if m.control || m.secondary(cx) || m.shift { return; }
                }
                this.pick_click(&item, false, false, cx);
                this.open_chat(item.clone(), window, cx);
            }))
        };
        let id = SharedString::from(format!("{}:{}", chat.host, chat.id));
        if let Some((ink, first)) = card {
            // (in the card's own room, whatever its kind leaves; its tree's lines, measured from a plain row's
            // margins, moved back by them; the open one framed in gold, as GTK's .skin-card:selected)
            let gold = skin.gold();
            return div()
                .relative()
                .when(!first, |el| el.pt(px(tree::SPACE)))
                .child(
                    rowed(
                        div()
                            .id(id)
                            .h(px(height))
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .when(active, |el| el.bg(ink.opacity(0.12)).border_2().border_color(gold))
                            .hover(|s| s.bg(ink.opacity(0.06))),
                    )
                    .child(line),
                )
                .children(geometry.segments(height, ink.opacity(0.35)).into_iter().map(|seg| {
                    seg.ml(px(-(tree::MARGIN + tree::PAD_H))).when(first, |s| s.mt(px(-tree::SPACE)))
                }))
                .into_any_element();
        }
        // (the package's own CSS on the row, GTK's list.navigation-sidebar > row.chat-row, where it
        // paints one: IceWM's navy selection; else the tokens' shade)
        let css = skin.look(&[FRAME, SIDEBAR, list, chat_node]);
        let inner = div()
            .id(id)
            .h(px(height))
            .px(px(tree::PAD_H))
            .flex()
            .items_center()
            .rounded(px(if is_bot { 10. } else { 6. }));
        let inner = if css.rest.has_background() {
            let hover = css.hover.clone();
            skin.dress(inner, &css.rest).hover(move |s| super::skin::refine(s, &hover))
        } else {
            inner
                .when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                .when(in_pane, |el| el.bg(theme.foreground.opacity(0.05)))
                .when_some(css.rest.color, |el, color| el.text_color(hsla(color)))
                .hover(|s| s.bg(theme.foreground.opacity(0.05)))
        };
        // (over what the row has: the open chat may be the one picked)
        let inner = inner.when(lit, |el| {
            let tint = div().absolute().inset_0().rounded(px(if is_bot { 10. } else { 6. })).bg(theme.link.opacity(0.16));
            el.relative().child(tint)
        });
        // (each row a row's space below the last, its tree's lines drawn over the gap between them)
        tree::wrap(rowed(inner).child(line).into_any_element(), geometry.segments(height, line_colour))
    }

    /// A group's heading: its name small, bold and faint (the window's folder's in the
    /// accent), an arrow beside it that folds it, shown while the pointer's near or while it's folded; its + at the end
    /// starts a chat in its folder, on its host.
    fn group_heading(
        &self,
        group: &SidebarGroup,
        look: &Look,
        first: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (dressed, folder_ink, skin) = (look.dressed, look.folder_ink, &look.skin);
        let folded = self.view.folded_groups.contains(&group.key) && !look.searching;
        let key = group.key.clone();
        let hover_group = SharedString::from(format!("heading:{}", group.key));
        let (colour, opacity) = if group.current {
            (if dressed { skin.gold() } else { theme.link }, 1.)
        } else {
            (folder_ink.unwrap_or(theme.foreground), if dressed { 1. } else { 0.6 })
        };
        let arrow = tree::fold_button(
            SharedString::from(format!("fold:{}", group.key)), folded, folder_ink.unwrap_or(theme.foreground),
        )
            .when_some(self.sessions.focus.get(&group.key), |el, focus| el.track_focus(focus))
            .opacity(if folded { 0.75 } else { 0. })
            .group_hover(hover_group.clone(), |s| s.opacity(0.75))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.view.folded_groups.remove(&key) {
                    this.view.folded_groups.insert(key.clone());
                }
                cx.notify();
            }));
        // (its +: a new chat in the folder, on its host; one here only while the folder's still there)
        let plus = group
            .start_in
            .clone()
            .filter(|(host, folder)| self.frame.local.as_ref() != Some(host) || self.sidebar_dirs.exists(folder))
            .map(|(host, folder)| {
                let mine = self.frame.local.as_ref() == Some(&host);
                let tip = if mine {
                    say("sidebar.new_session_in", &[("folder", group.tooltip.as_str().into())])
                } else {
                    let name = self.frame.new_hosts.iter().find(|h| h.remote == host).map_or(host.clone(), |h| h.name.clone());
                    say(
                        "sidebar.new_session_in_on",
                        &[("folder", group.tooltip.as_str().into()), ("host", name.into())],
                    )
                };
                div()
                    .id(SharedString::from(format!("plus:{}", group.key)))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .opacity(0.75)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    .child(tinted("adwaita/list-add-symbolic.svg", folder_ink.unwrap_or(theme.foreground)))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.new_host = Some(host.clone());
                        this.start(Some(folder.clone()), cx)
                    }))
            });
        let tooltip = if group.tooltip.is_empty() { group.title.clone() } else { group.tooltip.clone() };
        row()
            .id(SharedString::from(format!("group:{}", group.key)))
            .group(hover_group)
            .gap(px(2.))
            .mt(px(if first { 0. } else { tree::HEADER_TOP } + tree::SPACE))
            .mx(px(tree::MARGIN + if dressed { 6. } else { 0. }))
            .pl(px(tree::PAD_H + tree::HEADER_START))
            .pr(px(tree::PAD_H))
            .min_h(px(tree::ROW))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colour)
                    .opacity(opacity)
                    .when(!dressed || skin.font("title").is_none(), |el| {
                        el.text_size(px(look.metrics.body * 0.85)).font_weight(FontWeight::BOLD)
                    })
                    .when_some(skin.font("title").filter(|_| dressed), |el, font| {
                        el.font_family(font).text_size(px(look.metrics.body * 1.45))
                    })
                    .child(group.title.clone()),
            )
            .child(arrow)
            .child(div().flex_1())
            .children(plus)
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tooltip.clone()).build(window, cx))
            .into_any_element()
    }
}

/// The chats a row is nested under, the outermost first.
fn above(rows: &[desktop::SidebarRow], at: usize) -> Vec<HostItem> {
    let mut depth = rows[at].depth;
    let mut out = Vec::with_capacity(depth);
    for row in rows[..at].iter().rev() {
        if depth == 0 {
            break;
        }
        if row.depth < depth {
            depth = row.depth;
            out.push(row.item());
        }
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Render, TestAppContext, VisualTestContext, point, size};

    const TALL: f32 = 600.;

    /// The list with rows as tall as the bar's, and how many were made as it was last drawn.
    #[derive(Default)]
    struct Bar {
        sessions: SessionList,
        made: Rc<Cell<usize>>,
    }

    impl Render for Bar {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            if self.sessions.list.viewport_bounds().size.width != self.sessions.wide.get() {
                self.sessions.guess();
            }
            self.made.set(0);
            let (made, keys) = (self.made.clone(), self.sessions.keys.clone());
            let _ = window;
            let draw = move |at: usize, _: &mut Window, _: &mut gpui::App| {
                made.set(made.get() + 1);
                let tall = if keys[at].chat.is_some() { tree::SPACE + tree::ROW } else { 35. };
                div().w_full().h(px(tall)).into_any_element()
            };
            div().size_full().child(gpui::list(self.sessions.list.clone(), draw).size_full())
        }
    }

    fn heading(group: &str) -> Key {
        Key { group: group.into(), chat: None }
    }

    fn chat(n: usize) -> Key {
        Key { group: format!("folder{}", n / 100), chat: Some(HostItem { host: "studio".into(), id: n.to_string() }) }
    }

    /// Groups of 100 chats, each under its heading.
    fn thousand() -> Vec<Key> {
        (0..10).flat_map(|g| std::iter::once(heading(&format!("folder{g}"))).chain((0..100).map(move |n| chat(g * 100 + n)))).collect()
    }

    fn open(cx: &mut TestAppContext) -> (gpui::Entity<Bar>, &mut VisualTestContext) {
        let (bar, cx) = cx.add_window_view(|_, _| Bar::default());
        cx.simulate_resize(size(px(300.), px(TALL)));
        hold(&bar, thousand(), cx);
        (bar, cx)
    }

    fn hold(bar: &gpui::Entity<Bar>, keys: Vec<Key>, cx: &mut VisualTestContext) {
        bar.update(cx, |bar, cx| {
            bar.sessions.holds(keys, || cx.focus_handle());
            cx.notify();
        });
        cx.run_until_parked();
        // (as the next frame: the heights guessed again once the width's known)
        bar.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }

    fn turn(by: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(100.), px(100.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-by))),
            ..Default::default()
        });
    }

    /// How far under the list's top a row in sight is.
    fn down(bar: &gpui::Entity<Bar>, key: &Key, cx: &mut VisualTestContext) -> Option<f32> {
        bar.read_with(cx, |bar, _| {
            let at = bar.sessions.keys.iter().position(|k| k == key)?;
            Some(f32::from(bar.sessions.list.bounds_for_item(at)?.top()))
        })
    }

    #[gpui::test]
    fn only_the_rows_in_sight_are_laid_out(cx: &mut TestAppContext) {
        let (bar, cx) = open(cx);
        for by in [0., 40., 3_000., 9_000., -500.] {
            turn(by, cx);
            // (once more, what's just past what's in sight measured)
            bar.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let made = bar.read_with(cx, |bar, _| bar.made.get());
            assert!((15..=30).contains(&made), "{by}: {made} rows made");
        }
    }

    #[gpui::test]
    fn a_wheel_goes_to_the_end_and_back(cx: &mut TestAppContext) {
        let (bar, cx) = open(cx);
        for _ in 0..40 {
            turn(1_000., cx);
        }
        let last = down(&bar, &chat(999), cx).expect("the last row in sight");
        assert!((last + tree::SPACE + tree::ROW - TALL).abs() < 1., "{last}");
        for _ in 0..40 {
            turn(-1_000., cx);
        }
        assert_eq!(down(&bar, &heading("folder0"), cx), Some(0.));
    }

    #[gpui::test]
    fn what_is_in_sight_stays_as_chats_come_and_go(cx: &mut TestAppContext) {
        let (bar, cx) = open(cx);
        turn(3_010., cx);
        let first = bar.read_with(cx, |bar, _| bar.sessions.list.logical_scroll_top().item_ix);
        let seen = thousand()[first + 3].clone();
        let was = down(&bar, &seen, cx).expect("in sight");
        // (one far under what's in sight up to the top, as it's written in)
        let mut keys = thousand();
        let up = keys.remove(first + 400);
        keys.insert(1, up);
        hold(&bar, keys.clone(), cx);
        assert_eq!(down(&bar, &seen, cx), Some(was));
        // (the first in sight itself up to the top)
        let at = bar.read_with(cx, |bar, _| bar.sessions.list.logical_scroll_top().item_ix);
        let up = keys.remove(at);
        keys.insert(1, up);
        hold(&bar, keys.clone(), cx);
        assert_eq!(down(&bar, &seen, cx), Some(was));
        // (a whole group over it folded)
        keys.retain(|k| k.group != "folder0" || k.chat.is_none());
        hold(&bar, keys, cx);
        assert_eq!(down(&bar, &seen, cx), Some(was));
    }

    #[gpui::test]
    fn a_list_at_its_top_stays_there(cx: &mut TestAppContext) {
        let (bar, cx) = open(cx);
        let mut keys = thousand();
        let up = keys.remove(500);
        keys.insert(0, up.clone());
        hold(&bar, keys, cx);
        assert_eq!(down(&bar, &up, cx), Some(0.));
    }

    #[gpui::test]
    fn a_heading_folded_stays_under_the_pointer(cx: &mut TestAppContext) {
        let (bar, cx) = open(cx);
        turn(2_700., cx);
        let was = down(&bar, &heading("folder1"), cx).expect("in sight");
        let mut keys = thousand();
        keys.retain(|k| k.group != "folder1" || k.chat.is_none());
        hold(&bar, keys, cx);
        assert_eq!(down(&bar, &heading("folder1"), cx), Some(was));
    }

    #[gpui::test]
    fn tab_goes_from_heading_to_heading_past_whats_in_sight(cx: &mut TestAppContext) {
        let (bar, cx) = open(cx);
        cx.update(|window, cx| {
            let first = bar.read(cx).sessions.focus["folder0"].clone();
            window.focus(&first, cx);
        });
        for (after, group) in [(true, "folder1"), (true, "folder2"), (false, "folder1")] {
            cx.update(|window, cx| {
                let (at, focus) = bar.read(cx).sessions.heading_beside(after, window).expect("another heading");
                bar.read(cx).sessions.show(at);
                window.focus(&focus, cx);
                bar.update(cx, |_, cx| cx.notify());
            });
            cx.run_until_parked();
            let down = down(&bar, &heading(group), cx).expect("in sight");
            assert!((0. ..TALL).contains(&down), "{group}: {down}");
        }
        cx.update(|window, cx| {
            let first = bar.read(cx).sessions.focus["folder0"].clone();
            window.focus(&first, cx);
            assert!(bar.read(cx).sessions.heading_beside(false, window).is_none());
        });
    }

    #[test]
    fn a_rows_parents_are_the_outermost_first() {
        let rows: Vec<_> = [0, 1, 2, 1, 2, 0]
            .iter()
            .enumerate()
            .map(|(n, &depth)| desktop::SidebarRow {
                host: "studio".into(),
                chat: client_core::wire::types::Session { id: n.to_string(), ..Default::default() },
                depth,
                dot: Dot::Inactive,
                dead: false,
                unsaved: false,
                asleep: false,
            })
            .collect();
        let ids = |at| above(&rows, at).into_iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(4), ["0", "3"]);
        assert_eq!(ids(2), ["0", "1"]);
        assert!(ids(5).is_empty());
    }
}
