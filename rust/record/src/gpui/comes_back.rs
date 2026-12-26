//! The window put back as ☰ → Restart Record found it (client_core::record::kept_window): kept as it goes, its place
//! taken as it opens, the rest once its notebook's there (another host's: once it's read).

use std::time::{Duration, Instant};

use client_core::record::kept_window::{KeptPanel, KeptTab, KeptWindow, Keys, caret_in};
use gpui::{Context, Focusable, Window, point, px};

use super::{Record, Tab};

/// Whether that's the tab kept.
fn is(kept: &KeptTab, tab: &Tab) -> bool {
    match (kept, tab) {
        (KeptTab::Page { page, .. }, Tab::Note(n)) => n.page == *page,
        (KeptTab::Chat { path }, Tab::Chat(c)) => c.chat.path == *path,
        (KeptTab::Code { path }, Tab::Code(c)) => c.path == *path,
        (KeptTab::Feedback, Tab::Fixes) => true,
        _ => false,
    }
}

/// How long a page has to be laid out as long as it was, to be scrolled as far down: one shorter now is left at its end.
const SCROLL_WITHIN: Duration = Duration::from_secs(1);

impl Record {
    pub(super) fn kept_window(&self, window: &Window, cx: &gpui::App) -> KeptWindow {
        // (a page that was only shown deleted isn't one to come back to)
        let tab = |tab: &Tab| match tab {
            Tab::Note(n) => Some(KeptTab::Page { page: n.page.clone(), caret: n.text.read(cx).cursor(), blank: n.given.trim().is_empty() }),
            Tab::Chat(c) => Some(KeptTab::Chat { path: c.chat.path.clone() }),
            Tab::Code(c) => Some(KeptTab::Code { path: c.path.clone() }),
            Tab::Fixes => Some(KeptTab::Feedback),
            Tab::Deleted(..) => None,
        };
        let now = KeptWindow {
            place: frontend_gpui::app_window::kept(window),
            host: self.store.host.clone(),
            // (one asked for and still being read: that one)
            notebook: self.pending_notebook.clone().or_else(|| self.current.clone()),
            shown: self.tabs.iter().take(self.selected).filter_map(tab).count(),
            tabs: self.tabs.iter().filter_map(tab).collect(),
            page_scroll: self.note_scroll.offset().y.into(),
            chat_scroll: self.chat_scroll.offset().y.into(),
            title: self.title_live.clone(),
            side: self.side,
            panel: KeptPanel {
                open: self.right_open,
                page: client_core::record::right_key(self.right_page).to_owned(),
                width: self.right.remembered,
            },
            maximised: self.maximised,
            keys: self.keys_on(window, cx),
            meta: self.meta_kept(cx),
        };
        // (restarted again while its notebook's still being read: that one, and its tabs, still to come back to)
        match self.coming_back.clone().filter(|kept| kept.notebook.is_some() && kept.notebook == self.pending_notebook) {
            None => now,
            Some(kept) => KeptWindow {
                tabs: kept.tabs,
                shown: kept.shown,
                page_scroll: kept.page_scroll,
                chat_scroll: kept.chat_scroll,
                title: kept.title,
                keys: now.keys.or(kept.keys),
                ..now
            },
        }
    }

    /// What has the keys, or had them before the dialogs open over it.
    fn keys_on(&self, window: &Window, cx: &gpui::App) -> Option<Keys> {
        let on = self.dialog_keys.under().cloned().or_else(|| window.focused(cx))?;
        if on == self.meta.input.focus_handle(cx) {
            return Some(Keys::Meta);
        }
        match self.tabs.get(self.selected)? {
            Tab::Note(n) if on == n.text.focus_handle(cx) => Some(Keys::Page),
            Tab::Note(n) if on == n.title.focus_handle(cx) => Some(Keys::Title),
            _ => None,
        }
    }

    /// What a restart kept put back as the window opens, its notebook asked for already.
    pub(super) fn come_back(&mut self, kept: KeptWindow, window: &mut Window, cx: &mut Context<Self>) {
        self.side = kept.side;
        self.right_open = kept.panel.open;
        self.right_page = client_core::record::right_index(&kept.panel.page);
        if kept.panel.width.is_some() {
            self.right.remembered = kept.panel.width;
        }
        self.maximised = kept.maximised;
        self.meta_come_back(&kept.meta, window, cx);
        self.coming_back = Some(kept);
        self.tabs_back(true, window, cx);
    }

    /// The tabs a restart kept, in their order, each as it was, once their notebook's shown: as the window opens, or once
    /// its host has answered, whatever's been given the keys meanwhile keeping them.
    pub(super) fn tabs_back(&mut self, opening: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kept) = self.coming_back.take() else { return };
        if self.current != kept.notebook {
            // (still being read; one that's gone, or another shown meanwhile: the tabs are that one's)
            if self.pending_notebook.is_some() {
                self.coming_back = Some(kept);
            }
            return;
        }
        let had = window.focused(cx);
        let keys = kept.keys.filter(|_| opening || had.as_ref().is_none_or(|had| *had == self.focus));
        for tab in &kept.tabs {
            match tab {
                KeptTab::Page { page, blank, .. } => {
                    if *blank || self.notebook().is_some_and(|n| n.pages.contains_key(page)) {
                        self.open_note(page, false, window, cx);
                    }
                }
                // (the chats are records.json's, opened from there)
                KeptTab::Chat { .. } => {}
                KeptTab::Code { path } => {
                    self.show_code(path, None, window, cx);
                    // (it takes the keys as it's shown)
                    window.focus(had.as_ref().unwrap_or(&self.focus), cx);
                }
                KeptTab::Feedback => self.open_fixes(cx),
            }
        }
        self.tabs.sort_by_key(|tab| kept.tabs.iter().position(|k| is(k, tab)).unwrap_or(usize::MAX));
        let shown = kept.tabs.get(kept.shown).and_then(|k| self.tabs.iter().position(|tab| is(k, tab)));
        self.selected = shown.unwrap_or_else(|| self.selected.min(self.tabs.len().saturating_sub(1)));
        for tab in &self.tabs {
            let caret = kept.tabs.iter().find_map(|k| match k {
                KeptTab::Page { caret, .. } if is(k, tab) => Some(*caret),
                _ => None,
            });
            if let (Some(caret), Tab::Note(n)) = (caret, tab) {
                n.text.update(cx, |text, cx| {
                    let caret = caret_in(&text.value(), caret);
                    text.set_cursor(caret, window, cx);
                });
            }
        }
        if let (Some(Tab::Note(n)), true) = (self.tabs.get(self.selected), shown.is_some()) {
            if let Some((page, typed)) = kept.title.filter(|(page, _)| *page == n.page) {
                n.title.update(cx, |title, cx| title.set_value(typed.clone(), window, cx));
                self.title_live = Some((page, typed));
            }
            match keys {
                Some(Keys::Page) => n.text.update(cx, |text, cx| text.focus(window, cx)),
                Some(Keys::Title) => n.title.update(cx, |title, cx| title.focus(window, cx)),
                _ => {}
            }
        }
        if keys == Some(Keys::Meta) && self.right_open && self.right_page == 0 {
            self.meta.input.update(cx, |input, cx| input.focus(window, cx));
        }
        if shown.is_some() {
            self.scroll_back = Some((kept.page_scroll, kept.chat_scroll, Instant::now() + SCROLL_WITHIN));
        }
        self.remember_reading(cx);
        self.keep_open(cx);
    }
    /// The page or chat shown scrolled as far down as it was, once it's laid out that long (a page's box is its full
    /// height only from its second frame).
    pub(super) fn scrolled_back(&mut self, window: &mut Window) {
        let Some((page, chat, until)) = self.scroll_back else { return };
        let (scroll, y) = match self.tabs.get(self.selected) {
            Some(Tab::Note(_)) => (&self.note_scroll, px(page)),
            Some(Tab::Chat(_)) => (&self.chat_scroll, px(chat)),
            _ => return self.scroll_back = None,
        };
        let there = scroll.max_offset().y >= -y;
        scroll.set_offset(point(px(0.), y));
        if there || Instant::now() > until {
            self.scroll_back = None;
        } else {
            window.request_animation_frame();
        }
    }
}
