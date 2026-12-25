//! Signal in the GPUI window: the side panel's Signal
//! page (the chat's names by kind, a name's card), the header's Signal button and its two switches, the names linked in
//! replies (for the view that draws them: names), and their popovers. What's found and what a click does is client_core::side_panel::signal's.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc, sync::Arc, time::Duration};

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
    AnyElement, App, AppContext, Context, Entity, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
    prelude::FluentBuilder, px, svg,
};
use gpui_kit::text::{Name, NameEvent, Names, Pill};
use gpui_kit::press::{OpensOnPress as _, PicksOnRelease as _};
use gpui_kit::{
    ActiveTheme, Disableable, Selectable, Sizable, Theme,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
    tooltip::Tooltip,
};

use crate::{
    side_pages::widgets,
    skin::Skin,
    ui::{Metrics, column, flat, icon, row},
};

/// The window a chat's Signal is drawn in (Baude's, Record's reader): its chat (the one shown, its folder, its history
/// as the reader reads it), the hosts it reaches, its Git and Files pages, where a name's link goes, and a name's
/// menu.
pub trait SignalHost: crate::resources::ResourcesHost {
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
    /// A name's page on the web opened.
    fn signal_open_url(this: &gpui::WeakEntity<Self>, url: &str, cx: &mut App);
    /// A name in a reply right-clicked: its menu (what it copies) shown at a point of the window.
    fn signal_name_menu(this: &gpui::WeakEntity<Self>, copied: client_core::links::Copied, at: Point<Pixels>, window: &mut Window, cx: &mut App);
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
    /// What a link clicked is shown in, opened as the window's next drawn.
    view: Option<View>,
    search: Option<Entity<InputState>>,
    card: Option<String>,
    scened: BTreeSet<String>,
    toast: Option<(String, bool, std::time::Instant)>,
}

/// The window's own view of a name run in a local cluster, or of a table.
enum View {
    Cluster(crate::resources::kube::KubeScene),
    Diagram(client_core::db_view::Target),
}

/// The view a link clicked asked for, opened: as the window's drawn (it needs the window).
pub fn show_view<H: SignalHost>(shell: &mut H, window: &mut Window, cx: &mut Context<H>) {
    if let Some(view) = shell.signal_state().view.take() {
        use crate::resources::{databases::DatabasesOps, kube::KubeOps};
        let here = shell.res_local();
        match view {
            // (a card's clusters are this machine's, a chat's tables its host's)
            View::Cluster(scene) => shell.open_kube(here, Some(scene), window, cx),
            View::Diagram(target) => {
                let host = shell.signal_chat().map(|chat| chat.host).or(here);
                shell.open_diagram(host, false, Some(target), window, cx);
            }
        }
    }
}

/// The window's Signal as the chat shown says (apply_chat_signal): something happens only when the chat or its
/// folder changed.
pub fn window<H: SignalHost>(shell: &mut H, cx: &mut Context<H>) {
    enter(cx.entity_id());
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
    if let (Some(s), Some(_)) = (&signal, &chat) {
        connect(shell, s);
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
/// of this chat's two switches (signal_menu). size: the header's buttons'.
pub fn header_button<H: SignalHost>(header_ink: Option<gpui::Hsla>, size: f32, cx: &mut Context<H>) -> AnyElement {
    let theme = cx.theme().clone();
    let (on, links, signal, open) = with(|w| (w.on, w.links, w.signal.clone(), w.menu));
    let (tip, css) = core::button_state(signal.as_deref(), on, links);
    // Signal sits directly on the title bar, outside the raised button faces.
    let running = css.contains(&"ref-on");
    let links_shown = !running && css.contains(&"ref-links");
    let ink = if running {
        header_ink.unwrap_or(theme.primary)
    } else if links_shown {
        header_ink.unwrap_or(theme.primary.opacity(0.5))
    } else {
        header_ink.unwrap_or(theme.foreground)
    };
    let button = flat("signal-button")
        .size(px(size))
        .px_0()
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
        // Keep the states distinct when the header supplies a single ink: a line under it running, a dot with only its
        // links shown.
        .when(header_ink.is_some(), |el| {
            let mark = div().absolute().bottom(px(2.)).bg(ink);
            if running {
                el.child(mark.left(px(8.)).right(px(8.)).h(px(2.)))
            } else if links_shown {
                el.child(mark.left(gpui::relative(0.5)).ml(px(-2.)).size(px(4.)).rounded(px(2.)))
            } else {
                el
            }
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

/// Where a reply that isn't drawn names pull requests Signal found, and what each one's pill stands for.
pub fn named_pulls(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let Some(signal) = current().filter(|_| with(|w| w.links)) else { return Vec::new() };
    // (not among those kept for what's drawn, which a long chat's would push out)
    let found = signal.with(|s| links::links(s, text));
    found.iter().filter_map(|link| Some((link.start..link.end, link.pull.as_ref()?.pill(said(text, link))?.copied))).collect()
}

/// A link's words in a reply, as Markdown reads them: in code, not its backticks, nor a space inside each of its ends.
fn said<'a>(text: &'a str, link: &Link) -> &'a str {
    let span = &text[link.start..link.end];
    if !link.code {
        return span;
    }
    let code = span.trim_matches('`');
    let inner = code.strip_prefix(' ').and_then(|code| code.strip_suffix(' '));
    inner.filter(|code| !code.trim().is_empty()).unwrap_or(code)
}

/// The names Signal knows in a reply, for the view that draws its Markdown (TextView::names): each with its look, its logo,
/// how many it may be and its tooltip, or as its pull request's pill. None: it has none, or Signal's links are off.
pub fn names<H: SignalHost>(text: &str, shell: &gpui::WeakEntity<H>, cx: &App) -> Option<Names> {
    let found = reply_links(text);
    if found.is_empty() {
        return None;
    }
    let theme = cx.theme();
    let token = |path| crate::theme::token_or(path, theme.muted_foreground, cx);
    let all = found.iter().map(|link| {
        let said = said(text, link);
        let (colour, line, wavy) = match link.look {
            Look::Found | Look::Several(_) => (theme.link, Some(theme.link), false),
            Look::Pending => (theme.link.opacity(0.55), None, false),
            Look::NotFound => (token("signal.not-found"), Some(token("signal.not-found-underline")), false),
            Look::Stale => (token("signal.stale"), Some(token("signal.stale")), true),
        };
        let look = gpui::HighlightStyle {
            color: Some(colour),
            underline: line.map(|colour| gpui::UnderlineStyle { thickness: px(1.), color: Some(colour), wavy }),
            ..Default::default()
        };
        let pill = link.pull.as_ref().and_then(|pull| crate::link_pills::named(pull, said, cx)).unwrap_or_else(|| {
            let after = match link.look {
                Look::Several(count) => count.to_string(),
                _ => String::new(),
            };
            // (a pull request's or an issue's logo in the colour of where it stands (signal.pr-*), the rest the text's)
            let tint = match link.icon {
                Some("pr_open") => crate::theme::token("signal.pr-open", cx),
                Some("pr_merged") => crate::theme::token("signal.pr-merged", cx),
                Some("pr_closed" | "issue_closed") => crate::theme::token("signal.pr-closed", cx),
                _ => None,
            };
            Pill::plain(link.icon.map(link_icon), tint.unwrap_or(theme.foreground), after.into(), link.title.clone().into())
        });
        Name { at: link.start..link.end, said: said.to_owned().into(), url: link.href.clone().into(), look, pill }
    });
    let shell = shell.clone();
    let told = move |event: NameEvent, window: &mut Window, cx: &mut App| match event {
        NameEvent::Clicked(url, at) => {
            let Some((surface, message)) = links::decode(url) else { return };
            let _ = shell.update(cx, |this, cx| {
                with(|w| {
                    w.message = message;
                    w.pointer = at;
                });
                open_ref(this, &surface, at, cx);
            });
        }
        NameEvent::Asked(url, at) => {
            if let (Some((surface, message)), Some(signal)) = (links::decode(url), current()) {
                H::signal_name_menu(&shell, page::copied(&signal, &surface, message.as_deref()), at, window, cx);
            }
        }
        NameEvent::Entered(url) => point_at(&shell, links::decode(url).map(|(surface, _)| surface), cx),
        NameEvent::Left(url) => {
            if with(|w| w.hovered.is_some() && w.hovered == links::decode(url).map(|(surface, _)| surface)) {
                point_at(&shell, None, cx);
            }
        }
    };
    Some(Names { text: text.to_owned().into(), all: all.collect(), told: Arc::new(told) })
}

/// Signal asks the chat's host by the connection there is to it now (another, once it's been lost and made again).
fn connect<H: SignalHost>(shell: &mut H, signal: &Signal) {
    if let Some(chat) = shell.signal_chat() {
        let client = shell.signal_client(&chat.host);
        signal.set_host(Some(core::live::Host { key: chat.host, client, runtime: shell.signal_runtime() }));
    }
}

/// The name pointed at in a reply (None: none now): its commit or file lit in the side panel.
fn point_at<H: SignalHost>(shell: &gpui::WeakEntity<H>, name: Option<String>, cx: &mut App) {
    if with(|w| w.hovered == name) {
        return;
    }
    with(|w| w.hovered = name.clone());
    // (a table or column: its running database looked for now, so a click opens it at once)
    if let (Some(name), Some(signal)) = (&name, current())
        && page::db_target(&signal, name, with(|w| w.message.clone()).as_deref()).is_some()
    {
        let _ = shell.update(cx, |this, _| connect(this, &signal));
        signal.prefetch_db();
    }
    let lit = name.and_then(|name| current().and_then(|signal| page::hover(&signal, &name)));
    let _ = shell.update(cx, |this, cx| {
        if let Some(git) = this.signal_git() {
            git.update(cx, |git, cx| git.hover(lit, cx));
        }
    });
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
    connect(shell, &signal);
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
            if let Some((t, column)) = found {
                this.signal_state().view = Some(View::Diagram(client_core::db_view::Target {
                    container: t.container, database: t.database, schema: t.schema, table: Some(t.name), column,
                }));
            } else {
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

/// Said in passing at the window's foot, gone after a while.
pub fn tell<H: SignalHost>(shell: &mut H, text: String, cx: &mut Context<H>) {
    shell.signal_state().toast = Some((text, false, std::time::Instant::now()));
    cx.notify();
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
    let connection = host.as_deref().and_then(|h| Some((h, shell.signal_client(h)?)))
        .map(|(h, client)| core::live::Host { key: h.to_owned(), client: Some(client), runtime: shell.signal_runtime() });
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
                            .occlude()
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
                let scene = crate::resources::kube::KubeScene::target(Some(context.clone()), None, None);
                this.signal_state().view = Some(View::Cluster(scene));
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
                    crate::theme::token_or("signal.stale", theme.muted_foreground, cx)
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
            .max_h(px(12. * crate::ref_list::ROW_H))
            .overflow_y_scroll();
        for (i, place) in card.places.iter().enumerate() {
            let (s, index, was) = (surface.to_owned(), place.index, place.as_it_was);
            let saved = project.as_ref().and_then(|(root, r)| r.locations.get(index).map(|loc| (root.clone(), loc.clone())));
            table = table.child(
                crate::ref_list::ref_row(&crate::ref_list::Row { item: place.item(), face: None }, &[], false, cx)
                    .id(SharedString::from(format!("place:{i}")))
                    .hover(|el| el.bg(theme.foreground.opacity(0.06)))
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
    if let Some(rows) = running_view(found, &theme, 15., cx) {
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
fn running_view<H: SignalHost>(
    found: Vec<core::resolve::Running>,
    theme: &Theme,
    body: f32,
    cx: &mut Context<H>,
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    // (this window's, whichever was drawn since it was pressed)
                    enter(cx.entity_id());
                    with(|w| w.pop = None);
                    let workload = (client_core::kube_view::resource_of(&r.kind), r.name.clone());
                    let scene = crate::resources::kube::KubeScene::target(Some(r.context.clone()), Some(r.namespace.clone()), Some(workload));
                    this.signal_state().view = Some(View::Cluster(scene));
                    cx.notify();
                })),
        );
    }
    Some(col.into_any_element())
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
        // (a pull request's or an issue's page: opened in either browser)
        let page = current().filter(|_| opens).map(|sig| page::copied(&sig, &s, None));
        let page = page.as_ref().and_then(|p| p.web()).map(str::to_owned);
        body = body.child(
            row().justify_end().child(
                Button::new("lookup-action")
                    .primary()
                    .small()
                    .label(label)
                    .when_some(page, crate::link_menu::LinkMenu::link_menu)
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
    if let Some(rows) = running_view(found, theme, metrics.body, cx) {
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
