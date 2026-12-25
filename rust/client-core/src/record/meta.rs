//! Meta in Record: what its chat's started with (Record's prompt, the
//! app's tools relayed to Record: Meta's own SERVER), what it's told of the notebook open, and Record's own tools:
//! the pages added, deleted, moved and edited at once (each saying what it changed, so a turn's are undone as one),
//! and a page's text changed only by an edit proposed to the notebook's host, which the user accepts or rejects
//! (the host's edit ops: propose, revise, withdraw, list). A head keeps the notebooks and draws; this decides.

use std::collections::BTreeMap;

use baude_mcp::server::Tool;
use baude_wire::types as wire;

use super::{HOME, pages::relinked_pages, store::Notebook};
use crate::{
    copy::say,
    meta_forms::{Field, Form, Kind, Values},
    state::Settings,
};

/// Record's tools (tools/record_meta.json).
const TOOLS: &str = include_str!("../../tools/record_meta.json");
/// What Meta's proposals are by.
pub const BY: &str = "Meta";
/// The heading of words heard but not understood yet.
pub const TO_LEARN: &str = "To learn";
/// Of the notebook's pages, as much as its first message carries (past it: their files, to Read).
const NOTES_MOST: usize = 30_000;

/// Record's tools, as tools/list says them.
pub fn tools() -> Vec<Tool> {
    baude_mcp::server::listed(TOOLS, None)
}

/// Meta's prompt in Record (RECORD_PROMPT).
pub fn system_prompt() -> String {
    say("record_meta.system", &[("name", say("meta_settings.title", &[]).into()), ("to_learn", TO_LEARN.into())])
}

/// What Meta's chat in Record is started with: Meta's model and effort, Record's tools relayed back to it (its app
/// server), its prompt, and the first message (what was said, then the notebook open: first_message).
pub fn start(settings: &Settings, cwd: &str, first: String) -> Result<wire::Start, String> {
    let model = crate::meta::runnable(settings)?;
    Ok(wire::Start {
        op: wire::StartOp::Value,
        cwd: Some(cwd.to_owned()),
        // (Record's Meta changes only its pages, with its own tools)
        disallowed_tools: crate::meta::withheld(&model, false),
        model: Some(Some(model)),
        effort: settings.meta_effort.clone().filter(|e| !e.is_empty() && e != "default").map(Some),
        prompt: (!first.is_empty()).then_some(first),
        app_tools: Some(vec![crate::meta::SERVER.to_owned()]),
        system: Some(system_prompt()),
        mode: Some(Some("default".to_owned())),
        title: Some(Some(say("meta_settings.title", &[]))),
        attach: Some(true),
        ..Default::default()
    })
}

fn attr(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

/// Pages in the order a notebook lists them: Home first, then by name.
fn ordered(pages: &BTreeMap<String, String>) -> Vec<&String> {
    let mut names: Vec<&String> = pages.keys().collect();
    names.sort_by_key(|p| (p.as_str() != HOME, p.to_lowercase()));
    names
}

/// What Meta's told of the notebook open (notebook_said): its host and name, each page's text (as far as NOTES_MOST:
/// past it, its file to Read), and the folder the chat read is in (or why there's none).
pub fn notebook_said(host: &str, notebook: &Notebook, file_of: impl Fn(&str) -> String, chat_folder: Result<&str, &str>) -> (String, String) {
    let mut parts = vec![format!(r#"<notebook host="{}" name="{}">"#, attr(host), attr(&notebook.full_name()))];
    let mut left = NOTES_MOST;
    for name in ordered(&notebook.pages) {
        let text = notebook.pages[name].trim();
        let file = attr(&file_of(name));
        if text.is_empty() {
            parts.push(format!(r#"<page name="{}" file="{file}">(empty)</page>"#, attr(name)));
        } else if text.len() <= left {
            parts.push(format!("<page name=\"{}\" file=\"{file}\">\n{text}\n</page>", attr(name)));
            left -= text.len();
        } else {
            parts.push(format!(r#"<page name="{}" file="{file}">(not put here: Read its file)</page>"#, attr(name)));
        }
    }
    parts.push(format!(
        "The chat read's folder: {}",
        match chat_folder {
            Ok(folder) => folder.to_owned(),
            Err(why) => format!("none ({why})"),
        }
    ));
    parts.push("</notebook>".into());
    let brief = [&parts[0], &parts[parts.len() - 2], &parts[parts.len() - 1]].map(String::as_str).join("\n");
    (parts.join("\n"), brief)
}

/// What Meta's told while no notebook's open (none_open_said): that, and the notebooks there are, with their pages.
pub fn none_open_said(host: &str, notebooks: &[&Notebook]) -> (String, String) {
    let none = format!(r#"<no-notebook-open host="{}"/>"#, attr(host));
    if notebooks.is_empty() {
        return (format!("{none} (and there are no notebooks on it yet)"), none);
    }
    let books = notebooks.iter().take(30).map(|n| {
        let pages: Vec<&str> = ordered(&n.pages).into_iter().take(40).map(String::as_str).collect();
        format!(r#"<notebook name="{}">{}</notebook>"#, attr(&n.full_name()), pages.join(", "))
    });
    (std::iter::once(none.clone()).chain(books).collect::<Vec<_>>().join("\n"), none)
}

/// The words sent to Meta are separate from the compact label in the composer.
#[derive(Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Passages {
    pub picks: Vec<String>,
    pub page: Option<String>,
    /// The chat they were picked in: its project's names go with them.
    pub chat: Option<super::store::OpenChat>,
    pub limited: bool,
    truncated: Option<usize>,
}

impl Passages {
    /// None picked yet, in this chat.
    pub fn of_chat(chat: &super::store::OpenChat) -> Self {
        Self { chat: Some(chat.clone()), ..Self::default() }
    }

    /// Shortening a live selection can retire its own quote, never another draft.
    pub fn update_note(&mut self, page: &str, body: &str, range: std::ops::Range<usize>, previous: Option<&Self>) -> bool {
        if let Some(next) = Self::note(page, body, range) {
            *self = next;
        } else if self.page.as_deref() == Some(page) && previous == Some(self) {
            *self = Self::default();
        } else {
            return false;
        }
        true
    }

    pub fn note(page: &str, body: &str, range: std::ops::Range<usize>) -> Option<Self> {
        let selected = body.get(range.clone())?;
        if selected.trim().chars().count() <= 2 { return None; }
        // Keep the fence and line-start context. Display bullets and Markdown
        // dashes have the same character count but different UTF-8 lengths.
        let text = if selected.contains(['•', '◦']) {
            let from = body[..range.start].chars().count();
            crate::markdown_box::to_markdown(body).chars().skip(from).take(selected.chars().count()).collect()
        } else {
            selected.to_owned()
        };
        let mut result = Self::default();
        result.pick(&text, false);
        result.page = Some(page.to_owned());
        Some(result)
    }

    pub fn pick(&mut self, text: &str, add: bool) {
        if text.trim().chars().count() <= 2 { return; }
        if !add || self.page.is_some() { *self = Self::default(); }
        // Identical words at different positions are distinct. The reader resolves overlaps.
        let left = 6000usize.saturating_sub(self.picks.iter().map(|s| s.chars().count()).sum());
        let value: String = text.chars().take(left).collect();
        self.limited = self.truncated.is_some() || value.len() < text.len();
        if !value.is_empty() && value.len() < text.len() { self.truncated = Some(self.picks.len()); }
        if !value.is_empty() { self.picks.push(value); }
    }

    pub fn remove(&mut self, index: usize) {
        self.picks.remove(index);
        self.truncated = self.truncated.and_then(|i| match i.cmp(&index) {
            std::cmp::Ordering::Less => Some(i),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(i - 1),
        });
        self.limited = self.truncated.is_some();
    }

    fn words(&self) -> String {
        if self.picks.len() == 1 { return self.picks[0].clone(); }
        self.picks.iter().enumerate().map(|(i, s)| format!("[{}] {s}", i + 1)).collect::<Vec<_>>().join("\n\n")
    }

    pub fn label(&self) -> Option<String> {
        if self.picks.is_empty() { return None; }
        let text = self.words().split_whitespace().collect::<Vec<_>>().join(" ");
        Some(match &self.page {
            None => text,
            Some(page) => format!("{} · {text}", super::pages::short_page(page)),
        })
    }

    /// Keep a typed Markdown quote untouched. Only a Record selection has this context trailer.
    pub fn message(&self, question: &str, file: &str, current: bool, names: &[crate::ref_search::RefItem]) -> String {
        if self.picks.is_empty() { return question.to_owned(); }
        let question = if question.is_empty() { say("record_meta.explain", &[]) } else { question.to_owned() };
        let text = self.words();
        let context = if let Some(page) = &self.page {
            let why = if self.limited {
                "Only the beginning of the selection is shown. Read the page before proposing an edit."
            } else if current {
                "A change to this selection is a propose_edit with this exact Markdown as old_text."
            } else {
                "The page changed after this passage was selected. Check the current page before proposing an edit."
            };
            format!("<selection page=\"{}\" file=\"{}\">\n{text}\n</selection>\n{why}", attr(page), attr(file))
        } else {
            let mut context = if self.picks.len() > 1 {
                format!("[passages, numbered as the user sees them]\n{text}\n[/passages]")
            } else {
                format!("[passage]\n{text}\n[/passage]")
            };
            let found = names.iter().filter(|n| !n.surface.is_empty() && text.contains(&n.surface))
                .take(30).map(|n| format!("- {}: {} {}", n.surface, n.what, n.summary)).collect::<Vec<_>>();
            if !found.is_empty() {
                context.push_str(&format!("\n[project names in it]\n{}\n[/project names]", found.join("\n")));
            }
            context
        };
        format!("{question}\n\n[Record selection]\n{context}")
    }
}

fn display_selection(text: &str) -> String {
    let Some((question, context)) = text.rsplit_once("\n\n[Record selection]\n") else { return text.into() };
    let Some((header, rest)) = context.split_once('\n') else { return text.into() };
    let (page, end) = match header {
        "[passage]" => (String::new(), "\n[/passage]"),
        "[passages, numbered as the user sees them]" => (String::new(), "\n[/passages]"),
        _ => {
            let Some((name, _)) = header.strip_prefix("<selection page=\"").and_then(|h| h.split_once("\" file=\"")) else { return text.into() };
            let name = name.replace("&quot;", "\"").replace("&lt;", "<").replace("&amp;", "&");
            (format!("{} · ", super::pages::short_page(&name)), "\n</selection>")
        }
    };
    let Some((words, _)) = rest.rsplit_once(end) else { return text.into() };
    let label = format!("{page}{}", words.split_whitespace().collect::<Vec<_>>().join(" "));
    let mut shown: String = label.chars().take(400).collect();
    if shown.len() < label.len() { shown.push('…'); }
    format!("> {shown}\n\n{question}")
}

#[test]
fn selected_passages_round_trip_as_one_quote() {
    let mut picks = Passages::default();
    assert_eq!(said_of("> typed\n\nhello"), "> typed\n\nhello");
    picks.pick("first", false);
    picks.pick("first", true);
    assert_eq!(picks.label().unwrap(), "[1] first [2] first");
    picks.pick(&"é".repeat(6000), true);
    picks.remove(0);
    assert!(picks.limited);
    picks.remove(1);
    assert!(!picks.limited);
    assert_eq!(said_of(&picks.message("", "", true, &[])), "> first\n\nWhat does this mean?");
    picks.pick("second\nline", true);
    assert_eq!(picks.label().unwrap(), "[1] first [2] second line");
    assert_eq!(said_of(&picks.message("Explain", "", true, &[])), "> [1] first [2] second line\n\nExplain");
    picks.pick(&"é\n".repeat(6100), false);
    assert!(picks.limited);
    assert!(!picks.label().unwrap().contains('\n'));
    assert!(said_of(&picks.message("Why", "", true, &[])).ends_with("…\n\nWhy"));
}

#[test]
fn short_note_selection_only_retires_its_own_quote() {
    let mut staged = Passages::default();
    staged.pick("saved chat", false);
    assert!(!staged.update_note("Home", "Journal", 0..1, None));
    assert_eq!(staged.label().as_deref(), Some("saved chat"));
    assert!(staged.update_note("Home", "Journal", 0..5, None));
    let live = staged.clone();
    assert!(!staged.update_note("Home", "Journal", 0..2, None));
    assert!(!staged.update_note("Other", "Journal", 0..2, Some(&live)));
    assert!(staged.update_note("Home", "Journal", 0..2, Some(&live)));
    assert!(staged.picks.is_empty());
}

#[test]
fn selected_notes_send_markdown_without_the_label() {
    let note = |text: &str| Passages::note("Home", text, 0..text.len());
    let fenced = "• List\n```\n• literal\n```";
    let at = fenced.find("• literal").unwrap();
    let code = Passages::note("Home", fenced, at..at+"• literal".len()).unwrap();
    assert_eq!(code.picks, ["• literal"]);
    assert!(note("\n  ").is_none());
    assert!(note("éé").is_none());
    let selected = note("• Ship Monday").unwrap();
    let msg = selected.message("Change", "Home.md", true, &[]);
    assert!(msg.contains("<selection page=\"Home\" file=\"Home.md\">\n- Ship Monday\n</selection>"));
    assert!(msg.contains("old_text"));
    let long = note(&"long ".repeat(1400)).unwrap();
    assert!(!long.message("Change", "", true, &[]).contains("old_text"));
    assert_eq!(said_of(&msg), "> Home · - Ship Monday\n\nChange");
}

/// A window keeps one Meta conversation. Implicit page targets are only valid
/// while the notebook from the most recent message is still open.
#[derive(Clone, Default)]
pub struct NotebookContext(Option<String>);

impl NotebookContext {
    pub fn changed(&self, current: Option<&str>) -> bool {
        self.0.as_deref() != current
    }

    pub fn target(&self, current: Option<&str>) -> Option<&str> {
        self.0.as_deref().filter(|id| Some(*id) == current)
    }

    pub fn sent(&mut self, current: Option<String>) {
        self.0 = current;
    }
}

/// The first message of Meta's chat in Record: what was said, then what it's told of where the user is.
pub fn first_message(settings: &Settings, app: &crate::state::AppState, said: &str, told: &str, brief: &str) -> String {
    let full = crate::meta::fresh_prompt(settings, app, said, told);
    if full == said { crate::meta::fresh_prompt(settings, app, said, brief) } else { full }
}

// ---- its forms: brought up in Meta's page for the user to finish and submit

/// The forms Record has: what each is for, as open_form lists them.
pub const FORMS: [(&str, &str); 2] = [
    ("new_page", "make a page in the notebook open (its name, the page it goes under, its text)"),
    ("new_notebook", "make a notebook"),
];
/// The values that aren't fields: the notebook a new page goes in, and the host picked, as its form came up.
const IN: &str = "notebook";
const ON: &str = "host";

fn form_book<'a>(values: &Values, books: &[&'a Notebook]) -> Option<&'a Notebook> {
    let id = values.get(IN)?;
    books.iter().find(|b| b.id == *id).copied()
}

/// A form by its name, as it is now: books are the picked host's notebooks.
pub fn form(name: &str, values: &Values, books: &[&Notebook]) -> Option<Form> {
    let named = |what| Field {
        name: "name",
        label: say("meta_app.its_name", &[]),
        what,
        kind: Kind::Text { placeholder: say("meta_app.its_name", &[]) },
    };
    Some(match name {
        "new_page" => {
            let pages = form_book(values, books).map(|b| ordered(&b.pages)).unwrap_or_default();
            let top = (String::new(), say("record_meta.top", &[]));
            Form {
                name: "new_page",
                heading: say("record_meta.new_page", &[]),
                body: form_book(values, books).map(|b| b.full_name()).unwrap_or_default(),
                verb: say("common.add", &[]),
                fields: vec![
                    named("the page's own name"),
                    Field {
                        name: "under",
                        label: say("record_meta.under", &[]),
                        what: "the page it goes under, or (the top)",
                        kind: Kind::Choice(std::iter::once(top).chain(pages.into_iter().map(|p| (p.clone(), p.clone()))).collect()),
                    },
                    Field { name: "text", label: say("tasks.text", &[]), what: "what it says, in Markdown (or empty)", kind: Kind::Long },
                ],
            }
        }
        "new_notebook" => Form {
            name: "new_notebook",
            heading: say("record_meta.new_notebook", &[]),
            body: String::new(),
            verb: say("common.create", &[]),
            fields: vec![named("the notebook's name")],
        },
        _ => return None,
    })
}

/// A form's values as it opens on the host picked, a new page's for the notebook Meta knows is open: Err says why it
/// can't be had now.
pub fn form_opened(name: &str, given: &Values, host: &str, open: Option<&str>, books: &[&Notebook]) -> Result<Values, String> {
    let mut values = Values::from([(ON.to_owned(), host.to_owned())]);
    if name == "new_page" {
        values.insert(IN.into(), open.ok_or("No notebook is open, or not the one you were told of: the user's next message says which is.")?.to_owned());
    }
    let Some(blank) = form(name, &values, books) else {
        return Err(format!("No form {name:?}: they're {}.", FORMS.map(|(n, what)| format!("{n} ({what})")).join(", ")));
    };
    crate::meta_forms::give(&mut values, &blank, given);
    Ok(crate::meta_forms::settled(&values, |v| form(name, v, books)))
}

/// What submitting a form makes: a page (its notebook's id, its whole name, its text), or a notebook of that name.
#[derive(Clone, Debug, PartialEq)]
pub enum Making {
    Page { notebook: String, page: String, text: String },
    Notebook(String),
}

/// What a form would make with these values on the host picked now, or what's still wrong with them.
pub fn form_makes(name: &str, values: &Values, host: &str, books: &[&Notebook]) -> Result<Making, String> {
    let get = |k: &str| values.get(k).map(String::as_str).unwrap_or_default();
    if get(ON) != host {
        return Err(say("record_meta.other_host", &[]));
    }
    match name {
        "new_page" => {
            let book = form_book(values, books).ok_or_else(|| say("record_meta.book_gone", &[]))?;
            let own = page_name(get("name"));
            if own.is_empty() {
                return Err(say("record_meta.page_needs_name", &[]));
            }
            let page = page_name(&format!("{}:{own}", get("under")));
            let there = book.pages.iter().any(|(p, text)| p.to_lowercase() == page.to_lowercase() && !text.trim().is_empty());
            if there {
                return Err(say("record_meta.page_exists", &[("name", page.as_str().into())]));
            }
            Ok(Making::Page { notebook: book.id.clone(), page, text: get("text").to_owned() })
        }
        "new_notebook" => free_book(get("name"), books.iter().copied()).map(Making::Notebook),
        _ => Err(format!("No form {name}")),
    }
}

/// name as a new notebook's, if none here has it.
fn free_book<'a>(name: &str, mut books: impl Iterator<Item = &'a Notebook>) -> Result<String, String> {
    let name = super::base_name(name);
    if name.is_empty() {
        return Err(say("record_meta.notebook_needs_name", &[]));
    }
    if books.any(|b| b.full_name().to_lowercase() == name.to_lowercase()) {
        return Err(say("record_meta.notebook_exists", &[("name", name.as_str().into())]));
    }
    Ok(name)
}

/// A new notebook of that name, as Meta's add_notebook and the form make one.
pub fn made_book(name: &str) -> Notebook {
    let mut made = Notebook::new(name);
    made.fresh = false;
    made
}

// ---- the pages: changed at once, each change saying what it was before

/// What a tool changed of the pages: what it says (an action's label), and each notebook's pages before it (by the
/// notebook's id: a page's text, or None: it wasn't there), so undoing it puts them back; the pages it moved
/// (old name -> new), for the head's tabs and lists to follow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PagesChange {
    pub label: String,
    pub before: BTreeMap<String, BTreeMap<String, Option<String>>>,
    pub moved: BTreeMap<String, String>,
}

/// Changes visible for the current Meta turn, scoped to one notebook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageMark<'a> {
    Added,
    Edited,
    Moved,
    Removed(&'a str),
}

pub fn page_marks<'a>(book: &Notebook, changes: impl IntoIterator<Item = &'a PagesChange>) -> BTreeMap<String, PageMark<'a>> {
    use PageMark::*;
    let changes: Vec<_> = changes.into_iter().filter(|c| c.before.contains_key(&book.id)).collect();
    if changes.is_empty() { return BTreeMap::new(); }
    // Recover each operation's result even when the name was reused.
    let mut present: std::collections::BTreeSet<&str> = book.pages.keys().map(String::as_str).collect();
    let mut deleted = std::collections::BTreeSet::new();
    for (i, change) in changes.iter().enumerate().rev() {
        for (page, was) in &change.before[&book.id] {
            if was.is_some() {
                if present.insert(page) && !change.moved.contains_key(page) {
                    deleted.insert((i,page));
                }
            } else {
                present.remove(page.as_str());
            }
        }
    }
    let mut marks = BTreeMap::new();
    for (i,change) in changes.into_iter().enumerate() {
        let Some(before) = change.before.get(&book.id) else { continue };
        let mut moved = BTreeMap::new();
        for (old, new) in &change.moved {
            let previous = marks.remove(old);
            if before.contains_key(new) {
                moved.insert(new.clone(), if previous == Some(Added) { Added } else { Moved });
            }
        }
        for (name, was) in before {
            if change.moved.contains_key(name) || moved.contains_key(name) { continue; }
            let mark = match (was, marks.get(name)) {
                (None, Some(Removed(_))) => Edited,
                (None, _) => Added,
                (Some(_), Some(Added | Moved)) => continue,
                (Some(_), _) => Edited,
            };
            marks.insert(name.clone(), mark);
        }
        marks.extend(moved);
        if change.moved.is_empty() {
            for (name, was) in before {
                if deleted.contains(&(i,name)) && let Some(text) = was {
                    if marks.get(name) == Some(&Added) {
                        marks.remove(name);
                    } else {
                        marks.insert(name.clone(), Removed(text.as_str()));
                    }
                }
            }
        }
    }
    marks.retain(|name, mark| book.pages.contains_key(name) != matches!(mark, Removed(_)));
    marks
}

impl PagesChange {
    /// Its pages put back as they were before, in the notebook (of those it changed).
    pub fn undo(&self, notebook: &mut Notebook) {
        for (page, was) in self.before.get(&notebook.id).into_iter().flatten() {
            match was {
                Some(text) => {
                    notebook.pages.insert(page.clone(), text.clone());
                }
                None => {
                    notebook.pages.remove(page);
                }
            }
        }
    }
}

/// A page's name as a tool gives it: its parts trimmed, without a leading or trailing ":".
pub fn page_name(raw: &str) -> String {
    raw.split(':').map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(":")
}

/// The page of the notebook a name means (any case; or its own name past its parents', if just one has it).
pub fn named_page(notebook: &Notebook, raw: &str) -> Result<String, String> {
    // (as it's named, exactly; then any case, if just one page has it; then its own name past its parents')
    for exact in [raw.trim().to_owned(), page_name(raw)] {
        if notebook.pages.contains_key(&exact) {
            return Ok(exact);
        }
    }
    let name = page_name(raw);
    let any_case: Vec<&String> = notebook.pages.keys().filter(|p| p.to_lowercase() == name.to_lowercase()).collect();
    if let [one] = any_case.as_slice() {
        return Ok((*one).clone());
    }
    let short: Vec<&String> = notebook
        .pages
        .keys()
        .filter(|p| p.rsplit(':').next().is_some_and(|s| s.to_lowercase() == name.to_lowercase()))
        .collect();
    match short.as_slice() {
        [one] => Ok((*one).clone()),
        _ => {
            let names: Vec<&str> = ordered(&notebook.pages).into_iter().take(40).map(String::as_str).collect();
            Err(format!("There's no page {raw:?} in this notebook. Its pages: {}.", names.join(", ")))
        }
    }
}

fn short(page: &str) -> &str {
    page.rsplit(':').next().unwrap_or(page)
}

/// add_page: a page added with its text (a page there already with words in it: that's propose_edit's).
pub fn add_page(notebook: &mut Notebook, page: &str, text: &str) -> Result<PagesChange, String> {
    let name = page_name(page);
    if name.is_empty() {
        return Err("A page's name is needed.".into());
    }
    if notebook.pages.get(&name).is_some_and(|t| !t.trim().is_empty()) {
        return Err(format!("There's a page {name} in {} already: propose_edit changes its text.", notebook.full_name()));
    }
    let was = notebook.pages.insert(name.clone(), text.to_owned());
    Ok(PagesChange {
        label: format!("Added {}", short(&name)),
        before: [(notebook.id.clone(), [(name, was)].into())].into(),
        moved: BTreeMap::new(),
    })
}

/// delete_page: a page deleted (not Home); its sub-pages stay.
pub fn delete_page(notebook: &mut Notebook, page: &str) -> Result<PagesChange, String> {
    let name = named_page(notebook, page)?;
    if name == HOME {
        return Err(format!("{HOME} can't be deleted."));
    }
    let was = notebook.pages.remove(&name);
    Ok(PagesChange {
        label: format!("Deleted {}", short(&name)),
        before: [(notebook.id.clone(), [(name, was)].into())].into(),
        moved: BTreeMap::new(),
    })
}

/// Where old_text is in text (place_change): its offset and the text it replaces, or why it can't be placed. Once,
/// as given or with its spaces either side left out; empty, the text's end.
pub fn place(text: &str, old: &str) -> Result<(usize, String), String> {
    if old.is_empty() {
        return Ok((text.len(), String::new()));
    }
    for want in [old, old.trim()] {
        if want.is_empty() {
            continue;
        }
        let at: Vec<usize> = text.match_indices(want).map(|(i, _)| i).collect();
        match at.as_slice() {
            [one] => return Ok((*one, want.to_owned())),
            [] => continue,
            many => {
                return Err(format!(
                    "old_text is in the page {} times: give more of what's around it, so it's there once.",
                    many.len()
                ));
            }
        }
    }
    Err("old_text isn't in the page as it is now: copy it exactly from the page as it is now.".into())
}

/// edit_page: a page's text changed at once (part of the turn's change: undone with it).
pub fn edit_page(notebook: &mut Notebook, page: &str, old: &str, new: &str) -> Result<PagesChange, String> {
    let name = named_page(notebook, page)?;
    if old == new {
        return Err("new_text is old_text: that changes nothing.".into());
    }
    let text = notebook.pages.get(&name).cloned().unwrap_or_default();
    let (at, found) = place(&text, old)?;
    let now = format!("{}{new}{}", &text[..at], &text[at + found.len()..]);
    notebook.pages.insert(name.clone(), now);
    Ok(PagesChange {
        label: format!("Edited {}", short(&name)),
        before: [(notebook.id.clone(), [(name, Some(text))].into())].into(),
        moved: BTreeMap::new(),
    })
}

/// move_pages within one notebook: each page (with its sub-pages) under another (empty: the top), its own name
/// kept; links to them follow (relinked_pages).
pub fn move_pages(notebook: &mut Notebook, pages: &[String], under: &str) -> Result<PagesChange, String> {
    let under = page_name(under);
    let names: Vec<String> = pages.iter().map(|p| named_page(notebook, p)).collect::<Result<_, _>>()?;
    if names.is_empty() {
        return Err("Which pages? pages is empty.".into());
    }
    if names.iter().any(|n| n == HOME) {
        return Err(format!("{HOME} stays where it is."));
    }
    let mut moved = BTreeMap::new();
    for old in &names {
        if under == *old || under.starts_with(&format!("{old}:")) {
            return Err(format!("{old} can't go under itself."));
        }
        let new = if under.is_empty() { short(old).to_owned() } else { format!("{under}:{}", short(old)) };
        for n in notebook.pages.keys().filter(|n| *n == old || n.starts_with(&format!("{old}:"))) {
            moved.insert(n.clone(), format!("{new}{}", &n[old.len()..]));
        }
    }
    moved.retain(|k, v| k != v);
    // (nothing to move: said, not a failure; nothing changed)
    if moved.is_empty() {
        return Ok(PagesChange { label: "They're there already.".into(), ..Default::default() });
    }
    if let Some(clash) = moved.values().find(|to| notebook.pages.contains_key(*to) && !moved.contains_key(*to)) {
        return Err(format!("There's a page {clash} in {} already.", notebook.full_name()));
    }
    let was = notebook.pages.clone();
    let now = relinked_pages(&was, &moved);
    let before: BTreeMap<String, Option<String>> = was
        .keys()
        .chain(now.keys())
        .filter(|k| was.get(*k) != now.get(*k))
        .map(|k| (k.clone(), was.get(k).cloned()))
        .collect();
    notebook.pages = now;
    let list: Vec<&str> = names.iter().map(|n| short(n)).collect();
    Ok(PagesChange {
        label: format!(
            "Moved {} {}",
            list.join(", "),
            if under.is_empty() { "to the top".to_owned() } else { format!("under {}", short(&under)) }
        ),
        before: [(notebook.id.clone(), before)].into(),
        moved,
    })
}

/// move_pages from one notebook into another: each page (with its sub-pages) under a page of the other's.
pub fn move_pages_between(from: &mut Notebook, to: &mut Notebook, pages: &[String], under: &str) -> Result<PagesChange, String> {
    if from.id == to.id {
        return Err(format!(
            "{} and {} are copies of one notebook (the same id): pages can't be moved between them here.",
            from.full_name(),
            to.full_name()
        ));
    }
    let under = page_name(under);
    let names: Vec<String> = pages.iter().map(|p| named_page(from, p)).collect::<Result<_, _>>()?;
    if names.is_empty() {
        return Err("Which pages? pages is empty.".into());
    }
    if names.iter().any(|n| n == HOME) {
        return Err(format!("{HOME} stays where it is."));
    }
    let mut moved = BTreeMap::new();
    for old in &names {
        let new = if under.is_empty() { short(old).to_owned() } else { format!("{under}:{}", short(old)) };
        for n in from.pages.keys().filter(|n| *n == old || n.starts_with(&format!("{old}:"))) {
            moved.insert(n.clone(), format!("{new}{}", &n[old.len()..]));
        }
    }
    if let Some(clash) = moved.values().find(|to_name| to.pages.contains_key(*to_name)) {
        return Err(format!("There's a page {clash} in {} already.", to.full_name()));
    }
    let mut before: BTreeMap<String, BTreeMap<String, Option<String>>> = BTreeMap::new();
    for (old, new) in &moved {
        before.entry(from.id.clone()).or_default().insert(old.clone(), from.pages.get(old).cloned());
        before.entry(to.id.clone()).or_default().insert(new.clone(), None);
        if let Some(text) = from.pages.remove(old) {
            to.pages.insert(new.clone(), text);
        }
    }
    let list: Vec<&str> = names.iter().map(|n| short(n)).collect();
    Ok(PagesChange {
        label: format!("Moved {} from {} into {}", list.join(", "), from.full_name(), to.full_name()),
        before,
        moved,
    })
}

// ---- a page's edits: asked of the notebook's host (its edit ops), which keeps them

/// propose_edit's request: a change to a page, by Meta, waiting for the user (near: where the selection was).
pub fn propose(notebook: &str, page: &str, old: &str, new: &str, near: Option<usize>) -> wire::EditPropose {
    wire::EditPropose {
        notebook: notebook.to_owned(),
        page: page.to_owned(),
        old_text: Some(old.to_owned()),
        new_text: new.to_owned(),
        near: near.map(|n| (n as i64).into()),
        by: BY.to_owned(),
        ..Default::default()
    }
}

/// revise_edit's request.
pub fn revise(notebook: &str, id: &str, new: &str, old: Option<&str>) -> wire::EditRevise {
    wire::EditRevise {
        notebook: notebook.to_owned(),
        id: id.to_owned(),
        new_text: new.to_owned(),
        old_text: old.map(str::to_owned),
        by: BY.to_owned(),
        ..Default::default()
    }
}

/// withdraw_edit's request.
pub fn withdraw(notebook: &str, id: &str) -> wire::EditWithdraw {
    wire::EditWithdraw { notebook: notebook.to_owned(), id: id.to_owned(), ..Default::default() }
}

/// list_edits's request: the notebook's pending edits (or one page's).
pub fn list(notebook: &str, page: Option<&str>) -> wire::Edits {
    wire::Edits { notebook: Some(notebook.to_owned()), page: page.map(str::to_owned), ..Default::default() }
}

/// What an edit's answer tells Meta: its id and where it stands.
pub fn edit_said(edit: &wire::Edit) -> String {
    let status = serde_json::to_value(edit.status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    match status.as_str() {
        "pending" => format!(
            "Edit {} to {} shown on the page, waiting for the user to accept or reject it.",
            edit.id, edit.page
        ),
        other => format!("Edit {} to {} is {other}.", edit.id, edit.page),
    }
}

/// What list_edits tells Meta: each pending edit, in page order, with who proposed it.
pub fn edits_said(edits: &[wire::Edit]) -> String {
    let mut pending: Vec<&wire::Edit> = edits
        .iter()
        .filter(|e| serde_json::to_value(e.status).ok().and_then(|v| v.as_str().map(|s| s == "pending")) == Some(true))
        .collect();
    if pending.is_empty() {
        return "No edits are waiting.".into();
    }
    pending.sort_by(|a, b| a.page.cmp(&b.page));
    pending
        .iter()
        .map(|e| {
            let by = e.by.clone().filter(|b| b != BY).map_or("you".to_owned(), |b| b);
            serde_json::json!({"id": e.id, "page": e.page, "old_text": e.old, "new_text": e.new, "by": by}).to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// edit_decide's request: a waiting edit accepted (its new text put in the page already, by a notes write sent
/// before it) or rejected.
pub fn decide(notebook: &str, id: &str, accept: bool) -> wire::EditDecide {
    wire::EditDecide { notebook: notebook.to_owned(), id: id.to_owned(), accept, ..Default::default() }
}

/// A page's waiting edits (the host's, as `edits` lists them), for its head to show on it: those whose passage is
/// on the page here as tracked changes on its text (each placed as Accept would place it: place), their ids in the
/// changes' order (old text found more than once: the place nearest where the host had it); and the ids of those
/// whose old text isn't on the page here at all, which can only be rejected. Another page's, or one decided, isn't among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageEdits {
    pub tracked: crate::markdown_page::Tracked,
    pub ids: Vec<String>,
    pub gone: Vec<String>,
}

pub fn page_edits(text: &str, page: &str, edits: &[wire::Edit]) -> PageEdits {
    let mut out = PageEdits { tracked: crate::markdown_page::Tracked { kept: text.to_owned(), proposals: Vec::new() }, ..Default::default() };
    for e in edits.iter().filter(|e| e.page == page && e.status == wire::EditStatus::Pending) {
        let near = proposal_offset(e);
        match place_near(text, &e.old, near) {
            Some((start, old)) => {
                let id = out.ids.len() as u64;
                out.tracked.proposals.push(crate::markdown_page::Proposal { id, old, new: e.new.clone(), start });
                out.ids.push(e.id.clone());
            }
            None => out.gone.push(e.id.clone()),
        }
    }
    out
}

/// Keep the originally matched occurrence. Once its contents are changed,
/// another identical phrase elsewhere cannot become the target of Tab.
pub fn track_edit(edit: &mut wire::Edit, before: &str, after: &str, change: Option<std::ops::Range<usize>>) {
    if edit.old.is_empty() || edit.gone == Some(true) || before == after { return; }
    let Some((at, matched)) = place_near(before, &edit.old, proposal_offset(edit)) else {
        edit.gone = Some(true);
        return;
    };
    let changed = change.unwrap_or_else(|| {
        let common = before.chars().zip(after.chars()).take_while(|(a,b)| a==b)
            .map(|(a,_)| a.len_utf8()).sum::<usize>();
        let tail = before[common..].chars().rev().zip(after[common..].chars().rev())
            .take_while(|(a,b)| a==b).map(|(a,_)| a.len_utf8()).sum::<usize>();
        common..before.len()-tail
    });
    let pos = if changed.end <= at {
        at.saturating_add_signed(after.len() as isize - before.len() as isize)
    } else if changed.start >= at + matched.len() {
        at
    } else {
        edit.gone = Some(true);
        return;
    };
    if after.get(pos..pos+matched.len()) != Some(&matched) {
        edit.gone = Some(true);
    } else {
        edit.start = Some((after[..pos].chars().count() as i64).into());
    }
}

pub fn adds_lines(edit: &wire::Edit) -> bool {
    edit.old.ends_with('\n') && edit.new.len() > edit.old.len() && edit.new.starts_with(&edit.old)
}

/// Display bullets and pasted Markdown list markers have equal character
/// counts but different byte widths. Locate in Markdown, then map both ends.
pub fn shown_range(text: &str, old: &str, near: Option<usize>) -> Option<std::ops::Range<usize>> {
    let source = crate::markdown_box::to_markdown(text);
    let (at, matched) = place_near(&source, old, near)?;
    if source == text { return Some(at..at + matched.len()); }
    let byte = |pos| text.char_indices().nth(source[..pos].chars().count()).map_or(text.len(), |(n,_)| n);
    Some(byte(at)..byte(at + matched.len()))
}

pub fn proposal_offset(edit: &wire::Edit) -> Option<usize> {
    edit.start.as_ref().and_then(baude_wire::Integer::as_i64).and_then(|n| usize::try_from(n).ok())
}

/// A button may outlive its proposal when a revision arrives between press and release.
pub fn current_proposal(open: Option<&str>, waiting: &[wire::Edit], edit: &wire::Edit) -> bool {
    open == Some(edit.notebook.as_str()) && edit.status == wire::EditStatus::Pending && waiting.contains(edit)
}

/// Accept exactly the passage selected by the tracked preview, including its character offset.
pub fn accepted_text(notebook: &Notebook, edit: &wire::Edit) -> Option<String> {
    if notebook.id != edit.notebook || edit.gone == Some(true) {
        return None;
    }
    let text = notebook.pages.get(&edit.page)?;
    let mut shown = page_edits(text, &edit.page, std::slice::from_ref(edit));
    shown.tracked.placed(0)?;
    shown.tracked.decide(0, true);
    Some(shown.tracked.kept)
}

/// Where an edit's old text is on the page here, as place finds it (as given, else with its spaces either side left
/// out; empty: the page's end); found more than once, the one nearest near (where the host had it, in characters).
/// None: it isn't on the page at all.
pub fn place_near(text: &str, old: &str, near: Option<usize>) -> Option<(usize, String)> {
    if let Ok(placed) = place(text, old) {
        return Some(placed);
    }
    let near = near.map(|n| text.char_indices().nth(n).map_or(text.len(), |(at, _)| at));
    for want in [old, old.trim()] {
        if want.is_empty() {
            continue;
        }
        let at: Vec<usize> = text.match_indices(want).map(|(i, _)| i).collect();
        if let Some(best) = at.iter().min_by_key(|i| near.map_or(**i, |n| i.abs_diff(n))) {
            return Some((*best, want.to_owned()));
        }
    }
    None
}

/// The hosts a call of Meta's names (host, from_host, to_host), wherever they are in its arguments.
pub fn hosts_named(args: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    match (k.as_str(), v.as_str()) {
                        ("host" | "from_host" | "to_host", Some(h)) if !h.trim().is_empty() => out.push(h.trim().to_owned()),
                        _ => walk(v, out),
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    walk(args, &mut out);
    out
}

/// The first host a call names that isn't the one picked (picked: every name it goes by: its key, its label, and
/// for this machine "local"), if there's one.
pub fn host_elsewhere(args: &serde_json::Value, picked: &[String]) -> Option<String> {
    hosts_named(args).into_iter().find(|h| !picked.iter().any(|p| p.trim().eq_ignore_ascii_case(h)))
}

/// What you said, of a message Meta was sent in Record: what it was told of the notebook with the first one taken off.
pub fn said_of(text: &str) -> String {
    let said = text.split("\n\n<notebook ").next().unwrap_or(text);
    display_selection(said.split("\n\n<no-notebook-open ").next().unwrap_or(said))
}

/// The pages a change left gone (notebook id, page; in the notebooks it changed): deleted, or moved away, by its own
/// test of what's there.
pub fn gone_after(change: &PagesChange, there: impl Fn(&str, &str) -> bool) -> Vec<(String, String)> {
    change
        .before
        .iter()
        .flat_map(|(id, pages)| pages.keys().map(move |p| (id.as_str(), p.as_str())))
        .filter(|(id, p)| !there(id, p))
        .map(|(id, p)| (id.to_owned(), p.to_owned()))
        .collect()
}

/// The pages an undone change leaves gone again (notebook id, page: those it added, not there now).
pub fn added_by(change: &PagesChange, there: impl Fn(&str, &str) -> bool) -> Vec<(String, String)> {
    change
        .before
        .iter()
        .flat_map(|(id, pages)| pages.iter().filter(|(_, was)| was.is_none()).map(move |(p, _)| (id.as_str(), p.as_str())))
        .filter(|(id, p)| !there(id, p))
        .map(|(id, p)| (id.to_owned(), p.to_owned()))
        .collect()
}

// ---- a call of Meta's, run on the picked host's notebooks

/// A Record tool's arguments, as Meta gave them (anything missing: its default).
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Args {
    page: String,
    text: String,
    notebook: String,
    name: String,
    pages: Vec<String>,
    under: String,
    from_notebook: String,
    to_notebook: String,
    old_text: Option<String>,
    new_text: String,
    id: String,
}

/// A page edit in the transcript. A revision may omit the page and old
/// passage, so resolve those from its proposal, even after it was accepted.
pub struct EditCard {
    pub page: String,
    pub hunk: crate::tool_view::Hunk,
    pub pending: Option<String>,
}

/// The page edits in a conversation, each call's card told of whichever's drawn, and in whatever order.
#[derive(Default)]
pub struct EditCards {
    /// Which call of an edit's was the last to succeed, and the edits proposed in it.
    latest: BTreeMap<String, String>,
    proposed: std::collections::BTreeSet<String>,
    /// What a revision's edit was before it, by the revision's call.
    before: BTreeMap<String, Proposal>,
}

#[derive(Clone)]
struct Proposal {
    page: String,
    old: String,
}

/// A call that changes a page's words, as it was asked.
struct EditCall {
    id: Option<String>,
    revises: bool,
    page: String,
    old: Option<String>,
    new: String,
}

impl EditCall {
    fn of(call: &crate::history::ToolCall) -> Option<Self> {
        let tool = call.name.strip_prefix("mcp__app__").unwrap_or(&call.name);
        if !matches!(tool, "propose_edit" | "revise_edit" | "edit_page") || call.failed || call.interrupted {
            return None;
        }
        let args: Args = serde_json::from_value(call.input.clone()).ok()?;
        call.input.get("new_text")?.as_str()?;
        // edit_said includes the stable edit id in the transcript.
        let id = match tool {
            "revise_edit" => Some(args.id),
            "propose_edit" => EditCards::result_id(call).map(str::to_owned),
            _ => None,
        };
        Some(Self { id, revises: tool == "revise_edit", page: page_name(&args.page), old: args.old_text, new: args.new_text })
    }

    /// What it was to change, and where: a revision may leave both out, and has them of the edit it revises.
    fn proposal(&self, before: Option<&Proposal>) -> Option<Proposal> {
        let page = if self.revises { before?.page.clone() } else { self.page.clone() };
        Some(Proposal { page, old: self.old.clone().or_else(|| before.map(|p| p.old.clone())).unwrap_or_default() })
    }
}

impl EditCards {
    /// Only the last successful call for a proposal owns the live controls.
    /// Two revisions can have identical text, and a host can merge proposals.
    pub fn for_blocks<B: std::borrow::Borrow<crate::history::ChatBlock>>(blocks: &[B]) -> Self {
        use crate::history::ChatBlock;
        let mut cards = Self::default();
        let mut proposals: BTreeMap<String, Proposal> = BTreeMap::new();
        let mut remember = |call: &crate::history::ToolCall| {
            let name = call.name.strip_prefix("mcp__app__").unwrap_or(&call.name);
            if !matches!(name, "propose_edit" | "revise_edit") || call.failed || call.interrupted {
                return;
            }
            if let Some(id) = Self::result_id(call) {
                cards.latest.insert(id.to_owned(), call.id.clone());
                if name == "propose_edit" {
                    cards.proposed.insert(id.to_owned());
                }
            }
            let Some(edit) = EditCall::of(call) else { return };
            let Some(id) = &edit.id else { return };
            let before = proposals.get(id).cloned();
            let now = edit.proposal(before.as_ref()).filter(|_| call.output.is_some());
            if let Some(before) = before.filter(|_| edit.revises) {
                cards.before.insert(call.id.clone(), before);
            }
            if let Some(now) = now {
                proposals.insert(id.clone(), now);
            }
        };
        for block in blocks {
            match block.borrow() {
                ChatBlock::Tool(call) => remember(call),
                ChatBlock::Tools(run) => run.calls().for_each(&mut remember),
                _ => {}
            }
        }
        cards
    }

    /// The edits proposed in the blocks it was made for (for_blocks): not those of before, only revised in them.
    pub fn proposed(&self) -> impl Iterator<Item = &str> {
        self.proposed.iter().map(String::as_str)
    }

    fn result_id(call: &crate::history::ToolCall) -> Option<&str> {
        call.output.as_deref()?.strip_prefix("Edit ")?.split_once(" to ").map(|(id, _)| id)
    }

    /// A call's card, if it has one. waiting: the edits still to be accepted or rejected.
    pub fn read(&self, call: &crate::history::ToolCall, waiting: &[wire::Edit]) -> Option<EditCard> {
        let edit = EditCall::of(call)?;
        let open = edit.id.as_ref().and_then(|id| waiting.iter().find(|e| e.id == *id));
        if let Some(e) = open.filter(|e| self.latest.get(&e.id) == Some(&call.id)) {
            return Some(EditCard {
                page: short(&e.page).to_owned(),
                hunk: crate::tool_view::Hunk::of(&e.old, &e.new),
                pending: Some(e.id.clone()),
            });
        }
        let of_open = open.map(|e| Proposal { page: e.page.clone(), old: e.old.clone() });
        let was = edit.proposal(self.before.get(&call.id).or(of_open.as_ref()))?;
        Some(EditCard { page: short(&was.page).to_owned(), hunk: crate::tool_view::Hunk::of(&was.old, &edit.new), pending: None })
    }
}

#[test]
fn revision_recovers_its_own_original_and_page() {
    use crate::history::ChatBlock;
    let mut call = crate::history::ToolCall {
        id: "p".into(), name: "mcp__app__propose_edit".into(),
        input: serde_json::json!({"page":"Work:Launch","old_text":"Monday","new_text":"Friday"}),
        output: Some("Edit e1 to Work:Launch shown on the page".into()),
        description: String::new(), body: String::new(), images: vec![], failed: false, ended: true, interrupted: false, background: None,
    };
    assert_eq!(EditCards::default().read(&call, &[]).unwrap().page, "Launch");
    let original = call.clone();
    call.id = "r".into();
    call.name = "revise_edit".into();
    call.input = serde_json::json!({"id":"e1","new_text":"Tuesday"});
    // (whichever's drawn first, only what's in sight being drawn)
    let cards = EditCards::for_blocks(&[ChatBlock::Tool(original.clone()), ChatBlock::Tool(call.clone())]);
    let card = cards.read(&call, &[]).unwrap();
    assert_eq!(card.hunk.old, ["Monday"]);
    assert_eq!(card.hunk.new, ["Tuesday"]);
    call.input = serde_json::json!({"id":"e1","new_text":"Friday"});
    let pending = [wire::Edit { id: "e1".into(), page: "Work:LAUNCH".into(), old: "Monday\n".into(),
        new: "Friday and Saturday".into(), ..Default::default() }];
    // (proposed before what's taken back, only revised in it: it stays)
    let since = EditCards::for_blocks(&[ChatBlock::Tool(call.clone())]);
    assert!(since.proposed().next().is_none() && cards.proposed().eq(["e1"]));
    let latest = EditCards::for_blocks(&[ChatBlock::Tool(original.clone()), ChatBlock::Tool(call.clone())]);
    assert!(latest.read(&original, &pending).unwrap().pending.is_none());
    let live = latest.read(&call, &pending).unwrap();
    assert_eq!(live.pending.as_deref(), Some("e1"));
    assert_eq!(live.page, "LAUNCH");
    assert_eq!(live.hunk.new, ["Friday and Saturday"]);
    (call.id, call.input) = ("o".into(), serde_json::json!({"id":"other","new_text":"Thursday"}));
    assert!(cards.read(&call, &[]).is_none());
    call.name = "edit_page".into();
    call.input = serde_json::json!({"page":"Notes","old_text":"Draft","new_text":""});
    assert!(cards.read(&call, &[]).unwrap().hunk.new.is_empty());
}

/// A request for the open notebook's host (its edit ops), for the head to send: what it answers goes to edit_said
/// (Propose, Revise, Withdraw: an EditReply) or edits_said (List: an EditsReply).
#[derive(Debug, PartialEq)]
pub enum Ask {
    Propose(wire::EditPropose),
    Revise(wire::EditRevise),
    Withdraw(wire::EditWithdraw),
    List(wire::Edits),
}

/// What a call of Meta's did, for the head to show and say: the pages changed (undone with the turn's others: its
/// label, what Meta's told), a notebook to add to the host's (made: not opened), pages lit in the pages' list, a
/// request to send the notebook's host, or just what to say (nothing changed).
#[derive(Debug, PartialEq)]
pub enum Ran {
    Pages(PagesChange, String),
    Made(Notebook, String),
    Highlight(Vec<String>, String),
    Ask(Ask),
    Said(String),
}

/// The notebook a call names (any case), or the one open (None: no notebook open, or it isn't among them).
fn named_book(books: &[&mut Notebook], name: &str, open: Option<&str>, which: &str) -> Result<usize, String> {
    let name = super::base_name(name);
    if name.is_empty() {
        return books
            .iter()
            .position(|b| Some(b.id.as_str()) == open)
            .ok_or_else(|| format!("No notebook is open: say which ({which})."));
    }
    books
        .iter()
        .position(|b| b.full_name().to_lowercase() == name.to_lowercase())
        .ok_or_else(|| format!("There's no notebook {name:?}: app_index notebooks lists them."))
}

/// A call of Meta's run on the picked host's notebooks (books: every one listed; open: the one open's id), action
/// its number for Undo as Meta's told it ("a3"). The edit tools ask the open notebook's host; the others change
/// the notebooks here at once (the head saves them and sends them on, as it does what's typed).
pub fn run(tool: &str, args: serde_json::Value, books: &mut [&mut Notebook], open: Option<&str>, action: &str) -> Result<Ran, String> {
    let a: Args = serde_json::from_value(args).map_err(|e| format!("Its arguments: {e}"))?;
    let open_book = || -> Result<usize, String> {
        books.iter().position(|b| Some(b.id.as_str()) == open).ok_or_else(|| "No notebook is open.".to_owned())
    };
    Ok(match tool {
        "add_page" => {
            let at = named_book(books, &a.notebook, open, "notebook")?;
            let nb = &mut *books[at];
            let change = add_page(nb, &a.page, &a.text)?;
            let elsewhere = Some(nb.id.as_str()) != open;
            let name = page_name(&a.page);
            let said = format!("Added {name} to {} (action {action}).", nb.full_name());
            let change = if elsewhere { PagesChange { label: format!("{} to {}", change.label, nb.full_name()), ..change } } else { change };
            Ran::Pages(change, said)
        }
        "delete_page" => {
            let at = named_book(books, &a.notebook, open, "notebook")?;
            let nb = &mut *books[at];
            let page = named_page(nb, &a.page)?;
            let change = delete_page(nb, &page)?;
            Ran::Pages(change, format!("Deleted {page} (action {action}); undo puts it back."))
        }
        "edit_page" => {
            let at = named_book(books, &a.notebook, open, "notebook")?;
            let nb = &mut *books[at];
            let page = named_page(nb, &a.page)?;
            let change = edit_page(nb, &page, a.old_text.as_deref().unwrap_or_default(), &a.new_text)?;
            Ran::Pages(change, format!("Edited {page} (change {action}, undone as one with the rest of this turn's)."))
        }
        "move_pages" => {
            let from = named_book(books, &a.from_notebook, open, "from_notebook, to_notebook")?;
            let to = named_book(books, &a.to_notebook, open, "from_notebook, to_notebook")?;
            let where_ = if page_name(&a.under).is_empty() { "the top".to_owned() } else { page_name(&a.under) };
            let change = if from == to {
                move_pages(books[from], &a.pages, &a.under)?
            } else {
                let (lo, hi) = (from.min(to), from.max(to));
                let (left, right) = books.split_at_mut(hi);
                let (x, y) = (&mut *left[lo], &mut *right[0]);
                if from < to { move_pages_between(x, y, &a.pages, &a.under)? } else { move_pages_between(y, x, &a.pages, &a.under)? }
            };
            if change.before.is_empty() {
                return Ok(Ran::Said(change.label));
            }
            let n = change.moved.len();
            let into = if Some(books[to].id.as_str()) != open { format!(" in {}", books[to].full_name()) } else { String::new() };
            let said = format!("Moved {n} page{} under {where_}{into} (action {action}).", if n == 1 { "" } else { "s" });
            Ran::Pages(change, said)
        }
        "add_notebook" => {
            let name = free_book(&a.name, books.iter().map(|b| &**b))?;
            let made = made_book(&name);
            let said = format!(
                "Made the notebook {name} (action {action}); add_page notebook and move_pages to_notebook put pages in it."
            );
            Ran::Made(made, said)
        }
        "highlight_pages" => {
            let nb = &*books[open_book()?];
            let pages: Vec<String> = a.pages.iter().map(|p| named_page(nb, p)).collect::<Result<_, _>>()?;
            let n = pages.len();
            Ran::Highlight(pages, format!("Highlighted {n} page{} in the pages' list.", if n == 1 { "" } else { "s" }))
        }
        "propose_edit" | "list_edits" | "revise_edit" | "withdraw_edit" => {
            let nb = &*books[open_book()?];
            let page = |raw: &str| named_page(nb, raw);
            Ran::Ask(match tool {
                "propose_edit" => {
                    Ask::Propose(propose(&nb.id, &page(&a.page)?, a.old_text.as_deref().unwrap_or_default(), &a.new_text, None))
                }
                "list_edits" => {
                    let on = if a.page.trim().is_empty() { None } else { Some(page(&a.page)?) };
                    Ask::List(list(&nb.id, on.as_deref()))
                }
                "revise_edit" => Ask::Revise(revise(&nb.id, &a.id, &a.new_text, a.old_text.as_deref())),
                _ => Ask::Withdraw(withdraw(&nb.id, &a.id)),
            })
        }
        other => return Err(format!("There's no tool {other} in Record.")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(pages: &[(&str, &str)]) -> Notebook {
        let mut n = Notebook::new("Work");
        n.pages = pages.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        n
    }

    #[test]
    fn record_tools_listed() {
        let names: Vec<String> = tools().into_iter().map(|t| t.name).collect();
        assert_eq!(names.len(), 12);
        assert!(names.contains(&"propose_edit".to_owned()) && names.contains(&"move_pages".to_owned()));
        assert!(system_prompt().contains(TO_LEARN));
    }

    #[test]
    fn page_marks_follow_moves_and_preserve_deleted_text_for_review() {
        use PageMark::*;
        let mut n = book(&[("Home", "hello"), ("Draft", "private"), ("Plan", "today")]);
        let changes = [
            add_page(&mut n, "Log", "day").unwrap(),
            edit_page(&mut n, "Log", "day", "night").unwrap(),
            edit_page(&mut n, "Home", "hello", "hey").unwrap(),
            move_pages(&mut n, &["Plan".into()], "Log").unwrap(),
            delete_page(&mut n, "Draft").unwrap(),
        ];
        let marks = page_marks(&n, &changes);
        assert_eq!(marks["Log"], Added);
        assert_eq!(marks["Home"], Edited);
        assert_eq!(marks["Log:Plan"], Moved);
        assert!(!marks.contains_key("Plan"));
        assert_eq!(marks["Draft"], Removed("private"));
        assert!(!n.pages.contains_key("Draft"));
        assert!(page_marks(&n, []).is_empty());
    }

    #[test]
    fn pages_added_edited_deleted_and_undone() {
        let mut n = book(&[("Home", "hi"), ("Plans", "one two")]);
        let added = add_page(&mut n, " Plans : Q1 ", "goals").unwrap();
        assert_eq!(n.pages.get("Plans:Q1").map(String::as_str), Some("goals"));
        assert!(add_page(&mut n, "Plans", "x").is_err());
        let edited = edit_page(&mut n, "plans", "two", "three").unwrap();
        assert_eq!(n.pages["Plans"], "one three");
        assert!(edit_page(&mut n, "Plans", "nowhere", "x").is_err());
        assert!(delete_page(&mut n, "Home").is_err());
        let deleted = delete_page(&mut n, "Q1").unwrap();
        assert!(!n.pages.contains_key("Plans:Q1"));
        deleted.undo(&mut n);
        edited.undo(&mut n);
        added.undo(&mut n);
        assert_eq!(n.pages, book(&[("Home", "hi"), ("Plans", "one two")]).pages);
    }

    #[test]
    fn pages_moved_with_their_sub_pages_and_links() {
        let mut n = book(&[("Home", "see [[Plans]]"), ("Plans", ""), ("Plans:Q1", ""), ("Work", "")]);
        let change = move_pages(&mut n, &["Plans".into()], "Work").unwrap();
        assert!(n.pages.contains_key("Work:Plans") && n.pages.contains_key("Work:Plans:Q1"));
        assert!(!n.pages["Home"].contains("[[Plans]]"));
        assert!(move_pages(&mut n, &["Work".into()], "Work:Plans").is_err());
        change.undo(&mut n);
        assert!(n.pages.contains_key("Plans:Q1") && n.pages["Home"].contains("[[Plans]]"));
        let mut other = book(&[("Home", "")]);
        other.id = "other".into();
        let between = move_pages_between(&mut n, &mut other, &["Plans".into()], "").unwrap();
        assert!(other.pages.contains_key("Plans:Q1") && !n.pages.contains_key("Plans"));
        between.undo(&mut n);
        between.undo(&mut other);
        assert!(n.pages.contains_key("Plans:Q1") && !other.pages.contains_key("Plans"));
    }

    #[test]
    fn a_page_named_exactly_first() {
        let n = book(&[("Plans", ""), ("plans", ""), ("Work:Q1", "")]);
        assert_eq!(named_page(&n, "plans").unwrap(), "plans");
        assert_eq!(named_page(&n, "Plans").unwrap(), "Plans");
        assert!(named_page(&n, "PLANS").is_err());
        assert_eq!(named_page(&n, "q1").unwrap(), "Work:Q1");
    }

    #[test]
    fn a_passage_placed_once_or_said_why_not() {
        assert_eq!(place("a b a", "b"), Ok((2, "b".into())));
        assert!(place("a b a", "a").unwrap_err().contains("2 times"));
        assert_eq!(place("abc", ""), Ok((3, String::new())));
        assert_eq!(place("x foo y", " foo "), Ok((1, " foo ".into())));
    }

    #[test]
    fn make_and_move_without_an_open_notebook() {
        let mut source = book(&[("Plans", "draft")]);
        let Ran::Made(mut destination, _) = run(
            "add_notebook", serde_json::json!({"name":"Archive"}), &mut [&mut source], None, "a1",
        ).unwrap() else { panic!("expected a new notebook") };
        let before = destination.pages.clone();
        let Ran::Pages(change, _) = run(
            "move_pages",
            serde_json::json!({"from_notebook":"Work","to_notebook":"Archive","pages":["Plans"]}),
            &mut [&mut source, &mut destination], None, "a2",
        ).unwrap() else { panic!("expected a page move") };
        assert!(!source.pages.contains_key("Plans"));
        assert_eq!(destination.pages["Plans"], "draft");
        change.undo(&mut source);
        change.undo(&mut destination);
        assert_eq!(source.pages["Plans"], "draft");
        assert_eq!(destination.pages, before);
    }

    #[test]
    fn notebook_switch_requires_fresh_context_before_implicit_edits() {
        let mut context = NotebookContext::default();
        context.sent(Some("a".into()));
        assert_eq!(context.target(Some("a")), Some("a"));
        let mut next = book(&[("Home", "unchanged")]);
        next.id = "b".into();
        assert!(context.changed(Some("b")));
        let args = serde_json::json!({"page":"Home"});
        assert!(run("delete_page", args, &mut [&mut next], context.target(Some("b")), "a1").is_err());
        assert_eq!(next.pages["Home"], "unchanged");
        let (full, brief) = notebook_said("here", &next, |_| String::new(), Err("no chat"));
        let prompt = first_message(&Settings::default(), &Default::default(), "Continue", &full, &brief);
        assert!(prompt.contains("unchanged"));
        assert_eq!(said_of(&prompt), "Continue");
        context.sent(Some("b".into()));
        assert!(!context.changed(Some("b")));
        assert!(context.changed(None));
        let (full, brief) = none_open_said("here", &[&next]);
        let prompt = first_message(&Settings::default(), &Default::default(), "Continue", &full, &brief);
        assert!(prompt.contains("<no-notebook-open "));
        assert_eq!(said_of(&prompt), "Continue");
        context.sent(None);
        assert!(!context.changed(None));
    }

    #[test]
    fn calls_run_on_the_notebooks() {
        let mut a = book(&[("Home", "hi"), ("Plans", "one")]);
        let mut b = book(&[("Home", "")]);
        b.id = "b".into();
        b.name = "Other".into();
        let open = Some(a.id.clone());
        let mut books = vec![&mut a, &mut b];
        let ran = run("add_page", serde_json::json!({"page": "Q1", "text": "x"}), &mut books, open.as_deref(), "a1").unwrap();
        assert!(matches!(ran, Ran::Pages(_, ref said) if said.contains("(action a1)")));
        let ran = run("move_pages", serde_json::json!({"pages": ["Q1"], "to_notebook": "other"}), &mut books, open.as_deref(), "a2").unwrap();
        assert!(matches!(ran, Ran::Pages(..)));
        assert!(books[1].pages.contains_key("Q1"));
        assert!(matches!(run("propose_edit", serde_json::json!({"page": "plans", "old_text": "one", "new_text": "two"}), &mut books, open.as_deref(), "a3").unwrap(),
            Ran::Ask(Ask::Propose(p)) if p.page == "Plans"));
        assert!(run("add_notebook", serde_json::json!({"name": "other"}), &mut books, open.as_deref(), "a4").is_err());
        assert!(run("highlight_pages", serde_json::json!({"pages": ["Home"]}), &mut books, None, "a5").is_err());
    }

    #[test]
    fn proposals_do_not_follow_duplicate_words_and_accept_pasted_bullets() {
        let mut e = wire::Edit { old: "Tuesday".into(), ..Default::default() };
        track_edit(&mut e, "Tuesday\nTuesday", "é Tuesday\nTuesday", Some(0..0));
        assert_eq!(proposal_offset(&e),Some(2));
        track_edit(&mut e, "é Tuesday\nTuesday", "é Friday\nTuesday",Some(3..10));
        assert_eq!(e.gone,Some(true));
        for text in ["- a\n- b", "• a\n- b", "• a\n• b"] {
            assert_eq!(shown_range(text,"- a\n- b",None), Some(0..text.len()));
        }
        e.old="A\n".into();
        e.new="A\nB\n".into();
        assert!(adds_lines(&e));
    }

    #[test]
    fn decisions_follow_the_current_proposal_and_its_preview() {
        let mut nb = book(&[("Home", "é ab\nab")]);
        let mut edit = wire::Edit {
            id: "proposal".into(), notebook: nb.id.clone(), page: "Home".into(),
            old: "ab".into(), new: "changed".into(), start: Some(5i64.into()),
            status: wire::EditStatus::Pending, ..Default::default()
        };
        let waiting = [edit.clone()];
        let open = Some(nb.id.as_str());
        assert!(current_proposal(open, &waiting, &edit));
        assert_eq!(accepted_text(&nb, &edit).as_deref(), Some("é ab\nchanged"));
        assert!(!current_proposal(None, &waiting, &edit));
        assert!(!current_proposal(open, &[], &edit));
        assert!(!decide(&nb.id, &edit.id, false).accept);
        assert_eq!(nb.pages["Home"], "é ab\nab");
        edit.new = "revised".into();
        assert!(!current_proposal(open, &waiting, &edit));
        edit.old = "missing".into();
        assert!(accepted_text(&nb, &edit).is_none());
        edit.old.clear();
        nb.pages.clear();
        assert!(accepted_text(&nb, &edit).is_none());
    }

    #[test]
    fn waiting_edits_shown_as_tracked_changes() {
        let edit = |id: &str, page: &str, old: &str, new: &str, start: i64, status: &str| wire::Edit {
            id: id.into(),
            notebook: "nb".into(),
            page: page.into(),
            old: old.into(),
            new: new.into(),
            start: Some(start.into()),
            status: serde_json::from_value(serde_json::json!(status)).unwrap(),
            ..Default::default()
        };
        let text = "é one two\nthree";
        let edits = vec![
            edit("a", "Home", "two", "2", 6, "pending"),
            edit("b", "Home", "nowhere", "x", 0, "pending"),
            edit("c", "Home", "one", "1", 2, "accepted"),
            edit("d", "Plans", "one", "1", 2, "pending"),
            edit("e", "Home", "", "four", 0, "pending"),
        ];
        let shown = page_edits(text, "Home", &edits);
        assert_eq!(shown.ids, vec!["a".to_owned(), "e".to_owned()]);
        assert_eq!(shown.gone, vec!["b".to_owned()]);
        assert_eq!(shown.tracked.placed(0), Some(text.find("two").unwrap()));
        let mut decided = shown.tracked.clone();
        decided.decide(0, true);
        assert_eq!(decided.kept, "é one 2\nthree");
        // (its old text there twice: the one nearest where the host had it, in characters; gone only if it's nowhere)
        let twice = "é ab\nab\nab";
        let near = vec![edit("f", "Home", "ab", "X", 5, "pending"), edit("g", "Home", "ab", "Y", 0, "pending")];
        let shown = page_edits(twice, "Home", &near);
        assert!(shown.gone.is_empty());
        assert_eq!(shown.tracked.proposals[0].start, "é ab\n".len());
        assert_eq!(shown.tracked.proposals[1].start, "é ".len());
        let mut gone = edit("h", "Home", "two", "2", 6, "pending");
        gone.gone = Some(true);
        assert!(page_edits(text, "Home", &[gone]).gone.is_empty());
        assert_eq!(said_of("hi\n\n<notebook name=\"x\">"), "hi");
        let picked = vec!["here".to_owned(), "local".to_owned(), "Laptop".to_owned()];
        assert_eq!(host_elsewhere(&serde_json::json!({"host": "LOCAL"}), &picked), None);
        assert_eq!(host_elsewhere(&serde_json::json!({"moves": [{"to_host": "laptop"}]}), &picked), None);
        assert_eq!(host_elsewhere(&serde_json::json!({"moves": [{"from_host": "Desk"}]}), &picked), Some("Desk".to_owned()));
        assert_eq!(decide("nb", "a", true).accept, true);
    }
}

#[test]
fn its_forms_make_pages_and_notebooks_not_there_yet() {
    let mut book = Notebook::new("Work");
    book.pages = [("Home", "hi"), ("Plans", "x"), ("Plans:Later", "")].map(|(p, t)| (p.to_owned(), t.to_owned())).into();
    let books = [&book];
    let given = |all: &[(&str, &str)]| all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Values>();
    assert!(form_opened("new_page", &Values::new(), "here", None, &books).is_err());
    assert!(form_opened("nope", &Values::new(), "here", None, &books).unwrap_err().contains("new_page"));
    // (which notebook isn't Meta's to say, a page under it is by any case)
    let mut values = form_opened("new_page", &given(&[("under", "plans"), ("notebook", "other"), ("host", "other")]), "here", Some(&book.id), &books).unwrap();
    assert_eq!(values["under"], "Plans");
    assert_eq!(form_makes("new_page", &values, "here", &books), Err(say("record_meta.page_needs_name", &[])));
    values.insert("name".into(), " Later ".into());
    let made = Making::Page { notebook: book.id.clone(), page: "Plans:Later".into(), text: String::new() };
    assert_eq!(form("new_page", &values, &books).unwrap().body, "Work");
    assert_eq!(form_makes("new_page", &values, "here", &books), Ok(made), "one that's there but empty is taken");
    values.insert("under".into(), String::new());
    values.insert("name".into(), "plans".into());
    assert!(form_makes("new_page", &values, "here", &books).is_err());
    assert!(form_makes("new_page", &values, "here", &[]).is_err(), "its notebook not here now");
    let new = |name| form_opened("new_notebook", &given(&[("name", name)]), "here", None, &books).unwrap();
    assert!(form_makes("new_notebook", &new("work"), "here", &books).is_err());
    assert_eq!(form_makes("new_notebook", &new("Notes"), "den", &[]), Err(say("record_meta.other_host", &[])), "made on the host it came up for");
    assert_eq!(form_makes("new_notebook", &new(" My  notes "), "here", &books), Ok(Making::Notebook("My notes".into())));
}
