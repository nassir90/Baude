//! A Bot's bookmarks (BaudeInternal#621): what its person picked out to keep, each with a note, kept as its docs'
//! Bookmarks page (docs/Bookmarks.md: baude_notesync::bookmarks' format), so the Bot and its children read them as
//! they read the rest of its docs, and Record shows and edits them as a page of the Bot's notebook. bookmark_add puts
//! one first on the page (made if it isn't there); bookmarks reads them back as the page says them now.

use std::{fs, io, path::Path};

use baude_notesync::bookmarks::{self, Bookmark, Source};
use baude_wire::types as wire;

use crate::{docs::Said, state::bot_dir, wording::say};

/// The page's text as it is, "" if there's none yet.
fn page(docs: &Path) -> Result<String, Said> {
    let path = crate::docs::doc_path(docs, Some(bookmarks::DOC))?;
    match fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(crate::state::os_text(&e, Some(&path))),
    }
}

fn listed(bookmark: Bookmark) -> wire::Bookmark {
    let (source_label, source_link) = match bookmark.source {
        Some(Source { label, link }) => (Some(label), link),
        None => (None, None),
    };
    wire::Bookmark {
        title: bookmark.title,
        quote: bookmark.quote,
        note: bookmark.note,
        source_label,
        source_link,
        at: bookmark.at,
    }
}

fn reply(session: &str, text: String) -> wire::BookmarksReply {
    wire::BookmarksReply {
        session: session.to_owned(),
        path: bookmarks::DOC.to_owned(),
        bookmarks: bookmarks::parse(&text).into_iter().map(listed).collect(),
        text,
        ..Default::default()
    }
}

/// The bookmark asked for, made now; None if it has neither a passage nor a note.
fn made(asked: &wire::BookmarkAdd) -> Option<Bookmark> {
    let text = |t: &Option<String>| t.clone().unwrap_or_default();
    let label = text(&asked.source_label);
    let link = asked.source_link.clone().filter(|l| !l.trim().is_empty());
    let source = (!label.trim().is_empty() || link.is_some()).then_some(Source { label, link });
    let mut bookmark = Bookmark::new(&text(&asked.quote), &text(&asked.note), source);
    let title = text(&asked.title);
    if !title.trim().is_empty() {
        bookmark.title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    (!bookmark.is_empty()).then_some(bookmark)
}

/// bookmark_add: the bookmark put first on the Bot's Bookmarks page, kept in its docs' history; its bookmarks now.
pub(crate) fn add(dir: &Path, meta: &crate::meta::SessionMeta, asked: &wire::BookmarkAdd) -> Result<wire::BookmarksReply, Said> {
    if meta.bot.is_none() {
        return Err(say("host_errors.not_a_bot", &[]));
    }
    let Some(bookmark) = made(asked) else {
        return Err(say("host_errors.bookmark_empty", &[]));
    };
    let folder = bot_dir(dir, meta);
    let docs = crate::docs::docs_folder(&folder)?;
    let was = page(&docs)?;
    let existed = docs.join(bookmarks::DOC).is_file();
    // (what the person's accepted of the docs taken as it is before the write, so the write's theirs: below)
    crate::docs::reviewed_from_now(&docs)?;
    let text = bookmarks::add(&was, &bookmark);
    let write = wire::BotDocs {
        session: asked.session.clone(),
        action: wire::BotDocsAction::Write,
        path: Some(bookmarks::DOC.to_owned()),
        text: Some(text),
        ..Default::default()
    };
    let written = crate::docs::bot_docs(dir, meta, &write)?;
    // (the person's own bookmark: not put to them to accept as a change of the Bot's)
    crate::docs::accepted_too(&docs, bookmarks::DOC, existed, |seen| bookmarks::add(seen, &bookmark))?;
    Ok(reply(&asked.session, written.text.unwrap_or_default()))
}

/// bookmarks: the Bot's bookmarks as its Bookmarks page says them now.
pub(crate) fn list(dir: &Path, meta: &crate::meta::SessionMeta, asked: &wire::Bookmarks) -> Result<wire::BookmarksReply, Said> {
    if meta.bot.is_none() {
        return Err(say("host_errors.not_a_bot", &[]));
    }
    let docs = crate::docs::docs_folder(&bot_dir(dir, meta))?;
    Ok(reply(&asked.session, page(&docs)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot() -> crate::meta::SessionMeta {
        crate::meta::SessionMeta {
            id: "3bd74631-bded-430f-9ddb-c78c8765e783".into(),
            bot: Some(crate::meta::BotMeta { name: "Research".into(), since: None }),
            ..Default::default()
        }
    }

    fn asked(quote: &str, note: &str) -> wire::BookmarkAdd {
        wire::BookmarkAdd {
            session: bot().id,
            quote: Some(quote.into()),
            note: Some(note.into()),
            source_label: Some("Backstudy Optimisation Research".into()),
            source_link: Some("chat:3bd74631-bded-430f-9ddb-c78c8765e783".into()),
            ..Default::default()
        }
    }

    #[test]
    fn added_to_the_bots_bookmarks_page_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let meta = bot();
        let first = add(dir.path(), &meta, &asked("Spacing halves the review time.", "Check March.")).unwrap();
        assert_eq!(first.path, "Bookmarks.md");
        assert_eq!(first.bookmarks.len(), 1);
        assert_eq!(first.bookmarks[0].quote, "Spacing halves the review time.");
        assert_eq!(first.bookmarks[0].source_link.as_deref(), Some("chat:3bd74631-bded-430f-9ddb-c78c8765e783"));
        let second = add(dir.path(), &meta, &wire::BookmarkAdd { title: Some("Second".into()), ..asked("b", "") }).unwrap();
        assert_eq!(second.bookmarks.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["Second", "Spacing halves the review time"]);
        // (the page is a doc of the Bot's like any other: bot_docs reads it)
        let read = crate::docs::bot_docs(
            dir.path(),
            &meta,
            &wire::BotDocs { session: meta.id.clone(), action: wire::BotDocsAction::Read, path: Some("Bookmarks.md".into()), ..Default::default() },
        )
        .unwrap();
        assert_eq!(read.text.as_deref(), Some(second.text.as_str()));
        assert!(second.text.starts_with("# Bookmarks\n\n## Second\n"));
        // (the person's own: not a change of the Bot's for them to accept)
        let docs = crate::docs::docs_folder(&crate::state::bot_dir(dir.path(), &meta)).unwrap();
        let listed = crate::docs::bot_docs(
            dir.path(),
            &meta,
            &wire::BotDocs { session: meta.id.clone(), action: wire::BotDocsAction::List, review: Some(true), ..Default::default() },
        )
        .unwrap();
        assert!(
            !listed.changes.clone().unwrap_or_default().contains_key("Bookmarks.md"),
            "{:?} ({})",
            listed.changes,
            docs.display()
        );
        let listed = list(dir.path(), &meta, &wire::Bookmarks { session: meta.id.clone(), ..Default::default() }).unwrap();
        assert_eq!(listed.bookmarks, second.bookmarks);
    }

    #[test]
    fn a_bookmarks_page_the_bot_made_stays_the_bots_to_accept() {
        let dir = tempfile::tempdir().unwrap();
        let meta = bot();
        let docs_of = |action, path: Option<&str>, text: Option<&str>| wire::BotDocs {
            session: meta.id.clone(),
            action,
            path: path.map(str::to_owned),
            text: text.map(str::to_owned),
            review: Some(true),
            ..Default::default()
        };
        // (what's accepted taken from now: nothing yet; then the Bot writes the page)
        crate::docs::bot_docs(dir.path(), &meta, &docs_of(wire::BotDocsAction::List, None, None)).unwrap();
        crate::docs::bot_docs(dir.path(), &meta, &docs_of(wire::BotDocsAction::Write, Some("Bookmarks.md"), Some("# Bookmarks\n\nThe Bot's.\n")))
            .unwrap();
        add(dir.path(), &meta, &asked("mine", "")).unwrap();
        let listed = crate::docs::bot_docs(dir.path(), &meta, &docs_of(wire::BotDocsAction::List, None, None)).unwrap();
        assert!(listed.changes.unwrap_or_default().contains_key("Bookmarks.md"));
    }

    #[test]
    fn refused_when_empty_or_not_a_bot() {
        let dir = tempfile::tempdir().unwrap();
        assert!(add(dir.path(), &bot(), &asked("  ", "")).is_err());
        let chat = crate::meta::SessionMeta { bot: None, ..bot() };
        assert!(add(dir.path(), &chat, &asked("x", "")).is_err());
        let none = list(dir.path(), &bot(), &wire::Bookmarks { session: bot().id, ..Default::default() }).unwrap();
        assert!(none.bookmarks.is_empty() && none.text.is_empty());
    }
}
