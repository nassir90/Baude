//! This machine's Bots' docs as Record lists them (recordhosts' BOTS_HERE): its host process gives each Bot's docs as a
//! notebook of its own (op notes, ids "bot:SESSION"), shown under the left bar's Bots tab, apart from records.json's
//! notebooks; a page written in one goes back through the same op, with each page as it was before so a change the
//! Bot made meanwhile is merged rather than overwritten.

use std::collections::{BTreeMap, BTreeSet};

use baude_wire::types::{Notebook as WireNotebook, NotebookChange, Notes, NotesOp, NotesReply};

use super::store::Notebook;
use crate::connection::{Connection, Endpoint, Identity};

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
    let id = book.id.flatten()?;
    is_bot_book(&id).then(|| Notebook {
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

async fn ask(request: Notes) -> Result<NotesReply, String> {
    let connection = Connection::connect(&Endpoint::Local, &Identity { client: "record".into(), ..Identity::default() })
        .await
        .map_err(crate::host_ask::conn_error)?;
    let reply: NotesReply = connection.client.call(&request).await.map_err(crate::host_ask::conn_error)?;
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

/// What the host gave: every Bot's docs, the Bots in tree order, and the pictures asked for (session, stamp, PNG).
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
        .filter(|b| b.id != SHARED_BOOK)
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

/// Every Bot's docs on this machine, as notebooks (the Shared one apart), the Bots' tree, and the pictures whose
/// (session, stamp) isn't among those already had.
pub async fn list(had: BTreeSet<(String, String)>) -> Result<Listing, String> {
    let mut connection =
        Connection::connect(&Endpoint::Local, &Identity { client: "record".into(), ..Identity::default() })
            .await
            .map_err(crate::host_ask::conn_error)?;
    let reply: NotesReply = connection.client.call(&list_request()).await.map_err(crate::host_ask::conn_error)?;
    if let Some(error) = reply.error {
        return Err(error);
    }
    let books: Vec<Notebook> = reply.notebooks.unwrap_or_default().into_iter().filter_map(notebook).collect();
    // (the host's chats, for each Bot's picture and the Bot that started it: the desktop listing's first answer)
    let _inbox = connection.client.subscribe_desktop().await.map_err(crate::host_ask::conn_error)?;
    let sessions = crate::rt::timeout(std::time::Duration::from_secs(5), async {
        while let Some(update) = connection.updates.recv().await {
            if let crate::state::DesktopUpdate::Sessions(frame) = update {
                return frame.sessions.unwrap_or_default();
            }
        }
        Vec::new()
    })
    .await
    .unwrap_or_default();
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
            && let Ok(Some(png)) = connection.client.bot_picture(&row.session).await
        {
            pictures.push((row.session.clone(), stamp.clone(), png));
        }
    }
    Ok(Listing { books, rows, pictures })
}

fn list_request() -> Notes {
    Notes {
        op: NotesOp::Value,
        req: None,
        trace: None,
        action: None,
        have: Some(BTreeMap::new()),
        changes: None,
        moved: None,
    }
}

/// Pages of a Bot's docs written ({name: text}, None: deleted), each with its text as the host last had it (was).
pub async fn write(
    id: String,
    pages: BTreeMap<String, Option<String>>,
    was: BTreeMap<String, String>,
) -> Result<(), String> {
    let change = NotebookChange {
        id,
        name: None,
        pages: Some(Some(pages)),
        was: Some(Some(was)),
        new: None,
        drop: None,
    };
    ask(Notes {
        op: NotesOp::Value,
        req: None,
        trace: None,
        action: Some("write".into()),
        have: None,
        changes: Some(vec![change]),
        moved: None,
    })
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bots_books_taken() {
        let book = |id: &str| WireNotebook { id: Some(Some(id.into())), name: Some("Juniper (Bot)".into()), pages: None };
        assert!(notebook(book("acme")).is_none());
        let n = notebook(book("bot:abc")).unwrap();
        assert_eq!(bot_name(&n), "Juniper");
    }

    #[test]
    fn sub_bots_under_their_starter() {
        let book = |id: &str| notebook(WireNotebook { id: Some(Some(format!("bot:{id}"))), name: None, pages: None }).unwrap();
        // (e has no docs yet: listed after those that have, under its starter)
        let books = vec![book("a"), book("b"), book("c"), book("d")];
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
