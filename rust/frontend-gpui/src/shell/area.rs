//! What the GPUI window keeps for Settings, ☰ and the app's dialogs: settings.json (followed live), the dialogs
//! open over the window (a stack), toasts, the drop-down open, and each page's state (client-core's models), with
//! the host asks they make. Drawn by settings_view, host_pages, app_dialogs and main_menu.

use std::{
    time::{Duration, Instant},
};

use client_core::{
    access_rules,
    connection::Client,
    feedback,
    host_filter::{self, HostChoice},
    state::{Settings, SettingsFile},
};
use gpui::{Context, Entity, Window};
use gpui_kit::input::InputState;

use super::Shell;

pub use frontend_gpui::host_pages::Page;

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
        log: frontend_gpui::app_dialogs_ui::Changelog,
        all: bool,
    },
    Mesh,
    Feedback,
    /// Mark Regions over a feedback note's capture (which, and the drag: area.feedback.marking).
    MarkRegions,
    /// A host's restart: what it waits for, Restart and Force Restart, the restart paused meanwhile.
    Restart(client_core::restart_status::Shown),
    BotSettings {
        host: String,
        session: String,
        name: Entity<InputState>,
        picture: Option<Vec<u8>>,
        picked: Option<Vec<u8>>,
        is_bot: bool,
    },
    ChatAccess {
        request: std::sync::Arc<()>,
        host: String,
        session: String,
        title: String,
        state: Option<access_rules::State>,
    },
    /// Add Subscription's kind chooser: the host picked (index into hosts_here).
    /// Subscriptions' dialog (frontend_gpui::host_pages keeps it: Add Subscription's, OpenRouter's, an account's
    /// form, Remove's ask).
    SubDialog,
    /// An Add account, Rename, Replace Token or Sign In Again form.
    /// Add/Replace/Remove OpenRouter on a host (BaudeInternal#655).
    /// An update's confirmation (BaudeInternal#701): the version Update to offered.
    Update(client_core::app_update::Ready, bool),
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
    /// A host group's editor (Access's: frontend_gpui::host_pages keeps it).
    GroupEditor,
    /// A chat's row's Rename…: its chat, whether it's a Bot's name, the entry.
    RowRename {
        item: client_core::state::HostItem,
        bot: bool,
        original: String,
        name: Entity<InputState>,
    },
    /// Add Host…: another machine's host by where ssh goes, its entry.
    AddHost { name: Entity<InputState> },
    /// Open a folder on another host: its host, the chat it moves (none: its New
    /// session), the path's entry, the host's home, the folder listed and its folders shown, the listing's number.
    HostFolder {
        host: String,
        item: Option<client_core::state::HostItem>,
        /// Open starts a new chat there (the left bar's Open folder…), not the open chat moved.
        new_chat: bool,
        entry: Entity<InputState>,
        home: String,
        dir: String,
        /// The part of a name the folders listed begin with (folder_browser::listing_for's).
        part: String,
        rows: Vec<String>,
        /// The row Up and Down picked.
        picked: Option<usize>,
        /// Hidden folders shown (Ctrl+H).
        hidden: bool,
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

pub struct Toast {
    pub text: String,
    pub at: Instant,
    pub secs: u64,
    pub button: Option<(String, ToastAction)>,
    /// A host's restart paused for as long as it's up (after a restart dialog's See Thread): it stays till it's
    /// dismissed, or the restart's no longer waiting.
    pub pausing: Option<client_core::restart_status::Shown>,
}

/// A notice kept for the health light's Recent: when it was shown (seconds since 1970), its words, its button still
/// working.
pub struct Recent {
    pub at: f64,
    pub text: String,
    pub button: Option<(String, ToastAction)>,
}

/// How many notices Recent keeps.
pub const RECENT_MOST: usize = 30;

#[derive(Clone)]
pub enum ToastAction {
    OpenUrl(String),
    OpenFolder(std::path::PathBuf),
    WaitingFor(String),
    /// Settings, at Dependencies.
    OpenDependencies,
    /// Delete Group's Undo: the groups as they were.
    /// (and whether the Groups filter picked it)
    RestoreGroups(client_core::row_menu::GroupsBefore, bool, std::rc::Rc<std::cell::Cell<bool>>),
}

pub struct Area {
    /// Settings' page's scroll (a scene's settings:PAGE:end scrolls it to its end, for a shot of its last rows).
    pub settings_scroll: gpui::ScrollHandle,
    pub file: Option<SettingsFile>,
    pub settings: Settings,
    pub overlays: Vec<Overlay>,
    /// app_dialogs_ui::watch_restarts' number.
    pub restarts_watch: u64,
    pub toasts: Vec<Toast>,
    /// The notices shown lately, newest first, RECENT_MOST at most: the health light's Recent.
    pub recent: std::collections::VecDeque<Recent>,
    pub drop: Option<String>,
    /// Settings' host pages (frontend_gpui::host_pages): the page shown and each page's state.
    pub pages: frontend_gpui::host_pages::HostPages,
    /// Send Feedback's note, a capture pending, Mark Regions (frontend_gpui::feedback_ui).
    pub feedback: frontend_gpui::feedback_ui::FeedbackState,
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
            restarts_watch: 0,
            toasts: vec![],
            recent: Default::default(),
            drop: None,
            pages: Default::default(),
            feedback: Default::default(),
            themes: None,
            scene: None,
            menu_usage: None,
            maximised: None,
            ticking: false,
            recorder: client_core::telemetry_events::Recorder::new("baude"),
        }
    }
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
        feedback::keep_filing();
        self.tick_area(cx);
    }

    /// A turn sent in the chat open.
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

    /// Telemetry's chat events as the window changes, told to this machine's host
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
        let (said, pid) = self.network.read(|app| {
            let info = app.hosts.remotes.get(&here).and_then(|r| r.info.as_ref());
            (
                info.and_then(|i| i.telemetry.as_ref()).map(|t| t.on),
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
        // (counts kept only once the host's said telemetry's on, dropped as it says off; not before it's said)
        if let Some(on) = said {
            client_core::counters::set_on(on);
        }
        let on = said.unwrap_or(false);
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

    pub(super) fn picked_host(&self) -> HostChoice {
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        host_filter::chosen(&self.hosts_here(), self.picked_new_host().as_deref(), here.as_deref())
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
        // (one way for every window: frontend_gpui::resources' ResourcesHost, Record's too)
        frontend_gpui::resources::ResourcesHost::res_call_host(self, remote, request, cx, then);
    }

    /// Shell layers are separate from gpui-kit's dialog and notification layers.
    pub(super) fn over_browser(&self) -> bool {
        // (a paused restart's toast stays till it's dismissed: the page would be a still picture as long)
        cfg!(target_os = "macos") && (self.area.toasts.iter().any(|t| t.pausing.is_none())
            || !self.area.overlays.is_empty()
            || self.menu.is_some()
            || self.palette.is_some()
            || self.lightbox.is_some()
            || self.pane_picker.is_some()
            || self.row_menu_open.is_some()
            || self.side.signal.over_browser())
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
        let text: String = text.into();
        self.area.recent.push_front(Recent { at: client_core::when::now(), text: text.clone(), button: button.clone() });
        self.area.recent.truncate(RECENT_MOST);
        self.area.toasts.push(Toast {
            text,
            at: Instant::now(),
            secs,
            button,
            pausing: None,
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(secs))
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.area
                    .toasts
                    .retain(|t| t.pausing.is_some() || t.at.elapsed() < Duration::from_secs(t.secs));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, cx: &mut Context<Self>) {
        match self.area.overlays.pop() {
            Some(Overlay::Palette) => self.palette = None,
            // Retire only a recording owned by the note being closed. Merely
            // covering the note with another view must leave its input intact.
            Some(Overlay::Feedback) => {
                if let Some(note) = self.area.feedback.note.clone() {
                    self.stop_draft(&note);
                }
            }
            Some(Overlay::TranscriptSearch) => self.transcript_search = None,
            // (host_pages' dialogs: their state let go with them, an Escape's too)
            Some(Overlay::SubDialog) => self.area.pages.sub_dialog = None,
            Some(Overlay::GroupEditor) => self.area.pages.group_editor = None,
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
        frontend_gpui::host_pages::input(placeholder, text, window, cx)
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
    /// machine every 5 s, Mesh as its hosts change).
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
                        if settings_open {
                            frontend_gpui::host_pages::HostPagesOps::pages_tick(this, n, cx);
                        }
                        if !this.area.overlays.is_empty() {
                            cx.notify();
                        }
                        // (send-now, a scene's: Send now pressed on the open chat's first queued message, once
                        // its history's read and has the command running, as its ↑ does)
                        if this.scene_send_now
                            && let Some(chat) = this.view.selected_chat.clone()
                            && this.history_key.as_ref() == Some(&chat)
                            && !this.history.backgroundable(&this.chat_asks().list).is_empty()
                            && let Some(first) = this.network.read(|app| client_core::queue::queued(app, &chat)).first().cloned()
                        {
                            this.scene_send_now = false;
                            this.queue_change(chat, super::QueueChange::SendNow(first.id), cx);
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
