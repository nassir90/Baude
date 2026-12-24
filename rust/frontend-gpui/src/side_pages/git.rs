//! The Git page (schema/ui/Git.panel.json, gitview.GitPage): the open chat's branches' history as a log with lanes and
//! authors' pictures, the branch picker, what the branch tracks and came from, Auto-fix, the pull requests the chat
//! touches, a commit's card and its diff. What it reads and says is client_core::side_panel::git's (GitView). A view of
//! its own (GitPage), given the chat it's for and a way to its host: Baude's side panel's open chat over the network,
//! Record's right panel's chat read beside the notes, on this machine's host.

use crate::faces::{self, hex};
use std::{
    hash::Hash,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    side_panel::{
        BackTo,
        git::{
            self as core, Ask, GitRef, GitView, LogRow, Pull, Shown, Target,
            lanes::{self, LaneRow},
            text::{self, ChipKind, Piece},
        },
    },
};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, App, Bounds, Context, FontWeight, Hsla, InteractiveElement, InteractiveText,
    IntoElement, ListAlignment, ListHorizontalSizingBehavior, ListOffset, ListState, ParentElement, PathBuilder,
    Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledText, TextLayout, Window, anchored, canvas, deferred,
    div, list, point, prelude::FluentBuilder, px, size, uniform_list,
};
use gpui_kit::{
    ActiveTheme, Disableable, Selectable, Theme, switch::Switch, tooltip::Tooltip,
};

use super::widgets;
use crate::{
    skin::Skin,
    ui::{Metrics, column, flat, icon, row},
};

/// What the page keeps while another is shown.
#[derive(Default)]
struct State {
    view: GitView,
    /// The branch list open, and what's chosen in it.
    menu: Option<Vec<String>>,
    /// The log's rows as last drawn, and their list (only those in sight are drawn).
    log: Arc<core::Log>,
    rows: Option<ListState>,
    pulls: ScrollHandle,
    toasts: Vec<(String, Instant)>,
    scene: Option<Vec<String>>,
    /// The panel's width, as last drawn.
    width: f32,
    /// Authors' pictures' files.
    pictures: std::collections::HashMap<String, Arc<[u8]>>,
}

/// How the page's requests reach a host: the request sent to the host named, its reply as a future (run on the
/// window's network runtime by whoever gives it).
pub type Link = Rc<dyn Fn(String, core::GitRequest) -> BoxFuture<'static, core::GitReply>>;

/// What the page is shown for: the chat (its host, session and folder), a count that changes as the chat goes on (its
/// history read again then), whether Auto-fix is on for it, whether it's a Claude Desktop chat, its host's home folder.
#[derive(Clone, Default)]
pub struct GitChat {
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
        }
    }

    /// What it's drawn for next (the chat, the panel's width, the skin and sizes, the scenes' asks), the history read
    /// for a chat it wasn't showing or that's gone on.
    pub fn show(
        &mut self,
        chat: GitChat,
        width: f32,
        skin: &Rc<Skin>,
        metrics: Metrics,
        scene: &[String],
        cx: &mut Context<Self>,
    ) {
        if self.state.scene.is_none() {
            self.state.scene = Some(scene.iter().filter(|a| a.starts_with("git-")).cloned().collect());
        }
        let mut asks = if self.state.view.target() != chat.target.as_ref() {
            self.state.view.show(chat.target.clone())
        } else {
            Vec::new()
        };
        if let Some(on) = chat.went_on {
            asks.extend(self.state.view.went_on(on));
        }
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

    /// Signal's links and Show in Git: a branch (rev), or a commit (sha) in the history of a branch that has it,
    /// highlighted; folder: another repository's.
    pub fn focus(
        &mut self,
        rev: Option<String>,
        sha: Option<String>,
        folder: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let asks = self.state.view.focus(rev, sha, folder);
        send(self, asks, cx);
        cx.notify();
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
                send(page, asks, cx);
                scene_step(page, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

/// The scenes' asks (--scene git-open:SHA, git-merge:SHA, git-diff:SHA[:PATH], git-every, git-pick:A,B,
/// git-branches), one at a time once what the one before read is in.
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
            "git-open" => state.view.open_card(arg),
            "git-merge" => state.view.toggle_merge(arg),
            "git-diff" => {
                let (sha, path) = arg
                    .split_once(':')
                    .map_or((arg, None), |(s, p)| (s, Some(p)));
                state.view.open_diff(sha, path)
            }
            // (git-more:N: Show more pressed N times)
            "git-more" => {
                let left = arg.parse::<usize>().unwrap_or(1).saturating_sub(1);
                if left > 0 && let Some(scene) = state.scene.as_mut() {
                    scene.insert(0, format!("git-more:{left}"));
                }
                state.view.show_more()
            }
            "git-every" => state.view.set_every(true),
            "git-pick" => state.view.pick(arg.split(',').map(str::to_owned).collect()),
            "git-branches" => {
                state.menu = Some(
                    state
                        .view
                        .page
                        .as_ref()
                        .map(|p| p.picked.clone())
                        .unwrap_or_default(),
                );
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

fn render(
    page: &mut GitPage,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<GitPage>,
) -> AnyElement {
    let theme = cx.theme().clone();
    read_pictures(page, cx);
    let home = page.chat.home.clone();
    let on = page.chat.autofix;
    let desktop = page.chat.desktop;
    // (toasts: a few seconds each)
    let toasts = std::mem::take(&mut page.state.view.toasts);
    if !toasts.is_empty() {
        let now = Instant::now();
        page.state
            .toasts
            .extend(toasts.into_iter().map(|t| (t, now)));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
    page.state
        .toasts
        .retain(|(_, at)| at.elapsed() < Duration::from_secs(4));
    let width = page.width;
    let state = &mut page.state;
    state.width = width;
    if let Some(rows) = &state.rows {
        let top = rows.logical_scroll_top();
        state.view.scroll = core::ScrolledTo { row: top.item_ix, into: f32::from(top.offset_in_item) };
    }
    let body = match state.view.shown {
        Shown::List => list_page(
            state,
            metrics,
            home.as_deref(),
            on,
            desktop,
            window,
            &theme,
            cx,
        ),
        Shown::Card => card_page(state, skin, metrics, &theme, cx),
        Shown::Diff => diff_page(state, metrics, &theme, cx),
        Shown::Missing => missing_page(state, &theme, cx),
    };
    let toast = page.state.toasts.last().map(|(t, _)| t.clone());
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .child(body)
        .when_some(toast, |el, t| {
            el.child(
                div()
                    .absolute()
                    .bottom(px(16.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(18.))
                            .bg(theme.popover)
                            .border_1()
                            .border_color(theme.border)
                            .shadow_lg()
                            .text_color(theme.popover_foreground)
                            .child(t),
                    ),
            )
        })
        .into_any_element()
}

// ------------------------------------------------------------------------------------------- lines as text --

/// A line's pieces as one wrapping text: its words, the chips' and pills' places (bytes, for their patches) and its
/// links (bytes, url).
struct Rich {
    text: String,
    highlights: Vec<(Range<usize>, gpui::HighlightStyle)>,
    patches: Vec<(Range<usize>, Patch)>,
    links: Vec<(Range<usize>, String)>,
}

#[derive(Clone)]
enum Patch {
    Chip(ChipKind),
    Pill(Option<String>),
}

fn chip_color(kind: ChipKind, theme: &Theme) -> Hsla {
    match kind {
        ChipKind::Tag => hex("#c88800"),
        ChipKind::Chat => hex("#7f77dd"),
        ChipKind::Remote => theme.foreground.opacity(0.7),
        ChipKind::Local | ChipKind::Head => theme.link,
    }
}

fn rich(line: &[Piece], theme: &Theme) -> Rich {
    let mut out = Rich {
        text: String::new(),
        highlights: Vec::new(),
        patches: Vec::new(),
        links: Vec::new(),
    };
    for piece in line {
        let start = out.text.len();
        match piece {
            Piece::Text(t) => {
                out.text.push_str(&t.text);
                let r = start..out.text.len();
                let mut style = gpui::HighlightStyle::default();
                if t.bold {
                    style.font_weight = Some(FontWeight::BOLD);
                }
                if let Some(c) = t.color {
                    style.color = Some(hex(c));
                }
                if t.faint {
                    style.fade_out = Some(0.3);
                }
                if let Some(link) = &t.link {
                    style.color = Some(theme.link);
                    out.links.push((r.clone(), link.clone()));
                }
                if style != gpui::HighlightStyle::default() && !r.is_empty() {
                    out.highlights.push((r, style));
                }
            }
            Piece::Chip { text, kind } => {
                // (thin spaces: the patch's margins)
                out.text.push_str(&format!("\u{2009}{text}\u{2009}"));
                let r = start..out.text.len();
                out.highlights.push((
                    r.clone(),
                    gpui::HighlightStyle {
                        color: Some(chip_color(*kind, theme)),
                        font_weight: (*kind == ChipKind::Head).then_some(FontWeight::BOLD),
                        ..Default::default()
                    },
                ));
                out.patches.push((r, Patch::Chip(*kind)));
            }
            Piece::Pill(p) => {
                // (the logo's place, then the number)
                out.text
                    .push_str(&format!("\u{2003}\u{2009}{}\u{2009}", p.number));
                let r = start..out.text.len();
                let color = text::pr_color(p.state.as_deref()).map(hex);
                out.highlights.push((
                    r.clone(),
                    gpui::HighlightStyle {
                        color,
                        strikethrough: (p.state.as_deref() == Some("closed")).then(|| {
                            gpui::StrikethroughStyle {
                                thickness: px(1.),
                                color,
                            }
                        }),
                        ..Default::default()
                    },
                ));
                out.patches.push((r.clone(), Patch::Pill(p.state.clone())));
                out.links.push((r, p.url.clone()));
            }
        }
    }
    out
}

/// A line drawn: its text (links clickable), its chips' and pills' patches behind it (refkinds.LinkLabel).
fn rich_text(id: SharedString, line: &[Piece], lines: Option<usize>, theme: &Theme) -> AnyElement {
    let r = rich(line, theme);
    let styled = StyledText::new(r.text.clone()).with_highlights(r.highlights.clone());
    let layout = styled.layout().clone();
    let urls: Vec<String> = r.links.iter().map(|(_, u)| u.clone()).collect();
    let ranges: Vec<Range<usize>> = r.links.iter().map(|(r, _)| r.clone()).collect();
    let mut text = InteractiveText::new(id, styled);
    if !ranges.is_empty() {
        text = text.on_click(ranges, move |ix, _, cx| {
            if let Some(url) = urls.get(ix) {
                cx.open_url(url);
            }
        });
    }
    let fg = theme.foreground;
    let primary = theme.primary;
    let patches = r.patches;
    let mut wrap = div().relative().w_full().min_w_0();
    if let Some(n) = lines {
        wrap = wrap.line_clamp(n).text_ellipsis();
    }
    if patches.is_empty() {
        return wrap.child(text).into_any_element();
    }
    wrap.child(
        canvas(
            |_, _, _| (),
            move |_, _, window, cx| paint_patches(&layout, &patches, fg, primary, window, cx),
        )
        .absolute()
        .size_full(),
    )
    .child(text)
    .into_any_element()
}

fn paint_patches(
    layout: &TextLayout,
    patches: &[(Range<usize>, Patch)],
    fg: Hsla,
    primary: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let line_h = layout.line_height();
    for (r, patch) in patches {
        let (Some(a), Some(b)) = (
            layout.position_for_index(r.start),
            layout.position_for_index(r.end),
        ) else {
            continue;
        };
        // (on one line: a chip never breaks; one cut off by the second line's end isn't drawn)
        if (a.y - b.y).abs() > px(1.) || b.x <= a.x {
            continue;
        }
        let h = line_h * 0.82;
        let top = a.y + (line_h - h) / 2.;
        let (color, alpha) = match patch {
            Patch::Chip(ChipKind::Tag) => (hex("#c88800"), 0.16),
            Patch::Chip(ChipKind::Chat) => (hex("#7f77dd"), 0.18),
            Patch::Chip(ChipKind::Remote) => (fg, 0.08),
            Patch::Chip(_) => (primary, 0.14),
            Patch::Pill(state) => (
                text::pr_color(state.as_deref()).map_or(crate::theme::accent_text(cx), hex),
                if matches!(state.as_deref(), None | Some("closed")) {
                    0.09
                } else {
                    0.16
                },
            ),
        };
        let bounds = Bounds::new(point(a.x, top), size(b.x - a.x, h));
        window.paint_quad(gpui::fill(bounds, color.opacity(alpha)).corner_radii(px(4.)));
        if let Patch::Pill(state) = patch {
            let s = h * 0.72;
            let logo = Bounds::new(point(a.x + px(4.), top + (h - s) / 2.), size(s, s));
            let c = text::pr_color(state.as_deref()).map_or(crate::theme::accent_text(cx), hex);
            let _ = window.paint_svg(
                logo,
                "links/merge.svg".into(),
                None,
                gpui::TransformationMatrix::unit(),
                c,
                cx,
            );
        }
    }
}

// ------------------------------------------------------------------------------------------------- the log --

/// A row's slice of the commit graph (GitLane): its lanes, a dot level with its picture's middle.
fn lane(lane: &LaneRow, cols: usize, chat: bool, dim: bool, mid: f32) -> AnyElement {
    let lane = lane.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let alpha = if dim { 0.45 } else { 1. };
            let o = bounds.origin;
            let h = f32::from(bounds.size.height);
            let mid = mid.min(h);
            let p = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
            let x = lanes::x;
            let xc = x(lane.col);
            let stroke = |window: &mut Window, x1: f32, y1: f32, x2: f32, y2: f32, id: usize| {
                let mut b = PathBuilder::stroke(px(1.6));
                b.move_to(p(x1, y1));
                if (x1 - x2).abs() < 0.1 {
                    b.line_to(p(x2, y2));
                } else {
                    let m = (y1 + y2) / 2.;
                    b.cubic_bezier_to(p(x2, y2), p(x1, m), p(x2, m));
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, hex(lanes::color(id)).opacity(alpha));
                }
            };
            for &(c, id) in &lane.through {
                stroke(window, x(c), 0., x(c), h, id);
            }
            for &(c, id) in &lane.into {
                stroke(window, x(c), 0., xc, mid, id);
            }
            for &(c, id) in &lane.out {
                stroke(window, xc, mid, x(c), h, id);
            }
            let dot = if chat {
                hex(lanes::chat())
            } else {
                hex(lanes::color(lane.id))
            };
            let b = Bounds::new(p(xc - 4., mid - 4.), size(px(8.), px(8.)));
            window.paint_quad(gpui::fill(b, dot.opacity(alpha)).corner_radii(px(4.)));
        },
    )
    .w(px(lanes::width(cols)))
    .flex_none()
    .into_any_element()
}

/// Someone's picture set into the page (shaded_picture): their picture if it's read, else their initials on
/// Adw.Avatar's colour; round, with GTK's picture shade over it (shaded).
pub fn avatar(name: &str, picture: Option<Arc<[u8]>>, size_px: f32) -> AnyElement {
    match picture {
        Some(picture) => faces::shaded(gpui::img(crate::picture::source_in(&picture, px(size_px))).size_full().rounded_full(), size_px),
        None => faces::initials(name, size_px),
    }
}

/// Someone's picture's file, if it's been read.
fn picture(state: &mut State, email: &str) -> Option<Arc<[u8]>> {
    let email = email.to_lowercase();
    if let Some(p) = state.pictures.get(&email) {
        return Some(Arc::clone(p));
    }
    let data: Arc<[u8]> = Arc::from(core::avatars::picture_of(&email)?.as_slice());
    state.pictures.insert(email, Arc::clone(&data));
    Some(data)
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

/// A pull request's pill on its own (the list at the top's): git's merge logo and its number, in its colour.
fn pull_pill(p: &Pull, metrics: Metrics, theme: &Theme) -> AnyElement {
    let color = text::pr_color(p.state.as_deref()).map_or(theme.foreground, hex);
    let closed = p.state.as_deref() == Some("closed");
    row()
        .flex_none()
        .gap(px(3.))
        .pl(px(4.))
        .pr(px(5.))
        .rounded(px(4.))
        .bg(color.opacity(if closed || p.state.is_none() {
            0.09
        } else {
            0.16
        }))
        .text_color(color)
        .text_size(px(metrics.body * 0.78))
        .child(
            icon("links/merge.svg")
                .size(px(metrics.body * 0.78 * 0.9))
                .text_color(color),
        )
        .child(
            div()
                .when(closed, |el| el.line_through())
                .child(p.number.to_string()),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn list_page(
    state: &mut State,
    metrics: Metrics,
    home: Option<&str>,
    on: bool,
    desktop: bool,
    window: &mut Window,
    theme: &Theme,
    cx: &mut Context<GitPage>,
) -> AnyElement {
    let view = &state.view;
    let repo = view.is_repo();
    let fetching = view.fetching;
    let every = view.every;
    // (in from the panel's sides as every page's cards are: widgets::inset)
    let end = widgets::inset_end(cx);
    let head = row()
        .gap(px(6.))
        .pl(px(10.))
        .pr(px(end))
        .pt(px(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(theme.muted_foreground)
                .child(view.where_said(home)),
        )
        .child(
            div()
                .rounded(px(6.))
                .when(every, |el| el.bg(theme.foreground.opacity(0.1)))
                .child(
                    flat("git-every")
                        .icon(
                            gpui_kit::Icon::empty()
                                .path("adwaita/view-list-bullet-symbolic.svg"),
                        )
                        .selected(every)
                        .tooltip(say("git.show_every_branch", &[]))
                        .on_click(cx.listener(move |page, _, _, cx| {
                            let asks = page.state.view.set_every(!every);
                            send(page, asks, cx);
                            cx.notify();
                        })),
                ),
        )
        .child(
            flat("git-refresh")
                .when(!fetching, |b| {
                    b.icon(gpui_kit::Icon::empty().path("adwaita/view-refresh-symbolic.svg"))
                })
                .when(fetching, |b| b.loading(true))
                .tooltip(say("git.fetch_tip", &[]))
                .on_click(cx.listener(|page, _, _, cx| {
                    let asks = page.state.view.refresh();
                    send(page, asks, cx);
                    cx.notify();
                })),
        );
    let mut page = column().size_full().gap(px(6.)).child(head);
    if repo {
        page = page.child(picker(state, metrics, window, theme, cx));
    }
    let view = &state.view;
    let info = view.info();
    if !info.is_empty() {
        let mut lines = column().pl(px(12.)).pr(px(end));
        for (i, l) in info.iter().enumerate() {
            lines = lines.child(rich_text(format!("git-info-{i}").into(), l, None, theme));
        }
        page = page.child(lines);
    }
    if view.autofix_shown(on, desktop) {
        let asking = view.autofix_asking;
        page = page.child(
            row()
                .pl(px(12.))
                .pr(px(end))
                .gap(px(6.))
                .child(div().flex_1().child(say("autofix.title", &[])))
                .child(
                    Switch::new("git-autofix")
                        .checked(on)
                        .disabled(asking)
                        .tooltip(say("autofix.tip", &[]))
                        .on_click(cx.listener(|page, checked: &bool, _, cx| {
                            let asks = page.state.view.set_autofix(*checked);
                            send(page, asks, cx);
                            cx.notify();
                        })),
                ),
        );
    }
    let pulls = view.shown_pulls();
    let shown = state.view.log();
    let gutter = GitView::gutter(shown.cols);
    if !pulls.is_empty() {
        if state.view.pulls_top {
            state.view.pulls_top = false;
            state.pulls.set_offset(point(px(0.), px(0.)));
        }
        let repo_name = state.view.page.as_ref().and_then(|p| p.repo.clone());
        // (as tall as its rows, up to PULLS_SHOWN; with more, half the last of those shows)
        // (each row one line or two, as its title wraps in the text's width, about)
        let line_h = f32::from(window.line_height());
        let font = f32::from(window.text_style().font_size.to_pixels(window.rem_size()));
        let width = (state.width - 16. - gutter - core::ROW_GAP - 2. - end).max(80.);
        let row_h = |p: &Pull| {
            let lines = if p.title.chars().count() as f32 * font * 0.5 > width {
                2.
            } else {
                1.
            };
            lines * line_h + 4.
        };
        let tall = (pulls.len() > core::PULLS_SHOWN).then(|| {
            pulls[..core::PULLS_SHOWN - 1]
                .iter()
                .map(row_h)
                .sum::<f32>()
                + row_h(&pulls[core::PULLS_SHOWN - 1]) / 2.
        });
        let mut list = column()
            .id("git-pulls")
            .track_scroll(&state.pulls)
            .overflow_y_scroll()
            .when_some(tall, |el, t| el.max_h(px(t)));
        for (i, p) in pulls.iter().enumerate() {
            let url = p.url.clone();
            let tip = format!("{}\n{}", text::pr_title(p, repo_name.as_deref()), p.url);
            list = list.child(
                div()
                    .id(SharedString::from(format!("git-pull-{i}")))
                    .flex()
                    .items_start()
                    .gap(px(core::ROW_GAP))
                    .pl(px(2.))
                    .pr(px(end))
                    .py(px(2.))
                    .cursor_pointer()
                    .hover(|el| el.bg(theme.foreground.opacity(0.05)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(
                        div()
                            .w(px(gutter))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .pt(px(f32::from(window.line_height()) * 0.12))
                            .child(pull_pill(p, metrics, theme)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(p.title.clone()),
                    ),
            );
        }
        page = page.child(list);
    }
    if repo || state.view.page.is_some() {
        page = page.child(log(state, shown, metrics, theme, cx));
    }
    page.into_any_element()
}

fn picker(
    state: &mut State,
    metrics: Metrics,
    window: &mut Window,
    theme: &Theme,
    cx: &mut Context<GitPage>,
) -> AnyElement {
    let (name, more, tip) = state.view.picker();
    let button = div()
        .id("git-picker")
        .ml(px(10.))
        .mr(px(widgets::inset_end(cx)))
        .px(px(10.))
        .h(px(34.))
        .rounded(px(6.))
        .bg(theme.foreground.opacity(0.08))
        .hover(|el| el.bg(theme.foreground.opacity(0.12)))
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(middle_cut(&name, 40)),
        )
        .children(more.map(|m| {
            div()
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(m)
        }))
        .child(div().flex_1())
        .child(icon("adwaita/pan-down-symbolic.svg").text_color(theme.foreground))
        .on_click(cx.listener(|page, _, _, cx| {
            let state = &mut page.state;
            if state.menu.is_some() {
                close_menu(page, cx);
            } else {
                state.menu = Some(
                    state
                        .view
                        .page
                        .as_ref()
                        .map(|p| p.picked.clone())
                        .unwrap_or_default(),
                );
            }
            cx.notify();
        }));
    let mut el = div().relative().child(button);
    if let Some(chosen) = state.menu.clone() {
        let viewport = window.viewport_size();
        let mut list = column()
            .id("git-branch-list")
            .p(px(6.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .rounded(px(10.))
            .bg(theme.popover)
            .shadow_lg()
            .occlude();
        for (i, b) in state
            .view
            .branch_rows(Some(&chosen))
            .into_iter()
            .enumerate()
        {
            if b.rule_before {
                list = list.child(div().mx(px(6.)).my(px(4.)).h(px(1.)).bg(theme.border));
            }
            let rev = b.rev.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("git-branch-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(b.picked, |el| el.bg(theme.primary.opacity(0.14)))
                    .hover(|el| el.bg(theme.foreground.opacity(0.08)))
                    .child(div().flex_1().whitespace_nowrap().child(b.label.clone()))
                    .child(
                        icon("adwaita/object-select-symbolic.svg")
                            .text_color(theme.foreground)
                            .when(!b.picked, |el| el.opacity(0.)),
                    )
                    .on_click(cx.listener(move |page, ev: &gpui::ClickEvent, _, cx| {
                        let m = ev.modifiers();
                        let add = m.shift || m.control || m.platform;
                        let state = &mut page.state;
                        if let Some(chosen) = state.menu.as_mut() {
                            if add {
                                if let Some(at) = chosen.iter().position(|r| *r == rev) {
                                    chosen.remove(at);
                                } else {
                                    chosen.push(rev.clone());
                                }
                            } else {
                                *chosen = vec![rev.clone()];
                            }
                        }
                        if ev.click_count() > 1 {
                            close_menu(page, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let _ = metrics;
        el = el.child(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("git-branch-backdrop")
                        .w(viewport.width)
                        .h(viewport.height)
                        .cursor_pointer().on_click(cx.listener(|page, _, _, cx| {
                            close_menu(page, cx);
                            cx.notify();
                        })),
                ),
            )
            .with_priority(1),
        );
        el = el.child(
            deferred(anchored().offset(point(px(10.), px(36.))).child(list)).with_priority(2),
        );
    }
    el.into_any_element()
}

/// The branch list closed: the branches chosen in it shown, if they're others (none chosen: those shown stay).
fn close_menu(page: &mut GitPage, cx: &mut Context<GitPage>) {
    let Some(chosen) = page.state.menu.take() else {
        return;
    };
    let asks = page.state.view.pick(chosen);
    send(page, asks, cx);
}

/// A name cut in the middle with … past most characters (the picker's: never widening the panel).
fn middle_cut(name: &str, most: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= most {
        return name.to_owned();
    }
    let head = most / 2;
    let tail = most - head - 1;
    format!(
        "{}…{}",
        chars[..head].iter().collect::<String>(),
        chars[chars.len() - tail..].iter().collect::<String>()
    )
}

/// The log's rows given to its list, where the same commit's at its top as was (what's new above it doesn't move what's
/// being read), or as the view wants it scrolled.
fn lay_rows(state: &mut State, log: Arc<core::Log>) -> ListState {
    let more = usize::from(state.view.more && state.view.is_repo());
    let count = log.rows.len() + more;
    let rows = state.rows.get_or_insert_with(|| ListState::new(0, ListAlignment::Top, px(400.))).clone();
    if !Arc::ptr_eq(&state.log, &log) || rows.item_count() != count {
        let top = rows.logical_scroll_top();
        let same = state.log.rows.get(top.item_ix).filter(|_| top.item_ix > 0 || top.offset_in_item > px(0.));
        let now = same.and_then(|was| {
            let at = |r: &LogRow| r.commit.sha == was.commit.sha;
            // (most often where it was)
            log.rows.get(top.item_ix).filter(|r| at(r)).map(|_| top.item_ix).or_else(|| log.rows.iter().position(at))
        });
        rows.reset(count);
        rows.scroll_to(ListOffset { item_ix: now.unwrap_or(0), offset_in_item: now.map_or(px(0.), |_| top.offset_in_item) });
        state.log = log;
    }
    if let Some(at) = state.view.scroll_wanted.take() {
        rows.scroll_to(ListOffset { item_ix: at.row.min(count), offset_in_item: px(at.into) });
    }
    if std::mem::take(&mut state.view.scroll_found) {
        let found = state.view.found.as_ref();
        if let Some(ix) = found.and_then(|f| state.log.rows.iter().position(|r| r.commit.sha == *f)) {
            // (a few of the commits it came after shown above it)
            rows.scroll_to(ListOffset { item_ix: ix.saturating_sub(3), offset_in_item: px(0.) });
        }
    }
    rows
}

fn log(state: &mut State, log: Arc<core::Log>, metrics: Metrics, theme: &Theme, cx: &mut Context<GitPage>) -> AnyElement {
    let rows = lay_rows(state, log);
    if state.log.rows.is_empty() {
        let none = !state.view.reading && state.view.is_repo();
        return div()
            .flex_1()
            .when(none, |el| el.child(widgets::empty(say("git.no_commits", &[]), theme)))
            .into_any_element();
    }
    list(rows, cx.processor(move |page, ix, window, cx| log_row(page, ix, metrics, window, cx)))
        .flex_1()
        .min_h_0()
        .into_any_element()
}

/// The log's row ix (after its last commit: Show more).
fn log_row(page: &mut GitPage, i: usize, metrics: Metrics, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &cx.theme().clone();
    let log = Arc::clone(&page.state.log);
    let Some(r) = log.rows.get(i) else {
        return div()
            .flex()
            .justify_center()
            .pt(px(6.))
            .pb(px(10.))
            .child(flat("git-more").label(say("git.show_more", &[])).on_click(cx.listener(|page, _, _, cx| {
                let asks = page.state.view.show_more();
                send(page, asks, cx);
                cx.notify();
            })))
            .into_any_element();
    };
    let line_h = f32::from(window.line_height());
    let font = f32::from(window.text_style().font_size.to_pixels(window.rem_size()));
    // (the first line's ink top: what the picture's top is level with, the dot at its middle)
    let ink_top = core::ROW_PAD + ((line_h - font * 0.74) / 2.).max(0.);
    let mid = ink_top + core::AVATAR / 2.;
    let (hover, found) = (page.state.view.hover.clone(), page.state.view.found.clone());
    let sha = r.commit.sha.clone();
    let lit = hover.as_deref() == Some(sha.as_str());
    let is_found = found.as_deref() == Some(sha.as_str());
    let tip = r.tip.clone();
    let who = r.who.clone();
    let when = text::full_time(r.commit.at);
    let text_col = column()
        .flex_1()
        .min_w_0()
        .py(px(core::ROW_PAD))
        .when(r.dim, |el| el.opacity(0.55))
        .child(
            div()
                .when(r.own, |el| el.font_weight(FontWeight::MEDIUM))
                .child(rich_text(
                    format!("git-line-{i}").into(),
                    &r.line,
                    Some(2),
                    theme,
                )),
        )
        .child(
            div()
                .id(SharedString::from(format!("git-meta-{i}")))
                .text_size(px(metrics.caption))
                .opacity(0.75)
                .overflow_hidden()
                .whitespace_nowrap()
                .tooltip(move |window, cx| Tooltip::new(when.clone()).build(window, cx))
                .child(rich_text(
                    format!("git-meta-t-{i}").into(),
                    &r.meta,
                    Some(1),
                    theme,
                )),
        );
    let mut line = div()
        .id(SharedString::from(format!("git-row-{i}")))
        .w_full()
        .flex()
        .flex_row()
        .gap(px(core::ROW_GAP))
        .pl(px(2.))
        .pr(px(widgets::inset_end(cx)))
        .cursor_pointer()
        .when(lit, |el| el.bg(theme.primary.opacity(0.14)))
        .when(is_found, |el| {
            el.bg(theme.primary.opacity(0.2))
                .border_l(px(3.))
                .border_color(theme.primary)
        })
        .hover(|el| el.bg(theme.foreground.opacity(0.05)))
        .tooltip(move |window, cx| Tooltip::new(format!("{tip}\n{who}")).build(window, cx))
        .child(lane(&r.lane, log.cols, r.made.is_some(), r.dim, mid))
        .child(
            div()
                .flex_none()
                .w(px(core::AVATAR))
                .pt(px(ink_top))
                .when(r.dim, |el| el.opacity(0.55))
                .child(avatar(
                    &r.commit.author,
                    picture(&mut page.state, &r.commit.email),
                    core::AVATAR,
                )),
        )
        .child(text_col)
        .on_click(cx.listener(move |page, _, _, cx| {
            let asks = page.state.view.open_card(&sha);
            send(page, asks, cx);
            cx.notify();
        }));
    if r.merge {
        let sha = r.commit.sha.clone();
        let (path, tip) = if r.opened {
            ("adwaita/pan-down-symbolic.svg", say("git.hide_merged", &[]))
        } else {
            ("adwaita/pan-end-symbolic.svg", say("git.show_merged", &[]))
        };
        line = line.child(
            div().flex().items_center().child(
                flat(SharedString::from(format!("git-merge-{i}")))
                    .icon(gpui_kit::Icon::empty().path(path))
                    .tooltip(tip)
                    .on_click(cx.listener(move |page, _, _, cx| {
                        cx.stop_propagation();
                        let asks = page.state.view.toggle_merge(&sha);
                        send(page, asks, cx);
                        cx.notify();
                    })),
            ),
        );
    }
    line.into_any_element()
}

// ------------------------------------------------------------------------------------------- a commit's card --

fn back(cx: &mut Context<GitPage>) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |_, _, cx| {
        let _ = this.update(cx, |page, cx| {
            page.state.view.back();
            cx.notify();
        });
    }
}

fn card_page(
    state: &mut State,
    skin: &Rc<Skin>,
    metrics: Metrics,
    theme: &Theme,
    cx: &mut Context<GitPage>,
) -> AnyElement {
    let Some(view) = state.view.card.clone() else {
        return div().into_any_element();
    };
    let made = state.view.made_of(&view.sha);
    let header = widgets::detail_header(
        "git-card-back",
        BackTo::Log,
        None,
        view.sha[..view.sha.len().min(9)].to_owned(),
        None,
        metrics,
        theme,
        back(cx),
    );
    let mut body = column()
        .id("git-card")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .gap(px(8.))
        .px(px(12.))
        .pb(px(12.));
    match (&view.error, &view.card) {
        (Some(e), _) => body = body.child(widgets::empty(e.clone(), theme)),
        (None, None) => body = body.child(widgets::empty(say("git.reading_commit", &[]), theme)),
        (None, Some(card)) => {
            let (title, rest) = GitView::card_title(card);
            body = body.child(div().font_weight(FontWeight::BOLD).child(title));
            let mut when = column().text_size(px(metrics.caption));
            for (i, l) in GitView::card_when(card).iter().enumerate() {
                when = when.child(rich_text(format!("git-when-{i}").into(), l, None, theme));
            }
            body = body.child(when);
            if let Some(made) = made {
                let id = made.tool_use_id.clone();
                body = body.child(
                    div().flex().child(
                        div()
                            .id("git-made")
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .bg(hex(lanes::chat()).opacity(0.18))
                            .text_color(hex(lanes::chat()))
                            .cursor_pointer()
                            .tooltip({
                                let s = made.subject.clone();
                                move |window, cx| Tooltip::new(s.clone()).build(window, cx)
                            })
                            .child(say("git.made_by_chat_show", &[]))
                            .on_click(cx.listener(move |page, _, _, cx| {
                                let jump = page.jump.clone();
                                if !id.as_deref().zip(jump).is_some_and(|(id, jump)| jump(id, cx)) {
                                    page
                                        .state
                                        .view
                                        .toasts
                                        .push(say("git.chat_further_up", &[]));
                                }
                                cx.notify();
                            })),
                    ),
                );
            }
            body = body.child(rich_text(
                "git-total".into(),
                &GitView::card_total(card),
                None,
                theme,
            ));
            if !card.files.is_empty() {
                let biggest = card
                    .files
                    .iter()
                    .map(|f| f.added.unwrap_or(0) + f.removed.unwrap_or(0))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let mut files = widgets::boxed_list(skin, metrics, theme);
                for (i, f) in card.files.iter().enumerate() {
                    let (a, r) = (f.added, f.removed);
                    let named = f.named();
                    let sha = card.sha.clone();
                    let p = f.path.clone();
                    let tip = say("git.file_diff_tip", &[("path", named.as_str().into())]);
                    let count: AnyElement = match a {
                        None => div().child(say("git.binary", &[])).into_any_element(),
                        Some(a) => rich_text(
                            format!("git-file-n-{i}").into(),
                            &text::delta(a, r.unwrap_or(0)),
                            None,
                            theme,
                        ),
                    };
                    let (a, r) = (a.unwrap_or(0), r.unwrap_or(0));
                    files = files.child(
                        div()
                            .id(SharedString::from(format!("git-file-{i}")))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(8.))
                            .py(px(4.))
                            .cursor_pointer()
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(start_cut(&named, 44)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(metrics.caption))
                                    .child(count),
                            )
                            .child(delta_bar(a, r, biggest, theme))
                            .on_click(cx.listener(move |page, _, _, cx| {
                                let asks = page.state.view.open_diff(&sha, Some(&p));
                                send(page, asks, cx);
                                cx.notify();
                            })),
                    );
                }
                body = body.child(files);
            }
            if !rest.is_empty() {
                body = body.child(div().text_size(px(metrics.caption)).child(rest));
            }
            body = body.child(
                div()
                    .text_size(px(metrics.caption))
                    .opacity(0.7)
                    .child(GitView::card_on(card)),
            );
            for (i, l) in GitView::card_prs(card).iter().enumerate() {
                body = body.child(rich_text(format!("git-card-pr-{i}").into(), l, None, theme));
            }
            let sha = card.sha.clone();
            let mut actions = row().gap(px(6.)).child(
                grey_button(
                    "git-open-diff",
                    say("git.open_diff", &[]),
                    say("git.open_diff_tip", &[]),
                    theme,
                )
                .cursor_pointer().on_click(cx.listener(move |page, _, _, cx| {
                    let asks = page.state.view.open_diff(&sha, None);
                    send(page, asks, cx);
                    cx.notify();
                })),
            );
            if let Some(url) = card.url.clone() {
                let tip = url.clone();
                actions = actions.child(
                    grey_button("git-github", say("git.github_link", &[]), tip, theme)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            body = body.child(actions);
        }
    }
    column()
        .size_full()
        .child(header)
        .child(body)
        .into_any_element()
}

/// A button as libadwaita's are: its words bold on a faint grey.
fn grey_button(
    id: &'static str,
    label: String,
    tip: String,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(16.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(theme.foreground.opacity(0.1))
        .hover(|el| el.bg(theme.foreground.opacity(0.15)))
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(label)
}

/// A path cut at its start with … past most characters (its end, the file's name, what tells it apart).
fn start_cut(path: &str, most: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= most {
        return path.to_owned();
    }
    format!(
        "…{}",
        chars[chars.len() - most + 1..].iter().collect::<String>()
    )
}

/// A file's lines added (green) and removed (red), as a bar scaled to the commit's biggest file (GitDelta).
fn delta_bar(added: u64, removed: u64, biggest: u64, theme: &Theme) -> AnyElement {
    let w = 48.;
    let a = w * added as f32 / biggest as f32;
    let r = w * removed as f32 / biggest as f32;
    div()
        .flex_none()
        .w(px(w))
        .h(px(6.))
        .flex()
        .bg(theme.foreground.opacity(0.12))
        .child(div().w(px(a)).h_full().bg(hex(text::ADDED)))
        .child(div().w(px(r)).h_full().bg(hex(text::REMOVED)))
        .into_any_element()
}

fn diff_page(
    state: &mut State,
    metrics: Metrics,
    theme: &Theme,
    cx: &mut Context<GitPage>,
) -> AnyElement {
    let Some(diff) = state.view.diff.clone() else {
        return div().into_any_element();
    };
    let header = widgets::detail_header(
        "git-diff-back",
        BackTo::Log,
        None,
        diff.title.clone(),
        None,
        metrics,
        theme,
        back(cx),
    );
    let body: AnyElement = match &diff.text {
        None => widgets::empty(say("git.reading_commit", &[]), theme).into_any_element(),
        Some(t) => {
            let (diff, muted) = (Arc::clone(t), theme.muted_foreground);
            let lines = uniform_list("git-diff", diff.len(), move |range, _, _| {
                let line = |n| {
                    let (line, kind) = diff.line(n);
                    let color = match kind {
                        core::DiffLine::Added => Some(hex(text::ADDED)),
                        core::DiffLine::Removed => Some(hex(text::REMOVED)),
                        core::DiffLine::Hunk => Some(muted),
                        core::DiffLine::Plain => None,
                    };
                    // (a line with nothing in it is as tall as the others)
                    let line = if line.is_empty() { " " } else { line };
                    div().when_some(color, |el, c| el.text_color(c)).child(SharedString::new(line)).into_any_element()
                };
                range.map(line).collect::<Vec<_>>()
            })
            .with_width_from_item(Some(t.widest))
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .size_full();
            // (the text's size set around the list: it measures a line before its own is)
            div()
                .size_full()
                .font_family(theme.mono_font_family.clone())
                .text_size(px(metrics.mono * 0.9))
                .whitespace_nowrap()
                .child(lines)
                .into_any_element()
        }
    };
    column()
        .size_full()
        .child(header)
        .child(
            div()
                .px(px(12.))
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(diff.note.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .px(px(12.))
                .pt(px(6.))
                .pb(px(12.))
                .child(body),
        )
        .into_any_element()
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
