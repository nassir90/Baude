//! A host's notebooks as Record lists them (recordhosts.py): any host's, through its connection (op notes), and its
//! Bots' docs among them, each a notebook of its own (ids "bot:SESSION", shown under the left bar's Bots tab apart from
//! the notebooks; this machine's own notebooks are records.json's, and only its Bots' docs come from its host). A
//! change goes back through the same op, each page with its text as it was, so one made there meanwhile is merged
//! rather than overwritten.

use std::collections::{BTreeMap, BTreeSet};

use baude_wire::types::{Notebook as WireNotebook, NotebookChange, Notes, NotesOp, NotesReply, Session};

use super::store::Notebook;
use crate::connection::Client;

/// A Bot's docs' notebook's id: then its session's.
pub const BOT_BOOK: &str = "bot:";
/// The Shared notebook's (the host's Shared docs): listed among the notebooks, not the Bots.
pub const SHARED_BOOK: &str = "bot:shared";

/// Is this notebook a Bot's docs (its host process's)?
pub fn is_bot_book(id: &str) -> bool {
    id.starts_with(BOT_BOOK)
}

/// A Bot's docs' notebook by its Bot's name: under Bots, the host's " (Bot)" says nothing more.
pub fn bot_name(notebook: &Notebook) -> String {
    let name = notebook.full_name();
    name.strip_suffix(" (Bot)").map(str::to_owned).unwrap_or(name)
}

fn notebook(book: WireNotebook) -> Option<Notebook> {
    let id = book.id.flatten().filter(|id| !id.is_empty())?;
    Some(Notebook {
        id,
        name: book.name.unwrap_or_default(),
        pages: book.pages.unwrap_or_default(),
        fresh: false,
        host: None,
        page: None,
        open: Vec::new(),
        created: None,
        messages: Vec::new(),
        rest: Default::default(),
    })
}

async fn ask(client: &Client, request: Notes) -> Result<NotesReply, String> {
    let reply: NotesReply = crate::host_ask::call(Some(client.clone()), &request).await?;
    match reply.error.clone() {
        Some(error) => Err(error),
        None => Ok(reply),
    }
}

/// A Bot as the Bots tab lists it: its docs' notebook, its name, how far it's nested (a sub-Bot under the Bot that
/// started it, as Baude's left bar has it) and its picture's stamp, if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct BotRow {
    pub book: String,
    pub session: String,
    pub name: String,
    pub depth: usize,
    pub picture: Option<String>,
}

/// What a host gave: its notebooks (its Bots' docs among them), its Bots in tree order, and the pictures asked for
/// (session, stamp, PNG).
#[derive(Default)]
pub struct Listing {
    pub books: Vec<Notebook>,
    pub rows: Vec<BotRow>,
    pub pictures: Vec<(String, String, Vec<u8>)>,
}

/// A Bot session as the tree's built from it: its id, name, picture stamp and the chat that started it.
pub struct BotSession {
    pub id: String,
    pub name: String,
    pub picture: Option<String>,
    pub parent: Option<String>,
}

/// Every Bot in tree order: each under the Bot that started it (spawned_by), at its depth; one whose starter isn't a
/// Bot here at the top. Those with docs in the order their books came, then those with none yet (a sub-Bot that
/// hasn't written any: its notebook empty till something's written in it).
pub fn tree(books: &[Notebook], sessions: &[BotSession]) -> Vec<BotRow> {
    let by_id: BTreeMap<&str, &BotSession> = sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut listed: Vec<&BotSession> = books
        .iter()
        .filter(|b| is_bot_book(&b.id) && b.id != SHARED_BOOK)
        .filter_map(|b| by_id.get(&b.id[BOT_BOOK.len()..]).copied())
        .collect();
    let with_books: BTreeSet<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    listed.extend(sessions.iter().filter(|s| !with_books.contains(s.id.as_str())));
    let ids: BTreeSet<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    // (each Bot's starter, if it's a Bot listed here)
    let parents: BTreeMap<&str, &str> = listed
        .iter()
        .filter_map(|s| s.parent.as_deref().filter(|p| *p != s.id && ids.contains(p)).map(|p| (s.id.as_str(), p)))
        .collect();
    fn walk(
        at: &BotSession,
        depth: usize,
        listed: &[&BotSession],
        parents: &BTreeMap<&str, &str>,
        seen: &mut BTreeSet<String>,
        out: &mut Vec<BotRow>,
    ) {
        if !seen.insert(at.id.clone()) {
            return;
        }
        out.push(BotRow {
            book: format!("{BOT_BOOK}{}", at.id),
            session: at.id.clone(),
            name: at.name.clone(),
            depth,
            picture: at.picture.clone(),
        });
        for child in listed.iter().filter(|c| parents.get(c.id.as_str()) == Some(&at.id.as_str())) {
            walk(child, depth + 1, listed, parents, seen, out);
        }
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for root in listed.iter().filter(|s| !parents.contains_key(s.id.as_str())) {
        walk(root, 0, &listed, &parents, &mut seen, &mut out);
    }
    out
}

/// A host's notebooks (its Bots' docs among them), its Bots' tree from its chats (sessions: as the network lists
/// them), and the pictures whose (session, stamp) isn't among those already had.
pub async fn list(client: &Client, sessions: &[Session], had: BTreeSet<(String, String)>) -> Result<Listing, String> {
    let reply = ask(
        client,
        Notes {
            op: NotesOp::Value,
            req: None,
            trace: None,
            action: None,
            have: Some(BTreeMap::new()),
            changes: None,
            moved: None,
        },
    )
    .await?;
    let books: Vec<Notebook> = reply.notebooks.unwrap_or_default().into_iter().filter_map(notebook).collect();
    let bots: Vec<BotSession> = sessions
        .iter()
        .filter(|s| s.archived != Some(true))
        .filter_map(|s| {
            let bot = s.bot.clone().flatten()?;
            Some(BotSession {
                id: s.id.clone(),
                name: bot.name,
                picture: bot.picture.flatten().map(|n| n.to_string()),
                parent: s.spawned_by.clone().flatten(),
            })
        })
        .collect();
    let rows = tree(&books, &bots);
    let mut pictures = Vec::new();
    for row in &rows {
        if let Some(stamp) = &row.picture
            && !had.contains(&(row.session.clone(), stamp.clone()))
            && let Ok(Some(png)) = client.bot_picture(&row.session).await
        {
            pictures.push((row.session.clone(), stamp.clone(), png));
        }
    }
    Ok(Listing { books, rows, pictures })
}

/// A change to one of a host's notebooks: pages written ({name: text}, None: deleted) with each one's text as it was
/// there (was).
pub fn pages_change(id: String, pages: BTreeMap<String, Option<String>>, was: BTreeMap<String, String>) -> NotebookChange {
    NotebookChange { id, name: None, pages: Some(Some(pages)), was: Some(Some(was)), new: None, drop: None }
}

/// A change written to a host's notebooks.
pub async fn write(client: &Client, change: NotebookChange) -> Result<(), String> {
    ask(
        client,
        Notes {
            op: NotesOp::Value,
            req: None,
            trace: None,
            action: Some("write".into()),
            have: None,
            changes: Some(vec![change]),
            moved: None,
        },
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bots_name_without_its_suffix() {
        let book = |id: &str| WireNotebook { id: Some(Some(id.into())), name: Some("Juniper (Bot)".into()), pages: None };
        assert!(notebook(WireNotebook { id: None, name: None, pages: None }).is_none());
        let n = notebook(book("bot:abc")).unwrap();
        assert_eq!(bot_name(&n), "Juniper");
        assert!(is_bot_book(&n.id) && !is_bot_book("acme"));
    }

    #[test]
    fn sub_bots_under_their_starter() {
        let book = |id: &str| notebook(WireNotebook { id: Some(Some(format!("bot:{id}"))), name: None, pages: None }).unwrap();
        // (e has no docs yet: listed after those that have, under its starter)
        let mut books = vec![book("a"), book("b"), book("c"), book("d")];
        // (a host's own notebook: not a Bot's)
        books.push(notebook(WireNotebook { id: Some(Some("acme".into())), name: None, pages: None }).unwrap());
        let s = |id: &str, parent: Option<&str>| BotSession {
            id: id.into(),
            name: id.to_uppercase(),
            picture: None,
            parent: parent.map(String::from),
        };
        // (c under a, b under c; d's starter isn't a Bot here: at the top)
        let rows =
            tree(&books, &[s("a", None), s("b", Some("c")), s("c", Some("a")), s("d", Some("zz")), s("e", Some("a"))]);
        let got: Vec<(&str, usize)> = rows.iter().map(|r| (r.session.as_str(), r.depth)).collect();
        assert_eq!(got, vec![("a", 0), ("c", 1), ("b", 2), ("e", 1), ("d", 0)]);
    }
}
