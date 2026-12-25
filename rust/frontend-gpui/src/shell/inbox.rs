//! The Inbox page, drawn from client-core's `inbox`: each ask a card (its
//! title, who asked and when, its body, its form and buttons, Dismiss, a box to write under it), those answered and
//! not yet taken, then Warnings, Pending and Running. The Ongoing rows are one place to hover and click each, a run's
//! lines inside it (BaudeInternal#630), with a face slot, a dot slot and an actions slot of one width down the list
//! (BaudeInternal#631).

use super::lightbox::LargeView as _;
use frontend_gpui::worn;
use std::{collections::BTreeMap, future::Future};

use client_core::{
    connection::{Client, Error},
    copy::say,
    desktop::Dot,
    inbox::{self, AskRef, ChatRef, Filters},
    inboxask,
    restart::Unfinished,
    side_panel::tasks::{self as forms, Field, FormValue},
    state::HostItem,
    wire::types::{InboxAskStatus, InboxButtonStyle, InboxProposalStatus},
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::press::OpensOnPress as _;
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use super::Shell;
use super::view::FRAME;
use baude_theme::stylesheet::Node;

const FACE: f32 = 20.;
const DOT: f32 = 12.;
const ACTIONS: f32 = 128.;
use super::sidebar_tree as tree;
const FACE_PAD: f32 = (tree::ROW - FACE) / 2.;
/// The page's column at most, unless Full-width text is on (the chat's gap.chat-max).
const INBOX_MAX: f32 = 860.;
/// Running's pictures of what a working chat's tools look at (BaudeInternal#492): fetched again
/// this often while shown; its browser's page this wide, its terminal this tall, its lines this many characters.
const PEEK_S: u64 = 3;
const PEEK_W: f32 = 96.;
const PEEK_H: f32 = 60.;
const PEEK_COLS: usize = 28;

/// What a working chat's tools look at, as peek last said: its browser's page (and its size), its terminal's last
/// lines; kept till the next answer, so a row is never blank between.
#[derive(Default)]
pub(super) struct Peeked {
    browser: Option<(std::sync::Arc<gpui::RenderImage>, f32, f32)>,
    terminal: Vec<String>,
}
/// A listed ask's body shown this tall at most before Show more, fading over its last FADE.
const CUT: f32 = 160.;
/// A picture button at least this wide, as many to a row as fit, PICTURE_ROW at most, this far apart; its picture at
/// most PICTURE_TALL times as tall as it's wide.
const PICTURE_BUTTON: f32 = 240.;
const PICTURE_ROW: usize = 3;
const PICTURE_GAP: f32 = 12.;
const PICTURE_TALL: f32 = 1.25;
/// A cut ask's pictures in a row by its Show more: this tall, this many at most (four if they're all portrait), as
/// wide as their shape cropped to these widths to height.
const PREVIEW_TALL: f32 = 88.;
/// A video that couldn't be made into its looping GIF tried again this long after.
const VIDEO_RETRY: std::time::Duration = std::time::Duration::from_secs(30);
const PREVIEWS: usize = 3;
const PREVIEWS_PORTRAIT: usize = 4;
const PREVIEW_SHAPES: (f32, f32) = (0.6, 1.6);
/// The Pictures gallery's tiles: each at least this wide, this many to a row at most, this far apart
/// (GALLERY_ROW, GALLERY_GAP).
const GALLERY_TILE: f32 = 240.;
const GALLERY_ROW: usize = 4;
const GALLERY_GAP: f32 = 14.;
/// How long a restart's Inbox waits for its hosts to say the asks it had open, before opening those that are there.
pub(super) const RESTORE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
const FADE: f32 = 48.;

fn form_editor(text: String, window: &mut Window, cx: &mut Context<Shell>) -> Entity<InputState> {
    let editor = cx.new(|cx| InputState::new(window, cx).default_value(text));
    cx.subscribe_in(&editor, window, |_, _, event: &InputEvent, _, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    }).detach();
    editor
}

/// What's typed into the Inbox's asks: each text field and each box to write under one, by ask; switches and choices.
#[derive(Default)]
pub(super) struct InboxInputs {
    selection: InboxSelection,
    /// An older revision, and how many versions there were when it was picked.
    revisions: BTreeMap<HostItem, (usize, usize)>,
    /// Snapshot fixture: the ask is cached but its host is not currently reachable.
    pub(super) scene_host_away: bool,
    pub(super) scene_bots: bool,
    texts: BTreeMap<forms::AnswerKey, Entity<InputState>>,
    pub(super) writes: BTreeMap<HostItem, Entity<InputState>>,
    picks: BTreeMap<forms::AnswerKey, FormValue>,
    /// The ask in front, in its tab (None: the list's tab), and its place in the list then.
    pub(super) open: Option<HostItem>,
    open_at: usize,
    /// The asks opened in tabs of their own after the list's pinned one, in their order (the
    /// Inbox page's own tab bar, P614-1).
    pub(super) tabs: Vec<HostItem>,
    /// Each tab's ask as last drawn: its tab still titled, and it still shown (said to be no longer waiting), once it's
    /// gone from the list.
    drawn: BTreeMap<HostItem, AskRef>,
    /// A restart's Inbox, put back once its hosts have said their asks, and since when.
    pub(super) restoring: Option<(client_core::restart::InboxState, std::time::Instant)>,
    /// An ask opened, a tab picked or closed, or the list gone back to since the app started: a restart's Inbox then
    /// adds its tabs without taking the front from what was picked.
    touched: bool,
    /// Its page's Show thread history unfolded.
    pub(super) history: bool,
    /// Its thread's earlier versions shown whole, not as what each changed (Changes | Whole).
    pub(super) thread_whole: bool,
    /// The inbox-ask scene: the first ask opened once the asks are read (inbox-ask-titled:WORDS: the first whose title
    /// says them).
    pub(super) open_first: bool,
    pub(super) open_titled: Option<String>,
    /// An ask's page just opened: its box given the cursor as it's next drawn.
    pub(super) focus_write: bool,
    /// The search over the Inbox (what it says the view's inbox_query), made as the page's first drawn.
    search: Option<Entity<InputState>>,
    /// The Bots or Hosts filter's list open; which one was closed by a press outside it, and when (its own button's
    /// press, closing it, doesn't open it again).
    pub(super) filter_open: Option<&'static str>,
    filter_closed: Option<(&'static str, std::time::Instant)>,
    /// Each listed ask's body as tall as it lays out (measured as it's drawn): cut a few lines down when it's taller.
    body_heights: std::rc::Rc<std::cell::RefCell<BTreeMap<String, f32>>>,
    /// The asks whose Show more's been pressed: all of it shown.
    shown_whole: std::collections::BTreeSet<String>,
    /// The asks selected (Shift- or ⌘-click on a card, as the sidebar's rows), for Dismiss Selected.
    picked: std::collections::BTreeSet<HostItem>,
    registered: BTreeMap<(gpui::WindowId, String, String), usize>,
    sources: BTreeMap<String, PictureKey>,
    /// Each ask's picture's place here, and when it was last asked for (asks counts them).
    picture_paths: std::collections::HashMap<PictureKey, (std::path::PathBuf, u64)>,
    asks: u64,
    pub(super) ready: std::collections::BTreeSet<std::path::PathBuf>,
    /// Each ask's picture buttons' row as wide as it was last laid out (its units as many to a row as fit).
    grid_widths: std::rc::Rc<std::cell::RefCell<BTreeMap<String, f32>>>,
    /// The Pictures gallery's width as last laid out (its tiles a row as fit), and its pictures here in its order (what
    /// the large view steps through).
    gallery_width: std::rc::Rc<std::cell::Cell<f32>>,
    gallery_paths: Vec<String>,
    /// The ask whose Forward… list is open, and the message to go with it.
    forward_open: Option<HostItem>,
    /// Which ask's Forward… a press outside closed, and when (its own face's press, closing it, doesn't open it again).
    forward_closed: Option<(HostItem, std::time::Instant)>,
    forward_note: Option<Entity<InputState>>,
    /// The inbox-ask:attached scene: a picture and a PDF put on the opened ask's box.
    pub(super) attach_scene: bool,
    /// The inbox-ask:forward scene: the opened ask's Forward… opened once it's drawn, its first Bot lit.
    pub(super) forward_scene: bool,
    /// The proposal each ask's form was last filled from: filled once as it comes, what's typed after it kept.
    filled_from: BTreeMap<String, String>,
}

/// An ask's picture: its host, the ask, which version of it, the picture's name.
type PictureKey = (String, String, usize, String);

/// The Inbox's pictures known at a time: more than any window draws.
const PICTURES: usize = 4096;

impl InboxInputs {
    /// Where an ask's picture is kept here.
    fn picture_path(&mut self, key: PictureKey) -> std::path::PathBuf {
        self.asks += 1;
        if let Some((path, asked)) = self.picture_paths.get_mut(&key) {
            *asked = self.asks;
            return path.clone();
        }
        let path = inboxask::kept_picture(&key.0, &key.1, key.2, &key.3);
        let path = if frontend_gpui::looping_video::is_video(&path) { frontend_gpui::looping_video::looping_path(&path) } else { path };
        self.sources.insert(path.to_string_lossy().into_owned(), key.clone());
        self.picture_paths.insert(key, (path.clone(), self.asks));
        if self.picture_paths.len() > PICTURES {
            super::linked_media::trim(&mut self.picture_paths, PICTURES, |(_, asked)| *asked);
            self.sources.retain(|_, key| self.picture_paths.contains_key(key));
            self.ready.retain(|path| self.sources.contains_key(path.to_string_lossy().as_ref()));
            // (an ask whose pictures went is told of again as it's next drawn)
            self.registered.clear();
        }
        path
    }
}

#[test]
fn only_the_pictures_lately_asked_for_are_known() {
    let mut inputs = InboxInputs::default();
    let key = |n: usize| ("host".to_owned(), "ask".to_owned(), 1, format!("{n}.png"));
    let first = inputs.picture_path(key(0));
    inputs.ready.insert(first.clone());
    let second = inputs.picture_path(key(1));
    inputs.ready.insert(second.clone());
    for n in 2..PICTURES * 3 {
        inputs.picture_path(key(n));
        assert_eq!(inputs.picture_path(key(0)), first);
        assert!(inputs.picture_paths.len() <= PICTURES && inputs.sources.len() == inputs.picture_paths.len());
    }
    assert!(inputs.ready.contains(&first) && !inputs.ready.contains(&second));
    assert_eq!(inputs.sources.get(first.to_string_lossy().as_ref()), Some(&key(0)));
    assert_eq!(inputs.picture_path(key(1)), second, "asked for again, it's known again");
}

type Position = gpui::Point<gpui::Pixels>;

/// Keep both ends in content coordinates so a scroll moves the shading
/// with the cards. The editor inside each card keeps its own selection.
#[derive(Default)]
struct InboxSelection {
    scroll: gpui::ScrollHandle,
    focus: Option<gpui::FocusHandle>,
    anchor: Option<Position>,
    end: Option<Position>,
    /// What the two move by, in boxes of code scrolled sideways since.
    asides: (gpui_kit::inner_scroll::Aside, gpui_kit::inner_scroll::Aside),
    dragging: bool,
}

impl InboxSelection {
    fn clear(&mut self) {
        self.anchor = None;
        self.end = None;
        self.asides = Default::default();
        self.dragging = false;
    }

    fn select_all(&mut self) {
        self.anchor = Some(gpui::point(px(-1e7), px(-1e7)));
        self.end = Some(gpui::point(px(1e7), px(1e7)));
        self.asides = Default::default();
        self.dragging = false;
    }

    fn draw(&self, window: &Window) {
        let id = window.window_handle().window_id();
        let delta = self.scroll.offset();
        let bounds = self.scroll.bounds();
        let aside = |by: &gpui_kit::inner_scroll::Aside| gpui::point(by.moved(), px(0.));
        let points = self.anchor.zip(self.end).map(|(a, b)| (a + delta + aside(&self.asides.0), b + delta + aside(&self.asides.1)));
        gpui_kit::text::set_shared_lane(id, points.map(|_| (bounds.left(), bounds.right())));
        gpui_kit::text::set_shared_selection(id, points);
    }
}

enum PictureLabel {
    Button(String),
    Gallery(String),
}

/// The Inbox's pane, its page and an ask's card in its list, as a theme package's CSS names them.
const INBOX_PANE: Node = Node::new("box", &["baude-inside", "inbox-tabs"]);
const INBOX_PAGE: Node = Node::new("box", &["inbox-page"]);
const ASK_CARD: Node = Node::new("box", &["ask-card", "card"]);

impl Shell {
    fn inbox_text_down(&mut self, ev: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let sel = &mut self.inbox_inputs.selection;
        let pos = ev.position - sel.scroll.offset();
        let aside = gpui_kit::inner_scroll::Aside::at(window.window_handle().window_id(), ev.position);
        if ev.modifiers.shift && sel.anchor.is_some() {
            sel.end = Some(pos);
            sel.asides.1 = aside;
            if let Some(focus) = &sel.focus { window.focus(focus, cx); }
        } else {
            sel.clear();
            sel.anchor = Some(pos);
            sel.asides.0 = aside;
        }
        sel.dragging = true;
        cx.notify();
    }

    pub(super) fn inbox_select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.aside.is_some() || !self.view.inbox_open || self.view.inbox_pictures || self.inbox_inputs.open.is_some() {
            return false;
        }
        self.inbox_inputs.selection.select_all();
        if let Some(focus) = &self.inbox_inputs.selection.focus { window.focus(focus, cx); }
        cx.notify();
        true
    }

    pub(super) fn inbox_copy(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        let selection = &self.inbox_inputs.selection;
        if self.aside.is_some() || !self.view.inbox_open || self.view.inbox_pictures || self.inbox_inputs.open.is_some() || selection.end.is_none() {
            return false;
        }
        if !selection.focus.as_ref().is_some_and(|f| f.is_focused(window)) {
            return false;
        }
        let mut pieces = gpui_kit::text::shared_pieces(window.window_handle().window_id());
        pieces.sort_by_key(|p| p.0);
        let text = pieces.into_iter().map(|p| p.1).collect::<Vec<_>>().join("\n\n");
        if text.is_empty() { return false; }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }

    pub(super) fn inbox_clear_selection(&mut self) -> bool {
        let active = self.inbox_inputs.selection.end.is_some();
        self.inbox_inputs.selection.clear();
        active
    }

    pub(super) fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.view.inbox_open = true;
        self.inbox_inputs.filter_open = None;
        self.aside = None;
        cx.notify();
    }

    /// The Inbox, in the chat's place.
    pub(super) fn inbox_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = client_core::rt::now();
        let inbox = {
            let view = &self.view;
            let filters = Filters { query: &view.inbox_query, bots: &view.inbox_bots, hosts: &view.inbox_hosts };
            self.network.read(|app| inbox::inbox(app, &filters, now))
        };
        // (the ask-tints scene: one sample ask with a button in every style, in the place of what's asked)
        let inbox = if self.scene_ask_tints || self.scene_ask_proposal { sample_inbox(inbox, self.scene_ask_proposal) } else { inbox };
        if std::mem::take(&mut self.scene_ask_history) && let Some(sample) = inbox.asks.first() {
            self.inbox_inputs.revisions.insert(sample.item(), (1, 2));
        }
        let mut inbox = if self.scene_inbox_dismissed { sample_dismissed(inbox) } else { inbox };
        if self.scene_still && self.inbox_inputs.scene_host_away {
            for ask in &mut inbox.asks {
                ask.alive = false;
            }
        }
        if self.inbox_inputs.open_first {
            let titled = self.inbox_inputs.open_titled.clone();
            if let Some(first) = inbox.asks.iter().find(|a| titled.as_ref().is_none_or(|t| a.title().contains(t.as_str()))) {
                self.inbox_inputs.open_first = false;
                self.inbox_inputs.open = Some(first.item());
                if !self.inbox_inputs.tabs.contains(&first.item()) {
                    self.inbox_inputs.tabs.push(first.item());
                }
                self.inbox_inputs.focus_write = true;
                if std::mem::take(&mut self.inbox_inputs.attach_scene) {
                    self.scene_attach(&super::attachments::Tray::Ask(first.item()));
                }
            }
        }
        let page = match self.inbox_inputs.open.clone() {
            Some(item) => self.ask_page(item, &inbox, window, cx),
            None => None,
        };
        if page.is_some() || self.view.inbox_pictures {
            self.inbox_clear_selection();
            gpui_kit::text::set_shared_selection(window.window_handle().window_id(), None);
        }
        let page = match page {
            Some(page) => page,
            None => self.inbox_list(&inbox, now, window, cx),
        };
        let bar = self.inbox_tab_bar(&inbox, cx);
        // (over a theme's scene, on a pane of its glass, as the chat is)
        let glass = self.skin.look.glass.filter(|_| self.skin.scened());
        // (no scene's glass: its pane as the package's own CSS has it, .baude-inside.inbox-tabs with .inbox-page on it)
        let css = [&[FRAME, INBOX_PANE][..], &[FRAME, INBOX_PANE, INBOX_PAGE]].map(|path| self.skin.css(path));
        let pane = div().flex().flex_col().flex_1().min_h_0().w_full();
        let pane = match glass {
            Some(_) => pane,
            None => css.iter().filter(|css| !css.is_empty()).fold(pane, |pane, css| self.skin.dress(pane, css)),
        };
        pane
            .when_some(glass, |el, glass| {
                el.rounded(px(4.)).border_1().overflow_hidden()
                    .border_color(super::skin::hsla(glass.edge))
                    .bg(cx.theme().list.opacity(glass.pane))
            })
            .child(div().px(px(8.)).pt(px(6.)).child(bar))
            .child(div().flex().flex_col().flex_1().min_h_0().w_full().child(page))
            .into_any_element()
    }

    /// The Inbox page's own tab bar (open_ask): the list pinned first (✉, never closed), each
    /// opened ask a tab after it titled with its subject, as its latest version says it (retitled as it's revised).
    fn inbox_tab_bar(&mut self, inbox: &inbox::Inbox, cx: &mut Context<Self>) -> AnyElement {
        let mut looks = vec![frontend_gpui::tab_strip::TabLook {
            label: say("inbox.title", &[]),
            icon: "adwaita/mail-unread-symbolic.svg",
            tip: say("inbox.tip", &[]),
            closable: false,
        }];
        for item in self.inbox_inputs.tabs.clone() {
            // (each tab's ask kept as it's listed now, so one gone meanwhile keeps its title and is still shown)
            if let Some(found) = inbox.asks.iter().chain(&inbox.replied).find(|a| a.item() == item) {
                self.inbox_inputs.drawn.insert(item.clone(), found.clone());
            }
            let title = self.inbox_inputs.drawn.get(&item).map_or_else(|| say("inbox.title", &[]), AskRef::tab_title);
            looks.push(frontend_gpui::tab_strip::TabLook { label: title.clone(), icon: "adwaita/alarm-symbolic.svg", tip: title, closable: true });
        }
        let at = self.inbox_inputs.open.as_ref().and_then(|o| self.inbox_inputs.tabs.iter().position(|t| t == o)).map_or(0, |i| i + 1);
        let actions = frontend_gpui::tab_strip::TabActions { pick: Self::inbox_tab_pick, close: Self::inbox_tab_close, moved: Self::inbox_tab_moved, menu: None };
        frontend_gpui::tab_strip::strip(looks, at, cx.entity(), actions, cx)
    }

    fn inbox_tab_pick(&mut self, i: usize, cx: &mut Context<Self>) {
        self.inbox_inputs.touched = true;
        match i.checked_sub(1).and_then(|i| self.inbox_inputs.tabs.get(i).cloned()) {
            Some(item) => self.open_ask(item, cx),
            None => self.ask_back(cx),
        }
    }

    /// An ask's tab closed (its ×, the middle button): in front, the one after it shown, else the one before, else
    /// the list (as Adw.TabView picks); what's written in its box kept for when it's opened again.
    fn inbox_tab_close(&mut self, i: usize, cx: &mut Context<Self>) {
        self.inbox_inputs.touched = true;
        let Some(at) = i.checked_sub(1).filter(|&at| at < self.inbox_inputs.tabs.len()) else { return };
        let item = self.inbox_inputs.tabs.remove(at);
        self.inbox_inputs.drawn.remove(&item);
        if self.inbox_inputs.open.as_ref() == Some(&item) {
            let tabs = &self.inbox_inputs.tabs;
            match tabs.get(at).or_else(|| at.checked_sub(1).and_then(|b| tabs.get(b))).cloned() {
                Some(next) => self.open_ask(next, cx),
                None => self.ask_back(cx),
            }
        }
        cx.notify();
    }

    /// ⌘W with the Inbox shown: the ask in front's tab closed; false on its list.
    pub(super) fn close_inbox_tab(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.inbox_inputs.open.as_ref().and_then(|o| self.inbox_inputs.tabs.iter().position(|t| t == o)) else {
            return false;
        };
        self.inbox_tab_close(at + 1, cx);
        true
    }

    fn inbox_tab_moved(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.inbox_inputs.touched = true;
        let tabs = &mut self.inbox_inputs.tabs;
        let (Some(from), Some(to)) = (from.checked_sub(1), to.checked_sub(1)) else { return };
        if from >= tabs.len() || to >= tabs.len() {
            return;
        }
        let item = tabs.remove(from);
        tabs.insert(to, item);
        cx.notify();
    }

    /// What of the Inbox a restart keeps (BaudeInternal#372): its page shown, its asks' tabs
    /// and the one in front; None if it's neither shown nor has a tab open.
    pub(super) fn inbox_state(&self) -> Option<client_core::restart::InboxState> {
        // (restarted again before the last restart's Inbox was put back: that one kept as it is)
        if let Some((state, _)) = &self.inbox_inputs.restoring
            && !self.inbox_inputs.touched
        {
            return Some(state.clone());
        }
        let tabs = &self.inbox_inputs.tabs;
        (self.view.inbox_open || !tabs.is_empty()).then(|| client_core::restart::InboxState {
            shown: self.view.inbox_open,
            asks: tabs.clone(),
            ask: self.inbox_inputs.open.clone().filter(|o| tabs.contains(o)),
        })
    }

    /// A restart's Inbox put back (asked each second while restoring, every ask read): once every ask it had open is listed again, or its hosts
    /// have had RESTORE_WAIT to say them, the tabs of those that are still there opened in their order, the one in
    /// front shown.
    pub(super) fn put_inbox(&mut self, inbox: &inbox::Inbox, cx: &mut Context<Self>) {
        let Some((state, since)) = &self.inbox_inputs.restoring else { return };
        let there = |item: &HostItem| inbox.asks.iter().chain(&inbox.replied).any(|a| a.item() == *item);
        if !state.asks.iter().all(there) && since.elapsed() < RESTORE_WAIT {
            return;
        }
        let Some((state, _)) = self.inbox_inputs.restoring.take() else { return };
        for item in state.asks.iter().filter(|i| there(i)) {
            if !self.inbox_inputs.tabs.contains(item) {
                self.inbox_inputs.tabs.push(item.clone());
            }
        }
        // (untouched since the start: its page shown again (a well put back meanwhile may have put it away), the one
        // in front in front)
        if !self.inbox_inputs.touched {
            self.view.inbox_open |= state.shown;
            if let Some(ask) = state.ask.filter(|a| self.inbox_inputs.tabs.contains(a)) {
                self.inbox_inputs.open = Some(ask);
                self.inbox_inputs.focus_write = state.shown;
            }
        }
        cx.notify();
    }

    /// The Inbox's list: its search and filters, the asks, those answered and not yet taken, Dismissed, Warnings,
    /// Pending and Running.
    fn inbox_list(&mut self, inbox: &inbox::Inbox, now: f64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selection = &mut self.inbox_inputs.selection;
        let focus = selection.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        if std::mem::take(&mut self.scene_inbox_select) {
            selection.select_all();
        }
        selection.draw(window);
        // (as wide as the chat's column, or the window's with Settings → Full-width text on, as the chat is)
        let full = self.area.settings.full_width();
        let mut col = div().flex().flex_col().gap(px(12.)).w_full().when(!full, |c| c.max_w(px(INBOX_MAX))).px(px(24.)).py(px(16.));
        col = col.child(self.inbox_filters(window, cx));
        // (Pictures: every picture of the asks shown, by day, in the place of all that's below)
        if self.view.inbox_pictures {
            col = col.child(self.inbox_gallery(inbox, now, window, cx));
            return div().id("inbox-page").flex_1().min_h_0().w_full().overflow_y_scroll()
                .child(div().flex().justify_center().w_full().child(col))
                .into_any_element();
        }
        // (a selected ask that's gone (answered or dismissed elsewhere, stopped, or hidden by the search) no longer
        // selected: only what's shown is dismissed)
        let listed: std::collections::BTreeSet<HostItem> = inbox.asks.iter()
            .filter(|a| !a.stopped() && a.shown_revision(self.inbox_inputs.revisions.get(&a.item()).copied()) == a.ask.versions.len())
            .map(AskRef::item).collect();
        self.inbox_inputs.picked.retain(|i| listed.contains(i));
        if let Some(bar) = self.dismiss_bar(&inbox, cx) {
            col = col.child(bar);
        }
        for ask in &inbox.asks {
            col = col.child(self.ask_card(ask, false, false, window, cx));
        }
        if !inbox.replied.is_empty() {
            col = col.child(heading(say("inbox.comment_pending", &[]), &theme));
            for ask in &inbox.replied {
                col = col.child(self.ask_card(ask, false, false, window, cx));
            }
        }
        // (Dismissed, folded till it's opened (kept open or shut): the asks answered or withdrawn these two days, newest
        // first under a heading for each day, as GTK's and the left bar's days: C-581)
        if !inbox.dismissed.is_empty() {
            let open = self.view.dismissed_inbox_open;
            col = col.child(
                div()
                    .id("inbox-dismissed")
                    .pl(px(tree::HEADER_INSET))
                    .min_h(px(tree::ROW))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .child(heading(say("inbox.dismissed", &[]), &theme))
                    .child(
                        div().pt(px(8.)).child(
                            super::prefs_kit::icon(if open { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" }, 12.)
                                .text_color(theme.muted_foreground),
                        ),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view.dismissed_inbox_open = !this.view.dismissed_inbox_open;
                        let open = this.view.dismissed_inbox_open;
                        this.save_setting(|s| s.inbox_dismissed_open = Some(open));
                        cx.notify();
                    })),
            );
            if open {
                for day in &inbox.dismissed {
                    col = col.child(tree::wrap(
                        div().flex().items_center().min_h(px(tree::ROW)).pl(px(tree::PAD_H + tree::HEADER_START))
                            .text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground)
                            .child(day.label.clone()).into_any_element(),
                        Vec::new(),
                    ));
                    for ask in &day.asks {
                        col = col.child(self.ask_card(ask, false, false, window, cx));
                    }
                }
            }
        }
        if !inbox.warnings.is_empty() {
            col = col.child(self.fold_heading("warnings", say("usage_alerts.warnings", &[]), cx));
        }
        if !inbox.warnings.is_empty() && !self.folded("warnings") {
            for (i, w) in inbox.warnings.iter().enumerate() {
                // (its sign, its words (whose, how far, when it resets, how many chats are on it), Dismiss)
                let line = inbox::warning_line(&w.alert, now);
                let (host, alert) = (w.host.clone(), w.alert.clone());
                col = col.child(
                    div().flex().items_center().gap(px(8.)).pl(px(tree::PAD_H))
                        .child(super::prefs_kit::icon("adwaita/dialog-warning-symbolic.svg", 16.).text_color(theme.warning))
                        .child(
                            div().id(("warn-line", i)).flex_1().min_w_0().truncate()
                                .tooltip({ let tip = line.clone(); move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx) })
                                .child(line),
                        )
                        .child(
                            div().id(("warn-dismiss", i)).cursor_pointer().font_weight(FontWeight::BOLD)
                                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("usage_alerts.dismiss_tip", &[])).build(window, cx))
                                .child(say("code_apart.dismiss", &[]))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let alert = alert.clone();
                                    this.inbox_act(&host, move |c| async move { c.usage_alert_dismiss(&alert).await }, cx);
                                })),
                        ),
                );
            }
        }
        // (Running folded: its rows not shown, nothing of them asked)
        let peeked: &[ChatRef] = if self.folded("running") { &[] } else { &inbox.running };
        self.peek_running(peeked, cx);
        for (title, rows, pending) in [
            (say("inbox.pending_requests", &[]), &inbox.pending, true),
            (say("signal.running", &[]), &inbox.running, false),
        ] {
            if rows.is_empty() {
                continue;
            }
            let name = if pending { "pending" } else { "running" };
            col = col.child(self.fold_heading(name, title, cx));
            if self.folded(name) {
                continue;
            }
            // (a chat under the one that started it hangs from it by a line, as the sidebar's tree: no gap between
            // the rows, so the lines meet)
            // (deep only under a row of this section: one whose parent's in the other is at its top)
            let mut depths: Vec<usize> = Vec::with_capacity(rows.len());
            for r in rows.iter() {
                let most = depths.last().map_or(0, |d| d + 1);
                depths.push(r.depth.min(most));
            }
            let mut block = div().flex().flex_col();
            for (i, row) in rows.iter().enumerate() {
                block = block.child(self.chat_row(row, pending, i, &depths, cx));
            }
            col = col.child(block);
        }
        if let Some(empty) = &inbox.empty {
            col = col.child(div().w_full().pt(px(48.)).text_center().text_color(theme.muted_foreground).child(frontend_gpui::words::words("inbox-empty", empty.clone())));
        }
        div().id("inbox-page").flex_1().min_h_0().w_full().overflow_y_scroll()
            .track_focus(&focus)
            .track_scroll(&self.inbox_inputs.selection.scroll)
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                let sel = &mut this.inbox_inputs.selection;
                if !sel.dragging && !ev.modifiers.shift {
                    sel.clear();
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                let sel = &mut this.inbox_inputs.selection;
                if !sel.dragging || ev.pressed_button != Some(gpui::MouseButton::Left) { return; }
                let pos = ev.position - sel.scroll.offset();
                if let Some(start) = sel.anchor && (pos.x - start.x).abs() + (pos.y - start.y).abs() > px(3.) {
                    sel.end = Some(pos);
                    sel.asides.1 = gpui_kit::inner_scroll::Aside::at(window.window_handle().window_id(), ev.position);
                    if let Some(focus) = &sel.focus { window.focus(focus, cx); }
                    cx.notify();
                }
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.inbox_inputs.selection.dragging = false))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.inbox_inputs.selection.dragging = false))
            .child(div().flex().justify_center().w_full().child(col))
            .into_any_element()
    }

    /// An ask opened on a page of its own: a back arrow and its title over it, the ask at the width there is, its
    /// earlier versions under Show thread history. Gone from the list (answered here, on another head, by a Bot), it's
    /// still shown as last drawn, said to be no longer waiting, its buttons gone. None: never drawn, the list instead.
    fn ask_page(&mut self, item: HostItem, inbox: &inbox::Inbox, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Filters hide list rows, not their already open tabs. A missing row
        // is not proof of an answer: check the host before using a stale copy.
        let found = inbox.asks.iter().chain(&inbox.replied).find(|a| a.item() == item).cloned().or_else(|| {
            if self.view.inbox_query.is_empty() && self.view.inbox_hosts.is_empty() && self.view.inbox_bots.is_empty() {
                return None;
            }
            self.network.read(|app| inbox::open_tab(app, &item))
        });
        let (ask, gone) = match found {
            Some(ask) => {
                // (one of those answered and not yet taken: from the list's end, the nearest waiting above)
                self.inbox_inputs.open_at = inbox.asks.iter().position(|a| a.item() == item).unwrap_or(inbox.asks.len());
                self.inbox_inputs.drawn.insert(item.clone(), ask.clone());
                (ask, false)
            }
            None => match self.inbox_inputs.drawn.get(&item).cloned() {
                Some(mut ask) => {
                    ask.ask.status = InboxAskStatus::Answered;
                    (ask, true)
                }
                // (never drawn, and not there: its tab closed, the list shown)
                None => {
                    self.inbox_inputs.tabs.retain(|t| *t != item);
                    self.inbox_inputs.open = None;
                    return None;
                }
            },
        };
        let theme = cx.theme().clone();
        let full = self.area.settings.full_width();
        let shown = ask.shown_revision(self.inbox_inputs.revisions.get(&item).copied());
        let title = shown.checked_sub(1).and_then(|i| ask.ask.versions.get(i)).map(inbox::title_of).unwrap_or_default();
        // (its title over it, in its column; back to the list is the Inbox's pinned tab)
        let bar = div().flex().justify_center().w_full().pt(px(8.)).pb(px(4.))
            .child(div().w_full().when(!full, |c| c.max_w(px(INBOX_MAX))).px(px(28.)).truncate().font_weight(FontWeight::BOLD).child(title));
        let mut col = div().flex().flex_col().gap(px(14.)).w_full().when(!full, |c| c.max_w(px(INBOX_MAX))).px(px(28.)).py(px(18.));
        // (answered elsewhere while it's open: a banner across the page's top, as adw::Banner)
        let banner = gone.then(|| div().w_full().px(px(16.)).py(px(8.)).text_center().bg(theme.primary.opacity(0.18)).child(say("inbox.gone", &[])));
        // (the box you answer in at the page's foot, out of the scroll; the cursor in it as it opens)
        let waiting = !gone && shown == ask.ask.versions.len()
            && !matches!(ask.ask.status, InboxAskStatus::Answered | InboxAskStatus::Withdrawn);
        // (taken as the page is drawn, the box there or not: never left to take the cursor later)
        let focus = std::mem::take(&mut self.inbox_inputs.focus_write);
        let foot = waiting.then(|| {
            let write = self.ask_write(&ask, window, cx);
            if focus {
                write.update(cx, |s, cx| s.focus(window, cx));
            }
            div().flex().justify_center().w_full().border_t_1().border_color(theme.border.opacity(0.5))
                .child(div().w_full().when(!full, |c| c.max_w(px(INBOX_MAX))).px(px(28.)).py(px(12.)).child(self.reply_box(&write, ask.item(), !ask.ask.question.as_ref().is_some_and(Option::is_some), cx)))
        });
        col = col.child(self.ask_card(&ask, true, false, window, cx));
        // (its thread, folded at its foot: each earlier version, what it changed from the one before (as Record draws a
        // change) or the whole of it, and what was written back between them, oldest first;
        // none with no earlier version or reply)
        let versions = &ask.ask.versions;
        let comments: Vec<_> = ask.ask.comments.iter().flatten().collect();
        if versions.len() > 1 || !comments.is_empty() {
            let open = self.inbox_inputs.history;
            col = col.child(
                div().id("ask-history").flex().items_center().gap(px(6.)).cursor_pointer()
                    .child(super::view::icon(if open { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" }).text_color(theme.foreground))
                    .child(say("inbox.thread_history", &[]))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inbox_inputs.history = !this.inbox_inputs.history;
                        cx.notify();
                    })),
            );
            if open {
                col = col.child(self.ask_thread(&ask, window, cx));
            }
        }
        Some(
            div().flex().flex_col().flex_1().min_h_0().w_full()
                .child(bar)
                .children(banner)
                .child(div().id(gpui::SharedString::from(format!("ask-page-{}", ask.ask.id))).flex_1().min_h_0().w_full().overflow_y_scroll()
                    .child(div().flex().justify_center().w_full().child(col)))
                .children(foot)
                .into_any_element(),
        )
    }

    /// The list's tab in front (the asks' tabs kept).
    pub(super) fn ask_back(&mut self, cx: &mut Context<Self>) {
        self.inbox_inputs.touched = true;
        self.inbox_inputs.open = None;
        self.inbox_inputs.focus_write = false;
        self.inbox_inputs.history = false;
        self.inbox_inputs.thread_whole = false;
        cx.notify();
    }

    /// An ask answered here (a button, or words sent): its tab closed (AskPage.conclude, P625-1); in front, the next
    /// one still waiting opened in its place, as the Inbox is read now (inbox::next_open: never the one just answered,
    /// nor one answered meanwhile on another head); none, the list.
    pub(super) fn ask_answered(&mut self, item: &HostItem, cx: &mut Context<Self>) {
        // A choice can answer the ask without going through send_reply.
        if let Some(input) = self.inbox_inputs.writes.get(item).cloned() {
            self.stop_draft(&input);
        }
        // (anything left attached to its box let go of: it's answered)
        self.ask_attachments.remove(item);
        let at = self.inbox_inputs.tabs.iter().position(|t| t == item);
        if let Some(at) = at {
            self.inbox_inputs.tabs.remove(at);
            self.inbox_inputs.drawn.remove(item);
        }
        if self.inbox_inputs.open.as_ref() != Some(item) {
            cx.notify();
            return;
        }
        let fresh = {
            let view = &self.view;
            let filters = Filters { query: &view.inbox_query, bots: &view.inbox_bots, hosts: &view.inbox_hosts };
            self.network.read(|app| inbox::inbox(app, &filters, client_core::rt::now()))
        };
        match inbox::next_open(&fresh.asks, item, self.inbox_inputs.open_at) {
            Some(next) => {
                if !self.inbox_inputs.tabs.contains(&next) {
                    let at = at.unwrap_or(self.inbox_inputs.tabs.len()).min(self.inbox_inputs.tabs.len());
                    self.inbox_inputs.tabs.insert(at, next.clone());
                }
                self.inbox_inputs.open = Some(next);
                self.inbox_inputs.focus_write = true;
                self.inbox_inputs.history = false;
        self.inbox_inputs.thread_whole = false;
                cx.notify();
            }
            None => self.ask_back(cx),
        }
    }

    /// An ask as the chat shows it under the call that made it: its Inbox card (AskInChat's).
    pub(super) fn ask_in_chat(&mut self, ask: &AskRef, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ask_card(ask, false, true, window, cx)
    }

    fn history_menu(&self, ask: &AskRef, shown: usize, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::{button::{Button, ButtonVariants as _}, menu::{DropdownMenu as _, PopupMenuItem}};
        let item = ask.item();
        let total = ask.ask.versions.len();
        let now = client_core::rt::now();
        let versions: Vec<_> = ask.ask.versions.iter().enumerate().rev().map(|(i, v)| {
            let when = inbox::clock_when(v.at.as_f64().unwrap_or_default(), now);
            let label = say("inbox.version_at", &[("n", (i + 1).to_string().into()), ("when", when.into())]);
            (i + 1, label)
        }).collect();
        let owner = cx.entity().downgrade();
        Button::new(gpui::SharedString::from(format!("ask-more-{}-{}", item.host, item.id)))
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/view-more-symbolic.svg"))
            .tooltip(say("inbox.more", &[]))
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.label(say("inbox.history", &[]));
                for (n, label) in &versions {
                    let (owner, item, n) = (owner.clone(), item.clone(), *n);
                    menu = menu.item(PopupMenuItem::new(label.clone()).checked(n == shown).on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |shell, cx| {
                            if n == total {
                                shell.inbox_inputs.revisions.remove(&item);
                            } else {
                                shell.inbox_inputs.picked.remove(&item);
                                shell.inbox_inputs.revisions.insert(item.clone(), (n, total));
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            }).into_any_element()
    }

    /// An ask: its title and when, who asked, its body, its thread, its form and buttons, Dismiss, a box to write
    /// under it. full: on its own page; in the list, its title row opens it there.
    /// in_chat: in its chat, in the call's card that's its fill and edge (C-571): none of its own.
    fn ask_card(&mut self, ask: &AskRef, full: bool, in_chat: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // (in the list under a theme's skin: on one of its cards, the same for a Bot's every ask, all of it in what
        // reads on that paper)
        let by_bot = [&ask.ask.bot, &ask.ask.run].into_iter().any(|of| of.as_ref().is_some_and(Option::is_some)) && !ask.ask.session.is_empty();
        let key = if by_bot { &ask.ask.session } else { &ask.ask.id };
        let listed = !full && !in_chat;
        let Some(look) = listed.then(|| self.skin.ask_look(key)).flatten() else {
            // (no cards of the skin's: the list's own card, as the package's CSS dresses it (.inbox-page .ask-card))
            let css = self.skin.css(&[FRAME, INBOX_PANE, INBOX_PAGE, ASK_CARD]);
            let picked = self.inbox_inputs.picked.contains(&ask.item());
            if !listed || !css.has_background() {
                return self.ask_rows(ask, full, in_chat, false, window, cx);
            }
            let ring = cx.theme().primary;
            let rows = self.ask_rows(ask, full, in_chat, true, window, cx);
            let radius = css.radius.unwrap_or_default()[0];
            return self.skin.dress(super::view::column().relative().p(px(14.)), &css)
                .child(rows)
                // (over its border, which may be strips of its own along each side)
                .when(picked, |el| el.child(div().absolute().inset_0().rounded(px(radius)).border_2().border_color(ring)))
                .into_any_element();
        };
        let (skin, picked) = (self.skin.clone(), self.inbox_inputs.picked.contains(&ask.item()));
        let theme = worn::theme(cx.theme(), look.inks);
        let was = worn::put_on(&theme, cx);
        let rows = self.ask_rows(ask, full, in_chat, true, window, cx);
        worn::put_back(was, cx);
        worn::worn(theme, skin.ask_card(&look, picked, super::view::column().child(rows))).into_any_element()
    }

    /// An ask's rows (ask_card); on_paper: a theme's card is under them, so none of the list's own.
    fn ask_rows(&mut self, ask: &AskRef, full: bool, in_chat: bool, on_paper: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let title_font = on_paper.then(|| self.skin.font("title")).flatten();
        let heading = on_paper.then(|| self.skin.css(&[FRAME, INBOX_PANE, INBOX_PAGE, ASK_CARD, Node::new("label", &["heading"])]).color).flatten();
        let id = ask.ask.id.clone();
        // (its elements' ids: the chat's copy of an ask apart from the list's, both on screen at once)
        let eid = if in_chat { format!("chat-{id}") } else { id.clone() };
        let when = ask.stopped_reason().unwrap_or_else(|| inbox::clock_when(ask.ask.at.as_f64().unwrap_or(0.0), client_core::rt::now()));
        let chat = HostItem { host: ask.host.clone(), id: ask.ask.session.clone() };
        let item = ask.item();
        let number = ask.shown_revision(if in_chat { None } else { self.inbox_inputs.revisions.get(&item).copied() });
        let historic = number != ask.ask.versions.len();
        let Some(version) = number.checked_sub(1).and_then(|i| ask.ask.versions.get(i)).cloned() else {
            return div().into_any_element();
        };
        let opens = item.clone();
        // (in the list a card; on its page laid out on the page, no card frame, its title in the bar)
        let listed = !full && !in_chat;
        let picked = listed && self.inbox_inputs.picked.contains(&item);
        // (only a waiting one: an answered one whose words are yet to be taken has nothing to dismiss)
        let pickable = listed && !historic && !ask.stopped() && matches!(ask.ask.status, InboxAskStatus::Waiting);
        let mut card = div().flex().flex_col().gap(px(8.))
            .when(listed && !on_paper, |d| d.p(px(14.)).rounded(px(12.)).bg(theme.foreground.opacity(0.05)))
            // (selected: lit in the accent, as the sidebar's selected rows)
            .when(picked && !on_paper, |d| d.bg(theme.primary.opacity(0.14)).border_1().border_color(theme.primary.opacity(0.6)))
            .child(div().id(gpui::SharedString::from(format!("ask-head-{eid}"))).flex().items_center().gap(px(8.))
                .when(listed, |d| d.min_h(px(tree::ROW)).gap(px(tree::GAP)))
                .when(!full, |d| d.cursor_pointer().on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                    // (Shift- or ⌘-click (Ctrl elsewhere): selected or not, for Dismiss Selected; a click opens it)
                    let m = ev.modifiers();
                    if pickable && (m.shift || m.platform || m.control) {
                        if !this.inbox_inputs.picked.remove(&opens) {
                            this.inbox_inputs.picked.insert(opens.clone());
                        }
                        cx.notify();
                        return;
                    }
                    this.open_ask(opens.clone(), cx);
                })))
                .child(div().id(gpui::SharedString::from(format!("ask-title-{eid}"))).flex_1().min_w_0().flex().items_center().font_weight(FontWeight::BOLD).when(ask.stopped(), |d| d.text_color(theme.muted_foreground))
                    .when_some(heading.filter(|_| !ask.stopped()), |d, ink| d.text_color(super::skin::hsla(ink)))
                    // (on a theme's card, in its title font)
                    .when_some(title_font, |d, font| d.font_family(font).font_weight(FontWeight::NORMAL).text_size(theme.font_size * 1.3))
                    // (its whole title on hover, cut as it may be (AskCard.draw_title's tooltip))
                    .when(!full, |d| { let whole = inbox::title_of(&version); d.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(whole.clone()).build(window, cx)) })
                    // (one line, faded where it's cut, what's searched for shaded in it (AskCard.title_label: a FadeLabel, #471))
                    .when(!full, |d| d.child(super::fade_text::fade_text_found(inbox::title_of(&version), self.inbox_found(cx)))))
                .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(when))
                // (in its chat, waiting: Reply, answered in words from the chat's own box (BaudeInternal#499, #680))
                .when(in_chat && !ask.stopped() && matches!(ask.ask.status, InboxAskStatus::Waiting), |d| {
                    let (chat, asked) = (chat.clone(), ask.clone());
                    d.child(
                        div()
                            .id(gpui::SharedString::from(format!("ask-reply-{eid}")))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                            .child(gpui::svg().path("adwaita/mail-reply-sender-symbolic.svg").size(px(14.)).text_color(theme.foreground))
                            .child(say("inbox.reply", &[]))
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("inbox.reply_tip", &[])).build(window, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.replying = Some((chat.clone(), asked.clone()));
                                let focus = gpui::Focusable::focus_handle(this.composer.read(cx), cx);
                                window.focus(&focus, cx);
                                cx.notify();
                            })),
                    )
                }))
            // (who it's from: not in the chat that asked (AskInChat's no_sender, #397, P686-1))
            .when(!in_chat, |d| {
                // Look up the current stamp on every refresh. A reconnect can
                // supply a picture without changing the ask's version.
                let face = ask.bot_face.as_ref().map(|(name, stamp)| {
                    let picture = stamp.as_ref().and_then(|stamp| {
                        self.bot_pictures.get(&(chat.host.clone(), chat.id.clone(), stamp.clone())).cloned()
                    });
                    frontend_gpui::faces::bot_face(name, picture, FACE)
                }).or_else(|| {
                    let name = ask.ask.bot.as_ref()?.as_deref()?;
                    Some(frontend_gpui::faces::bot_face(name, None, FACE))
                });
                let line = div().id(gpui::SharedString::from(format!("from-{eid}")))
                    .flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme.muted_foreground)
                    .children(face)
                    .child(div().min_w_0().truncate().child(ask.from_line()))
                    .when(!ask.alive, |line| line.child(
                        div().id(gpui::SharedString::from(format!("ask-offline-{eid}"))).flex_shrink_0()
                            .child(super::view::tinted("baude/baude-no-connection-symbolic.svg", theme.muted_foreground))
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("sidebar.no_connection", &[])).build(window, cx))
                    ))
                    .when(!chat.id.is_empty(), |line| line.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                        this.open_chat(chat.clone(), window, cx)
                    })));
                d.child(div().flex().items_center().gap(px(6.)).w_full()
                    .child(line.min_w_0()).child(div().flex_1())
                    .when(historic, |d| d.child(say("inbox.version_at", &[("n", number.to_string().into()),
                        ("when", inbox::clock_when(version.at.as_f64().unwrap_or_default(), client_core::rt::now()).into())])))
                    .child(self.history_menu(ask, number, cx)))
            });
        // (its pictures drawn where they stand, fetched from its host by name and kept;
        // their alt text till they're here)

        let host = ask.host.clone();
        // (cut in the list, with pictures, Show more not pressed: its text without them, then a taste of them in a row
        // by its Show more; its picture buttons plain, numbered)
        // (cut in the list, and in its chat as the list has it (AskInChat.cut_card, P662-1), but for its model's own
        // questions, whole there, their form and buttons in sight; in its chat measured and opened apart from the list's)
        let cutting = listed || (in_chat && !ask.ask.question.as_ref().is_some_and(Option::is_some));
        let cut_key = format!("{eid}-{number}");
        let previews = if cutting { inboxask::previewed(&version) } else { Vec::new() };
        let tasting = !previews.is_empty() && !self.inbox_inputs.shown_whole.contains(&cut_key);
        let text = inboxask::body(ask, &version, cutting);
        let text = if tasting { inboxask::without_pictures(&text, &version) } else { text };
        let weak = cx.entity().downgrade();
        let (body, _) = inboxask::with_kept_pictures(&text, &version, |name| {
            let path = self.register_picture(&host, &id, number, name);
            if self.inbox_inputs.ready.contains(&path) {
                return Some(path);
            }
            let (weak, host, id, name) = (weak.clone(), host.clone(), id.clone(), name.to_owned());
            let failed = self.picture_failed(&host, &id, number, &name);
            gpui_kit::text::pending_picture(path.clone(), move |cx| {
                let (weak, host, id, name) = (weak.clone(), host.clone(), id.clone(), name.clone());
                if !failed {
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| this.fetch_ask_picture(&host, &id, number, name, cx));
                    });
                }
            }, cx);
            Some(path)
        });
        // Register every address, including those behind +N. Navigation fetches only its neighbours.
        let registration = (window.window_handle().window_id(), host.clone(), id.clone());
        if self.inbox_inputs.registered.get(&registration) != Some(&number) {
            let kept = version.pictures.iter().map(|p| self.register_picture(&host, &id, number, &p.name)
                .to_string_lossy().into_owned()).collect();
            ask_pictures(window, cx.entity().downgrade(), &format!("{host}\u{0}{id}"), kept);
            self.inbox_inputs.registered.insert(registration, number);
        }
        let body_view = gpui_kit::text::TextView::markdown(gpui::SharedString::from(format!("ask-body-{eid}-{number}")), body, window, cx);
        if cutting {
            // (in the list: a long body cut a few lines down, fading, with Show more (BaudeInternal#682);
            // cut only when that hides some of it, as measured laid out)
            let tall = self.inbox_inputs.body_heights.borrow().get(&cut_key).copied().unwrap_or(0.);
            let long = tall > CUT + 1.;
            let whole = self.inbox_inputs.shown_whole.contains(&cut_key);
            let cut = long && !whole;
            let body_view = if listed {
                body_view.select_across_scroll(px(if cut { CUT } else { 1e7 }))
            } else { body_view };
            // (faded into the card it's on: the list's, or in its chat the call's (tool_cards' plain card, on the chat's well))
            let card_bg = if in_chat { theme.list.blend(theme.foreground.opacity(0.08)) } else if on_paper { theme.background } else { theme.background.blend(theme.foreground.opacity(0.05)) };
            let (heights, key, opens) = (std::rc::Rc::clone(&self.inbox_inputs.body_heights), cut_key.clone(), item.clone());
            card = card.child(
                div()
                    .on_children_prepainted(move |bounds, window, _| {
                        if let Some(b) = bounds.first() {
                            let h = f32::from(b.size.height);
                            let mut known = heights.borrow_mut();
                            if known.get(&key).is_none_or(|was| (was - h).abs() > 0.5) {
                                known.insert(key.clone(), h);
                                // (drawn again after this frame: a refresh asked for while it's drawn does nothing)
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        }
                    })
                    .id(gpui::SharedString::from(format!("ask-cut-{eid}")))
                    .when(listed, |d| d.on_mouse_down(gpui::MouseButton::Left, cx.listener(Self::inbox_text_down)))
                    .relative()
                    .w_full()
                    // Even the first measuring frame must clip pending picture probes.
                    // The child is measured in full, and short bodies keep their own height.
                    .when(!whole, |d| d.max_h(px(CUT)).overflow_hidden())
                    // (a click on it opens it on a page of its own, as its title does (BaudeInternal#675): not a drag
                    // selecting its words, nor a link's own click)
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                        if listed && this.inbox_inputs.selection.end.is_some() { return; }
                        if let gpui::ClickEvent::Mouse(m) = ev {
                            let moved = m.up.position - m.down.position;
                            if f32::from(moved.x).abs() > 4. || f32::from(moved.y).abs() > 4. || m.down.modifiers.modified() {
                                return;
                            }
                        }
                        this.open_ask(opens.clone(), cx);
                    }))
                    .child(div().w_full().child(body_view))
                    .when(cut, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(FADE))
                                .bg(gpui::linear_gradient(
                                    180.,
                                    gpui::linear_color_stop(card_bg.opacity(0.), 0.),
                                    gpui::linear_color_stop(card_bg, 1.),
                                )),
                        )
                    }),
            );
            if long || !previews.is_empty() {
                let key = cut_key.clone();
                let show = div()
                        .id(gpui::SharedString::from(format!("ask-more-{eid}")))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.muted_foreground)
                        .hover(|s| s.text_color(theme.foreground))
                        .child(say(if whole { "inbox.show_less" } else { "git.show_more" }, &[]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.inbox_inputs.shown_whole.remove(&key) {
                                this.inbox_inputs.shown_whole.insert(key.clone());
                            }
                            cx.notify();
                        }));
                card = card.child(if tasting {
                    self.ask_previews(ask, &previews, number, cx).child(div().flex_none().child(show)).into_any_element()
                } else {
                    show.into_any_element()
                });
            }
        } else {
            card = card.child(body_view);
        }
        if historic {
            return card.into_any_element();
        }
        // (its thread since: what you wrote back, as bubbles on your side; the asker's follow-ups (reply_ask), its name
        // over its words)
        // (Queued and Send now for the latest version's own, as the web's comments_now)
        let now_ids: Vec<String> = inboxask::comments_now(ask).into_iter().map(|c| c.id).collect();
        // (what you wrote to this version: the rest's in its thread)
        for (k, comment) in ask.ask.comments.iter().flatten().enumerate().filter(|(_, c)| now_ids.contains(&c.id)) {
            let words = gpui_kit::text::TextView::markdown(gpui::SharedString::from(format!("ask-c-{id}-{k}")), comment.text.clone(), window, cx);
            let words = if listed {
                div().on_mouse_down(gpui::MouseButton::Left, cx.listener(Self::inbox_text_down))
                    .child(words.select_across_scroll(px(1e7))).into_any_element()
            } else { words.into_any_element() };
            // (yours its asker's not taken in yet: Queued, and Send now to give it to them at once)
            let queued = (comment.by.is_none() && comment.pending && now_ids.contains(&comment.id)).then(|| {
                let (host, ask_id, comment_id) = (ask.host.clone(), id.clone(), comment.id.clone());
                div().flex().justify_end().items_center().gap(px(8.)).w_full()
                    .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(say("inbox.comment_pending", &[])))
                    .child(div().id(gpui::SharedString::from(format!("send-now-{id}-{k}"))).cursor_pointer()
                        .px(px(10.)).py(px(4.)).rounded(px(6.)).font_weight(FontWeight::BOLD)
                        .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                        .child(say("inbox.send_comment_now", &[]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let (a, c) = (ask_id.clone(), comment_id.clone());
                            this.inbox_act(&host, move |client| async move { client.inbox_send_now(&a, &c).await }, cx);
                        })))
            });
            card = card.child(match comment.by.as_ref() {
                None => div().flex().flex_col().gap(px(4.)).w_full().child(div().flex().justify_end().w_full().child(
                    div().max_w(gpui::relative(0.86)).rounded(px(12.)).bg(theme.primary.opacity(0.15)).px(px(12.)).py(px(8.)).child(words),
                )).children(queued),
                Some(by) => div().flex().flex_col().gap(px(2.))
                    .child(div().font_weight(FontWeight::BOLD).child(by.clone()))
                    .child(words),
            });
        }
        // (what you wrote that its host hasn't confirmed it has: still to be sent again, not out of sight)
        for (words, files, why) in self.unanswered_replies(&HostItem { host: ask.host.clone(), id: id.clone() }) {
            card = card.child(div().flex().flex_col().gap(px(4.)).w_full()
                .child(div().flex().justify_end().w_full().child(
                    div().max_w(gpui::relative(0.86)).rounded(px(12.)).bg(theme.primary.opacity(0.15)).px(px(12.)).py(px(8.)).child(words),
                ))
                .children(super::outgoing::going_under(&files, Some(&why), &cx.weak_entity(), cx)));
        }
        if matches!(ask.ask.status, InboxAskStatus::Answered | InboxAskStatus::Withdrawn) {
            // (done: how, when nothing was said to it (AskCard.done_summary): Withdrawn, Dismissed, or Dismissed without
            // telling; what was pressed (or written, if the thread doesn't hold it) as your bubble: C-581, as GTK's)
            let answer = ask.ask.answer.clone().flatten();
            let said = answer.as_ref().is_some_and(|a| {
                a.button.as_i64().is_some_and(|b| b >= 0) || a.text.as_ref().and_then(|t| t.as_deref()).is_some_and(|t| !t.is_empty())
            });
            let done = match ask.ask.status {
                InboxAskStatus::Withdrawn => Some("inbox.withdrawn"),
                InboxAskStatus::Answered if !said || answer.as_ref().and_then(|a| a.dismissed.flatten()).unwrap_or(false) => Some(
                    if answer.as_ref().and_then(|a| a.quiet.flatten()).unwrap_or(false) { "inbox.dismissed_quietly" } else { "inbox.dismissed" },
                ),
                _ => None,
            };
            if let Some(key) = done {
                card = card.child(div().text_color(theme.muted_foreground).child(say(key, &[])));
            } else if let Some(answer) = answer.filter(|_| ask.ask.status == InboxAskStatus::Answered) {
                let words = answer.text.clone().flatten().filter(|t| !t.is_empty()).unwrap_or_else(|| answer.label.clone());
                // (yours on the card (to its latest version): the answer's there already)
                let in_thread = ask.ask.comments.iter().flatten().any(|c| c.by.is_none() && now_ids.contains(&c.id));
                if !words.is_empty() && !in_thread {
                    card = card.child(div().flex().justify_end().w_full().child(
                        div().max_w(gpui::relative(0.86)).rounded(px(12.)).bg(theme.primary.opacity(0.15)).px(px(12.)).py(px(8.)).child(words),
                    ));
                }
            }
            return card.into_any_element();
        }
        let fields: Vec<Field> = version.form.iter().map(Field::from_wire).collect();
        let start = forms::form_start(&fields);
        // (a model's answer here to confirm: the form filled as it would fill it, once)
        if let Some(p) = inboxask::proposal(ask).filter(|p| p.status == InboxProposalStatus::Ready) {
            let from = format!("{}\u{0}{:?}\u{0}{:?}", p.model, p.button, p.values);
            if self.inbox_inputs.filled_from.get(&id) != Some(&from) {
                self.inbox_inputs.filled_from.insert(id.clone(), from);
                for (i, value) in inboxask::proposed_values(&fields, p).into_iter().enumerate() {
                    match value {
                        Some(FormValue::Text(text)) => {
                            let input = self.inbox_inputs.texts.entry(forms::AnswerKey::new(&item, &fields[i]))
                                .or_insert_with(|| form_editor(String::new(), window, cx))
                                .clone();
                            input.update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                        Some(value) => {
                            self.inbox_inputs.picks.insert(forms::AnswerKey::new(&item, &fields[i]), value);
                        }
                        None => {}
                    }
                }
            }
        }
        for (i, field) in fields.iter().enumerate() {
            let key = forms::AnswerKey::new(&item, field);
            let input = match &start[i] {
                FormValue::Text(text) => Some(self.inbox_inputs.texts.entry(key.clone()).or_insert_with(|| {
                    form_editor(text.clone(), window, cx)
                }).clone()),
                _ => None,
            };
            let now = if let Some(editor) = &input {
                FormValue::Text(editor.read(cx).value().to_string())
            } else {
                self.inbox_inputs.picks.get(&key).unwrap_or(&start[i]).clone()
            };
            card = card.child(super::task_field::field_row(
                format!("ask-{id}-{i}"), field, &now, input.as_ref(), cx,
                move |this, value| { this.inbox_inputs.picks.insert(key.clone(), value); },
            ));
        }
        if let Some((head, why)) = inboxask::proposal_said(ask) {
            let status = inboxask::proposal(ask).map(|p| p.status);
            // (the model's own icon before its name, which these lines begin with, beside the first line of a long one. A
            // Bot's own answer has the Bot's name as both: no model's)
            let head = div().flex().gap(px(6.))
                .children(inboxask::proposal(ask).filter(|p| p.model != p.name).and_then(|p| frontend_gpui::model_palette::icon(&p.model, &p.name, 16.)).map(|i| i.mt(px(2.)).text_color(theme.foreground)))
                .child(div().min_w_0().child(head));
            let mut said = div().flex().items_center().gap(px(10.)).px(px(12.)).py(px(8.)).rounded(px(10.)).bg(theme.primary.opacity(0.1));
            if status == Some(InboxProposalStatus::Answering) {
                said = said
                    .child(gpui_kit::Sizable::small(gpui_kit::spinner::Spinner::new()).color(theme.muted_foreground))
                    .child(div().flex_1().child(head));
            } else {
                let (host, id6) = (ask.host.clone(), id.clone());
                said = said.items_start()
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                        .child(div().when(status == Some(InboxProposalStatus::Ready), |d| d.font_weight(FontWeight::BOLD)).child(head))
                        .children(why))
                    // (put away: the ask sent to nobody, answered by the person as it was)
                    .child(div().id(gpui::SharedString::from(format!("proposal-off-{id}"))).flex_shrink_0().cursor_pointer()
                        // (the size of the ask's own Dismiss, below)
                        .px(px(14.)).py(px(6.)).rounded(px(8.)).font_weight(FontWeight::BOLD)
                        .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                        .child(say("code_apart.dismiss", &[]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = id6.clone();
                            this.inbox_act(&host, move |c| async move { c.inbox_route_off(&id).await }, cx);
                        })));
            }
            card = card.child(said);
        }
        let valid = self.ask_values(&item, &fields, cx).is_some();
        let suggested = inboxask::proposed_button(ask);
        let n = version.n.as_ref().and_then(|n| n.as_i64());
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        // (picture buttons, large, a few to a row over the rest (picture_button: P568-1); while
        // the ask's tasting, each a plain button with its picture's number, as its preview has it)
        let mut units: Vec<AnyElement> = Vec::new();
        let numbers = inboxask::numbered(&version);
        let unit_w = {
            let wide = self.inbox_inputs.grid_widths.borrow().get(&id).copied().unwrap_or(0.);
            let per_row = (((wide + PICTURE_GAP) / (PICTURE_BUTTON + PICTURE_GAP)).floor() as usize).clamp(1, PICTURE_ROW);
            ((wide - PICTURE_GAP * (per_row - 1) as f32) / per_row as f32).max(120.)
        };
        for (i, b) in version.buttons.iter().enumerate() {
            let pictured = b.picture.clone().flatten();
            let primary = matches!(b.style, Some(InboxButtonStyle::Primary));
            // (one of the accent palette's: its colour (accent.*), white words on it, dark on yellow; as GTK's ask-tint)
            let tint = b
                .style
                .filter(|s| !matches!(s, InboxButtonStyle::Primary | InboxButtonStyle::Secondary))
                .and_then(|s| serde_json::to_value(s).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
                .and_then(|name| {
                    let words = if name == "yellow" { gpui::black().opacity(0.8) } else { gpui::white() };
                    frontend_gpui::theme::token(&format!("accent.{name}"), cx).map(|bg| (bg, words))
                });
            let (host, id2, fields2) = (ask.host.clone(), id.clone(), fields.clone());
            // (the one a model's answer would press: ringed in the accent colour, as GTK's ask-suggested)
            let ringed = suggested == Some(i);
            let in_grid = pictured.is_some() && !tasting;
            let badge = pictured.as_ref().filter(|_| tasting).and_then(|name| numbers.iter().rfind(|(n, _)| n == name)).map(|(_, k)| number_badge(*k, &theme));
            let press = div().id(gpui::SharedString::from(format!("press-{id}-{i}"))).cursor_pointer()
                .rounded(px(8.)).font_weight(FontWeight::BOLD)
                .map(|d| if ringed {
                    d.px(px(12.)).py(px(4.)).border_2().border_color(theme.primary.opacity(0.8))
                } else {
                    d.px(px(14.)).py(px(6.))
                })
                .map(|d| match tint {
                    Some((bg, words)) => d
                        .bg(bg)
                        .text_color(words)
                        // (lighter under the pointer, darker pressed: as GTK's image(alpha(currentColor, .1)) and black .12)
                        .hover(move |s| s.bg(bg.blend(words.opacity(0.1))))
                        .active(move |s| s.bg(bg.blend(gpui::black().opacity(0.12)))),
                    None => d
                        .bg(if primary { theme.primary } else { theme.foreground.opacity(0.1) })
                        .when(primary, |d| d.text_color(theme.primary_foreground)),
                })
                .when(in_grid, |d| d.w_full().flex().justify_center().text_center())
                .when_some(badge, |d, badge| d.flex().items_center().gap(px(8.)).child(badge))
                .child(b.label.clone())
                .when(!valid, |el| el.opacity(0.5).cursor_default())
                .on_click({
                    let item = item.clone();
                    cx.listener(move |this, _, _, cx| {
                        let Some(values) = this.ask_values(&item, &fields2, cx) else { return };
                        let id = id2.clone();
                        this.inbox_act_then(&host, move |c| async move { c.inbox_press(&id, i, values, n).await }, Some(item.clone()), cx);
                    })
                });
            match pictured.filter(|_| in_grid) {
                Some(name) => units.push(self.picture_unit(ask, &version, number, &name, &b.label, unit_w, press.into_any_element(), cx)),
                None => buttons = buttons.child(press),
            }
        }
        let (host, id3) = (ask.host.clone(), id.clone());
        // (stopped: nothing to dismiss, Remove alone, as the web's)
        if !ask.stopped() {
        buttons = buttons.child(div().id(gpui::SharedString::from(format!("dismiss-{id}"))).cursor_pointer()
            .px(px(14.)).py(px(6.)).font_weight(FontWeight::BOLD).child(say("code_apart.dismiss", &[]))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("inbox.dismiss_tip", &[])).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = id3.clone();
                this.inbox_act(&host, move |c| async move { c.inbox_dismiss(&id, false).await }, cx);
            })));
        // (Dismiss's other half: without its asker told (Dismiss quietly))
        {
            use gpui_kit::{button::{Button, ButtonVariants as _}, menu::{DropdownMenu as _, PopupMenuItem}};
            let (host, id4, me) = (ask.host.clone(), id.clone(), cx.entity().downgrade());
            buttons = buttons.child(
                Button::new(gpui::SharedString::from(format!("dismiss-more-{id}")))
                    .ghost()
                    .icon(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg"))
                    .dropdown_menu(move |menu, _, _| {
                        let (host, id4, me) = (host.clone(), id4.clone(), me.clone());
                        menu.item(PopupMenuItem::new(say("inbox.dismiss_quietly", &[])).on_click(move |_, _, cx| {
                            let (host, id) = (host.clone(), id4.clone());
                            let _ = me.update(cx, |this, cx| this.inbox_act(&host, move |c| async move { c.inbox_dismiss(&id, true).await }, cx));
                        }))
                    }),
            );
        }
        buttons = buttons.child(self.forward_button(ask, window, cx));
        }
        // (stopped (its task or chat gone): Remove takes it off)
        if ask.stopped() {
            let (host, id5) = (ask.host.clone(), id.clone());
            buttons = buttons.child(div().id(gpui::SharedString::from(format!("remove-{id}"))).cursor_pointer()
                .px(px(14.)).py(px(6.)).font_weight(FontWeight::BOLD).child(say("common.remove", &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id5.clone();
                    this.inbox_act(&host, move |c| async move { c.inbox_remove(&id).await }, cx);
                })));
        }
        if !units.is_empty() {
            // (as wide as it's laid out, measured as it's drawn: its units as many to a row as fit)
            let (widths, key) = (std::rc::Rc::clone(&self.inbox_inputs.grid_widths), id.clone());
            card = card.child(
                div().w_full()
                    .on_children_prepainted(move |bounds, window, _| {
                        if let Some(b) = bounds.first() {
                            let w = f32::from(b.size.width);
                            let mut known = widths.borrow_mut();
                            if known.get(&key).is_none_or(|was| (was - w).abs() > 0.5) {
                                known.insert(key.clone(), w);
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        }
                    })
                    .child(div().w_full().flex().flex_wrap().gap(px(PICTURE_GAP)).children(units)),
            );
        }
        card = card.child(buttons);
        // (words written under it, answering it; on its page pinned at the page's foot instead: ask_page)
        if full {
            return card.into_any_element();
        }
        let write = self.ask_write(ask, window, cx);
        card.child(self.reply_box(&write, ask.item(), !ask.ask.question.as_ref().is_some_and(Option::is_some), cx)).into_any_element()
    }

    /// Over the asks: how many are selected, and Dismiss Selected (or, none selected, Dismiss All: every ask shown
    /// that can be), with its other half, without their askers told (BaudeInternal#665). None: nothing to dismiss.
    fn dismiss_bar(&mut self, inbox: &inbox::Inbox, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let picked: Vec<HostItem> = self.inbox_inputs.picked.iter().cloned().collect();
        let all: Vec<HostItem> = inbox.asks.iter()
            .filter(|a| !a.stopped() && a.shown_revision(self.inbox_inputs.revisions.get(&a.item()).copied()) == a.ask.versions.len())
            .map(AskRef::item).collect();
        let (asks, label, tip) = if picked.is_empty() {
            (all, say("inbox.dismiss_all", &[]), format!("{}. {}", say("inbox.dismiss_all_tip", &[]), say("inbox.pick_tip", &[])))
        } else {
            (picked.clone(), say("inbox.dismiss_picked", &[]), say("inbox.dismiss_tip", &[]))
        };
        // (one ask alone: its own card's Dismiss says it)
        if asks.len() < 2 && picked.is_empty() {
            return None;
        }
        use gpui_kit::{button::{Button, ButtonVariants as _}, menu::{DropdownMenu as _, PopupMenuItem}};
        let me = cx.entity().downgrade();
        let quietly = asks.clone();
        let tip: gpui::SharedString = tip.into();
        let go = asks.clone();
        Some(div().flex().items_center().gap(px(6.)).w_full()
            .child(div().flex_1().text_size(px(12.)).text_color(theme.muted_foreground)
                .children((!picked.is_empty()).then(|| say("inbox.picked_count", &[("n", (picked.len() as i64).into())]))))
            .child(div().id("inbox-dismiss-many").cursor_pointer()
                .px(px(12.)).py(px(4.)).rounded(px(8.)).font_weight(FontWeight::BOLD)
                .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                .child(label)
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.ask_dismiss_many(go.clone(), false, cx))))
            .child(Button::new("inbox-dismiss-many-more")
                .ghost()
                .icon(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg"))
                .dropdown_menu(move |menu, _, _| {
                    let (me, asks) = (me.clone(), quietly.clone());
                    menu.item(PopupMenuItem::new(say("inbox.dismiss_quietly", &[])).on_click(move |_, _, cx| {
                        let asks = asks.clone();
                        let _ = me.update(cx, |this, cx| this.ask_dismiss_many(asks, true, cx));
                    }))
                }))
            .into_any_element())
    }

    /// Several asks to dismiss: asked first (each asker's told, or not); one alone dismissed at once.
    fn ask_dismiss_many(&mut self, asks: Vec<HostItem>, quiet: bool, cx: &mut Context<Self>) {
        if asks.len() < 2 {
            return self.dismiss_many(asks, quiet, cx);
        }
        let body = say(if quiet { "inbox.dismiss_all_quietly_body" } else { "inbox.dismiss_all_body" }, &[]);
        self.area.overlays.push(super::area::Overlay::Alert {
            id: "inbox-dismiss-many",
            heading: say("inbox.dismiss_all_heading", &[("n", (asks.len() as i64).into())]),
            body: Some(body),
            choices: vec![
                super::area::Choice::plain("cancel", say("common.cancel", &[])),
                super::area::Choice::destructive("dismiss", say(if quiet { "inbox.dismiss_quietly" } else { "code_apart.dismiss" }, &[])),
            ],
            action: super::area::AlertAction::DismissMany { asks, quiet },
        });
        cx.notify();
    }

    /// The asks dismissed, every host's at once (inbox::dismiss_many); those that couldn't be said in a toast.
    pub(super) fn dismiss_many(&mut self, asks: Vec<HostItem>, quiet: bool, cx: &mut Context<Self>) {
        for a in &asks {
            self.inbox_inputs.picked.remove(a);
        }
        cx.notify();
        let network = self.network.clone();
        let task = self.runtime.spawn(async move { inbox::dismiss_many(&network, &asks, quiet).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Err((n, why))) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.toast(say("inbox.dismiss_many_failed", &[("n", (n as i64).into()), ("why", why.into())]), cx)
                });
            }
        })
        .detach();
    }

    /// Forward… (BaudeInternal#436): every Bot in the mesh, by name with its host after
    /// it, narrowed as it's searched; a message to go with it; a Bot clicked (or the first one left, Forward) is sent
    /// the ask.
    fn forward_button(&mut self, ask: &AskRef, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = ask.item();
        let id = ask.ask.id.clone();
        // (the scene's: once there are Bots to pick, on the ask opened; the first is lit)
        if self.inbox_inputs.forward_scene && self.inbox_inputs.open.as_ref() == Some(&item)
            && !self.network.read(inboxask::forward_bots).is_empty()
        {
            self.inbox_inputs.forward_scene = false;
            self.inbox_inputs.forward_open = Some(item.clone());
            self.list_opened(&say("inbox.search_bots", &[]), window, cx);
        }
        let open = self.inbox_inputs.forward_open.as_ref() == Some(&item);
        let face = div().id(gpui::SharedString::from(format!("forward-{id}"))).cursor_pointer()
            .flex().items_center().gap(px(4.)).px(px(14.)).py(px(6.)).rounded(px(8.)).font_weight(FontWeight::BOLD)
            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
            .child(say("inbox.forward_menu", &[]))
            .child(gpui::svg().path("adwaita/pan-down-symbolic.svg").size(px(14.)).text_color(theme.foreground))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("inbox.forward_tip", &[])).build(window, cx))
            .opens_on_press(open, {
                let item = item.clone();
                cx.listener(move |this, _, window, cx| {
                    let just_closed = this.inbox_inputs.forward_closed.take()
                        .is_some_and(|(i, at)| i == item && at.elapsed() < std::time::Duration::from_millis(250));
                    if this.inbox_inputs.forward_open.as_ref() == Some(&item) {
                        this.inbox_inputs.forward_open = None;
                        this.host_list_closed(window, cx);
                    } else if !just_closed {
                        this.menu = None;
                        this.inbox_inputs.filter_open = None;
                        this.inbox_inputs.forward_open = Some(item.clone());
                        if let Some(note) = &this.inbox_inputs.forward_note {
                            note.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        this.list_opened(&say("inbox.search_bots", &[]), window, cx);
                    }
                    cx.notify();
                })
            });
        let list = open.then(|| {
            let note = self.inbox_inputs.forward_note.get_or_insert_with(|| {
                cx.new(|cx| InputState::new(window, cx).placeholder(say("inbox.forward_note_hint", &[])))
            }).clone();
            use frontend_gpui::pick_list::{PickList, PickRow};
            // (a click lights a Bot, its message typed before it's sent; Enter or a double click sends)
            let bots = self.network.read(inboxask::forward_bots);
            let rows: Vec<PickRow> = bots.iter().map(|bot| {
                let face = bot.picture.clone().and_then(|stamp| self.bot_pictures.get(&(bot.host.clone(), bot.session.clone(), stamp)).cloned());
                PickRow {
                    words: bot.words(),
                    mark: Some(frontend_gpui::faces::bot_face(&bot.name, face, 24.).into_any_element()),
                    tail: Some(bot.host_label.clone().into()),
                    ..PickRow::new(bot.key(), bot.name.clone())
                }
            }).collect();
            let shell = cx.entity().downgrade();
            let forward = {
                let (shell, host, ask_id) = (shell.clone(), ask.host.clone(), id.clone());
                std::rc::Rc::new(move |key: &str, window: &mut Window, cx: &mut gpui::App| {
                    let Some(bot) = bots.iter().find(|b| b.key() == key).cloned() else { return };
                    let _ = shell.update(cx, |this, cx| this.forward_ask(&host, &ask_id, bot, window, cx));
                })
            };
            let ink = frontend_gpui::model_palette::Ink { fg: theme.foreground, dim: theme.muted_foreground };
            let list = PickList::new(format!("forward-{id}-bots"), &self.host_search, rows, ink, say("find.no_matches", &[]), {
                let forward = forward.clone();
                move |key, window, cx| forward(key, window, cx)
            })
            .max(320.)
            .on_close(move |window, cx| {
                let _ = shell.update(cx, |this, cx| {
                    this.inbox_inputs.forward_open = None;
                    this.host_list_closed(window, cx);
                    cx.notify();
                });
            })
            .foot({
                let (theme, go) = (theme.clone(), gpui::SharedString::from(format!("forward-go-{id}")));
                move |lit, _, _| {
                    let button = div().id(go).px(px(14.)).py(px(6.)).rounded(px(8.)).font_weight(FontWeight::BOLD)
                        .map(|d| match lit.map(str::to_owned) {
                            Some(key) => d.cursor_pointer().bg(theme.primary).text_color(theme.primary_foreground)
                                .on_click(move |_, window, cx| forward(&key, window, cx)),
                            None => d.bg(theme.foreground.opacity(0.06)).text_color(theme.muted_foreground),
                        })
                        .child(say("browser.forward", &[]));
                    div().flex().flex_col().gap(px(8.)).pt(px(4.))
                        .child(Input::new(&note))
                        .child(div().flex().justify_end().child(button))
                        .into_any_element()
                }
            });
            gpui::deferred(
                gpui_kit::anchored().snap_to_window_with_margin(px(8.)).child(
                    div()
                        // (a press outside it, or Esc, closes it)
                        .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                            if let Some(item) = this.inbox_inputs.forward_open.take() {
                                this.inbox_inputs.forward_closed = Some((item, std::time::Instant::now()));
                                this.host_list_closed(window, cx);
                                cx.notify();
                            }
                        }))
                        // (drawn after the card it hangs from, which has taken its colours off by then)
                        .child(worn::worn(
                            cx.theme().clone(),
                            frontend_gpui::host_list::dropdown("forward", div().text_size(px(13.)).child(list), super::prefs_kit::Look::of(cx), 320.),
                        )),
                ),
            )
            .with_priority(2)
        });
        div().relative().child(face).children(list).into_any_element()
    }

    /// The ask sent to a Bot with the message typed (inbox_forward): one on another host told by this app, through
    /// that host's connection; said if it couldn't be.
    fn forward_ask(&mut self, host: &str, ask: &str, bot: inboxask::ForwardBot, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.inbox_inputs.forward_note.as_ref().map(|n| n.read(cx).value().to_string()).unwrap_or_default();
        self.inbox_inputs.forward_open = None;
        self.host_list_closed(window, cx);
        cx.notify();
        let client = self.network.client(host);
        let elsewhere = bot.host != host;
        let to = elsewhere.then(|| self.network.client(&bot.host)).flatten();
        let ask = ask.to_owned();
        let (name, label) = (bot.name.clone(), bot.host_label.clone());
        let task = self.runtime.spawn(async move {
            match (client, elsewhere && to.is_none()) {
                (Some(c), false) => c.inbox_forward(&ask, &bot, &note, to.as_ref()).await.map_err(|e| e.to_string()),
                _ => Err(say("sidebar.no_connection", &[])),
            }
        });
        cx.spawn(async move |weak, cx| {
            if let Err(why) = task.await.unwrap_or_else(|e| Err(e.to_string())) {
                let _ = weak.update(cx, |this, cx| {
                    this.toast(say("inbox.forward_failed", &[("bot", name.into()), ("host", label.into()), ("why", why.into())]), cx)
                });
            }
        })
        .detach();
    }

    /// Over the chat's box while what's written there answers one of its asks: the reply sign and
    /// the ask's subject, quiet, as Discord's and Slack's say what's replied to; × and what's sent goes to the chat again.
    pub(super) fn reply_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (chat, ask) = self.replying.as_ref()?;
        if self.view.selected_chat.as_ref() != Some(chat) {
            return None;
        }
        let theme = cx.theme().clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .pb(px(4.))
                .text_size(px(12.))
                .text_color(theme.muted_foreground)
                .child(gpui::svg().path("adwaita/mail-reply-sender-symbolic.svg").size(px(14.)).text_color(theme.muted_foreground))
                .child(div().flex_1().min_w_0().truncate().child(ask.tab_title()))
                .child(
                    div()
                        .id("reply-off")
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                        .child(gpui::svg().path("adwaita/window-close-symbolic.svg").size(px(12.)).text_color(theme.muted_foreground))
                        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("inbox.reply_off", &[])).build(window, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.replying = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// An ask opened on a page of its own, what's selected let go of.
    pub(super) fn open_ask(&mut self, item: HostItem, cx: &mut Context<Self>) {
        self.inbox_inputs.touched = true;
        self.inbox_inputs.picked.clear();
        // (a tab of its own after the others, or its tab shown if it has one: never opened twice)
        if !self.inbox_inputs.tabs.contains(&item) {
            self.inbox_inputs.tabs.push(item.clone());
        }
        self.inbox_inputs.open = Some(item);
        self.inbox_inputs.filter_open = None;
        self.inbox_inputs.focus_write = true;
        self.inbox_inputs.history = false;
        self.inbox_inputs.thread_whole = false;
        cx.notify();
    }

    /// The box an ask's answered in in words (its asker's sent them, not the chat), made once per ask.
    fn ask_write(&mut self, ask: &AskRef, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        self.ask_box(ask.item(), window, cx)
    }

    fn ask_box(&mut self, item: HostItem, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        match self.inbox_inputs.writes.get(&item) {
            Some(w) => w.clone(),
            None => {
                let w = cx.new(|cx| {
                    // (several lines, wrapped at the box's width and growing with them, as the chat's box: one line
                    // ran on out of sight (BaudeInternal#679, #681))
                    frontend_gpui::message_box::dress(InputState::new(window, cx), 10).placeholder(say("inbox.reply_tip", &[]))
                });
                // (Enter's sending is the box's: reply_box)
                cx.subscribe_in(&w, window, move |_, _, event, _, cx| {
                    if let InputEvent::Change = event {
                        cx.notify();
                    }
                }).detach();
                self.inbox_inputs.writes.insert(item, w.clone());
                w
            }
        }
    }

    /// Whether an ask still has its boxes: not one known to be answered or gone.
    fn ask_waits(&self, ask: &HostItem) -> bool {
        self.network.read(|app| app.hosts.remotes.get(&ask.host).is_none_or(|r| {
            !r.inbox_listed || r.inbox.iter().any(|a| a.id == ask.id && matches!(a.status, InboxAskStatus::Waiting | InboxAskStatus::Stopped))
        }))
    }

    /// What's written and picked in the asks and not sent, for a restart; not in those known to be answered or gone.
    pub(super) fn keep_inbox_inputs(&self, kept: &mut Unfinished, cx: &gpui::App) {
        let inputs = &self.inbox_inputs;
        let waits = |ask: &HostItem| self.ask_waits(ask);
        let said = |input: &Entity<InputState>| input.read(cx).value().to_string();
        kept.replies.extend(inputs.writes.iter().map(|(ask, input)| (ask.clone(), said(input))).filter(|(_, text)| !text.trim().is_empty()));
        kept.reply_files.extend(self.ask_attachments.iter().flat_map(|(ask, held)| held.iter().map(|h| (ask.clone(), h.attached().into()))));
        kept.answers = inputs.texts.iter().map(|(key, input)| (key.clone(), FormValue::Text(said(input))))
            .chain(inputs.picks.iter().map(|(key, value)| (key.clone(), value.clone())))
            .collect();
        kept.filled_from = inputs.filled_from.clone();
        kept.replies.retain(|(ask, _)| waits(ask));
        kept.reply_files.retain(|(ask, _)| waits(ask));
        kept.answers.retain(|(key, _)| waits(key.ask()));
        kept.filled_from.retain(|id, _| kept.answers.iter().any(|(key, _)| key.ask().id == *id));
    }

    /// A restart's put back, before any ask is drawn.
    pub(super) fn put_inbox_inputs(&mut self, kept: &mut Unfinished, window: &mut Window, cx: &mut Context<Self>) {
        for (ask, text) in std::mem::take(&mut kept.replies) {
            // (one that couldn't be sent, then what was written since)
            self.ask_box(ask, window, cx).update(cx, |input, cx| {
                let text = client_core::revert::joined([&*input.value(), &text]);
                input.set_value(text, window, cx);
            });
        }
        for (ask, file) in std::mem::take(&mut kept.reply_files) {
            self.ask_attachments.entry(ask).or_default().extend(file.attached().map(super::attachments::Held::of));
        }
        for (key, value) in std::mem::take(&mut kept.answers) {
            match value {
                FormValue::Text(text) => { self.inbox_inputs.texts.insert(key, form_editor(text, window, cx)); }
                value => { self.inbox_inputs.picks.insert(key, value); }
            }
        }
        self.inbox_inputs.filled_from = std::mem::take(&mut kept.filled_from);
    }

    /// The unfinished scene's: a field of an ask's form filled in, as typing or picking in it does.
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_fill(&mut self, ask: &HostItem, field: &Field, value: FormValue, window: &mut Window, cx: &mut Context<Self>) {
        let key = forms::AnswerKey::new(ask, field);
        match value {
            FormValue::Text(text) => {
                let input = self.inbox_inputs.texts.get(&key).cloned().expect("the field drawn");
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
            value => { self.inbox_inputs.picks.insert(key, value); }
        }
    }

    /// An ask's Forward… open, a message to go with it maybe written.
    pub(super) fn forwarding_ask(&self) -> bool {
        self.inbox_inputs.forward_open.as_ref().is_some_and(|ask| self.ask_waits(ask))
    }

    /// An ask's form's values as they're sent with a press.
    fn ask_values(&self, item: &HostItem, fields: &[Field], cx: &Context<Self>) -> Option<serde_json::Map<String, serde_json::Value>> {
        let start = forms::form_start(fields);
        let values: Vec<FormValue> = (0..fields.len()).map(|i| {
            let key = forms::AnswerKey::new(item, &fields[i]);
            if let Some(v) = self.inbox_inputs.picks.get(&key) { return v.clone(); }
            if let Some(input) = self.inbox_inputs.texts.get(&key) { return FormValue::Text(input.read(cx).value().to_string()); }
            start[i].clone()
        }).collect();
        forms::form_valid(fields, &values).then(|| {
            forms::form_inputs(fields, &values).into_iter().filter_map(|(k, v)| Some((k, serde_json::to_value(v).ok()?))).collect()
        })
    }

    /// A chat in Pending or Running: one row to hover and click, its runs' lines inside it; its actions beside it.
    fn chat_row(&mut self, row: &ChatRef, pending: bool, i: usize, depths: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = HostItem { host: row.host.clone(), id: row.chat.id.clone() };
        let dot = |d: Dot| {
            let colour = frontend_gpui::theme::dot_colour(d, cx);
            div().w(px(DOT)).flex().justify_end().children(colour.map(|c| div().size(px(8.)).rounded_full().bg(c)))
        };
        let face = div().w(px(FACE)).flex_shrink_0().children(row.chat.bot.clone().flatten().map(|b| {
            super::prefs_kit::avatar(&b.name, FACE)
        }));
        let mut lines = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0().child(
            div().flex().items_center().gap(px(8.))
                .child(face)
                .child(div().flex_1().min_w_0().flex().items_center().child(super::fade_text::fade_text_found(client_core::desktop::chat_title(&row.chat), self.inbox_found(cx))))
                .when(!row.tag.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme.muted_foreground).child(row.tag.clone())))
                .when_some(row.model.as_ref(), |d, model| {
                    d.child(div().flex().items_center().gap(px(4.)).text_size(px(11.)).text_color(theme.muted_foreground)
                        .children(frontend_gpui::model_palette::icon(&model.value, &model.label, 14.).map(|i| i.text_color(theme.muted_foreground)))
                        .child(model.label.clone()))
                })
                .when(!pending, |d| d.child(div().text_size(px(11.)).text_color(theme.muted_foreground)
                    .rounded_full().px(px(8.)).py(px(2.)).bg(theme.foreground.opacity(0.06))
                    .child(row.host_label.clone())))
                .child(dot(row.dot)),
        );
        // (Running: what it's doing, its turn's latest tool calls in plain words, the newest last and the older
        // dimmed, a line each)
        let doing: Vec<String> = if pending { Vec::new() } else { row.chat.doing.iter().flatten().map(|d| d.text.clone()).collect() };
        let peeked = (!pending).then(|| self.inbox_peeks.get(&item)).flatten();
        if !doing.is_empty() || peeked.is_some_and(|p| p.browser.is_some() || !p.terminal.is_empty()) {
            let n = doing.len();
            let said = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0().children(doing.into_iter().enumerate().map(|(j, text)| {
                div().id(gpui::SharedString::from(format!("doing-{}-{j}", row.chat.id))).truncate().text_size(px(12.))
                    .text_color(if j + 1 < n { theme.muted_foreground.opacity(0.7) } else { theme.muted_foreground })
                    .tooltip({ let tip = text.clone(); move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx) })
                    .child(text)
            }));
            let mut pics = div().flex().items_start().gap(px(6.)).flex_shrink_0();
            if let Some(p) = peeked {
                if let Some((image, w, h)) = &p.browser {
                    let height = if *w > 0. { PEEK_W * h / w } else { PEEK_H };
                    let open = item.clone();
                    pics = pics.child(
                        div().id(gpui::SharedString::from(format!("peek-browser-{}", row.chat.id))).cursor_pointer().rounded(px(4.)).overflow_hidden()
                            .border_1().border_color(theme.border)
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("inbox.peek_browser", &[])).build(window, cx))
                            .child(gpui::img(gpui::ImageSource::Render(image.clone())).w(px(PEEK_W)).h(px(height)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // (its picture: the chat, its Browser page beside it)
                                this.open_chat(open.clone(), window, cx);
                                this.show_page(client_core::side_panel::Page::Browser, cx);
                            })),
                    );
                }
                if !p.terminal.is_empty() {
                    let last: Vec<String> = p.terminal.iter().rev().take(3).rev().map(|l| l.chars().take(PEEK_COLS).collect()).collect();
                    pics = pics.child(
                        div().h(px(PEEK_H)).px(px(4.)).rounded(px(4.)).border_1().border_color(theme.border).overflow_hidden()
                            .font_family(theme.mono_font_family.clone()).text_size(px(10.)).text_color(theme.muted_foreground)
                            .children(last.into_iter().map(|l| div().whitespace_nowrap().child(l))),
                    );
                }
            }
            lines = lines.child(div().flex().items_start().gap(px(8.)).child(div().w(px(FACE)).flex_shrink_0()).child(said).child(pics));
        }
        for (name, asking) in &row.runs {
            lines = lines.child(div().flex().items_center().gap(px(8.))
                .child(div().w(px(FACE)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(name.clone()))
                .child(dot(if *asking { Dot::Waiting } else { Dot::Working })));
        }
        // (its indent kept: a px after it had taken it back)
        let open = div().id(("inbox-row", i + if pending { 0 } else { 10_000 })).flex().flex_1().min_w_0()
            .pl(px(tree::PAD_H + tree::start(depths[i]))).pr(px(tree::PAD_H + tree::END)).min_h(px(tree::ROW)).py(px(FACE_PAD)).rounded(px(6.)).cursor_pointer()
            .hover(|s| s.bg(gpui::black().opacity(0.08)))
            .child(lines)
            .on_click(cx.listener(move |this, _, window, cx| this.open_chat(item.clone(), window, cx)));
        let mut actions = div().w(px(ACTIONS)).flex_shrink_0().flex().justify_end().gap(px(6.));
        if let Some(p) = &row.permission {
            for (label, allow) in [(say("common.allow", &[]), true), (say("common.deny", &[]), false)] {
                let (host, session, request) = (row.host.clone(), row.chat.id.clone(), p.request_id.clone());
                actions = actions.child(div().id(gpui::SharedString::from(format!("perm-{}-{allow}", row.chat.id))).cursor_pointer()
                    .font_weight(FontWeight::BOLD).child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (session, request) = (session.clone(), request.clone());
                        this.inbox_act(&host, move |c| async move { c.answer_permission(&session, &request, allow).await }, cx);
                    })));
            }
        } else if pending && row.chat.cut.as_ref().is_some_and(Option::is_some) {
            let (host, session) = (row.host.clone(), row.chat.id.clone());
            actions = actions.child(div().id(gpui::SharedString::from(format!("cont-{}", row.chat.id))).cursor_pointer()
                .font_weight(FontWeight::BOLD).child(say("common.continue", &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let session = session.clone();
                    this.inbox_act(&host, move |c| async move { c.send_chat(&session, &say("cut_short.message", &[])).await.map(|_| ()) }, cx);
                })));
        }
        let line_ink = theme.foreground.opacity(0.35);
        let lines = tree::Geometry::of_depths(
            depths,
            i,
            |j| tree::anchor_x(depths[j]),
            |_| FACE / 2.,
        )
        .segments_filling(tree::SPACE + FACE_PAD + FACE / 2., line_ink);
        // (the lines over the row's hover shade; the row's first line at its top, where the lines meet it)
        tree::wrap(div().flex().items_start().gap(px(tree::GAP)).child(open).child(actions).into_any_element(), lines)
    }

    /// Running's working chats that have pictures (their listing's peeks) asked again what their tools look at, each
    /// every PEEK_S at most, and the Inbox drawn again that often while it's shown; those no
    /// longer running let go of.
    fn peek_running(&mut self, rows: &[ChatRef], cx: &mut Context<Self>) {
        let wanted: Vec<HostItem> = rows
            .iter()
            .filter(|r| self.scene_inbox_peek || r.chat.peeks.iter().flatten().next().is_some())
            .map(|r| HostItem { host: r.host.clone(), id: r.chat.id.clone() })
            .collect();
        if self.scene_inbox_peek {
            for item in &wanted {
                self.inbox_peeks.entry(item.clone()).or_insert_with(sample_peek);
            }
            return;
        }
        self.inbox_peeks.retain(|k, _| wanted.contains(k));
        self.peek_asked.retain(|k, _| wanted.contains(k));
        self.peek_flying.retain(|k| wanted.contains(k));
        if wanted.is_empty() {
            self.peek_clock = None;
            return;
        }
        for item in wanted {
            if self.peek_flying.contains(&item)
                || self.peek_asked.get(&item).is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(PEEK_S))
            {
                continue;
            }
            let Some(client) = self.network.client(&item.host) else { continue };
            self.peek_asked.insert(item.clone(), std::time::Instant::now());
            self.peek_flying.insert(item.clone());
            let session = item.id.clone();
            let task = self.runtime.spawn(async move { client.peek(&session).await });
            cx.spawn(async move |weak, cx| {
                let got = task.await;
                let Ok(Ok(reply)) = got else {
                    let _ = weak.update(cx, |this, _| this.peek_flying.remove(&item));
                    return;
                };
                let browser = reply.browser.as_deref().and_then(|bytes| {
                    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
                    let (w, h) = (rgba.width() as f32, rgba.height() as f32);
                    Some((frontend_gpui::skin::render_image(rgba), w, h))
                });
                let terminal = reply.terminal;
                let _ = weak.update(cx, |this, cx| {
                    this.peek_flying.remove(&item);
                    this.inbox_peeks.insert(item, Peeked { browser, terminal });
                    cx.notify();
                });
            })
            .detach();
        }
        if self.peek_clock.is_none() {
            self.peek_clock = Some(cx.spawn(async move |weak, cx| loop {
                cx.background_executor().timer(std::time::Duration::from_secs(PEEK_S)).await;
                let shown = weak.update(cx, |this, cx| {
                    let shown = this.view.inbox_open;
                    if shown {
                        cx.notify();
                    } else {
                        this.peek_clock = None;
                    }
                    shown
                });
                if !matches!(shown, Ok(true)) {
                    break;
                }
            }));
        }
    }

    /// Whether the Inbox's section name ("warnings", "pending", "running") is folded, as the person left it.
    fn folded(&self, name: &str) -> bool {
        self.area.settings.inbox_folded.as_ref().is_some_and(|f| f.iter().any(|n| n == name))
    }

    /// A section's heading with its arrow: clicked, the section folded or opened, and kept so.
    fn fold_heading(&mut self, name: &'static str, title: String, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let folded = self.folded(name);
        div()
            .id(gpui::SharedString::from(format!("inbox-fold-{name}")))
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .child(heading(title, &theme))
            .child(
                div().pt(px(8.)).child(
                    super::prefs_kit::icon(if folded { "adwaita/pan-end-symbolic.svg" } else { "adwaita/pan-down-symbolic.svg" }, 12.)
                        .text_color(theme.muted_foreground),
                ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.save_setting(|s| {
                    let mut folded = s.inbox_folded.take().unwrap_or_default();
                    if let Some(at) = folded.iter().position(|n| n == name) {
                        folded.remove(at);
                    } else {
                        folded.push(name.to_owned());
                        folded.sort();
                    }
                    s.inbox_folded = Some(folded);
                });
                cx.notify();
            }))
            .into_any_element()
    }

    /// Each usage alert a host has said once in a toast too, as it's first seen (#543): its
    /// words without how many chats are on it; the Inbox's Warnings keep it till it's dismissed.
    pub(super) fn tell_usage_alerts(&mut self, cx: &mut Context<Self>) {
        let now = client_core::rt::now();
        let new: Vec<String> = self.network.read(inbox::warnings).into_iter().filter_map(|w| {
            let a = &w.alert;
            let said = (w.host.clone(), a.key.clone(), a.window.clone(), a.resets.as_ref().and_then(|r| r.as_f64()).map(|r| r.to_string()).unwrap_or_default());
            self.alerts_said.insert(said).then(|| inbox::warning_toast(a, now))
        }).collect();
        for line in new {
            self.toast(line, cx);
        }
    }

    /// An ask's thread on its page: its earlier versions and the comments, oldest first, under Changes | Whole once
    /// there's more than one earlier version (version_item, comment_item).
    fn ask_thread(&mut self, ask: &AskRef, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let now = client_core::rt::now();
        let versions = &ask.ask.versions;
        let whole = self.inbox_inputs.thread_whole;
        let mut thread = div().flex().flex_col().gap(px(10.));
        if versions.len() > 2 {
            let toggle = |label: String, on: bool, id: &'static str, to: bool, cx: &mut Context<Self>| {
                div().id(id).px(px(10.)).py(px(4.)).cursor_pointer().when(on, |d| d.bg(theme.foreground.opacity(0.12)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inbox_inputs.thread_whole = to;
                        cx.notify();
                    }))
            };
            thread = thread.child(
                div().flex().rounded(px(6.)).border_1().border_color(theme.border).overflow_hidden().w_auto().self_start()
                    .child(toggle(say("meta.tool_changes", &[]), !whole, "thread-changes", false, cx))
                    .child(toggle(say("inbox.whole", &[]), whole, "thread-whole", true, cx)),
            );
        }
        let aid = ask.ask.id.clone();
        for (k, item) in inboxask::thread(ask).into_iter().enumerate() {
            match item {
                inboxask::ThreadItem::Version(n) => {
                    let i = n - 1;
                    let v = &versions[i];
                    let at = v.at.as_f64().unwrap_or(0.0);
                    let head = div().flex().gap(px(8.)).items_baseline()
                        .child(div().font_weight(FontWeight::BOLD).child(say("inbox.version_n", &[("n", (n as i64).into())])))
                        .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(inbox::clock_when(at, now)));
                    let body = if !whole && n > 1 {
                        // (what it changed from the one before, as Record draws a change: the old struck through, the
                        // new after it)
                        let mut col = div().flex().flex_col();
                        for piece in client_core::botmemory::review(&versions[i - 1].body, &v.body) {
                            match piece {
                                client_core::botmemory::Piece::Same(text) => {
                                    col = col.children(lines_of(&text));
                                }
                                client_core::botmemory::Piece::Changed { old, new } => {
                                    if !old.is_empty() {
                                        col = col.child(div().line_through().text_color(theme.danger).bg(theme.danger.opacity(0.08)).children(lines_of(&old)));
                                    }
                                    if !new.is_empty() {
                                        col = col.child(div().text_color(theme.success).bg(theme.success.opacity(0.08)).children(lines_of(&new)));
                                    }
                                }
                            }
                        }
                        col.into_any_element()
                    } else {
                        gpui_kit::text::TextView::markdown(gpui::SharedString::from(format!("ask-v-{aid}-{i}")), v.body.clone(), window, cx).into_any_element()
                    };
                    thread = thread.child(div().flex().flex_col().gap(px(8.)).p(px(12.)).rounded(px(10.)).bg(theme.foreground.opacity(0.03)).child(head).child(body));
                }
                inboxask::ThreadItem::Comment(c) => {
                    let at = c.at.as_f64().unwrap_or(0.0);
                    let words = gpui_kit::text::TextView::markdown(gpui::SharedString::from(format!("ask-t-{aid}-{k}")), c.text.clone(), window, cx);
                    let when = div().text_size(px(11.)).text_color(theme.muted_foreground).child(inbox::clock_when(at, now));
                    thread = thread.child(match c.by.as_ref() {
                        // (yours: a bubble on your side, its time under it; the asking chat's reply: its name over its words)
                        None => div().flex().flex_col().items_end().gap(px(2.)).w_full()
                            .child(div().max_w(gpui::relative(0.86)).rounded(px(12.)).bg(theme.primary.opacity(0.15)).px(px(12.)).py(px(8.)).child(words))
                            .child(when),
                        Some(by) => div().flex().flex_col().gap(px(2.))
                            .child(div().font_weight(FontWeight::BOLD).child(by.clone()))
                            .child(words)
                            .child(when),
                    });
                }
            }
        }
        thread.into_any_element()
    }

    /// An ask's picture fetched from its host and kept (inboxask::kept_picture), the page drawn again once it's here;
    /// each asked once.
    fn register_picture(&mut self, host: &str, ask: &str, number: usize, name: &str) -> std::path::PathBuf {
        self.inbox_inputs.picture_path((host.to_owned(), ask.to_owned(), number, name.to_owned()))
    }

    fn picture_failed(&self, host: &str, ask: &str, number: usize, name: &str) -> bool {
        self.inbox_fetching.get(&(host.to_owned(), ask.to_owned(), number, name.to_owned()))
            .is_some_and(|at| at.is_some_and(|at| at.elapsed() < VIDEO_RETRY))
    }

    pub(super) fn need_picture(&mut self, path: &str, cx: &mut Context<Self>) -> Option<bool> {
        let (host, id, number, name) = self.inbox_inputs.sources.get(path)?.clone();
        if self.inbox_inputs.ready.contains(std::path::Path::new(path)) { return None; }
        let failed = self.picture_failed(&host, &id, number, &name);
        self.fetch_ask_picture(&host, &id, number, name, cx);
        Some(failed)
    }

    fn fetch_ask_picture(&mut self, host: &str, ask: &str, number: usize, name: String, cx: &mut Context<Self>) {
        let key = (host.to_owned(), ask.to_owned(), number, name.clone());
        let target = self.register_picture(host, ask, number, &name);
        if self.inbox_inputs.ready.contains(&target) || self.inbox_fetching.get(&key).is_some_and(|t| t.is_none_or(|at| at.elapsed() < VIDEO_RETRY)) {
            return;
        }
        let client = self.network.client(host);
        self.inbox_fetching.insert(key.clone(), None);
        let (network, at, called) = (self.network.clone(), host.to_owned(), self.host_label(host));
        let (host, ask, drawn) = (host.to_owned(), ask.to_owned(), target.clone());
        let task = self.runtime.spawn(async move {
            use client_core::host_stream::{Stream, Trouble};
            use frontend_gpui::{looping_video::{is_video, make_looping}, media::Media};
            if drawn.is_file() { return Some(()); }
            let path = inboxask::kept_picture(&host, &ask, number, &name);
            if !is_video(&path) {
                return client?.keep_inbox_picture(&host, &ask, number, &name).await.ok();
            }
            // (a video, however long, read from its host as far as what's drawn of it takes; whole from an older one)
            let there = inboxask::PictureThere { client: move || network.client(&at), ask: ask.clone(), version: number, name: name.clone() };
            let video = if path.is_file() { Media::Here(path) } else {
                std::fs::create_dir_all(path.parent()?).ok()?;
                match Stream::open_start(there, &path, &called).await {
                    Ok(stream) => Media::There(stream),
                    Err(Trouble::Whole) => {
                        client?.keep_inbox_picture(&host, &ask, number, &name).await.ok()?;
                        Media::Here(path)
                    }
                    Err(_) => return None,
                }
            };
            // (a thread of its own, not one the runtime waits for as the app quits: it may be waiting for a host that's away)
            let (say, made) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || say.send(make_looping(&video, drawn).ok().map(drop)));
            made.await.ok().flatten()
        });
        cx.spawn(async move |weak, cx| {
            let done = matches!(task.await, Ok(Some(_)));
            let _ = weak.update(cx, |this, cx| {
                if done {
                    this.inbox_inputs.ready.insert(target.clone());
                    this.inbox_fetching.remove(&key);
                } else {
                    this.inbox_fetching.insert(key, Some(std::time::Instant::now()));
                }
                this.resume_ask_picture(&target.to_string_lossy(), cx);
                cx.notify();
            });
        }).detach();
    }

    fn inbox_act<F, Fut>(&mut self, host: &str, f: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        self.inbox_act_then(host, f, None, cx);
    }

    /// inbox_act, and once it's done, the ask answered (on its page, the next one opened).
    fn inbox_act_then<F, Fut>(&mut self, host: &str, f: F, answered: Option<HostItem>, cx: &mut Context<Self>)
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let client = self.network.client(host);
        let task = self.runtime.spawn(async move {
            match client {
                Some(c) => f(c).await.map_err(|e| e.to_string()),
                None => Err(say("sidebar.no_connection", &[])),
            }
        });
        cx.spawn(async move |weak, cx| {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| match done {
                Err(why) => this.toast(why, cx),
                Ok(()) => {
                    if let Some(item) = &answered {
                        this.ask_answered(item, cx);
                    }
                }
            });
        })
        .detach();
    }
}

/// A text's lines, each a line high, an empty one too (a change's lines as they are, its blank ones kept).
fn lines_of(text: &str) -> Vec<gpui::Div> {
    text.trim_end_matches('\n').split('\n').map(|l| div().min_h(px(18.)).child(l.to_owned())).collect()
}

/// The inbox-peek scene's: a page with a heading, lines and a button, as a browser's would be, and a build's last lines.
fn sample_peek() -> Peeked {
    let (w, h) = (192u32, 120u32);
    let page = image::RgbaImage::from_fn(w, h, |x, y| {
        let rgb = if y < 14 {
            [52, 120, 246]
        } else if (24..32).contains(&y) && x > 12 && x < 120 {
            [40, 40, 48]
        } else if y > 40 && y < 96 && (y - 40) % 10 < 5 && x > 12 && x < 180 - (y % 30) {
            [190, 192, 200]
        } else if (100..112).contains(&y) && (12..72).contains(&x) {
            [52, 120, 246]
        } else {
            [250, 250, 252]
        };
        image::Rgba([rgb[0], rgb[1], rgb[2], 255])
    });
    Peeked {
        browser: Some((frontend_gpui::skin::render_image(page), w as f32, h as f32)),
        terminal: vec!["Compiling client-core".into(), "Compiling frontend-gpui".into(), "Finished dev in 41.2s".into()],
    }
}

fn heading(title: String, theme: &gpui_kit::Theme) -> impl IntoElement {
    div().pt(px(8.)).text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(theme.muted_foreground).child(title)
}

/// The inbox-dismissed scene's Inbox: its Dismissed section with an ask of each way one's done (withdrawn, dismissed,
/// dismissed without telling, a button pressed), today's and yesterday's, none of what's really asked.
fn sample_dismissed(mut inbox: client_core::inbox::Inbox) -> client_core::inbox::Inbox {
    let now = client_core::rt::now();
    let ask = |id: &str, title: &str, status: &str, answer: serde_json::Value| {
        serde_json::json!({
            "id": id, "session": "sample", "at": now, "status": status,
            "versions": [{"at": now, "title": title, "body": "", "pictures": [],
                          "buttons": [{"label": "Ship it", "style": "primary"}, {"label": "Wait"}], "form": []}],
            "answer": answer,
        })
    };
    let made = |v: serde_json::Value| -> Option<AskRef> {
        Some(AskRef { host: String::new(), ask: serde_json::from_value(v).ok()?, asker: "Release Bot".into(), host_label: "build-box".into(), alive: true, bot_face: None })
    };
    let today = [
        ask("d1", "Ship the Android build tonight?", "answered", serde_json::json!({"button": 0, "label": "Ship it", "values": {}, "at": now})),
        ask("d2", "Rename the Signal page?", "answered", serde_json::json!({"button": -1, "label": "", "values": {}, "dismissed": true, "at": now})),
    ];
    let yesterday = [
        ask("d3", "Clean up the old worktrees?", "answered", serde_json::json!({"button": -1, "label": "", "values": {}, "dismissed": true, "quiet": true, "at": now})),
        ask("d4", "Which model for the nightly review?", "withdrawn", serde_json::Value::Null),
    ];
    inbox.dismissed = vec![
        client_core::inbox::Day { key: "today".into(), label: "Today".into(), asks: today.into_iter().filter_map(made).collect() },
        client_core::inbox::Day { key: "yesterday".into(), label: "Yesterday".into(), asks: yesterday.into_iter().filter_map(made).collect() },
    ];
    inbox.empty = None;
    inbox
}

/// The ask-tints scene's Inbox: one ask, its buttons in every style an ask's button can take (primary, secondary and
/// the accent palette's), none of what's really asked.
fn sample_inbox(mut inbox: client_core::inbox::Inbox, proposal: bool) -> client_core::inbox::Inbox {
    let styles = ["primary", "secondary", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"];
    let buttons: Vec<serde_json::Value> =
        styles.iter().map(|s| serde_json::json!({"label": s[..1].to_uppercase() + &s[1..], "style": s})).collect();
    let ask = serde_json::json!({
        "id": "sample-ask", "session": "sample", "at": client_core::rt::now(), "status": "waiting",
        "versions": [{"at": client_core::rt::now() - 3600.0, "title": "Should the build badge be blue?",
                      "body": "The original design used **blue**.", "pictures": [], "buttons": [], "form": []},
                     {"at": client_core::rt::now(), "title": "Which colour should the build badge be?",
                      "body": "Each button is drawn in its own colour.", "pictures": [], "buttons": buttons, "form": []}]
    });
    // (and one a model's answered: its form filled as it would, the button it would press ringed)
    let answered = serde_json::json!({
        "id": "sample-proposal", "session": "sample", "at": client_core::rt::now(), "status": "waiting",
        "versions": [{"at": client_core::rt::now(), "title": "Ship the Android build tonight?",
                      "body": "The release notes are ready; two tests are flaky on CI.", "pictures": [],
                      "buttons": [{"label": "Ship it", "style": "primary"}, {"label": "Wait for a green run"}],
                      "form": [{"name": "channel", "label": "Channel", "type": "choice", "choices": ["Beta", "Stable"]},
                               {"name": "note", "label": "Note to testers", "type": "text"}]}],
        "proposal": {"model": "sonnet", "name": "Sonnet", "status": "ready", "button": 1,
                     "values": {"channel": "Beta", "note": "Flaky tests: wait for a green run."},
                     "text": "Two flaky tests could hide a real failure; a green run first is cheap."}
    });
    // (and one a model's still answering, and one it couldn't)
    let other = |id: &str, title: &str, body: &str, proposal: serde_json::Value| serde_json::json!({
        "id": id, "session": "sample", "at": client_core::rt::now(), "status": "waiting",
        "versions": [{"at": client_core::rt::now(), "title": title, "body": body, "pictures": [],
                      "buttons": [{"label": "Yes", "style": "primary"}, {"label": "No"}], "form": []}],
        "proposal": proposal
    });
    let answering = other("sample-answering", "Archive the finished chats?", "Six have been done for a week.", serde_json::json!({"model": "opus", "name": "Opus", "status": "answering"}));
    let failed = other("sample-failed", "Rename the Signal page?", "Its tab would say Status.",
        serde_json::json!({"model": "ollama/qwen3:4b", "name": "qwen3:4b", "status": "failed", "text": "it isn't running"}));
    let made = |ask| AskRef { host: String::new(), ask, asker: "Sample".into(), host_label: String::new(), alive: true, bot_face: None };
    let asks = if proposal { vec![ask, answered, answering, failed] } else { vec![ask] };
    inbox.asks = asks
        .into_iter()
        .filter_map(|a| serde_json::from_value(a).ok())
        .map(made)
        .collect();
    inbox.replied.clear();
    inbox.warnings.clear();
    inbox.dismissed.clear();
    inbox.pending.clear();
    inbox.running.clear();
    inbox.empty = None;
    inbox
}

/// An ask drawn in the chat under the call that made it: a view of its own, so the Inbox's card is
/// drawn as the window lays out, wherever the chat's transcript is drawn from.
pub(super) struct AskInChat {
    shell: gpui::WeakEntity<Shell>,
    pub ask: AskRef,
}

impl AskInChat {
    pub(super) fn new(shell: gpui::WeakEntity<Shell>, ask: AskRef) -> Self {
        Self { shell, ask }
    }
}

impl gpui::Render for AskInChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ask = self.ask.clone();
        self.shell
            .update(cx, |shell, cx| shell.ask_in_chat(&ask, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// An ask's reply box, framed as GTK's (markdown_input's card composer-box): the message box's radius, the card's fill,
/// the rule's edge.
impl Shell {
    /// takes_files: its host takes images and PDFs with what's written (not a model's own question's: words alone).
    fn reply_box(&self, write: &Entity<InputState>, item: HostItem, takes_files: bool, cx: &mut Context<Shell>) -> gpui::Div {
        use super::attachments::Tray;
        let theme = cx.theme().clone();
        let input = write.clone();
        // (its +: images and PDFs picked, attached to it; pasted or dropped on it, the same)
        let tray = Tray::Ask(item.clone());
        let attach = {
            let tray = tray.clone();
            div().id(gpui::SharedString::from(format!("ask-attach-{}-{}", item.host, item.id))).size(px(28.)).flex_none().flex().items_center().justify_center()
                .rounded(px(8.)).cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.1)))
                .child(super::view::tinted("adwaita/list-add-symbolic.svg", theme.foreground))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("attachments.attach_tip", &[])).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.attach_dialog_to(tray.clone(), window, cx)))
        };
        let strip = self.attach_strip_of(&tray, frontend_gpui::theme::number_or("radius.card", 12., cx), cx);
        let (drop_tray, paste_tray) = (tray.clone(), tray);
        let corner = {
            let (input, item) = (input.clone(), item.clone());
            self.draft_action(write, move |this, w, cx| this.send_reply(&input, item.clone(), w, cx), cx)
        };
        let row = super::view::row().relative().w_full().px(px(8.)).py(px(4.))
            .rounded(px(frontend_gpui::theme::number_or("radius.composer", 12., cx)))
            .border_1()
            // (on a theme's paper, a field of the paper's)
            .border_color(if theme.table_fill.is_some() { theme.border } else { frontend_gpui::theme::token_or("baude.rule", theme.input, cx) })
            .bg(theme.table_fill.unwrap_or_else(|| frontend_gpui::theme::token_or("libadwaita.card_bg_color", theme.list, cx)))
            .items_end()
            .when(takes_files, |r| r.child(attach))
            // (Enter sends, unless an input method's composing (its Enter commits the text); Shift+Enter inserts a new
            // line via gpui_kit::input::ShiftEnter)
            .child(div().flex_1().min_w_0()
                .capture_action({
                    let input = write.clone();
                    cx.listener(move |_, _: &gpui_kit::input::IndentInline, window, cx| frontend_gpui::message_box::indent(&input, 1, window, cx))
                })
                .capture_action({
                    let input = write.clone();
                    cx.listener(move |_, _: &gpui_kit::input::OutdentInline, window, cx| frontend_gpui::message_box::indent(&input, -1, window, cx))
                })
                .capture_action({
                    let (input, item) = (write.clone(), item.clone());
                    cx.listener(move |this, enter: &gpui_kit::input::Enter, window, cx| {
                        if input.read(cx).is_composing() {
                            return cx.stop_propagation();
                        }
                        if enter.secondary || !frontend_gpui::page_editor::enter_continues_list(&input, window, cx) {
                            this.send_reply(&input, item.clone(), window, cx);
                        }
                        cx.stop_propagation();
                    })
                })
                .child(corner.wrap(Input::new(write).appearance(false), gpui_kit::Size::default().input_px(), cx)))
            .child(corner.over(cx));
        div().flex().flex_col().gap(px(6.)).w_full()
            .children(strip.map(|s| div().px(px(12.)).child(s)))
            .child(row)
            .drag_over::<gpui::ExternalPaths>(|s, _, _, cx| s.opacity(0.85).border_color(cx.theme().ring))
            .when(takes_files, |d| d
                .on_drop(cx.listener(move |this, paths: &gpui::ExternalPaths, _, cx| {
                    this.attach_paths_to(drop_tray.clone(), paths.paths().to_vec(), cx);
                }))
                .capture_action(cx.listener(move |this, _: &gpui_kit::input::Paste, _, cx| {
                    if this.paste_attach_to(paste_tray.clone(), cx) {
                        cx.stop_propagation();
                    }
                })))
    }
}

thread_local! {
    /// Each window's Inbox items' pictures (as drawn last), by ask (its host's and its id), and its Shell: what a picture clicked in one opens
    /// among (gpui-kit's picture opener is the app's, not a window's).
    static ASK_PICTURES: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, (gpui::WeakEntity<Shell>, BTreeMap<String, Vec<String>>)>> =
        std::cell::RefCell::default();
}

/// A picture's path from the file:// address Markdown has for it (inboxask's, percent-encoded).
fn picture_path(url: &str) -> Option<String> {
    let bytes = url.strip_prefix("file://")?.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The app's picture opener, set once (as a window's first drawn, and as an Inbox item's pictures are): an Inbox
/// item's picture large among that item's; a picture a reply names on the web fetched and shown large.
pub(super) fn install_picture_opener() {
    thread_local! { static SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if SET.replace(true) {
        return;
    }

    let among = |window: Option<gpui::WindowId>, path: &str| {
        ASK_PICTURES.with_borrow(|all| {
            all.iter()
                .filter(|(w, _)| window.is_none_or(|id| **w == id))
                .find_map(|(_, (shell, asks))| asks.values().find(|p| p.iter().any(|q| q == path)).map(|p| (shell.clone(), p.clone())))
        })
    };
    gpui_kit::text::set_picture_opener(
        // (a picture a reply names on the web, one the app fetches: viewed large too, Open in Browser among its
        // buttons)
        move |url| client_core::links::web_image_ok(url) || picture_path(url).is_some_and(|path| among(None, &path).is_some()),
        move |url, window, cx| {
            if client_core::links::web_image_ok(url) {
                let Some(shell) = super::md_links::shell_of(window.window_handle().window_id()) else { return false };
                return shell.update(cx, |this, cx| this.open_web_picture(url.to_owned(), window, cx)).is_ok();
            }
            let Some(path) = picture_path(url) else { return false };
            let Some((shell, paths)) = among(Some(window.window_handle().window_id()), &path) else { return false };
            let at = paths.iter().position(|p| *p == path).unwrap_or(0);
            shell
                .update(cx, |this, cx| {
                    let items = super::lightbox::files(&paths);
                    if let Some(me) = items.get(at).cloned() {
                        this.open_picture_among(&me, Some(items), None, window, cx);
                    }
                })
                .is_ok()
        },
    );
}

/// An Inbox item's pictures noted for this window, and the app's picture opener set (once): a picture of an item
/// clicked opens large among that item's, ← → through them.
fn ask_pictures(window: &Window, shell: gpui::WeakEntity<Shell>, ask: &str, pictures: Vec<String>) {
    install_picture_opener();
    ASK_PICTURES.with_borrow_mut(|all| {
        let entry = all.entry(window.window_handle().window_id()).or_insert_with(|| (shell.clone(), BTreeMap::new()));
        entry.0 = shell;
        if pictures.is_empty() {
            entry.1.remove(ask);
        } else {
            entry.1.insert(ask.to_owned(), pictures);
        }
    });
}

impl Shell {
    /// The Inbox's search and its Bots and Hosts filters:
    /// what's typed narrows it to the asks and chats that say it; a filter picks the Bots or hosts shown (none: all;
    /// a click one alone, Shift/Ctrl/⌘ adds or takes out), as the sidebar's.
    fn close_inbox_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inbox_inputs.filter_open = None;
        if gpui::Focusable::focus_handle(self.host_search.read(cx), cx).is_focused(window)
            && let Some(search) = &self.inbox_inputs.search
        {
            window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx), cx);
        }
    }

    fn inbox_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.inbox_inputs.search.is_none() {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("inbox.search", &[])).default_value(self.view.inbox_query.clone()));
            cx.subscribe_in(&search, window, |this: &mut Shell, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.view.inbox_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            })
            .detach();
            self.inbox_inputs.search = Some(search);
        }
        let search = self.inbox_inputs.search.clone().expect("made above");
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        let bots: Vec<String> = if self.inbox_inputs.scene_bots {
            ["Cedar", "Juniper", "Willow"].map(String::from).to_vec()
        } else {
            self.network.read(inbox::inbox_bots)
        };
        let hosts: Vec<super::host_list::Item> = self
            .frame
            .hosts
            .iter()
            .map(|h| super::host_list::Item { faint: None, key: h.remote.clone(), name: h.name.clone(), icon: Some(super::prefs_kit::icon_path(h.icon())) })
            .collect();
        let face = |id: &'static str, label: String| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .h(px(34.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(dim)
                .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                .child(label)
                .child(gpui::svg().path("adwaita/pan-down-symbolic.svg").size(px(14.)).text_color(dim))
        };
        let mut row = div().flex().items_center().gap(px(8.)).w_full()
            .child(div().flex_1().min_w_0().child(frontend_gpui::fields::search_field(Input::new(&search), cx)));
        for (which, label, count) in [
            ("inbox-bots", say("inbox.all_bots", &[]), self.view.inbox_bots.len()),
            ("inbox-hosts", say("subscriptions.all_hosts", &[]), self.view.inbox_hosts.len()),
        ] {
            if which == "inbox-bots" && bots.is_empty() && self.view.inbox_bots.is_empty() {
                continue;
            }
            let open = self.inbox_inputs.filter_open == Some(which);
            let list = open.then(|| {
                let (items, picked): (Vec<super::host_list::Item>, Vec<String>) = if which == "inbox-bots" {
                    (
                        bots.iter().map(|b| super::host_list::Item { faint: None, key: b.clone(), name: b.clone(), icon: None }).collect(),
                        self.view.inbox_bots.iter().cloned().collect(),
                    )
                } else {
                    (hosts.clone(), self.view.inbox_hosts.iter().cloned().collect())
                };
                let on_pick: super::host_list::OnPick = std::rc::Rc::new(move |this: &mut Shell, key: String, additive: bool, window: &mut Window, cx: &mut Context<Shell>| {
                    let set = if which == "inbox-bots" { &mut this.view.inbox_bots } else { &mut this.view.inbox_hosts };
                    client_core::desktop::pick_filter(set, &key, additive);
                    if !additive {
                        this.close_inbox_filter(window, cx);
                    }
                    cx.notify();
                });
                let faces = (which == "inbox-bots").then(|| self.network.read(inboxask::forward_bots));
                let list = frontend_gpui::host_list::filter_list(&self.host_search, which, items, &picked, on_pick, |name| {
                    let bots = faces.as_ref()?;
                    let picture = bots.iter().filter(|bot| bot.name == name).find_map(|bot| {
                        let stamp = bot.picture.as_ref()?;
                        self.bot_pictures.get(&(bot.host.clone(), bot.session.clone(), stamp.clone())).cloned()
                    });
                    Some(frontend_gpui::faces::bot_face(name, picture, 18.))
                }, cx);
                gpui::deferred(
                    gpui_kit::anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                // (a press outside it, or Esc, closes it, the keys going back where they were)
                                .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                                    if this.inbox_inputs.filter_open == Some(which) {
                                        this.inbox_inputs.filter_open = None;
                                        this.inbox_inputs.filter_closed = Some((which, std::time::Instant::now()));
                                        this.close_inbox_filter(window, cx);
                                        cx.notify();
                                    }
                                }))
                                .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                                    if ev.keystroke.key == "escape" {
                                        this.close_inbox_filter(window, cx);
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                }))
                                .child(frontend_gpui::host_list::dropdown(which, list, super::prefs_kit::Look::of(cx), 240.)),
                        ),
                )
                .with_priority(2)
            });
            row = row.child(
                div().relative()
                    .child(face(which, super::view::filter_label(&label, count)).opens_on_press(open, cx.listener(move |this, _, window, cx| {
                        let just_closed = this.inbox_inputs.filter_closed.take().is_some_and(|(w, at)| w == which && at.elapsed() < std::time::Duration::from_millis(250));
                        if this.inbox_inputs.filter_open == Some(which) {
                            this.close_inbox_filter(window, cx);
                        } else if !just_closed {
                            // (one host list open at a time: the sidebar's closed, its search this one's)
                            this.menu = None;
                            this.inbox_inputs.filter_open = Some(which);
                            if which == "inbox-bots" {
                                this.list_opened(&say("inbox.search_bots", &[]), window, cx);
                            } else {
                                this.host_list_opened(window, cx);
                            }
                        }
                        cx.notify();
                    })))
                    .children(list),
            );
        }
        // (at its right, Asks · Pictures, kept for next time (BaudeInternal#491))
        let pictures = self.view.inbox_pictures;
        let theme = cx.theme().clone();
        let segment = |id: &'static str, label: String, on: bool| {
            div().id(id).flex().items_center().h(px(32.)).px(px(12.)).cursor_pointer().text_size(px(13.))
                .when(on, |d| d.bg(theme.foreground.opacity(0.12)).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.hover(|s| s.bg(theme.foreground.opacity(0.06))))
                .child(label)
        };
        let views = div().flex().flex_none().rounded(px(8.)).overflow_hidden().border_1().border_color(theme.border)
            .child(segment("inbox-view-asks", say("inbox.view_asks", &[]), !pictures).on_click(cx.listener(|this, _, _, cx| this.inbox_show_pictures(false, cx))))
            .child(div().w(px(1.)).bg(theme.border))
            .child(segment("inbox-view-pictures", say("inbox.view_pictures", &[]), pictures).on_click(cx.listener(|this, _, _, cx| this.inbox_show_pictures(true, cx))));
        row = row.child(views);
        row.into_any_element()
    }

    /// A cut ask's pictures, a taste of them: PREVIEWS at most (PREVIEWS_PORTRAIT if those are all
    /// portrait), each PREVIEW_TALL tall and as wide as its shape (cropped to PREVIEW_SHAPES), "+n" on the last where
    /// The listing itself is not a request for every attachment. A missing
    /// preview (including a remote one) is asked for only inside its clip.
    fn ask_thumbnail(&self, ask: &AskRef, number: usize, name: String, path: Option<std::path::PathBuf>, label: PictureLabel, tile: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let (host, id) = (ask.host.clone(), ask.ask.id.clone());
        let failed = self.picture_failed(&host, &id, number, &name);
        let weak = cx.entity().downgrade();
        gpui_kit::thumbnail::visible(frontend_gpui::ui::hash((&host, &id, number, &name)), move |visit, window, cx| {
            use gpui::StyledImage as _;
            let fallback = |cx: &gpui::App| div().size_full().flex().items_center().justify_center()
                .text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .map(|tile| match label {
                    PictureLabel::Gallery(alt) => tile.px(px(8.)).child(div().truncate().child(alt)),
                    PictureLabel::Button(text) => tile.child(text),
                }).into_any_element();
            if let Some(path) = path {
                return match gpui_kit::thumbnail::resolve(frontend_gpui::picture::cover(path.into(), tile), window, cx) {
                    None => frontend_gpui::picture::loading(cx)(),
                    Some(Err(_)) => fallback(cx),
                    Some(Ok(image)) => gpui::img(image).size_full().object_fit(gpui::ObjectFit::Cover).into_any_element(),
                };
            }
            if failed { return fallback(cx); }
            cx.defer(move |cx| {
                if visit.current() {
                    let _ = weak.update(cx, |this, cx| this.fetch_ask_picture(&host, &id, number, name, cx));
                }
            });
            frontend_gpui::picture::loading(cx)()
        })
        .size_full()
        .into_any_element()
    }

    /// there are more, a picture button's number in its corner; a click on one opens it large among the ask's. Its
    /// Show more goes after them.
    fn ask_previews(&mut self, ask: &AskRef, previews: &[inboxask::Preview], number: usize, cx: &mut Context<Self>) -> gpui::Div {
        let theme = cx.theme().clone();
        let portrait = previews.len() >= PREVIEWS_PORTRAIT
            && previews[..PREVIEWS_PORTRAIT].iter().all(|p| p.height.unwrap_or(0) > p.width.unwrap_or(0));
        let shown = &previews[..previews.len().min(if portrait { PREVIEWS_PORTRAIT } else { PREVIEWS })];
        let mut row = div().flex().items_center().gap(px(8.)).w_full().min_w_0();
        for (k, p) in shown.iter().enumerate() {
            let (w, h) = (p.width.unwrap_or(4).max(1) as f32, p.height.unwrap_or(3).max(1) as f32);
            let width = (PREVIEW_TALL * (w / h).clamp(PREVIEW_SHAPES.0, PREVIEW_SHAPES.1)).round();
            let path = self.register_picture(&ask.host, &ask.ask.id, number, &p.name);
            let drawn = self.inbox_inputs.ready.contains(&path).then(|| path.clone());
            let thumb = self.ask_thumbnail(ask, number, p.name.clone(), drawn.clone(), PictureLabel::Gallery(String::new()), gpui::size(px(width), px(PREVIEW_TALL)), cx);
            let here = drawn.is_some();
            let more = (k + 1 == shown.len() && previews.len() > shown.len()).then(|| previews.len() - shown.len());
            let opens = path.to_string_lossy().into_owned();
            row = row.child(
                div().id(gpui::SharedString::from(format!("preview-{}-{k}", ask.ask.id))).relative().flex_shrink(1.)
                    .w(px(width)).min_w(px(24.)).h(px(PREVIEW_TALL)).rounded(px(8.))
                    .bg(theme.foreground.opacity(0.06))
                    .child(thumb)
                    .when(here, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| this.open_ask_picture(&opens, window, cx)))
                    })
                    .when_some(p.number, |d, n| {
                        d.child(div().absolute().top(px(5.)).left(px(5.)).child(number_badge(n, &theme)))
                    })
                    .when_some(more, |d, more| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(gpui::black().opacity(0.45))
                                .text_color(gpui::white())
                                .font_weight(FontWeight::BOLD)
                                .child(say("git.added", &[("n", (more as i64).into())])),
                        )
                    }),
            );
        }
        row
    }

    /// A picture button: its picture, which a click opens large, over a full-width button
    /// with its label, which presses it; its picture as wide as its unit and as tall as its shape has it, PICTURE_TALL
    /// times its width at most.
    #[allow(clippy::too_many_arguments)]
    fn picture_unit(
        &mut self,
        ask: &AskRef,
        version: &client_core::wire::types::InboxVersion,
        number: usize,
        name: &str,
        label: &str,
        width: f32,
        press: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let listed = inboxask::picture(version, name);
        let (w, h) = listed
            .map(|p| (p.width.clone().flatten().and_then(|w| w.as_i64()).unwrap_or(4) as f32, p.height.clone().flatten().and_then(|h| h.as_i64()).unwrap_or(3) as f32))
            .unwrap_or((4., 3.));
        let tall = (width * (h.max(1.) / w.max(1.))).min(width * PICTURE_TALL);
        let path = self.register_picture(&ask.host, &ask.ask.id, number, name);
        let drawn = self.inbox_inputs.ready.contains(&path).then(|| path.clone());
        let thumb = self.ask_thumbnail(ask, number, name.to_owned(), drawn.clone(), PictureLabel::Button(label.to_owned()), gpui::size(px(width), px(tall)), cx);
        let here = drawn.is_some();
        let opens = path.to_string_lossy().into_owned();
        div().flex().flex_col().gap(px(6.)).w(px(width))
            .child(
                div().id(gpui::SharedString::from(format!("picture-{}-{name}", ask.ask.id))).w_full().h(px(tall)).rounded(px(10.))
                    .border_1().border_color(theme.border).bg(theme.foreground.opacity(0.06))
                    .flex().items_center().justify_center()
                    .child(thumb).when(here, |d| d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.open_ask_picture(&opens, window, cx))))
                    ,
            )
            .child(press)
            .into_any_element()
    }

    /// One of an ask's pictures opened large, ← → through that ask's (as a click on one in its body does).
    fn open_ask_picture(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let among = ASK_PICTURES.with_borrow(|all| {
            all.get(&window.window_handle().window_id())
                .and_then(|(_, asks)| asks.values().find(|p| p.iter().any(|q| q == path)).cloned())
        });
        let paths = among.unwrap_or_else(|| vec![path.to_owned()]);
        let items = super::lightbox::files(&paths);
        let at = paths.iter().position(|p| p == path).unwrap_or(0);
        if let Some(me) = items.get(at).cloned() {
            self.open_picture_among(&me, Some(items), None, window, cx);
        }
    }

    /// What the Inbox's search is for and the tint its matches are shaded in (found.match, as the sidebar's), while
    /// it's searched (BaudeInternal#471).
    fn inbox_found(&self, cx: &gpui::App) -> Option<(String, gpui::Hsla)> {
        let query = self.view.inbox_query.trim();
        (!query.is_empty()).then(|| (query.to_owned(), frontend_gpui::theme::token_or("found.match", gpui::hsla(0.13, 1., 0.5, 0.3), cx)))
    }

    /// Asks or Pictures, kept for next time.
    fn inbox_show_pictures(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.view.inbox_pictures == on {
            return;
        }
        self.view.inbox_pictures = on;
        self.save_setting(|s| s.inbox_view = Some(if on { "pictures" } else { "asks" }.to_owned()));
        cx.notify();
    }

    /// The Inbox's Pictures (GalleryTile): under each day's heading, as many to a row as fit
    /// (each at least GALLERY_TILE wide, GALLERY_ROW at most), each picture cropped to one shape, its ask's title under
    /// it and who asked and when; the picture opens large among the gallery's, the words open the ask.
    fn inbox_gallery(&mut self, inbox: &inbox::Inbox, now: f64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let days = inbox::gallery(inbox, now);
        if days.is_empty() {
            let filtered = !self.view.inbox_query.trim().is_empty() || !self.view.inbox_bots.is_empty() || !self.view.inbox_hosts.is_empty();
            let empty = say(if filtered { "find.no_matches" } else { "inbox.no_pictures" }, &[]);
            return div().w_full().pt(px(80.)).text_center().text_color(theme.muted_foreground).child(frontend_gpui::words::words("inbox-empty", empty)).into_any_element();
        }
        // (as wide as it's laid out, measured as it's drawn)
        // (not laid out yet: about what it'll be, so its pictures aren't read for tiles of no width first)
        let wide = Some(self.inbox_inputs.gallery_width.get()).filter(|w| *w > 0.).unwrap_or((GALLERY_TILE + GALLERY_GAP) * GALLERY_ROW as f32);
        let per_row = (((wide + GALLERY_GAP) / (GALLERY_TILE + GALLERY_GAP)).floor() as usize).clamp(1, GALLERY_ROW);
        let tile_w = ((wide - GALLERY_GAP * (per_row - 1) as f32) / per_row as f32).max(80.);
        // (the pictures here, in the gallery's order: one clicked opens large, ← → through them all)
        let mut kept_all: Vec<String> = Vec::new();
        let found = self.inbox_found(cx);
        let mut col = div().flex().flex_col().gap(px(10.)).w_full();
        for (d, day) in days.iter().enumerate() {
            col = col.child(div().when(d > 0, |e| e.pt(px(14.))).font_weight(FontWeight::BOLD).child(day.label.clone()));
            for (r, chunk) in day.pictures.chunks(per_row).enumerate() {
                let mut row = div().flex().gap(px(GALLERY_GAP));
                for (i, (ask, preview)) in chunk.iter().enumerate() {
                    let number = ask.ask.versions.len().max(1);
                    let path = self.register_picture(&ask.host, &ask.ask.id, number, &preview.name);
                    let drawn = self.inbox_inputs.ready.contains(&path).then(|| path.clone());
                    let thumb = self.ask_thumbnail(ask, number, preview.name.clone(), drawn.clone(), PictureLabel::Gallery(preview.alt.to_string()), gpui::size(px(tile_w), px(tile_w * 10. / 16.)), cx);
                    let here = drawn.is_some();
                    kept_all.push(path.to_string_lossy().into_owned());
                    let id = format!("gallery-{d}-{r}-{i}");
                    let opens = ask.item();
                    let shown = path.to_string_lossy().into_owned();
                    let pic = div().id(gpui::SharedString::from(format!("{id}-pic"))).w(px(tile_w)).h(px(tile_w * 10. / 16.)).mb(px(4.))
                        .rounded(px(8.)).bg(theme.foreground.opacity(0.06))
                        .flex().items_center().justify_center()
                        .child(thumb).when(here, |e| e.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let paths = this.inbox_inputs.gallery_paths.clone();
                                let items = super::lightbox::files(&paths);
                                let at = paths.iter().position(|p| *p == shown).unwrap_or(0);
                                if let Some(me) = items.get(at).cloned() {
                                    this.open_picture_among(&me, Some(items), None, window, cx);
                                }
                            })))
                        ;
                    let title = Some(ask.title()).filter(|t| !t.is_empty()).unwrap_or_else(|| ask.asker.clone());
                    let when = inbox::clock_when(ask.ask.at.as_f64().unwrap_or(0.0), now);
                    let words = div().id(gpui::SharedString::from(format!("{id}-words"))).w(px(tile_w)).flex().flex_col().gap(px(2.)).cursor_pointer()
                        .child(div().flex().font_weight(FontWeight::BOLD).child(super::fade_text::fade_text_found(title.clone(), found.clone())))
                        .child(div().truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(format!("{} · {when}", ask.asker)))
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(title.clone()).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.open_ask(opens.clone(), cx)));
                    row = row.child(div().flex().flex_col().gap(px(2.)).child(pic).child(words));
                }
                col = col.child(row);
            }
        }
        self.inbox_inputs.gallery_paths = kept_all;
        let width = std::rc::Rc::clone(&self.inbox_inputs.gallery_width);
        let _ = window;
        div().w_full()
            .on_children_prepainted(move |bounds, window, _| {
                if let Some(b) = bounds.first() {
                    let w = f32::from(b.size.width);
                    if (width.get() - w).abs() > 0.5 {
                        width.set(w);
                        window.on_next_frame(|window, _| window.refresh());
                    }
                }
            })
            .child(col)
            .into_any_element()
    }
}

/// A picture button's number, in a circle, as its preview and its plain button have it.
fn number_badge(n: usize, theme: &gpui_kit::Theme) -> gpui::Div {
    div().flex_none().size(px(20.)).rounded_full().flex().items_center().justify_center()
        .bg(theme.foreground.opacity(0.75)).text_color(theme.background).text_size(px(11.)).font_weight(FontWeight::BOLD)
        .child(n.to_string())
}
