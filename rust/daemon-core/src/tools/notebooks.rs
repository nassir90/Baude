//! Record's notebooks on any host, for an agent outside the apps (`baude-daemon mcp`, the baude-mcp command):
//! list_notebooks, list_pages, read_page, and propose_edit, list_edits, revise_edit, withdraw_edit. Each is one or
//! two of the wire's requests (notes, edits, edit_propose, edit_revise, edit_withdraw), which the notebook's host
//! carries out: an edit waits there for the user to accept or reject in Record.

use std::collections::BTreeMap;

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};

use super::{
    Error, args,
    mesh::{Mesh, Told},
};

type R<T> = Result<T, Error>;

const HOME: &str = "Home";

/// A notebook as the tools read it: its id, its name, its pages.
struct Notebook {
    id: String,
    name: Option<String>,
    pages: BTreeMap<String, String>,
}

impl From<wire::Notebook> for Notebook {
    fn from(nb: wire::Notebook) -> Self {
        Notebook {
            id: nb.id.flatten().unwrap_or_default(),
            name: nb.name,
            pages: nb.pages.unwrap_or_default(),
        }
    }
}

/// A notebook tool's arguments.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Args {
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::given")]
    notebook: Option<String>,
    #[serde(deserialize_with = "args::given")]
    page: Option<String>,
    #[serde(deserialize_with = "args::given")]
    id: Option<String>,
    #[serde(deserialize_with = "args::given")]
    old_text: Option<String>,
    #[serde(deserialize_with = "args::given")]
    new_text: Option<String>,
    #[serde(deserialize_with = "args::given")]
    all: Option<bool>,
}

/// An edit as a tool gives it.
#[derive(Serialize)]
struct EditSaid {
    id: String,
    page: String,
    old_text: String,
    new_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}

impl From<wire::Edit> for EditSaid {
    fn from(e: wire::Edit) -> Self {
        EditSaid {
            id: e.id,
            page: e.page,
            old_text: e.old,
            new_text: e.new,
            by: e.by,
            status: (e.status != wire::EditStatus::Pending).then(|| super::mesh::tag(&e.status)),
            note: (e.gone == Some(true)).then_some(
                "what it replaces isn't on the page any more: revise its old_text, or withdraw it",
            ),
        }
    }
}

fn base_name(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn full_name(nb: &Notebook) -> String {
    let name = base_name(nb.name.as_deref().unwrap_or_default());
    if name.is_empty() {
        "Untitled".into()
    } else {
        name
    }
}

fn short_page(name: &str) -> &str {
    name.rsplit(':')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
}

/// The page a name means: its name, any case, or its own name past its parents'.
pub(crate) fn page_named<'a>(pages: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let name = name.trim();
    if let Some((p, _)) = pages.get_key_value(name) {
        return Some(p);
    }
    let lower = name.to_lowercase();
    let tests: [&dyn Fn(&str) -> bool; 2] = [&|p: &str| p.to_lowercase() == lower, &|p: &str| {
        short_page(p).to_lowercase() == lower
    }];
    for test in tests {
        let found: Vec<&str> = pages
            .keys()
            .map(String::as_str)
            .filter(|p| test(p))
            .collect();
        if let [one] = found.as_slice() {
            return Some(one);
        }
    }
    None
}

fn notebook_named<'a>(books: &'a [Notebook], name: &str) -> R<&'a Notebook> {
    let name = base_name(name);
    books
        .iter()
        .find(|t| t.id == name)
        .or_else(|| {
            books
                .iter()
                .find(|t| full_name(t).to_lowercase() == name.to_lowercase())
        })
        .ok_or_else(|| {
            Error::value(format!(
                "There's no notebook {name:?}: list_notebooks lists them."
            ))
        })
}

fn sorted_pages(pages: &BTreeMap<String, String>) -> Vec<&str> {
    let mut out: Vec<&str> = pages.keys().map(String::as_str).collect();
    out.sort_by_key(|p| (*p != HOME, p.to_lowercase()));
    out
}

/// An edit as propose_edit, revise_edit and withdraw_edit give it.
#[derive(Serialize)]
struct EditDone {
    id: String,
    page: String,
    status: wire::EditStatus,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    took_in: Option<Vec<String>>,
}

fn edit_answer(got: wire::EditReply) -> EditDone {
    let e = got.edit;
    let took_in = got.took_in.unwrap_or_default();
    let text = if e.status == wire::EditStatus::Pending {
        let joined = if took_in.is_empty() {
            String::new()
        } else {
            format!(" It took in {}, now taken back.", took_in.join(", "))
        };
        format!(
            "Edit {} waits on {} for the user to accept or reject in Record; nothing is written until they accept \
             (list_edits with all says which).{joined}",
            e.id, e.page
        )
    } else {
        format!("Edit {} is taken back.", e.id)
    };
    EditDone {
        id: e.id,
        page: e.page,
        status: e.status,
        text,
        took_in: (!took_in.is_empty()).then_some(took_in),
    }
}

#[derive(Serialize)]
struct EditsListed {
    notebook: Option<String>,
    waiting: Vec<EditSaid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decided: Option<Vec<EditSaid>>,
}

#[derive(Serialize)]
struct NotebookListed {
    name: String,
    pages: usize,
}

#[derive(Serialize)]
struct NotebooksListed {
    host: Option<String>,
    notebooks: Vec<NotebookListed>,
}

#[derive(Serialize)]
struct PageListed<'a> {
    page: &'a str,
    chars: usize,
}

#[derive(Serialize)]
struct PagesListed<'a> {
    notebook: String,
    pages: Vec<PageListed<'a>>,
}

#[derive(Serialize)]
struct PageRead<'a> {
    notebook: String,
    page: &'a str,
    text: &'a str,
    edits_waiting: Vec<EditSaid>,
}

fn needs(v: &Option<String>, key: &str) -> R<String> {
    v.clone().ok_or_else(|| Error::key(key))
}

/// One notebook tool's call (its arguments: its agent's, any JSON object); by: who's proposing edits.
pub(crate) fn call(mesh: &Mesh, by: &str, call: &super::mcp::Arguments) -> R<Told> {
    let name = call.tool.as_str();
    let a: Args = call.read()?;
    let place = mesh.where_(a.host.as_deref())?;
    let edits = |notebook: Option<String>,
                 page: Option<String>,
                 all: Option<bool>|
     -> R<wire::EditsReply> {
        mesh.request_as(
            &place,
            wire::Edits {
                notebook,
                page,
                all,
                ..Default::default()
            },
            30.0,
        )
    };
    match name {
        "propose_edit" => {
            let got = mesh.request_as(
                &place,
                wire::EditPropose {
                    notebook: needs(&a.notebook, "notebook")?,
                    page: needs(&a.page, "page")?,
                    old_text: a.old_text.clone(),
                    new_text: needs(&a.new_text, "new_text")?,
                    by: by.to_owned(),
                    ..Default::default()
                },
                30.0,
            )?;
            return Ok(Told::json(&edit_answer(got)));
        }
        "revise_edit" => {
            let got = mesh.request_as(
                &place,
                wire::EditRevise {
                    notebook: needs(&a.notebook, "notebook")?,
                    id: needs(&a.id, "id")?,
                    new_text: needs(&a.new_text, "new_text")?,
                    old_text: a.old_text.clone(),
                    by: by.to_owned(),
                    ..Default::default()
                },
                30.0,
            )?;
            return Ok(Told::json(&edit_answer(got)));
        }
        "withdraw_edit" => {
            let got = mesh.request_as(
                &place,
                wire::EditWithdraw {
                    notebook: needs(&a.notebook, "notebook")?,
                    id: needs(&a.id, "id")?,
                    ..Default::default()
                },
                30.0,
            )?;
            return Ok(Told::json(&edit_answer(got)));
        }
        "list_edits" => {
            let got = edits(a.notebook.clone(), a.page.clone(), a.all)?;
            return Ok(Told::json(&EditsListed {
                notebook: a.notebook.clone(),
                waiting: got.edits.into_iter().map(EditSaid::from).collect(),
                decided: (a.all == Some(true)).then(|| {
                    got.decided
                        .unwrap_or_default()
                        .into_iter()
                        .map(EditSaid::from)
                        .collect()
                }),
            }));
        }
        _ => {}
    }
    let got: wire::NotesReply = mesh.request_as(&place, wire::Notes::default(), 60.0)?;
    if let Some(e) = got.error {
        return Err(Error::value(e));
    }
    let books: Vec<Notebook> = got
        .notebooks
        .unwrap_or_default()
        .into_iter()
        .map(Notebook::from)
        .collect();
    if name == "list_notebooks" {
        return Ok(Told::json(&NotebooksListed {
            host: mesh.named(&place).host_name,
            notebooks: books
                .iter()
                .map(|t| NotebookListed {
                    name: full_name(t),
                    pages: t.pages.len(),
                })
                .collect(),
        }));
    }
    let nb = notebook_named(&books, a.notebook.as_deref().unwrap_or_default())?;
    if name == "list_pages" {
        return Ok(Told::json(&PagesListed {
            notebook: full_name(nb),
            pages: sorted_pages(&nb.pages)
                .into_iter()
                .map(|p| PageListed {
                    page: p,
                    chars: nb.pages[p].chars().count(),
                })
                .collect(),
        }));
    }
    if name != "read_page" {
        return Err(Error::value(format!("no tool {name}")));
    }
    let asked = a.page.as_deref().unwrap_or_default();
    let page = page_named(&nb.pages, asked).ok_or_else(|| {
        Error::value(format!(
            "There's no page {asked:?} in {}: list_pages lists them.",
            full_name(nb)
        ))
    })?;
    let waiting = edits(Some(nb.id.clone()), Some(page.to_owned()), None)?;
    Ok(Told::json(&PageRead {
        notebook: full_name(nb),
        page,
        text: &nb.pages[page],
        edits_waiting: waiting.edits.into_iter().map(EditSaid::from).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(names: &[&str]) -> BTreeMap<String, String> {
        names
            .iter()
            .map(|n| ((*n).to_owned(), String::new()))
            .collect()
    }

    #[test]
    fn pages_are_found_by_any_case_or_their_own_name() {
        let p = pages(&["Home", "Work:Plans", "Ideas"]);
        assert_eq!(page_named(&p, "ideas"), Some("Ideas"));
        assert_eq!(page_named(&p, "plans"), Some("Work:Plans"));
        assert_eq!(page_named(&p, "nope"), None);
        assert_eq!(sorted_pages(&p), vec!["Home", "Ideas", "Work:Plans"]);
    }
}
