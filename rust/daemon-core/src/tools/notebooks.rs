//! Record's notebooks on any host, for an agent outside the apps (`baude-daemon mcp`, the baude-mcp command):
//! list_notebooks, list_pages, read_page, and propose_edit, list_edits, revise_edit, withdraw_edit. Each is one or
//! two of the wire's requests (notes, edits, edit_propose, edit_revise, edit_withdraw), which the notebook's host
//! carries out: an edit waits there for the user to accept or reject in Record.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Error, mesh::Mesh};

type R<T> = Result<T, Error>;

const HOME: &str = "Home";

#[derive(Deserialize)]
struct Notebook {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    pages: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Notebooks {
    #[serde(default)]
    notebooks: Vec<Notebook>,
}

#[derive(Deserialize)]
struct Edit {
    id: String,
    page: String,
    old: String,
    new: String,
    #[serde(default)]
    by: Option<String>,
    status: String,
    #[serde(default)]
    gone: bool,
}

#[derive(Deserialize)]
struct Edits {
    #[serde(default)]
    edits: Vec<Edit>,
    #[serde(default)]
    decided: Vec<Edit>,
}

#[derive(Deserialize)]
struct EditDone {
    edit: Edit,
    #[serde(default)]
    took_in: Vec<String>,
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

impl From<Edit> for EditSaid {
    fn from(e: Edit) -> Self {
        EditSaid {
            id: e.id,
            page: e.page,
            old_text: e.old,
            new_text: e.new,
            by: e.by,
            status: (e.status != "pending").then_some(e.status),
            note: e.gone.then_some(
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
fn page_named<'a>(pages: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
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

fn edit_answer(got: EditDone) -> Value {
    let e = got.edit;
    let text = if e.status == "pending" {
        let joined = if got.took_in.is_empty() {
            String::new()
        } else {
            format!(" It took in {}, now taken back.", got.took_in.join(", "))
        };
        format!(
            "Edit {} waits on {} for the user to accept or reject in Record; nothing is written until they accept \
             (list_edits with all says which).{joined}",
            e.id, e.page
        )
    } else {
        format!("Edit {} is taken back.", e.id)
    };
    let mut out = json!({"id": e.id, "page": e.page, "status": e.status, "text": text});
    if !got.took_in.is_empty() {
        out["took_in"] = json!(got.took_in);
    }
    out
}

fn typed<T: serde::de::DeserializeOwned>(v: Value) -> R<T> {
    serde_json::from_value(v)
        .map_err(|e| Error::value(format!("the host's answer wasn't as expected: {e}")))
}

/// The fields of args that are given (null: not given).
fn given(args: &Value, keys: &[&str]) -> serde_json::Map<String, Value> {
    keys.iter()
        .filter_map(|k| {
            args.get(*k)
                .filter(|v| !v.is_null())
                .map(|v| ((*k).to_owned(), v.clone()))
        })
        .collect()
}

/// One notebook tool's call; by: who's proposing edits.
pub(crate) fn call(mesh: &Mesh, by: &str, name: &str, args: &Value) -> R<Value> {
    let place = mesh.where_(args["host"].as_str())?;
    let ask = |op: &str, mut fields: serde_json::Map<String, Value>, timeout: f64| -> R<Value> {
        fields.insert("op".into(), json!(op));
        let got = mesh.request(&place, Value::Object(fields), timeout)?;
        match got["error"].as_str() {
            Some(e) => Err(Error::value(e)),
            None => Ok(got),
        }
    };
    let with_by = |mut f: serde_json::Map<String, Value>| {
        f.insert("by".into(), json!(by));
        f
    };
    match name {
        "propose_edit" => {
            let f = with_by(given(args, &["notebook", "page", "old_text", "new_text"]));
            return Ok(edit_answer(typed(ask("edit_propose", f, 30.0)?)?));
        }
        "revise_edit" => {
            let f = with_by(given(args, &["notebook", "id", "new_text", "old_text"]));
            return Ok(edit_answer(typed(ask("edit_revise", f, 30.0)?)?));
        }
        "withdraw_edit" => {
            return Ok(edit_answer(typed(ask(
                "edit_withdraw",
                given(args, &["notebook", "id"]),
                30.0,
            )?)?));
        }
        "list_edits" => {
            let got: Edits = typed(ask(
                "edits",
                given(args, &["notebook", "page", "all"]),
                30.0,
            )?)?;
            let mut out = json!({
                "notebook": args["notebook"],
                "waiting": got.edits.into_iter().map(EditSaid::from).collect::<Vec<_>>(),
            });
            if args["all"] == true {
                out["decided"] = json!(
                    got.decided
                        .into_iter()
                        .map(EditSaid::from)
                        .collect::<Vec<_>>()
                );
            }
            return Ok(out);
        }
        _ => {}
    }
    let books: Notebooks = typed(ask("notes", serde_json::Map::new(), 60.0)?)?;
    if name == "list_notebooks" {
        let notebooks: Vec<Value> = books
            .notebooks
            .iter()
            .map(|t| json!({"name": full_name(t), "pages": t.pages.len()}))
            .collect();
        return Ok(json!({"host": mesh.named(&place)["host_name"], "notebooks": notebooks}));
    }
    let nb = notebook_named(
        &books.notebooks,
        args["notebook"].as_str().unwrap_or_default(),
    )?;
    if name == "list_pages" {
        let pages: Vec<Value> = sorted_pages(&nb.pages)
            .into_iter()
            .map(|p| json!({"page": p, "chars": nb.pages[p].chars().count()}))
            .collect();
        return Ok(json!({"notebook": full_name(nb), "pages": pages}));
    }
    if name != "read_page" {
        return Err(Error::value(format!("no tool {name}")));
    }
    let asked = args["page"].as_str().unwrap_or_default();
    let page = page_named(&nb.pages, asked).ok_or_else(|| {
        Error::value(format!(
            "There's no page {asked:?} in {}: list_pages lists them.",
            full_name(nb)
        ))
    })?;
    let mut f = serde_json::Map::new();
    f.insert("notebook".into(), json!(nb.id));
    f.insert("page".into(), json!(page));
    let waiting: Edits = typed(ask("edits", f, 30.0)?)?;
    Ok(json!({
        "notebook": full_name(nb),
        "page": page,
        "text": nb.pages[page],
        "edits_waiting": waiting.edits.into_iter().map(EditSaid::from).collect::<Vec<_>>(),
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
