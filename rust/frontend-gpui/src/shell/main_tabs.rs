//! The main area's tabs (panels.MainTabs as Baude's chat view had them, P224-2): the chat, pinned first and never
//! closed; a file's code each in a tab of its own (windowsignal.show_code: a file link in a reply, a file clicked on
//! the Files page, a name in Signal); ☰ → Ongoing Feedback's page. The bar shows only while there's more than the chat.
//! What's been shown is kept as a browser keeps its history (a file's code at each line it was shown at): ⌥⌘← and ⌥⌘→
//! go back and forward through it, a tab closed since opened again; ⌘W closes the tab in front (the chat stays);
//! ⌥⌘↑ from a file's code shows its folder on the Files page, the file selected. Nothing but the chat comes back
//! after a restart, as Python's.

use frontend_gpui::code_view::{CodeEvent, CodeView};
use frontend_gpui::tab_strip::{TabActions, TabLook};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, StatefulInteractiveElement as _,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::ActiveTheme as _;

use client_core::copy::say;

use super::Shell;

/// What's open in a tab.
pub(super) enum MainTab {
    Chat,
    Code(CodeTab),
    /// ☰ → Ongoing Feedback (fixes_page).
    Fixes,
}

/// A file read in a tab: its real path (the same file one tab) and its code view.
pub(super) struct CodeTab {
    pub path: String,
    pub view: Entity<CodeView>,
}

/// What a tab is, as its history keeps it.
#[derive(Clone, Debug, PartialEq)]
enum Key {
    Chat,
    Code(String),
    Fixes,
}

impl MainTab {
    fn key(&self) -> Key {
        match self {
            Self::Chat => Key::Chat,
            Self::Code(c) => Key::Code(c.path.clone()),
            Self::Fixes => Key::Fixes,
        }
    }
}

/// What's kept of the history at most (MainTabs.HISTORY).
const HISTORY: usize = 100;

pub(super) struct MainTabs {
    pub tabs: Vec<MainTab>,
    /// The one in front.
    pub at: usize,
    /// What's been shown (a file's code at its line), and where in it we are.
    history: Vec<(Key, Option<usize>)>,
    hist_at: usize,
    /// Going back or forward: what's shown isn't kept again.
    moving: bool,
    /// A file to show (and its line) as the window's next drawn: asked where the window isn't to hand (a link, Signal).
    pub code_wanted: Option<(String, Option<usize>)>,
}

impl Default for MainTabs {
    fn default() -> Self {
        Self { tabs: vec![MainTab::Chat], at: 0, history: vec![(Key::Chat, None)], hist_at: 0, moving: false, code_wanted: None }
    }
}

impl Shell {
    /// Whether the chat's tab is the one in front (its well, its box).
    pub(super) fn chat_tab_shown(&self) -> bool {
        matches!(self.main_tabs.tabs.get(self.main_tabs.at), Some(MainTab::Chat))
    }

    pub(super) fn fixes_tab_shown(&self) -> bool {
        matches!(self.main_tabs.tabs.get(self.main_tabs.at), Some(MainTab::Fixes))
    }

    /// The chat's tab in front (a chat opened from the sidebar shows it).
    pub(super) fn show_chat_tab(&mut self, cx: &mut Context<Self>) {
        if !self.chat_tab_shown() {
            self.select_tab(0, cx);
        }
    }

    fn select_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.main_tabs.tabs.len() {
            let was_fixes = self.fixes_tab_shown();
            self.main_tabs.at = at;
            // (Ongoing Feedback in front again: read at once, and again while it's shown (fixes_ui::open's poll stops
            // as it's left))
            if self.fixes_tab_shown() && !was_fixes {
                frontend_gpui::fixes_ui::open(self, cx);
            }
            self.remember(cx);
            cx.notify();
        }
    }

    /// Whether a dialog or a sheet is over the window (the tabs' keys are its then).
    pub(super) fn dialog_up(&self, window: &mut Window, cx: &mut gpui::App) -> bool {
        gpui_kit::WindowExt::has_active_dialog(window, cx) || gpui_kit::WindowExt::has_active_sheet(window, cx)
    }

    /// What's in front kept in the history (unless it's what was last, or it's being gone back or forward to): forward
    /// from here forgotten, as a browser forgets it (MainTabs.remember).
    fn remember(&mut self, cx: &gpui::App) {
        let t = &mut self.main_tabs;
        if t.moving {
            return;
        }
        let Some(tab) = t.tabs.get(t.at) else { return };
        let line = match tab {
            MainTab::Code(c) => c.view.read(cx).marked_line(),
            _ => None,
        };
        let entry = (tab.key(), line);
        if t.history.get(t.hist_at) == Some(&entry) {
            return;
        }
        t.history.truncate(t.hist_at + 1);
        t.history.push(entry);
        if t.history.len() > HISTORY {
            let over = t.history.len() - HISTORY;
            t.history.drain(..over);
        }
        t.hist_at = t.history.len() - 1;
    }

    /// A file's code in a tab of its own, at line (1-based; one open already: shown, at line), beside the chat
    /// (windowsignal.show_code). False if it isn't one to read here (a folder, a binary or very big file).
    pub(super) fn show_code(&mut self, path: &str, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let real = std::fs::canonicalize(path).map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned());
        // (the main area's own: Meta, Shared docs, the Inbox put away to show it)
        self.aside = None;
        self.view.inbox_open = false;
        if let Some(at) = self.main_tabs.tabs.iter().position(|t| matches!(t, MainTab::Code(c) if c.path == real)) {
            if let Some(MainTab::Code(c)) = self.main_tabs.tabs.get(at) {
                if line.is_some() {
                    c.view.update(cx, |v, cx| v.mark(line, None, cx));
                }
                window.focus(&gpui::Focusable::focus_handle(c.view.read(cx), cx), cx);
            }
            self.select_tab(at, cx);
            return true;
        }
        let Ok(text) = client_core::code_view::read(std::path::Path::new(&real)) else { return false };
        let (wrap, zoom) = (self.area.settings.code_wrap.unwrap_or(false), self.area.settings.code_zoom.unwrap_or(1.));
        let view = cx.new(|cx| {
            let mut v = CodeView::new(wrap, zoom, window, cx);
            v.load(&real, &text, line, None, cx);
            v
        });
        // (wrap and the code's size: kept, every code tab alike)
        cx.subscribe(&view, |this, _, event, cx| {
            match *event {
                CodeEvent::Wrap(on) => this.save_setting(|s| s.code_wrap = Some(on)),
                CodeEvent::Zoom(z) => this.save_setting(|s| s.code_zoom = Some(z)),
            }
            this.code_tabs_follow(cx);
        })
        .detach();
        window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
        self.main_tabs.tabs.push(MainTab::Code(CodeTab { path: real, view }));
        let at = self.main_tabs.tabs.len() - 1;
        self.select_tab(at, cx);
        true
    }

    /// Every code tab wrapping and sized as the settings say now.
    fn code_tabs_follow(&mut self, cx: &mut Context<Self>) {
        let (wrap, zoom) = (self.area.settings.code_wrap.unwrap_or(false), self.area.settings.code_zoom.unwrap_or(1.));
        for tab in &self.main_tabs.tabs {
            if let MainTab::Code(c) = tab {
                c.view.update(cx, |v, cx| {
                    v.set_wrap(wrap, cx);
                    v.set_zoom(zoom, cx);
                });
            }
        }
    }

    /// A file link's (or Signal's, or the Files page's) wish to show a file: in a code tab as the window's next drawn,
    /// unless settings.json says "code_viewer": false (markdownview.open_code); false then (the caller opens it in
    /// the editor).
    pub(super) fn want_code(&mut self, path: &str, line: Option<usize>, cx: &mut Context<Self>) -> bool {
        if self.area.settings.rest.get("code_viewer").and_then(serde_json::Value::as_bool) == Some(false) {
            return false;
        }
        self.main_tabs.code_wanted = Some((path.to_owned(), line));
        cx.notify();
        true
    }

    /// What's been asked to show as code since the window was last drawn: shown, or (not one to read here) opened in
    /// the editor or its app (markdownview.open_code).
    pub(super) fn take_code_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((path, line)) = self.side.files.update(cx, |files, _| files.take_code()) {
            self.main_tabs.code_wanted = Some((path, line));
        }
        if let Some((path, line)) = self.main_tabs.code_wanted.take()
            && !self.show_code(&path, line, window, cx)
        {
            let editor = self.area.settings.editor.clone();
            frontend_gpui::markdown_file::open_in_editor(editor.as_deref(), &path, line.and_then(|l| u32::try_from(l).ok()), cx);
        }
    }

    /// ☰ → Ongoing Feedback: its tab, opened or shown (windowsignal.open_fixes).
    pub(super) fn open_fixes_tab(&mut self, cx: &mut Context<Self>) {
        self.aside = None;
        self.view.inbox_open = false;
        let at = match self.main_tabs.tabs.iter().position(|t| matches!(t, MainTab::Fixes)) {
            Some(at) => at,
            None => {
                self.main_tabs.tabs.push(MainTab::Fixes);
                self.main_tabs.tabs.len() - 1
            }
        };
        self.select_tab(at, cx);
    }

    /// Tab at closed (its ×, the middle button, ⌘W), unless it's the chat's.
    pub(super) fn close_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        if at == 0 || at >= self.main_tabs.tabs.len() {
            return;
        }
        self.main_tabs.tabs.remove(at);
        let t = &mut self.main_tabs;
        if t.at >= t.tabs.len() {
            t.at = t.tabs.len() - 1;
        } else if at < t.at {
            t.at -= 1;
        } else if at == t.at {
            // (the one shown closed: the one before it, as libadwaita's tab view picks)
            t.at = at.saturating_sub(1).min(t.tabs.len() - 1);
        }
        self.remember(cx);
        cx.notify();
    }

    /// ⌘W: the tab in front closed, unless it's the chat's. Whether one was.
    pub(super) fn close_current_tab(&mut self, cx: &mut Context<Self>) -> bool {
        // (the tabs shown are the ones ⌘W closes in (baudewindow.shown_tabs): Meta's or the Shared docs' page has none;
        // the Inbox's, the ask in front (its list stays))
        if self.aside.is_some() {
            return false;
        }
        if self.view.inbox_open {
            return self.close_inbox_tab(cx);
        }
        let at = self.main_tabs.at;
        if at == 0 {
            return false;
        }
        self.close_tab(at, cx);
        true
    }

    /// A tab dragged from at `from` to `to`, the chat's kept first, the one in front kept in front.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let t = &mut self.main_tabs;
        let to = to.max(1);
        if from == 0 || from == to || from >= t.tabs.len() || to >= t.tabs.len() {
            return;
        }
        let shown = t.tabs[t.at].key();
        let tab = t.tabs.remove(from);
        t.tabs.insert(to, tab);
        t.at = t.tabs.iter().position(|x| x.key() == shown).unwrap_or(0);
        cx.notify();
    }

    /// ⌥⌘← (step -1) or ⌥⌘→ (1): what was shown before or after shown again, a tab closed since opened again (a
    /// file's code at its line). False if there's nothing there (MainTabs._go).
    pub(super) fn tabs_go(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut i = self.main_tabs.hist_at as isize + step;
        while i >= 0 && (i as usize) < self.main_tabs.history.len() {
            let (key, line) = self.main_tabs.history[i as usize].clone();
            self.main_tabs.moving = true;
            let done = match &key {
                Key::Chat => {
                    // (the chat in front, Meta's or the Inbox's page put away, as a file's code puts them)
                    self.aside = None;
                    self.view.inbox_open = false;
                    self.main_tabs.at = 0;
                    true
                }
                Key::Fixes => {
                    self.open_fixes_tab(cx);
                    true
                }
                Key::Code(path) => std::path::Path::new(path).exists() && self.show_code(path, line, window, cx),
            };
            self.main_tabs.moving = false;
            if done {
                self.main_tabs.hist_at = i as usize;
                cx.notify();
                return true;
            }
            // (gone: the next one along)
            self.main_tabs.history.remove(i as usize);
            if step < 0 {
                i -= 1;
                self.main_tabs.hist_at = self.main_tabs.hist_at.saturating_sub(1);
            }
        }
        false
    }

    /// ⌥⌘↑: from a file's code, its folder on the Files page, the file selected. False from anything else.
    pub(super) fn go_up(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(MainTab::Code(c)) = self.main_tabs.tabs.get(self.main_tabs.at) else { return false };
        let path = c.path.clone();
        if !std::path::Path::new(&path).exists() {
            return false;
        }
        self.side.files.update(cx, |files, _| files.reveal(&path));
        self.show_page(client_core::side_panel::Page::Files, cx);
        true
    }

    /// The tabs' bar, while there's more than the chat's.
    pub(super) fn tab_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.main_tabs.tabs.len() < 2 {
            return None;
        }
        let looks = self
            .main_tabs
            .tabs
            .iter()
            .map(|t| match t {
                MainTab::Chat => TabLook {
                    label: say("chats.chat", &[]),
                    icon: "baude/baude-claude-symbolic.svg",
                    tip: say("chats.chat", &[]),
                    closable: false,
                },
                MainTab::Code(c) => TabLook {
                    label: std::path::Path::new(&c.path).file_name().map_or_else(|| c.path.clone(), |n| n.to_string_lossy().into_owned()),
                    icon: "adwaita/text-x-generic-symbolic.svg",
                    tip: c.path.clone(),
                    closable: true,
                },
                MainTab::Fixes => TabLook {
                    label: say("feedback.title", &[]),
                    icon: "adwaita/mail-send-symbolic.svg",
                    tip: say("window.feedback_tab_tip", &[]),
                    closable: true,
                },
            })
            .collect();
        let actions = TabActions { pick: Self::select_tab, close: Self::close_tab, moved: Self::move_tab, menu: None };
        Some(frontend_gpui::tab_strip::strip(looks, self.main_tabs.at, cx.entity(), actions, cx))
    }

    /// A tab's page in the chat's well, as the chat is (view.rs inside): rounded and edged (not without gutters, nor
    /// in panes), the list's colour, or glass over a theme's scene.
    fn tab_well(&self, page: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let skin = self.skin.clone();
        let glass = skin.look.glass.filter(|_| skin.scened());
        let well = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .when(self.quad.is_none() && !skin.look.gutterless, |el| el.rounded(px(4.)).border_1());
        match glass {
            Some(glass) => well.border_color(super::skin::hsla(glass.edge)).bg(theme.list.opacity(glass.pane)),
            None => well.border_color(theme.border).bg(theme.list),
        }
        .child(page)
        .into_any_element()
    }

    /// The tab in front's page, when it isn't the chat's (its well's drawn by the caller then).
    pub(super) fn tab_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.main_tabs.tabs.get(self.main_tabs.at)? {
            MainTab::Chat => None,
            MainTab::Fixes => {
                let page = self.fixes_view(window, cx);
                Some(self.tab_well(page, cx))
            }
            MainTab::Code(c) => {
                let (path, view) = (c.path.clone(), c.view.clone());
                let page = self.code_page(path, view, cx);
                Some(self.tab_well(page, cx))
            }
        }
    }

    /// A code tab's page (codeview.CodePage): its bar (the folder it's in; Find, Wrap, Show in Files, Open in your
    /// editor) over its code.
    fn code_page(&mut self, path: String, view: Entity<CodeView>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let folder = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let folder = client_core::desktop::pretty_path(&folder, self.home.as_deref());
        let wrap = self.area.settings.code_wrap.unwrap_or(false);
        let button = |id: &'static str, icon: &'static str, tip: String, on: bool| {
            div()
                .id(id)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .when(on, |el| el.bg(theme.foreground.opacity(0.12)))
                .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(gpui_kit::Icon::empty().path(icon).size(px(16.)))
        };
        let (find_v, editor_path, files_path) = (view.clone(), path.clone(), path.clone());
        // (on the window bars' grey, a rule under it, as codeview's code-bar (P137-1))
        let bar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(10.))
            .py(px(4.))
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(folder))
            .child(button("code-find", "adwaita/system-search-symbolic.svg", say("code_view.find_tip", &[]), false).on_click(move |_, window, cx| {
                find_v.update(cx, |v, cx| v.open_find(window, cx));
            }))
            .child(button("code-wrap", "baude/baude-wrap-symbolic.svg", say("code_view.wrap", &[]), wrap).on_click(cx.listener(move |this, _, _, cx| {
                this.save_setting(|s| s.code_wrap = Some(!wrap));
                this.code_tabs_follow(cx);
                cx.notify();
            })))
            .child(button("code-files", "adwaita/folder-symbolic.svg", say("code_view.show_in_files", &[]), false).on_click(cx.listener(move |this, _, _, cx| {
                this.side.files.update(cx, |files, _| files.reveal(&files_path));
                this.show_page(client_core::side_panel::Page::Files, cx);
            })))
            .child(button("code-editor", "adwaita/document-edit-symbolic.svg", say("code_view.open_in_editor", &[]), false).on_click(cx.listener(move |this, _, _, cx| {
                let line = this.main_tabs.tabs.iter().find_map(|t| match t {
                    MainTab::Code(c) if c.path == editor_path => c.view.read(cx).marked_line(),
                    _ => None,
                });
                let editor = this.area.settings.editor.clone();
                frontend_gpui::markdown_file::open_in_editor(editor.as_deref(), &editor_path, line.and_then(|l| u32::try_from(l).ok()), cx);
            })));
        div()
            .id("code-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(bar)
            .child(div().flex_1().min_h_0().child(view))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chats_tab_is_first_and_its_history_starts_there() {
        let t = MainTabs::default();
        assert!(matches!(t.tabs.as_slice(), [MainTab::Chat]));
        assert_eq!(t.history, vec![(Key::Chat, None)]);
        assert_eq!((t.at, t.hist_at), (0, 0));
    }
}
