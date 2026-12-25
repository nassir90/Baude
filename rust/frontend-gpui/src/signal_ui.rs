//! Signal in the GPUI window: the side panel's Signal
//! page (the chat's names by kind, a name's card), the header's Signal button and its two switches, the links in
//! replies (a reply with Signal links is drawn here, its paragraphs as interactive text: a click or hover on a name
//! is Signal's), and their popovers. What's found and what a click does is client_core::side_panel::signal's.

use std::{cell::RefCell, collections::BTreeSet, ops::Range, rc::Rc, sync::Arc, time::Duration};

use client_core::{
    copy::say,
    side_panel::{
        Page,
        signal::{
            self as core, Mention, Signal,
            links::{self, Link, Look},
            page::{self, Click},
        },
    },
    state::HostItem,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FontStyle, FontWeight, InteractiveElement,
    InteractiveText, IntoElement, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window, anchored, deferred, div,
    prelude::FluentBuilder, px, svg,
};
use gpui_kit::text::{TextMark, html_tag, looks_between};
use gpui_kit::press::{OpensOnPress as _, PicksOnRelease as _};
use gpui_kit::{
    ActiveTheme, Disableable, Selectable, Sizable, Theme,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
    tooltip::Tooltip,
};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::{
    side_pages::widgets,
    skin::Skin,
    ui::{Metrics, column, flat, icon, row},
};

/// The window a chat's Signal is drawn in (Baude's, Record's reader): its chat (the one shown, its folder, its history
/// as the reader reads it), the hosts it reaches, its Git and Files pages, where a name's link goes, and its links'
/// finding and opening (the chat's Markdown links).
pub trait SignalHost: Sized + 'static {
    /// The Signal page's state (its filter, the card shown, the toast).
    fn signal_state(&mut self) -> &mut State;
    /// The chat shown, and its folder (the chat's own, else the window's).
    fn signal_chat(&self) -> Option<HostItem>;
    fn signal_cwd(&self) -> Option<String>;
    fn signal_selection(&self) -> u64 { 0 }
    fn signal_unresolved(&mut self, surface: &str, detail: Option<core::Ref>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = detail.filter(|r| r.data.db.is_some() || r.locations.iter().any(|l| matches!(l.role.as_str(), "table" | "column"))) {
            show_definition(self, r, window, cx);
        } else {
            show_ref(self, surface, cx);
        }
    }
    fn has_signal_page(&self) -> bool { false }
    fn signal_place(&self) -> Option<core::glossary::Place> { None }
    /// How long the chat's history is, and the history as Signal's reader reads it (chat_events).
    fn signal_history_len(&self) -> usize;
    fn signal_events(&self) -> Vec<core::reader::Event>;
    /// A scene's asks for the Signal page (signal-on, and the rest).
    fn signal_scene(&self) -> Vec<String> {
        Vec::new()
    }
    fn signal_client(&self, host: &str) -> Option<client_core::connection::Client>;
    fn signal_runtime(&self) -> tokio::runtime::Handle;
    /// The side panel's Git and Files pages, where a commit's or a file's link goes.
    fn signal_git(&self) -> Option<Entity<crate::side_pages::git::GitPage>>;
    fn signal_files(&self) -> Option<Entity<crate::side_pages::files::FilesPage>>;
    /// The side panel's page shown (Git, Signal).
    fn signal_show_page(&mut self, page: Page, cx: &mut Context<Self>);
    /// The chat laid out again (its replies' links changed).
    fn signal_relink(&mut self) {}
    /// A file at its line, in the code viewer.
    fn signal_open_code(&mut self, path: &str, line: Option<i64>, cx: &mut Context<Self>);
    /// A name run in a local cluster, or a table, shown in the window's own view; false: it has none (the name's popover
    /// instead).
    fn signal_open_kubernetes(&mut self, _context: &str, _ns: Option<&str>, _kind: Option<&str>, _name: Option<&str>) -> bool {
        false
    }
    fn signal_open_database(&mut self, _container: &str, _database: &str, _schema: &str, _table: Option<&str>, _column: Option<&str>) -> bool {
        false
    }
    /// The paths and addresses in a reply's text, as links (md_links'), and one of them opened.
    fn signal_find_links(text: &str) -> Vec<(Range<usize>, String)>;
    fn signal_open_url(this: &gpui::WeakEntity<Self>, url: &str, cx: &mut App);
    /// A link in a reply right-clicked: its menu shown at a point of the window (a name's: what it copies).
    fn signal_link_menu(this: &gpui::WeakEntity<Self>, link: LinkAt, at: Point<Pixels>, window: &mut Window, cx: &mut App);
}

// ------------------------------------------------------------------------------------------- the window's Signal --

/// A popover open over the window: its name, which (names or lookup), where it points.
#[derive(Clone)]
pub struct Pop {
    surface: String,
    lookup: bool,
    at: Point<Pixels>,
    /// What the reader says it is (not in the code, an outside tool), when that's what it shows.
    explain: Option<core::Ref>,
    // Explicit palette choices work independently of automatic links in chat text.
    project: Option<String>,
}

#[derive(Default)]
struct Win {
    chat: Option<HostItem>,
    cwd: String,
    on: bool,
    links: bool,
    signal: Option<Arc<Signal>>,
    watched: Option<usize>,
    queued: BTreeSet<String>,
    /// The chat's replies' links, as last found.
    found: links::Kept,
    hovered: Option<String>,
    pop: Option<Pop>,
    menu: bool,
    /// When a press outside closed the menu: the button's own press, closing it, doesn't open it again (#662).
    menu_closed: Option<std::time::Instant>,
    /// The chat's replies as they're drawn, in order (the reader's), and the reply the link clicked last is in.
    replies: Vec<String>,
    message: Option<String>,
    /// The reader's page open.
    reading: bool,
    /// Where names run in your local clusters, as last asked (kube_running), by their run names.
    running: std::collections::HashMap<Vec<String>, Option<Vec<core::resolve::Running>>>,
    /// The pointer's last place over a reply (where a popover points).
    pointer: Point<Pixels>,
    names_seen: usize,
    blocks_seen: usize,
}

/// The chat's history as Signal's reader reads it (signal_reader_events).
pub fn chat_events(blocks: &[client_core::history::ChatBlock]) -> Vec<core::reader::Event> {
    use client_core::history::ChatBlock;
    use core::reader::Event;
    let mut out = Vec::new();
    for b in blocks {
        match b {
            ChatBlock::User(t) | ChatBlock::StartPrompt { text: t, .. } => out.push(Event::You(t.clone())),
            // (pictures sent: nothing Signal reads)
            ChatBlock::Pictures(_) => {}
            ChatBlock::Reply(t) => out.push(Event::Reply(t.clone())),
            ChatBlock::Tool(call) => {
                out.push(Event::Call {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    input: call.input.clone(),
                });
                if let Some(o) = &call.output {
                    out.push(Event::Result {
                        id: call.id.clone(),
                        text: o.clone(),
                    });
                }
            }
            ChatBlock::Thinking(_) | ChatBlock::Compaction(_) | ChatBlock::TaskNote(_) | ChatBlock::Note(_) | ChatBlock::Fold { .. } | ChatBlock::Tools(_) | ChatBlock::Interrupted | ChatBlock::ApiError(_) | ChatBlock::InboxReply(_) => {}
        }
    }
    out
}

thread_local! {
    /// Each window's page state, by its shell (⌘N: windows of their own chats), and the window acted in now.
    static WINS: RefCell<std::collections::HashMap<Option<gpui::EntityId>, Win>> = RefCell::default();
    static ACTIVE: std::cell::Cell<Option<gpui::EntityId>> = const { std::cell::Cell::new(None) };
}

/// The window whose page state `with` reads now: set as a window refreshes, draws, or takes a mouse or key event.
pub fn enter(shell: gpui::EntityId) {
    ACTIVE.with(|a| a.set(Some(shell)));
}

/// A window's state let go of (its shell gone).
pub fn forget(shell: gpui::EntityId) {
    WINS.with_borrow_mut(|w| {
        w.remove(&Some(shell));
    });
    OPEN_KUBE.with_borrow_mut(|k| {
        k.remove(&shell);
    });
}

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> R {
    let active = ACTIVE.with(std::cell::Cell::get);
    WINS.with(|w| f(w.borrow_mut().entry(active).or_default()))
}

fn current() -> Option<Arc<Signal>> {
    with(|w| w.signal.clone())
}

fn chat_id() -> String {
    with(|w| w.chat.as_ref().map(|c| c.id.clone()).unwrap_or_default())
}

/// What the page keeps while another is shown: its filter, the card shown, the scenes' asks done.
#[derive(Default)]
pub struct State {
    git_pick: Option<GitPick>,
    pub picked_place: Option<core::glossary::Place>,
    opened_definition: Option<(String, core::Ref)>,
    picks: client_core::ref_search::Picks,
    looking: Option<String>,
    tables: Option<(Option<String>, Vec<client_core::db_view::Target>)>,
    search: Option<Entity<InputState>>,
    card: Option<String>,
    scened: BTreeSet<String>,
    toast: Option<(String, bool, std::time::Instant)>,
}

/// The window's Signal as the chat shown says (apply_chat_signal): something happens only when the chat or its
/// folder changed.
pub fn window<H: SignalHost>(shell: &mut H, cx: &mut Context<H>) {
    enter(cx.entity_id());
    let me = cx.entity_id();
    if OPEN_KUBE.with(|f| !f.borrow().contains_key(&me)) {
        let weak = cx.entity().downgrade();
        OPEN_KUBE.with(|f| {
            f.borrow_mut().insert(me, Box::new(move |r: core::resolve::Running, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| {
                    if this.signal_open_kubernetes(
                        &r.context,
                        Some(&r.namespace),
                        Some(&r.kind),
                        Some(&r.name),
                    ) { cx.notify(); }
                });
            }))
        });
    }
    // (the chat in order, your messages and its calls too, for the reader to read and the tool cards' calls)
    let blocks = shell.signal_history_len();
    if let Some(signal) = current()
        && with(|w| std::mem::replace(&mut w.blocks_seen, blocks) != blocks)
    {
        signal.follow_chat(&shell.signal_events());
    }
    let item = shell.signal_chat();
    let cwd = shell.signal_cwd().unwrap_or_default();
    let changed = with(|w| {
        let changed = w.chat != item || w.cwd != cwd;
        if changed {
            w.chat = item.clone();
            w.cwd = cwd.clone();
            w.queued.clear();
            w.found.clear();
            w.replies.clear();
            let (on, links) = core::chat_switches(item.as_ref().map(|i| i.id.as_str()));
            w.on = on;
            w.links = links;
        }
        changed
    });
    if changed {
        cancel_pick(shell, cx);
        shell.signal_state().picked_place = None;
        shell.signal_state().opened_definition = None;
        set_signal(shell, None, None, false, cx);
    }
    for ask in shell.signal_scene() {
        if shell.signal_state().scened.contains(&ask) {
            continue;
        }
        let done = match ask.as_str() {
            "signal-on" => {
                set_signal(shell, Some(true), None, false, cx);
                true
            }
            "signal-reader:off" => {
                core::set_option("reader", false);
                true
            }
            "signal-reader:on" => {
                core::set_option("reader", true);
                true
            }
            "signal-lsp:on" => {
                core::set_option("lsp", true);
                true
            }
            "signal-links:off" => {
                set_signal(shell, None, Some(false), false, cx);
                true
            }
            "signal-menu" => {
                with(|w| w.menu = true);
                true
            }
            _ => {
                if let Some(name) = ask.strip_prefix("signal-stale:") {
                    let found = current()
                        .is_some_and(|s| s.with(|st| st.refs.get(name).is_some_and(|r| r.found())));
                    if found {
                        current().unwrap().mark_stale(name);
                    }
                    found
                } else if let Some(name) = ask.strip_prefix("signal-hover:") {
                    // (the pointer on a name's link: its Git row lit, its database looked for)
                    if let Some(sig) = current()
                        && sig.with(|st| st.refs.get(name).is_some_and(|r| r.found()))
                    {
                        if page::db_target(&sig, name, None).is_some() {
                            sig.prefetch_db();
                        }
                        let lit = page::hover(&sig, name);
                        if let Some(git) = shell.signal_git() {
                            git.update(cx, |git, cx| git.hover(lit, cx));
                        }
                    }
                    false
                } else if let Some(name) = ask.strip_prefix("signal-git:") {
                    let found = current().and_then(|sig| match page::click(&sig, name) {
                        Click::Git { rev, sha, folder } => Some((rev, sha, folder)),
                        _ => None,
                    });
                    match found {
                        Some((rev, sha, folder)) => {
                            show_git(shell, rev, sha, folder, cx);
                            true
                        }
                        None => false,
                    }
                } else if let Some(name) = ask.strip_prefix("signal-card:") {
                    let found = current().is_some_and(|s| {
                        s.with(|st| st.refs.get(name).is_some_and(|r| r.status != "pending"))
                    });
                    if found {
                        shell.signal_state().card = Some(name.to_owned());
                    }
                    found
                } else if let Some(name) = ask.strip_prefix("signal-pop:") {
                    let ready = current().is_some_and(|s| {
                        !s.busy()
                            && s.with(|st| st.refs.get(name).is_some_and(|r| r.status != "pending"))
                    });
                    if ready {
                        // (pointing at the reply's first line, as near the link as the scene can say)
                        let at = gpui::point(px(420.), px(150.));
                        with(|w| {
                            w.pointer = at;
                            w.pop = Some(Pop {
                                surface: name.to_owned(),
                                lookup: false,
                                at,
                                project: None,
                                explain: None,
                            });
                        });
                    }
                    ready
                } else {
                    // (the page's own asks, signal-reader-open: the page marks them done)
                    false
                }
            }
        };
        if done {
            shell.signal_state().scened.insert(ask);
        }
    }
}

/// This chat's two switches (None: as they are), saved for the chat if save (set_signal).
pub fn set_signal<H: SignalHost>(
    shell: &mut H,
    on: Option<bool>,
    links: Option<bool>,
    save: bool,
    cx: &mut Context<H>,
) {
    let (was_on, chat, cwd) = with(|w| {
        (
            w.on && w.signal.as_ref().is_some_and(|s| !s.halted()),
            w.chat.clone(),
            w.cwd.clone(),
        )
    });
    let (on, links) = with(|w| {
        if let Some(on) = on {
            w.on = on;
        }
        if let Some(links) = links {
            w.links = links;
        }
        (w.on, w.links)
    });
    if save && let Some(chat) = &chat {
        core::keep_chat_switches(&chat.id, on, links);
    }
    let keep = !cwd.is_empty() && (on || links);
    let signal = keep.then(|| match shell.signal_place() {
        Some(place) => Signal::for_place(&cwd, place, !on),
        None => Signal::for_folder(&cwd, !on),
    });
    // (what it asks the chat's host: the running databases, the name catalogue)
    if let (Some(s), Some(chat)) = (&signal, &chat)
        && let Some(client) = shell.signal_client(&chat.host)
    {
        s.set_host(Some(core::live::Host {
            client,
            runtime: shell.signal_runtime(),
        }));
        with(|w| w.blocks_seen = usize::MAX);
    }
    let mut stopped = Vec::new();
    if let Some(s) = &signal {
        if on {
            s.start();
        } else if !s.halted() {
            stopped = s.stop();
        }
    }
    let old = with(|w| {
        w.queued.clear(); // (the replies queued again, as they're drawn: set_signal)
        w.found.clear();
        std::mem::replace(&mut w.signal, signal.clone())
    });
    if let Some(old) = old
        && signal.as_ref().is_none_or(|s| !Arc::ptr_eq(s, &old))
        && !old.halted()
    {
        stopped = old.stop();
    }
    if save {
        if on && !was_on {
            shell.signal_state().toast = Some((
                core::switched_toast(true, links, &[]),
                true,
                std::time::Instant::now(),
            ));
        } else if !on && was_on {
            shell.signal_state().toast = Some((
                core::switched_toast(false, links, &stopped),
                false,
                std::time::Instant::now(),
            ));
        }
    }
    if let Some(s) = &signal {
        watch(s, cx);
    }
    relink(shell);
    cx.notify();
}

/// The transcript laid out again (its replies' links changed).
fn relink<H: SignalHost>(shell: &mut H) {
    shell.signal_relink();
}

/// Each change Signal says: the replies linked again when what's known of the names changed, the window drawn.
fn watch<H: SignalHost>(signal: &Arc<Signal>, cx: &mut Context<H>) {
    let id = Arc::as_ptr(signal) as usize;
    if with(|w| w.watched == Some(id)) {
        return;
    }
    with(|w| w.watched = Some(id));
    let mut changes = signal.subscribe();
    cx.spawn(async move |weak, cx| {
        while changes.changed().await.is_ok() {
            if with(|w| w.watched != Some(id)) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = changes.borrow_and_update();
            let Some(signal) = current() else { continue };
            let names = signal.with(|s| {
                let mut h = 0usize;
                for (k, r) in &s.refs {
                    h = h
                        .wrapping_mul(31)
                        .wrapping_add(k.len() + r.status.len() * 7 + r.locations.len());
                }
                h
            });
            let relinked = with(|w| {
                let changed = w.names_seen != names;
                w.names_seen = names;
                changed && w.links
            });
            if weak
                .update(cx, |this, cx| {
                    if relinked {
                        relink(this);
                    }
                    window(this, cx);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

// ---------------------------------------------------------------------------------------------- the header --

/// The header's Signal button: lit while Signal runs for the chat, its tooltip what it's doing, a click its popover
/// of this chat's two switches (signal_menu).
pub fn header_button<H: SignalHost>(header_ink: Option<gpui::Hsla>, cx: &mut Context<H>) -> AnyElement {
    let theme = cx.theme().clone();
    let (on, links, signal, open) = with(|w| (w.on, w.links, w.signal.clone(), w.menu));
    let (tip, css) = core::button_state(signal.as_deref(), on, links);
    // Signal sits directly on the title bar, outside the raised button faces.
    let running = css.contains(&"ref-on");
    let ink = if running {
        header_ink.unwrap_or(theme.primary)
    } else if css.contains(&"ref-links") {
        header_ink.map_or_else(|| theme.primary.opacity(0.5), |ink| ink.opacity(0.85))
    } else {
        header_ink.unwrap_or(theme.foreground)
    };
    let button = flat("signal-button")
        .tooltip(tip)
        .child(icon("adwaita/insert-link-symbolic.svg").text_color(ink))
        .opens_on_press(open, cx.listener(|_, _, _, cx| {
            with(|w| {
                let just_closed = w.menu_closed.take().is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(250));
                w.menu = !w.menu && !just_closed;
            });
            cx.notify();
        }));
    let menu = open.then(|| {
        let line = |id: &'static str,
                    title: String,
                    detail: String,
                    value: bool,
                    which: u8,
                    cx: &mut Context<H>| {
            row()
                .id(id)
                .gap(px(12.))
                .h(px(28.))
                .w_full()
                .child(div().flex_1().child(title))
                .child(
                    Switch::new(SharedString::from(format!("{id}-switch")))
                        .checked(value)
                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                            if which == 0 {
                                set_signal(this, None, Some(*on), true, cx);
                            } else {
                                set_signal(this, Some(*on), None, true, cx);
                            }
                        })),
                )
                .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
        };
        let body = column()
            .id("signal-menu")
            .occlude()
            .picks_on_release()
            .w(px(310.))
            .gap(px(10.))
            .pt(px(12.))
            .pb(px(10.))
            .px(px(14.))
            .rounded(px(10.))
            .bg(theme.popover)
            .shadow_md()
            .child(line(
                "signal-show",
                say("signal_menu.show_links", &[]),
                say("signal_menu.show_links_detail", &[]),
                links,
                0,
                cx,
            ))
            .child(line(
                "signal-run",
                say("signal_menu.activate", &[]),
                say("signal_menu.activate_detail", &[]),
                on,
                1,
                cx,
            ))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| {
                with(|w| {
                    if w.menu {
                        w.menu = false;
                        w.menu_closed = Some(std::time::Instant::now());
                    }
                });
                cx.notify();
            }));
        div().absolute().top_full().right_0().mt(px(4.)).child(
            deferred(
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(1),
        )
    });
    div()
        .relative()
        .child(button)
        // Keep the running state distinct when the header supplies a single ink.
        .when(running && header_ink.is_some(), |el| {
            el.child(div().absolute().bottom(px(2.)).left(px(8.)).right(px(8.)).h(px(2.)).bg(ink))
        })
        .children(menu)
        .into_any_element()
}

// ----------------------------------------------------------------------------------------- links in replies --

/// A reply's Signal links, queueing it for Signal (once): empty with links hidden or none found.
fn reply_links(text: &str) -> Rc<Vec<Link>> {
    let Some(signal) = current() else {
        return Rc::default();
    };
    let message = links::message_key(text);
    let (on, show, first) = with(|w| (w.on, w.links, w.queued.insert(message.clone())));
    if first {
        signal.queue(
            text,
            Mention {
                session: chat_id(),
                message: message.clone(),
                written_at: None,
            },
            Vec::new(),
            on,
        );
    }
    if !show {
        return Rc::default();
    }
    signal.with(|s| with(|w| w.found.links(s, text, &message)))
}

/// Blocks drawn one under another: a reply's, or those of a quote in it.
struct Flow {
    out: gpui::Div,
    /// The last block's depth in a list (0: not in one); None: none yet.
    last: Option<usize>,
    lists: Vec<Option<u64>>,
    /// The marker of a list's item that starts with a quote, code or a table, till that's drawn beside it.
    marker: Option<AnyElement>,
}

impl Flow {
    fn new() -> Self {
        Self { out: column(), last: None, lists: Vec::new(), marker: None }
    }

    /// drawn put under what's here: an item of a list (depth), or a block of its own (0), under its item if it's in one.
    fn add(&mut self, drawn: AnyElement, depth: usize) {
        // (a list's items none apart, other blocks 0.35rem, as the chat's Markdown has them)
        let gap = self.last.is_some_and(|last| last == 0 || depth == 0 && self.marker.is_none());
        self.last = Some(depth);
        let row = match self.marker.take() {
            Some(marker) => row().items_start().child(marker).child(div().flex_1().min_w_0().child(drawn)),
            None if depth == 0 => div().pl(px(match self.lists.len() {
                0 => 0.,
                deep => 6. + 18. * deep as f32,
            })).child(drawn),
            None => div().child(drawn),
        };
        self.out.extend([row.when(gap, |d| d.mt(gpui::rems(0.35))).into_any_element()]);
    }
}

/// A block of code as Markdown of its own, whatever it was in: a quote's marks or a list's indent not in its lines.
fn fenced(kind: &CodeBlockKind, code: &str) -> String {
    let ticks = code.split(|c| c != '`').map(str::len).max().unwrap_or_default();
    let fence = "`".repeat(3.max(ticks + 1));
    let lang = match kind {
        CodeBlockKind::Fenced(lang) => lang.split(['`', ' ']).next().unwrap_or_default(),
        CodeBlockKind::Indented => "",
    };
    format!("{fence}{lang}\n{}\n{fence}", code.strip_suffix('\n').unwrap_or(code))
}

/// A table's lines without the marks of the quotes it's in, or its list's indent.
fn unquoted(table: &str) -> String {
    table.lines().map(|line| line.trim_start_matches([' ', '\t', '>'])).collect::<Vec<_>>().join("\n")
}

/// A reply drawn with its Signal links (None: it has none, and the transcript's markdown view draws it): its
/// paragraphs, headings, list items and quotes as interactive text, the rest (code, tables) by the markdown view.
/// red_words: words of its prose drawn in red, as TextView::red_words has them.
pub fn reply<H: SignalHost>(
    text: &str,
    index: usize,
    shell: &gpui::WeakEntity<H>,
    metrics: Metrics,
    red_words: Option<&gpui_kit::text::WordFinder>,
    markdown: &dyn Fn(SharedString, &str, &mut Window, &mut App) -> AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let found = reply_links(text);
    if found.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    let mut base = window.text_style();
    base.color = theme.foreground;
    base.font_size = px(metrics.body).into();
    // (a quote's words in its own shade)
    let quoted = gpui::TextStyle { color: base.color.opacity(theme.quote_opacity), ..base.clone() };
    let mut flow = Flow::new();
    // (what's round the quote it's in)
    let mut around: Vec<Flow> = Vec::new();
    let mut block: Option<(
        String,
        Vec<(Range<usize>, Style)>,
        Vec<(Range<usize>, usize)>,
        u8,
        usize,
    )> = None;
    let mut styles: Vec<Style> = Vec::new();
    // (a code block, a table or a block of HTML, by the markdown view: where it starts, its kind if it's code, and what
    // it says, once it's begun)
    let mut raw: Option<(usize, Option<CodeBlockKind>, String)> = None;
    let mut n = 0usize;
    let events: Vec<_> = Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES)
        .into_offset_iter()
        .collect();
    let mut urls = Vec::new();
    let tags = tag_looks(&events, &mut urls);
    let addresses = RefCell::new(urls);
    let flush = |block: &mut Option<(
        String,
        Vec<(Range<usize>, Style)>,
        Vec<(Range<usize>, usize)>,
        u8,
        usize,
    )>,
                 flow: &mut Flow,
                 in_quote: bool,
                 n: &mut usize,
                 window: &mut Window,
                 cx: &mut App| {
        if let Some((plain, mut runs, linked, level, depth)) = block.take() {
            if plain.trim().is_empty() {
                return;
            }
            // (not over code or a link; found here, before a link's logo or count goes into the text)
            for r in red_words.map(|find| find(&plain)).unwrap_or_default() {
                let over = |o: &Range<usize>| o.start < r.end && r.start < o.end;
                let taken = linked.iter().any(|(l, _)| over(l))
                    || runs.iter().any(|(c, style)| matches!(style, Style::Code | Style::Link(_) | Style::Elsewhere) && over(c));
                if !taken {
                    runs.push((r, Style::Red));
                }
            }
            *n += 1;
            let base = if in_quote { &quoted } else { &base };
            let drawn = paragraph(
                index, *n, plain, runs, linked, level, depth, &found, &addresses.borrow(), shell, metrics, &theme, base, window, cx,
            );
            flow.add(drawn, depth);
        }
    };
    let mut raws = 0usize;
    for (at_event, (event, range)) in events.into_iter().enumerate() {
        if let Some((start, _, said)) = &mut raw {
            match &event {
                Event::Text(t) | Event::Html(t) => said.push_str(t),
                Event::End(end @ (TagEnd::CodeBlock | TagEnd::Table | TagEnd::HtmlBlock)) => {
                    let start = *start;
                    let Some((_, code, said)) = raw.take() else { continue };
                    let written = match (code, end) {
                        (Some(kind), _) => fenced(&kind, &said),
                        (None, TagEnd::Table) => unquoted(&text[start..range.end]),
                        _ => said,
                    };
                    // (each its own id: a table and a code block in one reply are two views, never one drawn over the
                    // other)
                    raws += 1;
                    let id = SharedString::from(format!("reply-raw-{raws}"));
                    flow.add(markdown(id, &written, window, cx), 0);
                }
                _ => {}
            }
            continue;
        }
        // (an item that starts with one of these: its marker beside it)
        if matches!(event, Event::Start(Tag::CodeBlock(_) | Tag::Table(_) | Tag::HtmlBlock | Tag::BlockQuote(_) | Tag::Heading { .. }))
            && let Some((plain, .., depth)) = block.take_if(|(plain, .., depth)| *depth > 0 && plain.ends_with('\u{2003}'))
        {
            n += 1;
            let base = if around.is_empty() { &base } else { &quoted };
            flow.marker = Some(paragraph(
                index, n, plain, Vec::new(), Vec::new(), 0, depth, &found, &[], shell, metrics, &theme, base, window, cx,
            ));
        }
        match event {
            Event::Start(tag @ (Tag::CodeBlock(_) | Tag::Table(_) | Tag::HtmlBlock)) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                let code = match tag {
                    Tag::CodeBlock(kind) => Some(kind),
                    _ => None,
                };
                raw = Some((range.start, code, String::new()));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                around.push(std::mem::replace(&mut flow, Flow::new()));
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                if let Some(outer) = around.pop() {
                    let quote = std::mem::replace(&mut flow, outer);
                    flow.add(gpui_kit::text::quoted(quote.out, base.color, cx).into_any_element(), 0);
                }
            }
            Event::Rule => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                flow.last = Some(0);
                flow.out.extend([div().h(px(1.)).my(px(6.)).bg(theme.border).into_any_element()]);
            }
            Event::Start(Tag::Paragraph) => {
                if block.is_none() {
                    block = Some((String::new(), Vec::new(), Vec::new(), 0, 0));
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                block = Some((String::new(), Vec::new(), Vec::new(), level as u8, 0));
            }
            Event::End(TagEnd::Paragraph) | Event::End(TagEnd::Heading(_)) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx)
            }
            Event::Start(Tag::List(first)) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                flow.lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                flow.lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                let depth = flow.lists.len().max(1);
                let marker = match flow.lists.last_mut() {
                    Some(Some(k)) => {
                        let m = format!("{k}.");
                        *k += 1;
                        m
                    }
                    _ => {
                        // (by every list it's in, those round its quote too)
                        if (depth + around.iter().map(|flow| flow.lists.len()).sum::<usize>()) % 2 == 1 {
                            "•".into()
                        } else {
                            "◦".into()
                        }
                    }
                };
                block = Some((
                    format!("{marker}\u{2003}"),
                    Vec::new(),
                    Vec::new(),
                    0,
                    depth,
                ));
            }
            Event::End(TagEnd::Item) => {
                flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
                // (what it started with had nothing to draw: its marker alone)
                if let Some(marker) = flow.marker.take() {
                    flow.add(marker, flow.lists.len());
                }
            }
            // (a link as written, on the web: Signal's own are found by name, below)
            Event::Start(Tag::Link { dest_url, .. }) if web_address(&dest_url) => {
                let mut urls = addresses.borrow_mut();
                styles.push(Style::Link(urls.len()));
                urls.push(dest_url.to_string());
            }
            Event::Start(Tag::Link { .. }) => styles.push(Style::Elsewhere),
            Event::End(TagEnd::Link) if matches!(styles.last(), Some(Style::Link(_) | Style::Elsewhere)) => {
                styles.pop();
            }
            Event::Start(Tag::Strong) => styles.push(Style::Bold),
            Event::Start(Tag::Emphasis) => styles.push(Style::Italic),
            Event::Start(Tag::Strikethrough) => styles.push(Style::Strike),
            Event::End(TagEnd::Strong)
            | Event::End(TagEnd::Emphasis)
            | Event::End(TagEnd::Strikethrough) => {
                styles.pop();
            }
            Event::Text(t) | Event::Code(t) => {
                let code = text[range.clone()].starts_with('`');
                let b = block.get_or_insert_with(|| (String::new(), Vec::new(), Vec::new(), 0, 0));
                let at = b.0.len();
                b.0.push_str(&t);
                let span = at..b.0.len();
                b.1.extend(looks(&styles, &tags, at_event).map(|s| (span.clone(), s)));
                if code {
                    b.1.push((span.clone(), Style::Code));
                }
                if looks(&styles, &tags, at_event).any(|s| matches!(s, Style::Link(_))) {
                    continue;
                }
                // (the Signal links in this stretch of the source, where they land in the plain text)
                for (i, l) in found.iter().enumerate() {
                    if l.start >= range.start && l.end <= range.end {
                        if code {
                            b.2.push((span.clone(), i));
                        } else if let Some(off) = t.find(&text[l.start..l.end]) {
                            b.2.push((at + off..at + off + (l.end - l.start), i));
                        }
                    }
                }
            }
            Event::SoftBreak => {
                if let Some(b) = block.as_mut() {
                    b.0.push('\n');
                }
            }
            Event::HardBreak => {
                if let Some(b) = block.as_mut() {
                    b.0.push('\n');
                }
            }
            // (<module>, Vec<String>: seen as they are in the chat's Markdown; <b>, till its </b>: bold)
            Event::InlineHtml(t) => {
                let words = between_brackets(&t);
                if !words.is_empty() {
                    let b = block.get_or_insert_with(|| (String::new(), Vec::new(), Vec::new(), 0, 0));
                    let at = b.0.len();
                    b.0.push_str(words);
                    let span = at..b.0.len();
                    b.1.extend(looks(&styles, &tags, at_event).map(|s| (span.clone(), s)));
                }
            }
            _ => {}
        }
    }
    flush(&mut block, &mut flow, !around.is_empty(), &mut n, window, cx);
    Some(flow.out.into_any_element())
}

/// The looks of the words at an event: Markdown's, and those of the tags round it.
fn looks<'a>(styles: &'a [Style], tags: &'a [(Range<usize>, Style)], at: usize) -> impl Iterator<Item = Style> + 'a {
    styles.iter().copied().chain(tags.iter().filter(move |(over, _)| over.contains(&at)).map(|(_, s)| *s))
}

/// The looks HTML's own tags in a line give, each over the events between it and its end: paired only with one in the same
/// words (the paragraph, or the bold inside it), as the chat's Markdown pairs them.
fn tag_looks(events: &[(Event, Range<usize>)], addresses: &mut Vec<String>) -> Vec<(Range<usize>, Style)> {
    let mut looks = Vec::new();
    let mut within = vec![Vec::new()];
    for (at, (event, _)) in events.iter().enumerate() {
        match event {
            Event::Start(_) => within.push(Vec::new()),
            Event::End(_) => looks.extend(looks_between(within.pop().unwrap_or_default())),
            Event::InlineHtml(raw) => {
                if let (Some(tags), Some(tag)) = (within.last_mut(), html_tag(raw)) {
                    tags.push((at, tag));
                }
            }
            _ => {}
        }
    }
    looks.into_iter().map(|(range, mark)| (range, tag_style(mark, addresses))).collect()
}

/// A tag's look as this view draws it; a link's address kept with the others.
fn tag_style(mark: TextMark, addresses: &mut Vec<String>) -> Style {
    match mark.link {
        Some(link) if web_address(&link.url) => {
            addresses.push(link.url.to_string());
            Style::Link(addresses.len() - 1)
        }
        Some(_) => Style::Elsewhere,
        None if mark.bold => Style::Bold,
        None if mark.italic => Style::Italic,
        None if mark.strikethrough => Style::Strike,
        None => Style::Code,
    }
}

/// An address opened on the web, or written to.
fn web_address(url: &str) -> bool {
    ["https://", "http://", "mailto:"].iter().any(|s| url.starts_with(s))
}

/// What's drawn of what Markdown takes for a tag: as it's written where it isn't one of HTML's, a <br>'s new line.
fn between_brackets(raw: &str) -> &str {
    if !gpui_kit::text::is_html(raw) {
        return raw;
    }
    let name = raw.trim_start_matches('<').split([' ', '/', '>', '\n']).next().unwrap_or_default();
    if name.eq_ignore_ascii_case("br") { "\n" } else { "" }
}

#[cfg(test)]
mod bracket_tests {
    /// What each stretch of words in md is drawn as, by the tags round it.
    fn drawn(md: &str) -> String {
        let events: Vec<_> = super::Parser::new_ext(md, super::Options::ENABLE_STRIKETHROUGH).into_offset_iter().collect();
        let tags = super::tag_looks(&events, &mut Vec::new());
        let words = events.iter().enumerate().filter_map(|(at, (event, _))| match event {
            super::Event::Text(t) | super::Event::Code(t) => {
                let looks = super::looks(&[], &tags, at).map(|s| match s {
                    super::Style::Bold => 'b',
                    super::Style::Italic => 'i',
                    super::Style::Strike => 's',
                    super::Style::Code => 'c',
                    _ => 'l',
                });
                Some(format!("{t}:{}", looks.collect::<String>()))
            }
            _ => None,
        });
        words.collect::<Vec<_>>().join("|")
    }

    #[test]
    fn blocks_in_a_quote_are_markdown_of_their_own() {
        use super::{CodeBlockKind, fenced, unquoted};
        assert_eq!(fenced(&CodeBlockKind::Fenced("sh".into()), "ls\n\nls > a\n"), "```sh\nls\n\nls > a\n```");
        assert_eq!(fenced(&CodeBlockKind::Indented, "a ``` b"), "````\na ``` b\n````");
        assert_eq!(fenced(&CodeBlockKind::Fenced("md `x`".into()), "a"), "```md\na\n```");
        assert_eq!(unquoted("| a |\n\t| - |"), "| a |\n| - |");
        assert_eq!(unquoted("| a |\n> > | - |\n  > | b > c |"), "| a |\n| - |\n| b > c |");
    }

    #[test]
    fn a_tag_looks_only_as_far_as_its_end() {
        assert_eq!(drawn("a <b><i>both</i></b> z"), "a :|both:bi| z:");
        assert_eq!(drawn("<b>a <i>b</b> c</i> <B>d</B >"), "a :b|b:bi| c:i| :|d:b");
        // (one never ended: not by the next item's end, nor by one that's code)
        assert_eq!(drawn("- <b>one\n- <b>two</b>"), "one:|two:b");
        assert_eq!(drawn("<b>one `</b>`"), "one :|</b>:");
        assert_eq!(drawn("<b>use <code> here</b> now"), "use :b| here:b| now:");
        assert_eq!(drawn("**<a href=\"https://x.org\">x</a>**"), "x:l");
    }

    #[test]
    fn only_tags_of_htmls_go_unseen() {
        let shown = ["<T>", "<module>", "<path/to>", "<br>", "<br />", "<br class=\"x\">", "<sub>", "</sub>", "<!-- note -->"].map(super::between_brackets);
        assert_eq!(shown, ["<T>", "<module>", "<path/to>", "\n", "\n", "\n", "", "", ""]);
    }
}

/// A link in a reply under the pointer: an address, or one of Signal's names, as what it copies.
pub enum LinkAt {
    Url(String),
    Name(client_core::links::Copied),
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// A link as written: which of the block's addresses.
    Link(usize),
    /// A link's words that open nothing from here (a file beside another): as the text around them.
    Elsewhere,
    Bold,
    Italic,
    Strike,
    Code,
    /// A word marked in red (reply's red_words).
    Red,
}

/// One block of a reply as interactive text: its styles (code in the code's letters), its Signal links styled by how
/// far each lookup got with their logos before the found ones (LinkLabel), a click on one doing what open_ref does,
/// hovering one lighting its Git row, its summary its tooltip.
#[allow(clippy::too_many_arguments)]
fn paragraph<H: SignalHost>(
    index: usize,
    n: usize,
    plain: String,
    runs: Vec<(Range<usize>, Style)>,
    linked: Vec<(Range<usize>, usize)>,
    level: u8,
    depth: usize,
    found: &[Link],
    addresses: &[String],
    shell: &gpui::WeakEntity<H>,
    metrics: Metrics,
    theme: &Theme,
    base: &gpui::TextStyle,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // (what goes in: a count after a name with several matches, a place for a found one's logo before it)
    let mut plain = plain;
    let mut runs = runs;
    let mut linked = linked;
    let mut logos: Vec<(usize, &'static str)> = Vec::new();
    // (paths and addresses besides Signal's links linked too, as anywhere in a reply: not in code, not over one of its)
    let mut extra: Vec<(Range<usize>, String, bool)> = H::signal_find_links(&plain)
        .into_iter()
        .filter(|(r, _)| {
            let over = |o: &Range<usize>| o.start < r.end && r.start < o.end;
            !linked.iter().any(|(l, _)| over(l)) && !runs.iter().any(|(c, st)| matches!(st, Style::Code | Style::Link(_)) && over(c))
        })
        .map(|(r, url)| (r, url, true))
        .collect();
    // (a link written in several styles is one)
    for (r, st) in &runs {
        let Style::Link(i) = st else { continue };
        match extra.last_mut() {
            Some((last, url, false)) if last.end == r.start && *url == addresses[*i] => last.end = r.end,
            _ => extra.push((r.clone(), addresses[*i].clone(), false)),
        }
    }
    // (pull requests' as their pills, whichever found them)
    let mut pills: Vec<(Range<usize>, gpui_kit::text::Pill)> = linked
        .iter()
        .filter_map(|(r, i)| Some((r.clone(), crate::link_pills::named(found[*i].pull.as_ref()?, &plain[r.clone()], cx)?)))
        .chain(extra.iter().filter_map(|(r, url, bare)| Some((r.clone(), crate::link_pills::link(url, &plain[r.clone()], *bare, cx)?))))
        .collect();
    let mut inserts: Vec<(usize, String, Option<&'static str>)> = Vec::new();
    for (r, i) in linked.iter().filter(|(r, _)| !pills.iter().any(|(p, _)| p == r)) {
        let link = &found[*i];
        if let Look::Several(c) = link.look {
            inserts.push((r.end, c.to_string(), None));
        }
        if let Some(icon) = link.icon {
            inserts.push((r.start, "\u{2003}".into(), Some(icon)));
        }
    }
    inserts.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    let mut counts: Vec<Range<usize>> = Vec::new();
    for (at, text, logo) in inserts {
        plain.insert_str(at, &text);
        let len = text.len();
        let shift = |x: usize, start: bool| {
            if x > at || (x == at && start) {
                x + len
            } else {
                x
            }
        };
        for (r, _) in runs.iter_mut() {
            *r = shift(r.start, true)..shift(r.end, false);
        }
        let links = linked.iter_mut().map(|(r, _)| r).chain(extra.iter_mut().map(|(r, ..)| r)).chain(pills.iter_mut().map(|(r, _)| r));
        for r in links {
            *r = shift(r.start, true)..shift(r.end, false);
        }
        for r in counts.iter_mut() {
            *r = shift(r.start, true)..shift(r.end, false);
        }
        for (x, _) in logos.iter_mut() {
            if *x >= at {
                *x += len;
            }
        }
        match logo {
            Some(icon) => logos.push((at, icon)),
            None => counts.push(at..at + len),
        }
    }
    pills.sort_by_key(|(r, _)| r.start);
    let size = match level {
        1 => 22.,
        2 => 18.,
        3 => 16.,
        _ => metrics.body,
    };
    let spaced = gpui::TextStyle { font_weight: if level > 0 { FontWeight::BOLD } else { base.font_weight }, ..base.clone() };
    let (plain, moves, pills) = gpui_kit::text::place_pills(&plain, pills, &spaced, px(size), window);
    let moved = linked.iter_mut().map(|(r, _)| r).chain(extra.iter_mut().map(|(r, ..)| r)).chain(runs.iter_mut().map(|(r, _)| r)).chain(&mut counts);
    for r in moved {
        *r = moves.range(r);
    }
    for (at, _) in &mut logos {
        *at = moves.range(&(*at..*at)).start;
    }
    let pill_at = |r: &Range<usize>| pills.iter().find(|p| p.range == *r);
    // (the text cut where any style starts or ends; each piece a run of its own)
    let mut cuts: Vec<usize> = vec![0, plain.len()];
    cuts.extend(extra.iter().flat_map(|(r, ..)| [r.start, r.end]));
    cuts.extend(runs.iter().flat_map(|(r, _)| [r.start, r.end]));
    cuts.extend(linked.iter().flat_map(|(r, _)| [r.start, r.end]));
    cuts.extend(counts.iter().flat_map(|r| [r.start, r.end]));
    cuts.retain(|c| *c <= plain.len() && plain.is_char_boundary(*c));
    cuts.sort();
    cuts.dedup();
    let mono: SharedString = theme.mono_font_family.clone();
    let mut text_runs = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        // (a pill in the text's own letters, whatever its link's in)
        let pill = pills.iter().any(|p| p.range.start <= a && p.range.end >= b);
        let has = |s: Style| {
            !(pill && s == Style::Code) && runs.iter()
                .any(|(r, st)| *st == s && r.start <= a && r.end >= b)
        };
        let mut font = base.font();
        if has(Style::Code) {
            font.family = mono.clone();
        }
        if has(Style::Bold) || level > 0 {
            font.weight = FontWeight::BOLD;
        }
        if has(Style::Italic) {
            font.style = FontStyle::Italic;
        }
        let mut run = gpui::TextRun {
            len: b - a,
            font,
            color: if has(Style::Red) { theme.danger } else { base.color },
            background_color: has(Style::Code).then(|| theme.foreground.opacity(0.08)),
            underline: None,
            strikethrough: has(Style::Strike).then_some(gpui::StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
        };
        if let Some((_, i)) = linked.iter().find(|(r, _)| r.start <= a && r.end >= b) {
            let link = &found[*i];
            let (color, line): (gpui::Hsla, Option<gpui::Hsla>) = match link.look {
                Look::Found | Look::Several(_) => (theme.link, Some(theme.link)),
                Look::Pending => (theme.link.opacity(0.55), None),
                Look::NotFound => (gpui::rgb(0x8a8a8a).into(), Some(gpui::rgb(0xc0c0c0).into())),
                Look::Stale => (gpui::rgb(0xc27b00).into(), Some(gpui::rgb(0xc27b00).into())),
            };
            run.color = color;
            run.underline = line.map(|c| gpui::UnderlineStyle {
                thickness: px(1.),
                color: Some(c),
                wavy: link.look == Look::Stale,
            });
        }
        if extra.iter().any(|(r, ..)| r.start <= a && r.end >= b) {
            run.color = theme.link;
            run.underline = Some(gpui::UnderlineStyle { thickness: px(1.), color: Some(theme.link), wavy: false });
        }
        if counts.iter().any(|r| r.start <= a && r.end >= b) {
            run.color = base.color.opacity(0.6);
            run.underline = None;
        }
        text_runs.push(run);
    }
    let signals = linked.len();
    let extra_urls: Vec<String> = extra.iter().map(|(_, u, _)| u.clone()).collect();
    let mut ranges: Vec<Range<usize>> = linked.iter().map(|(r, _)| r.clone()).collect();
    let surfaces: Vec<(String, String, String)> = linked
        .iter()
        .map(|(r, i)| {
            (
                found[*i].surface.clone(),
                pill_at(r).map_or_else(|| found[*i].title.clone(), |p| p.pill.tip.to_string()),
                found[*i].href.clone(),
            )
        })
        .collect();
    let (s1, s2, s3) = (surfaces.clone(), surfaces.clone(), surfaces);
    let (r2, r3) = (ranges.clone(), ranges.clone());
    ranges.extend(extra.iter().map(|(r, ..)| r.clone()));
    let extra_tips: Vec<(Range<usize>, SharedString)> = extra.iter().filter_map(|(r, ..)| Some((r.clone(), pill_at(r)?.pill.tip.clone()))).collect();
    // (their tooltips are the interactive text's, over it)
    let seen_pills = pills.into_iter().map(|mut p| { p.pill.tip = SharedString::default(); p }).collect();
    let menu = {
        let (ranges, surfaces, urls, weak, layout_of) = (ranges.clone(), s3.clone(), extra_urls.clone(), shell.clone(), std::rc::Rc::new(std::cell::OnceCell::<gpui::TextLayout>::new()));
        (layout_of.clone(), move |ev: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
            let Some(at) = layout_of.get().and_then(|l| l.index_for_position(ev.position).ok()) else { return };
            let Some(i) = ranges.iter().position(|r| r.contains(&at)) else { return };
            let link = match urls.get(i.wrapping_sub(signals)) {
                Some(url) if i >= signals => LinkAt::Url(url.clone()),
                _ => {
                    let Some(signal) = current() else { return };
                    let message = links::decode(&surfaces[i].2).and_then(|(_, m)| m);
                    LinkAt::Name(page::copied(&signal, &surfaces[i].0, message.as_deref()))
                }
            };
            cx.stop_propagation();
            H::signal_link_menu(&weak, link, ev.position, window, cx);
        })
    };
    let weak = shell.clone();
    // (what's seen: the same runs as text under the chat's shared selection, selected and copied by the drag across
    // the chat (chat_select.rs); the interactive text over it, its ink clear, only for its links' clicks, hover and
    // tips, and where its logos go: both laid out alike)
    let mut highlights = Vec::new();
    let mut mono_ranges = Vec::new();
    let mut at = 0;
    for run in &text_runs {
        let r = at..at + run.len;
        at += run.len;
        if run.font.family == mono {
            mono_ranges.push(r.clone());
        }
        highlights.push((
            r,
            gpui::HighlightStyle {
                color: Some(run.color),
                font_weight: Some(run.font.weight),
                font_style: Some(run.font.style),
                background_color: run.background_color,
                underline: run.underline,
                strikethrough: run.strikethrough,
                ..Default::default()
            },
        ));
    }
    let seen = gpui_kit::text::SharedText::new(
        SharedString::from(format!("reply-seen:{index}:{n}")),
        SharedString::from(plain.clone()),
        highlights,
        window,
        cx,
    )
    .mono(mono_ranges)
    .pills(seen_pills, moves)
    // (a list's items copied a line apart; a paragraph or heading a paragraph of its own, a blank line between)
    .lines(depth > 0);
    let clear = gpui::transparent_black();
    let text_runs: Vec<gpui::TextRun> = text_runs
        .into_iter()
        .map(|mut run| {
            run.color = clear;
            run.background_color = None;
            run.underline = run.underline.map(|u| gpui::UnderlineStyle { color: Some(clear), ..u });
            run.strikethrough = None;
            run
        })
        .collect();
    let styled = StyledText::new(plain).with_runs(text_runs);
    let layout = styled.layout().clone();
    let _ = menu.0.set(layout.clone());
    let text = InteractiveText::new(SharedString::from(format!("reply:{index}:{n}")), styled)
        .on_click(ranges, move |i, window, cx| {
            if i >= signals {
                if let Some(url) = extra_urls.get(i - signals) {
                    H::signal_open_url(&weak, url, cx);
                }
                return;
            }
            let surface = s1[i].0.clone();
            with(|w| w.message = links::decode(&s1[i].2).and_then(|(_, m)| m));
            let at = window.mouse_position();
            let _ = weak.update(cx, |this, cx| {
                with(|w| w.pointer = at);
                open_ref(this, &surface, at, cx);
            });
        })
        .on_hover({
            let weak = shell.clone();
            move |ix, _e, _window, cx| {
                let uri = ix
                    .and_then(|ix| r2.iter().position(|r| r.contains(&ix)))
                    .map(|i| s2[i].0.clone());
                if with(|w| w.hovered == uri) {
                    return;
                }
                with(|w| w.hovered = uri.clone());
                // (a table or column: its running database looked for now, so a click opens it at once)
                if let (Some(s), Some(sig)) = (&uri, current())
                    && page::db_target(&sig, s, with(|w| w.message.clone()).as_deref()).is_some()
                {
                    sig.prefetch_db();
                }
                let lit = uri.and_then(|s| current().and_then(|sig| page::hover(&sig, &s)));
                let _ = weak.update(cx, |this, cx| {
                    if let Some(git) = this.signal_git() {
                        git.update(cx, |git, cx| git.hover(lit, cx));
                    }
                });
            }
        })
        .tooltip(move |ix, window, cx| {
            let tip: SharedString = match r3.iter().position(|r| r.contains(&ix)) {
                Some(i) => s3[i].1.clone().into(),
                None => extra_tips.iter().find(|(r, _)| r.contains(&ix))?.1.clone(),
            };
            Some(Tooltip::new(tip).build(window, cx))
        });
    let ink = base.color;
    let logo_px = (size * 0.9).round();
    let logos_layer = gpui::canvas(
        |_, _, _| (),
        move |_bounds, _, window, cx| {
            let line = layout.line_height();
            for (at, icon) in &logos {
                if let Some(p) = layout.position_for_index(*at) {
                    let top = p.y + (line - px(logo_px)) / 2.;
                    let bounds = gpui::Bounds::new(
                        gpui::point(p.x + px(1.), top),
                        gpui::size(px(logo_px), px(logo_px)),
                    );
                    // (a pull request's or an issue's logo in the colour of where it stands (signal.pr-*), the rest the
                    // text's)
                    let tint = match *icon {
                        "pr_open" => crate::theme::token("signal.pr-open", cx),
                        "pr_merged" => crate::theme::token("signal.pr-merged", cx),
                        "pr_closed" | "issue_closed" => crate::theme::token("signal.pr-closed", cx),
                        _ => None,
                    };
                    let _ = window.paint_svg(
                        bounds,
                        link_icon(icon),
                        None,
                        gpui::TransformationMatrix::unit(),
                        tint.unwrap_or(ink),
                        cx,
                    );
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .relative()
        .text_size(px(size))
        .when(depth > 0, |el| el.pl(px(6. + 18. * (depth - 1) as f32)))
        // (the seen text and the clear one over it in one box inside the item's indent: laid out at the same place)
        .child(div().relative().child(seen).child(div().absolute().top_0().left_0().size_full().on_mouse_down(gpui::MouseButton::Right, menu.1).child(text)))
        .child(logos_layer)
        .into_any_element()
}

/// A Signal link clicked (open_ref).
fn open_ref<H: SignalHost>(shell: &mut H, surface: &str, at: Point<Pixels>, cx: &mut Context<H>) {
    cancel_pick(shell, cx);
    let Some(signal) = current() else { return };
    let message = with(|w| w.message.clone());
    match page::click_in(&signal, surface, message.as_deref()) {
        Click::Explain(r) => with(|w| {
            w.pop = Some(Pop {
                surface: surface.to_owned(),
                lookup: false,
                at,
                project: None,
                explain: Some(r),
            })
        }),
        Click::Nothing => {}
        Click::Open { path, line } => shell.signal_open_code( &path, line, cx),
        Click::Schema => open_schema(shell, surface, at, cx),
        Click::Lookup => with(|w| {
            w.pop = Some(Pop {
                surface: surface.to_owned(),
                lookup: true,
                at,
                project: None,
                explain: None,
            })
        }),
        Click::Popover => with(|w| {
            w.pop = Some(Pop {
                surface: surface.to_owned(),
                lookup: false,
                at,
                project: None,
                explain: None,
            })
        }),
        Click::Git { rev, sha, folder } => show_git(shell, rev, sha, folder, cx),
        // (an issue of the feedback's opens in the app: after this, which it's in the middle of)
        Click::Url(url) => {
            let weak = cx.weak_entity();
            cx.defer(move |cx| H::signal_open_url(&weak, &url, cx));
        }
        Click::Card => show_ref(shell, surface, cx),
        Click::CommitFirst => match page::commit_now(&signal, surface) {
            Some(sha) => show_git(shell, None, Some(sha), None, cx),
            None => with(|w| {
                w.pop = Some(Pop {
                    surface: surface.to_owned(),
                    lookup: true,
                    at,
                    project: None,
                    explain: None,
                })
            }),
        },
    }
    cx.notify();
}

fn begin_lookup<H: SignalHost>(shell: &mut H, surface: &str, cx: &mut Context<H>) -> u64 {
    let id = shell.signal_state().picks.begin();
    let name = surface.to_owned();
    cx.spawn(async move |weak, cx| {
        cx.background_executor().timer(Duration::from_millis(250)).await;
        let _ = weak.update(cx, |this, cx| {
            let state = this.signal_state();
            if state.picks.waiting(id) {
                state.looking = Some(say("references.looking_for", &[("name", name.into())]));
                cx.notify();
            }
        });
    }).detach();
    id
}

/// A table or column: its running database's diagram, found off the main loop (open_db_name); without that view
/// (or the database), its popover.
fn open_schema<H: SignalHost>(shell: &mut H, surface: &str, at: Point<Pixels>, cx: &mut Context<H>) {
    cancel_pick(shell, cx);
    let Some(signal) = current() else { return };
    let message = with(|w| w.message.clone());
    let target = page::db_target(&signal, surface, message.as_deref());
    let name = surface.to_owned();
    let id = begin_lookup(shell, surface, cx);
    cx.spawn(async move |weak, cx| {
        let s2 = signal.clone();
        let found = cx
            .background_executor()
            .spawn(
                async move { target.and_then(|(t, c)| s2.locate_db(t.as_deref(), c.as_deref())) },
            )
            .await;
        let _ = weak.update(cx, |this, cx| {
            if !this.signal_state().picks.finish(id) { return; }
            this.signal_state().looking = None;
            let opened = found.is_some_and(|(t, c)| {
                this.signal_open_database(
                    &t.container,
                    &t.database,
                    &t.schema,
                    Some(&t.name),
                    c.as_deref(),
                )
            });
            if !opened {
                with(|w| {
                    w.pop = Some(Pop {
                        surface: name.clone(),
                        lookup: false,
                        at,
                        project: None,
                        explain: None,
                    })
                });
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn show_git<H: SignalHost>(
    shell: &mut H,
    rev: Option<String>,
    sha: Option<String>,
    folder: Option<String>,
    cx: &mut Context<H>,
) {
    shell.signal_show_page(Page::Git, cx);
    let pick = GitPick {
        chat: shell.signal_chat(),
        selection: shell.signal_selection(),
        revision: client_core::side_panel::git::Revision { rev, sha, folder },
    };
    shell.signal_state().git_pick = Some(pick);
    cx.notify();
}

struct GitPick {
    chat: Option<HostItem>,
    selection: u64,
    revision: client_core::side_panel::git::Revision,
}

/// Both viewers consume the pick only when supplying the selected project to Git.
pub fn take_git_pick<H: SignalHost>(shell: &mut H) -> Option<client_core::side_panel::git::Revision> {
    let pick = shell.signal_state().git_pick.take()?;
    (pick.selection == shell.signal_selection() && pick.chat == shell.signal_chat()).then_some(pick.revision)
}

/// A note or chat choice supersedes a pending viewer just as a name does.
pub fn cancel_pick<H: SignalHost>(shell: &mut H, cx: &mut Context<H>) {
    enter(cx.entity_id());
    let state = shell.signal_state();
    state.picks.invalidate();
    state.git_pick = None;
    state.tables = None;
    state.looking = None;
    with(|w| w.pop = None);
}

/// A project name from either palette. A saved name does not require the reader to be on.
pub fn open_project_name<H: SignalHost + crate::resources::ResourcesHost>(
    shell: &mut H, item: &client_core::ref_search::RefItem, window: &mut Window, cx: &mut Context<H>,
) {
    use crate::resources::{databases::DatabasesOps, kube::{KubeOps, KubeScene}};
    use page::Destination;
    let Some(folder) = shell.signal_cwd() else { return };
    let (chat, selection) = (shell.signal_chat(), shell.signal_selection());
    let surface = item.surface.clone();
    let host = (!item.host.is_empty()).then(|| item.host.clone()).or_else(|| shell.res_local());
    let connection = host.as_deref().and_then(|h| shell.signal_client(h))
        .map(|client| core::live::Host { client, runtime: shell.signal_runtime() });
    let id = begin_lookup(shell, &surface, cx);
    let lookup = cx.background_executor().spawn(async move {
        let pick = page::destination_on(&folder, &surface, connection);
        (folder, surface, pick)
    });
    cx.spawn_in(window, async move |weak, cx| {
        let (folder, surface, (place, pick)) = lookup.await;
        let _ = weak.update_in(cx, |this, window, cx| {
            let state = this.signal_state();
            if !state.picks.finish(id) { return; }
            state.looking = None;
            cx.notify();
            if this.signal_selection() != selection || this.signal_chat() != chat || this.signal_cwd().as_ref() != Some(&folder) {
                return;
            }
            enter(cx.entity_id());
            this.signal_state().picked_place = Some(place);
            match pick {
                Destination::Kubernetes { context, namespace, resource, name } => {
                    this.open_kube(host, Some(KubeScene::target(context, namespace, Some((resource, name)))), window, cx);
                }
                Destination::Context(context) => this.open_kube(host, Some(KubeScene::target(Some(context), None, None)), window, cx),

                Destination::ChooseTable(tables) => this.signal_state().tables = Some((host, tables)),
                Destination::Database(target) => this.open_diagram(host, false, Some(target), window, cx),
                Destination::Folder(path) => {
                    this.signal_show_page(Page::Files, cx);
                    if let Some(files) = this.signal_files() {
                        files.update(cx, |files, _| files.go_to(&path, true));
                    }
                }
                Destination::Link(Click::Open { path, line }) => this.signal_open_code(&path, line, cx),
                Destination::Link(Click::Git { rev, sha, folder }) => show_git(this, rev, sha, folder, cx),
                Destination::Link(Click::Url(url)) if url.starts_with("https://") || url.starts_with("http://") => cx.open_url(&url),
                Destination::Link(Click::Explain(r)) => this.signal_unresolved(&surface, Some(r), window, cx),
                _ => this.signal_unresolved(&surface, None, window, cx),
            }
            cx.notify();
        });
    }).detach();
}

/// A palette choice is explicit. Give it its own reference and project
/// so the popover and its location buttons need no running Signal reader.
pub fn show_definition<H: SignalHost>(shell: &mut H, r: core::Ref, window: &mut Window, cx: &mut Context<H>) {
    let root = shell.signal_place().and_then(|p| p.top).or_else(|| shell.signal_cwd()).unwrap_or_default();
    let width = if r.locations.is_empty() { 320. } else { 520. };
    let at = gpui::point((window.viewport_size().width - px(width)) / 2. + px(40.), px(88.));
    with(|w| w.pop = Some(Pop {
        surface: r.surface.clone(), lookup: false, at, project: Some(root), explain: Some(r),
    }));
    cx.notify();
}

pub fn show_ref<H: SignalHost>(shell: &mut H, surface: &str, cx: &mut Context<H>) {
    shell.signal_state().card = Some(surface.to_owned());
    shell.signal_show_page(Page::Signal, cx);
}

// ------------------------------------------------------------------------------------------------ popovers --

impl State {
    pub fn over_browser(&self) -> bool {
        self.tables.is_some() || self.looking.is_some()
            || self.toast.as_ref().is_some_and(|(_, _, at)| at.elapsed() < Duration::from_secs(4))
            || with(|w| w.pop.is_some())
    }
}

/// Dismiss only the topmost of the two popovers drawn by overlay.
pub fn dismiss_popover<H: SignalHost>(shell: &mut H) -> bool {
    shell.signal_state().tables.take().is_some() || with(|w| w.pop.take().is_some())
}

/// The popover open now over the window, and the toast (the shell's top layer draws them).
pub fn overlay<H: SignalHost + crate::resources::ResourcesHost>(shell: &mut H, window: &mut Window, cx: &mut Context<H>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some(pop) = with(|w| w.pop.clone()) {
        let body = if let (Some(root), Some(r)) = (pop.project, pop.explain.as_ref()) {
            names_popover_of(shell, page::card_of(r, &root), Some((root, r)), cx)
        } else {
            current().and_then(|signal| {
                if pop.lookup {
                    lookup_popover(&signal, &pop.surface, cx)
                } else if let Some(r) = &pop.explain {
                    names_popover_of(shell, page::card_of(r, &signal.root), None, cx)
                } else {
                    names_popover(shell, &signal, &pop.surface, cx)
                }
            })
        };
        if let Some(body) = body {
            out.push(
                deferred(
                    anchored()
                        .position(pop.at + gpui::point(px(-40.), px(14.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(body),
                )
                .with_priority(2)
                .into_any_element(),
            );
        }
    }
    if let Some((host, targets)) = &shell.signal_state().tables {
        use crate::resources::databases::DatabasesOps;
        let mut list = column().id("schema-choices").occlude().max_h(px(320.)).overflow_y_scroll()
            .bg(cx.theme().popover).rounded(px(10.)).p(px(10.)).shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.signal_state().tables = None;
                cx.notify();
            }));
        for (i, target) in targets.iter().enumerate() {
            let (host, target) = (host.clone(), target.clone());
            let label = format!("{}/{} · {}.{}", target.container, target.database, target.schema, target.table.as_deref().unwrap_or_default());
            list = list.child(Button::new(("schema-choice", i)).ghost().label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.signal_state().tables = None;
                    this.open_diagram(host.clone(), false, Some(target.clone()), window, cx);
                })));
        }
        out.push(deferred(anchored().position(gpui::point(window.viewport_size().width / 2. - px(140.), px(102.)))
            .snap_to_window_with_margin(px(8.)).child(list)).with_priority(2).into_any_element());
    }
    let looking = shell.signal_state().looking.clone();
    let message = looking.clone().map(|text| (text, false, std::time::Instant::now())).or_else(|| shell.signal_state().toast.clone());
    if let Some((text, show, at)) = message {
        if at.elapsed() < Duration::from_secs(4) {
            let theme = cx.theme().clone();
            out.push(
                div()
                    .absolute()
                    .bottom(px(24.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        row()
                            .gap(px(12.))
                            .px(px(16.))
                            .py(px(8.))
                            .rounded(px(20.))
                            .bg(theme.popover)
                            .border_1()
                            .border_color(theme.border)
                            .shadow_md()
                            .child(text)
                            .when(show, |el| {
                                el.child(
                                    Button::new("signal-toast-show")
                                        .ghost()
                                        .small()
                                        .label(say("common.show", &[]))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.signal_state().toast = None;
                                            this.signal_show_page(Page::Signal, cx);
                                        })),
                                )
                            }),
                    )
                    .into_any_element(),
            );
            if looking.is_some() { return out; }
            let left = Duration::from_secs(4).saturating_sub(at.elapsed());
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(left).await;
                let _ = weak.update(cx, |_, cx| cx.notify());
            })
            .detach();
        } else {
            shell.signal_state().toast = None;
        }
    }
    let _ = window;
    out
}

fn markup(text: &str, theme: &Theme, mono: &SharedString) -> AnyElement {
    let mut line = div().flex().flex_wrap().items_baseline();
    for r in page::runs(text) {
        let mut piece = div().child(r.text.clone()).whitespace_normal();
        if r.bold {
            piece = piece.font_weight(FontWeight::BOLD);
        }
        if r.mono {
            piece = piece.font_family(mono.clone());
        }
        let colour = if r.link.is_some() {
            theme.link
        } else {
            theme.foreground
        };
        piece = piece.text_color(colour.opacity(r.alpha));
        line = line.child(piece);
    }
    line.into_any_element()
}

fn names_popover<H: SignalHost>(
    shell: &mut H,
    signal: &Arc<Signal>,
    surface: &str,
    cx: &mut Context<H>,
) -> Option<AnyElement> {
    let card = page::card(signal, surface)?;
    names_popover_of(shell, card, None, cx)
}

fn names_popover_of<H: SignalHost>(
    shell: &mut H,
    card: page::Card,
    project: Option<(String, &core::Ref)>,
    cx: &mut Context<H>,
) -> Option<AnyElement> {
    let surface = card.surface.clone();
    let surface = surface.as_str();
    let theme = cx.theme().clone();
    let mono = theme.mono_font_family.clone();
    let _ = shell;
    let icon_btn = |id: &'static str, path: &'static str, tip: String| {
        flat(id)
            .tooltip(tip)
            .child(icon(path).text_color(theme.foreground))
    };
    let surface_a = surface.to_owned();
    let surface_b = surface.to_owned();
    let mut head = row()
        .gap(px(2.))
        .items_start()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(markup(&card.title, &theme, &mono)),
        );
    if let Some(context) = card.kube_context.clone() {
        head = head.child(
            icon_btn(
                "pop-kube",
                "links/k8s.svg",
                "Open this cluster in the Kubernetes view".into(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                with(|w| w.pop = None);
                this.signal_open_kubernetes(&context, None, None, None);
                cx.notify();
            })),
        );
    }
    if project.is_none() || shell.has_signal_page() {
        if project.is_none() && card.schema {
            let (name, at) = (surface.to_owned(), with(|w| w.pointer));
            head = head.child(
                icon_btn(
                    "pop-db",
                    "links/db.svg",
                    "Show it in its database's schema diagram".into(),
                )
                .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    with(|w| w.pop = None);
                    open_schema(this, &name, at, cx);
                })),
            );
        }
        let saved = project.as_ref().map(|(root, r)| (root.clone(), (*r).clone()));
        if current().is_some() {
            head = head.child(
                icon_btn(
                    "pop-again",
                    "adwaita/view-refresh-symbolic.svg",
                    card.again_tip.clone(),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    if let Some(s) = current() { s.refresh(std::slice::from_ref(&surface_a)); }
                    with(|w| w.pop = None);
                    cx.notify();
                })),
            );
        }
        head = head
            .child(
                icon_btn(
                    "pop-open",
                    "baude/baude-open-symbolic.svg",
                    say("common.open", &[]),
                )
                .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    with(|w| w.pop = None);
                    this.signal_state().opened_definition = saved.clone();
                    show_ref(this, &surface_b, cx);
                })),
            );
    }
    let mut body = column()
        .id("signal-pop")
        .occlude()
        .w(px(if card.places.is_empty() { 320. } else { 520. }))
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(10.))
        .bg(theme.popover)
        .shadow_lg()
        .child(head);
    if let Some(status) = &card.status_line {
        body = body.child(
            div()
                .text_color(if card.stale {
                    gpui::rgb(0xc27b00).into()
                } else {
                    theme.muted_foreground
                })
                .child(status.clone()),
        );
    }
    if project.is_some() {
        for fact in &card.facts {
            body = body.child(markup(fact, &theme, &mono));
        }
    }
    if !card.places.is_empty() {
        let mut table = column()
            .id("pop-places")
            .max_h(px(12. * 28.))
            .overflow_y_scroll();
        for (i, place) in card.places.iter().enumerate() {
            let (s, index, was) = (surface.to_owned(), place.index, place.as_it_was);
            let saved = project.as_ref().and_then(|(root, r)| r.locations.get(index).map(|loc| (root.clone(), loc.clone())));
            table = table.child(
                row()
                    .id(SharedString::from(format!("place:{i}")))
                    .gap(px(8.))
                    .h(px(28.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .when(was, |el| el.opacity(0.6))
                    .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                    .child(
                        svg()
                            .path(link_icon(place.icon))
                            .size(px(16.))
                            .text_color(theme.foreground),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(220.))
                            .truncate()
                            .child(place.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(
                                [place.kind.as_str(), place.where_.as_str()]
                                    .into_iter()
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            ),
                    )
                    .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        with(|w| w.pop = None);
                        if let Some((root, loc)) = saved.clone().filter(|_| !was) {
                            open_saved_location(this, root, loc, s.clone(), cx);
                        } else {
                            open_place(this, &s, index, was, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        body = body.child(table);
    }
    let found = running(&card.run_names, cx);
    if let Some(rows) = running_view(found, &theme, 15.) {
        body = body.child(rows);
    }
    Some(
        body.on_mouse_down_out(cx.listener(|_, _, _, cx| {
            with(|w| w.pop = None);
            cx.notify();
        }))
        .into_any_element(),
    )
}

/// Where a name runs, if it's known: else asked (off the main loop), the window drawn again once it is.
fn running<H: SignalHost>(names: &[String], cx: &mut Context<H>) -> Vec<core::resolve::Running> {
    if names.is_empty() {
        return Vec::new();
    }
    let key = names.to_vec();
    if let Some(found) = with(|w| w.running.get(&key).cloned()) {
        return found.unwrap_or_default();
    }
    with(|w| w.running.insert(key.clone(), None));
    cx.spawn(async move |weak, cx| {
        let k = key.clone();
        let found = cx
            .background_executor()
            .spawn(async move { core::resolve::kube_running(&k) })
            .await;
        with(|w| w.running.insert(key, Some(found)));
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
    .detach();
    Vec::new()
}

/// Its Running heading and rows (kube_running_rows).
fn running_view(
    found: Vec<core::resolve::Running>,
    theme: &Theme,
    body: f32,
) -> Option<AnyElement> {
    if found.is_empty() {
        return None;
    }
    let mut col = column().gap(px(2.)).child(
        div()
            .text_size(px(body * 0.85))
            .font_weight(FontWeight::BOLD)
            .opacity(0.6)
            .child(say("signal.running", &[])),
    );
    for (i, r) in found.into_iter().enumerate() {
        let tip = r.tip();
        col = col.child(
            row()
                .id(SharedString::from(format!("running:{i}")))
                .gap(px(6.))
                .px(px(6.))
                .min_h(px(24.))
                .child(
                    div()
                        .text_color(if r.ok { theme.success } else { theme.warning })
                        .child("●"),
                )
                .child(div().flex_1().min_w_0().truncate().child(r.text()))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(move |_, window, cx| {
                    let _ = window;
                    let r = r.clone();
                    let active = ACTIVE.with(std::cell::Cell::get);
                    let _ = OPEN_KUBE.with(|f| active.and_then(|a| f.borrow().get(&a).map(|f| f(r, cx))));
                }),
        );
    }
    Some(col.into_any_element())
}

thread_local! {
    /// The Kubernetes view's hook as running rows call it (they're drawn where no shell's at hand).
    static OPEN_KUBE: RefCell<std::collections::HashMap<gpui::EntityId, Box<dyn Fn(core::resolve::Running, &mut App)>>> = RefCell::default();
}

/// A link logo's asset path (schema/icons/links).
fn link_icon(name: &str) -> SharedString {
    match name {
        "pr_open" | "pr_merged" | "pr_closed" => "links/merge.svg".into(),
        "issue_closed" | "issue" => "links/issue.svg".into(),
        other => format!("links/{other}.svg").into(),
    }
}

fn open_saved_location<H: SignalHost>(shell: &mut H, root: String, loc: core::Loc, surface: String, cx: &mut Context<H>) {
    let id = shell.signal_state().picks.begin();
    let task = cx.background_executor().spawn(async move { core::locate(&root, &loc) });
    cx.spawn(async move |weak, cx| {
        let (path, line, how) = task.await;
        let _ = weak.update(cx, |this, cx| {
            if !this.signal_state().picks.finish(id) { return; }
            if how == "lost" {
                let text = say("references.source_gone", &[("name", surface.into())]);
                this.signal_state().toast = Some((text, false, std::time::Instant::now()));
            } else {
                this.signal_open_code(&path, line, cx);
            }
            cx.notify();
        });
    }).detach();
}

fn open_place<H: SignalHost>(shell: &mut H, surface: &str, index: usize, as_it_was: bool, cx: &mut Context<H>) {
    if as_it_was {
        shell.signal_state().toast = Some((
            "That version of the file wasn't kept".into(),
            false,
            std::time::Instant::now(),
        ));
        return;
    }
    let saved = shell.signal_state().opened_definition.as_ref()
        .filter(|(_, r)| r.surface == surface)
        .and_then(|(root, r)| r.locations.get(index).map(|loc| (root.clone(), loc.clone())));
    if let Some((root, loc)) = saved {
        return open_saved_location(shell, root, loc, surface.to_owned(), cx);
    }
    let Some(signal) = current() else { return };
    match signal.open_location(surface, index) {
        Some((path, line)) => {
            if let Some(files) = shell.signal_files() {
                let line = line.and_then(|l| usize::try_from(l).ok());
                files.update(cx, |files, _| files.open_file_at(&path, line));
            }
        }
        None => {
            shell.signal_state().toast = Some((
                "The code there changed and this couldn't be found again".into(),
                false,
                std::time::Instant::now(),
            ))
        }
    }
}

fn lookup_popover<H: SignalHost>(
    signal: &Arc<Signal>,
    surface: &str,
    cx: &mut Context<H>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let mono = theme.mono_font_family.clone();
    let state = page::lookup(signal, surface);
    let s = surface.to_owned();
    let mut body = column()
        .id("signal-lookup")
        .occlude()
        .w(px(320.))
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(10.))
        .bg(theme.popover)
        .shadow_lg()
        .child(markup(&state.title, &theme, &mono))
        .child(
            row()
                .gap(px(6.))
                .when(state.busy, |el| {
                    el.child(gpui_kit::spinner::Spinner::new().small())
                })
                .child(
                    div()
                        .flex_1()
                        .text_color(theme.muted_foreground)
                        .child(state.status.clone()),
                ),
        );
    if let Some((label, opens)) = state.action {
        body = body.child(
            row().justify_end().child(
                Button::new("lookup-action")
                    .primary()
                    .small()
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if opens {
                            let at = with(|w| {
                                w.pop = None;
                                w.pointer
                            });
                            open_ref(this, &s, at, cx);
                        } else if let Some(sig) = current() {
                            sig.refresh(std::slice::from_ref(&s));
                        }
                        cx.notify();
                    })),
            ),
        );
    }
    Some(
        body.on_mouse_down_out(cx.listener(|_, _, _, cx| {
            with(|w| w.pop = None);
            cx.notify();
        }))
        .into_any_element(),
    )
}

// -------------------------------------------------------------------------------------------------- the page --

pub fn render<H: SignalHost>(
    shell: &mut H,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<H>,
) -> AnyElement {
    window_check(shell, cx);
    let theme = cx.theme().clone();
    let mono = theme.mono_font_family.clone();
    let search = shell.signal_state().search.clone().unwrap_or_else(|| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(say("signal.filter", &[])));
        cx.subscribe_in(&input, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        shell.signal_state().search = Some(input.clone());
        input
    });
    if let Some(surface) = shell.signal_state().card.clone() {
        return card_view(shell, &surface, metrics, &theme, &mono, cx);
    }
    let want = search.read(cx).value().to_string();
    let signal = current();
    let on = with(|w| w.on);
    let opts = core::options();
    let chat = chat_id();
    let home = std::env::var("HOME").ok();
    let listing = signal
        .as_ref()
        .map(|s| page::listing(s, &chat, &want, home.as_deref()));
    let toggle =
        |id: &'static str, label: String, active: bool, tip: String, which: &'static str| {
            Button::new(id)
                .small()
                .outline()
                .selected(active)
                .label(label)
                .tooltip(tip)
                .on_click(move |_, _, _| core::set_option(which, !active))
        };
    let mut top = column()
        .gap(px(8.))
        .child(
            row()
                .gap(px(6.))
                .child(div().flex_1().child(Input::new(&search).cleanable(true)))
                .child(
                    flat("signal-again")
                        .tooltip(say("signal.search_again", &[]))
                        .disabled(listing.as_ref().is_none_or(|l| l.not_found.is_empty()))
                        .child(
                            icon("adwaita/view-refresh-symbolic.svg").text_color(theme.foreground),
                        )
                        .on_click(|_, _, _| {
                            if let Some(s) = current() {
                                let missing = page::listing(&s, &chat_id(), "", None).not_found;
                                s.refresh(&missing);
                            }
                        }),
                ),
        )
        .child(
            row()
                .gap(px(6.))
                .child(toggle(
                    "opt-reader",
                    opts.model.clone(),
                    opts.reader,
                    say("signal.reader_tip", &[]),
                    "reader",
                ))
                .child(toggle(
                    "opt-lsp",
                    say("signal.lsp", &[]),
                    opts.lsp,
                    say("signal.lsp_tip", &[]),
                    "lsp",
                ))
                .child(toggle(
                    "opt-tools",
                    say("lookup.tools", &[]),
                    opts.tools,
                    say("signal.tools_tip", &[]),
                    "tools",
                ))
                .child(div().flex_1())
                .child(
                    div()
                        .id("signal-master")
                        .child(Switch::new("signal-master-switch").checked(on).on_click(
                            cx.listener(|this, on: &bool, _, cx| {
                                set_signal(this, Some(*on), None, true, cx);
                            }),
                        ))
                        .tooltip(|window, cx| {
                            Tooltip::new(say("signal.this_chat", &[])).build(window, cx)
                        }),
                ),
        );
    let Some(signal) = signal else {
        top = top.child(
            div()
                .py(px(24.))
                .text_center()
                .text_color(theme.muted_foreground)
                .child(say("signal.off", &[])),
        );
        return div()
            .id("signal-page")
            .size_full()
            .overflow_y_scroll()
            .map(|el| widgets::inset(el, cx))
            .child(top)
            .into_any_element();
    };
    let listing = listing.unwrap_or_default();
    let glossary = listing.glossary.clone();
    top = top
        .child(
            div()
                .id("signal-summary")
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(listing.summary.clone())
                .tooltip(move |window, cx| Tooltip::new(glossary.clone()).build(window, cx)),
        )
        .child(
            row()
                .gap(px(8.))
                .when(on && signal.busy(), |el| {
                    el.child(gpui_kit::spinner::Spinner::new().small())
                })
                .child(
                    div()
                        .flex_1()
                        .text_size(px(metrics.body * 0.9))
                        .child(signal.status_text()),
                ),
        );
    // (the reader, an agent as a subagent is: its row, opening its chat on a page of its own)
    let (shown, mark, title, line) = core::reader::row(&signal, on);
    if !shown {
        with(|w| w.reading = false);
    }
    if shown
        && shell.signal_scene().into_iter().any(|a| a == "signal-reader-open")
        && !shell.signal_state().scened.contains("signal-reader-open")
    {
        shell.signal_state().scened.insert("signal-reader-open".into());
        with(|w| w.reading = true);
    }
    if shown && with(|w| w.reading) {
        return reader_page(
            skin, &signal, mark, &title, &line, metrics, &theme, window, cx,
        );
    }
    if shown {
        top = top.child(
            widgets::boxed_list(skin, metrics, &theme)
                .overflow_hidden()
                .child(
                    row()
                        .id("signal-reader-row")
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .cursor_pointer()
                        .hover(|el| el.bg(theme.foreground.opacity(0.04)))
                        .child(crate::ui::mark(reader_mark(mark), &theme))
                        .child(
                            column().flex_1().min_w_0().child(title.clone()).child(
                                div()
                                    .text_size(px(metrics.caption))
                                    .text_color(theme.muted_foreground)
                                    .line_clamp(2)
                                    .child(line.clone()),
                            ),
                        )
                        .child(
                            icon("adwaita/go-next-symbolic.svg").text_color(theme.muted_foreground),
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            with(|w| w.reading = true);
                            cx.notify();
                        })),
                ),
        );
    }
    if !listing.any {
        top = top.child(
            div()
                .py(px(24.))
                .text_center()
                .text_color(theme.muted_foreground)
                .child(say("signal.empty", &[])),
        );
    }
    let mut groups = column().gap(px(12.));
    for group in listing.groups {
        let mut list = widgets::boxed_list(skin, metrics, &theme).overflow_hidden();
        for (i, r) in group.rows.into_iter().enumerate() {
            let (icon_name, css) = page::status_icon(&r.status);
            let tint = match css {
                Some("success") => theme.success,
                Some("warning") => theme.warning,
                Some("dim-label") => theme.muted_foreground,
                _ => theme.foreground,
            };
            let surface = r.surface.clone();
            let tip = r.tip.clone();
            list = list.child(
                row()
                    .id(SharedString::from(format!("name:{}", r.surface)))
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(5.))
                    .when(i > 0, |el| el.border_t_1().border_color(theme.border))
                    .cursor_pointer()
                    .hover(|el| el.bg(theme.foreground.opacity(0.04)))
                    .child(
                        icon(format!("adwaita/{icon_name}.svg")).text_color(tint),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_size(px(metrics.mono))
                                    .child(r.surface.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(metrics.caption))
                                    .line_height(px(metrics.caption * 1.3))
                                    .text_color(theme.muted_foreground)
                                    .child(r.line.clone()),
                            ),
                    )
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.signal_state().card = Some(surface.clone());
                        cx.notify();
                    })),
            );
        }
        groups = groups
            .child(
                div()
                    .text_size(px(metrics.body * 0.85))
                    .font_weight(FontWeight::BOLD)
                    .opacity(0.6)
                    .child(group.title),
            )
            .child(list);
    }
    div()
        .id("signal-page")
        .size_full()
        .overflow_y_scroll()
        .map(|el| widgets::inset(el, cx))
        .child(top.child(groups))
        .into_any_element()
}

fn reader_mark(mark: &str) -> client_core::side_panel::rows::Mark {
    use client_core::side_panel::rows::Mark;
    match mark {
        "running" => Mark::Running,
        "error" => Mark::Failed,
        "interrupted" => Mark::Interrupted,
        _ => Mark::Done,
    }
}

/// The reader's page: its row as its header (back at the end), its chat set into the panel as a subagent's is.
#[allow(clippy::too_many_arguments)]
fn reader_page<H: SignalHost>(
    skin: &Rc<Skin>,
    signal: &Arc<Signal>,
    mark: &str,
    title: &str,
    line: &str,
    metrics: Metrics,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<H>,
) -> AnyElement {
    let header = widgets::detail_header(
        "reader-back",
        client_core::side_panel::BackTo::Reader,
        Some(crate::ui::mark(reader_mark(mark), theme)),
        title.to_owned(),
        (!line.is_empty()).then(|| line.to_owned()),
        metrics,
        theme,
        |_, _, cx| {
            with(|w| w.reading = false);
            cx.refresh_windows();
        },
    );
    let items = signal.with(|st| core::reader::items(&st.reader.chat));
    let mono = theme.mono_font_family.clone();
    let mut body = column().gap(px(8.)).p(px(12.));
    for (i, item) in items.into_iter().enumerate() {
        body = body.child(match item {
            core::reader::Item::Line { kind, text, .. } => div()
                .text_size(px(metrics.body * 0.8))
                .when(kind == "refused", |el| {
                    el.text_color(theme.warning).ml(px(10.))
                })
                .when(kind != "refused", |el| el.opacity(0.55).mt(px(4.)))
                .child(text)
                .into_any_element(),
            core::reader::Item::Glossary { markup: m, .. } => div()
                .ml(px(10.))
                .pl(px(8.))
                .border_l_2()
                .border_color(theme.primary)
                .text_size(px(metrics.body * 0.85))
                .children(
                    m.lines()
                        .map(|l| markup(l, theme, &mono))
                        .collect::<Vec<_>>(),
                )
                .into_any_element(),
            core::reader::Item::Reply(text) => {
                gpui_kit::text::TextView::markdown(("reader-reply", i), text, window, cx)
                    .selectable(true)
                    .into_any_element()
            }
            core::reader::Item::Tool(call) => column()
                .rounded(px(metrics.card))
                .border_1()
                .border_color(theme.border)
                .p(px(8.))
                .gap(px(4.))
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .child(client_core::history::tool_label(&call.name)),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(call.description.clone()),
                        ),
                )
                .children(call.output.clone().map(|o| {
                    div()
                        .font_family(mono.clone())
                        .text_size(px(metrics.caption))
                        .text_color(theme.muted_foreground)
                        .child(o.chars().take(600).collect::<String>())
                }))
                .into_any_element(),
        });
    }
    column()
        .size_full()
        .child(header)
        .child(
            crate::ui::inside(skin, theme).flex_1().min_h_0().child(
                div()
                    .id("reader-chat")
                    .size_full()
                    .overflow_y_scroll()
                    .child(body),
            ),
        )
        .into_any_element()
}

/// The window's Signal checked as the page draws (its chat may have changed since the shell last refreshed).
fn window_check<H: SignalHost>(shell: &mut H, cx: &mut Context<H>) {
    window(shell, cx);
}

/// A name's card (show_ref): what it is, how it was found, its places (each opens), Refresh and Show in Git.
fn card_view<H: SignalHost>(
    shell: &mut H,
    surface: &str,
    metrics: Metrics,
    theme: &Theme,
    mono: &SharedString,
    cx: &mut Context<H>,
) -> AnyElement {
    let header = widgets::detail_header(
        "signal-back",
        client_core::side_panel::BackTo::Names,
        None,
        surface.to_owned(),
        None,
        metrics,
        theme,
        {
            let weak = cx.entity().downgrade();
            move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.signal_state().card = None;
                    this.signal_state().opened_definition = None;
                    cx.notify();
                });
            }
        },
    );
    let _ = shell;
    let Some(card) = current().and_then(|s| page::card(&s, surface)).or_else(|| {
        shell.signal_state().opened_definition.as_ref()
            .filter(|(_, r)| r.surface == surface)
            .map(|(root, r)| page::card_of(r, root))
    }) else {
        return column().child(header).into_any_element();
    };
    let mut body = column()
        .gap(px(8.))
        .p(px(10.))
        .child(markup(&card.head, theme, mono));
    if let Some(status) = &card.status_line {
        body = body.child(
            div()
                .text_color(if card.stale {
                    theme.warning
                } else {
                    theme.muted_foreground
                })
                .child(status.clone()),
        );
    }
    for fact in &card.facts {
        body = body.child(markup(fact, theme, mono));
    }
    if let Some(known) = &card.known {
        body = body.child(
            div()
                .text_color(theme.muted_foreground)
                .child(known.clone()),
        );
    }
    if let Some(fields) = &card.inputs {
        if fields.is_empty() {
            body = body.child(div().opacity(0.6).child(say("signal_card.no_inputs", &[])));
        } else {
            body = body.child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .opacity(0.6)
                    .text_size(px(metrics.body * 0.85))
                    .child(say("signal_card.inputs", &[])),
            );
            let mut list = column()
                .rounded(px(metrics.card + 4.))
                .border_1()
                .border_color(theme.border);
            for (name, ty, required, doc) in fields {
                list = list.child(
                    column()
                        .px(px(10.))
                        .py(px(6.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .font_weight(FontWeight::BOLD)
                                        .child(name.clone()),
                                )
                                .child(div().font_family(mono.clone()).child(ty.clone()))
                                .when(*required, |el| {
                                    el.child(
                                        div().opacity(0.6).child(say("signal_card.required", &[])),
                                    )
                                }),
                        )
                        .when(!doc.is_empty(), |el| {
                            el.child(div().opacity(0.75).child(doc.clone()))
                        }),
                );
            }
            body = body.child(list);
        }
    }
    if let Some(output) = &card.output {
        body = body
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .opacity(0.6)
                    .text_size(px(metrics.body * 0.85))
                    .child(say("meta.output", &[])),
            )
            .child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(metrics.caption))
                    .p(px(8.))
                    .rounded(px(metrics.code))
                    .bg(theme.foreground.opacity(0.06))
                    .child(output.clone()),
            );
    }
    if let Some((n, last)) = &card.called {
        let more = if *n > 1 {
            say("signal_card.last_ones", &[])
        } else {
            ":".into()
        };
        body = body.child(
            row()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(say("signal_card.called", &[("n", (*n).into())])),
                )
                .child(more),
        );
        for input in last {
            body = body.child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(metrics.caption))
                    .p(px(8.))
                    .rounded(px(metrics.code))
                    .bg(theme.foreground.opacity(0.06))
                    .child(input.clone()),
            );
        }
    }
    if let Some(line) = &card.kinds_line {
        body = body.child(div().opacity(0.7).child(line.clone()));
    }
    if !card.places.is_empty() {
        body = body.child(
            div()
                .font_weight(FontWeight::BOLD)
                .opacity(0.6)
                .text_size(px(metrics.body * 0.85))
                .child(say("signal.locations", &[])),
        );
        let mut locs = column().gap(px(2.));
        for (i, place) in card.places.iter().filter(|p| !p.as_it_was).enumerate() {
            let (s, index) = (surface.to_owned(), place.index);
            let full = place.full.clone();
            let mut line = row().gap(px(4.)).child(
                div()
                    .id(SharedString::from(format!("loc:{i}")))
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .py(px(2.))
                    .min_h(px(24.))
                    .rounded(px(6.))
                    .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                    .cursor_pointer()
                    .child(div().truncate().child(place.text.clone()))
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        open_place(this, &s, index, false, cx);
                        cx.notify();
                    })),
            );
            if card
                .places
                .iter()
                .any(|p| p.as_it_was && p.index == place.index)
            {
                let s = surface.to_owned();
                line = line.child(
                    flat(SharedString::from(format!("was:{i}")))
                        .label("As it was")
                        .tooltip("Open the version that was read when it was looked up")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            open_place(this, &s, index, true, cx);
                            cx.notify();
                        })),
                );
            }
            locs = locs.child(line);
        }
        body = body.child(locs);
        if let Some(read) = &card.read_from {
            body = body.child(
                div()
                    .text_size(px(metrics.caption))
                    .opacity(0.6)
                    .child(read.clone()),
            );
        }
    }
    let found = running(&card.run_names, cx);
    if let Some(rows) = running_view(found, theme, metrics.body) {
        body = body.child(rows);
    }
    let s = surface.to_owned();
    let mut actions = row().gap(px(6.)).when(current().is_some(), |bar| bar.child(
        Button::new("signal-refresh")
            .small()
            .outline()
            .label(say("signal.refresh", &[]))
            .tooltip(say("signal.refresh_tip", &[]))
            .on_click(move |_, _, _| {
                if let Some(sig) = current() {
                    sig.refresh(std::slice::from_ref(&s));
                }
            }),
    ));
    if card.git {
        let s = surface.to_owned();
        actions = actions.child(
            Button::new("signal-git")
                .small()
                .outline()
                .label(say("signal.show_in_git", &[]))
                .tooltip(say("signal.show_in_git_tip", &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(r) =
                        current().and_then(|sig| sig.with(|st| st.refs.get(&s).cloned()))
                        && let Click::Git { rev, sha, folder } = page::git_of(&r)
                    {
                        show_git(this, rev, sha, folder, cx);
                    }
                })),
        );
    }
    body = body.child(actions);
    column()
        .size_full()
        .child(header)
        .child(
            div()
                .id("signal-card")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}
