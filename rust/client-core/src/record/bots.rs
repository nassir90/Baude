//! This machine's Bots' docs as Record lists them (recordhosts' BOTS_HERE): its host process gives each Bot's docs as a
//! notebook of its own (op notes, ids "bot:SESSION"), shown under the left bar's Bots tab, apart from records.json's
//! notebooks; a page written in one goes back through the same op, with each page as it was before so a change the
//! Bot made meanwhile is merged rather than overwritten.

use std::collections::BTreeMap;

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

/// Every Bot's docs on this machine, as notebooks (the Shared one apart), in the host's order.
pub async fn list() -> Result<Vec<Notebook>, String> {
    let reply = ask(Notes {
        op: NotesOp::Value,
        req: None,
        trace: None,
        action: None,
        have: Some(BTreeMap::new()),
        changes: None,
        moved: None,
    })
    .await?;
    Ok(reply.notebooks.unwrap_or_default().into_iter().filter_map(notebook).collect())
}

/// Pages of a Bot's docs written ({name: text}), each with its text as it was read (was).
pub async fn write(
    id: String,
    pages: BTreeMap<String, String>,
    was: BTreeMap<String, String>,
) -> Result<(), String> {
    let change = NotebookChange {
        id,
        name: None,
        pages: Some(Some(pages.into_iter().map(|(k, v)| (k, Some(v))).collect())),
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
}
