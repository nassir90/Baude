//! Record, Baude's notebooks (record.py, recordstore.py): notebooks of pages of notes in Markdown, kept in
//! records.json; the Claude Code chats read beside them; a zip of them (export, the rolling backup). What both of
//! Record's frontends draw.

pub mod bookmarks;
pub mod export;
pub mod hosted;
pub mod listen;
pub mod markdown;
pub mod meta;
pub mod pages;
pub mod store;
pub mod transcripts;

use std::path::PathBuf;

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
    format!("Notebook{}", if plural { "s" } else { "" })
}

/// The part of a name you choose: its spaces evened out.
pub fn base_name(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn home() -> PathBuf {
    crate::terminal::pty::home()
}

/// Where Record keeps its notebooks: RECORD_DATA, else ~/Library/Application Support/Record on macOS, else
/// $XDG_DATA_HOME/record (notes.data_dir).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RECORD_DATA").filter(|d| !d.is_empty()) {
        return dir.into();
    }
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support/Record");
    }
    xdg("XDG_DATA_HOME", ".local/share").join("record")
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}

/// The rolling backup zip (recordui.backup_zip): in a .local folder, on a Mac too.
pub fn backup_zip() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
        .join("record")
        .join("notebooks-backup.zip")
}

/// How often the notes are rolled into the backup zip, and records.json copied to backups/ (10 minutes).
pub const BACKUP_EVERY_S: u64 = 600;
/// How many copies of records.json backups/ keeps.
pub const BACKUPS: usize = 50;
/// How soon a change is written.
pub const SAVE_MS: u64 = 250;

/// How long ago a time (epoch seconds) was, in short: just now, 5m ago, 3h ago, 2d ago, 3w ago, 5mo ago, 2y ago.
pub fn time_ago(at: f64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let secs = (now - at).max(0.0) as u64;
    for (n, key) in [
        (365 * 86400, "time.years_ago"),
        (30 * 86400, "time.months_ago"),
        (7 * 86400, "time.weeks_ago"),
        (86400, "time.days_ago"),
        (3600, "time.hours_ago"),
        (60, "time.minutes_ago"),
    ] {
        if secs >= n {
            return crate::copy::say(key, &[("n", (secs / n).into())]);
        }
    }
    crate::copy::say("time.just_now", &[])
}

/// A chat's folder as Record lists it: ~ for home, the desktop app's scratch folders said so.
pub fn short_dir(dir: &str) -> String {
    if dir.is_empty() {
        return String::new();
    }
    if dir.contains("scratch-workspaces") {
        return crate::copy::say("chats.no_folder_desktop", &[]);
    }
    match std::path::Path::new(dir).strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.into(),
    }
}
