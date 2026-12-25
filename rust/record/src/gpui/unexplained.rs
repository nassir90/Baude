//! The nouns a chat's replies take as known that nothing in it, nor in the notebook's pages, introduced ("the platform"),
//! drawn in red (baude-nouns finds them, off the UI thread).

use std::{
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
    time::Duration,
};

use baude_nouns::{Message, Tracker};
use gpui::{Context, Task};
use gpui_kit::text::WordFinder;

use super::{Record, Said, Tab};

/// How long a chat's left alone before it's looked through: more of it may be on its way.
const WAIT: Duration = Duration::from_millis(1500);

/// One chat's marks, and the look through it that's due or under way (a newer one takes its place: only the newest's
/// answer is used).
#[derive(Default)]
pub(super) struct Marks {
    replies: Vec<Reply>,
    tracker: Arc<Mutex<Tracker>>,
    looking: Option<Task<()>>,
    /// The notebook's pages as they were when it was last asked for (a hash of them).
    known: u64,
}

struct Reply {
    text: String,
    finder: Option<WordFinder>,
}

impl Marks {
    /// What's red in the chat's item at index, if it still says what was looked through.
    pub(super) fn of(&self, index: usize, text: &str) -> Option<WordFinder> {
        self.replies.get(index).filter(|r| r.text == text)?.finder.clone()
    }
}

impl Record {
    /// In a moment, the chat at path looked through again: it was opened, it grew, or the pages changed.
    pub(super) fn mark_unexplained_soon(&mut self, path: &str, cx: &mut Context<Self>) {
        let watched = path.to_owned();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAIT).await;
            let Ok(Some(look)) = this.update(cx, |this, cx| {
                let (messages, known) = this.unexplained_ask(&watched)?;
                let tracker = this.chat_at(&watched)?.unexplained.tracker.clone();
                Some(cx.background_executor().spawn(async move { look_through(&tracker, messages, &known) }))
            }) else {
                return;
            };
            let replies = look.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(chat) = this.chat_at(&watched) {
                    chat.unexplained.replies = replies;
                    cx.notify();
                }
            });
        });
        let known = self.pages_hash();
        if let Some(chat) = self.chat_at(path) {
            chat.unexplained.looking = Some(task);
            chat.unexplained.known = known;
        }
    }

    /// The chat at path looked through again if it's the tab shown and the pages have changed since, however they did: written
    /// in, another notebook open, a page from a Bot or another host.
    pub(super) fn known_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(Tab::Chat(chat)) = self.tabs.get(self.selected)
            && chat.chat.path == path
            && chat.unexplained.known != self.pages_hash()
        {
            self.mark_unexplained_soon(path, cx);
        }
    }

    fn pages_hash(&self) -> u64 {
        let mut hash = std::hash::DefaultHasher::new();
        self.notebook().map(|book| &book.pages).hash(&mut hash);
        hash.finish()
    }

    fn chat_at(&mut self, path: &str) -> Option<&mut super::Chat> {
        self.tabs.iter_mut().find_map(|t| match t {
            Tab::Chat(c) if c.chat.path == path => Some(c),
            _ => None,
        })
    }

    /// The chat's messages and the notebook's pages as they are now. A page's To learn list isn't what you know.
    fn unexplained_ask(&mut self, path: &str) -> Option<(Vec<Message>, Vec<String>)> {
        let known = self.notebook().map_or_else(Vec::new, |book| {
            book.pages.values().map(|page| client_core::record::pages::without_to_learn(page)).collect()
        });
        let messages = self.chat_at(path)?.records.items.iter().map(|said| Message {
            text: said.text().to_owned(),
            marked: matches!(said, Said::Assistant { .. }),
        });
        Some((messages.collect(), known))
    }
}

fn look_through(tracker: &Mutex<Tracker>, messages: Vec<Message>, known: &[String]) -> Vec<Reply> {
    let mut tracker = tracker.lock().unwrap_or_else(|e| e.into_inner());
    let found = tracker.unexplained(&messages, known);
    messages
        .into_iter()
        .zip(found)
        .map(|(message, phrases)| Reply {
            text: message.text,
            finder: (!phrases.is_empty()).then(|| Arc::new(move |text: &str| baude_nouns::find(&phrases, text)) as WordFinder),
        })
        .collect()
}

#[cfg(feature = "snapshot")]
impl Record {
    /// (tests/unexplained.sh) What's red in the chat read, a line a reply, each time it's been looked through; words written on
    /// the notebook's Home page after the first time, the chat still shown.
    pub(super) fn unexplained_scene(&mut self, mut words: Option<String>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last = String::new();
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let Ok(now) = this.update(cx, |this, _| {
                    let Some(Tab::Chat(chat)) = this.tabs.get(this.selected) else { return String::new() };
                    let items = &chat.records.items;
                    let red = |(i, said): (usize, &Said)| {
                        let find = chat.unexplained.of(i, said.text())?;
                        let words = |r: std::ops::Range<usize>| said.text()[r].split_whitespace().collect::<Vec<_>>().join(" ");
                        Some(find(said.text()).into_iter().map(words).collect::<Vec<_>>().join(", "))
                    };
                    let looked = chat.unexplained.replies.len();
                    format!("Unexplained in {looked}: {}", items.iter().enumerate().filter_map(red).collect::<Vec<_>>().join(" / "))
                }) else {
                    return;
                };
                if now != last {
                    eprintln!("{now}");
                    if now.len() > 30 && let Some(words) = words.take() {
                        let _ = this.update(cx, |this, _| {
                            this.notebook_mut().map(|book| book.pages.insert(super::HOME.to_owned(), words));
                        });
                    }
                    last = now;
                }
            }
        })
        .detach();
    }
}
