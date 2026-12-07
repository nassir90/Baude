//! The Inbox's page (inboxview.InboxPage) and an ask's tab (inboxview.AskPage): schema/ui Inbox.page, InboxAsk.page.
//! A row of tabs (the list pinned first, then each ask opened); the list: search, Bots and hosts filters, Asks or
//! Pictures; the asks waiting as cards, those queued, those dismissed (folded), then Warnings, Pending requests and
//! Running, as the sidebar draws their rows. What's listed is client_core::inbox::lists, as gtk-rs has it.

use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use client_core::{
    copy::say,
    desktop::{self, Dot},
    inbox::{self, AskItem, ChatRow, Filter, GALLERY_ROW, GALLERY_TILE, HEAD_INSET, Request, RowKind, flat},
    models,
    pictures::PictureKey,
    state::{HostItem, MainPage},
    wire::types::InboxPicture,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement, RenderImage,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    input::{Input, InputEvent, InputState},
};
use serde_json::{Value, json};

use super::{
    Shell,
    ask::{AskMenu, AskUi, popover_card, shaded},
    skin::Skin,
    view::{Metrics, column, flat as flat_button, hang, icon, row, tinted},
};

/// What the large picture view shows: the pictures of the group it was opened from, and which.
pub(super) struct Viewer {
    pub items: Vec<(PictureKey, InboxPicture, String)>,
    pub at: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum ListMenu {
    Bots,
    Hosts,
}

pub(super) struct InboxState {
    search: Entity<InputState>,
    filter_search: Entity<InputState>,
    pub forward_search: Entity<InputState>,
    pub forward_note: Entity<InputState>,
    pub forward_to: Option<HostItem>,
    pub composer: Entity<InputState>,
    pub clear_composer: bool,
    pub attached: Vec<client_core::attachments::Attachment>,
    pub asks: HashMap<HostItem, AskUi>,
    pub ask_menu: Option<AskMenu>,
    list_menu: Option<ListMenu>,
    pub images: HashMap<PictureKey, Arc<RenderImage>>,
    /// The list's scroll (a scene's step takes it to its end).
    list_scroll: gpui::ScrollHandle,
    /// Taken to its end once next laid out.
    to_foot: bool,
    pub viewer: Option<Viewer>,
    pub history_open: bool,
    pub thread_whole: bool,
    /// An ask's tab shows it as it was last seen, once it's answered elsewhere (its banner says so).
    pub last_seen: HashMap<HostItem, AskItem>,
    /// What Running's working chats' tools look at (peek's answers), fetched every PEEK_S while shown.
    peeks: HashMap<HostItem, Value>,
    peeking: bool,
    alerts_said: BTreeSet<String>,
}

pub(super) fn now() -> f64 {
    client_core::when::now()
}

pub(super) fn tz() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::system()
}

/// When an ask came, as its card says it: the time today, else the day and time.
pub(super) fn clock(at: f64) -> String {
    inbox::clock_when(at, now(), &tz())
}

impl InboxState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let input = |placeholder: String, window: &mut Window, cx: &mut Context<Shell>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let search = input(say("inbox.search", &[]), window, cx);
        let filter_search = input(String::new(), window, cx);
        let forward_search = input(say("inbox.search_bots", &[]), window, cx);
        let forward_note = input(say("inbox.forward_note_hint", &[]), window, cx);
        let composer = cx.new(|cx| {
            InputState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(say("inbox.reply", &[]))
        });
        for state in [&search, &filter_search, &forward_search, &forward_note] {
            cx.subscribe_in(state, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        // Enter sends (Shift+Enter: a new line), as the ask's box does
        cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: false })
                && let Some(key) = this.view.selected_ask.clone()
            {
                this.ask_send(&key, window, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            search,
            filter_search,
            forward_search,
            forward_note,
            forward_to: None,
            composer,
            clear_composer: false,
            attached: vec![],
            asks: HashMap::new(),
            ask_menu: None,
            list_menu: None,
            images: HashMap::new(),
            list_scroll: gpui::ScrollHandle::new(),
            to_foot: false,
            viewer: None,
            history_open: false,
            thread_whole: false,
            last_seen: HashMap::new(),
            peeks: HashMap::new(),
            peeking: false,
            alerts_said: BTreeSet::new(),
        }
    }
}

/// A list filter's picks out of settings.json (a list, or "all").
fn picks(shell: &Shell, key: &str) -> BTreeSet<String> {
    match shell.setting_value(key) {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn save_picks(shell: &mut Shell, key: &str, picks: &BTreeSet<String>, cx: &mut Context<Shell>) {
    let value = if picks.is_empty() {
        json!("all")
    } else {
        json!(picks.iter().collect::<Vec<_>>())
    };
    shell.save_setting(key, value, cx);
}

impl Shell {
    fn inbox_filter(&self, cx: &Context<Self>) -> Filter {
        Filter {
            query: self.inbox.search.read(cx).value().trim().to_owned(),
            bots: picks(self, "inbox_bots"),
            hosts: picks(self, "inbox_running_hosts"),
        }
    }

    /// An ask opened in a tab of its own (windowsignal.open_ask).
    pub(super) fn open_ask(&mut self, ask: HostItem, cx: &mut Context<Self>) {
        self.view.open_ask(ask);
        self.view.main = MainPage::Inbox;
        self.inbox.ask_menu = None;
        cx.notify();
    }

    fn close_ask(&mut self, ask: &HostItem, cx: &mut Context<Self>) {
        self.view.inbox_tabs.retain(|k| k != ask);
        if self.view.selected_ask.as_ref() == Some(ask) {
            self.view.selected_ask = None;
        }
        self.inbox.last_seen.remove(ask);
        cx.notify();
    }

    /// Answered or dismissed: its tab closed, the list shown.
    pub(super) fn inbox_concluded(&mut self, ask: &HostItem) {
        self.view.inbox_tabs.retain(|k| k != ask);
        if self.view.selected_ask.as_ref() == Some(ask) {
            self.view.selected_ask = None;
        }
    }

    /// Drawn in the main area while it's shown.
    pub(super) fn inbox_view(
        &mut self,
        _skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        if std::mem::take(&mut self.inbox.clear_composer) {
            self.inbox
                .composer
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        // (a launch's ask, by id alone: on whichever host lists it)
        let wanted: Vec<HostItem> = self
            .view
            .inbox_tabs
            .iter()
            .filter(|k| k.host.is_empty())
            .cloned()
            .collect();
        for w in wanted {
            let found = self.network.read(|app| inbox::asks(app).into_iter().find(|a| a.ask.id == w.id).map(|a| a.key()));
            if let Some(key) = found {
                self.view.inbox_tabs.retain(|k| *k != w);
                let selected = self.view.selected_ask.as_ref() == Some(&w);
                self.view.open_ask(key.clone());
                if !selected {
                    self.view.selected_ask = None;
                }
            }
        }
        let tabs = self.inbox_tabs(metrics, cx);
        let width = f32::from(window.viewport_size().width) - if self.sidebar { 260. } else { 0. };
        let page = match self.view.selected_ask.clone().filter(|k| !k.host.is_empty()) {
            Some(key) => self.ask_page(&key, metrics, width, window, cx),
            None => self.inbox_list(metrics, width, window, cx),
        };
        let viewer = self.inbox.viewer.is_some().then(|| self.viewer_view(metrics, cx));
        let dismiss = (self.inbox.ask_menu.is_some() || self.inbox.list_menu.is_some()).then(|| {
            div()
                .id("inbox-dismiss-menu")
                .absolute()
                .inset_0()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.inbox.ask_menu = None;
                    this.inbox.list_menu = None;
                    cx.notify();
                }))
        });
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden()
            .child(tabs)
            .child(div().flex_1().min_h_0().flex().flex_col().child(page))
            .children(dismiss)
            .children(viewer)
            .into_any_element()
    }

    /// The tabs: the list (✉, pinned) and each ask opened (its title, ×).
    fn inbox_tabs(&mut self, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.view.selected_ask.clone();
        let mut strip = row()
            .h(px(46.))
            .px(px(6.))
            .gap(px(4.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("inbox-list-tab")
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected.is_none(), |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(say("inbox.tip", &[])).build(window, cx))
                    .child(tinted("adwaita/mail-unread-symbolic.svg", theme.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view.selected_ask = None;
                        cx.notify();
                    })),
            );
        let tabs = self.view.inbox_tabs.clone();
        for key in tabs.iter().filter(|k| !k.host.is_empty()) {
            let item = self
                .network
                .read(|app| inbox::find(app, key))
                .or_else(|| self.inbox.last_seen.get(key).cloned());
            let title = item.as_ref().map(AskItem::tab_title).unwrap_or_default();
            let lit = selected.as_ref() == Some(key);
            let (open, close) = (key.clone(), key.clone());
            strip = strip.child(
                row()
                    .id(SharedString::from(format!("tab-{}-{}", key.host, key.id)))
                    // (as Adw.TabBar's, expanded: the tabs share the strip, each one's icon and title centred in it)
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(lit, |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(div().size(px(20.)).flex_shrink_0())
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .justify_center()
                            .gap(px(6.))
                            .child(tinted("adwaita/alarm-symbolic.svg", theme.foreground))
                            .child(div().min_w_0().truncate().text_size(px(metrics.caption + 0.5)).child(title)),
                    )
                    .child(
                        flat_button(SharedString::from(format!("close-{}-{}", key.host, key.id)))
                            .xsmall()
                            .child(tinted("adwaita/window-close-symbolic.svg", theme.foreground))
                            .on_click(cx.listener(move |this, _, _, cx| this.close_ask(&close, cx))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.view.selected_ask = Some(open.clone());
                        cx.notify();
                    })),
            );
        }
        strip.into_any_element()
    }

    /// The list: its bar, then the cards (or the pictures), then Warnings, Pending and Running.
    fn inbox_list(&mut self, metrics: Metrics, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let filter = self.inbox_filter(cx);
        let lists = self.network.read(|app| inbox::lists(app, &filter, now(), &tz()));
        for w in &lists.warnings {
            let said = format!("{}|{}|{}|{:?}", w.host, w.alert.key, w.alert.window, w.alert.resets);
            if self.inbox.alerts_said.insert(said) {
                let line = inbox::usage_alert_line(&w.alert, false, now(), &tz());
                self.toast(&line, cx);
            }
        }
        let pictures_on = self.setting_value("inbox_view").as_str() == Some("pictures");
        let bar = self.inbox_bar(&lists, &filter, pictures_on, metrics, cx);
        let mut col = column().gap(px(14.)).pt(px(18.)).pb(px(18.)).px(px(28.)).child(bar);
        if pictures_on {
            col = col.child(self.inbox_gallery(&lists, &filter, metrics, cx));
        } else {
            let asks = lists.asks.clone();
            for a in &asks {
                col = col.child(self.ask_card(a, &filter.query, metrics, window, cx));
            }
            if !lists.queued.is_empty() {
                col = col.child(
                    div()
                        .pl(px(HEAD_INSET))
                        .text_size(px(metrics.caption))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.muted_foreground)
                        .child(say("inbox.comment_pending", &[])),
                );
                let queued = lists.queued.clone();
                for a in &queued {
                    col = col.child(self.ask_card(a, &filter.query, metrics, window, cx));
                }
            }
            if !lists.dismissed.is_empty() {
                let open = self.setting_value("inbox_dismissed_open").as_bool().unwrap_or(false);
                col = col.child(group_head(
                    "dismissed",
                    say("inbox.dismissed", &[]),
                    open,
                    metrics,
                    &theme,
                    cx.listener(move |this, _, _, cx| {
                        this.save_setting("inbox_dismissed_open", json!(!open), cx);
                    }),
                ));
                if open {
                    let dismissed = lists.dismissed.clone();
                    for (_, label, items) in &dismissed {
                        col = col.child(
                            div()
                                .pl(px(HEAD_INSET))
                                .text_size(px(metrics.caption))
                                .text_color(theme.muted_foreground)
                                .child(label.clone()),
                        );
                        for a in items {
                            col = col.child(self.ask_card(a, &filter.query, metrics, window, cx));
                        }
                    }
                }
            }
            let others = self.inbox_others(&lists, &filter, metrics, cx);
            let any_other = !others.is_empty();
            col = col.children(others);
            let shown = !lists.asks.is_empty() || !lists.queued.is_empty() || !lists.dismissed.is_empty() || any_other;
            if !shown {
                col = col.child(
                    div()
                        .mt(px(80.))
                        .w_full()
                        .text_center()
                        .text_color(theme.muted_foreground)
                        .child(lists.empty_text(&filter)),
                );
            }
        }
        let column_w = super::view::clamp_width(width, metrics.chat_max, metrics.chat_tighten);
        let full = self.setting_value("full_width").as_bool().unwrap_or(false);
        if std::mem::take(&mut self.inbox.to_foot) {
            // (once laid out with what was opened: its end's only known then)
            let handle = self.inbox.list_scroll.clone();
            window.on_next_frame(move |_, _| handle.scroll_to_bottom());
        }
        div()
            .id("inbox-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.inbox.list_scroll)
            .child(
                row()
                    .justify_center()
                    .items_start()
                    .child(col.when(!full, |el| el.w(px(column_w))).when(full, |el| el.w_full())),
            )
            .into_any_element()
    }

    /// Search, the Bots and hosts filters (as the sidebar's: click picks one, Shift/⌘-click adds), Asks or Pictures.
    fn inbox_bar(
        &mut self,
        lists: &inbox::Lists,
        filter: &Filter,
        pictures_on: bool,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        let host_items: Vec<(String, String, bool)> = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .map(|r| (inbox::filter_key(r), inbox::host_label(r), r.mine()))
                .collect()
        });
        let host_names: Vec<(String, String)> = host_items.iter().map(|(k, n, _)| (k.clone(), n.clone())).collect();
        let bot_names: Vec<(String, String)> = lists.bots.iter().map(|b| (b.clone(), b.clone())).collect();
        let bots_label = desktop::filter_label(&filter.bots, &bot_names, &say("inbox.all_bots", &[]));
        let hosts_label = desktop::filter_label(&filter.hosts, &host_names, &say("subscriptions.all_hosts", &[]));
        let menu = self.inbox.list_menu;
        let query = self.inbox.filter_search.read(cx).value().to_lowercase();
        let bots_menu = (menu == Some(ListMenu::Bots)).then(|| {
            let faces: Vec<Option<PictureKey>> = self.network.read(|app| {
                lists
                    .bots
                    .iter()
                    .map(|name| {
                        app.hosts.remotes.values().find_map(|r| {
                            let chat = r.chats.iter().find(|c| {
                                !c.archived.unwrap_or(false) && flat(&c.bot).is_some_and(|b| &b.name == name)
                            })?;
                            client_core::pictures::bot_key(&HostItem { host: r.key.clone(), id: chat.id.clone() }, chat)
                        })
                    })
                    .collect()
            });
            let items: Vec<(String, String, AnyElement)> = lists
                .bots
                .iter()
                .zip(faces)
                .map(|(name, face)| (name.clone(), name.clone(), self.avatar(face, name, 18., cx)))
                .collect();
            self.filter_menu("inbox_bots", items, &filter.bots, &query, say("inbox.search_bots", &[]), cx)
        });
        let hosts_menu = (menu == Some(ListMenu::Hosts)).then(|| {
            let items: Vec<(String, String, AnyElement)> = host_items
                .iter()
                .map(|(k, n, mine)| {
                    let glyph = if *mine { "adwaita/computer-symbolic.svg" } else { "adwaita/network-server-symbolic.svg" };
                    (k.clone(), n.clone(), icon(glyph).text_color(theme.foreground).into_any_element())
                })
                .collect();
            self.filter_menu(
                "inbox_running_hosts",
                items,
                &filter.hosts,
                &query,
                say("subscriptions.search_hosts", &[]),
                cx,
            )
        });
        let quiet = |id: &'static str, label: String, which: ListMenu, cx: &mut Context<Self>| {
            flat_button(id)
                .child(
                    row()
                        .gap(px(4.))
                        .text_size(px(metrics.caption))
                        .text_color(dim)
                        .child(label)
                        .child(tinted("adwaita/pan-down-symbolic.svg", dim)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.inbox.list_menu = if this.inbox.list_menu == Some(which) { None } else { Some(which) };
                    this.inbox.filter_search.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.notify();
                }))
        };
        let bots_button = quiet("inbox-bots", bots_label, ListMenu::Bots, cx);
        let hosts_button = quiet("inbox-hosts", hosts_label, ListMenu::Hosts, cx);
        row()
            .gap(px(6.))
            .child(
                div().w(px(280.)).child(
                    Input::new(&self.inbox.search)
                        .prefix(icon("adwaita/system-search-symbolic.svg").text_color(dim))
                        .cleanable(true),
                ),
            )
            .child(hang(bots_button, bots_menu, false))
            .child(hang(hosts_button, hosts_menu, false))
            .child(div().flex_1())
            // (as Python's linked toggle buttons: a grey pair, the one picked darker)
            .child({
                let fg = theme.foreground;
                let half = move |id: &'static str, label: String, on: bool, view: &'static str, cx: &mut Context<Self>| {
                    div()
                        .id(id)
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(px(metrics.caption + 0.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .bg(fg.opacity(if on { 0.16 } else { 0.06 }))
                        .hover(move |s| s.bg(fg.opacity(if on { 0.18 } else { 0.1 })))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.save_setting("inbox_view", json!(view), cx)))
                };
                row()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .child(half("inbox-view-asks", say("inbox.view_asks", &[]), !pictures_on, "asks", cx))
                    .child(half("inbox-view-pictures", say("inbox.view_pictures", &[]), pictures_on, "pictures", cx))
            })
            .into_any_element()
    }

    /// A filter's menu: searched, each item with its face or icon; a click picks it alone, Shift/⌘-click adds it.
    fn filter_menu(
        &mut self,
        setting: &'static str,
        items: Vec<(String, String, AnyElement)>,
        picked: &BTreeSet<String>,
        query: &str,
        placeholder: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mut list = column().id(setting).max_h(px(300.)).overflow_y_scroll();
        for (key, name, face) in items {
            if !query.is_empty() && !name.to_lowercase().contains(query) {
                continue;
            }
            let lit = picked.contains(&key);
            list = list.child(
                row()
                    .id(SharedString::from(format!("{setting}-{key}")))
                    .gap(px(8.))
                    .px(px(8.))
                    .h(px(32.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(lit, |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(face)
                    .child(div().flex_1().truncate().child(name))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        let additive = event.modifiers().shift || event.modifiers().platform;
                        let mut p = picks(this, setting);
                        desktop::pick_filter(&mut p, &key, additive);
                        save_picks(this, setting, &p, cx);
                    })),
            );
        }
        let _ = placeholder;
        popover_card(
            column()
                .w(px(260.))
                .p(px(6.))
                .gap(px(6.))
                .child(Input::new(&self.inbox.filter_search).cleanable(true))
                .child(list),
            &theme,
        )
        .into_any_element()
    }

    /// Pictures: every picture of the asks listed, newest first, by day; each opens large, its words open its ask.
    fn inbox_gallery(&mut self, lists: &inbox::Lists, filter: &Filter, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut shown: Vec<AskItem> = lists
            .asks
            .iter()
            .chain(&lists.queued)
            .chain(lists.dismissed.iter().flat_map(|(_, _, a)| a))
            .cloned()
            .collect();
        shown.sort_by(|a, b| b.ask.at.as_f64().unwrap_or(0.).total_cmp(&a.ask.at.as_f64().unwrap_or(0.)));
        let days = inbox::gallery(&shown, now(), &tz());
        if days.is_empty() {
            return div()
                .mt(px(80.))
                .w_full()
                .text_center()
                .text_color(theme.muted_foreground)
                .child(inbox::gallery_empty(filter))
                .into_any_element();
        }
        let mut col = column().gap(px(10.));
        for (i, (_, label, tiles)) in days.iter().enumerate() {
            col = col.child(
                div()
                    .when(i > 0, |el| el.mt(px(14.)))
                    .font_weight(FontWeight::BOLD)
                    .child(label.clone()),
            );
            let group: Vec<(PictureKey, InboxPicture, String)> = tiles
                .iter()
                .map(|t| {
                    (
                        PictureKey::Ask { ask: t.ask.clone(), version: t.version, name: t.name.clone() },
                        t.meta.clone(),
                        t.alt.clone(),
                    )
                })
                .collect();
            let mut grid = div().flex().flex_wrap().gap(px(10.));
            for (j, t) in tiles.iter().enumerate() {
                let pic = self.picture_box(
                    SharedString::from(format!("gallery-{i}-{j}")),
                    group[j].0.clone(),
                    &t.meta,
                    &t.alt,
                    (None, GALLERY_TILE * 10. / 16.),
                    10.,
                    true,
                    group.clone(),
                    cx,
                );
                let open = t.ask.clone();
                grid = grid.child(
                    column()
                        .w(px(GALLERY_TILE))
                        .gap(px(2.))
                        .child(div().mb(px(4.)).child(pic))
                        .child(
                            column()
                                .w_full()
                                .id(SharedString::from(format!("gallery-words-{i}-{j}")))
                                .cursor_pointer()
                                // (a width of their own: truncated text keeps the width it was first measured at, which here was none)
                                .child(div().w(px(GALLERY_TILE)).truncate().font_weight(FontWeight::BOLD).child(shaded(&t.title, &filter.query, &theme)))
                                .child(
                                    div()
                                        .w(px(GALLERY_TILE))
                                        .truncate()
                                        .text_size(px(metrics.caption))
                                        .text_color(theme.muted_foreground)
                                        .child(t.line.clone()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| this.open_ask(open.clone(), cx))),
                        ),
                );
            }
            let _ = GALLERY_ROW;
            col = col.child(grid);
        }
        col.into_any_element()
    }

    /// Warnings, Pending requests and Running, each under a header that folds it (inbox_folded).
    fn inbox_others(&mut self, lists: &inbox::Lists, filter: &Filter, metrics: Metrics, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let folded = picks(self, "inbox_folded");
        let mut out = vec![];
        let header = |name: &'static str, title: String, folded: &BTreeSet<String>, cx: &mut Context<Self>| {
            let is_folded = folded.contains(name);
            group_head(
                name,
                title,
                !is_folded,
                metrics,
                &theme,
                cx.listener(move |this, _, _, cx| {
                    let mut f = picks(this, "inbox_folded");
                    if !f.remove(name) {
                        f.insert(name.to_owned());
                    }
                    save_picks(this, "inbox_folded", &f, cx);
                }),
            )
            .into_any_element()
        };
        if !lists.warnings.is_empty() {
            out.push(header("warnings", say("usage_alerts.warnings", &[]), &folded, cx));
            if !folded.contains("warnings") {
                for w in &lists.warnings {
                    out.push(self.alert_row(w, metrics, cx));
                }
            }
        }
        let mut wants_peeks = false;
        for (name, title, group) in [
            ("pending", say("inbox.pending_requests", &[]), &lists.pending),
            ("running", say("signal.running", &[]), &lists.running),
        ] {
            if group.is_empty() {
                continue;
            }
            out.push(header(name, title, &folded, cx));
            if folded.contains(name) {
                continue;
            }
            for r in group {
                out.push(self.inbox_chat_row(r, &filter.query, metrics, cx));
                if let RowKind::Running { working, doing, peeks, runs, .. } = &r.kind {
                    if *working && (!doing.is_empty() || *peeks) {
                        wants_peeks |= *peeks;
                        out.push(self.doing_row(r, doing, *peeks, metrics, cx));
                    }
                    for run in runs {
                        out.push(
                            row()
                                .pl(px(28.))
                                .gap(px(6.))
                                .text_size(px(metrics.caption))
                                .text_color(theme.muted_foreground)
                                .child(run.title())
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        if wants_peeks {
            self.peek_soon(lists, cx);
        }
        out
    }

    fn alert_row(&mut self, w: &inbox::Warning, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let line = inbox::usage_alert_line(&w.alert, true, now(), &tz());
        let (host, alert) = (w.host.clone(), w.alert.clone());
        row()
            .mx(px(10.))
            .px(px(4.))
            .min_h(px(32.))
            .gap(px(8.))
            .child(tinted("adwaita/dialog-warning-symbolic.svg", theme.warning))
            .child(div().flex_1().min_w_0().whitespace_normal().text_size(px(metrics.body * 0.93)).child(line))
            .child(
                flat_button(SharedString::from(format!("alert-{}-{}", w.host, w.alert.key)))
                    .label(say("code_apart.dismiss", &[]))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let request = Request::DismissAlert(alert.clone());
                        this.ask_request(&host, request, |_, _, _| {}, cx);
                    })),
            )
            .into_any_element()
    }

    /// A Pending or Running chat, as the sidebar's row, with its tag (Allow: …, Cut short, its model and host) and
    /// controls (Allow, Deny; Continue) before its dot.
    fn inbox_chat_row(&mut self, r: &ChatRow, query: &str, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        let dot = match &r.kind {
            RowKind::Permission { .. } | RowKind::Cut { .. } | RowKind::Waiting => Dot::Waiting,
            RowKind::Finished => Dot::Done,
            RowKind::Running { working: true, .. } => Dot::Working,
            RowKind::Running { .. } => Dot::Inactive,
        };
        let dot_colour = match dot {
            Dot::Working => Some(dim),
            Dot::Waiting => Some(theme.warning),
            Dot::Done => Some(theme.info),
            Dot::Inactive => None,
        };
        let tag = |text: String| {
            div()
                .flex_shrink_0()
                .max_w(px(220.))
                .truncate()
                .px(px(5.))
                .rounded(px(4.))
                .text_size(px(metrics.caption * 0.95))
                .bg(theme.foreground.opacity(0.06))
                .text_color(theme.foreground.opacity(0.7))
                .child(text)
                .into_any_element()
        };
        let mut extras: Vec<AnyElement> = vec![];
        let mut controls: Vec<AnyElement> = vec![];
        let id = format!("row-{}-{}", r.host, r.chat.id);
        match &r.kind {
            RowKind::Permission { tag: words, request_id, answers } => {
                extras.push(tag(words.clone()));
                if *answers {
                    for (allow, label) in [(true, say("common.allow", &[])), (false, say("common.deny", &[]))] {
                        let request = Request::Permission {
                            session: r.chat.id.clone(),
                            request_id: request_id.clone(),
                            allow,
                        };
                        let host = r.host.clone();
                        controls.push(
                            flat_button(SharedString::from(format!("{id}-{allow}")))
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request(&host, request.to_value(), |this, reply, cx| {
                                        if inbox::reply_error(&reply).is_some() {
                                            this.toast(&say("inbox.not_waiting", &[]), cx);
                                        }
                                    }, cx);
                                }))
                                .into_any_element(),
                        );
                    }
                }
            }
            RowKind::Cut { answers } => {
                extras.push(tag(say("cut_short.line", &[])));
                if *answers {
                    let request = Request::Continue { session: r.chat.id.clone() };
                    let host = r.host.clone();
                    controls.push(
                        flat_button(SharedString::from(format!("{id}-continue")))
                            .label(say("common.continue", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ask_request(&host, request.clone(), |_, _, _| {}, cx);
                            }))
                            .into_any_element(),
                    );
                }
            }
            RowKind::Running { model, host, .. } => {
                if let Some((value, name)) = model {
                    extras.push(
                        row()
                            .gap(px(4.))
                            .flex_shrink_0()
                            .children(models::icon(value, name).map(|i| {
                                gpui::svg()
                                    .path(SharedString::from(format!("models/{i}.svg")))
                                    .size(px(14.))
                                    .text_color(dim)
                            }))
                            .child(
                                div()
                                    .max_w(px(180.))
                                    .truncate()
                                    .text_size(px(metrics.caption))
                                    .text_color(dim)
                                    .child(name.clone()),
                            )
                            .into_any_element(),
                    );
                }
                if !host.is_empty() {
                    extras.push(tag(host.clone()));
                }
            }
            RowKind::Waiting | RowKind::Finished => {}
        }
        let chat = r.key();
        let name = r.name();
        let face = r.is_bot().then(|| {
            let key = client_core::pictures::bot_key(&chat, &r.chat);
            self.avatar(key, &name, 22., cx)
        });
        row()
            .id(SharedString::from(id))
            .mx(px(10.))
            .px(px(4.))
            .h(px(32.))
            .gap(px(8.))
            .pl(px(4. + 14. * r.depth as f32))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.05)))
            .when(!r.alive, |el| el.opacity(0.55))
            .children(face)
            .child(div().flex_1().min_w_0().truncate().child(shaded(&name, query, &theme)))
            .children(extras)
            .children(dot_colour.map(|c| div().flex_shrink_0().size(px(8.)).rounded_full().bg(c)))
            .children(controls)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_chat(chat.clone(), window, cx);
                this.show_main(MainPage::Chat, cx);
            }))
            .into_any_element()
    }

    /// What a working chat is doing, under its row: its latest tool calls, the newest last and the older dimmed; at
    /// their right, small, what its tools look at.
    fn doing_row(&mut self, r: &ChatRow, doing: &[String], peeks: bool, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let n = doing.len();
        let lines = column().flex_1().min_w_0().gap(px(2.)).children(doing.iter().enumerate().map(|(i, d)| {
            div()
                .truncate()
                .text_size(px(metrics.caption))
                .when(i + 1 < n, |el| el.text_color(theme.muted_foreground))
                .child(d.clone())
        }));
        let peek = peeks.then(|| self.inbox.peeks.get(&r.key()).cloned()).flatten();
        let mut pics = row().items_start().gap(px(6.));
        if let Some(reply) = peek.filter(|p| p["op"] == "peek") {
            use base64::Engine as _;
            let jpeg = reply["browser"]["jpeg"]
                .as_str()
                .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
                .and_then(|b| super::skin::decode(&b));
            if let Some(image) = jpeg {
                pics = pics.child(
                    div()
                        .w(px(inbox::PEEK_W))
                        .h(px(inbox::PEEK_H))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(theme.border)
                        .child(img(image).size_full().object_fit(ObjectFit::Cover)),
                );
            }
            let term: Vec<String> = reply["terminal"]
                .as_array()
                .map(|t| t.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            if !term.is_empty() {
                pics = pics.child(
                    div()
                        .h(px(inbox::PEEK_H))
                        .max_w(px(inbox::PEEK_COLS as f32 * 6.))
                        .overflow_hidden()
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.foreground.opacity(0.05))
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(metrics.caption * 0.6))
                        .child(term.join("\n")),
                );
            }
        }
        row()
            .items_start()
            .gap(px(8.))
            .ml(px(28.))
            .mr(px(10.))
            .mb(px(4.))
            .child(lines)
            .child(pics)
            .into_any_element()
    }

    /// Running's pictures fetched now, and again every PEEK_S while the Inbox is shown.
    fn peek_soon(&mut self, lists: &inbox::Lists, cx: &mut Context<Self>) {
        if self.inbox.peeking {
            return;
        }
        self.inbox.peeking = true;
        let wanted: Vec<HostItem> = lists
            .running
            .iter()
            .filter(|r| matches!(&r.kind, RowKind::Running { working: true, peeks: true, .. }))
            .map(ChatRow::key)
            .collect();
        for chat in wanted {
            let k = chat.clone();
            self.request(&chat.host, Request::Peek { session: chat.id.clone() }.to_value(), move |this, reply, _| {
                this.inbox.peeks.insert(k, reply);
            }, cx);
        }
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(inbox::PEEK_S)).await;
            let _ = weak.update(cx, |this, cx| {
                this.inbox.peeking = false;
                if this.view.main == MainPage::Inbox {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The large picture view over the page: the picture fitted, its name and size, Copy, ×; ← → step, Esc or a
    /// click outside closes it.
    fn viewer_view(&mut self, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let Some(viewer) = self.inbox.viewer.as_ref() else {
            return div().into_any_element();
        };
        let count = viewer.items.len();
        let at = viewer.at.min(count.saturating_sub(1));
        let (key, meta, alt) = viewer.items[at].clone();
        let image = self.picture_image(&key);
        let bytes = self.picture(&key);
        let size = flat(&meta.width)
            .zip(flat(&meta.height))
            .map(|(w, h)| format!("{w}×{h} · "))
            .unwrap_or_default();
        let kb = meta.size as f64 / 1024.;
        let weight = if kb > 1024. {
            say("images.size_mb", &[("n", format!("{:.1}", kb / 1024.).into())])
        } else {
            say("images.size_kb", &[("n", format!("{kb:.0}").into())])
        };
        let white = gpui::white();
        let step = move |by: i32| {
            move |this: &mut Shell, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Shell>| {
                if let Some(v) = this.inbox.viewer.as_mut() {
                    let n = v.items.len() as i32;
                    v.at = ((v.at as i32 + by).rem_euclid(n.max(1))) as usize;
                }
                cx.notify();
            }
        };
        div()
            .id("viewer")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.94))
            .flex()
            .flex_col()
            .on_click(cx.listener(|this, _, _, cx| {
                this.inbox.viewer = None;
                cx.notify();
            }))
            .child(
                row()
                    .h(px(46.))
                    .px(px(12.))
                    .gap(px(10.))
                    .text_color(white)
                    .child(div().font_weight(FontWeight::BOLD).child(alt))
                    .child(div().flex_1().text_size(px(metrics.caption)).opacity(0.7).child(format!("{size}{weight}")))
                    .child(
                        flat_button("viewer-copy")
                            .label(say("common.copy", &[]))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if let Some(bytes) = &bytes {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
                                        gpui::ImageFormat::Png,
                                        bytes.to_vec(),
                                    )));
                                }
                                cx.stop_propagation();
                            })),
                    )
                    .child(
                        flat_button("viewer-close")
                            .child(tinted("adwaita/window-close-symbolic.svg", white))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inbox.viewer = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .px(px(12.))
                    .pb(px(12.))
                    .gap(px(8.))
                    .when(count > 1, |el| {
                        el.child(
                            flat_button("viewer-prev")
                                .child(tinted("adwaita/go-previous-symbolic.svg", white))
                                .on_click(cx.listener(step(-1))),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(image.map(|i| img(i).size_full().object_fit(ObjectFit::Contain))),
                    )
                    .when(count > 1, |el| {
                        el.child(
                            flat_button("viewer-next")
                                .child(tinted("adwaita/go-next-symbolic.svg", white))
                                .on_click(cx.listener(step(1))),
                        )
                    }),
            )
            .into_any_element()
    }

    /// One of a scene's --do actions on the Inbox (tests/scenes_inbox.py's, as gtk-rs does them).
    pub(super) fn inbox_act(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, value) = what.split_once(':').unwrap_or((what, ""));
        let shown_ask = self.view.selected_ask.clone();
        match name {
            "pictures" => self.save_setting("inbox_view", json!("pictures"), cx),
            "search" => {
                let value = value.to_owned();
                self.inbox.search.update(cx, |s, cx| s.set_value(value, window, cx));
            }
            "dismissed-open" => {
                self.save_setting("inbox_dismissed_open", json!(true), cx);
                self.inbox.to_foot = true;
            }
            "inbox-foot" => self.inbox.to_foot = true,
            "bots-filter" => self.inbox.list_menu = Some(ListMenu::Bots),
            "show-more" => {
                let lists = self.network.read(|app| inbox::lists(app, &Filter::default(), now(), &tz()));
                if let Some(first) = lists.asks.iter().find(|a| !inbox::previewed(a.latest()).is_empty())
                    && let Some(ui) = self.inbox.asks.get_mut(&first.key())
                {
                    ui.opened = true;
                }
            }
            "history" => self.inbox.history_open = true,
            "forward" => {
                if let Some(k) = shown_ask {
                    self.inbox.ask_menu = Some(AskMenu::Forward(k));
                }
            }
            "attach" => {
                let chart = super::view::png_bytes(160, 100, [0x3b, 0x82, 0xf6, 0xff]);
                if let Ok(a) = client_core::attachments::Attachment::from_bytes("chart.png", chart) {
                    self.inbox.attached.push(a);
                }
                self.inbox.composer.update(cx, |s, cx| {
                    s.set_value("Here's the chart from staging, for comparison.", window, cx)
                });
            }
            "viewer" | "viewer-next" => {
                if let Some(k) = shown_ask
                    && let Some(item) = self.network.read(|app| inbox::find(app, &k))
                {
                    let n = item.ask.versions.len();
                    let items: Vec<(PictureKey, InboxPicture, String)> = item
                        .version(n)
                        .pictures
                        .iter()
                        .map(|p| (PictureKey::Ask { ask: k.clone(), version: n, name: p.name.clone() }, p.clone(), p.name.clone()))
                        .collect();
                    if !items.is_empty() {
                        self.inbox.viewer = Some(Viewer { items, at: 0 });
                    }
                }
            }
            "step" => {
                if let Some(v) = self.inbox.viewer.as_mut() {
                    v.at = (v.at + 1) % v.items.len().max(1);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Whether the page asked for at launch is listed by its host yet (a screenshot waits for it).
    pub(super) fn page_ready(&self) -> bool {
        match self.view.main {
            MainPage::Inbox => {
                self.network.read(|app| app.hosts.remotes.values().any(|r| r.alive()))
                    && self.view.inbox_tabs.iter().all(|k| !k.host.is_empty())
            }
            _ => true,
        }
    }
}

/// A section's header, as the sidebar draws a group's: its name small and faint, an arrow that folds it.
fn group_head(
    name: &'static str,
    title: String,
    open: bool,
    metrics: Metrics,
    theme: &gpui_component::Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    row()
        .id(SharedString::from(format!("head-{name}")))
        .gap(px(4.))
        .pl(px(HEAD_INSET))
        .pt(px(10.))
        .pb(px(2.))
        .cursor_pointer()
        .text_size(px(metrics.caption))
        .font_weight(FontWeight::BOLD)
        .text_color(theme.muted_foreground)
        .child(title)
        .child(tinted(
            if open { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" },
            theme.muted_foreground,
        ))
        .on_click(on_click)
}
