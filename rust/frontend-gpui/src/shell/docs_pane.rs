//! A notebook of docs shown and edited as a Bot's Memory page shows a Bot's, as its own entity,
//! for any notebook client_core::docs::DocsView shows: a Bot's (the side panel's Memory page) or the host's Shared
//! notebook (#596's Shared page). Make one with
//! `cx.new(|cx| DocsPane::new(network, runtime, cx))`, render the entity where it goes, and call
//! `pane.update(cx, |p, cx| p.show(Some(DocsTarget { host, session }), cx))` (session: the Bot's id, or
//! client_core::docs::SHARED); refresh(cx) as its agent's turn ends; show_pages(true, cx) for its list of pages.
//!
//! The page is Record's own box (frontend_gpui::page_editor), written in whether an agent's changes wait on it or not: what
//! a change takes away struck in its lines, what it puts in under them, in a box of the same kind that's only read,
//! decided from the
//! grey review bar under it (Accept and Reject held to decide every one on the page). Its breadcrumb (each part a menu
//! of the pages under it) and its list of pages (sliding shut and open, dragged wider or narrower) on the panel's
//! colour; only the page on the dark inside.

use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use frontend_gpui::sidebar_tree as tree;
use frontend_gpui::page_editor;
use client_core::{
    copy::say,
    docs::{Ask, DocsReply, DocsRequest, DocsTarget, DocsView},
    markdown_page::{self as page, LinkTo, short_page},
    network::Network,
    review::{Bar, Hold},
    side_panel::slide::Slide,
};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, FocusHandle, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task, Window,
    deferred, div, point, prelude::FluentBuilder, px, relative, rgba,
};
use gpui_kit::anchored;
use gpui_kit::press::{OpensOnPress as _, PicksOnRelease as _};
use gpui_kit::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
};

use super::view::{column, flat, icon, row};

/// The space either side of the page.
const MARGIN: f32 = 22.;
/// The page's column, unless the text is full width.
const WIDTH: f32 = 820.;
/// The list of pages: as wide at first, and at least.
const PAGES_OPEN: f32 = 200.;
const PAGES_LEAST: f32 = 150.;
const SHUT: f32 = 24.;

struct PagesDrag;

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A bookmark source's chat: link's session (client_core::record::bookmarks::Source::session).
fn chat_link(uri: &str) -> Option<String> {
    let source = client_core::record::bookmarks::Source { label: String::new(), link: Some(uri.trim().to_owned()) };
    source.session().map(str::to_owned)
}

/// What a pane asks of the window it's in.
pub enum DocsEvent {
    /// A chat: link followed (a bookmark's source): that chat opened, on whichever host has it.
    OpenChat(String),
}

impl gpui::EventEmitter<DocsEvent> for DocsPane {}

/// What a change puts in: its box, and how tall it was drawn last.
struct Green {
    text: String,
    input: gpui::Entity<gpui_kit::input::InputState>,
    height: gpui::Pixels,
}

/// A change waiting on the page: the rows it takes away, if any, and what it puts in under row `under`, if anything.
struct Waiting {
    struck: Option<Range<usize>>,
    under: usize,
    green: Option<String>,
    current: bool,
}

pub struct DocsPane {
    core: DocsView,
    network: Network,
    runtime: Arc<tokio::runtime::Runtime>,
    /// The page's text's size.
    body: f32,
    /// The page's rows the changes waiting on it take away.
    struck: std::rc::Rc<std::cell::RefCell<Vec<Range<usize>>>>,
    /// What each change waiting puts in, as it's drawn under its passage.
    greens: Vec<Green>,
    /// The page written in, one box formatted as it's typed (page_editor, as Record's notes).
    editor: Option<gpui::Entity<gpui_kit::input::InputState>>,
    _editor_sub: Option<gpui::Subscription>,
    /// The page's links to pages with nothing on them, drawn grey.
    empty: frontend_gpui::page_looks::EmptyLinks,
    /// The page's text changed other than by typing here: the box given it at the next draw (it wants the window).
    editor_stale: bool,
    /// The page the box shows: its notebook's host and session, its name.
    given: Option<(DocsTarget, String)>,
    /// Its Markdown as the box and the core last had it alike.
    given_text: String,
    /// The number its pages not saved yet are kept on this computer under.
    keeper: u64,
    pages_open: bool,
    pages_width: f32,
    slide: Option<Slide>,
    drag: Option<(f32, f32)>,
    hold: Option<(bool, Hold)>,
    hold_task: Option<Task<()>>,
    save_task: Option<Task<()>>,
    toast: Option<(String, Instant)>,
    menu: Option<String>,
    scroll: ScrollHandle,
    full_width: bool,
    /// The inside's glass over a theme's scene (its edge, how opaque), if the host page has one.
    pub glass: Option<(Hsla, f32)>,
    /// What the scenes ask of it (pages, pick:PAGE, crumb-menu:N), each done once its data's in.
    scene: Vec<String>,
    /// One of them is waiting its moment: the next is after it.
    scene_waits: bool,
    focus: FocusHandle,
}

/// How often pages an app before left unsaved are looked for as a pane's made, a second apart.
const LEFT_TRIES: u32 = 5;

/// Panes whose window's closed, with something in them their host hasn't taken yet.
#[derive(Default)]
struct Closed(Vec<gpui::Entity<DocsPane>>);

impl gpui::Global for Closed {}

impl DocsPane {
    /// Its text drawn at body (the chat's size at its zoom): drawn again when that's changed.
    pub fn set_body(&mut self, body: f32, cx: &mut Context<Self>) {
        if (self.body - body).abs() > 0.01 {
            self.body = body;
            cx.notify();
        }
    }

    /// A toast over the pane, gone 4 s on.
    fn say(&mut self, toast: String, cx: &mut Context<Self>) {
        self.toast = Some((toast, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |pane, cx| {
                if pane
                    .toast
                    .as_ref()
                    .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(4))
                {
                    pane.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn new(
        network: Network,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pane = Self::of(DocsView::new(), client_core::docs::fresh(), network, runtime, cx);
        pane.take_left(LEFT_TRIES, cx);
        // (its window closed, the app still running: what isn't saved yet is till it is)
        cx.on_release(|pane, cx| {
            let core = std::mem::take(&mut pane.core);
            if core.unsaved().is_empty() {
                return;
            }
            let (network, runtime, keeper) = (pane.network.clone(), pane.runtime.clone(), pane.keeper);
            let rest = cx.new(|cx| {
                let mut rest = Self::of(core, keeper, network, runtime, cx);
                rest.stop(cx);
                rest
            });
            cx.default_global::<Closed>().0.push(rest);
        })
        .detach();
        pane
    }

    /// What an app before left unsaved, saved here. Asked for again a few times while there's any, as one that's only
    /// just over can look as if it still runs (unsaved_pages::lock).
    fn take_left(&mut self, tries: u32, cx: &mut Context<Self>) {
        let pages = client_core::unsaved_pages::take(self.keeper);
        if !pages.is_empty() {
            self.core.resume(pages, Instant::now());
            self.arm(cx);
        }
        if tries > 1 && client_core::unsaved_pages::any() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update(cx, |pane, cx| pane.take_left(tries - 1, cx));
            })
            .detach();
        }
    }

    fn of(
        core: DocsView,
        keeper: u64,
        network: Network,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            core,
            network,
            runtime,
            // (its text at the chat's size, at its zoom: set_body)
            body: 15. * 1.05,
            struck: Default::default(),
            greens: Vec::new(),
            editor: None,
            _editor_sub: None,
            empty: Default::default(),
            editor_stale: false,
            given: None,
            given_text: String::new(),
            keeper,
            pages_open: false,
            pages_width: PAGES_OPEN,
            slide: None,
            drag: None,
            hold: None,
            hold_task: None,
            save_task: None,
            toast: None,
            menu: None,
            scroll: ScrollHandle::new(),
            full_width: true,
            glass: None,
            scene: Vec::new(),
            scene_waits: false,
            focus: cx.focus_handle(),
        }
    }

    /// The notebook shown (None: none), read from its host.
    pub fn show(&mut self, target: Option<DocsTarget>, cx: &mut Context<Self>) {
        if let Some(t) = &target {
            let alive = self
                .network
                .read(|app| client_core::side_panel::memory::alive(app, &t.host));
            self.core.set_alive(alive);
        }
        self.take_written(cx);
        let asks = self.core.show(target);
        self.send(asks, cx);
        self.after(cx);
    }

    /// The same notebook, shown from another host: on the page it was on.
    pub fn move_to(&mut self, target: DocsTarget, cx: &mut Context<Self>) {
        let page = self.core.shown_page().to_owned();
        self.show(Some(target), cx);
        self.pick(page, cx);
    }

    /// Whether everything written in the page shown is on its host.
    pub fn saved(&self) -> bool {
        self.core.settled()
    }

    /// Read again, its host's reach looked at again (the page opened once more).
    pub fn recheck(&mut self, cx: &mut Context<Self>) {
        self.look();
        self.refresh(cx);
        cx.notify();
    }

    /// Whether its host's reached now.
    fn look(&mut self) {
        if let Some(host) = self.core.target().map(|t| t.host.clone()) {
            let alive = self.network.read(|app| client_core::side_panel::memory::alive(app, &host));
            self.core.set_alive(alive);
        }
    }

    /// Read again (its agent's turn ended: it may have written in it).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let asks = self.core.refresh();
        self.send(asks, cx);
    }

    /// The list of pages beside the page, or not.
    pub fn show_pages(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.pages_open {
            return;
        }
        let now = Instant::now();
        let from = self.pages_drawn(now);
        self.pages_open = on;
        self.slide = Slide::if_moving(from as f64, if on { self.pages_width as f64 } else { 0. }, cx.reduce_motion());
        cx.notify();
    }

    pub fn set_full_width(&mut self, full: bool) {
        self.full_width = full;
    }

    /// What the scenes ask of it.
    pub fn set_scene(&mut self, asks: &[String]) {
        self.scene = asks
            .iter()
            .filter(|a| {
                *a == "pages"
                    || *a == "host:gone"
                    || ["pick:", "crumb-menu:", "hold:", "decide:", "step:", "type:", "meanwhile:"]
                        .iter()
                        .any(|p| a.starts_with(p))
            })
            .cloned()
            .collect();
    }

    /// What's written saved now (the window closing).
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.take_written(cx);
        let asks = self.core.stop();
        // (a save's reply may not come before the app's gone, or say it wasn't taken: the next run looks)
        client_core::unsaved_pages::keep(self.keeper, self.core.unsaved());
        self.send(asks, cx);
        self.arm(cx);
    }

    fn pages_drawn(&self, now: Instant) -> f32 {
        match &self.slide {
            Some(slide) => slide.at(now) as f32,
            None if self.pages_open => self.pages_width,
            None => 0.,
        }
    }

    fn send(&mut self, asks: Vec<Ask>, cx: &mut Context<Self>) {
        for ask in asks {
            let client = self.network.client(&ask.host);
            let request = ask.request;
            let token = ask.token;
            let task = self.runtime.spawn(async move {
                let Some(client) = client else {
                    return Err(say("hosts.not_there", &[]));
                };
                request.send(&client).await
            });
            cx.spawn(async move |this, cx| {
                let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
                let _ = this.update(cx, |pane, cx| {
                    let asks = pane.core.took(token, reply, Instant::now());
                    pane.send(asks, cx);
                    pane.after(cx);
                });
            })
            .detach();
        }
    }

    /// Drawn again after the core changed: the page's lines afresh if it changed other than by typing, the save timer
    /// set, toasts said, the scenes' asks done.
    fn after(&mut self, cx: &mut Context<Self>) {
        if self.core.take_reload() {
            self.editor_stale = true;
        }
        let toasts = self.core.take_toasts();
        if !toasts.is_empty() {
            self.say(toasts.join("\n"), cx);
        }
        let unsaved = self.core.unsaved();
        if unsaved.is_empty() && cx.has_global::<Closed>() {
            let me = cx.entity_id();
            cx.defer(move |cx| cx.default_global::<Closed>().0.retain(|pane| pane.entity_id() != me));
        }
        client_core::unsaved_pages::keep(self.keeper, unsaved);
        self.arm(cx);
        if self.core.listed() && (self.core.sensitive || self.core.saving()) && !self.scene.is_empty() && !self.scene_waits {
            let ask = self.scene.remove(0);
            if let Some(rest) = ask.strip_prefix("hold:") {
                // (hold:accept:0.5: Accept held halfway, once there are changes to decide)
                if self.core.bar().n == 0 {
                    self.scene.insert(0, ask);
                } else {
                    let (which, at) = rest.split_once(':').unwrap_or((rest, "0.5"));
                    self.hold = Some((which == "accept", Hold::frozen(at.parse().unwrap_or(0.5))));
                }
            } else if ["decide:", "step:", "type:"].iter().any(|p| ask.starts_with(p)) {
                self.scene_changes(ask, cx);
            } else if let Some(ask) = ask.strip_prefix("meanwhile:") {
                self.scene_meanwhile(ask, cx);
            } else if ask == "host:gone" {
                self.host_gone(cx);
            } else if ask == "pages" {
                self.show_pages(true, cx);
                self.after(cx);
            } else if let Some(page) = ask.strip_prefix("pick:") {
                self.pick(page.to_owned(), cx);
            } else if let Some(n) = ask.strip_prefix("crumb-menu:") {
                let n: usize = n.parse().unwrap_or(0);
                self.menu = self
                    .core
                    .crumbs()
                    .into_iter()
                    .filter(|(_, _, menu)| *menu)
                    .nth(n)
                    .map(|(here, ..)| here);
            }
        }
        cx.notify();
    }

    /// The scenes' decide:accept, decide:reject (:all: every one), step:N and type:LINE:TEXT (written at a line's end as
    /// a hand would, the box focused), done a moment after the page is drawn with its changes.
    fn scene_changes(&mut self, ask: String, cx: &mut Context<Self>) {
        self.scene_waits = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let Some(window) = cx.update(|cx| cx.windows().first().copied()) else { return };
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |pane, cx| {
                    pane.scene_waits = false;
                    if let Some(which) = ask.strip_prefix("decide:") {
                        pane.decide(which.starts_with("accept"), which.ends_with(":all"), cx);
                    } else if let Some(n) = ask.strip_prefix("step:") {
                        pane.core.step(n.parse().unwrap_or(1));
                    } else if let Some((line, text)) = ask.strip_prefix("type:").and_then(|t| t.split_once(':'))
                    {
                        pane.scene_type(line, text, window, cx);
                    }
                    cx.notify();
                    pane.after(cx);
                });
            });
        })
        .detach();
    }

    fn scene_type(&mut self, line: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else { return };
        editor.update(cx, |e, cx| {
            let at = e.value().split('\n').take(line.parse::<usize>().unwrap_or(0) + 1).map(|l| l.len() + 1).sum::<usize>();
            e.set_cursor(at.saturating_sub(1), window, cx);
            e.focus(window, cx);
            let at = e.cursor();
            e.replace_range(at..at, text.to_owned(), window, cx);
        });
    }

    /// The scenes' meanwhile:OLD:NEW:LINE:TEXT: another device saves the memory with OLD made NEW, and TEXT is written at
    /// LINE's end once that's read here, before it's drawn.
    fn scene_meanwhile(&mut self, ask: &str, cx: &mut Context<Self>) {
        let [old, new, line, text] = ask.splitn(4, ':').map(str::to_owned).collect::<Vec<_>>().try_into().unwrap();
        self.scene_waits = true;
        let target = self.core.target().unwrap().clone();
        let client = self.network.client(&target.host).unwrap();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let memory = move |text: Option<String>, base_mtime| {
                DocsRequest::Memory(client_core::wire::types::Memory {
                    op: client_core::wire::types::MemoryOp::Value,
                    req: None,
                    trace: None,
                    session: target.session.clone(),
                    seen: text.clone(),
                    text,
                    base_mtime,
                    copy: None,
                })
            };
            let runtime = this.read_with(cx, |pane, _| pane.runtime.clone()).unwrap();
            let read = runtime
                .spawn(async move {
                    let DocsReply::Memory(was) = memory(None, None).send(&client).await? else { panic!("no memory") };
                    let text = was.text.unwrap().replace(&old, &new);
                    memory(Some(text), Some(was.mtime.flatten())).send(&client).await?;
                    memory(None, None).send(&client).await
                })
                .await
                .unwrap();
            let window = cx.update(|cx| cx.windows()[0]);
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |pane, cx| {
                    pane.scene_waits = false;
                    // (none while what's written waits to be saved: its save finds the other's)
                    if let Some(ask) = pane.core.refresh().into_iter().find(|a| matches!(a.request, DocsRequest::Memory(_))) {
                        pane.core.took(ask.token, read, Instant::now());
                    }
                    pane.after(cx);
                    pane.scene_type(&line, &text, window, cx);
                });
            });
        })
        .detach();
    }

    /// Its host put out of reach (the scenes' host:gone): deactivated through the network, so its link and client go,
    /// and read again, which fails; the page kept as it was last read, greyed under the line saying so. Activated
    /// again a moment later, so the sandbox's hosts file is left as it was (nothing re-reads it here till asked).
    fn host_gone(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.core.target().map(|t| t.host.clone()) else {
            return;
        };
        // (in the network's runtime: activating a host starts its connection there, as the shell starts the network)
        {
            let _inside = self.runtime.enter();
            self.network.deactivate(&host, true);
        }
        self.core.set_alive(false);
        self.refresh(cx);
        let (network, runtime) = (self.network.clone(), self.runtime.clone());
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _inside = runtime.enter();
            network.deactivate(&host, false);
        })
        .detach();
    }

    fn arm(&mut self, cx: &mut Context<Self>) {
        let Some(due) = self.core.due() else {
            self.save_task = None;
            return;
        };
        let wait = due.saturating_duration_since(Instant::now()) + Duration::from_millis(5);
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |pane, cx| {
                pane.look();
                let asks = pane.core.tick(Instant::now());
                pane.send(asks, cx);
                pane.after(cx);
            });
        }));
    }

    fn pick(&mut self, page: String, cx: &mut Context<Self>) {
        self.menu = None;
        self.take_written(cx);
        let asks = self.core.pick(&page);
        self.send(asks, cx);
        self.after(cx);
    }

    fn follow(&mut self, to: LinkTo, cx: &mut Context<Self>) {
        let page = match &to {
            LinkTo::Page(name) => Some(self.core.page_named(name)),
            LinkTo::Uri(uri) => self.core.md_link(uri),
            LinkTo::Ref(_) => None,
        };
        if let Some(page) = page {
            return self.pick(page, cx);
        }
        match to {
            // (a bookmark's source, its chat (BaudeInternal#621): opened by the window the pane's in)
            LinkTo::Uri(uri) if chat_link(&uri).is_some() => {
                if let Some(session) = chat_link(&uri) {
                    cx.emit(DocsEvent::OpenChat(session));
                }
            }
            LinkTo::Uri(uri) if uri.contains("://") => cx.open_url(&uri),
            LinkTo::Uri(name) | LinkTo::Ref(name) | LinkTo::Page(name) => {
                self.toast = Some((say("window.not_found", &[("name", name.to_string().into())]), Instant::now()));
            }
        }
        cx.notify();
    }

    fn decide(&mut self, accept: bool, all: bool, cx: &mut Context<Self>) {
        self.take_written(cx);
        let asks = self.core.decide(accept, all, Instant::now());
        self.send(asks, cx);
        self.after(cx);
    }

    fn press(&mut self, accept: bool, cx: &mut Context<Self>) {
        if self.core.barred().is_some() {
            return;
        }
        let mut hold = Hold::default();
        hold.press();
        self.hold = Some((accept, hold));
        self.hold_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let done = this
                    .update(cx, |pane, cx| {
                        cx.notify();
                        let full = pane
                            .hold
                            .as_ref()
                            .and_then(|(_, h)| h.fill())
                            .is_some_and(|f| f >= 1.);
                        if full {
                            pane.hold = None;
                            pane.decide(accept, true, cx);
                        }
                        full || pane.hold.is_none()
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn release(&mut self, accept: bool, cx: &mut Context<Self>) {
        if let Some((held, mut hold)) = self.hold.take()
            && held == accept
            && hold.release()
        {
            self.hold_task = None;
            self.decide(accept, false, cx);
        }
        cx.notify();
    }

    /// The changes waiting on the page, by its rows: one whose passage isn't there any more goes at its end.
    fn waiting(&self) -> Vec<Waiting> {
        let tracked = self.core.tracked();
        let current = self.core.current();
        let row = |at: usize| tracked.kept[..at.min(tracked.kept.len())].matches('\n').count();
        let last = row(tracked.kept.len());
        let change = |(i, p): (usize, &page::Proposal)| {
            // (one with no passage left, what it takes away or hangs from deleted: under the line before)
            let before = tracked.placed(i).filter(|_| p.old.is_empty()).map(|at| row(at).saturating_sub(1));
            let rows = tracked.placed(i).filter(|_| !p.old.is_empty()).map(|at| {
                row(at)..row(at + p.old.trim_end_matches('\n').len()) + 1
            });
            let green = if p.adds() { p.green() } else { p.new.as_str() };
            Waiting {
                under: rows.as_ref().map_or(before.unwrap_or(last), |r| r.end - 1),
                struck: rows.filter(|_| !p.adds()),
                green: (!green.is_empty()).then(|| green.strip_suffix('\n').unwrap_or(green).to_owned()),
                current: current == Some(i),
            }
        };
        tracked.proposals.iter().enumerate().map(change).collect()
    }

    /// The page shown: its notebook, its name.
    fn shown(&self) -> Option<(DocsTarget, String)> {
        self.core.target().map(|t| (t.clone(), self.core.shown_page().to_owned()))
    }

    /// Whether the page may be written in now (while it's being saved too).
    fn can_write(&self) -> bool {
        self.core.editable && self.core.barred().is_none() && (self.core.sensitive || self.core.saving())
    }

    /// The page's box, made as it's first drawn, and given what the core has whenever that's changed other than by
    /// typing here, typed in or not: the core reads nothing over what's written and not saved yet.
    fn editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Entity<gpui_kit::input::InputState> {
        let page = self.shown();
        let Some(editor) = self.editor.clone() else {
            let kept = self.core.tracked().kept.clone();
            let rows = self.struck.clone();
            let struck = std::rc::Rc::new(move |text: &str| page_editor::row_bytes(text, &rows.borrow()));
            let editor =
                page_editor::new_input_changed(&kept, &self.scroll, struck, page_editor::struck, self.empty.clone(), window, cx);
            self._editor_sub = Some(page_editor::watch(&editor, window, cx, |this: &mut Self, _, cx| {
                this.take_written(cx);
            }));
            self.editor_stale = false;
            (self.given, self.given_text) = (page, kept);
            self.editor = Some(editor.clone());
            return editor;
        };
        let same = page == self.given;
        if std::mem::take(&mut self.editor_stale) || !same {
            let kept = self.core.tracked().kept.clone();
            if same {
                if !page_editor::change_text(&editor, &kept, window, cx) {
                    self.editor_stale = true;
                    return editor;
                }
            } else {
                page_editor::set_text(&editor, &kept, window, cx);
                editor.update(cx, |e, _| e.forget_history());
            }
            (self.given, self.given_text) = (page, kept);
        }
        editor
    }

    /// What's written in the box taken into the page it shows, and saved a moment after. Before the page is another too:
    /// what was typed right before that is this one's, never the next's.
    fn take_written(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone().filter(|_| self.shown() == self.given) else { return };
        let text = page_editor::written_over(&self.given_text, &editor.read(cx).value());
        if text == self.given_text {
            return;
        }
        // (one not taken, the page not read yet or being decided on: looked at again at the next)
        if self.core.typed(&self.given_text, &text, Instant::now()) {
            self.given_text = text;
        }
        self.arm(cx);
    }

    /// What the changes waiting put in, each under its passage, in the room the page's box leaves for it; the one
    /// picked tinted, its passage too (drawn first, under the page's words).
    fn changes(
        &mut self,
        editor: &gpui::Entity<gpui_kit::input::InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let waiting = self.waiting();
        *self.struck.borrow_mut() = waiting.iter().filter_map(|w| w.struck.clone()).collect();
        self.greens.truncate(waiting.len());
        for (i, w) in waiting.iter().enumerate() {
            let text = w.green.clone().unwrap_or_default();
            match self.greens.get_mut(i) {
                Some(green) if green.text == text => {}
                Some(green) => {
                    page_editor::set_text(&green.input, &text, window, cx);
                    green.text = text;
                }
                None => {
                    let all = std::rc::Rc::new(|text: &str| page_editor::row_bytes(text, &[0..usize::MAX]));
                    let input = page_editor::new_input_changed(
                        &text, &self.scroll, all, page_editor::added, self.empty.clone(), window, cx,
                    );
                    self.greens.push(Green { text, input, height: px(0.) });
                }
            }
        }
        let rooms = waiting.iter().zip(&self.greens).filter(|(w, g)| w.green.is_some() && g.height > px(0.)).map(|(w, g)| (w.under, g.height)).collect();
        editor.update(cx, |input, cx| input.set_page_rooms(rooms, cx));
        let tint = cx.theme().primary.opacity(0.1);
        let (mut under, mut over) = (Vec::new(), Vec::new());
        // (how much of a row's room those before have taken: two changes may go under one line)
        let mut taken: std::collections::BTreeMap<usize, gpui::Pixels> = Default::default();
        for (i, w) in waiting.iter().enumerate() {
            let Some((_, foot)) = editor.read(cx).line_spot(w.under) else {
                // (not drawn yet, so where its lines are isn't known: at the next frame)
                cx.on_next_frame(window, |_, _, cx| cx.notify());
                break;
            };
            if let Some(rows) = w.struck.as_ref().filter(|_| w.current)
                && let Some((top, _)) = editor.read(cx).line_spot(rows.start)
            {
                under.push(div().absolute().left_0().right_0().top(top).h(foot - top).bg(tint).into_any_element());
            }
            if w.green.is_none() {
                continue;
            }
            let before = taken.entry(w.under).or_default();
            let top = foot + *before;
            let green = &self.greens[i];
            *before += green.height;
            let me = cx.entity().downgrade();
            let follow = {
                let me = me.clone();
                move |to: LinkTo, _: &mut Window, cx: &mut App| {
                    let _ = me.update(cx, |this, cx| this.follow(to, cx));
                }
            };
            let drawn = page_editor::view(SharedString::from(format!("docs-green-{i}")), &green.input, self.body, false, follow);
            over.push(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(top)
                    // (its first frame only measures it)
                    .when(green.height == px(0.), |el| el.opacity(0.))
                    .on_children_prepainted(move |bounds, _, cx| {
                        let Some(height) = bounds.first().map(|b| b.size.height) else { return };
                        let me = me.clone();
                        cx.defer(move |cx| {
                            let _ = me.update(cx, |this, cx| {
                                if let Some(green) = this.greens.get_mut(i).filter(|g| (g.height - height).abs() > px(0.1)) {
                                    green.height = height;
                                    cx.notify();
                                }
                            });
                        });
                    })
                    .child(div().w_full().when(w.current, |el| el.bg(tint)).child(drawn))
                    .into_any_element(),
            );
        }
        (under, over)
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        *self.empty.borrow_mut() = {
            let tracked = self.core.tracked();
            std::iter::once(tracked.kept.as_str())
                .chain(tracked.proposals.iter().map(|p| p.new.as_str()))
                .flat_map(|text| text.split('\n'))
                .flat_map(page::links)
                .filter_map(|(_, to)| match to {
                    LinkTo::Page(name) if !self.core.has_file(&self.core.page_named(&name)) => Some(name),
                    _ => None,
                })
                .collect()
        };
        let editor = self.editor(window, cx);
        let (under, over) = self.changes(&editor, window, cx);
        // (where its lines were as this was laid out: drawn again if they've moved since, the page narrower, say)
        let rows: Vec<usize> = self.waiting().iter().flat_map(|w| w.struck.iter().map(|r| r.start).chain([w.under])).collect();
        let spots = {
            let editor = editor.downgrade();
            move |cx: &App| editor.upgrade().map(|e| rows.iter().map(|r| e.read(cx).line_spot(*r)).collect::<Vec<_>>())
        };
        let (before, pane) = (spots(cx), cx.weak_entity());
        let me = cx.entity().downgrade();
        let text = page_editor::view("docs-text", &editor, self.body, self.can_write(), move |to, _, cx| {
            let _ = me.update(cx, |this, cx| this.follow(to, cx));
        });
        let lines = div().relative().w_full().children(under).child(text).children(over).on_children_prepainted(move |_, _, cx| {
            if spots(cx) != before {
                let pane = pane.clone();
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |_, cx| cx.notify());
                });
            }
        });
        let width = if self.full_width { 100_000. } else { WIDTH };
        div()
            .id("docs-page")
            .children(frontend_gpui::steps::mark("docs-page", self.core.tracked().kept.clone()))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                column()
                    .w_full()
                    .max_w(px(width))
                    .mx_auto()
                    .px(px(MARGIN))
                    .pt(px(7.))
                    .pb(px(40.))
                    .text_color(theme.foreground)
                    .child(lines),
            )
            .into_any_element()
    }

    fn review_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let mut bar: Bar = self.core.bar();
        if !bar.shown() {
            return None;
        }
        bar.holding = self
            .hold
            .as_ref()
            .and_then(|(accept, h)| h.fill().map(|f| (*accept, if f < 1. { f } else { 0. })));
        let text = bar.text();
        let compact = self.pages_open;
        let barred = self.core.barred().map(str::to_owned);
        let action = |accept: bool, this: &Self, cx: &mut Context<Self>| {
            let name = if accept { "accept" } else { "reject" };
            let fill = this
                .hold
                .as_ref()
                .filter(|(a, _)| *a == accept)
                .and_then(|(_, h)| h.fill())
                .unwrap_or(0.);
            div()
                .id(name)
                .relative()
                .rounded(px(6.))
                .overflow_hidden()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.press(accept, cx)),
                )
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.release(accept, cx)),
                )
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if !over && this.hold.as_ref().is_some_and(|(a, _)| *a == accept) {
                        this.hold = None;
                        this.hold_task = None;
                        cx.notify();
                    }
                }))
                .tooltip({
                    let tip = barred.clone().unwrap_or_else(|| say(if accept { "bot_memory.accept_visible" } else { "bot_memory.reject_visible" }, &[]));
                    move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                // (rounded itself: a box's clip is square, so the round box over it didn't round its fill)
                .child(
                    div()
                        .h(px(26.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .child(say(
                            if accept {
                                "bot_memory.accept"
                            } else {
                                "bot_memory.reject"
                            },
                            &[],
                        )),
                )
                .child(
                    hold_fill(fill),
                )
        };
        let actions = row()
            .gap(px(4.))
            .child(action(true, self, cx))
            .child(action(false, self, cx));
        let step = bar.can_step();
        let arrow = |id: &'static str, path: &'static str, tip: String, delta: i32| {
            flat(id)
                .disabled(!step)
                .tooltip(tip)
                .child(icon(path).text_color(theme.foreground))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.core.step(delta);
                    cx.notify();
                }))
        };
        let top = row()
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .child(text),
            )
            .child(arrow(
                "prev-change",
                "adwaita/go-up-symbolic.svg",
                say("bot_memory.previous_change", &[]),
                -1,
            ))
            .child(arrow(
                "next-change",
                "adwaita/go-down-symbolic.svg",
                say("bot_memory.next_change", &[]),
                1,
            ));
        let (top, under) = if compact {
            (top, Some(actions))
        } else {
            (top.child(actions), None)
        };
        Some(
            column()
                .gap(px(4.))
                .pl(px(12.))
                .pr(px(8.))
                .py(px(4.))
                .bg(theme.foreground.opacity(0.14))
                .when(!bar.enabled, |el| el.opacity(0.5))
                .child(top)
                .children(under)
                .into_any_element(),
        )
    }
}

impl Render for DocsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let now = Instant::now();
        if let Some(slide) = &self.slide {
            if slide.done(now) {
                self.slide = None;
            } else {
                window.request_animation_frame();
            }
        }
        let shown = self.core.target().is_some();
        let barred = self.core.target().and_then(|t| self.network.read(|app| client_core::access::docs_refused(app, &t.host, &t.session)));
        self.core.set_barred(barred.clone());
        // the bar: breadcrumb, Open in Record, the list's toggle
        let bar = (self.core.listed() && shown).then(|| {
            let crumbs = self.core.crumbs();
            let last = crumbs.len() - 1;
            let mut trail = row().flex_1().min_w_0().overflow_hidden();
            for (i, (here, label, menu)) in crumbs.into_iter().enumerate() {
                if i > 0 {
                    trail = trail.child(
                        div()
                            .text_color(theme.muted_foreground)
                            .px(px(2.))
                            .child("/"),
                    );
                }
                let text = div()
                    .when(i == last, |el| el.font_weight(FontWeight::BOLD))
                    .child(label);
                if !menu {
                    trail = trail.child(div().px(px(6.)).child(text));
                    continue;
                }
                let open = self.menu.as_deref() == Some(here.as_str());
                let entries: Vec<(String, bool)> = if open {
                    self.core
                        .under(&here)
                        .into_iter()
                        .map(|n| (n.clone(), self.core.has_file(n)))
                        .collect()
                } else {
                    Vec::new()
                };
                let key = here.clone();
                let mut crumb = div()
                    .id(SharedString::from(format!("crumb:{here}")))
                    .relative()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|el| el.bg(theme.foreground.opacity(0.08)))
                    .when(open, |el| el.bg(theme.foreground.opacity(0.12)))
                    .child(text)
                    .opens_on_press(open, cx.listener(move |this, _, _, cx| {
                        this.menu = if this.menu.as_deref() == Some(key.as_str()) {
                            None
                        } else {
                            Some(key.clone())
                        };
                        cx.notify();
                    }));
                if open {
                    let mut list = column()
                        .min_w(px(140.))
                        .p(px(6.))
                        .rounded(px(10.))
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        .picks_on_release();
                    for (name, file) in entries {
                        let pick = name.clone();
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("menu:{name}")))
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|el| el.bg(theme.foreground.opacity(0.08)))
                                .when(!file, |el| el.text_color(theme.muted_foreground))
                                .child(short_page(&name).to_owned())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pick(pick.clone(), cx);
                                })),
                        );
                    }
                    crumb = crumb.child(deferred(
                        anchored()
                            .anchor(gpui::Anchor::TopLeft)
                            .offset(point(px(0.), px(30.)))
                            .child(list),
                    ));
                }
                trail = trail.child(crumb);
            }
            row()
                .gap(px(4.))
                .pl(px(8.))
                .pr(px(6.))
                .py(px(4.))
                .child(trail)
                // (only to read: why)
                .children(barred.map(|why| {
                    div()
                        .id("docs-barred")
                        .px(px(4.))
                        .children(frontend_gpui::steps::mark("docs-barred", why.clone()))
                        .child(icon("adwaita/changes-prevent-symbolic.svg").text_color(theme.muted_foreground))
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(why.clone()).build(window, cx))
                }))
                .child(
                    flat("open-in-record")
                        .tooltip(say("bot_memory.open_in_record", &[]))
                        .child(
                            icon("adwaita/document-open-symbolic.svg").text_color(theme.foreground),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(t) = this.core.target().cloned() else {
                                return;
                            };
                            let notebook = format!("bot:{}", t.session);
                            super::app_dialogs::launch_record(
                                this,
                                client_core::record_launch::Open::Notebook {
                                    host: &t.host,
                                    notebook: &notebook,
                                },
                                cx,
                                Self::say,
                            );
                        })),
                )
                .child(
                    Button::new("all-docs")
                        .ghost()
                        .small()
                        .selected(self.pages_open)
                        .tooltip(say("bot_memory.all_docs", &[]))
                        .child(icon("adwaita/view-list-symbolic.svg").text_color(theme.foreground))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let on = !this.pages_open;
                            this.show_pages(on, cx);
                        })),
                )
        });
        // the list of pages
        let pages_w = self.pages_drawn(now);
        let pages = (pages_w > 0.5).then(|| {
            let shown_page = self.core.shown_page().to_owned();
            let names: Vec<String> = self.core.pages().to_vec();
            let mut list = column().w(px(self.pages_width.max(pages_w))).py(px(2.));
            let depths: Vec<_> = names.iter().map(|name| name.matches(':').count()).collect();
            for (i, name) in names.iter().enumerate() {
                let file = self.core.has_file(name);
                let mark = self.core.mark(name).map(str::to_owned);
                let picked = *name == shown_page;
                let guides = tree::Geometry::pages(&depths, i).segments(tree::ROW, theme.foreground.opacity(0.3));
                let mut label = div().truncate().child(short_page(name).to_owned());
                if !file {
                    label = label.text_color(theme.muted_foreground);
                }
                if let Some(kind) = &mark
                    && matches!(kind.as_str(), "added" | "edited" | "moved" | "removed")
                {
                    label = label.bg(diff_bg(kind, 0.28));
                    if kind == "removed" {
                        label = label.line_through();
                    }
                }
                let pick = name.clone();
                list = list.child(tree::wrap(
                    tree::line(depths[i])
                        .id(SharedString::from(format!("page:{name}")))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(picked, |el| el.bg(theme.foreground.opacity(0.1)))
                        .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                        .child(label.flex_1().min_w_0())
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx))).into_any_element(),
                    guides,
                ));
            }
            div()
                .w(px(pages_w))
                .flex_shrink_0()
                .h_full()
                .overflow_hidden()
                .child(
                    div()
                        .id("pages-list")
                        .h_full()
                        .overflow_y_scroll()
                        .child(list),
                )
        });
        // the inside: the offline line, the status page or the page, the review bar
        let mut inside = column()
            .flex_1()
            .min_w_0()
            .rounded(px(4.))
            .border_1()
            .overflow_hidden();
        inside = match self.glass {
            Some((edge, pane)) => inside.border_color(edge).bg(theme.list.opacity(pane)),
            None => inside.border_color(theme.border).bg(theme.list),
        };
        // (what couldn't be done, plainly; what the host said, raw, in its tooltip)
        if let Some((line, why)) = &self.core.offline {
            let why = why.clone();
            inside = inside.child(
                div()
                    .id("docs-offline")
                    .px(px(12.))
                    .py(px(8.))
                    .bg(theme.foreground.opacity(0.08))
                    .text_color(theme.foreground.opacity(0.75))
                    .child(line.clone())
                    .when_some(why, |el, why| el.tooltip(move |w, cx| gpui_kit::tooltip::Tooltip::new(why.clone()).build(w, cx))),
            );
        }
        // (a copy isn't faded, though it's only read: it may be all there is for days)
        let faded = !self.core.sensitive && !self.core.is_copy();
        if let Some(status) = self.core.status.clone() {
            inside = inside.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .text_color(theme.foreground)
                    .child(
                        icon("adwaita/document-edit-symbolic.svg")
                            .size(px(128.))
                            .text_color(theme.foreground.opacity(0.5)),
                    )
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .child(status.title),
                    )
                    .when(!status.text.is_empty(), |el| {
                        el.child(div().child(status.text))
                    }),
            );
        } else if shown {
            let page = self.page(window, cx);
            inside = inside.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .when(faded, |el| el.opacity(0.5))
                    .child(page),
            );
        }
        if let Some((toast, _)) = &self.toast {
            inside = inside.child(
                div().relative().child(
                    div()
                        .absolute()
                        .bottom(px(12.))
                        .left_0()
                        .right_0()
                        .px(px(12.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .min_w_0()
                                .px(px(16.))
                                .py(px(8.))
                                .rounded(px(18.))
                                .bg(gpui::hsla(0., 0., 0.18, 0.95))
                                .text_color(gpui::white())
                                .child(toast.clone()),
                        ),
                ),
            );
        }
        if let Some(bar) = self.review_bar(cx) {
            inside = inside.child(bar);
        }
        let rule = pages.is_some().then(|| {
            div()
                .id("pages-rule")
                .w(px(8.))
                .h_full()
                .cursor_col_resize()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, e: &gpui::MouseDownEvent, _, _| {
                        this.drag = Some((f32::from(e.position.x), this.pages_width));
                    }),
                )
                .on_drag(PagesDrag, |_, _, _, cx: &mut App| cx.new(|_| Nothing))
        });
        column()
            .id("docs-pane")
            .size_full()
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<PagesDrag>, _, cx| {
                let Some((x, from)) = this.drag else { return };
                let want = from + (f32::from(e.event.position.x) - x);
                if want < SHUT {
                    if this.pages_open {
                        this.drag = None;
                        this.show_pages(false, cx);
                    }
                } else {
                    this.pages_width = want.max(PAGES_LEAST);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, _: &PagesDrag, _, cx| {
                this.drag = None;
                cx.notify();
            }))
            .children(bar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .children(pages)
                    .children(rule)
                    .child(inside),
            )
    }
}


pub(super) fn hold_fill(fill: f32) -> gpui::Div {
    div().absolute().top_0().left_0().bottom_0()
        .w(relative(fill)).rounded(px(6.)).bg(gpui::hsla(0., 0., 1., 0.32))
}

/// A diff colour (client_core::review's one diff palette) at an alpha.
fn diff_bg(kind: &str, alpha: f32) -> Hsla {
    let [r, g, b] = client_core::review::diff_color(kind);
    let mut c: Hsla = rgba(u32::from_be_bytes([r, g, b, 0xff])).into();
    c.a = alpha;
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The memory read as another device has just left it, and a key typed before the pane's drawn that.
    #[gpui::test]
    fn a_key_typed_as_anothers_words_come_in_loses_neither(cx: &mut gpui::TestAppContext) {
        use client_core::wire::types::{MemoryReply, MemoryReplyOp};
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let home = home();
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let _inside = runtime.enter();
        let options = client_core::network::NetworkOptions { home: Some(home.to_owned()), ..Default::default() };
        let network = Network::start(options).unwrap();
        let read = |asks: Vec<Ask>| asks.into_iter().find(|a| matches!(a.request, DocsRequest::Memory(_))).unwrap().token;
        let memory = |text: &str| Ok(DocsReply::Memory(MemoryReply {
            op: MemoryReplyOp::Value, req: None, session: "s".into(), path: None, mtime: None, copy_of: None,
            text: Some(text.into()), seen: Some(Some(text.into())),
        }));
        for (now, here, waiting) in [
            ("a map\nTuesday\n\nnine\n", "a map\nTuesday!\n\nnine\n", "a map\nTuesday!\n\nnine\n"),
            ("a map\nWednesday\n\nnine\n", "a map\nTuesday!\n\nnine\n", "a map\nWednesday\n\nnine\n"),
        ] {
            let (pane, cx) = cx.add_window_view(|_, cx| DocsPane::new(network.clone(), runtime.clone(), cx));
            pane.update_in(cx, |pane, _, cx| {
                let target = DocsTarget { host: "h".into(), session: "s".into() };
                let token = read(pane.core.show(Some(target)));
                pane.core.took(token, memory("a map\nTuesday\n\neight\n"), Instant::now());
                pane.after(cx);
            });
            cx.run_until_parked();
            pane.update_in(cx, |pane, window, cx| {
                let editor = pane.editor(window, cx);
                assert_eq!(editor.read(cx).value(), "a map\nTuesday\n\neight\n");
                let token = read(pane.core.refresh());
                pane.core.took(token, memory(now), Instant::now());
                pane.after(cx);
                editor.update(cx, |e, cx| e.replace_range(13..13, "!", window, cx));
            });
            cx.run_until_parked();
            pane.update_in(cx, |pane, window, cx| {
                assert_eq!(pane.core.tracked().kept, here);
                assert_eq!(pane.core.tracked().written(), waiting, "another's words are there to accept or reject");
                assert_eq!(pane.editor(window, cx).read(cx).value(), here);
                // (nothing of it left in the file)
                pane.core = DocsView::new();
                pane.after(cx);
            });
        }
    }

    /// A folder for the unsaved to be kept in, never the person's: one for all, as the app looks where it is once.
    fn home() -> &'static std::path::Path {
        static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        HOME.get_or_init(|| {
            let home = tempfile::tempdir().unwrap();
            unsafe { std::env::set_var("XDG_STATE_HOME", home.path()) };
            home
        }).path()
    }

    /// A pane whose window's closed with something in it its host doesn't have: tried till it has, and in the file for
    /// the next run meanwhile; one with nothing is just gone.
    #[gpui::test]
    fn whats_unsaved_outlasts_its_window(cx: &mut gpui::TestAppContext) {
        // (hosts' answers wake the pane from the network's threads)
        cx.executor().allow_parking();
        let home = home();
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let _inside = runtime.enter();
        let options = client_core::network::NetworkOptions { home: Some(home.to_owned()), ..Default::default() };
        let network = Network::start(options).unwrap();
        let kept = || {
            let files = std::fs::read_dir(home.join("baude")).into_iter().flatten().flatten().map(|f| f.path());
            files.filter(|f| f.extension().is_some_and(|e| e == "json")).map(|f| std::fs::read_to_string(f).unwrap()).collect::<String>()
        };
        let unsaved = serde_json::json!([{
            "host": "h", "session": "s", "page": "Notes", "text": "a typed\n", "seen": "a typed\n",
            "base_text": "a\n", "base_seen": "a\n", "mtime": null, "revision": "1",
        }]);
        for (pages, stays) in [(unsaved, 1), (serde_json::json!([]), 0)] {
            cx.update(|cx| cx.default_global::<Closed>().0.clear());
            let pane = cx.new(|cx| {
                let mut pane = DocsPane::new(network.clone(), runtime.clone(), cx);
                pane.core.resume(serde_json::from_value(pages).unwrap(), Instant::now());
                pane
            });
            cx.update(|_| drop(pane));
            cx.run_until_parked();
            let closed = cx.update(|cx| cx.default_global::<Closed>().0.clone());
            assert_eq!(closed.len(), stays);
            // (the host's answer, that it isn't there, is on its way from a thread of its own)
            let over = Instant::now() + Duration::from_secs(20);
            while !cx.update(|cx| closed.iter().all(|pane| pane.read(cx).save_task.is_some())) {
                assert!(Instant::now() < over, "tried again");
                std::thread::sleep(Duration::from_millis(5));
                cx.run_until_parked();
            }
            drop(closed);
            assert_eq!(kept().contains("a typed"), stays == 1);
            // (saved: let go of, and out of the file)
            if let Some(pane) = cx.update(|cx| cx.default_global::<Closed>().0.first().cloned()) {
                pane.update(cx, |pane, cx| {
                    pane.core = DocsView::new();
                    pane.after(cx);
                });
                drop(pane);
                cx.run_until_parked();
                assert!(cx.update(|cx| cx.default_global::<Closed>().0.is_empty()) && !kept().contains("a typed"));
            }
        }
    }
}
