//! Bookmarks (BaudeInternal#621): a passage the person picks out to keep (highlighted in a chat, a page, a web page),
//! with a note, kept on a Bookmarks page: a Bot's (its docs' Bookmarks.md, through its host: bookmark_add, bookmarks),
//! or one of Record's own notebooks (its page Bookmarks, here). The page's format is baude_notesync::bookmarks', so
//! Record shows and edits it as any page, and Bots read it with the rest of their docs. What a head draws: the list
//! (bookmarks, newest first) and an Add bookmark box (quote picked, a note) on a selection's right-click menu.

pub use baude_notesync::bookmarks::{Bookmark, DOC, PAGE, Source, add, parse, remove};
use baude_wire::types::{BookmarkAdd, BookmarkAddOp, Bookmarks, BookmarksOp, BookmarksReply};

use super::store::Notebook;
use crate::connection::{Client, Error};

/// A bookmark added first on a notebook's Bookmarks page (made if it isn't there), the page left as it was otherwise.
pub fn add_to_notebook(notebook: &mut Notebook, bookmark: &Bookmark) {
    let page = notebook.pages.entry(PAGE.to_owned()).or_default();
    *page = add(page, bookmark);
    notebook.fresh = false;
}

/// A notebook's bookmarks, newest first (none if it has no Bookmarks page).
pub fn of_notebook(notebook: &Notebook) -> Vec<Bookmark> {
    notebook.pages.get(PAGE).map(|p| parse(p)).unwrap_or_default()
}

/// A wire bookmark (a host's answer's) as the page's.
pub fn from_wire(b: &baude_wire::types::Bookmark) -> Bookmark {
    Bookmark {
        title: b.title.clone(),
        quote: b.quote.clone(),
        note: b.note.clone(),
        source: (b.source_label.is_some() || b.source_link.is_some()).then(|| Source {
            label: b.source_label.clone().unwrap_or_default(),
            link: b.source_link.clone(),
        }),
        at: b.at.clone(),
    }
}

impl Client {
    /// A bookmark added to a Bot's Bookmarks page (bot: the Bot's session; for a passage in one of its chats, the Bot
    /// that chat's under). Its bookmarks as they are now.
    pub async fn bookmark_add(
        &self,
        bot: &str,
        quote: &str,
        note: &str,
        source: Option<&Source>,
    ) -> Result<BookmarksReply, Error> {
        let given = |t: &str| (!t.trim().is_empty()).then(|| t.to_owned());
        self.call::<_, BookmarksReply>(&BookmarkAdd {
            op: BookmarkAddOp::Value,
            req: None,
            trace: None,
            session: bot.to_owned(),
            quote: given(quote),
            note: given(note),
            title: None,
            source_label: source.map(|s| s.label.clone()).filter(|l| !l.trim().is_empty()),
            source_link: source.and_then(|s| s.link.clone()),
        })
        .await
    }

    /// A Bot's bookmarks as its Bookmarks page says them now, newest first.
    pub async fn bookmarks(&self, bot: &str) -> Result<BookmarksReply, Error> {
        self.call::<_, BookmarksReply>(&Bookmarks { op: BookmarksOp::Value, req: None, trace: None, session: bot.to_owned() })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bookmark_kept_in_a_notebook_goes_first_on_its_bookmarks_page() {
        let mut book = Notebook::new("Research");
        let first = Bookmark { at: "2026-12-16 10:00".into(), ..Bookmark::new("first passage", "", None) };
        let second = Bookmark {
            at: "2026-12-16 11:00".into(),
            ..Bookmark::new("second", "why it matters", Some(Source::chat("Backstudy", "3bd74631-bded-430f-9ddb-c78c8765e783")))
        };
        add_to_notebook(&mut book, &first);
        add_to_notebook(&mut book, &second);
        assert!(!book.fresh);
        let kept = of_notebook(&book);
        assert_eq!(kept, vec![second, first]);
        assert_eq!(kept[0].source.as_ref().and_then(Source::session), Some("3bd74631-bded-430f-9ddb-c78c8765e783"));
        let wire = baude_wire::types::Bookmark {
            title: kept[0].title.clone(),
            quote: kept[0].quote.clone(),
            note: kept[0].note.clone(),
            source_label: Some("Backstudy".into()),
            source_link: Some("chat:3bd74631-bded-430f-9ddb-c78c8765e783".into()),
            at: kept[0].at.clone(),
        };
        assert_eq!(from_wire(&wire), kept[0]);
    }
}
