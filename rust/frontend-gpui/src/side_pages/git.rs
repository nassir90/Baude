//! The Git page (schema/ui/Git.panel.json): the open chat's branches' history as a dense log with lanes, and under it a
//! dock with a commit's files as diffs and what it says; the branches and the pull requests the chat touches over the
//! log, or beside it once the panel's wide. What it reads and says is client_core::side_panel::git's (GitView). A view
//! of its own (GitPage), given the chat it's for and a way to its host: Baude's side panel's open chat over the network,
//! Record's right panel's chat read beside the notes, on this machine's host.

mod branches;
mod dock;
mod log;
mod split;

use std::{
    hash::Hash,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    side_panel::git::{
        self as core, Ask, GitRef, GitView, Pull, Shown, Target, lanes,
        text::{self, Tone},
    },
};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, Hsla, InteractiveElement, InteractiveText, IntoElement,
    ListState, ParentElement, Pixels, Point, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement,
    Styled, StyledText, Window, anchored, deferred, div, point, prelude::FluentBuilder, px,
};
use gpui_kit::{ActiveTheme, Disableable, Selectable, Theme, input::InputState, press::{OpensOnPress as _, PicksOnRelease as _}, switch::Switch, tooltip::Tooltip};

use split::Split;

use super::widgets;
use crate::{
    faces::{self, hex},
    skin::Skin,
    ui::{Metrics, column, flat, icon, row},
};

/// From this wide the branches and pull requests have a column of their own.
const WIDE: f32 = 720.;
/// From this wide all the header says is on its one line.
const ROOMY: f32 = 560.;

/// The list open over the page.
#[derive(Clone, PartialEq)]
enum Menu {
    Branches,
    /// Who's pictured, and where they were clicked.
    People(Point<Pixels>, Vec<core::Who>, gpui::FocusHandle),
}

/// What the page keeps while another is shown.
struct State {
    view: GitView,
    menu: Option<Menu>,
    /// The log's rows as last drawn, and their list (only those in sight are drawn).
    log: Arc<core::Log>,
    rows: Option<ListState>,
    pulls: ScrollHandle,
    /// The branch list's search.
    search: Option<Entity<InputState>>,
    /// The commit whose files are all listed (else the first of them).
    all_files: Option<String>,
    diff: dock::DiffView,
    toasts: Vec<(String, Instant)>,
    scene: Option<Vec<String>>,
    /// Authors' pictures' files (None: not kept, till more's read).
    pictures: std::collections::HashMap<String, Option<Arc<client_core::encoded::Encoded>>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            view: GitView::default(),
            menu: None,
            log: Arc::default(),
            rows: None,
            pulls: ScrollHandle::new(),
            search: None,
            all_files: None,
            diff: dock::DiffView::default(),
            toasts: Vec::new(),
            scene: None,
            pictures: Default::default(),
        }
    }
}

/// How the page's requests reach a host: the request sent to the host named, its reply as a future (run on the
/// window's network runtime by whoever gives it).
pub type Link = Rc<dyn Fn(String, core::GitRequest) -> BoxFuture<'static, core::GitReply>>;

/// What the page is shown for: the chat (its host, session and folder), a count that changes as the chat goes on (its
/// history read again then), whether Auto-fix is on for it, whether it's a Claude Desktop chat, its host's home folder.
#[derive(Clone, Default)]
pub struct GitChat {
    pub revision: Option<core::Revision>,
    pub target: Option<Target>,
    pub went_on: Option<u64>,
    pub autofix: bool,
    pub desktop: bool,
    pub home: Option<String>,
}

/// The Git page: what it keeps (State), how it reaches hosts, what its window last gave it.
pub struct GitPage {
    state: State,
    link: Link,
    /// "Show in the chat" on a commit the chat made: the chat scrolled to the tool that made it (false: it's further
    /// up than what's read in). None: the window has no chat to show it in.
    jump: Option<Rc<dyn Fn(&str, &mut App) -> bool>>,
    chat: GitChat,
    width: f32,
    skin: Option<Rc<Skin>>,
    metrics: Option<Metrics>,
    /// How its parts share the room (split), as they're remembered.
    shares: std::collections::BTreeMap<String, f64>,
    /// Those dragged since they were last saved.
    dragged: std::collections::BTreeMap<String, f64>,
    settings: Option<client_core::state::SettingsFile>,
    saving: Option<gpui::Task<()>>,
}

impl GitPage {
    pub fn new(link: Link, jump: Option<Rc<dyn Fn(&str, &mut App) -> bool>>) -> Self {
        Self {
            state: State::default(),
            link,
            jump,
            chat: GitChat::default(),
            width: super::PANEL_WIDTH,
            skin: None,
            metrics: None,
            shares: Default::default(),
            dragged: Default::default(),
            settings: None,
            saving: None,
        }
    }

    /// What it's drawn for next (the chat, the panel's width, the skin and sizes, the scenes' asks), the history read
    /// for a chat it wasn't showing or that's gone on.
    pub fn show(
        &mut self,
        mut chat: GitChat,
        width: f32,
        skin: &Rc<Skin>,
        metrics: Metrics,
        scene: &[String],
        cx: &mut Context<Self>,
    ) {
        if self.state.scene.is_none() {
            self.state.scene = Some(scene.iter().filter(|a| a.starts_with("git-")).cloned().collect());
        }
        if self.chat.target != chat.target {
            // (a list open, or a branch searched for, was another chat's)
            (self.state.menu, self.state.search) = (None, None);
        }
        let asks = self.state.view.show_requested(chat.target.as_ref(), chat.went_on, chat.revision.take());
        self.read_shares();
        self.chat = chat;
        self.width = width;
        self.skin = Some(skin.clone());
        self.metrics = Some(metrics);
        if !asks.is_empty() {
            send(self, asks, cx);
        }
    }

    /// Signal's links: a commit or branch the pointer is on in the chat lit here, or None.
    pub fn hover(&mut self, r: Option<GitRef>, cx: &mut Context<Self>) {
        if self.state.view.hover(r) {
            cx.notify();
        }
    }
}

impl Render for GitPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match (self.skin.clone(), self.metrics) {
            (Some(skin), Some(metrics)) => render(self, &skin, metrics, window, cx),
            _ => div().into_any_element(),
        }
    }
}

/// The count GitChat.went_on wants, from what changes as a chat goes on.
pub fn went_on(what: impl Hash) -> u64 {
    crate::ui::hash(what)
}

/// A request's reply, from the network's runtime, taken in by the view on the window's thread.
fn send(page: &mut GitPage, asks: Vec<Ask>, cx: &mut Context<GitPage>) {
    for ask in asks {
        let token = ask.token;
        let reply = (page.link)(ask.host, ask.request);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |page, cx| {
                let asks = page.state.view.took(token, reply);
                page.state.pictures.retain(|_, p| p.is_some());
                send(page, asks, cx);
                scene_step(page, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

/// The scenes' asks, one at a time once what the one before read is in: --scene git-open:SHA (a commit in the dock,
/// what it says and changed), git-whole:SHA (its whole diff), git-every-file:SHA (every file it changed listed), git-diff:SHA[:PATH] (a file's diff, its first's if none's said), git-pull:N (a pull request), git-close,
/// git-people:X:Y (its people's names, as if clicked there), git-share:DIVIDER:SHARE (a divider as if dragged: pulls_over_log, column, pulls_in_column, dock), git-merge:SHA, git-more:N (Show more pressed N times), git-every, git-pick:A,B, git-branches (the branch list open).
fn scene_step(page: &mut GitPage, cx: &mut Context<GitPage>) {
    loop {
        let state = &mut page.state;
        if state.view.reading || state.view.page.is_none() {
            return;
        }
        let Some(next) = state
            .scene
            .as_mut()
            .filter(|s| !s.is_empty())
            .map(|s| s.remove(0))
        else {
            return;
        };
        let (what, arg) = next.split_once(':').unwrap_or((&next, ""));
        let asks = match what {
            "git-open" | "git-diff" => {
                let (sha, path) = arg.split_once(':').map_or((arg, None), |(sha, path)| (sha, Some(path)));
                let mut asks = state.view.open_card(sha);
                asks.extend(path.into_iter().flat_map(|p| state.view.open_tab(core::Tab::File(p.to_owned()))));
                if what == "git-diff" && path.is_none() && let Some(scene) = state.scene.as_mut() {
                    scene.insert(0, "git-first-file".into());
                }
                asks
            }
            "git-people" => {
                let who = state.view.card.as_ref().and_then(|c| c.card.as_ref()).map(GitView::card_people);
                let Some(who) = who else {
                    state.scene.get_or_insert_default().insert(0, next);
                    return;
                };
                let (x, y) = arg.split_once(':').unwrap_or_default();
                let at = |v: &str| px(v.parse().unwrap_or(0.));
                state.menu = Some(Menu::People(point(at(x), at(y)), who, cx.focus_handle()));
                Vec::new()
            }
            "git-share" => {
                if let Some((which, share)) = arg.split_once(':') {
                    page.shares.insert(which.to_owned(), share.parse().unwrap_or(0.5));
                }
                Vec::new()
            }
            "git-whole" => {
                let mut asks = state.view.open_card(arg);
                asks.extend(state.view.open_tab(core::Tab::All));
                asks
            }
            "git-first-file" => match state.view.card.as_ref().map(|c| c.card.as_ref().and_then(|c| c.files.first())) {
                Some(Some(first)) => {
                    let tab = core::Tab::File(first.path.clone());
                    state.view.open_tab(tab)
                }
                // (once the commit's read)
                _ => {
                    state.scene.get_or_insert_default().insert(0, next);
                    return;
                }
            },
            "git-pull" => {
                let lists = state.view.lists();
                let pull = lists.pulls.iter().find(|(p, _)| p.number.to_string() == arg);
                match pull {
                    Some((p, _)) => state.view.open_pull(p),
                    // (once GitHub's said which there are)
                    None if state.view.pulls.is_none() => {
                        state.scene.get_or_insert_default().insert(0, next);
                        return;
                    }
                    None => Vec::new(),
                }
            }
            "git-close" => {
                state.view.close_dock();
                Vec::new()
            }
            "git-merge" => state.view.toggle_merge(arg),
            "git-more" => {
                let left = arg.parse::<usize>().unwrap_or(1).saturating_sub(1);
                if left > 0 && let Some(scene) = state.scene.as_mut() {
                    scene.insert(0, format!("git-more:{left}"));
                }
                state.view.show_more()
            }
            "git-every-file" => {
                state.all_files = Some(arg.to_owned());
                state.view.open_card(arg)
            }
            "git-every" => state.view.set_every(true),
            "git-pick" => state.view.pick(arg.split(',').map(str::to_owned).collect()),
            "git-branches" => {
                state.menu = Some(Menu::Branches);
                Vec::new()
            }
            _ => Vec::new(),
        };
        let waiting = !asks.is_empty();
        send(page, asks, cx);
        if waiting {
            return;
        }
    }
}

/// What the page's parts are drawn with.
struct Look {
    theme: Theme,
    skin: Rc<Skin>,
    metrics: Metrics,
    /// A row's height, in every list here.
    line: f32,
    /// In from the panel's end (widgets::inset_end).
    end: f32,
    wide: bool,
    roomy: bool,
    accent: Hsla,
    added: Hsla,
    removed: Hsla,
    chat: Hsla,
}

impl Look {
    fn new(skin: &Rc<Skin>, metrics: Metrics, width: f32, cx: &App) -> Self {
        let theme = cx.theme();
        let seen = |c| crate::theme::seen_on(c, theme.background, theme.foreground);
        let token = |path, fallback| seen(crate::theme::token_or(path, hex(fallback), cx));
        let chat = hex(lanes::chat());
        Self {
            theme: cx.theme().clone(),
            skin: Rc::clone(skin),
            metrics,
            line: (metrics.body * 1.85).round(),
            end: widgets::inset_end(cx),
            wide: width >= WIDE,
            roomy: width >= ROOMY,
            accent: seen(crate::theme::accent_text(cx)),
            added: token("diff.added", "#26a269"),
            removed: token("diff.removed", "#c01c28"),
            // (lighter in dark, for its words)
            chat: seen(if theme.mode.is_dark() { crate::theme::accent_ink(chat, true) } else { chat }),
        }
    }

    /// A colour the same in light and dark, as words can be read in it on either.
    fn ink(&self, color: &str) -> Hsla {
        let c = crate::theme::accent_ink(hex(color), self.theme.mode.is_dark());
        crate::theme::seen_on(c, self.theme.background, self.theme.foreground)
    }

    fn tone(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Added => self.added,
            Tone::Removed => self.removed,
        }
    }

    /// A row picked, and one under the pointer.
    fn picked(&self) -> Hsla {
        self.theme.primary.opacity(0.18)
    }

    fn hovered(&self) -> Hsla {
        self.theme.foreground.opacity(0.06)
    }

    /// A title that wraps where it's long, and is cut past that many lines: level with what's beside it on a row's line.
    fn title(&self, title: impl Into<SharedString>, lines: usize) -> Div {
        let line = (self.metrics.body * 1.35).round();
        div()
            .flex_1()
            .min_w_0()
            .py(px(((self.line - line) / 2.).max(0.)))
            .line_height(px(line))
            .whitespace_normal()
            .line_clamp(lines)
            .text_ellipsis()
            .child(title.into())
    }

    /// A row of a list: its words cut short, never wrapped.
    fn row(&self, id: impl Into<gpui::ElementId>) -> Stateful<Div> {
        row().id(id).w_full().h(px(self.line)).flex_none().px(px(8.)).gap(px(8.)).rounded(px(6.)).whitespace_nowrap()
    }

    /// A small rounded mark: a pull request's number, a branch, a tag.
    fn chip(&self) -> Div {
        row()
            .flex_none()
            .h(px((self.line * 0.74).round()))
            .px(px(7.))
            .gap(px(3.))
            .rounded_full()
            .text_size(px(self.metrics.caption))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
    }

    /// A pull request's number in the colour of where it stands; a click shows what it says in the dock.
    fn pull(&self, id: impl Into<gpui::ElementId>, pull: &Pull, tip: String, cx: &mut Context<GitPage>) -> Stateful<Div> {
        let color = text::pr_color(pull.state.as_deref()).map_or(self.theme.foreground, |c| self.ink(c));
        let closed = pull.state.as_deref() == Some("closed");
        let open = open_pull(pull, cx);
        self.chip()
            .id(id)
            .bg(color.opacity(if closed || pull.state.is_none() { 0.09 } else { 0.16 }))
            .text_color(color)
            .child(icon("links/merge.svg").size(px(self.metrics.caption)).text_color(color))
            .child(div().when(closed, |el| el.line_through()).child(pull.number.to_string()))
            .tooltip(tip_of(tip))
            .cursor_pointer()
            .on_click(move |e, window, cx| {
                cx.stop_propagation();
                open(e, window, cx);
            })
    }

    /// A line of the dock's, its links clicked open.
    fn words(&self, id: impl Into<gpui::ElementId>, line: &[text::Text]) -> AnyElement {
        let (mut said, mut styles, mut links) = (String::new(), Vec::new(), Vec::new());
        for t in line {
            let span = said.len()..said.len() + t.text.len();
            said.push_str(&t.text);
            let color = t.tone.map(|tone| self.tone(tone)).or(t.link.is_some().then_some(self.accent));
            let style = gpui::HighlightStyle {
                color: color.or(t.faint.then_some(self.theme.muted_foreground)),
                font_weight: t.bold.then_some(FontWeight::BOLD),
                ..Default::default()
            };
            styles.push((span.clone(), style));
            links.extend(t.link.clone().map(|url| (span, url)));
        }
        let (spans, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        InteractiveText::new(id, StyledText::new(said).with_highlights(styles))
            .on_click(spans, move |n, _, cx| cx.open_url(&urls[n]))
            .into_any_element()
    }

    /// Lines added and removed, each in its colour.
    fn delta(&self, added: u64, removed: u64) -> Div {
        let part = |t: text::Text| {
            let color = t.tone.map_or(self.theme.foreground, |tone| self.tone(tone));
            div().text_color(color).child(t.text)
        };
        row().flex_none().children(text::delta(added, removed).into_iter().map(part))
    }
}

fn tip_of(tip: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let tip = tip.into();
    move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
}

/// Something done to the view, and what it asks for sent.
fn act(cx: &mut Context<GitPage>, does: impl Fn(&mut GitView) -> Vec<Ask> + 'static) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |page, _, _, cx| {
        let asks = does(&mut page.state.view);
        send(page, asks, cx);
        cx.notify();
    })
}

/// A pull request put in the dock.
fn open_pull(pull: &Pull, cx: &mut Context<GitPage>) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let pull = pull.clone();
    act(cx, move |view| view.open_pull(&pull))
}

/// A list open over the page, from a place in the window (None: where it's drawn); a click anywhere else closes it.
fn popover(from: Option<Point<Pixels>>, at: Point<Pixels>, corner: gpui::Anchor, list: impl IntoElement, window: &Window, cx: &mut Context<GitPage>) -> [AnyElement; 2] {
    let all = window.viewport_size();
    let close = cx.listener(|page, _: &gpui::ClickEvent, _, cx| {
        page.state.menu = None;
        cx.notify();
    });
    let behind = div().id("git-menu-behind").w(all.width).h(all.height).occlude().on_click(close);
    let list = div().occlude().child(list).capture_key_down(cx.listener(|page, e: &gpui::KeyDownEvent, _, cx| {
        if e.keystroke.key == "escape" {
            page.state.menu = None;
            cx.stop_propagation();
            cx.notify();
        }
    }));
    [
        deferred(anchored().position(point(px(0.), px(0.))).child(behind)).with_priority(1).into_any_element(),
        deferred(anchored().when_some(from, |el, from| el.position(from)).anchor(corner).offset(at).snap_to_window_with_margin(px(8.)).child(list)).with_priority(2).into_any_element(),
    ]
}

fn render(page: &mut GitPage, skin: &Rc<Skin>, metrics: Metrics, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let look = Look::new(skin, metrics, page.width, cx);
    read_pictures(page, cx);
    let state = &mut page.state;
    // (toasts: a few seconds each)
    let shown_for = Duration::from_secs(4);
    let toasts = std::mem::take(&mut state.view.toasts);
    if !toasts.is_empty() {
        let now = Instant::now();
        state.toasts.extend(toasts.into_iter().map(|t| (t, now)));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(shown_for).await;
            let _ = this.update(cx, |page, cx| {
                page.state.pictures.retain(|_, p| p.is_some());
                cx.notify();
            });
        })
        .detach();
    }
    state.toasts.retain(|(_, at)| at.elapsed() < shown_for);
    let toast = state.toasts.last().map(|(t, _)| t.clone());
    if let Some(rows) = &state.rows {
        let top = rows.logical_scroll_top();
        state.view.scroll = core::ScrolledTo { row: top.item_ix, into: f32::from(top.offset_in_item) };
    }
    let body = match state.view.shown {
        Shown::List => workbench(page, &look, window, cx),
        Shown::Missing => missing_page(state, &look.theme, cx),
    };
    let theme = &look.theme;
    let toast = toast.map(|t| {
        let said = div()
            .px(px(14.))
            .py(px(8.))
            .rounded(px(18.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .text_color(theme.popover_foreground)
            .child(t);
        div().absolute().bottom(px(16.)).left_0().right_0().flex().justify_center().child(said)
    });
    div().relative().size_full().flex().flex_col().child(body).children(toast).into_any_element()
}

/// The page: its header, the log, the dock under it; the branches and pull requests over the log, or in a column of
/// their own.
fn workbench(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let lists = page.state.view.lists();
    let repo = page.state.view.is_repo();
    let folder = page.state.view.where_said(page.chat.home.as_deref());
    let mut main = column().relative().flex_1().min_w_0().h_full().child(header(page, look, window, cx));
    // (narrow, what the header hasn't room for: where the branch stands and Auto-fix on a line)
    if !look.roomy {
        let (stands, autofix) = (stands(&page.state.view, look), autofix(page, cx));
        if stands.is_some() || autofix.is_some() {
            let line = row().flex_none().gap(px(8.)).pl(px(12.)).pr(px(look.end)).pb(px(6.));
            main = main.child(line.child(div().flex_1().min_w_0().children(stands)).children(autofix));
        }
    }
    if repo && !folder.is_empty() {
        let line = div().px(px(12.)).pb(px(4.)).truncate().text_size(px(look.metrics.caption)).text_color(look.theme.muted_foreground);
        main = main.child(line.child(folder.clone()));
    }
    let said = page.state.view.not_a_repo().or((!repo && page.state.view.page.is_none()).then_some(folder));
    main = match said {
        Some(said) => main.child(widgets::empty(said, &look.theme)),
        None => {
            let pulls = if look.wide { None } else { branches::over(page, &lists, look, cx) };
            let log = log::log(page, look, cx);
            let lists = column().flex_1().min_h_0().children(pulls.into_iter().flatten()).child(log);
            main.child(split::shared(lists, Split::Over, cx)).children(dock::dock(page, look, window, cx))
        }
    };
    let main = split::shared(main, Split::Dock, cx);
    let side = (look.wide && repo).then(|| [branches::side(page, &lists, look, window, cx), split::grip(Split::Side, look).into_any_element()]);
    let people = people_said(page, look, window, cx);
    split::shared(div().size_full().flex().children(people.into_iter().flatten()).children(side.into_iter().flatten()).child(main), Split::Side, cx).into_any_element()
}

/// Where the branch shown stands beside the one it came from, and what it tracks where they differ.
fn stands(view: &GitView, look: &Look) -> Option<AnyElement> {
    let muted = look.theme.muted_foreground;
    let one = |s: core::Standing| {
        let ahead = (s.ahead > 0 && !s.gone).then(|| div().text_color(look.added).font_weight(FontWeight::MEDIUM).child(format!("↑{}", s.ahead)));
        let behind = (s.behind > 0 && !s.gone).then(|| format!("↓{}", s.behind));
        let of = div().min_w_0().truncate().when(s.gone, |el| el.line_through()).child(s.of);
        row().min_w_0().gap(px(4.)).children(ahead).children(behind).child(of)
    };
    let all = view.standing();
    (!all.is_empty()).then(|| {
        let line = row().id("git-stands").min_w_0().gap(px(10.)).overflow_hidden().whitespace_nowrap().text_color(muted);
        line.when(!look.roomy, |el| el.text_size(px(look.metrics.caption)))
            .tooltip(tip_of(view.info()))
            // (the first's name is the last to be cut)
            .children(all.into_iter().enumerate().map(|(n, s)| one(s).when(n == 0, |el| el.flex_none().max_w(gpui::relative(0.6)))))
            .into_any_element()
    })
}

/// The branch shown, where it stands, Auto-fix, every branch or not, and the refresh.
fn header(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let autofix = look.roomy.then(|| autofix(page, cx)).flatten();
    let picker = (!look.wide && page.state.view.is_repo()).then(|| branches::picker(page, look, window, cx));
    let state = &mut page.state;
    let (every, fetching) = (state.view.every, state.view.fetching);
    let stands = look.roomy.then(|| stands(&state.view, look)).flatten();
    let every_button = flat("git-every")
        .icon(gpui_kit::Icon::empty().path("adwaita/view-list-bullet-symbolic.svg"))
        .selected(every)
        .tooltip(say("git.show_every_branch", &[]))
        .on_click(act(cx, move |view| view.set_every(!every)));
    let refresh = flat("git-refresh")
        .when(!fetching, |b| b.icon(gpui_kit::Icon::empty().path("adwaita/view-refresh-symbolic.svg")))
        .when(fetching, |b| b.loading(true))
        .tooltip(say("git.fetch_tip", &[]))
        .on_click(act(cx, GitView::refresh));
    let every_ground = look.theme.foreground.opacity(0.1);
    row()
        .flex_none()
        .gap(px(8.))
        .pl(px(10.))
        .pr(px(look.end))
        .py(px(7.))
        .children(picker)
        .child(div().flex_1().min_w_0().children(stands))
        .children(autofix)
        .child(div().rounded(px(6.)).when(every, |el| el.bg(every_ground)).child(every_button))
        .child(refresh)
        .into_any_element()
}

/// Auto-fix's switch, where there's a pull request for it to watch.
fn autofix(page: &mut GitPage, cx: &mut Context<GitPage>) -> Option<AnyElement> {
    let (view, on) = (&page.state.view, page.chat.autofix);
    let asking = view.autofix_asking;
    let switch = || {
        Switch::new("git-autofix").checked(on).disabled(asking).tooltip(say("autofix.tip", &[])).on_click(cx.listener(
            |page, checked: &bool, _, cx| {
                let asks = page.state.view.set_autofix(*checked);
                send(page, asks, cx);
                cx.notify();
            },
        ))
    };
    view.autofix_shown(on, page.chat.desktop)
        .then(|| row().flex_none().gap(px(8.)).child(say("autofix.title", &[])).child(switch()).into_any_element())
}

/// Someone's picture set into the page (shaded_picture): their picture if it's read, else their initials on
/// Adw.Avatar's colour; round, with GTK's picture shade over it (shaded).
pub fn avatar(name: &str, picture: Option<Arc<client_core::encoded::Encoded>>, size_px: f32) -> AnyElement {
    match picture {
        Some(picture) => faces::shaded(gpui::img(crate::picture::source_in(&picture, px(size_px))).size_full().rounded_full(), size_px),
        None => faces::initials(name, size_px),
    }
}

/// People's pictures, the first (the author) in front and the others (PICTURED of them) half behind, as GitHub has them;
/// ground: what's under them, seen between one and the next. A click says who they are.
fn faces_of(id: impl Into<gpui::ElementId>, state: &mut State, who: Vec<core::Who>, size_px: f32, ground: Hsla, cx: &mut Context<GitPage>) -> Stateful<Div> {
    let (step, ring) = ((size_px * 0.6).round(), 1.5);
    let shown = who.len().min(1 + core::PICTURED);
    let mut faces: Vec<_> = who[..shown]
        .iter()
        .enumerate()
        .map(|(n, w)| {
            let face = avatar(&w.name, picture(state, &w.email), size_px);
            let face = div().absolute().top(px(-ring)).left(px(n as f32 * step - ring)).p(px(ring)).rounded_full().child(div().size(px(size_px)).child(face));
            face.when(shown > 1, |el| el.bg(ground))
        })
        .collect();
    faces.reverse();
    let at = div().id(id).relative().flex_none().h(px(size_px)).w(px(faces_wide(shown.saturating_sub(1), size_px)));
    at.cursor_pointer().children(faces).opens_on_press(false, cx.listener(move |page, _, window, cx| {
        // (the row under it isn't opened)
        cx.stop_propagation();
        // (Escape closes it)
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        page.state.menu = Some(Menu::People(window.mouse_position(), who.clone(), focus));
        cx.notify();
    }))
}

/// Who the pictures clicked are, by them: each one's picture and name, their page on GitHub a click away where their
/// account's known.
fn people_said(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> Option<[AnyElement; 2]> {
    let Some(Menu::People(at, who, focus)) = page.state.menu.clone() else { return None };
    let rows = who.into_iter().enumerate().map(|(n, w)| {
        let face = avatar(&w.name, picture(&mut page.state, &w.email), 22.);
        let row = row().id(("git-person", n)).px(px(8.)).py(px(5.)).gap(px(8.)).rounded(px(6.)).child(face).child(w.name.clone());
        let hovered = look.hovered();
        row.when_some(w.profile(), |el, url| {
            el.cursor_pointer().hover(move |el| el.bg(hovered)).tooltip(tip_of(url.clone())).on_click(move |_, _, cx| cx.open_url(&url))
        })
    });
    let list = column().track_focus(&focus).p(px(5.)).rounded(px(10.)).bg(look.theme.popover).border_1().border_color(look.theme.border).shadow_lg().children(rows)
        .picks_on_release()
        .closes_on_release({
            let page = cx.entity();
            move |_, cx| page.update(cx, |page, cx| {
                page.state.menu = None;
                cx.notify();
            })
        });
    Some(popover(Some(at), point(px(-12.), px(12.)), gpui::Anchor::TopLeft, list, window, cx))
}

fn faces_wide(co: usize, size_px: f32) -> f32 {
    size_px + co as f32 * (size_px * 0.6).round()
}

/// Someone's picture's file, if it's been read.
fn picture(state: &mut State, email: &str) -> Option<Arc<client_core::encoded::Encoded>> {
    let email = email.to_lowercase();
    if let Some(p) = state.pictures.get(&email) {
        return p.clone();
    }
    let data = core::avatars::picture_of(&email).map(|p| Arc::new(p.to_vec().into()));
    state.pictures.insert(email, data.clone());
    data
}

/// The authors' pictures not known yet read, off the window's thread; drawn as they come.
fn read_pictures(page: &mut GitPage, cx: &mut Context<GitPage>) {
    let wanted = page.state.view.pictures_wanted();
    if wanted.is_empty() {
        return;
    }
    let task = cx.background_executor().spawn(async move {
        wanted
            .into_iter()
            .filter_map(|(email, url)| core::avatars::fetch(&email, &url))
            .count()
    });
    cx.spawn(async move |this, cx| {
        if task.await > 0 {
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

fn missing_page(state: &mut State, theme: &Theme, cx: &mut Context<GitPage>) -> AnyElement {
    let dep = state.view.page.as_ref().and_then(|p| p.missing.as_ref());
    let name = dep
        .map(|d| d.name.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("Git")
        .to_owned();
    let fix = dep
        .and_then(|d| d.fix.as_ref())
        .and_then(Option::as_deref)
        .unwrap_or("")
        .to_owned();
    column()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .px(px(24.))
        .child(
            icon("adwaita/package-x-generic-symbolic.svg")
                .size(px(32.))
                .text_color(theme.muted_foreground),
        )
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::BOLD)
                .child(say("deps.not_installed", &[("dep", name.as_str().into())])),
        )
        .when(!fix.is_empty(), |el| {
            el.child(div().font_family(theme.mono_font_family.clone()).child(fix))
        })
        .child(
            gpui_kit::button::Button::new("git-again")
                .label(say("common.try_again", &[]))
                .on_click(cx.listener(|page, _, _, cx| {
                    let asks = page.state.view.load(false, None);
                    send(page, asks, cx);
                    cx.notify();
                })),
        )
        .into_any_element()
}
