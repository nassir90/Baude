//! Everything the window sends, by one path (client_core::outbox): a chat's box however it's sent (⌘↵, its button, Space
//! held, a pause, the floating card's ↵), a call's turns, Meta's box, a reply to an ask. The words leave the box and are
//! shown as said at once; the last of a dictated message's are settled into it on its way out. Only a refused message
//! comes back, to the box it was written in.

use std::{
    sync::{Arc, atomic::{AtomicU8, Ordering}},
    time::{Duration, Instant},
};

use client_core::{
    connection::Error,
    copy::say,
    filesend::{GivenFile, Progress, from_disk},
    history::{ChatBlock, ChatHistory},
    inbox::AskRef,
    inboxask::Attachment,
    network::Network,
    outbox::{Message, To},
    resend::Sent,
    restart::{SentTo, Unanswered},
    state::{HostItem, Transcript},
    wells::WellId,
    wire::types::{ChatQueue, QueuedMessage, SessionState},
};
use gpui::{App, Context, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, px};
use gpui_kit::ActiveTheme;

use super::{QueueChange, Shell, attachments, side_panel};

/// How long a message nothing's been heard of yet waits to be shown (as "…"): most have no words to come, or give them
/// sooner than this.
const UNHEARD: Duration = Duration::from_millis(150);

/// How long one taken back waits for its last words before it's put back as heard.
const COMING_BACK: Duration = Duration::from_secs(5);

/// What goes with a message, kept to give back if it's refused.
#[derive(Default)]
pub(super) struct Parts {
    attachments: Vec<attachments::Held>,
    /// Written in a chat's box as its reply to one of its asks.
    reply: Option<(HostItem, AskRef)>,
    /// A call's turn, or a message told again: as it is, never one of Baude's commands.
    spoken: bool,
    /// As the chat shows it.
    blocks: Vec<Arc<ChatBlock>>,
    /// The well it was sent from: a new chat's opens there.
    well: WellId,
    /// A reply's from before the app restarted: the chat whose box takes its words if its ask has no box here.
    home: Option<HostItem>,
    /// Its host's name as it was then.
    named: String,
    /// Whether its host has its files, and is being given it.
    files: FilesGoing,
    /// Its being sent, to stop if it's deleted, edited or cancelled first (stop_sending).
    sending: Option<tokio::task::AbortHandle>,
}

/// Where a message's files are, told between its window and its being sent: still going to its host; all there, and it's
/// being given to its host itself; or cancelled first. Whichever comes first is what it is, so one cancelled as its
/// files get there isn't sent as well.
#[derive(Clone, Default)]
struct FilesGoing(Arc<AtomicU8>);

impl FilesGoing {
    const THERE: u8 = 1;
    const CANCELLED: u8 = 2;

    fn going(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }

    /// Said to be so. false: it's the other already.
    fn settle(&self, now: u8) -> bool {
        self.0.compare_exchange(0, now, Ordering::AcqRel, Ordering::Acquire).map_or_else(|was| was == now, |_| true)
    }
}

/// A message taken back (refused, its chat not started) before its last words were in: put back once they are.
pub(super) struct ComingBack {
    message: Message<Parts>,
    why: Option<String>,
    since: Instant,
}

/// How what's in a box is sent.
#[derive(Clone, Copy, Default)]
pub(super) struct How {
    /// The queue jumped (⌘↵ or Shift+Space held).
    pub now: bool,
    /// By dictation: the conversation's left where it's scrolled to (owner, 2026-12-15).
    pub dictated: bool,
}

/// A message as it's drawn at its chat's end till the chat has it.
pub(super) struct Said {
    pub id: String,
    pub text: String,
    pub blocks: Vec<Arc<ChatBlock>>,
    /// Its files on their way to its host, before it.
    pub files: Vec<(GivenFile, Progress)>,
    pub unanswered: Option<Unconfirmed>,
}

/// What's said under a message its host hasn't said it has (Shell::unanswered), and its id if it can be cancelled.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Unconfirmed {
    pub why: String,
    pub cancel: Option<String>,
}

/// Words to put back in a chat's box (None: a new chat's) as the window's next drawn.
pub(super) struct PutBack {
    pub owner: Option<HostItem>,
    pub text: String,
    /// A message, a paragraph of its own; else a call's words, after what's typed.
    pub message: bool,
}

pub(super) fn after(before: &str, text: &str) -> String {
    [before, text].into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// A message's blocks as its transcript's copy will be drawn.
fn blocks(id: &str, text: &str, attached: &[attachments::Held]) -> Vec<Arc<ChatBlock>> {
    let attached: Vec<_> = attached.iter().filter_map(attachments::Held::inline).collect();
    if text.is_empty() && attached.is_empty() { return Vec::new(); }
    let mut transcript = Transcript::default();
    transcript.push_live(client_core::network::said_frame(id, text, &attached));
    ChatHistory::read(&transcript).blocks.iter().cloned().map(Arc::new).collect()
}

/// What goes in a message itself, and its files, each for its chat's host first.
type Apart = (Vec<Attachment>, Vec<(GivenFile, Progress)>);

fn apart(attached: &[attachments::Held]) -> Apart {
    (attached.iter().filter_map(attachments::Held::inline).collect(), attached.iter().filter_map(attachments::Held::file).collect())
}

/// Under a message on its way, on your side: its files, each with how much of it is there, and what's said of it.
pub(super) fn going_under(files: &[(GivenFile, Progress)], said: Option<&Unconfirmed>, shell: &gpui::WeakEntity<Shell>, cx: &App) -> Option<gpui::Div> {
    if files.is_empty() && said.is_none() { return None; }
    Some(div().flex().flex_col().gap(px(4.)).w_full()
        .children(files.iter().map(|(file, done)| div().flex().justify_end().w_full().child(
            div().max_w(gpui::relative(0.86)).child(attachments::going_chip(file, done, cx)))))
        .children(said.map(|said| unanswered_line(said, shell, cx))))
}

/// The quiet line under a message its host hasn't confirmed it has, on your side, and Cancel after it.
fn unanswered_line(said: &Unconfirmed, shell: &gpui::WeakEntity<Shell>, cx: &App) -> gpui::Div {
    let (muted, ink) = (cx.theme().muted_foreground, cx.theme().foreground);
    div().flex().justify_end().w_full().child(
        div().flex().flex_wrap().justify_end().gap_x(px(8.)).max_w(gpui::relative(0.86)).text_right().text_size(px(12.)).text_color(muted)
            .children((!said.why.is_empty()).then(|| said.why.clone()))
            .children(said.cancel.clone().map(|id| {
                let shell = shell.clone();
                div().id(gpui::SharedString::from(format!("unanswered-cancel-{id}"))).cursor_pointer().underline()
                    .hover(move |s| s.text_color(ink))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("unanswered.cancel_tip", &[])).build(window, cx))
                    .child(say("common.cancel", &[]))
                    .on_click(move |_, _, cx| { let _ = shell.update(cx, |this, cx| this.cancel_unanswered(&id, cx)); })
            })),
    )
}

/// A message's files, while any of them is still going to its host.
fn files_going(m: &Message<Parts>) -> Vec<(GivenFile, Progress)> {
    if m.arrived() || !m.with.files.going() { Vec::new() } else { apart(&m.with.attachments).1 }
}

impl Shell {
    /// What's in the composer, sent to the open chat; with none open, a new chat started with it.
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_box(How::default(), window, cx);
    }

    /// send, `how`. Nothing's taken from the box unless it goes: a chat that takes nothing now leaves it as it is.
    pub(super) fn send_box(&mut self, how: How, window: &mut Window, cx: &mut Context<Self>) {
        if self.no_send() || self.read_only().0 { return; }
        let owner = self.box_key();
        let raw = self.composer.read(cx).value().to_string();
        // (shared with me to ask: a copy of the chat's asked, on the side; nothing enters the chat)
        if !self.may_write() {
            let question = client_core::markdown_box::to_markdown(&raw);
            let question = client_core::side_panel::side_questions::btw(&question).flatten().unwrap_or(question);
            if !question.trim().is_empty() {
                self.empty_box(window, cx);
                side_panel::side_questions::ask(self, question.trim(), cx);
                self.show_page(client_core::side_panel::Page::SideQuestions, cx);
            }
            return;
        }
        // (what's written as Markdown: its bullets "-" again, as GTK sends it)
        let text = client_core::markdown_box::to_markdown(&raw);
        let speaking = self.voice.dictating_into(owner.as_ref(), false);
        let attached = self.attachments.get(&owner).is_some_and(|h| !h.is_empty());
        if raw.trim().is_empty() && !attached && !speaking {
            if how.now { self.send_last_queued(owner, cx); }
            return;
        }
        let command = text.trim_start().starts_with('/');
        // (replying to one of the chat's asks: what's written goes to it, what's attached with it (P837-1); Baude's own
        // /commands still the chat's; a model's own question (AskUserQuestion) takes words alone, so with files attached
        // it's the chat's: the reply let go of, not shown as if it were)
        let reply = self.replying.clone().filter(|(chat, _)| Some(chat) == owner.as_ref() && !command);
        let reply = reply.filter(|(_, ask)| !attached || !ask.ask.question.as_ref().is_some_and(Option::is_some));
        if reply.is_none() {
            if !speaking && self.command(&text, Some(window), cx) { return; }
            // (another host's picked for this New session: it goes there first)
            if self.send_moves(cx) { return; }
            // (a chat being started or moved: what's typed waits for it in the box, unless it's what starts it)
            if self.pending && owner.is_some() { return; }
            // (Context Exhausted: nothing sent, Enter too, but a command (/clear, /compact): the way out of it)
            if self.context_exhausted() && !command { return; }
        }
        // (a revert waiting: made first, what's sent held till the chat's cut back: revert.rs)
        if reply.is_none() && !self.commit_revert(cx) { return; }
        if !how.dictated && !raw.trim().is_empty() {
            self.collapse_room = None;
            self.list.set_follow_mode(gpui::FollowMode::Tail);
            self.list.scroll_to_end();
        }
        let words = speaking.then(|| self.dictation_leaves(&raw, false, cx)).flatten();
        self.empty_box(window, cx);
        let attachments = self.attachments.remove(&owner).unwrap_or_default();
        if !command { self.replying = None; }
        let to = match (&reply, owner) {
            (Some((_, ask)), _) => To::Ask(HostItem { host: ask.host.clone(), id: ask.ask.id.clone() }),
            (None, Some(chat)) => To::Chat(chat),
            (None, None) => To::New,
        };
        self.put_out(to, raw, words, how.now, Parts { attachments, reply, ..Default::default() }, cx);
    }

    /// The open chat's box emptied by a send, its drafts with it.
    fn empty_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let typed = composer.read(cx).value();
        if !typed.is_empty() {
            self.draft_sent = Some(typed.to_string());
            composer.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if let Some(chat) = &self.view.selected_chat { self.drafts.remove(chat); }
    }

    /// Meta's box sent.
    pub(super) fn meta_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.meta.input.clone();
        let text = input.read(cx).value().to_string();
        let speaking = self.voice.dictating_into(None, true);
        if text.trim().is_empty() && !speaking { return; }
        // (a revert waiting: made first, as the chat's; "clear" begins a new conversation, nothing to take back in it)
        let clear = matches!(text.trim().to_lowercase().as_str(), "clear" | "/clear");
        if !clear && !self.meta_commit_revert(cx) { return; }
        let words = speaking.then(|| self.dictation_leaves(&text, false, cx)).flatten();
        input.update(cx, |i, cx| i.set_value("", window, cx));
        self.put_out(To::Meta, text, words, false, Parts::default(), cx);
    }

    /// An ask's own box sent to it.
    pub(super) fn send_reply(&mut self, input: &gpui::Entity<super::InputState>, ask: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        let text = input.read(cx).value().to_string();
        let speaking = self.voice.draft_target == Some(input.entity_id());
        if text.trim().is_empty() && !speaking && self.ask_attachments.get(&ask).is_none_or(Vec::is_empty) { return; }
        let words = speaking.then(|| self.dictation_leaves(&text, true, cx)).flatten();
        self.stop_draft(input);
        input.update(cx, |s, cx| s.set_value("", window, cx));
        let attachments = self.ask_attachments.remove(&ask).unwrap_or_default();
        self.put_out(To::Ask(ask), text, words, false, Parts { attachments, ..Default::default() }, cx);
    }

    /// A call's turn said to a chat (None: one started with it), queued if it's at a turn.
    pub(super) fn say_spoken(&mut self, owner: Option<HostItem>, text: String, now: bool, cx: &mut Context<Self>) {
        let to = owner.map_or(To::New, To::Chat);
        self.put_out(to, text, None, now, Parts { spoken: true, ..Default::default() }, cx);
    }

    /// What a chat was told already, told it again as it was (once signed in, the turn that failed).
    pub(super) fn say_again(&mut self, chat: HostItem, text: String, cx: &mut Context<Self>) {
        self.put_out(To::Chat(chat), text, None, false, Parts { spoken: true, ..Default::default() }, cx);
    }

    /// The one way out: text on its way to `to`, the words a recogniser still has for it to come.
    fn put_out(&mut self, to: To, text: String, words: Option<super::voice::Leaves>, now: bool, parts: Parts, cx: &mut Context<Self>) {
        let parts = Parts { well: self.active_well(), ..parts };
        let text = words.as_ref().map_or(text, |w| w.words.heard());
        let id = self.outbox.add(to.clone(), text, words.is_some(), now, parts);
        self.outgoing_changed(&id, cx);
        match words {
            Some(words) => self.hear_out(id, words, cx),
            None => self.pump(&to, cx),
        }
    }

    /// A message's last words taken as the recogniser gives them; settled, it goes.
    fn hear_out(&mut self, id: String, mut leaving: super::voice::Leaves, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                let more = weak.update(cx, |this, cx| {
                    let Some(m) = this.outbox.get(&id) else { return this.hear_back(&id, &mut leaving, cx) };
                    // (looked up each time: a new chat's message is that chat's once it's started)
                    let (to, before, quiet) = (m.to.clone(), m.text.clone(), m.at.elapsed() < UNHEARD * 2);
                    match leaving.words.poll() {
                        None => {
                            let heard = leaving.words.heard();
                            if heard != before {
                                this.outbox.heard(&id, heard);
                                this.outgoing_changed(&id, cx);
                            } else if quiet && heard.trim().is_empty() {
                                cx.notify();
                            }
                            true
                        }
                        Some((text, why)) => {
                            let nothing = text.trim().is_empty();
                            // (none of it heard: what's attached isn't sent without the words meant for it)
                            if nothing && why.is_some()
                                && this.outbox.get(&id).is_some_and(|m| !m.with.attachments.is_empty())
                                && let Some(m) = this.outbox.take(&id)
                            {
                                this.give_back(m.settled(String::new()), None, cx);
                            }
                            this.outbox.settle(&id, text);
                            this.outgoing_changed(&id, cx);
                            if let Some(why) = why {
                                this.words_missed(leaving.card.take(), nothing, why, cx);
                            }
                            this.pump(&to, cx);
                            false
                        }
                    }
                });
                if !more.unwrap_or(false) { break; }
                cx.background_executor().timer(Duration::from_millis(16)).await;
            }
        })
        .detach();
        cx.notify();
    }

    /// hear_out, of one taken back meanwhile: put back whole. false: done, or it was let go of altogether.
    fn hear_back(&mut self, id: &str, leaving: &mut super::voice::Leaves, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.coming_back.iter().position(|b| b.message.id == id) else { return false };
        let text = match leaving.words.poll() {
            Some((text, _)) => text,
            None if self.coming_back[at].since.elapsed() < COMING_BACK => return true,
            None => leaving.words.heard(),
        };
        let ComingBack { message, why, .. } = self.coming_back.remove(at);
        self.give_back(message.settled(text), why, cx);
        false
    }

    /// A message's words changed: drawn as they are now.
    fn outgoing_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(m) = self.outbox.get_mut(id) else { return };
        let text = client_core::markdown_box::to_markdown(&m.text);
        let shown = if text.trim().is_empty() && m.with.attachments.is_empty() { "…" } else { text.trim() };
        m.with.blocks = blocks(id, shown, &m.with.attachments);
        cx.notify();
    }

    /// What's next in `to`'s line sent, unless it can't take it yet: called as a message settles, as one's answered,
    /// and as what kept the line waiting is over.
    pub(super) fn pump(&mut self, to: &To, cx: &mut Context<Self>) {
        loop {
            match to {
                To::Meta if self.meta.starting || self.meta.resuming || self.meta_revert_going() => return,
                // (another chat's start under way: this one's after it)
                To::New if self.pending => return,
                To::Chat(chat) if self.revert_going(chat) => return,
                _ => {}
            }
            let Some(id) = self.outbox.next(to).map(|m| m.id.clone()) else { return };
            self.dispatch(&id, cx);
            // (its host's to answer: the line goes on then)
            if self.outbox.get(&id).is_some() { return; }
        }
    }

    fn dispatch(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(m) = self.outbox.get(id) else { return };
        let (to, now, behind, spoken, attached) = (m.to.clone(), m.now, m.behind, m.with.spoken, !m.with.attachments.is_empty());
        let again = m.again.then_some(m.queued);
        let text = client_core::markdown_box::to_markdown(&m.text);
        // (nothing was said after all: Shift+Space over an empty box sends the last queued message now)
        if text.trim().is_empty() && !attached {
            self.outbox.take(id);
            if now && let To::Chat(chat) = to { self.send_last_queued(Some(chat), cx); }
            return cx.notify();
        }
        // (a command dictated, or typed and dictated after: known for one only now)
        let box_of = match &to {
            To::Chat(chat) => Some(Some(chat.clone())),
            To::New => Some(None),
            _ => None,
        };
        if let Some(owner) = box_of
            && !spoken
            && (client_core::slash::local(&text).is_some() || client_core::side_panel::side_questions::btw(&text).is_some())
        {
            let Some(m) = self.outbox.take(id) else { return };
            // (it's the open chat's to do: one left meanwhile keeps it as written)
            if self.box_key() != owner || !self.command(&text, None, cx) || self.command_left {
                self.give_back(m, None, cx);
            }
            return;
        }
        match to {
            To::Meta => {
                let text = text.trim().to_owned();
                // ("clear" or "/clear": a new conversation, as Rotate, never sent)
                if matches!(text.to_lowercase().as_str(), "clear" | "/clear") {
                    self.outbox.take(id);
                    return self.meta_rotate(cx);
                }
                self.meta_say(Some(id.to_owned()), text, cx);
            }
            To::Ask(ask) => self.deliver_reply(id, ask, text.trim().to_owned(), cx),
            To::New => {
                let Some(well) = self.outbox.get(id).map(|m| m.with.well) else { return };
                if spoken { self.voice_starting(); }
                self.start_from(self.cwd.clone(), Some(well), cx);
                if !self.pending {
                    if spoken { self.voice_not_started(); }
                    self.new_not_started(well, cx);
                }
            }
            // (one sent again, the way it went the first time)
            To::Chat(chat) if !attached && again.unwrap_or_else(|| self.would_wait(&chat, behind, cx)) => {
                let queued = client_core::queue::message_as(id.to_owned(), text.trim());
                self.queue_then(chat, QueueChange::Add(queued), now.then(|| QueueChange::SendNow(id.to_owned())), cx);
            }
            To::Chat(chat) => self.deliver(chat, id.to_owned(), text.trim().to_owned(), cx),
        }
    }

    /// The new chat well's page was starting couldn't be: what was written for it given back.
    pub(super) fn new_not_started(&mut self, well: WellId, cx: &mut Context<Self>) {
        for m in self.outbox.not_started(|p| p.well == well) { self.give_back(m, None, cx); }
    }

    /// Whether something typed is waiting for the new chat well's page is starting.
    pub(super) fn new_written(&self, well: WellId) -> bool {
        self.outbox.iter().any(|m| m.to == To::New && m.with.well == well && !m.with.spoken)
    }

    /// The new chat well's page was starting is there: what was written for it goes to it.
    pub(super) fn new_started(&mut self, well: WellId, chat: &HostItem, cx: &mut Context<Self>) {
        self.outbox.started(chat, |p| p.well == well);
        self.pump(&To::Chat(chat.clone()), cx);
    }

    /// What's on its way to Meta that its page doesn't show itself yet (a conversation being started shows its first).
    pub(super) fn outgoing_meta_blocks(&self) -> Vec<Arc<ChatBlock>> {
        self.outbox.iter().filter(|m| m.to == To::Meta && !(m.text.trim().is_empty() && m.at.elapsed() < UNHEARD))
            .filter(|m| m.waiting() || !self.meta.starting)
            .flat_map(|m| m.with.blocks.iter().cloned()).collect()
    }

    /// What's on its way to Meta, the last of it, till it's said to it.
    pub(super) fn outgoing_meta(&self) -> Option<&str> {
        self.outbox.iter().filter(|m| m.to == To::Meta && !m.text.trim().is_empty()).last().map(|m| m.text.trim())
    }

    /// A Meta call's turn said to it.
    pub(super) fn say_meta(&mut self, text: String, cx: &mut Context<Self>) {
        self.put_out(To::Meta, text, None, false, Parts { spoken: true, ..Default::default() }, cx);
    }

    /// Whether a message to chat is queued, not sent at once: written while its agent's at a turn (kept by its host and
    /// sent as the turn ends: P288-1), behind another beginning one, or its subscription's disabled or used up (held by
    /// its host till it's back, a zzz beside it).
    fn would_wait(&self, chat: &HostItem, behind: bool, cx: &mut Context<Self>) -> bool {
        behind || self.busy_at(chat) || self.chat_asleep(chat, cx)
    }

    /// Whether chat's agent is at a turn, the open one or not.
    pub(super) fn busy_at(&self, chat: &HostItem) -> bool {
        if self.view.selected_chat.as_ref() == Some(chat) {
            return self.chat_busy();
        }
        self.network.read(|app| app.session(chat).is_some_and(|c| matches!(c.state, Some(SessionState::Working | SessionState::Waiting))))
    }

    /// The messages on their way to the open chat (or the new one being written) that it doesn't show itself yet: those
    /// drawn as said, and those to be queued.
    pub(super) fn outgoing_shown(&self, queued: &[QueuedMessage], cx: &mut Context<Self>) -> (Vec<Said>, Vec<QueuedMessage>) {
        let open = self.box_key();
        let to = open.clone().map_or(To::New, To::Chat);
        let (mut said, mut waiting) = (Vec::new(), Vec::new());
        // (a reply to one of the chat's asks, written in its box, too)
        let its = |m: &&Message<Parts>| m.to == to || m.with.reply.as_ref().is_some_and(|(chat, _)| Some(chat) == open.as_ref());
        for m in self.outbox.iter().filter(its) {
            let unheard = m.text.trim().is_empty() && m.with.attachments.is_empty() && m.at.elapsed() < UNHEARD;
            if unheard || self.history.shows_turn(&m.id) || queued.iter().any(|q| q.id == m.id) { continue; }
            let queues = m.waiting() && m.with.attachments.is_empty() && m.with.reply.is_none()
                && open.as_ref().is_some_and(|chat| self.would_wait(chat, m.behind, cx));
            if queues {
                let text = if m.text.trim().is_empty() { "…" } else { m.text.trim() };
                waiting.push(client_core::queue::message_as(m.id.clone(), &client_core::markdown_box::to_markdown(text)));
            } else {
                said.push(Said { id: m.id.clone(), text: m.text.clone(), blocks: m.with.blocks.clone(), files: files_going(m), unanswered: self.unanswered(m) });
            }
        }
        (said, waiting)
    }

    /// What's said under a message whose host hasn't confirmed it has it, once an answer's been lost or late; it's sent
    /// again by itself (client_core::resend).
    pub(super) fn unanswered(&self, m: &Message<Parts>) -> Option<Unconfirmed> {
        let (To::Chat(HostItem { host, .. }) | To::Ask(HostItem { host, .. })) = &m.to else { return None };
        self.unanswered_by(host, &m.id)
    }

    /// unanswered, of the message with this id, whichever window sent it.
    pub(super) fn unanswered_by(&self, host: &str, id: &str) -> Option<Unconfirmed> {
        let ours = self.outbox.get(id).filter(|m| m.going());
        let queued = ours.map(|m| m.queued);
        // (its files still going: it's not been given to its host at all)
        let files = ours.is_some_and(|m| !files_going(m).is_empty());
        self.network.read(|app| {
            let (why, there) = match client_core::resend::unconfirmed(app, host, id, ours.map_or("", |m| &m.with.named)) {
                Some(said) => said,
                None if files => (String::new(), true),
                None => return None,
            };
            // (one its host's been given just now is its to take, unless it can be taken out of its queue)
            Some(Unconfirmed { why, cancel: queued.filter(|queued| *queued || files || !there).map(|_| id.to_owned()) })
        })
    }

    /// What's written to an ask from its own box that its host hasn't confirmed it has: its words, its files still going,
    /// and what's said under them.
    pub(super) fn unanswered_replies(&self, ask: &HostItem) -> Vec<(String, Vec<(GivenFile, Progress)>, Unconfirmed)> {
        self.outbox.iter().filter(|m| m.with.reply.is_none() && matches!(&m.to, To::Ask(a) if a == ask))
            .filter_map(|m| Some((m.text.clone(), files_going(m), self.unanswered(m)?))).collect()
    }

    /// Those their chat's own history shows let go of: called as it's read.
    pub(super) fn outgoing_seen(&mut self) {
        let mut outbox = std::mem::take(&mut self.outbox);
        outbox.shown(|m| {
            let To::Chat(chat) = &m.to else { return true };
            let mut shown = self.histories_of(chat).peekable();
            shown.peek().is_none() || shown.any(|h| h.shows_turn(&m.id))
        });
        self.outbox = outbox;
    }

    /// A queued message's ✕, ↑ or ⟳ on one not given to its host yet: done here. false: its host's to do.
    pub(super) fn change_outgoing(&mut self, change: &QueueChange, cx: &mut Context<Self>) -> bool {
        let id = match change {
            QueueChange::Add(_) => return false,
            QueueChange::Drop(id) | QueueChange::SendNow(id) => id,
        };
        let Some(m) = self.outbox.get_mut(id).filter(|m| m.waiting()) else { return false };
        if matches!(change, QueueChange::SendNow(_)) {
            m.now = true;
        } else if let Some(m) = self.outbox.take(id) {
            self.pump(&m.to, cx);
        }
        cx.notify();
        true
    }

    /// A message its host's still being given (deleted, edited or cancelled): no longer sent, and out of the outbox. Its
    /// host may have it all the same.
    pub(super) fn stop_sending(&mut self, id: &str) -> Option<Message<Parts>> {
        self.outbox.get(id).filter(|m| m.going() && m.with.sending.is_some())?;
        let m = self.outbox.take(id)?;
        m.with.sending.as_ref()?.abort();
        Some(m)
    }

    /// Being sent by `task`, queued: to its chat's queue.
    pub(super) fn sending(&mut self, id: &str, queued: bool, task: tokio::task::AbortHandle) {
        if let Some(m) = self.outbox.get_mut(id) {
            m.queued = queued;
            m.with.sending = Some(task);
        }
    }

    /// One stopped on its way to a chat's queue (stop_sending) taken out of it, however long its host takes to hear so:
    /// kept till it has (client_core::unsent), for the app to tell it as it next starts.
    pub(super) fn unqueue(&self, chat: HostItem, id: String) {
        self.network.queue_added(&chat.host, &chat.id, &id);
        let (network, away) = (self.network.clone(), self.network.client(&chat.host).is_none());
        let left = Unanswered { id: id.clone(), to: SentTo::Chat(chat.clone()), text: String::new(), queued: true, chat: None, files: Vec::new(), named: String::new(), cancelled: true, after: None };
        let kept = client_core::unsent::keep(&left).inspect_err(|e| eprintln!("baude: a message's cancel not kept: {e}")).ok();
        self.runtime.spawn(async move {
            if let Ok(queue) = dropped(&network, &chat, &id, away).await { network.queue_now(&chat.host, &chat.id, queue); }
            if let Some(kept) = kept { kept.let_go(); }
        });
    }

    /// Cancel, under a message its host hasn't confirmed it has: no longer sent, and back in its box.
    pub(super) fn cancel_unanswered(&mut self, id: &str, cx: &mut Context<Self>) {
        // (its files got there as it was pressed, and it's its host's now)
        let cancels = self.outbox.get(id).is_some_and(|m| self.unanswered(m).is_some_and(|u| u.cancel.is_some())
            && (files_going(m).is_empty() || m.with.files.settle(FilesGoing::CANCELLED)));
        if !cancels { return cx.notify(); }
        let Some(m) = self.stop_sending(id) else { return };
        let to = m.to.clone();
        if let (To::Chat(chat), true) = (&to, m.queued) { self.unqueue(chat.clone(), id.to_owned()); }
        self.focus_box |= matches!(to, To::Chat(_));
        self.give_back(m, None, cx);
        self.pump(&to, cx);
        cx.notify();
    }

    /// A queued message's ⟳, on one not given to its host yet: back in its box, its last words with it. false: its
    /// host's to do.
    pub(super) fn take_back(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if !self.outbox.get(id).is_some_and(Message::waiting) { return false; }
        let Some(m) = self.outbox.take(id) else { return false };
        let to = m.to.clone();
        self.give_back(m, None, cx);
        self.focus_box = true;
        self.pump(&to, cx);
        true
    }

    /// The last message queued in a chat sent now.
    fn send_last_queued(&mut self, chat: Option<HostItem>, cx: &mut Context<Self>) {
        if let Some(chat) = chat
            && let Some(last) = self.network.read(|app| client_core::queue::queued(app, &chat)).pop()
        {
            self.queue_change(chat, QueueChange::SendNow(last.id), cx);
        }
    }

    /// Baude's own commands, handled here and never sent (/btw a question on the side, even mid-turn; /new and /clear a
    /// fresh session; /cd another folder; /login, /logout), for the open chat. window: its box still holds the command,
    /// emptied as it's done; none: it's left the box already. false: no command. One that couldn't be done leaves
    /// command_left set, and the box as it was.
    fn command(&mut self, text: &str, mut window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        use client_core::slash::Local;
        self.command_left = false;
        let mut done = |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(window) = window.as_deref_mut() { this.empty_box(window, cx); }
        };
        if let Some(question) = client_core::side_panel::side_questions::btw(text) {
            match question.filter(|_| side_panel::lists::chat_item(self).is_some()) {
                Some(question) => {
                    done(self, cx);
                    side_panel::side_questions::ask(self, &question, cx);
                    self.show_page(client_core::side_panel::Page::SideQuestions, cx);
                }
                None => self.command_left = true,
            }
            return true;
        }
        match client_core::slash::local(text) {
            Some(Local::New) => {
                // (a start already under way: left typed, nothing switched)
                if self.pending {
                    self.command_left = true;
                    return true;
                }
                done(self, cx);
                // (on the chat's own host, in its folder)
                let cwd = self.current().and_then(|c| c.cwd.clone().flatten()).or_else(|| self.cwd.clone());
                if let Some(item) = self.view.selected_chat.clone() {
                    self.new_host = Some(item.host);
                }
                self.start(cwd, cx);
            }
            Some(Local::Cd(path)) => {
                // (emptied only once it's moved: refused, what was typed stays)
                if self.cd(&path, cx) { done(self, cx) } else { self.command_left = true }
            }
            // (/login: claude auth login on the open chat's host, the card at its end; /logout: signed out here)
            Some(Local::Login(args)) => {
                done(self, cx);
                self.login_start(args, cx);
            }
            Some(Local::Logout) => {
                done(self, cx);
                self.logout(cx);
            }
            None => return false,
        }
        true
    }

    /// Text sent to chat with what's attached, shown said from the moment it was sent till its transcript has it.
    fn deliver(&mut self, chat: HostItem, id: String, text: String, cx: &mut Context<Self>) {
        if self.view.selected_chat.as_ref() == Some(&chat) { self.telemetry_turn_sent(cx); }
        let again = self.outbox.get(&id).is_some_and(|m| m.again);
        if !again && self.network.client(&chat.host).is_none() {
            return self.refused(&id, say("sidebar.no_connection", &[]), cx);
        }
        self.with_chat_well(&chat, |this| this.failure = None);
        let (attachments, files) = self.outbox.get(&id).map(|m| apart(&m.with.attachments)).unwrap_or_default();
        // (held by its host for its subscription: listed in its queue, not shown as said)
        let held = self.chat_asleep(&chat, cx);
        let resumes = self.network.read(|app| app.hosts.remotes.get(&chat.host)?.resumes(&chat.id));
        let network = self.network.clone();
        let now = network.length(&chat.host, &chat.id);
        let after = self.outbox.get_mut(&id).map_or(now, |m| *m.after.get_or_insert(now));
        let (item, uuid, said) = (chat.clone(), id.clone(), text.clone());
        let there = self.files_going(&id, !files.is_empty(), cx);
        let task = self.runtime.spawn(async move {
            let sent = Sent { host: &item.host, id: &uuid, again, needs_once: false };
            let (said, sent) = files_first(&network, &item, sent, said, &files).await.map_err(|e| e.to_string())?;
            if !there.settle(FilesGoing::THERE) { return std::future::pending().await; }
            // (its files can have taken a while)
            let after = if again { after } else { network.length(&item.host, &item.id) };
            let given = Arc::new((item.id.clone(), uuid.clone(), said.clone(), attachments.clone()));
            network.answered(sent, |client, _| {
                let given = given.clone();
                async move { client.send_chat_as(&given.0, &given.1, &given.2, &given.3).await }
            }).await.map_err(|e| e.to_string())?;
            // (or its host queued it: its subscription found out only as it came; a queue told later takes it back, unsay)
            let held = held || network.read(|app| client_core::queue::queued(app, &item).iter().any(|t| t.id == uuid));
            if !held {
                if let Some(line) = resumes {
                    network.noted(&item, &line, Some(&uuid), false);
                }
                // (its pictures with it: the transcript's copy, the same message, is left out as it comes)
                network.said_with(&item.host, &item.id, &uuid, &said, &attachments, after);
            }
            Ok::<bool, String>(held)
        });
        self.sending(&id, false, task.abort_handle());
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                let held = match result {
                    Ok(held) => held,
                    Err(why) => return this.refused(&id, why, cx),
                };
                if held { this.outbox.take(&id); } else { this.outbox.gone(&id); }
                this.child_drafts.sent(&chat);
                if this.pending_chat.as_ref() == Some(&chat) {
                    this.pending_parent = None;
                    this.pending_chat = None;
                }
                if this.drafts.get(&chat).is_none() { this.carried_children.remove(&chat); }
                if this.view.selected_chat.as_ref() == Some(&chat) && ["/clear", "/compact"].iter().any(|c| text.starts_with(c)) {
                    this.ask_usage_after(Duration::from_millis(1500), cx);
                }
                this.pump(&To::Chat(chat), cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// While a message's files go to its host (none: nothing to do), how much of them is there drawn as it changes; what's
    /// returned, told once all of it is.
    fn files_going(&mut self, id: &str, any: bool, cx: &mut Context<Self>) -> FilesGoing {
        let there = FilesGoing::default();
        let Some(m) = self.outbox.get_mut(id).filter(|_| any) else { return there };
        m.with.files = there.clone();
        let (id, all) = (id.to_owned(), there.clone());
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let more = weak.update(cx, |this, cx| {
                    cx.notify();
                    // (given up, or sent anew: that one's told of by its own)
                    all.going() && this.outbox.get(&id).is_some_and(|m| Arc::ptr_eq(&m.with.files.0, &all.0))
                });
                if !more.unwrap_or(false) { break; }
            }
        })
        .detach();
        there
    }

    /// Text sent to an ask (inbox_say), from its own box or its chat's.
    fn deliver_reply(&mut self, id: &str, ask: HostItem, text: String, cx: &mut Context<Self>) {
        let Some(m) = self.outbox.get(id) else { return };
        let ((attached, files), own_box) = (apart(&m.with.attachments), m.with.reply.is_none());
        let (again, home) = (m.again, m.with.home.clone());
        if !again && self.network.client(&ask.host).is_none() {
            return self.refused(id, say("sidebar.no_connection", &[]), cx);
        }
        // (its files are for the chat that asked: its agent reads the reply)
        let asked = self.asking(&ask).or(home);
        if let (None, Some((file, _))) = (&asked, files.first()) {
            let why = say("attachments.asker_gone", &[("name", file.name.as_str().into())]);
            return self.refused(id, why, cx);
        }
        let (network, item, id) = (self.network.clone(), ask.clone(), id.to_owned());
        let there = self.files_going(&id, !files.is_empty(), cx);
        let uuid = id.clone();
        let task = self.runtime.spawn(async move {
            let sent = Sent { host: &item.host, id: &uuid, again, needs_once: true };
            let (text, sent) = files_first(&network, asked.as_ref().unwrap_or(&item), sent, text, &files).await.map_err(|e| e.to_string())?;
            if !there.settle(FilesGoing::THERE) { return std::future::pending().await; }
            let given = Arc::new((item.id.clone(), uuid.clone(), text, attached));
            network.answered(sent, |client, once| {
                let given = given.clone();
                async move { client.inbox_say_as(&given.0, once.then_some(&given.1), &given.2, &given.3).await }
            }).await.map_err(|e| e.to_string())
        });
        self.sending(&id, false, task.abort_handle());
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                if let Err(why) = result { return this.refused(&id, why, cx); }
                this.outbox.take(&id);
                if own_box { this.ask_answered(&ask, cx); }
                this.pump(&To::Ask(ask), cx);
            });
        })
        .detach();
    }

    /// A message its host wouldn't take, or that couldn't reach it: given back, why said, and its line gone on with.
    pub(super) fn refused(&mut self, id: &str, why: String, cx: &mut Context<Self>) {
        let Some(m) = self.outbox.take(id) else { return };
        let to = m.to.clone();
        // (its host removed here, and its chat with it: no box to have it back)
        let removed = matches!(&to, To::Chat(HostItem { host, .. }) | To::Ask(HostItem { host, .. }) if self.network.removed(host));
        if !removed { self.give_back(m, Some(why), cx); }
        self.pump(&to, cx);
    }

    /// Everything waiting to go to a chat given back (its revert was refused, or let go of).
    pub(super) fn give_back_waiting(&mut self, to: &To, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.outbox.iter().filter(|m| m.to == *to && m.waiting()).map(|m| m.id.clone()).collect();
        for id in ids {
            if let Some(m) = self.outbox.take(&id) { self.give_back(m, None, cx); }
        }
    }

    /// What's on its way to old, or back from it, is new's (the same chat, its host known by another id).
    pub(super) fn outgoing_renamed(&mut self, old: &HostItem, new: &HostItem) {
        let put = |item: &mut HostItem| if item == old { *item = new.clone() };
        for m in self.outbox.iter_mut().chain(self.coming_back.iter_mut().map(|b| &mut b.message)) {
            if let To::Chat(chat) = &mut m.to { put(chat) }
            if let Some((chat, _)) = &mut m.with.reply { put(chat) }
            if let Some(chat) = &mut m.with.home { put(chat) }
        }
        self.put_in_box.iter_mut().filter_map(|b| b.owner.as_mut()).for_each(put);
    }

    /// A message back in the box it was written in, with what went with it, after anything written there since.
    pub(super) fn give_back(&mut self, m: Message<Parts>, why: Option<String>, cx: &mut Context<Self>) {
        if m.hearing() {
            return self.coming_back.push(ComingBack { message: m, why, since: Instant::now() });
        }
        let Message { to, text, with: Parts { attachments, reply, home, .. }, .. } = m;
        cx.notify();
        let nothing = text.trim().is_empty();
        let owner = match (to, reply) {
            (To::Chat(chat), _) => Some(chat),
            // (another chat opened since where it was written: in that one's box, its words and files said nowhere else)
            (To::New, _) => self.box_key(),
            (To::Ask(_), Some((chat, ask))) => {
                // (still replying, while it's the same chat: sent again, it goes to the ask)
                if self.view.selected_chat.as_ref() == Some(&chat) && self.replying.is_none() {
                    self.replying = Some((chat.clone(), ask));
                }
                Some(chat)
            }
            // (its ask not opened since the app restarted, and maybe closed by now)
            (To::Ask(ask), None) if home.is_some() && !self.inbox_inputs.writes.contains_key(&ask) => home,
            (To::Ask(ask), None) => {
                if !attachments.is_empty() {
                    self.ask_attachments.entry(ask.clone()).or_default().splice(0..0, attachments);
                }
                if let Some(input) = self.inbox_inputs.writes.get(&ask).cloned() {
                    let handle = self.window;
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| input.update(cx, |s, cx| {
                            let now = after(&s.value(), &text);
                            s.set_value(now, window, cx);
                        }));
                    });
                }
                if let Some(why) = why { self.toast(why, cx); }
                return;
            }
            (To::Meta, _) => return self.meta_give_back(text, cx),
        };
        if !attachments.is_empty() {
            self.attachments.entry(owner.clone()).or_default().splice(0..0, attachments);
        }
        let shown = match &owner {
            Some(chat) => self.well_for_chat(chat),
            None => Some(self.active_well()),
        };
        match (shown, owner) {
            (Some(well), owner) => {
                if why.is_some() { self.with_well(well, |this| this.failure = why); }
                if !nothing { self.put_in_box.push(PutBack { owner, text, message: true }); }
            }
            (None, Some(chat)) => {
                if let Some(why) = why { self.toast(why, cx); }
                let kept = self.drafts.get(&chat).map(|t| t.to_string()).unwrap_or_default();
                self.drafts.insert(chat.clone(), after(&kept, &text).into());
                self.carried_children.insert(chat);
            }
            (None, None) => {}
        }
    }

    /// Words put back in their boxes: a refused message, a hung-up call's.
    pub(super) fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for PutBack { owner, text, message } in std::mem::take(&mut self.put_in_box) {
            let mut put = |this: &mut Self| {
                let composer = this.composer.clone();
                let typed = composer.read(cx).value();
                let now = if message {
                    let dictating = this.voice.dictating_into(owner.as_ref(), false);
                    baude_voice::Dictation::restore(this.voice.dictation.as_mut().filter(|_| dictating), &typed, &text)
                } else {
                    super::voice::joined_words(&typed, &text)
                };
                // (only the active box's changes are followed: another's kept here)
                if this.drawing_inactive && let Some(chat) = &owner {
                    this.drafts.insert(chat.clone(), now.clone().into());
                    this.carried_children.insert(chat.clone());
                }
                composer.update(cx, |input, cx| input.set_transcript(now, window, cx));
            };
            match &owner {
                Some(chat) => { let _ = self.with_chat_well(chat, put); }
                None => put(self),
            }
        }
    }

    /// What's not been taken by its host yet as the app restarts: one given to it, for the next process to send again
    /// as itself (it may have it: resume_unanswered); one that isn't, for its box to hold, as nothing's left here to
    /// send it. (Those for Meta's box or an ask's own: keep_unsent_elsewhere.)
    pub(super) fn keep_unsent(&self, drafts: &mut client_core::restart::RestartDrafts) {
        let back = self.coming_back.iter().map(|b| &b.message);
        for m in back.chain(self.outbox.iter().filter(|m| !m.arrived())) {
            if (m.going() || m.again) && let Some(to) = self.asked_again(m) {
                drafts.unanswered.push(self.as_sent(m, to));
                continue;
            }
            let chat = match (&m.to, &m.with.reply) {
                (To::Chat(chat), _) | (To::Ask(_), Some((chat, _))) => Some(chat.clone()),
                (To::New, _) => None,
                _ => continue,
            };
            let seen = chat.as_ref().map(|c| self.draft_seen(c)).unwrap_or_default();
            drafts.unsent(chat.clone(), &m.text, seen);
            drafts.attached.extend(m.with.attachments.iter().map(|h| (chat.clone(), h.attached().into())));
        }
    }

    /// Those with no chat's box to go back to: Meta's, before what's in its box, and replies their asks' hosts might
    /// take twice, in their own boxes.
    pub(super) fn keep_unsent_elsewhere(&self, kept: &mut client_core::restart::Unfinished) {
        let mut meta = Vec::new();
        for m in self.coming_back.iter().map(|b| &b.message).chain(self.outbox.iter().filter(|m| !m.arrived())) {
            match &m.to {
                // (a call's turns aren't: it's over)
                To::Meta if !self.voice.meta => meta.push(m.text.clone()),
                To::Ask(ask) if m.with.reply.is_none() && !((m.going() || m.again) && self.asked_again(m).is_some()) => {
                    kept.replies.push((ask.clone(), m.text.clone()));
                    kept.reply_files.extend(m.with.attachments.iter().map(|h| (ask.clone(), h.attached().into())));
                }
                _ => {}
            }
        }
        kept.meta = client_core::revert::joined(meta.iter().chain([&kept.meta]).map(String::as_str));
    }

    fn takes_once(&self, host: &str) -> bool {
        self.network.read(|app| app.hosts.remotes.get(host)?.info.as_ref()?.takes_once).unwrap_or(false)
    }

    /// A message as it's kept for the app to send again, once it's started anew.
    fn as_sent(&self, m: &Message<Parts>, to: SentTo) -> Unanswered {
        let chat = match (&m.to, &m.with.reply) {
            (To::Ask(_), Some((chat, _))) => Some(chat.clone()),
            (To::Ask(ask), None) => m.with.home.clone().or_else(|| self.asking(ask)),
            _ => None,
        };
        let files = m.with.attachments.iter().map(|h| h.attached().into()).collect();
        let (SentTo::Chat(HostItem { host, .. }) | SentTo::Ask(HostItem { host, .. })) = &to;
        let named = self.network.read(|app| app.hosts.remotes.get(host).filter(|r| r.info.is_some() || m.with.named.is_empty()).and_then(|r| r.label()).map(str::to_owned)).unwrap_or_else(|| m.with.named.clone());
        let after = m.after.or_else(|| match &to {
            SentTo::Chat(chat) => Some(self.network.length(&chat.host, &chat.id)),
            SentTo::Ask(_) => None,
        });
        Unanswered { id: m.id.clone(), to, text: m.text.clone(), queued: m.queued, chat, files, named, cancelled: false, after }
    }

    /// Where a message given to its host goes when it's sent again after a restart. None: it isn't (a new chat's, still
    /// to be sent once that's there; Meta's; a queued one or a reply, of a host that would take it twice, which one from
    /// before the app last started has yet to say: told as it's sent).
    fn asked_again(&self, m: &Message<Parts>) -> Option<SentTo> {
        match &m.to {
            To::Chat(chat) => (!m.queued || m.again || self.takes_once(&chat.host)).then(|| SentTo::Chat(chat.clone())),
            To::Ask(ask) => (m.again || self.takes_once(&ask.host)).then(|| SentTo::Ask(ask.clone())),
            To::New | To::Meta => None,
        }
    }

    /// The chat an ask's from.
    pub(super) fn asking(&self, ask: &HostItem) -> Option<HostItem> {
        self.network.read(|app| {
            let from = app.hosts.remotes.get(&ask.host)?.inbox.iter().find(|a| a.id == ask.id)?;
            Some(HostItem { host: ask.host.clone(), id: from.session.clone() })
        })
    }

    /// The messages the app restarted on, or quit on, their hosts never having said whether they have them, sent again.
    pub(super) fn resume_unanswered(&mut self, sent: Vec<Unanswered>, cx: &mut Context<Self>) {
        for Unanswered { id, to, text, queued, chat, files, named, cancelled, after } in sent {
            let to = match to {
                SentTo::Chat(chat) if cancelled => { self.unqueue(chat, id); continue; }
                SentTo::Chat(chat) => To::Chat(chat),
                SentTo::Ask(ask) => To::Ask(ask),
            };
            let attachments = files.into_iter().filter_map(client_core::restart::KeptFile::attached).map(attachments::Held::of).collect();
            // (spoken: as it is; one of Baude's commands was never given to a host)
            self.outbox.again(id.clone(), to.clone(), text, queued, after, Parts { attachments, spoken: true, well: self.active_well(), home: chat, named, ..Default::default() });
            self.outgoing_changed(&id, cx);
            self.pump(&to, cx);
        }
    }

    /// The window closing, or the app quitting, on messages their hosts haven't said they have (their last words still
    /// coming, a chat being started or cut back, their host away): sent now, as they were heard, each place's in order,
    /// and kept (client_core::unsent) till they're answered for, for the app to send as it next starts if they aren't.
    /// Meta's aren't: what it does, it does through this window.
    pub(super) fn send_unsent(&mut self) {
        let mut lines: Vec<(To, Vec<Message<Parts>>)> = Vec::new();
        for m in std::mem::take(&mut self.outbox).into_unsent() {
            // (Baude's own commands are for a window to do)
            let command = client_core::slash::local(&m.text).is_some() || client_core::side_panel::side_questions::btw(&m.text).is_some();
            if (m.text.trim().is_empty() && m.with.attachments.is_empty()) || (command && !m.with.spoken) { continue; }
            match lines.iter_mut().find(|(to, _)| *to == m.to) {
                Some((_, line)) => line.push(m),
                None => lines.push((m.to.clone(), vec![m])),
            }
        }
        for (to, line) in lines {
            match to {
                To::New => self.start_unsent(line),
                To::Chat(item) | To::Ask(item) => self.leave_unsent(item, line),
                To::Meta => {}
            }
        }
    }

    /// send_unsent, those for one chat, or one ask.
    fn leave_unsent(&self, to: HostItem, line: Vec<Message<Parts>>) {
        if self.network.removed(&to.host) { return; }
        let there = self.network.client(&to.host).is_some();
        let once = self.takes_once(&to.host);
        let mut leaving = Vec::new();
        for m in line {
            // (an older host's being given one it would take twice: left to it)
            if m.going() && there && !once && (m.queued || matches!(m.to, To::Ask(_))) { continue; }
            if let Some(sending) = &m.with.sending { sending.abort(); }
            let mut sent = self.as_sent(&m, if matches!(m.to, To::Ask(_)) { SentTo::Ask(to.clone()) } else { SentTo::Chat(to.clone()) });
            // (one not given to it yet: in the chat's queue, sent at once if it's at no turn)
            if m.waiting() { sent.queued = sent.files.is_empty() && matches!(sent.to, SentTo::Chat(_)); }
            leaving.push(Leaving { apart: apart(&m.with.attachments), again: m.going() || m.again || !there, kept: kept(&sent), sent });
        }
        self.runtime.spawn(leave(self.network.clone(), to, leaving));
    }

    /// send_unsent, those for a chat not started yet: started with them.
    fn start_unsent(&self, line: Vec<Message<Parts>>) {
        let Some(host) = self.host_for_new() else { return };
        if self.network.client(&host).is_none() { return; }
        let (cwd, options, named) = (self.new_chat_cwd(&host, self.cwd.clone()), self.new_chat_options(), self.new_host_name(&host));
        let network = self.network.clone();
        self.runtime.spawn(async move {
            // (its words with the request that starts it: one trip to its host, not two)
            let alone = line.first().filter(|m| m.with.attachments.is_empty()).map(|m| client_core::markdown_box::to_markdown(&m.text).trim().to_owned()).unwrap_or_default();
            let request = client_core::chat::start_request(cwd.as_deref(), &options, &alone, None, None);
            let Ok(started) = network.start_session(&host, &named, request).await else { return };
            let to = HostItem { host, id: started.id };
            // (the rest kept too, now there's a chat they're for: the app may be gone before their files are there)
            let leaving = line.into_iter().skip(usize::from(!alone.is_empty())).map(|m| {
                let files: Vec<client_core::restart::KeptFile> = m.with.attachments.iter().map(|h| h.attached().into()).collect();
                let sent = Unanswered { id: m.id, to: SentTo::Chat(to.clone()), text: m.text, queued: files.is_empty(), chat: None, files, named: named.clone(), cancelled: false, after: None };
                Leaving { apart: apart(&m.with.attachments), again: false, kept: kept(&sent), sent }
            }).collect();
            leave(network, to, leaving).await;
        });
    }
}

/// A message left as its window closes: what's kept of it, what goes in it and before it, whether its host may have it.
struct Leaving {
    sent: Unanswered,
    apart: Apart,
    again: bool,
    kept: Option<client_core::unsent::Kept>,
}

fn kept(sent: &Unanswered) -> Option<client_core::unsent::Kept> {
    client_core::unsent::keep(sent).inspect_err(|e| eprintln!("baude: a message not kept as its window closed: {e}")).ok()
}

/// Those left for one chat, or one ask, sent in order, each let go of as its host answers.
async fn leave(network: Network, to: HostItem, leaving: Vec<Leaving>) {
    for Leaving { sent, apart: (attached, files), again, kept } in leaving {
        let text = client_core::markdown_box::to_markdown(&sent.text).trim().to_owned();
        let needs_once = sent.queued || matches!(sent.to, SentTo::Ask(_));
        let going = Sent { host: &to.host, id: &sent.id, again, needs_once };
        let chat = sent.chat.as_ref().unwrap_or(&to);
        let answer = match files_first(&network, chat, going, text, &files).await {
            Err(e) => Err(e),
            Ok((text, going)) => network.answered(going, |client, once| {
                let (to, id, text, attached) = (to.id.clone(), sent.id.clone(), text.clone(), attached.clone());
                let (ask, queued) = (matches!(sent.to, SentTo::Ask(_)), sent.queued);
                async move {
                    if ask {
                        client.inbox_say_as(&to, once.then_some(&id), &text, &attached).await
                    } else if queued {
                        client.queue_add(&to, client_core::queue::message_as(id, &text)).await.map(|_| ())
                    } else {
                        client.send_chat_as(&to, &id, &text, &attached).await
                    }
                }
            }).await,
        };
        // (refused: kept, for the app to put back in its box, and say why, as it next starts; its host removed: let go)
        if (answer.is_ok() || network.removed(&to.host)) && let Some(kept) = kept { kept.let_go(); }
    }
}

/// A message's files given to its chat's host: its words then, saying where they are, and it as it's to be sent (its
/// host's connection may have gone since: it waits for it, its files being there).
async fn files_first<'a>(network: &Network, chat: &HostItem, sent: Sent<'a>, text: String, files: &[(GivenFile, Progress)]) -> Result<(String, Sent<'a>), Error> {
    if files.is_empty() { return Ok((text, sent)); }
    let read = |file: &GivenFile, at, most| {
        let file = file.clone();
        async move { from_disk(&file, at, most).await }
    };
    let text = network.send_files(chat, sent, &text, files, read).await?;
    Ok((text, Sent { again: sent.again || network.client(sent.host).is_none(), ..sent }))
}

/// A queued message taken out of its host's queue, told till it answers: one out already is no different taken out again.
pub(super) async fn dropped(network: &Network, chat: &HostItem, id: &str, again: bool) -> Result<ChatQueue, Error> {
    let sent = Sent { host: &chat.host, id: &format!("drop {id}"), again, needs_once: false };
    network.answered(sent, |client, _| {
        let (chat, id) = (chat.id.clone(), id.to_owned());
        async move { client.queue_drop(&chat, &id).await }
    }).await
}
