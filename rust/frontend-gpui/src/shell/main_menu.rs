//! Baude's ☰ in GPUI, from client-core's main_menu: its sections, check items ticked, keys beside their items, the
//! views over the window as splits (name: the active host; caret: another), the chat's subscription's usage row; and
//! the keys (Ctrl+, / ⌘, Settings, Ctrl+. / ⌘. Send Feedback, Ctrl+Shift+Enter Maximise).

#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use client_core::{
    copy::say,
    main_menu::{self, Action, Section, UsageRow, UsageTarget},
    prefs::{Flag, GeneralSettings},
};
use gpui::{AnyElement, Context, KeyBinding, Window, actions};

use super::{Shell, prefs_kit::Look};

actions!(
    baude,
    [
        OpenSettings,
        SendFeedback,
        Maximise,
        DialogTab,
        DialogTabBack,
        OpenFind,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        OpenPalette,
        OpenTranscriptSearch,
        OpenPanePicker,
        NewWindow,
        NewSession,
        SelectChat,
        CloseTab,
        TabBack,
        TabForward,
        TabUp,
        ToggleMeta
    ]
);

/// The keys ☰'s items take.
pub fn bind_keys(cx: &mut gpui::App) {
    // All chat paste shortcuts dispatch the same action as the input menu,
    // including the composer's attachment and HTML handlers.
    cx.bind_keys([
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-v", gpui_kit::input::Paste, Some("BaudeComposer")),
        KeyBinding::new("shift-insert", gpui_kit::input::Paste, Some("BaudeComposer")),
    ]);
    // (not in a terminal, whose program has them: ⌘K, ⌘F, ⌘P, ⌘, and the zoom are the window's there too)
    let shell = Some("BaudeShell && !Terminal");
    // macOS accepts Control as well as Command for zoom and Find.
    #[cfg(target_os = "macos")]
    {
        cx.bind_keys([
            KeyBinding::new("ctrl-f", OpenFind, shell),
            KeyBinding::new("ctrl-=", ZoomIn, shell),
            KeyBinding::new("ctrl-+", ZoomIn, shell),
            KeyBinding::new("ctrl--", ZoomOut, shell),
            KeyBinding::new("ctrl-_", ZoomOut, shell),
            KeyBinding::new("ctrl-0", ZoomReset, shell),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new(gpui_kit::secondary!(","), OpenSettings, None),
        KeyBinding::new(gpui_kit::secondary!("."), SendFeedback, None),
        KeyBinding::new("ctrl-shift-enter", Maximise, None),
        // (find in the chat: P271-1)
        KeyBinding::new(gpui_kit::secondary!("f"), OpenFind, None),
        // (the chat's text zoomed: + and = both, − and _, 0 back to the Global Scale)
        KeyBinding::new(gpui_kit::secondary!("="), ZoomIn, None),
        KeyBinding::new(gpui_kit::secondary!("+"), ZoomIn, None),
        KeyBinding::new(gpui_kit::secondary!("-"), ZoomOut, None),
        KeyBinding::new(gpui_kit::secondary!("_"), ZoomOut, None),
        KeyBinding::new(gpui_kit::secondary!("0"), ZoomReset, None),
        // (every name: chats and the folder's glossary, palette.rs)
        KeyBinding::new(gpui_kit::secondary!("k"), OpenPalette, None),
        // (every chat's words on every host: transcript_search.rs)
        KeyBinding::new(gpui_kit::secondary!("shift-f"), OpenTranscriptSearch, None),
        // (a new pane beside the active one: frames.rs pane_picker)
        KeyBinding::new(gpui_kit::secondary!("p"), OpenPanePicker, None),
        // (Meta shown, or closed if it's showing: Control on macOS too, where ⌘M minimises)
        KeyBinding::new("ctrl-m", ToggleMeta, Some("BaudeShell")),
        // (the main area's tabs (main_tabs.rs): ⌘W the one in front closed (the chat stays); ⌥⌘ ← → ↑ a browser's back,
        // forward and up)
        // (a terminal's own ⌘W closes its tab, Ctrl+W is readline's)
        KeyBinding::new(gpui_kit::secondary!("w"), CloseTab, shell),
        KeyBinding::new(gpui_kit::secondary!("alt-left"), TabBack, shell),
        KeyBinding::new(gpui_kit::secondary!("alt-right"), TabForward, shell),
        KeyBinding::new(gpui_kit::secondary!("alt-up"), TabUp, shell),
        // (another window: ⌘N on a Mac, Ctrl+Shift+N elsewhere, as GTK's; Ctrl+N stays New session there)
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-n", NewWindow, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-n", NewWindow, None),
        // (a new chat: Ctrl+N, as the sidebar's New session says; in a terminal, the next command)
        KeyBinding::new("ctrl-n", NewSession, shell),
        // (the chat's text: ⌘A all of it, ⌘C what's selected, when the chat has the focus (the box keeps its own);
        // in a terminal, Ctrl+A is the line's start)
        KeyBinding::new(gpui_kit::secondary!("a"), SelectChat, shell),
        KeyBinding::new(gpui_kit::secondary!("c"), gpui_kit::input::Copy, Some("BaudeShell")),
        // (over gpui-component's Root, whose Tab walks the whole window: an open dialog keeps Tab to itself)
        KeyBinding::new("tab", DialogTab, shell),
        KeyBinding::new("shift-tab", DialogTabBack, shell),
    ]);
}

use frontend_gpui::menu_ui::{self, MenuHost, accel_said};

impl Shell {
    /// Ctrl/⌘ + − 0: the chat's text zoomed a step or back to the Global Scale (client_core::prefs::zoom_step), kept,
    /// and said in a toast for a moment.
    pub(super) fn zoom_by(&mut self, step: Option<f64>, cx: &mut Context<Self>) {
        use client_core::prefs::GeneralSettings;
        let now = self.area.settings.zoom();
        let global = self.area.settings.zoom_default();
        let Some((zoom, kept)) = client_core::prefs::zoom_step(now, global, step) else { return };
        // (not kept, nothing to say: as GTK's, which says nothing if settings.json can't be written)
        if self.area.file.is_none() {
            return;
        }
        self.save_setting(|s| s.zoom = kept);
        // (said for a second, the last press's alone: settings_changed remeasures the list)
        let said = say("chat_zoom.toast", &[("percent", ((zoom * 100.0).round() as i64).into())]);
        let prefix = say("chat_zoom.toast", &[("percent", "".into())]);
        let prefix = prefix.split('%').next().unwrap_or("").trim_end().to_owned();
        self.area.toasts.retain(|t| prefix.is_empty() || !t.text.starts_with(&prefix));
        self.toast_with(said, None, 1, cx);
        self.settings_changed(cx);
        cx.notify();
    }

    pub(super) fn on_zoom_in(&mut self, _: &ZoomIn, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(Some(client_core::prefs::ZOOM_STEP), cx);
    }

    pub(super) fn on_zoom_out(&mut self, _: &ZoomOut, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(Some(-client_core::prefs::ZOOM_STEP), cx);
    }

    pub(super) fn on_zoom_reset(&mut self, _: &ZoomReset, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(None, cx);
    }

    pub(super) fn on_open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(None, window, cx);
    }

    pub(super) fn on_send_feedback(
        &mut self,
        _: &SendFeedback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.area.feedback.capturing {
            self.take_capture(window, cx);
        } else {
            self.open_feedback(window, cx);
        }
    }

    pub(super) fn on_maximise(&mut self, _: &Maximise, _: &mut Window, cx: &mut Context<Self>) {
        self.maximise(cx);
    }

    /// Maximise the Chat: both bars slid away, and back to exactly what was shown (the side panel's slide:
    /// Shell::toggle_maximised).
    fn maximise(&mut self, cx: &mut Context<Self>) {
        self.toggle_maximised(cx);
    }

    /// ☰'s rows.
    pub(super) fn main_menu_entries(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = Look::of(cx);
        let mut out: Vec<AnyElement> = vec![];
        let (read_only, archived) = self.read_only();
        for (si, section) in main_menu::sections().into_iter().enumerate() {
            let mut part: Vec<AnyElement> = vec![];
            match section {
                Section::Items(items) => {
                    for action in items {
                        if action.family() {
                            part.push(menu_ui::family_row(self, action, look, cx));
                            continue;
                        }
                        let checked = match action {
                            Action::ReadOnly => Some(read_only),
                            Action::FullWidth => Some(self.area.settings.flag(Flag::FullWidth)),
                            Action::CodeWrap => Some(self.area.settings.flag(Flag::CodeWrap)),
                            _ => None,
                        };
                        let enabled = !(action == Action::ReadOnly && archived);
                        let accel = action.accel().map(accel_said);
                        part.push(menu_ui::item_row(
                            format!("main-{}", action.name()),
                            action.label(),
                            checked,
                            accel,
                            enabled,
                            look,
                            cx,
                            move |this: &mut Shell, window, cx| this.main_action(action, window, cx),
                        ));
                    }
                }
                Section::Usage => {
                    if let Some(row) = menu_ui::usage_row(self, look, cx) {
                        part.push(row);
                    }
                }
            }
            if part.is_empty() {
                continue;
            }
            if si > 0 && !out.is_empty() {
                out.push(menu_ui::separator(look));
            }
            out.extend(part);
        }
        out
    }

    fn main_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Record => self.open_record(cx),
            Action::CopyTranscript => self.copy_transcript(cx),
            Action::ReadOnly => self.toggle_read_only(cx),
            Action::Maximise => self.maximise(cx),
            Action::FullWidth | Action::CodeWrap => {
                let key = if action == Action::FullWidth {
                    Flag::FullWidth
                } else {
                    Flag::CodeWrap
                };
                let on = self.area.settings.flag(key);
                self.save_setting(|s| key.set(s, !on));
            }
            Action::Settings => self.open_settings(None, window, cx),
            Action::Changelog => self.open_changelog(None, cx),
            Action::Mesh => self.open_mesh(cx),
            Action::Feedback => self.open_feedback(window, cx),
            Action::OngoingFeedback => self.open_fixes(cx),
            Action::Restart => self.restart_app(window, cx),
            Action::RestartDaemon => self.restart_daemon(cx),
            Action::Quit => self.quit_all(false, cx),
            family => self.open_view(family, None, window, cx),
        }
        cx.notify();
    }

    /// A view over the window opened on a host (None: the active one). The pages that own them hook in here.
    pub(super) fn open_view(
        &mut self,
        action: Action,
        host: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        });
        // (☰ → Browser on this machine: Emission's window brought to the front, else started)
        if client_core::main_menu::browser_here(action, host.as_deref(), here.as_deref())
            && let Some(here) = here
        {
            self.call_host::<_, client_core::wire::types::BrowserOpened>(
                &here,
                client_core::host_ask::browser_open_msg(),
                cx,
                |this, reply, cx| {
                    if let Err(e) = reply {
                        this.toast(e, cx);
                    }
                },
            );
            return;
        }
        if action == Action::Browser && let Some(host) = host {
            // (its own browser is signed in as its operator)
            if let Some(why) = self.network.read(|app| client_core::access::refused(app, &host, client_core::access::Level::HostWrite)) {
                return self.toast(why, cx);
            }
            super::side_panel::browser::remote_profile(self, host, cx);
            return;
        }
        if matches!(action,Action::Docker|Action::Kubernetes){
            let view=if action==Action::Docker{"docker"}else{"kubernetes"};
            if let Err(e)=self.open_frame(view,host,window,cx){self.toast(e,cx)}
            return;
        }
        if action == Action::Terminal {
            return self.open_terminal(host, window, cx);
        }
        if action == Action::Databases {
            return self.open_databases(host, window, cx);
        }
        if action == Action::Docker {
            return self.open_docker(host, None, window, cx);
        }
        if action == Action::Kubernetes {
            return self.open_kube(host, None, window, cx);
        }
        self.toast(action.label(), cx);
    }

    /// The width ☰ opens at.
    pub(super) fn main_menu_width() -> f32 {
        menu_ui::width()
    }
}

/// Baude's window as ☰'s rows' host (frontend_gpui::menu_ui, Record's too): its drop-downs, the chat's usage.
impl MenuHost for Shell {
    fn menu_drop(&mut self) -> &mut Option<String> {
        &mut self.area.drop
    }
    fn menu_drop_open(&self) -> Option<&str> {
        self.area.drop.as_deref()
    }
    fn menu_usage(&mut self) -> &mut Option<(UsageTarget, UsageRow, std::time::Instant)> {
        &mut self.area.menu_usage
    }
    fn menu_usage_now(&self) -> Option<&(UsageTarget, UsageRow, std::time::Instant)> {
        self.area.menu_usage.as_ref()
    }
    fn usage_target(&self) -> Option<UsageTarget> {
        menu_ui::chat_usage_target(&self.network, self.view.selected_chat.as_ref())
    }
    fn menu_close(&mut self, _cx: &mut Context<Self>) {
        self.menu = None;
    }
    fn menu_open_view(&mut self, action: Action, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_view(action, host, window, cx);
    }
    fn menu_open_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Some("subscriptions"), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{KeyContext, Keystroke};

    /// Given the main window's keys, when one a shell uses is pressed in a terminal, then no command of the window's
    /// has it; anywhere else in the window, its command does.
    #[gpui::test]
    fn a_shells_keys_are_the_windows_only_outside_a_terminal(cx: &mut gpui::TestAppContext) {
        cx.update(bind_keys);
        let taken = |key: &'static str, within: &[&'static str]| {
            let path: Vec<_> = within.iter().map(|c| KeyContext::parse(c).unwrap()).collect();
            cx.update(|cx| !cx.key_bindings().borrow().bindings_for_input(&[Keystroke::parse(key).unwrap()], &path).0.is_empty())
        };
        for key in ["tab", "shift-tab", "ctrl-n", gpui_kit::secondary!("a"), gpui_kit::secondary!("w")] {
            assert!(taken(key, &["Root", "BaudeShell"]), "{key}: the window's");
            assert!(!taken(key, &["Root", "BaudeShell", "Terminal"]), "{key}: the terminal's");
        }
        assert!(taken(gpui_kit::secondary!("k"), &["Root", "BaudeShell", "Terminal"]));
    }
}
