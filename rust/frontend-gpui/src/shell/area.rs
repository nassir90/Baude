//! What the GPUI window keeps for Settings, ☰ and the app's dialogs: settings.json (followed live), the dialogs
//! open over the window (a stack), toasts, the drop-down open, and each page's state (client-core's models), with
//! the host asks they make. Drawn by settings_view, host_pages, app_dialogs and main_menu.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    access_rules,
    connection::Client,
    feedback, host_ask,
    host_filter::{self, HostChoice},
    state::{Settings, SettingsFile},
    subscriptions::{HostSubs, SignInCard},
    telemetry_page::Telemetry,
};
use gpui::{AppContext, Context, Entity, Window};
use gpui_kit::input::InputState;

use super::Shell;

/// Settings' pages, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Subscriptions,
    Dependencies,
    Telemetry,
    Access,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::General,
        Page::Subscriptions,
        Page::Dependencies,
        Page::Telemetry,
        Page::Access,
    ];

    pub fn of(name: &str) -> Page {
        match name {
            "subscriptions" => Page::Subscriptions,
            "dependencies" => Page::Dependencies,
            "telemetry" => Page::Telemetry,
            "access" => Page::Access,
            _ => Page::General,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::General => "emblem-system-symbolic",
            Page::Subscriptions => "system-users-symbolic",
            Page::Dependencies => "package-x-generic-symbolic",
            Page::Telemetry => "document-open-recent-symbolic",
            Page::Access => "dialog-password-symbolic",
        }
    }

    pub fn title(self) -> String {
        use client_core::copy::say;
        say(
            match self {
                Page::General => "subscriptions.general",
                Page::Subscriptions => "subscriptions.title",
                Page::Dependencies => "deps.title",
                Page::Telemetry => "telemetry.title",
                Page::Access => "access.title",
            },
            &[],
        )
    }
}

/// An alert's response.
#[derive(Clone)]
pub struct Choice {
    pub id: &'static str,
    pub label: String,
    pub kind: super::prefs_kit::Response,
}

impl Choice {
    pub fn plain(id: &'static str, label: String) -> Self {
        Self { id, label, kind: super::prefs_kit::Response::Plain }
    }

    pub fn destructive(id: &'static str, label: String) -> Self {
        Self { id, label, kind: super::prefs_kit::Response::Destructive }
    }
}

/// What's open over the window.
pub enum Overlay {
    Settings,
    /// ⌘K (palette.rs: its state is the shell's palette).
    Palette,
    /// ⌘⇧F (transcript_search.rs: its state is the shell's transcript_search).
    TranscriptSearch,
    Changelog {
        commit: Option<String>,
        all: bool,
    },
    Mesh,
    Feedback,
    MarkRegions {
        at: usize,
        then_feedback: bool,
        drag: Option<(f32, f32, f32, f32)>,
    },
    WaitingFor {
        host: Option<String>,
        initial: Option<client_core::wire::types::RestartState>,
        own: Vec<String>,
    },
    BotSettings {
        host: String,
        session: String,
        name: Entity<InputState>,
        picture: Option<Vec<u8>>,
        picked: Option<Vec<u8>>,
        is_bot: bool,
    },
    ChatAccess {
        host: String,
        session: String,
        title: String,
        state: Option<access_rules::State>,
    },
    /// Add Subscription's kind chooser: the host picked (index into hosts_here).
    AddKind {
        host: usize,
    },
    /// An Add account, Rename, Replace Token or Sign In Again form.
    AccountForm(AccountForm),
    /// Add/Replace/Remove OpenRouter on a host (BaudeInternal#655).
    OpenRouter(OpenRouterForm),
    /// An update's confirmation (BaudeInternal#701): the version Update to offered.
    Update(client_core::app_update::Ready),
    /// Bookmark… on a chat's selection (BaudeInternal#621): the passage, the note, the Bot it goes to.
    Bookmark(super::bookmarks::Bookmarking),
    /// Circumvent's model picker (BaudeInternal#632): the chat whose permission (request) is handed to a chat on the
    /// model picked.
    Circumvent {
        chat: client_core::state::HostItem,
        request: String,
    },
    /// A plain alert: heading, body, responses; what each does is its action's (alert_answered).
    Alert {
        id: &'static str,
        heading: String,
        body: Option<String>,
        choices: Vec<Choice>,
        action: AlertAction,
    },
    /// A host group's editor (Access).
    GroupEditor {
        host: HostChoice,
        old: Option<String>,
        name: Entity<InputState>,
        picked: Vec<String>,
    },
    /// A chat's row's Rename…: its chat, whether it's a Bot's name, the entry.
    RowRename {
        item: client_core::state::HostItem,
        bot: bool,
        name: Entity<InputState>,
    },
    /// Add Host…: another machine's host by where ssh goes (windowremote.ask_add_host), its entry.
    AddHost { name: Entity<InputState> },
    /// Open a folder on another host (windowremote.ask_host_folder): its host, the chat it moves (none: its New
    /// session), the path's entry, the host's home, the folder listed and its folders shown, the listing's number.
    HostFolder {
        host: String,
        item: Option<client_core::state::HostItem>,
        entry: Entity<InputState>,
        home: String,
        dir: String,
        rows: Vec<String>,
        asked: u64,
    },
    /// Rename Group… (a group right-clicked in the Groups filter): its name, the entry.
    RenameGroup {
        old: String,
        name: Entity<InputState>,
    },
    /// Move to Group's New Group…: the chat put in it, if one's given; the entry.
    NewGroup {
        chat: Option<String>,
        name: Entity<InputState>,
    },
    /// ☰ → Mesh's Rename: the host's key, its entry.
    MeshRename {
        key: String,
        entry: Entity<InputState>,
    },
}

pub struct AccountForm {
    pub host: HostChoice,
    pub kind: FormKind,
    pub provider: String,
    pub source: client_core::subscriptions::Source,
    pub name: Entity<InputState>,
    pub text: Entity<InputState>,
    pub status: Option<String>,
    pub busy: bool,
    pub card: Option<SignInCard>,
    pub sign_in: Option<Arc<tokio::sync::Mutex<client_core::subscriptions::SignIn>>>,
    pub code: Entity<InputState>,
    pub account: Option<client_core::wire::types::Account>,
}

pub struct OpenRouterForm {
    pub host: HostChoice,
    pub key: Entity<InputState>,
    pub _change: gpui::Subscription,
    pub on: bool,
    pub status: Option<String>,
    pub busy: bool,
}

#[derive(Clone, Debug)]
pub enum AlertAction {
    /// ☰ → Kubernetes' Delete or Force delete, asked first: the pod, and the cluster and host it was asked on.
    KubeDelete {
        name: String,
        namespace: String,
        context: String,
        server: String,
        host: String,
        force: bool,
    },
    /// ☰ → Docker's Remove…, asked first: the row, and the context and host it was asked on.
    DockerRemove {
        id: String,
        context: String,
        host: String,
    },
    /// Ongoing Feedback's Merge or Discard, asked first (fixes_page).
    Fixes {
        what: &'static str,
    },
    RemoveAccount {
        host: String,
        remote: String,
        id: String,
    },
    RemoveHost {
        key: String,
    },
    Quit,
    /// A Bot's Rotate (or Demote) asked again past what it's running in the background.
    /// What's running is listed under it as the Processes page draws it (BaudeInternal#616); asked: those whose Stop
    /// was clicked (their Stop gone).
    RotateAnyway {
        item: client_core::state::HostItem,
        demote: bool,
        asked: std::collections::BTreeSet<String>,
    },
    /// Chats moved to their hosts' trash.
    Trash {
        items: Vec<client_core::state::HostItem>,
    },
    /// The Inbox's Dismiss All or Dismiss Selected, asked first (BaudeInternal#665); quiet: their askers not told.
    DismissMany {
        asks: Vec<client_core::state::HostItem>,
        quiet: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormKind {
    Add,
    Rename,
    Token,
    SignInAgain,
}

pub struct Toast {
    pub text: String,
    pub at: Instant,
    pub secs: u64,
    pub button: Option<(String, ToastAction)>,
}

#[derive(Clone)]
pub enum ToastAction {
    OpenUrl(String),
    OpenFolder(std::path::PathBuf),
    WaitingFor(String),
    /// Delete Group's Undo: the groups as they were.
    /// (and whether the Groups filter picked it)
    RestoreGroups(client_core::row_menu::GroupsBefore, bool),
}

/// One host's access rows (Settings → Access).
pub struct AccessHost {
    pub host: HostChoice,
    pub state: Option<access_rules::State>,
    pub error: Option<String>,
    /// Each rule's pills as shown (a change of its own drawn at once).
    pub keys: BTreeMap<String, Vec<String>>,
}

pub struct DepsHost {
    pub host: HostChoice,
    pub reply: Option<Result<client_core::wire::types::DepsReply, String>>,
}

pub struct Area {
    /// Settings' page's scroll (a scene's settings:PAGE:end scrolls it to its end, for a shot of its last rows).
    pub settings_scroll: gpui::ScrollHandle,
    pub file: Option<SettingsFile>,
    pub settings: Settings,
    pub overlays: Vec<Overlay>,
    pub toasts: Vec<Toast>,
    pub drop: Option<String>,
    pub page: Page,
    pub subs: Vec<HostSubs>,
    pub subs_listed: Option<Instant>,
    pub deps: Vec<DepsHost>,
    pub deps_asked: Option<Instant>,
    pub deciders: Option<Result<client_core::wire::types::DecidersReply, String>>,
    pub decider_name: Option<Entity<InputState>>,
    pub decider_url: Option<Entity<InputState>>,
    /// A decider added: its name's box emptied as the page's next drawn (GTK's).
    pub decider_added: bool,
    pub telemetry: Telemetry,
    /// A Telemetry switch's change asked, its answer not in yet: its row greyed meanwhile (GTK's).
    pub telemetry_pending: Option<&'static str>,
    pub telemetry_host: Option<HostChoice>,
    pub access: Vec<AccessHost>,
    /// The access field being typed in: (host key, rule), and its text.
    pub access_typing: Option<(String, String)>,
    /// Each Access field's fold as last measured (by its host and rule): the width it was measured at, and how many
    /// of its pills go on its one line before "<n> more" (accessview's place), of how many it had.
    pub access_fold: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, (f32, usize, usize)>>>,
    pub access_text: Option<Entity<InputState>>,
    /// The offer picked by ↑ ↓ in an Access field's list (None: the first, once something's typed; GTK's).
    pub access_pick: Option<usize>,
    /// What was typed in the Access field when its pick was made (a change forgets the pick, as GTK's list redrawn).
    pub access_typed: String,
    pub feedback_note: Option<Entity<InputState>>,
    pub themes: Option<client_core::wire::types::ThemesReply>,
    pub scene: Option<(String, Instant)>,
    pub menu_usage: Option<(
        client_core::main_menu::UsageTarget,
        client_core::main_menu::UsageRow,
        Instant,
    )>,
    pub maximised: Option<(bool, bool)>,
    pub ticking: bool,
    pub recorder: client_core::telemetry_events::Recorder,
}

impl Default for Area {
    fn default() -> Self {
        let file = SettingsFile::open_default().ok();
        let settings = file.as_ref().map(SettingsFile::current).unwrap_or_default();
        Self {
            settings_scroll: gpui::ScrollHandle::default(),
            file,
            settings,
            overlays: vec![],
            toasts: vec![],
            drop: None,
            page: Page::General,
            subs: vec![],
            subs_listed: None,
            deps: vec![],
            deps_asked: None,
            deciders: None,
            decider_name: None,
            decider_url: None,
            decider_added: false,
            telemetry: Telemetry::new(),
            telemetry_pending: None,
            telemetry_host: None,
            access: vec![],
            access_typing: None,
            access_fold: Default::default(),
            access_text: None,
            access_pick: None,
            access_typed: String::new(),
            feedback_note: None,
            themes: None,
            scene: None,
            menu_usage: None,
            maximised: None,
            ticking: false,
            recorder: client_core::telemetry_events::Recorder::new("baude"),
        }
    }
}

thread_local! {
    pub static DRAFT: std::cell::RefCell<feedback::Draft> = std::cell::RefCell::new(feedback::Draft::default());
}

impl Shell {
    /// settings.json followed: what another app (or this) writes is taken, and the window drawn again.
    pub(super) fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.area.file.as_ref() else {
            return;
        };
        let mut changes = file.subscribe();
        cx.spawn(async move |weak, cx| {
            while changes.changed().await.is_ok() {
                let settings = changes.borrow_and_update().clone();
                if weak
                    .update(cx, |this, cx| {
                        this.area.settings = settings;
                        this.settings_changed(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // (the code font Settings has, set up as the app starts: a change is the next start's)
        let font = super::dialogs_running_font();
        gpui_kit::Theme::global_mut(cx).mono_font_family = font.into();
        feedback::keep_filing();
        self.tick_area(cx);
    }

    /// A turn sent in the chat open (telemetryview.Recorder.turn_sent).
    pub(super) fn telemetry_turn_sent(&mut self, cx: &mut Context<Self>) {
        let chat = self.view.selected_chat.clone().and_then(|item| {
            let id = self.network.read(|app| {
                app.hosts
                    .remotes
                    .get(&item.host)
                    .and_then(|r| r.info.as_ref())
                    .map(|i| i.id.clone())
            })?;
            Some((id, item.id))
        });
        if let Some(chat) = chat {
            self.area.recorder.turn_sent(&chat);
            self.telemetry_look(true, cx);
        }
    }

    /// Telemetry's chat events as the window changes (telemetryview.Recorder.look), told to this machine's host
    /// while it collects.
    pub(super) fn telemetry_look(&mut self, window_active: bool, cx: &mut Context<Self>) {
        let Some(here) = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        }) else {
            return;
        };
        let (on, pid) = self.network.read(|app| {
            let info = app.hosts.remotes.get(&here).and_then(|r| r.info.as_ref());
            (
                info.and_then(|i| i.telemetry.as_ref()).is_some_and(|t| t.on),
                info.and_then(|i| i.pid.as_ref())
                    .and_then(client_core::wire::Integer::as_i64),
            )
        });
        let chat = self.view.selected_chat.clone().and_then(|item| {
            let id = self.network.read(|app| {
                app.hosts
                    .remotes
                    .get(&item.host)
                    .and_then(|r| r.info.as_ref())
                    .map(|i| i.id.clone())
            })?;
            Some((id, item.id))
        });
        let front = chat.clone().filter(|_| window_active);
        let hello = self.area.recorder.heard(on, pid);
        self.area
            .recorder
            .look(&chat.into_iter().collect::<Vec<_>>(), front.as_ref());
        if !self.area.recorder.on {
            return;
        }
        let Some(msg) = self.area.recorder.message(hello) else {
            return;
        };
        let m = msg.clone();
        self.call_host::<_, client_core::wire::types::TelemetryKept>(
            &here,
            msg,
            cx,
            move |this, reply, _| {
                if reply.is_err() {
                    this.area.recorder.give_back(&m);
                }
            },
        );
    }

    /// One change kept in settings.json.
    pub(super) fn save_setting(&mut self, change: impl FnOnce(&mut Settings)) {
        if let Some(file) = self.area.file.as_ref() {
            if let Err(error) = file.update(change) {
                eprintln!("baude: settings.json: {error}");
            }
            self.area.settings = file.current();
        }
    }

    /// The hosts there are to pick (Hosts filter), this machine's first.
    pub(super) fn hosts_here(&self) -> Vec<HostChoice> {
        self.network.read(host_filter::hosts_here)
    }

    /// The host picked beside New session, as the filter's key.
    pub(super) fn picked_host_key(&self) -> String {
        let here = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        });
        host_filter::default_key(self.new_host.as_deref(), here.as_deref())
    }

    pub(super) fn picked_host(&self) -> HostChoice {
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        host_filter::chosen(&self.hosts_here(), self.new_host.as_deref(), here.as_deref())
    }

    pub(super) fn client_for(&self, remote: &str) -> Option<Client> {
        self.network.client(remote)
    }

    /// Send a typed wire request to a host; `then(this, Result<R, String>)` runs on the window's thread.
    pub(super) fn call_host<
        Q: client_core::wire::Message + Send + Sync + 'static,
        R: client_core::wire::Message + Send + 'static,
    >(
        &mut self,
        remote: &str,
        request: Q,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<R, String>, &mut Context<Self>) + 'static,
    ) {
        let client = self.client_for(remote);
        let task = self
            .runtime
            .spawn(async move { host_ask::call::<Q, R>(client, &request).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                then(this, reply, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_with(text, None, 3, cx);
    }

    pub(super) fn toast_with(
        &mut self,
        text: impl Into<String>,
        button: Option<(String, ToastAction)>,
        secs: u64,
        cx: &mut Context<Self>,
    ) {
        self.area.toasts.push(Toast {
            text: text.into(),
            at: Instant::now(),
            secs,
            button,
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(secs))
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.area
                    .toasts
                    .retain(|t| t.at.elapsed() < Duration::from_secs(t.secs));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, cx: &mut Context<Self>) {
        match self.area.overlays.pop() {
            Some(Overlay::Palette) => self.palette = None,
            Some(Overlay::TranscriptSearch) => self.transcript_search = None,
            _ => {}
        }
        // (its field had the focus, likely: the chat's box given it back, never left on what's gone (focus_drawn))
        self.focus_box = true;
        self.area.drop = None;
        cx.notify();
    }

    /// An input made for a dialog, with its placeholder and first text.
    pub(super) fn input(
        &self,
        placeholder: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let (placeholder, text) = (placeholder.to_owned(), text.to_owned());
        cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder);
            state.set_value(text, window, cx);
            state
        })
    }

    /// A Rename box (BaudeInternal#692): its name in it all selected, and focused, so typing replaces it and Enter
    /// renames; focused again as the next frame's drawn, the click that opened it (a menu's) done with by then.
    pub(super) fn rename_entry(
        &self,
        placeholder: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let entry = self.input(placeholder, text, window, cx);
        entry.update(cx, |s, cx| {
            s.select_all_text(cx);
            s.focus(window, cx);
        });
        let again = entry.clone();
        window.on_next_frame(move |window, cx| {
            again.update(cx, |s, cx| s.focus(window, cx))
        });
        entry
    }

    /// A scene's --open, once the window's ready: what it names opened, the ready file written once it's settled.
    pub(super) fn area_ready(
        &mut self,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((what, _)) = self.area.scene.clone() else {
            let _ = std::fs::write(path, b"ready\n");
            return;
        };
        self.open_scene(&what, window, cx);
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(9)).await;
            let _ = std::fs::write(path, b"ready\n");
        })
        .detach();
    }

    /// The tick pages that read again run on while they're shown (Subscriptions' usage every 30 s, Telemetry's
    /// machine every 5 s, Mesh and Waiting For as their hosts change).
    pub(super) fn tick_area(&mut self, cx: &mut Context<Self>) {
        if self.area.ticking {
            return;
        }
        self.area.ticking = true;
        cx.spawn(async move |weak, cx| {
            let mut n: u64 = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                n += 1;
                let alive = weak
                    .update(cx, |this, cx| {
                        let settings_open =
                            matches!(this.area.overlays.first(), Some(Overlay::Settings));
                        if settings_open
                            && this.area.page == Page::Telemetry
                            && n % client_core::telemetry_page::REFRESH_S == 0
                        {
                            this.telemetry_tick(cx);
                        }
                        if settings_open
                            && this.area.page == Page::Subscriptions
                            && n % client_core::subscriptions::USAGE_S == 0
                        {
                            this.read_all_usage(cx);
                        }
                        if !this.area.overlays.is_empty() {
                            cx.notify();
                        }
                        if n % 2 == 0 {
                            let active = this
                                .window
                                .update(cx, |_, window, _| window.is_window_active())
                                .unwrap_or(false);
                            this.telemetry_look(active, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }
}
