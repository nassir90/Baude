//! Find in a conversation (⌘F/Ctrl+F): which of the window's it's for, and what each says for it (the bar itself, its
//! matching and its scrolling: frontend_gpui::chat_find, one for them all). It's the one with the keys: a side
//! question's thread or a subagent's page in the side panel, or a subagent's pane; Meta's while its page is shown; else the chat's.

use std::borrow::Cow;

use client_core::history::ChatBlock;
use frontend_gpui::chat_find::{ChatFind, Scroller};
use gpui::{Context, Entity, Window};

use super::{Shell, chat_select::SelPane, main_menu::OpenFind, side_panel};

impl Shell {
    pub(super) fn on_open_find(&mut self, _: &OpenFind, window: &mut Window, cx: &mut Context<Self>) {
        if !side_panel::lists::open_find(self, window, cx) && !self.agent_pane_find(window, cx) {
            self.open_find(window, cx);
        }
    }

    /// The bar over the conversation in the main area (the chat's, or Meta's), given the keys.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<ChatFind> {
        let selected = self.chat_sel_text(cx);
        let (slot, list) = match self.pane() {
            SelPane::Chat => (self.find.as_ref(), self.list.clone()),
            SelPane::Meta => (self.meta.find.as_ref(), self.meta.list().clone()),
        };
        let find = ChatFind::open(slot, Scroller::List(list), selected, window, cx, |this: &mut Self, gone| {
            // (whichever well it's in by now)
            let slots = this.wells.iter_mut().map(|w| &mut w.find).chain([&mut this.find, &mut this.meta.find]);
            for slot in slots {
                slot.take_if(|f| f == gone);
            }
        });
        match self.pane() {
            SelPane::Chat => self.find = Some(find.clone()),
            SelPane::Meta => self.meta.find = Some(find.clone()),
        }
        find
    }

    /// words looked for in the main area's conversation, its bar opened.
    pub(super) fn find_words(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx).update(cx, |find, cx| find.look_for(words, window, cx));
    }

    /// The chat as it's drawn this frame told to its bar, but what a revert hides from hidden on.
    pub(super) fn find_read(&self, hidden: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.find.clone() else { return };
        let more = self.view.selected_chat.as_ref().is_some_and(|c| {
            self.network.read(|app| app.hosts.remotes.get(&c.host)?.transcripts.get(&c.id)?.held()).is_some_and(|(first, _)| first > 0)
        });
        let shown = std::rc::Rc::clone(&self.shown);
        let said = shown.iter().enumerate().map(|(i, block)| {
            if hidden.is_some_and(|from| i >= from) { Cow::Borrowed("") } else { said(block, &self.disclosed) }
        });
        find.update(cx, |find, cx| find.read(Scroller::List(self.list.clone()), said, more, window, cx));
    }

    /// Esc: a bar with the keys closed.
    pub(super) fn escape_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused = [self.find.clone(), self.meta.find.clone()].into_iter().flatten().find(|f| f.read(cx).focused(window, cx));
        let Some(find) = focused else { return false };
        find.update(cx, |find, cx| find.close(window, cx));
        true
    }
}

/// What a block shows of its text as it's drawn (transcript_item), for find to look in: a fold's only while it's open.
pub(super) fn said<'a>(block: &'a ChatBlock, disclosed: &std::collections::BTreeSet<(String, bool)>) -> Cow<'a, str> {
    let open = |key: String| disclosed.contains(&(key, false));
    match block {
        ChatBlock::User(text) => Cow::Borrowed(client_core::sender::said_by(text).map_or(text.as_str(), |(_, said)| said)),
        ChatBlock::Compaction(c) if c.summary.is_none() || !open(super::copied_text::compaction_key(c)) => Cow::Borrowed(""),
        ChatBlock::Fold { title, text } if !open(super::copied_text::fold_key(title, text)) => Cow::Borrowed(""),
        // (its first words, drawn bold, a text of their own)
        ChatBlock::ApiError(text) => match text.strip_prefix("API Error") {
            Some(rest) => Cow::Owned(format!("API Error\n\n{rest}")),
            None => Cow::Borrowed(text),
        },
        ChatBlock::TaskNote(note) => Cow::Owned(task_note(note)),
        // (drawn as a link, or with nothing of yours in it)
        ChatBlock::Note(note) if note.artifact_url.is_some() => Cow::Borrowed(""),
        ChatBlock::InboxReply(reply) => Cow::Borrowed(reply.wrote.as_deref().unwrap_or("")),
        _ => Cow::Borrowed(client_core::find::block_text(block)),
    }
}

/// What a background task's note says after its kind.
pub(super) fn task_note(note: &client_core::history::TaskNote) -> String {
    format!("\u{a0}· {} — {}", note.desc, note.ending)
}
