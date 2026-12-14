//! What a page engine (WebKitGTK on Linux: web.rs; WKWebView on macOS: mac.rs) tells the window, in the window's
//! terms: a page asks to open another, closes itself, asks something of the user (an alert, confirm or prompt, a
//! site's sign-in, files to upload), or a download's done. The window answers each (asking the user, or keeping it
//! for the Bot's tools: prompts, answer_prompt).

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use super::web::{Opener, Page};

/// A page's alert, confirm or prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
}

impl DialogKind {
    /// What prompts calls it (PromptInfo.kind).
    pub fn name(self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::Confirm => "confirm",
            Self::Prompt => "prompt",
        }
    }
}

/// How a page's dialog was answered.
pub enum DialogAnswer {
    Alert,
    Confirm(bool),
    /// The text given, or None: cancelled.
    Prompt(Option<String>),
}

/// A site's own sign-in (HTTP authentication): where, and whether a sign-in there has failed already.
pub struct SignIn {
    pub host: String,
    pub realm: String,
    pub failed_before: bool,
}

/// Files for a page's file input: whether it takes more than one, and folders.
pub struct Files {
    pub multiple: bool,
    pub folders: bool,
}

/// What a page tells its window. Each FnOnce is called once, whatever happens (an engine waits on its answer).
pub trait PageEvents {
    #[cfg(target_os = "macos")]
    fn allow_navigation(&self, url: &str) -> bool;
    /// The page asks for a page of its own (window.open, a link to a new window): the new page, made in a tab of
    /// its own on what the engine gives (opener), or None to refuse.
    fn opened(&self, opener: Opener) -> Option<Rc<Page>>;
    /// The page closed itself (window.close).
    fn closed(&self, page: &Rc<Page>);
    /// The page went on to another (another document committed in its place: not a fragment's move, a download or a 204):
    /// what it asked that's still waiting (a sign-in, files) let go of, answered as cancelled.
    fn moved_on(&self, page: &Rc<Page>);
    fn dialog(
        &self,
        page: &Rc<Page>,
        kind: DialogKind,
        message: String,
        default: String,
        finish: Box<dyn FnOnce(DialogAnswer)>,
    );
    /// answer: (user, password), or None to cancel.
    fn sign_in(
        &self,
        page: &Rc<Page>,
        asked: SignIn,
        answer: Box<dyn FnOnce(Option<(String, String)>)>,
    );
    /// finish: the files chosen, or None to cancel.
    fn files(&self, page: &Rc<Page>, asked: Files, finish: Box<dyn FnOnce(Option<Vec<PathBuf>>)>);
    /// A download's done: where it went, or why it didn't.
    fn saved(&self, path: &Path, why: Option<String>);
}
