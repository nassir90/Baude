//! Meta's page (GTK's meta_page), in the main area as the left bar's Meta opens it: its
//! conversation (Meta's chat on this machine's host, drawn as any chat is), the actions its tools made under it with
//! Undo and Redo, what a tool showed (a setting's row, chats to open), its box and its status bar. Meta's tools are
//! answered here as the host relays them (client_core::meta's Link and call), by one window: the first still open.

#[allow(unused_imports)]
use super::lightbox::{LargeView as _, LargeViewHost as _};
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
};

use client_core::{
    copy::say,
    history::ChatBlock,
    meta::{self, Journal, Link, LinkOut},
    panes::LayoutSpec,
    revert::{self, Reverting},
    state::{HostItem, Settings},
};
use gpui::{
    AnyElement, AppContext, AsyncApp, Context, Entity, InteractiveElement, IntoElement, ListState,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, div, list,
    prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{InputEvent, InputState},
};

use client_core::wire::types::SessionState;
use frontend_gpui::chat_find::Scroller;
use frontend_gpui::{composer_corner::{self, Corner}, message_box, talk_list};
use frontend_gpui::meta_forms::MetaFormsOps as _;

use super::{
    Shell,
    view::{Metrics, column, row},
};

/// What a tool showed under Meta's reply (Env::show), till the next message.
#[derive(Clone, Default)]
pub(super) enum Shown {
    #[default]
    None,
    /// A setting's row: its title, opening Settings.
    Setting(String),
    /// A capability's access rules, a row a host.
    Access { capability: String, hosts: Vec<client_core::host_filter::HostChoice> },
    /// Chats to open, as rows.
    Chats(Vec<HostItem>),
    /// Its changelog's link (show changelog).
    Changelog,
    /// A button for the user to press, for what Meta doesn't do itself: open a host (its key), or move a chat to the
    /// trash (asked first).
    Host(String),
    Trash(HostItem),
}

/// A question Meta's put to the user before it acts (what the button that says yes reads), and who waits for the answer.
pub(super) struct MetaAsk {
    id: u64,
    question: String,
    button: String,
    answer: futures::channel::oneshot::Sender<bool>,
}

pub(super) struct MetaPage {
    pub(super) link: Rc<Link>,
    pub(super) journal: Rc<Journal>,
    pub input: Entity<InputState>,
    list: ListState,
    /// What's been read of it.
    pub(super) talk: client_core::meta_talk::Conversation,
    /// The conversation as last drawn (the index taken off the first message: said_of).
    pub(super) blocks: Rc<Vec<Arc<ChatBlock>>>,
    /// What their Markdown views are kept by (talk_list::block_keys), an earlier page come in front or not.
    keys: Rc<Vec<usize>>,
    /// Its transcript held on to while it's shown here.
    showing: Option<super::showing::Showing>,
    /// What's shown hasn't been laid out since it changed.
    unmeasured: bool,
    /// What it's cost, as its transcript last said.
    spent: Option<f64>,
    call_running: bool,
    /// The last conversation being taken up again, or a start being answered: no second one meanwhile.
    pub(super) resuming: bool,
    pub(super) starting: bool,
    /// Rotated: a new conversation begun with the next message, the last one kept (not taken up again).
    fresh: bool,
    /// The shell's echo of the last reply: which reply, and whether it's shown whole (Show more).
    echo: (String, bool),
    /// What went wrong last (a host away, a model that isn't Claude's), under the conversation.
    note: Option<String>,
    pub(super) shown: Shown,
    /// What it's asking, oldest first: the first is shown, over what's shown else.
    asks: Vec<MetaAsk>,
    asked: u64,
    /// The chats a tool pointed out in the left bar (highlight_chats), till the next.
    pub marked: Vec<HostItem>,
    dots: RefCell<client_core::dots::DotsClock>,
    /// The meta:TEXT scenes' messages, the first sent once there's a host to send it to, each of the rest once the one
    /// before's answered; then the meta-then:WHAT:… scenes: find:WORDS, revert:N (your N-th message, from 0), send:TEXT
    /// (in place of what's in the box), escape.
    pub scene_ask: Vec<String>,
    pub scene_then: Vec<String>,
    /// The meta-yes scene: what Meta asks to be told yes to is pressed, a moment after it's shown.
    #[cfg(feature = "snapshot")]
    pub scene_yes: bool,
    /// What a new conversation was started with: shown as said till its transcript has it (the host doesn't echo a
    /// start's prompt to the window that started it, as it doesn't a send's: network.said).
    first_said: Option<String>,
    /// Its transcript's been asked for since: read once its first turn's over, for that first message's own record (the
    /// host says nothing of it), so it can be gone back to like the rest.
    read_back: bool,
    pub(super) pending: meta::PendingPrompt,
    shown_hint: String,
    /// Its find bar, while it's open.
    pub(super) find: Option<Entity<frontend_gpui::chat_find::ChatFind>>,
    /// Your messages in it that can be reverted (the block, its uuid), and the one being.
    own: Rc<std::collections::BTreeMap<usize, String>>,
    reverting: Option<Reverting>,
    /// The message taken back last, till its transcript hasn't it either.
    gone: Option<revert::Gone>,
    /// Its first message was taken back, and what the app told Meta of itself with it: told again with the next.
    untold: bool,
}

thread_local! {
    /// Every window's shell, in the order they opened: the first still open answers Meta's tools.
    static WINDOWS: RefCell<Vec<WeakEntity<Shell>>> = RefCell::default();
}

/// Every window's shell, in the order they opened.
pub(super) fn windows() -> Vec<WeakEntity<Shell>> {
    WINDOWS.with_borrow(Clone::clone)
}

/// What a block's views are kept by in Meta's list: apart from the chat's (Shell::rekey's).
const KEYS: usize = 1 << 48;

impl MetaPage {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let input = cx.new(|cx| {
            message_box::dress(InputState::new(window, cx), 8)
                // (its first line: the rest is the tooltip's, and a box's placeholder is one line)
                .placeholder(
                    say("meta.send_tip", &[("model", "Meta".into()), ("shortcut", message_box::send_key().into())])
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                )
        });
        message_box::follow_bullets(&input, window, cx);
        cx.subscribe_in(&input, window, |_: &mut Shell, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            link: Rc::default(),
            journal: Rc::default(),
            input,
            // (as the chat's list: from its top, following its end as it grows (owner, 2026-12-13: it started at the
            // bottom, unlike the chat))
            list: talk_list::new_list(),
            blocks: Rc::default(),
            keys: Rc::default(),
            showing: None,
            unmeasured: false,
            talk: Default::default(),
            spent: None,
            call_running: false,
            resuming: false,
            starting: false,
            fresh: false,
            echo: (String::new(), false),
            note: None,
            shown: Shown::None,
            asks: Vec::new(),
            asked: 0,
            marked: Vec::new(),
            dots: RefCell::default(),
            scene_ask: Vec::new(),
            scene_then: Vec::new(),
            #[cfg(feature = "snapshot")]
            scene_yes: false,
            pending: Default::default(),
            shown_hint: String::new(),
            find: None,
            own: Rc::default(),
            reverting: None,
            gone: None,
            untold: false,
            first_said: None,
            read_back: false,
        }
    }

    /// A scene's blocks as its conversation.
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_blocks(&mut self, blocks: Rc<Vec<Arc<ChatBlock>>>) {
        self.list.reset(blocks.len());
        self.put(blocks);
    }

    fn put(&mut self, blocks: Rc<Vec<Arc<ChatBlock>>>) {
        self.keys = Rc::new(talk_list::block_keys(&blocks));
        self.blocks = blocks;
        self.unmeasured = true;
    }

    /// Its conversation's list (tool_cards::toggle measures a card in it again).
    pub fn list(&self) -> &ListState {
        &self.list
    }

    /// Meta's chat, if it's begun: what the left bar leaves out (it's this page's).
    pub fn chat(&self) -> Option<HostItem> {
        self.link.chat.borrow().clone()
    }
}

/// What Meta's tools do to a window.
struct GpuiEnv {
    shell: WeakEntity<Shell>,
    cx: AsyncApp,
}

impl meta::Env for GpuiEnv {
    fn frame(&self,args:&serde_json::Value)->Result<String,String>{
        self.cx.update(|cx|super::frames::command(self.shell.clone(),args,cx))
    }
    fn layout(&self) -> Result<meta::Layout, String> {
        self.cx.update(|cx| {
            let shell = self.shell.upgrade().ok_or("Window closed")?;
            let shell = shell.read(cx);
            let (focused, hosts) = shell.pane_state();
            Ok(meta::Layout { layout: shell.pane_layout(cx), focused: focused.to_string(), hosts })
        })
    }
    fn set_layout(&self, spec: &LayoutSpec) -> Result<(LayoutSpec, LayoutSpec), String> {
        self.cx.update(|cx| {
            let window = self.shell.upgrade().ok_or("Window closed")?.read(cx).window;
            window
                .update(cx, |_, window, cx| self.shell.update(cx, |this, cx| this.set_pane_layout(spec, window, cx)))
                .and_then(|done| done)
                .map_err(|e| e.to_string())?
        })
    }
    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        let shell = self.shell.clone();
        let mut done: Result<(), String> = Err(say("meta_prompt.host_away", &[("host", "Baude".into())]));
        let _ = self.cx.update(|cx| {
            let _ = shell.update(cx, |this, cx| {
                done = match this.area.file.as_ref() {
                    // (the file's watched: every window takes it)
                    Some(file) => file.update(|s| change(s)).map_err(|e| e.to_string()).map(|_| {
                        this.area.settings = file.current();
                    }),
                    None => Err("settings.json isn't open here".to_owned()),
                };
                this.settings_changed(cx);
            });
        });
        done
    }

    fn previewed(&self) -> Option<String> {
        self.cx.update(|cx| {
            let shell = self.shell.upgrade()?;
            let picked = shell.read(cx).area.settings.theme.clone();
            frontend_gpui::theme::previewed(picked.as_deref(), cx)
        })
    }

    fn preview_theme(&self, name: Option<&str>) -> Result<(), String> {
        // (read first: one that can't be drawn is Meta's to hear of, not the window's)
        if let Some(name) = name {
            let path = client_core::themes::kept(name).ok_or_else(|| format!("There's no theme {name} here."))?;
            frontend_gpui::theme::load_picked(Some(&path))?;
        }
        self.cx.update(|cx| {
            let shell = self.shell.upgrade().ok_or("Window closed")?;
            let picked = shell.read(cx).area.settings.theme.clone();
            frontend_gpui::theme::preview(name, picked.as_deref(), cx);
            Ok(())
        })
    }

    fn theme_written(&self, name: &str) {
        self.cx.update(|cx| {
            let Some(shell) = self.shell.upgrade() else { return };
            let picked = shell.read(cx).area.settings.theme.clone();
            // (one shown for a look and taken away since: Settings' again)
            if client_core::themes::kept(name).is_none() && frontend_gpui::theme::previewed(picked.as_deref(), cx).as_deref() == Some(name) {
                frontend_gpui::theme::preview(None, None, cx);
            }
            if frontend_gpui::theme::drawn(picked.as_deref(), cx).name.as_deref() == Some(name) {
                frontend_gpui::theme::written(cx);
            }
        });
    }

    fn highlight(&self, chats: &[HostItem]) {
        let (shell, chats) = (self.shell.clone(), chats.to_vec());
        let _ = self.cx.update(|cx| {
            shell.update(cx, |this, cx| {
                this.meta.marked = chats;
                cx.notify();
            })
        });
    }

    fn open_form(&self, id: &str, name: &str, values: &client_core::meta_forms::Values) -> Result<(), String> {
        let (shell, id, name, values) = (self.shell.clone(), id.to_owned(), name.to_owned(), values.clone());
        self.cx
            .update(|cx| {
                let window = shell.upgrade()?.read(cx).window;
                window.update(cx, |_, window, cx| shell.update(cx, |this, cx| this.meta_form_open(&id, &name, &values, window, cx).map(|_| ()))).ok()?.ok()
            })
            .unwrap_or_else(|| Err(say("meta_prompt.host_away", &[("host", "Baude".into())])))
    }

    fn fill_form(&self, id: &str, values: &client_core::meta_forms::Values) -> Result<(String, client_core::meta_forms::Values), String> {
        let (shell, id, values) = (self.shell.clone(), id.to_owned(), values.clone());
        self.cx
            .update(|cx| {
                let window = shell.upgrade()?.read(cx).window;
                window.update(cx, |_, window, cx| shell.update(cx, |this, cx| this.meta_form_fill(&id, &values, window, cx))).ok()?.ok()
            })
            .unwrap_or_else(|| Err(say("meta_prompt.host_away", &[("host", "Baude".into())])))
    }

    fn confirm<'a>(&'a self, question: &str, button: &str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + 'a>> {
        let (answer, rx) = futures::channel::oneshot::channel();
        let (question, button) = (question.to_owned(), button.to_owned());
        self.cx.update(|cx| {
            let _ = self.shell.update(cx, |this, cx| {
                this.meta.asked += 1;
                let id = this.meta.asked;
                #[cfg(feature = "snapshot")]
                if this.meta.scene_yes {
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                        let _ = weak.update(cx, |this, cx| this.meta_answer(id, true, cx));
                    })
                    .detach();
                }
                this.meta_asks_told(&question, cx);
                this.meta.asks.push(MetaAsk { id, question, button, answer });
                cx.notify();
            });
        });
        Box::pin(async move { rx.await.ok() })
    }

    fn unasked(&self) {
        self.cx.update(|cx| {
            let _ = self.shell.update(cx, |this, cx| {
                this.meta.asks.retain(|ask| !ask.answer.is_canceled());
                cx.notify();
            });
        });
    }

    fn stopped(&self) -> bool {
        self.cx.update(|cx| self.shell.read_with(cx, |this, _| !this.meta_working())).unwrap_or(true)
    }

    fn watch(&self, job: client_core::meta_models::Job) {
        self.cx.update(|cx| {
            let _ = self.shell.update(cx, |this, cx| {
                // (this conversation's: another may be open when it's over)
                let (journal, network, runtime) = (Rc::clone(&this.meta.journal), this.network.clone(), this.runtime.clone());
                cx.spawn(async move |_, _| {
                    let told = runtime.spawn(async move { client_core::meta_models::over(&network, &job).await }).await;
                    if let Ok(told) = told {
                        journal.tell(told);
                    }
                })
                .detach();
            });
        });
    }

    fn show_access(&self, capability: &str, hosts: &[client_core::host_filter::HostChoice], now: Option<client_core::access_rules::State>) {
        self.cx.update(|cx| {
            let Some(window) = self.shell.upgrade().map(|s| s.read(cx).window) else { return };
            let _ = window.update(cx, |_, window, cx| {
                self.shell.update(cx, |this, cx| {
                    frontend_gpui::host_pages::HostPagesOps::access_want(this, hosts, window, cx);
                    if let ([host], Some(now)) = (hosts, now) {
                        frontend_gpui::host_pages::HostPagesOps::access_now(this, host, now);
                    }
                    this.meta.shown = Shown::Access { capability: capability.to_owned(), hosts: hosts.to_vec() };
                    cx.notify();
                })
            });
        });
    }

    fn show(&self, what: &str, items: &[HostItem]) {
        let shown = if let Some(name) = what.strip_prefix("setting:") {
            Shown::Setting(meta::setting_title(name).unwrap_or_else(|| name.to_owned()))
        } else if let Some(key) = what.strip_prefix("button:host:") {
            Shown::Host(key.to_owned())
        } else if what == "button:trash" {
            match items.first() {
                Some(item) => Shown::Trash(item.clone()),
                None => Shown::None,
            }
        } else if what == "changelog" {
            Shown::Changelog
        } else {
            Shown::Chats(items.to_vec())
        };
        let shell = self.shell.clone();
        let _ = self.cx.update(|cx| {
            shell.update(cx, |this, cx| {
                this.meta.shown = shown;
                cx.notify();
            })
        });
    }
}

/// A link's words and the arrow after them.
fn onward(words: String, theme: &gpui_kit::Theme) -> gpui::Div {
    row().gap(px(4.)).child(words).child(super::view::icon("adwaita/go-next-symbolic.svg").text_color(theme.foreground))
}

impl Shell {
    /// This window counted among those that may answer Meta's tools, and its relayed tool lines listened to.
    pub(super) fn meta_connect(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        WINDOWS.with_borrow_mut(|w| {
            w.retain(|s| s.upgrade().is_some());
            w.push(me);
        });
        let mut lines = self.network.app_tools();
        cx.spawn(async move |weak, cx| {
            loop {
                // (fallen behind: what was missed is gone; its calls fail at Meta's end as they time out)
                let (host, event) = match lines.recv().await {
                    Ok(got) => got,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let alive = weak.update(cx, |this, cx| {
                    // (every window shares the host's connection, so each hears every line: one answers them, the
                    // first still open, so a tool runs once)
                    if this.meta_answers(cx) {
                        for out in this.network.read(|app| this.meta.link.take(app, &host, &event)) {
                            this.meta_run(out, cx);
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Whether Meta's waiting for a yes or no.
    pub(super) fn meta_asking(&self) -> bool {
        !self.meta.asks.is_empty()
    }

    /// Whether a message to Meta is being reverted, and not sent.
    pub(super) fn meta_reverting(&self) -> bool {
        self.meta.reverting.is_some()
    }

    /// What's in Meta's box, for a restart.
    pub(super) fn meta_typed(&self, cx: &gpui::App) -> String {
        revert::kept(&self.meta.reverting, &self.meta.input.read(cx).value())
    }

    /// Whether Meta's at a turn (one with no conversation of its own, a scene's calls, counts as at one).
    fn meta_working(&self) -> bool {
        let Some(chat) = self.meta.chat() else { return true };
        self.network.read(|app| {
            app.session(&chat).is_some_and(|s| matches!(s.state, Some(client_core::wire::types::SessionState::Working | client_core::wire::types::SessionState::Waiting)))
        })
    }

    /// Whether this window answers Meta's tools, and shows a chat picked in the menu bar: the first still open.
    pub(super) fn meta_answers(&self, cx: &Context<Self>) -> bool {
        let me = cx.entity_id();
        WINDOWS.with_borrow(|w| w.iter().find_map(|s| s.upgrade()).is_some_and(|s| s.entity_id() == me))
    }

    fn meta_run(&mut self, out: LinkOut, cx: &mut Context<Self>) {
        let (network, runtime) = (self.network.clone(), self.runtime.clone());
        match out {
            LinkOut::Send { host, conn, line } => {
                runtime.spawn(async move {
                    let _ = meta::send_line(&network, &host, conn, &line).await;
                });
            }
            LinkOut::Call { host, conn, id, tool, args } => {
                let (journal, settings) = (Rc::clone(&self.meta.journal), self.area.settings.clone());
                cx.spawn(async move |weak, cx| {
                    let env = GpuiEnv { shell: weak.clone(), cx: cx.clone() };
                    let result = entered(&runtime, meta::call(&journal, &env, &network, &settings, &tool, args)).await;
                    let line = meta::result_line(&id, &result);
                    let _ = runtime.spawn(async move { meta::send_line(&network, &host, conn, &line).await }).await;
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
    }

    /// Meta's tools run in turn as its calls are (a scene's: no agent asks for them), each result said on stderr.
    pub(super) fn meta_tools_run(&mut self, calls: Vec<(String, serde_json::Value)>, cx: &mut Context<Self>) {
        let (journal, network, runtime) = (Rc::clone(&self.meta.journal), self.network.clone(), self.runtime.clone());
        cx.spawn(async move |weak, cx| {
            let env = GpuiEnv { shell: weak.clone(), cx: cx.clone() };
            for (tool, args) in calls {
                let Ok(settings) = weak.update(cx, |this, _| this.area.settings.clone()) else { return };
                let result = entered(&runtime, meta::call(&journal, &env, &network, &settings, &tool, args)).await;
                eprintln!("{tool}: {}", serde_json::to_string(&result).unwrap_or_default());
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Rotate: a new conversation begun with the next message; this one kept (listed in
    /// Meta's past conversations, never taken up again unasked), what's shown for it let go of.
    pub(super) fn meta_rotate(&mut self, cx: &mut Context<Self>) {
        if self.meta.starting {
            return;
        }
        self.meta.fresh = true;
        if let Some(chat) = self.meta.chat() {
            self.network.read(|app| client_core::meta::remember_limit(app, &chat));
        }
        self.meta.link.chat.borrow_mut().take();
        self.meta.first_said = None;
        self.meta.spent = None;
        self.meta.call_running = false;
        self.meta.shown = Shown::None;
        self.meta.note = None;
        self.meta.blocks = Rc::default();
        self.meta.talk = Default::default();
        self.meta.showing = None;
        self.meta.list.reset(0);
        // (its prompt being sent, its changes bar and the forms it left open: the last conversation's)
        self.meta.pending = Default::default();
        self.meta.journal = Rc::default();
        self.meta.own = Rc::default();
        self.meta.untold = false;
        // (a revert not made: the box as it was before it)
        if let Some(draft) = revert::cancel(&mut self.meta.reverting) { self.meta_box(draft, cx); }
        // (one asked for: the last conversation's, nothing of this one waits for it)
        (self.meta.reverting, self.meta.gone) = (None, None);
        self.meta_forms_drop_open();
        cx.notify();
    }

    /// Meta's box holding text, as the window's next drawn.
    fn meta_box(&mut self, text: String, cx: &mut Context<Self>) {
        let (input, handle) = (self.meta.input.clone(), self.window);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| input.update(cx, |i, cx| i.set_value(text, window, cx)));
        });
    }

    /// Whether a message of yours to Meta can be reverted now: not while it's answering or there's one on its way to
    /// it, and not on Codex's models, whose program has no rewind.
    fn meta_can_revert(&self) -> bool {
        let Some(chat) = self.meta.chat() else { return false };
        !self.meta.starting && !self.meta.resuming && !revert::asked(&self.meta.reverting)
            && self.meta.pending.text().is_empty() && self.outgoing_meta().is_none()
            && self.network.read(|app| app.session(&chat).is_some_and(|s| {
                !matches!(s.state, Some(SessionState::Working | SessionState::Waiting))
                    && client_core::models::runs_on(s.model.as_ref().and_then(Option::as_deref).unwrap_or_default()) != "codex"
            }))
    }

    /// ⟳ on a message of yours to Meta: it and what's after it hidden, what it said in its box (the box's text kept
    /// for Esc). What its replies changed stays changed.
    pub(super) fn meta_revert(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(uuid), Some(ChatBlock::User(text))) = (self.meta.own.get(&index).cloned(), self.meta.blocks.get(index).map(|b| b.as_ref())) else { return };
        if !self.meta_can_revert() { return; }
        let text = text.clone();
        self.meta.input.update(cx, |input, cx| {
            revert::begin(&mut self.meta.reverting, &uuid, input.value().to_string());
            message_box::put_back(input, &text, window, cx);
            input.focus(window, cx);
        });
        self.meta.list.remeasure();
        cx.notify();
    }

    fn meta_scene_step(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (what, arg) = step.split_once(':').unwrap_or((step, ""));
        match what {
            "find" => self.find_words(arg, window, cx),
            "revert" => {
                let at = arg.parse().ok().and_then(|n| self.meta.own.keys().nth(n).copied());
                if let Some(at) = at { self.meta_revert(at, window, cx); }
            }
            "send" => {
                self.meta.input.update(cx, |input, cx| input.set_value(arg.to_owned(), window, cx));
                self.meta_send(window, cx);
            }
            "escape" => drop(self.meta_cancel_revert(window, cx)),
            _ => eprintln!("meta-then: {step}?"),
        }
        self.meta_refresh(cx);
    }

    /// Whether Meta's agent's been asked to take a message back, and hasn't: what's sent to it waits.
    pub(super) fn meta_revert_going(&self) -> bool {
        revert::asked(&self.meta.reverting)
    }

    /// Esc on a revert not sent: what it hid shown again, the box as it was. false: none.
    pub(super) fn meta_cancel_revert(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = revert::cancel(&mut self.meta.reverting) else { return false };
        self.meta.input.update(cx, |input, cx| input.set_value(draft, window, cx));
        self.meta.list.remeasure();
        cx.notify();
        true
    }

    /// Sending with a revert waiting: Meta's agent asked to take the message and all after it back, what's sent held
    /// (pump) till it has; back in the box, and why said, if it won't. false: it couldn't be asked.
    pub(super) fn meta_commit_revert(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(chat) = self.meta.chat() else { return true };
        let first = self.meta.reverting.as_ref().is_some_and(|r| self.meta.talk.is_first(&self.meta.own, &r.uuid));
        let Some(rev) = self.meta.reverting.as_mut().filter(|r| !r.asked) else { return true };
        if self.network.client(&chat.host).is_none() {
            let why = say("chat_tile.host_away", &[("host", chat.host.as_str().into())]);
            self.meta.note = Some(say("chat_turns.couldnt_revert", &[("why", why.into())]));
            cx.notify();
            return false;
        }
        rev.asked = true;
        let uuid = rev.uuid.clone();
        let (network, to, target) = (self.network.clone(), chat.clone(), uuid.clone());
        let task = self.runtime.spawn(async move { revert::rewind(&network, &to, &target).await });
        cx.spawn(async move |weak, cx| {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                // (rotated meanwhile: another conversation's)
                if this.meta.chat().as_ref() != Some(&chat) {
                    this.meta.reverting.take_if(|r| r.uuid == uuid);
                } else if let Err(why) = done {
                    if let Some(rev) = this.meta.reverting.as_mut() { rev.asked = false; }
                    this.meta.note = Some(say("chat_turns.couldnt_revert", &[("why", why.into())]));
                    this.give_back_waiting(&client_core::outbox::To::Meta, cx);
                } else {
                    // (its transcript says so too, about now: cut here at once, so none of it shows again meanwhile)
                    let from = this.meta.own.iter().find(|(_, u)| **u == uuid).map_or(this.meta.blocks.len(), |(i, _)| *i);
                    this.meta.reverting = None;
                    this.meta.untold |= first;
                    this.meta.gone = Some(revert::Gone::of(uuid, &this.meta.blocks, from));
                    this.meta_cut(from);
                }
                this.pump(&client_core::outbox::To::Meta, cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Meta's conversation shown up to a block, and no further.
    fn meta_cut(&mut self, from: usize) {
        let n = self.meta.blocks.len();
        if from < n {
            Rc::make_mut(&mut self.meta.blocks).truncate(from);
            Rc::make_mut(&mut self.meta.own).retain(|i, _| *i < from);
            self.meta.list.splice(from..n, 0);
        }
    }

    /// What couldn't be said to Meta back in its box, after what's there (a call's turns aren't: its microphone hears
    /// nothing while there's something in it).
    pub(super) fn meta_give_back(&mut self, text: String, cx: &mut Context<Self>) {
        if self.voice.meta || text.trim().is_empty() { return; }
        let (input, handle) = (self.meta.input.clone(), self.window);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| input.update(cx, |i, cx| {
                let now = super::outgoing::after(&i.value(), &text);
                message_box::put_back(i, &now, window, cx);
            }));
        });
    }

    /// One of its questions answered: the next shown.
    fn meta_answer(&mut self, id: u64, yes: bool, cx: &mut Context<Self>) {
        if let Some(at) = self.meta.asks.iter().position(|ask| ask.id == id) {
            let _ = self.meta.asks.remove(at).answer.send(yes);
            cx.notify();
        }
    }

    /// text couldn't be said to Meta: its message (id) let go of, its words back in the box.
    fn meta_not_said(&mut self, id: Option<&str>, text: String, cx: &mut Context<Self>) {
        if let Some(id) = id { self.outbox.take(id); }
        self.meta_give_back(text, cx);
    }

    /// text said to Meta, its chat started with it (and the app's index) the first time: by the outbox, from its box or
    /// a call (id: its message's there, on its way till this is answered), or the meta:TEXT scene.
    pub(super) fn meta_say(&mut self, id: Option<String>, text: String, cx: &mut Context<Self>) {
        // (what's said shown at the end, the reply followed as it comes: as the chat's send)
        self.meta.list.set_follow_mode(gpui::FollowMode::Tail);
        self.meta.list.scroll_to_end();
        self.meta.note = None;
        self.meta.journal.next_turn();
        self.meta.shown = Shown::None;
        let chat = self.meta.chat().filter(|item| {
            self.network.read(|app| client_core::meta_settings::compatible(&self.area.settings, &item.id, app.session(item)))
        });
        if text.is_empty() && chat.is_some() { return; }
        let Some(host) = chat.as_ref().map(|c| c.host.clone()).or_else(|| self.frame.local.clone()) else {
            self.meta.note = Some(say("meta_prompt.host_away", &[("host", say("senders.local", &[]).as_str().into())]));
            self.meta_not_said(id.as_deref(), text, cx);
            return cx.notify();
        };
        let network = self.network.clone();
        if network.client(&host).is_none() {
            self.meta.note = Some(say("meta_prompt.host_away", &[("host", host.as_str().into())]));
            self.meta_not_said(id.as_deref(), text, cx);
            return cx.notify();
        }
        let start = match chat.is_none().then(|| {
            let cwd = std::env::var("HOME").unwrap_or_default();
            network.read(|app| meta::start(&self.area.settings, app, &cwd, &text))
        }) {
            Some(Err(e)) => {
                self.meta.note = Some(e);
                self.meta_not_said(id.as_deref(), text, cx);
                return cx.notify();
            }
            Some(Ok(start)) => Some(start),
            None => None,
        };
        // (its first message taken back, the app's index with it: this one's its first now)
        // (a new conversation's told it anyway)
        let untold = std::mem::take(&mut self.meta.untold) && chat.is_some();
        let replies = self.meta.blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::Reply(_))).count();
        let sequence = self.meta.pending.begin(&text, replies);
        // (an agent that never starts: looked at again once it's been given up on, so the message waiting in the box
        // goes even with nothing else changing; GTK's dots timer does it)
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(client_core::meta::PendingPrompt::STALL_S + 1)).await;
            let _ = weak.update(cx, |this, cx| {
                this.meta_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        self.meta.starting = start.is_some();
        if start.is_some() {
            self.meta.first_said = Some(text.clone());
            self.meta.read_back = false;
            self.meta.talk.again();
        }
        let (words, sent) = (text.clone(), id);
        let text = if untold { network.read(|app| meta::first_message(&self.area.settings, app, &text)) } else { text };
        // (what the user did since its last turn; a new conversation knows nothing of the last one's)
        let (fresh, commands) = (start.is_some(), client_core::meta_settings::runs_commands(&self.area.settings));
        let told = if fresh { vec![] } else { self.meta.journal.take_told() };
        let journal = Rc::clone(&self.meta.journal);
        let text = meta::with_told(&text, &told);
        let task = self.runtime.spawn(client_core::meta::say_to(network, host.clone(), sent.clone(), start, chat, text));
        cx.spawn(async move |weak, cx| {
            let done = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.meta.starting = false;
                if !matches!(&done, Ok(Ok(_))) {
                    this.meta.untold |= untold;
                    this.meta.pending.failed(sequence);
                    journal.untold(told);
                }
                match done {
                    Ok(Ok(Some(id))) => {
                        let kept = id.clone();
                        this.save_setting(|s| client_core::meta_settings::began(s, &kept, commands));
                        // (its changes and the forms left open were the last conversation's, as Rotate has it)
                        if this.meta.link.chat.borrow().is_some() {
                            this.meta.journal = Rc::default();
                            this.meta_forms_drop_open();
                        }
                        *this.meta.link.chat.borrow_mut() = Some(HostItem { host, id });
                        // (the new conversation begun: a later resume may take it up again)
                        this.meta.fresh = false;
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(e)) => {
                        this.meta_failed(e);
                        this.meta_not_said(sent.as_deref(), words, cx);
                    }
                    Err(e) => {
                        this.meta_failed(e.to_string());
                        this.meta_not_said(sent.as_deref(), words, cx);
                    }
                }
                if let Some(sent) = &sent { this.outbox.take(sent); }
                this.pump(&client_core::outbox::To::Meta, cx);
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The last conversation, if there's one and none's going here: taken up again (its host attached to with its
    /// tools, so they're this window's); only the window that answers Meta's tools, once its page is looked at.
    fn meta_resume(&mut self, cx: &mut Context<Self>) {
        if self.meta.fresh || self.meta.chat().is_some() || self.meta.resuming || self.meta.starting || (!self.voice.drawer && self.aside != Some(super::Aside::Meta)) || !self.meta_answers(cx) {
            return;
        }
        let (Some(last), Some(host)) =
            (self.area.settings.meta_chats.as_ref().and_then(|c| c.last().cloned()), self.frame.local.clone())
        else {
            return;
        };
        let Some(client) = self.network.client(&host) else { return };
        self.meta.resuming = true;
        let chat = HostItem { host: host.clone(), id: last.clone() };
        let showing = super::showing::Showing::new(chat.clone(), &self.network);
        let (network, lifetime, copied) = (self.network.clone(), showing.lifetime(), showing.copied());
        self.meta.showing = Some(showing);
        let task = self.runtime.spawn(async move {
            client_core::opening::open_meta(&network, &client, &chat, &lifetime, &copied).await.map_err(|e| e.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let attached = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.meta.resuming = false;
                match attached {
                    // (a send meanwhile started one of its own: that's the one)
                    // (rotated meanwhile: the new conversation's, not the last one's)
                    Ok(Ok(())) if this.meta.chat().is_none() && !this.meta.fresh => {
                        *this.meta.link.chat.borrow_mut() = Some(HostItem { host, id: last });
                    }
                    Ok(Ok(())) => {}
                    // (gone, or not this host's: let go of, so the next message starts a new conversation)
                    _ => this.save_setting(|s| s.meta_chats.get_or_insert_with(Vec::new).retain(|c| *c != last)),
                }
                this.pump(&client_core::outbox::To::Meta, cx);
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Meta's page as the window's refreshed: the last conversation taken up, the scene's ask sent, the
    /// conversation read again if its transcript's grown.
    pub(super) fn meta_refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_meta_history(cx);
        self.meta_forms_recheck();
        if !self.meta.pending.text().is_empty() && let Some(chat) = self.meta.chat() {
            let state = self.network.read(|app| app.session(&chat).and_then(|s| s.state));
            let replies = self.meta.blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::Reply(_))).count();
            self.meta.pending.update(state, replies);
        }
    }

    fn refresh_meta_history(&mut self, cx: &mut Context<Self>) {
        self.meta_resume(cx);
        // (stopped with a question up: it goes, unanswered)
        if !self.meta.asks.is_empty() && !self.meta_working() {
            self.meta.asks.clear();
        }
        // (the scene's: once the launch's own new chat's started (it'd take the page away) and there's a host)
        let answered = self.meta.blocks.is_empty() || self.meta.chat().is_some_and(|c| {
            !self.meta.starting && !self.meta_revert_going() && self.meta.pending.text().is_empty()
                && !self.network.read(|app| app.session(&c).is_none_or(|s| matches!(s.state, Some(SessionState::Working))))
        });
        if self.meta.scene_ask.is_empty() && answered && !self.meta.own.is_empty() && !self.meta.scene_then.is_empty()
            && self.meta.blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::User(_))).count() == self.meta.own.len() {
            let step = self.meta.scene_then.remove(0);
            let (weak, window) = (cx.entity().downgrade(), self.window);
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| weak.update(cx, |this, cx| this.meta_scene_step(&step, window, cx)));
            });
        }
        if !self.meta.scene_ask.is_empty()
            && answered
            && !self.start_draft
            && !self.pending
            && self.frame.local.as_ref().is_some_and(|h| self.network.client(h).is_some())
            && !self.meta.resuming
        {
            let text = self.meta.scene_ask.remove(0);
            self.aside = Some(super::Aside::Meta);
            self.meta_say(Some(meta::new_id()), text, cx);
        }
        // (a new conversation's first message shown at once, while it's started and till its transcript's there)
        if self.meta.blocks.is_empty()
            && let Some(first) = self.meta.first_said.clone()
        {
            self.meta.put(Rc::new(vec![Arc::new(ChatBlock::User(first))]));
            self.meta.list.reset(1);
        }
        let Some(chat) = self.meta.chat() else {
            if !self.meta.resuming { self.meta.showing = None; }
            return;
        };
        if self.meta.showing.as_ref().is_none_or(|showing| showing.chat != chat) {
            self.meta.showing = Some(super::showing::Showing::new(chat.clone(), &self.network));
        }
        if let Some(reading) = self.meta.talk.read(&self.network, &chat, meta::said_of) {
            talk_list::read_apart(reading, cx, |this, read, cx| {
                this.meta.talk.come(read);
                this.meta_refresh(cx);
            });
        }
        let Some(rebuilt) = self.meta.talk.changed() else { return };
        let mut over = false;
        if let Some(history) = self.meta.talk.history() {
            self.meta.spent = history.cost;
            self.meta.call_running = history.has_unanswered_call();
            over = history.ended > 0;
        }
        let old = Rc::clone(&self.meta.blocks);
        let shown = self.meta.talk.shown(&mut self.meta.first_said, &mut self.meta.gone, &old, true);
        if over && self.meta.first_said.is_some() && !std::mem::replace(&mut self.meta.read_back, true) {
            let network = self.network.clone();
            drop(self.runtime.spawn(async move { revert::read_on(&network, &chat, "\"user\"").await }));
        }
        // (what's as it was kept, so it isn't measured again and the place it's scrolled to stays: as the chat's)
        talk_list::renew_rows(&self.meta.list, &old, &shown.blocks, rebuilt);
        if rebuilt {
            // (what's from before is no answer to what's been said since)
            let front = shown.in_front_of(&old, &self.meta.own);
            self.meta.pending.earlier(front.replies);
            if self.voice.meta { self.voice.cursor += front.rows; }
        }
        self.meta.own = Rc::new(shown.own);
        self.meta.put(Rc::new(shown.blocks));
    }

    /// The page before what's held asked for.
    fn meta_older(&mut self, cx: &mut Context<Self>) {
        let (network, find) = (self.network.clone(), self.meta.find.clone());
        let earlier = self.meta.talk.earlier(&network);
        talk_list::ask_earlier(earlier, find.as_ref(), &network, &self.runtime.handle().clone(), cx, |this, item, came| {
            this.meta.talk.earlier_came(item, came);
        });
    }

    /// A start or a send that failed: said under the conversation; a start's first message not shown as said.
    fn meta_failed(&mut self, why: String) {
        self.meta.note = Some(meta::start_error(why));
        if self.meta.chat().is_none() && self.meta.first_said.take().is_some() {
            let n = self.meta.blocks.len();
            self.meta.blocks = Rc::default();
            self.meta.list.splice(0..n, 0);
        }
    }

    /// Those actions undone (or done again), newest first (done again, oldest first), as Meta's undo and redo do; read
    /// as the journal has them when pressed.
    fn meta_undo_many(&mut self, ids: Vec<String>, undo: bool, cx: &mut Context<Self>) {
        let (journal, settings, network, runtime) =
            (Rc::clone(&self.meta.journal), self.area.settings.clone(), self.network.clone(), self.runtime.clone());
        cx.spawn(async move |weak, cx| {
            let env = GpuiEnv { shell: weak.clone(), cx: cx.clone() };
            let tool = if undo { "undo" } else { "redo" };
            let order: Vec<String> = if undo { ids.into_iter().rev().collect() } else { ids };
            for id in order {
                let result = entered(&runtime, meta::call(&journal, &env, &network, &settings, tool, serde_json::json!({"action": &id}))).await;
                if result.is_error {
                    let _ = weak.update(cx, |this, _| {
                        this.meta.note = Some(result.content.iter().filter_map(|c| c.as_text()).collect::<Vec<_>>().join(" "));
                    });
                    break;
                }
                journal.tell_undone(&id, undo);
            }
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// A Meta call's card's Keep and Undo (Redo, once all undone), for what it changed, together.
    /// None for a call that changed nothing.
    fn meta_batch_controls(&self, key: &str, card: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let batch = self.meta.journal.batch(key);
        if batch.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let tip = batch.iter().map(|a| a.label.clone()).collect::<Vec<_>>().join("\n");
        let any_done = batch.iter().any(|a| !a.undone);
        let unkept = batch.iter().any(|a| !a.undone && !a.kept);
        let button = |id: String, path: &'static str, tip: String| {
            div()
                .id(SharedString::from(id))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                .child(super::view::tinted(path, theme.foreground))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        };
        let (k1, k2) = (key.to_owned(), key.to_owned());
        let tip = tip.clone();
        Some(
            row()
                .gap(px(2.))
                .flex_shrink_0()
                .when(unkept, |el| {
                    el.child(button(format!("batch-keep-{card}"), "adwaita/object-select-symbolic.svg", format!("{}\n{tip}", say("meta.keep", &[]))).on_click(cx.listener(move |this, _, _, cx| {
                        // (as the journal has them now: one undone since isn't kept)
                        let ids: Vec<String> = this.meta.journal.batch(&k1).into_iter().filter(|a| !a.undone).map(|a| a.id).collect();
                        this.meta.journal.keep(&ids);
                        cx.notify();
                    })))
                })
                .child({
                    let (path, word) = if any_done { ("adwaita/edit-undo-symbolic.svg", say("common.undo", &[])) } else { ("adwaita/edit-redo-symbolic.svg", say("common.redo", &[])) };
                    button(format!("batch-undo-{card}"), path, format!("{word}\n{tip}")).on_click(cx.listener(move |this, _, _, cx| {
                        // (as the journal has them now: the bar's Undo may have undone them since this was drawn)
                        let batch = this.meta.journal.batch(&k2);
                        let undo = batch.iter().any(|a| !a.undone);
                        let ids: Vec<String> = batch.into_iter().filter(|a| a.undone != undo).map(|a| a.id).collect();
                        this.meta_undo_many(ids, undo, cx);
                    }))
                })
                .into_any_element(),
        )
    }

    /// Meta's page: its conversation, what a tool showed, its actions, a note, its box and status bar.
    pub(super) fn meta_view(&mut self, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // (Settings → Full-width text: Meta's column as wide as its page, as the chat's is)
        let mut metrics = metrics;
        if self.area.settings.full_width() {
            let left = self.left_edge();
            let right = match self.panel_width_now() {
                w if w > 0. => w,
                _ => 8.,
            };
            let room = self.quad.as_ref().map(|q| q.chat_width(super::wells::MAIN, window)).unwrap_or_else(|| f32::from(window.viewport_size().width) - left - right - 2.);
            metrics.chat_max = room.max(200.);
        }
        if self.voice.drawer_frame.is_none() {
            self.meta_hint(window, cx);
        }
        let theme = cx.theme().clone();
        let skin = Rc::clone(&self.skin);
        let (blocks, keys) = (Rc::clone(&self.meta.blocks), Rc::clone(&self.meta.keys));
        let entity = cx.entity().downgrade();
        // (the window's opened cards: tool_cards::toggle measures Meta's list again while its page is shown)
        let disclosed = self.disclosed.clone();
        let asks = Rc::new(self.meta_asks());
        // (what no call of its shown asks for, on its own at the end)
        let unplaced = self.unplaced_ask_cards(&asks, &self.meta.blocks, metrics, cx);
        let dark = theme.mode.is_dark();
        // (its selection, as window points for its views to shade this frame)
        self.share_selection(window);
        // (your own messages, each with its ⟳, as the chat's; one being reverted: it and what's after it hidden)
        let own = if self.meta_can_revert() { Rc::clone(&self.meta.own) } else { Rc::default() };
        let hidden = self.meta.reverting.as_ref().and_then(|r| self.meta.own.iter().find(|(_, u)| **u == r.uuid)).map(|(i, _)| *i);
        let find = self.meta.find.clone();
        let earlier = self.meta.talk.has_earlier();
        // (its new rows' heights are known once they've been laid out)
        if std::mem::take(&mut self.meta.unmeasured) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else if earlier && talk_list::wants_earlier(&self.meta.list, find.as_ref(), cx) {
            self.meta_older(cx);
        }
        if let Some(find) = &find {
            let said = blocks.iter().enumerate().map(|(i, block)| {
                if hidden.is_some_and(|from| i >= from) { "".into() } else { super::find::said(block, &disclosed) }
            });
            find.update(cx, |find, cx| find.read(Scroller::List(self.meta.list.clone()), said, earlier, window, cx));
        }
        let conversation = list(self.meta.list.clone(), move |index, window, cx| {
            let Some(block) = blocks.get(index).filter(|_| hidden.is_none_or(|from| index < from)) else { return div().into_any_element() };
            let key = KEYS.wrapping_add(keys.get(index).copied().unwrap_or(index));
            let item = match own.get(&index) {
                Some(uuid) => {
                    let weak = entity.clone();
                    let revert = move |window: &mut Window, cx: &mut gpui::App| {
                        let _ = weak.update(cx, |this, cx| this.meta_revert(index, window, cx));
                    };
                    frontend_gpui::own_turn::own_turn(format!("meta-turn-{uuid}").into(), metrics.body, revert, window, cx, |button, window, cx| {
                        super::view::transcript_item_beside(&skin, block, index, key, &disclosed, &asks, &entity, metrics, dark, Some(button), window, cx)
                    })
                }
                None => super::view::transcript_item(&skin, block, index, key, &disclosed, &asks, &entity, metrics, dark, window, cx),
            };
            match &find {
                Some(find) => find.read(cx).mark(index, item, cx),
                None => item,
            }
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .pt(px(8.));
        let ask = self.meta.asks.first().map(|ask| {
            let red = frontend_gpui::theme::token("accent.red", cx).unwrap_or(theme.danger);
            let (shell, id) = (cx.entity().downgrade(), ask.id);
            let word = |key: &str, word: String, yes: bool| {
                let shell = shell.clone();
                super::tool_cards::ask_button(format!("meta-ask-{key}-{id}"), word, Some(yes), false, red, &theme, move |cx| {
                    let _ = shell.update(cx, |this, cx| this.meta_answer(id, yes, cx));
                })
            };
            column()
                .gap(px(8.))
                .mb(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .child(ask.question.clone())
                .child(super::tool_cards::ask_actions().child(word("yes", ask.button.clone(), true)).child(word("no", say("common.deny", &[]), false)))
        });
        let shown: Option<AnyElement> = match self.meta.shown.clone() {
            Shown::None => None,
            Shown::Setting(title) => Some(
                div()
                    .id("meta-setting")
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(onward(title, &theme))
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(None, window, cx)))
                    .into_any_element(),
            ),
            // (not while Settings, which has the same fields, is open over it)
            Shown::Access { capability, hosts } => {
                use frontend_gpui::host_pages::{HostPagesHost as _, HostPagesOps as _};
                let look = frontend_gpui::prefs_kit::Look::of(cx);
                let rows = if self.hp_open() { vec![] } else { self.access_rows(&hosts, &capability, look, cx) };
                (!rows.is_empty()).then(|| div().mb(px(6.)).child(frontend_gpui::prefs_kit::group(None, None, rows, look)).into_any_element())
            }
            // (Meta's changelog: its link, opening the app's changelog)
            Shown::Changelog => Some(
                div()
                    .id("meta-changelog")
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(onward(say("changelog.title", &[]), &theme))
                    .on_click(cx.listener(|this, _, _, cx| this.open_changelog(None, cx)))
                    .into_any_element(),
            ),
            // (Open <host>: New session's host is it from then on)
            Shown::Host(key) => {
                let name = self.res_host_name(&key);
                Some(
                    div()
                        .flex()
                        .child(
                            gpui_kit::button::ButtonVariants::primary(gpui_kit::button::Button::new("meta-open-host"))
                                .label(say("meta.open_item", &[("name", name.as_str().into())]))
                                // (only a host New session can start on: as GTK's pick_new_host)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.frame.new_hosts.iter().any(|h| h.remote == key) {
                                        this.pick_new_host(key.clone(), cx);
                                        this.refresh(cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                )
            }
            // (Move to Trash…: asked first, as the row's menu asks)
            Shown::Trash(item) => {
                let title = self.network.read(|app| app.session(&item).map(client_core::desktop::chat_title)).unwrap_or_default();
                let named = if title.is_empty() { say("common.untitled", &[]) } else { title };
                Some(
                    div()
                        .flex()
                        .child(
                            gpui_kit::button::ButtonVariants::danger(gpui_kit::button::Button::new("meta-trash"))
                                .label(format!("{}…", say("trash.move_title", &[("title", named.as_str().into())])))
                                .on_click(cx.listener(move |this, _, _, cx| this.ask_trash(item.clone(), &named, cx))),
                        )
                        .into_any_element(),
                )
            }
            Shown::Chats(items) => Some(
                column()
                    .gap(px(2.))
                    .children(items.into_iter().enumerate().map(|(i, item)| {
                        let title = self
                            .network
                            .read(|app| app.session(&item).map(client_core::desktop::chat_title))
                            .unwrap_or_default();
                        div()
                            .id(("meta-chat", i))
                            .px(px(10.))
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                            .child(div().truncate().child(title))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_chat(item.clone(), window, cx)))
                    }))
                    .into_any_element(),
            ),
        };
        // (over the box, while changes Meta made in the left bar aren't kept: how many, Keep and Undo; each call's own
        // on its card: meta_batch_controls)
        let unkept = self.meta.journal.pending_sidebar_turn();
        let actions = column().children((!unkept.is_empty()).then(|| {
            let ids: Vec<String> = unkept.iter().map(|a| a.id.clone()).collect();
            let kept = ids.clone();
            let summary = unkept.iter().map(|a| a.label.as_str()).collect::<Vec<_>>().join(" · ");
            let word = |id: &'static str, text: String| {
                div().id(id).px(px(10.)).py(px(4.)).rounded(px(6.)).cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.08))).child(text)
            };
            // (a faint bar: the accent's changes-bar-alpha, changes-bar-radius)
            row()
                .gap(px(8.))
                .items_center()
                .px(px(10.))
                .py(px(2.))
                .rounded(px(frontend_gpui::theme::number_or("changes-bar-radius", 8., cx)))
                .bg(theme.primary.opacity(frontend_gpui::theme::number_or("changes-bar-alpha", 0.12, cx)))
                .text_size(px(metrics.caption))
                .child(div().flex_1().min_w_0().truncate()
                    .child(format!("{} · {summary}", say("meta.changes", &[("n", client_core::copy::Arg::Number(1.))]))))
                .child(word("meta-keep-all", say("meta.keep", &[])).on_click(cx.listener(move |this, _, _, cx| {
                    this.meta.journal.keep(&kept);
                    cx.notify();
                })))
                .child(word("meta-undo-all", say("common.undo", &[])).on_click(cx.listener(move |this, _, _, cx| this.meta_undo_many(ids.clone(), true, cx))))
        }));
        // (its status bar, as a chat's: the working dots, its model, what it's cost, how much of its context)
        let chat = self.meta.chat();
        let (session, offered) = self.network.read(|app| {
            (chat.as_ref().and_then(|c| app.session(c)).cloned(), client_core::meta_settings::models(&self.area.settings, app))
        });
        let model = session
            .as_ref()
            .and_then(|s| s.model.clone().flatten())
            .unwrap_or_else(|| client_core::meta_settings::model(&self.area.settings));
        let named = client_core::meta_settings::entry(&model, &offered).map_or_else(|| client_core::models::unlisted_name(&model), |m| m.label.clone());
        let dots = self.network.read(|app| self.meta.dots.borrow_mut().read(app, chat.as_ref(), self.meta.call_running));
        self.tick_dots(dots, cx);
        let context = session.as_ref().and_then(|s| s.context.clone().flatten());
        let status = row()
            .h(px(26.))
            .gap(px(12.))
            .px(px(2.))
            .text_size(px(metrics.caption))
            .text_color(theme.muted_foreground)
            // (Rotate, as a Bot rotates: a new conversation, this one kept; first, at the left)
            .child(
                div()
                    .id("meta-rotate")
                    .px(px(6.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    .child(say("sidebar.rotate", &[]))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("meta.rotate_tip", &[])).build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.meta_rotate(cx))),
            )
            .child(frontend_gpui::ui::dots_row(dots, cx))
            .child(
                row().flex_1().min_w_0().gap(px(4.))
                    .children(frontend_gpui::model_palette::icon(&model, &named, 14.).map(|i| i.text_color(theme.muted_foreground)))
                    .child(div().min_w_0().truncate().child(named)),
            )
            .child(
                div()
                    .id("meta-cost")
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("status_bar.cost_tip", &[])).build(window, cx))
                    .child(client_core::chat::cost_text(self.meta.spent, Some(&model))),
            )
            .child(super::view::context_meter(context.as_ref(), Some(&model), "meta-context-meter", metrics, cx));
        // (what's on its way to it, under what it's said: outgoing.rs)
        let (said, last) = (self.outgoing_meta_blocks(), self.meta.blocks.len());
        let going = {
            let (skin, disclosed) = (Rc::clone(&self.skin), self.disclosed.clone());
            let (asks, entity) = (Rc::new(self.meta_asks()), cx.entity().downgrade());
            column().w_full().flex_shrink_0().children(said.into_iter().enumerate().map(|(i, block)| {
                super::view::transcript_item(&skin, &block, last, super::view::SAID_KEYS + KEYS + i, &disclosed, &asks, &entity, metrics, dark, window, cx)
            }).collect::<Vec<_>>())
        };
        column()
            .flex_1()
            .when(self.quad.is_none(), |el| el.rounded(px(4.)).border_1().border_color(theme.border))
            .bg(theme.list)
            .overflow_hidden()
            .children(self.meta.find.clone())
            // (a selection across its text, as the chat's: chat_select.rs, on Meta's while its page is shown)
            .child(
                div()
                    .id("meta-transcript")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    // (its rows inset as the chat's are, each by its own margin (transcript_item): none again here,
                    // or its sides were twice the chat's)
                            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, ev, window, cx| this.chat_sel_down(ev, window, cx)))
                    .on_mouse_move(cx.listener(|this, ev, window, cx| this.chat_sel_move(ev, window, cx)))
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, ev, _, cx| this.chat_sel_up(ev, cx)))
                    .relative()
                    .child(self.with_pinned(conversation.into_any_element(), None, metrics.body, cx))
                    .children(self.keep_sel_ends(window)),
            )
            .children(unplaced)
            .child(going)
            .child(column()
                .flex_shrink_0().w_full().px(px(10.)).pt(px(4.))
                .children(shown)
                .children(ask)
                .child(actions)
                .when_some(self.meta.note.clone(), |el, note| {
                    el.child(div().text_size(px(metrics.caption)).text_color(theme.danger).child(note))
                })
                // (the forms Meta brought up and still open, pinned over its box: meta_forms.rs)
                .when(self.voice.drawer_frame.is_none(), |el| {
                    el.children(self.meta_forms_pinned(cx)).child(self.meta_composer(window, cx))
                })
                .child(status))
            .into_any_element()
    }
}

/// fut polled inside the runtime's context (the app's thread isn't: what a call makes there, a timer or a connection,
/// needs it), on this thread, as its Env's window needs.
async fn entered<F: std::future::Future>(runtime: &tokio::runtime::Runtime, fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    std::future::poll_fn(|cx| {
        let _inside = runtime.enter();
        fut.as_mut().poll(cx)
    })
    .await
}

impl Shell{
    fn meta_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.caption(true);
        if prompt != self.meta.shown_hint {
            self.meta.shown_hint = prompt.to_owned();
            let hint = if prompt.is_empty() {
                say("meta.send_tip", &[("model", "Meta".into()), ("shortcut", message_box::send_key().into())])
                    .lines().next().unwrap_or_default().to_owned()
            } else { String::new() };
            self.meta.input.update(cx, |input,cx| {
                input.set_placeholder(hint, window, cx);
            });
        }
    }

    pub(super) fn meta_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.meta_hint(window, cx);
        let reply = self.meta.blocks.iter().rev().find_map(|block| match block.as_ref() {
            ChatBlock::Reply(text) => Some(text.clone()),
            _ => None,
        });
        use gpui::{Animation, AnimationExt, relative};
        let theme = cx.theme().clone();
        // (what's on its way to it, from the moment it's sent, dictation going on for the next or not; else what it's at)
        let prompt = self.outgoing_meta().unwrap_or(self.meta.pending.text()).to_owned();
        let working = !prompt.is_empty();
        let show_prompt = working && !(self.voice.meta && self.voice.call.is_some());
        // (dictation going on for the next: its box, and its words, under the one on its way)
        let on = self.voice.dictating_into(None, true);
        let line = if show_prompt {
            let session = self.meta.chat().filter(|_| !self.meta.starting);
            row().w_full().h(px(38.)).gap(px(8.))
                .child(div().flex_1().min_w_0().truncate().text_color(theme.muted_foreground)
                    .child(prompt))
                .child(div().id("meta-shell-stop").size(px(28.)).flex_shrink_0().flex().items_center()
                    .justify_center().rounded(px(8.)).text_color(theme.danger)
                    .child(super::view::tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("composer.stop", &[])).build(window, cx))
                    .when(session.is_none(), |el| el.opacity(0.4))
                    .when_some(session, |el, chat| el.cursor_pointer().hover(|s| s.bg(theme.danger.opacity(0.15)))
                        .on_click(cx.listener(move |this, _, _, cx| this.interrupt_turn(chat.clone(), cx)))))
                .into_any_element()
        } else {
            self.meta_composer(window, cx)
        };
        let next = (show_prompt && on).then(|| self.meta_composer(window, cx));
        // (its conversation isn't in sight here: whatever it asks to run, over the forms)
        let mut forms = self.unplaced_ask_cards(&self.meta_asks(), &[], Metrics::of(&self.package), cx);
        forms.extend(self.meta_forms_pinned(cx));
        let echo = if !working && forms.is_empty() {
            reply.map(|text| self.meta_echo(text, window, cx))
        } else {
            None
        };
        // (kept still: a whole line, not a quarter of one)
        let still = cx.reduce_motion();
        column()
            .w_full()
            .flex_shrink_0()
            .relative()
            .when(working, |shell| {
                // Animation belongs to the drawer, so hiding it cancels the pulse.
                shell.child(div().absolute().top_0().left_0().w_full().h(px(2.)).overflow_hidden()
                    .bg(theme.primary.opacity(0.12))
                    .child(div().absolute().h_full().w(relative(if still { 1. } else { 0.25 })).bg(theme.primary)
                        .with_animation("meta-shell-progress", Animation::new(std::time::Duration::from_millis(1500)).repeat().with_max_fps(30.),
                            |bar, t| bar.left(relative(0.375 * (1. - (t * std::f32::consts::TAU).cos()))))))
            })
            .px(px(12.))
            .pt(px(12.))
            .pb(px(12.))
            .gap(px(4.))
            .when(!forms.is_empty(), |shell| shell.child(column().id("meta-shell-forms")
                .w_full().max_h(window.viewport_size().height * 0.4).overflow_y_scroll()
                .children(forms.into_iter().map(|form| div().flex_shrink_0().child(form)))))
            .children(echo)
            .child(row().w_full().gap(px(8.))
                // The composer has its own wrench. A pending prompt replaces it.
                .when(show_prompt, |row| row.child(
                    div().flex_shrink_0().text_color(theme.primary).child(say("meta_settings.title", &[]))
                ))
                .child(div().flex_1().min_w_0().child(line)))
            .children(next)
            .into_any_element()
    }

    /// Meta's last reply over the shell's box: up to three lines, room above it, the rest behind Show more (a new
    /// reply three lines again).
    fn meta_echo(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.meta.echo.0 != text {
            self.meta.echo = (text.clone(), false);
        }
        let open = self.meta.echo.1;
        let long = text.lines().count() > 3 || text.chars().count() > 280;
        let theme = cx.theme().clone();
        column()
            .mt(px(8.))
            .mb(px(6.))
            .gap(px(2.))
            // (formatted as the chat's replies are, Markdown and all; three lines of it till Show more)
            .child({
                let lines = f32::from(window.line_height()) * 3.;
                div()
                    .when(!open, |el| el.max_h(px(lines)).overflow_hidden())
                    .child(gpui_kit::text::TextView::markdown("meta-echo", text, window, cx).selectable(true))
            })
            .when(long, |el| {
                el.child(
                    div()
                        .id("meta-echo-more")
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .child(say(if open { "inbox.show_less" } else { "git.show_more" }, &[]))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.meta.echo.1 = !this.meta.echo.1;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    pub(super) fn meta_composer(&self, window: &mut Window, cx:&mut Context<Self>)->AnyElement{
        let active=self.voice.meta && self.voice.call.is_some();
        let stop=active && self.voice.controls.stopping;
        let hearing=active && self.voice.call.as_ref().is_some_and(|c|c.hearing());
        let theme = cx.theme().clone();
        let ink = if self.receiving(true) { theme.primary } else { theme.muted_foreground };
        let icon = "adwaita/audio-input-microphone-symbolic.svg";
        let (side, _) = composer_corner::sizes(cx);
        let button = |id: &'static str| div().id(id).size(px(side)).flex_shrink_0()
            .flex().items_center().justify_center().rounded(px(8.)).cursor_pointer();
        let plus = button("meta-files")
            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
            .child(super::view::tinted("adwaita/list-add-symbolic.svg", theme.foreground))
            .on_click(cx.listener(|_,_,window,cx|{
                let paths=cx.prompt_for_paths(gpui::PathPromptOptions{files:true,directories:false,multiple:true,prompt:None});
                cx.spawn_in(window,async move |weak,cx|{
                    if let Ok(Ok(Some(paths)))=paths.await {
                        let _=weak.update_in(cx,|this,window,cx|{
                            this.meta.input.update(cx, |input, cx| message_box::name_files(input, &paths, window, cx));
                        });
                    }
                }).detach();
            }));
        let hold = self.hold_hint(true, cx);
        let dictating = self.voice.dictating_meta && self.voice.dictation.as_ref().is_some_and(|d| d.listening());
        let send = !self.meta.input.read(cx).value().trim().is_empty() && !dictating && hold.is_none();
        let mic = baude_voice::MicPlacement::composer(active || dictating || (self.voice.menu && self.voice.pick_meta), send || stop, hold.is_some());
        let submit = send.then(|| {
            button("meta-send")
                .bg(theme.foreground.opacity(0.1))
                .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                .child(super::view::tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(|this, _, window, cx| this.meta_send(window, cx)))
        });
        let cancel = stop.then(|| button("meta-stop").bg(theme.danger.opacity(0.22))
            .child(super::view::tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger))
            .on_click(cx.listener(|this,_,_,cx|this.voice_cancel(cx))));
        let talk = (mic != baude_voice::MicPlacement::Hidden).then(|| {
            button("meta-mic")
                .bg(ink.opacity(0.14))
                .hover(move |s| s.bg(ink.opacity(0.22)))
                .opacity(if hearing { self.voice.controls.pulse(cx.reduce_motion()) } else { 1. })
                .child(super::view::tinted(icon, ink))
                .on_mouse_down(gpui::MouseButton::Left,cx.listener(|this,_,w,cx|this.voice_press(true,w,cx)))
                .on_mouse_up(gpui::MouseButton::Left,cx.listener(|this,_,_,_|this.voice_release()))
                .on_mouse_up_out(gpui::MouseButton::Left,cx.listener(|this,_,_,_|this.voice_release()))
                .relative().when(self.voice.menu && self.voice.pick_meta,|el|el.child(div().absolute().bottom(px(30.)).right_0().child(
                    gpui::deferred(gpui_kit::anchored().anchor(gpui::Anchor::BottomRight).snap_to_window_with_margin(px(8.)).child(self.voice_picker(cx))).with_priority(2)
                )))
                .on_click(cx.listener(move|this,_,_,cx|{
                    if this.voice.held{this.voice.held=false;return}
                    if active || dictating {this.voice_click(cx)}else{this.start_voice(true,cx)}
                }))
        });
        let fill = frontend_gpui::theme::token_or("baude.meta-composer", theme.muted, cx);
        let corner = Corner::default().line(window.rem_size() * 1.25).button(Some(plus)).chip(hold).button(submit).button(talk).button(cancel);
        row().relative().w_full().gap(px(6.)).pl(px(10.)).pr(px(4.)).py(px(4.))
            .rounded(px(Metrics::of(&self.package).composer))
            .border_1().border_color(frontend_gpui::theme::token_or("baude.rule", theme.input, cx)).bg(fill)
            .child(super::view::tinted("baude/baude-meta-symbolic.svg", theme.muted_foreground))
            // (dictated into: Enter sends what's in it, as in the chat's box)
            .child(message_box::keys(div().flex_1().min_w_0().capture_action(cx.listener(|this, enter: &gpui_kit::input::Enter, window, cx| {
                let again = this.enter_again();
                // (an input method's Enter commits its text: the box's own keys see to it)
                if !enter.secondary && !this.meta.input.read(cx).is_composing() && this.enter_sends_dictated(again, window, cx) {
                    cx.stop_propagation();
                }
            })), &self.meta.input, |this: &mut Self, window, cx| this.meta_send(window, cx), cx).child(
                self.voice_field(true, &corner, window, cx)))
            .child(corner.over(cx))
            .into_any_element()
    }
}

/// A Meta call's Keep and Undo on its card: a view of its own, drawn as the window lays out.
pub(super) struct BatchSlot {
    shell: gpui::WeakEntity<Shell>,
    key: String,
    /// Its card's call's id: its buttons' own.
    card: String,
}

impl gpui::Render for BatchSlot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (key, card) = (self.key.clone(), self.card.clone());
        self.shell
            .update(cx, |shell, cx| shell.meta_batch_controls(&key, &card, cx))
            .ok()
            .flatten()
            .unwrap_or_else(|| div().into_any_element())
    }
}

thread_local! {
    static BATCHES: RefCell<std::collections::HashMap<(gpui::EntityId, String), gpui::Entity<BatchSlot>>> = RefCell::default();
}

/// The controls for a Meta call's card (an mcp__app__ tool's), by its call's key; none for another tool's.
pub(super) fn batch_slot(tool: &client_core::history::ToolCall, shell: &gpui::WeakEntity<Shell>, cx: &mut gpui::App) -> Option<gpui::Entity<BatchSlot>> {
    if !tool.name.starts_with("mcp__app__") {
        return None;
    }
    let key = meta::call_key(&tool.name, &tool.input);
    // (none for a call that changed nothing: no room taken on its line)
    if shell.upgrade()?.read(cx).meta.journal.batch(&key).is_empty() {
        return None;
    }
    // (a card's own: two calls alike each theirs, the journal's batch the same)
    Some(BATCHES.with_borrow_mut(|b| {
        b.entry((shell.entity_id(), tool.id.clone()))
            .or_insert_with(|| gpui::AppContext::new(cx, |_| BatchSlot { shell: shell.clone(), key, card: tool.id.clone() }))
            .clone()
    }))
}

impl Shell {
    /// Ctrl+M from anywhere in the window (P167-1): Meta shown, the keys in its box; or, when
    /// it's showing with nothing over it, closed (close_meta), back to what was shown before it (the chat's tabs or the
    /// Inbox), the keys, if they were in Meta, back where they were.
    pub(super) fn toggle_meta(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.aside == Some(super::Aside::Meta) && !self.lightbox_over(window) {
            let (inbox, focus) = self.meta_back.take().unwrap_or((false, None));
            let in_meta = gpui::Focusable::focus_handle(self.meta.input.read(cx), cx).contains_focused(window, cx);
            self.aside = None;
            self.view.inbox_open = inbox;
            if in_meta {
                match focus {
                    Some(focus) => window.focus(&focus, cx),
                    None if !inbox => self.focus_box = true,
                    None => {}
                }
            }
            cx.notify();
            return;
        }
        // (what's over the chat put away first: the large picture, the @ and / lists (show_meta))
        self.lightbox_left(None);
        self.at_list = None;
        self.slash_list = None;
        let focus = window.focused(cx);
        self.show_aside(super::Aside::Meta, cx);
        if let Some((_, kept)) = self.meta_back.as_mut() {
            *kept = focus;
        }
        self.meta.input.update(cx, |i, cx| i.focus(window, cx));
    }
}
