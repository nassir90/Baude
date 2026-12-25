//! Record, Baude's notebooks: notebooks of pages of notes in Markdown, kept in
//! records.json; the Claude Code chats read beside them; a zip of them (export, the rolling backup). What both of
//! Record's frontends draw.

pub mod bookmarks;
pub mod export;
pub mod hosted;
pub mod kept_window;
pub mod listen;
pub mod markdown;
pub mod meta;
pub mod pages;
pub mod reading;
pub mod store;
pub mod transcripts;

use std::path::PathBuf;

use crate::folders;

/// Record keeps Meta first, followed by the shared folder views.
pub const RIGHT_PAGES: [crate::side_panel::Page; 2] =
    [crate::side_panel::Page::Files, crate::side_panel::Page::Git];

pub fn right_index(key: &str) -> usize {
    RIGHT_PAGES.iter().position(|page| page.key() == key).map_or(0, |i| i + 1)
}

/// The page at that place, by key (Meta's, the first: "meta").
pub fn right_key(index: usize) -> &'static str {
    index.checked_sub(1).and_then(|i| RIGHT_PAGES.get(i)).map_or("meta", |page| page.key())
}

/// Resolve a menu against the same editor or transcript, even if its tab moved.
#[derive(Clone, PartialEq, Eq)]
pub enum TabTarget<T> {
    Note(T),
    Deleted(String),
    Chat(String),
    Code(T),
    Feedback,
}

impl<T: Eq> TabTarget<T> {
    pub fn can_rename(&self) -> bool {
        matches!(self, Self::Chat(_))
    }

    pub fn find(&self, mut tabs: impl Iterator<Item = Self>) -> Option<usize> {
        tabs.position(|tab| &tab == self)
    }
}

#[test]
fn tab_menu_stays_with_its_target_and_meta_opens_first() {
    use TabTarget::*;
    let target = Chat("selected".into());
    let mut tabs = vec![Note(1), target.clone(), Code(1), Chat("other".into()), Feedback];
    assert!(target.can_rename());
    assert!(!tabs[0].can_rename());
    tabs.swap(1, 3);
    assert_eq!(target.find(tabs.iter().cloned()), Some(3));
    tabs.remove(3);
    assert_eq!(target.find(tabs.into_iter()), None);
    assert_eq!(right_index("meta"), 0);
    assert_eq!(right_index(""), 0);
    assert_eq!(right_index("files"), 1);
    assert_eq!(right_index("git"), 2);
    assert_eq!([0, 1, 2, 3].map(right_key), ["meta", "files", "git", "meta"]);
}

pub const APP_ID: &str = "dev.baude.Record";
/// A notebook's first page, never renamed or deleted.
pub const HOME: &str = "Home";
/// The heading words heard but not understood yet go under.
pub const TO_LEARN: &str = "To learn";

/// What the app is called.
pub fn noun(plural: bool) -> String {
    format!("Record{}", if plural { "s" } else { "" })
}

/// What there's one of per subject.
pub fn book(plural: bool) -> String {
    crate::copy::say(if plural { "record.books" } else { "record.book" }, &[])
}

/// The part of a name you choose: its spaces evened out.
pub fn base_name(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where Record keeps its notebooks: RECORD_DATA, else ~/Library/Application Support/Record on macOS, else
/// $XDG_DATA_HOME/record.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = folders::set("RECORD_DATA") {
        return dir;
    }
    if cfg!(target_os = "macos") {
        return folders::home().join("Library/Application Support/Record");
    }
    folders::data().join("record")
}

/// The rolling backup zip: in a .local folder, on a Mac too.
pub fn backup_zip() -> PathBuf {
    folders::data()
        .join("record")
        .join("notebooks-backup.zip")
}

/// How often the notes are rolled into the backup zip, and records.json copied to backups/ (10 minutes).
pub const BACKUP_EVERY_S: u64 = 600;
/// How many copies of records.json backups/ keeps.
pub const BACKUPS: usize = 50;
/// How soon a change is written.
pub const SAVE_MS: u64 = 250;

pub use crate::when::time_ago;

/// A chat's folder as Record lists it: ~ for home, the desktop app's scratch folders said so.
pub fn short_dir(dir: &str) -> String {
    if dir.is_empty() {
        return String::new();
    }
    if dir.contains("scratch-workspaces") {
        return crate::copy::say("chats.no_folder_desktop", &[]);
    }
    match std::path::Path::new(dir).strip_prefix(folders::home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.into(),
    }
}
