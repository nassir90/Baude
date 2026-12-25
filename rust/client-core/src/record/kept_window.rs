//! Record's window as ☰ → Restart Record found it (Settings' Restart too), kept for the next process in the file
//! crate::restart writes. Only what nothing else has: the pages' words and the notebooks are records.json's.

use serde::{Deserialize, Serialize};

use super::meta::Passages;
use crate::{
    restart::{MetaFormKept, Place},
    state::HostItem,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptWindow {
    #[serde(flatten)]
    pub place: Place,
    /// The host picked and its notebook shown, by id (a Bot's docs too, which records.json doesn't name as open).
    pub host: String,
    pub notebook: Option<String>,
    /// Its tabs in their order, and the one shown.
    pub tabs: Vec<KeptTab>,
    pub shown: usize,
    /// How far down the page and the chat shown were scrolled.
    pub page_scroll: f32,
    pub chat_scroll: f32,
    /// A page's title being typed, not kept yet: the page, and what's typed.
    pub title: Option<(String, String)>,
    pub side: bool,
    pub panel: KeptPanel,
    /// The left bar and the right panel as they were before Maximise the Chat.
    pub maximised: Option<(bool, bool)>,
    /// What had the keys (None: neither a page nor Meta's box).
    pub keys: Option<Keys>,
    pub meta: KeptMeta,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptTab {
    /// blank: with nothing on it, so its host may not have it (it's sent none).
    Page {
        page: String,
        caret: usize,
        #[serde(default)]
        blank: bool,
    },
    Chat { path: String },
    Code { path: String },
    Feedback,
}

/// The right panel: whether it's open, its page (Meta's: "meta"), the width a drag gave it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptPanel {
    pub open: bool,
    pub page: String,
    pub width: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keys {
    Page,
    Title,
    Meta,
}

/// Meta's page: its conversation, and what's in its box.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptMeta {
    pub chat: Option<HostItem>,
    /// The host whose notebooks it's about.
    pub about: Option<String>,
    /// What it's to be told with the next message.
    pub told: Vec<String>,
    pub draft: MetaDraft,
    /// The message being reverted, not sent again yet: its uuid, and the box as it was before.
    pub revert: Option<(String, MetaDraft)>,
    pub caret: usize,
    /// Messages that weren't sent, for Restore Question.
    pub unsent: Vec<MetaDraft>,
    /// The forms Meta brought up, still open.
    pub forms: Vec<MetaFormKept>,
    /// Where it was read (None: at its end, where it stays as it's answered).
    pub read_at: Option<ReadAt>,
}

/// Where a conversation was read, told by what's said in it: what's before may not be held as it's opened again, and
/// more may have been said since.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadAt {
    /// Your last message at the view's top or above it, by its uuid; with none held there, the next below it (None:
    /// the conversation has none above, and starts there).
    pub after: Option<String>,
    /// The row at the view's top, counted from that message (or from the first; less than nothing: it's above), and how
    /// far down it that is.
    pub rows: i64,
    pub into: f32,
}

/// What's written to Meta, not sent: the words, what they quote, and the notebook open then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetaDraft {
    pub text: String,
    pub passages: Passages,
    pub notebook: Option<String>,
}

/// A caret kept for a text that may have been changed since: never past its end, nor inside a letter.
pub fn caret_in(text: &str, caret: usize) -> usize {
    text.floor_char_boundary(caret)
}

#[test]
fn a_kept_window_reads_back_whole_and_one_with_less_in_it_too() {
    let mut quote = Passages::default();
    quote.pick("steep it for three minutes", false);
    let window = KeptWindow {
        place: Place { size: Some((1100, 700)), position: Some((40, 60)), maximized: false },
        host: "here".into(),
        notebook: Some("bot:7".into()),
        tabs: vec![KeptTab::Page { page: "Tea".into(), caret: 4, blank: false }, KeptTab::Chat { path: "/a.jsonl".into() }, KeptTab::Feedback],
        shown: 1,
        title: Some(("Tea".into(), "Teas".into())),
        panel: KeptPanel { open: true, page: "git".into(), width: Some(420.) },
        maximised: Some((true, false)),
        keys: Some(Keys::Meta),
        meta: KeptMeta { draft: MetaDraft { text: "Which?".into(), passages: quote, notebook: None }, caret: 3, read_at: Some(ReadAt { after: Some("u1".into()), rows: 2, into: 80. }), revert: Some(("u1".into(), MetaDraft::default())), ..Default::default() },
        ..Default::default()
    };
    let json = serde_json::to_string(&window).unwrap();
    assert!(json.contains(r#""size":[1100,700]"#), "{json}");
    assert_eq!(serde_json::from_str::<KeptWindow>(&json).unwrap(), window);
    let less: KeptWindow = serde_json::from_str(r#"{"notebook": "a", "tabs": [{"page": {"page": "Home", "caret": 0}}]}"#).unwrap();
    assert_eq!((less.notebook.as_deref(), less.tabs.len(), less.place), (Some("a"), 1, Place::default()));
}

#[test]
fn a_caret_stays_inside_a_text_changed_since() {
    assert_eq!(caret_in("tea", 9), 3);
    assert_eq!(caret_in("té", 2), 1);
    assert_eq!(caret_in("té", 3), 3);
}
