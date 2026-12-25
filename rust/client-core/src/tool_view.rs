//! How a tool call's card reads, for any head (set_input, build_output): what its Input
//! toggle opens, as its kind reads best; whether it has one at all; how its output is drawn; a run's open key. The
//! heads draw these; the choices are made once, here.

use std::{borrow::Cow, collections::BTreeSet, ops::Range};

use serde_json::Value;

use crate::{
    copy::say,
    history::{ToolCall, ToolRun},
};

/// Lines of a write, an edit's side, or an argument shown at most (a huge one drawn whole held the window up).
pub const MOST_LINES: usize = 2000;
/// Bytes of an argument shown at most.
const MOST_BYTES: usize = 64 * 1024;

/// A line of a checklist (TodoWrite).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TodoState {
    Done,
    UnderWay,
    ToDo,
}

impl TodoState {
    /// Its mark: ☑ done, ◐ under way, ☐ to do.
    pub fn mark(&self) -> &'static str {
        match self {
            Self::Done => "☑",
            Self::UnderWay => "◐",
            Self::ToDo => "☐",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub state: TodoState,
    pub text: String,
}

/// An argument's row in a table: its name in words, its value as text (a list or an object as compact JSON).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KvRow {
    pub key: String,
    pub value: String,
    /// Not text in the input (a number, a list…): drawn monospaced.
    pub mono: bool,
    /// Several lines or long: drawn as a block of its own, not a line.
    pub block: bool,
}

/// One question of an AskUserQuestion: its options (label, description) and the answer given, if one was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub question: String,
    pub options: Vec<(String, String)>,
    pub answer: Option<String>,
}

/// An edit's hunk: the lines it took out, then those it put in, and how many more lines were left out of either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: Vec<String>,
    pub new: Vec<String>,
    pub more: usize,
    /// What it put in, whole, as it was (what Copy copies: not cut to the lines shown).
    whole: String,
}

/// Limit syntax parsing across a whole Edit or MultiEdit, including line breaks.
pub fn diff_language(tool: &ToolCall, hunks: &[Hunk]) -> String {
    let bytes = hunks.iter().flat_map(|h| [&h.old, &h.new])
        .map(|lines| lines.iter().map(String::len).sum::<usize>() + lines.len().saturating_sub(1))
        .sum::<usize>();
    if bytes > 100_000 {
        return String::new();
    }
    lang_of(str_of(&tool.input, "file_path").unwrap_or(""))
}

impl Hunk {
    pub fn of(old: &str, new: &str) -> Self {
        let take = |s: &str| s.lines().take(MOST_LINES).map(str::to_owned).collect::<Vec<_>>();
        let more = old.lines().count().saturating_sub(MOST_LINES) + new.lines().count().saturating_sub(MOST_LINES);
        Self { old: take(old), new: take(new), more, whole: new.to_owned() }
    }

    /// What each piece of each displayed line is (code::tokens), in the line's byte coordinates. Parse each
    /// side separately so a removed multiline comment cannot colour the additions.
    pub fn line_tokens(&self, lang: &str) -> Vec<Vec<(usize, usize, &'static str)>> {
        self.by_line(lang, crate::side_panel::code::tokens)
    }

    /// line_tokens in light's or dark's colours.
    pub fn line_colours(&self, lang: &str, dark: bool) -> Vec<Vec<(usize, usize, [u8; 3])>> {
        self.by_line(lang, |code, lang| crate::side_panel::code::spans(code, lang, dark))
    }

    fn by_line<T: Copy>(&self, lang: &str, pieces: impl Fn(&str, &str) -> Vec<(usize, usize, T)>) -> Vec<Vec<(usize, usize, T)>> {
        if lang.is_empty() {
            return Vec::new();
        }
        let mut rows = vec![Vec::new(); self.old.len() + self.new.len()];
        for (start, lines) in [(0, &self.old), (self.old.len(), &self.new)] {
            let code = lines.join("\n");
            let mut spans = pieces(&code, lang).into_iter().peekable();
            let mut offset = 0;
            for (row, line) in rows[start..].iter_mut().zip(lines) {
                let end = offset + line.len();
                while let Some(&(a, b, piece)) = spans.peek() {
                    if a >= end { break; }
                    if b > a && b > offset {
                        row.push((a.saturating_sub(offset), b.min(end) - offset, piece));
                    }
                    if b > end { break; }
                    spans.next();
                }
                offset = end + 1;
            }
        }
        rows
    }

    /// Its rows as drawn: each one's mark, its line, and whether it's one put in (None: how many more there are).
    pub fn rows(&self) -> impl Iterator<Item = (&'static str, Cow<'_, str>, Option<bool>)> {
        let removed = self.old.iter().map(|line| ("− ", line.as_str().into(), Some(false)));
        let added = self.new.iter().map(|line| ("+ ", line.as_str().into(), Some(true)));
        let more = (self.more > 0).then(|| ("", say("tool_calls.more_lines", &[("n", (self.more as i64).into())]).into(), None));
        removed.chain(added).chain(more)
    }

    /// What its Copy copies: what it put in, whole.
    pub fn put_in(&self) -> String {
        self.whole.clone()
    }
}

/// What a call's Input toggle opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputView {
    /// An Edit or MultiEdit: a note ("all occurrences", "3 edits") over its hunks.
    Diff { note: Option<String>, hunks: Vec<Hunk> },
    /// A Write: its line count, then what it wrote in its file's language.
    Write { note: String, text: String, lang: String },
    /// A TodoWrite's list.
    Todos(Vec<Todo>),
    /// A Grep's or Glob's pattern as it's written, its other arguments under it.
    Pattern { pattern: String, rest: Vec<KvRow> },
    /// A WebFetch: its address (a link only if it's to the web) and its prompt as Markdown.
    Fetch { url: String, web: bool, prompt: String },
    /// A Task's or Agent's prompt as Markdown, its other arguments under it.
    Prompt { prompt: String, rest: Vec<KvRow> },
    /// The tools explicitly requested in a ToolSearch, with any other options.
    Selection { labels: Vec<String>, rest: Vec<KvRow> },
    /// An AskUserQuestion's questions and their answers.
    Questions(Vec<Question>),
    /// A command as it is, and the MCP tools it runs as shell commands (BaudeInternal#688), each once.
    Shell { command: String, tools: Vec<ShellTool> },
    /// Anything else, an MCP tool's say: its arguments as a table.
    Table(Vec<KvRow>),
    /// Nothing a table can show: its input as JSON.
    Json(String),
}

/// How a call's output is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputView {
    /// A Read's file: its "   12→" numbers a dim gutter, the code coloured as its file's language ("" none).
    Read { lang: String },
    /// A subagent's report or a web search's prose.
    Markdown,
    /// As it is.
    Plain,
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// An MCP tool a shell command runs by its command (mcp__server__tool, a chat's agent's PATH has one for each of its
/// tools: BaudeInternal#688): its name, and as it's shown ("Mesh / Hosts").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellTool {
    pub name: String,
    pub label: String,
}

/// The MCP tools a command runs, each once, in the order it first names them: every word that starts mcp__ and names a
/// server and a tool.
pub fn shell_tools(command: &str) -> Vec<ShellTool> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut out: Vec<ShellTool> = Vec::new();
    let mut at = 0;
    while let Some(found) = command[at..].find("mcp__") {
        let start = at + found;
        let end = command[start..].find(|c: char| !word(c)).map_or(command.len(), |n| start + n);
        at = end.max(start + 5);
        if command[..start].chars().next_back().is_some_and(word) {
            continue;
        }
        let name = &command[start..end];
        let named = name["mcp__".len()..].split_once("__").is_some_and(|(server, tool)| !server.is_empty() && !tool.is_empty());
        if named && !out.iter().any(|t| t.name == name) {
            out.push(ShellTool { name: name.to_owned(), label: crate::history::tool_label(name) });
        }
    }
    out
}

/// A file's language by its name's extension ("" none).
pub fn lang_of(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or("", |(_, ext)| ext).to_owned()
}

/// What a call was given, as its kind reads best. Claude Code's own tools by their exact
/// names: an MCP server's "…__Task" is that server's, drawn as a table.
// (the tool's input, free form: only the keys each kind is known to have read, as text)
pub fn input_view(tool: &ToolCall) -> InputView {
    let input = &tool.input;
    if let Some(labels) = crate::history::selected_tools(&tool.name, input) {
        return InputView::Selection { labels, rest: kv_rows(input, &["query"]) };
    }
    let get = |k: &str| str_of(input, k).unwrap_or("").to_owned();
    let is_str = |k: &str| input.get(k).is_some_and(Value::is_string);
    match tool.name.as_str() {
        "Edit" if is_str("file_path") => InputView::Diff {
            note: (input.get("replace_all").and_then(Value::as_bool) == Some(true))
                .then(|| say("tool_calls.all_occurrences", &[])),
            hunks: vec![Hunk::of(&get("old_string"), &get("new_string"))],
        },
        "MultiEdit" if is_str("file_path") => {
            let edits = input.get("edits").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            InputView::Diff {
                note: Some(say("tool_calls.edits", &[("n", (edits.len() as i64).into())])),
                hunks: edits
                    .iter()
                    .map(|e| Hunk::of(str_of(e, "old_string").unwrap_or(""), str_of(e, "new_string").unwrap_or("")))
                    .collect(),
            }
        }
        "Write" if is_str("file_path") => {
            let content = get("content");
            let lines: Vec<&str> = content.lines().collect();
            let mut text = lines.iter().take(MOST_LINES).copied().collect::<Vec<_>>().join("\n");
            if lines.len() > MOST_LINES {
                text.push('\n');
                text.push_str(&say("tool_calls.more_lines", &[("n", ((lines.len() - MOST_LINES) as i64).into())]));
            }
            InputView::Write {
                note: say("tool_calls.line_count", &[("n", (lines.len() as i64).into())]),
                text,
                lang: lang_of(&get("file_path")),
            }
        }
        "TodoWrite" if input.get("todos").and_then(Value::as_array).is_some_and(|t| !t.is_empty()) => InputView::Todos(
            input["todos"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| Todo {
                    state: match str_of(t, "status") {
                        Some("completed") => TodoState::Done,
                        Some("in_progress") => TodoState::UnderWay,
                        _ => TodoState::ToDo,
                    },
                    text: str_of(t, "content")
                        .filter(|c| !c.is_empty())
                        .or_else(|| str_of(t, "activeForm"))
                        .unwrap_or("")
                        .to_owned(),
                })
                .collect(),
        ),
        "Grep" | "Glob" if is_str("pattern") => {
            InputView::Pattern { pattern: get("pattern"), rest: kv_rows(input, &["pattern"]) }
        }
        "WebFetch" if is_str("url") => {
            let url = get("url");
            InputView::Fetch { web: url.starts_with("https://") || url.starts_with("http://"), url, prompt: get("prompt") }
        }
        "Task" | "Agent" if is_str("prompt") => {
            InputView::Prompt { prompt: get("prompt"), rest: kv_rows(input, &["prompt", "description"]) }
        }
        "AskUserQuestion" if input.get("questions").is_some_and(Value::is_array) => {
            let answers = input.get("answers").and_then(Value::as_object);
            InputView::Questions(
                input["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|q| {
                        let question = str_of(q, "question").unwrap_or("").to_owned();
                        Question {
                            options: q
                                .get("options")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .map(|o| {
                                    (
                                        str_of(o, "label").map_or_else(|| o.to_string(), str::to_owned),
                                        str_of(o, "description").unwrap_or("").to_owned(),
                                    )
                                })
                                .collect(),
                            answer: answers
                                .and_then(|a| a.get(&question))
                                .map(|a| a.as_str().map_or_else(|| a.to_string(), str::to_owned)),
                            question,
                        }
                    })
                    .collect(),
            )
        }
        _ if tool.is_shell() => InputView::Shell { command: tool.body.clone(), tools: shell_tools(&tool.body) },
        _ => match kv_rows(input, &[]) {
            rows if rows.is_empty() => InputView::Json(tool.body.clone()),
            rows => InputView::Table(rows),
        },
    }
}

/// A call's arguments as a table's rows: each name in words, its value as text, a list or an
/// object as compact JSON; empty ones and those in skip left out; a huge one cut.
// (the tool's arguments, free form: shown, not read)
pub fn kv_rows(input: &Value, skip: &[&str]) -> Vec<KvRow> {
    let Some(object) = input.as_object() else { return Vec::new() };
    object
        .iter()
        .filter(|(k, v)| {
            let empty = v.is_null()
                || v.as_str() == Some("")
                || v.as_array().is_some_and(Vec::is_empty)
                || v.as_object().is_some_and(serde_json::Map::is_empty);
            !skip.contains(&k.as_str()) && !empty
        })
        .map(|(k, v)| {
            let mut text = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if text.lines().count() > MOST_LINES || text.len() > MOST_BYTES {
                let mut cut: String = text.lines().take(MOST_LINES).collect::<Vec<_>>().join("\n");
                if cut.len() > MOST_BYTES {
                    let mut at = MOST_BYTES;
                    while !cut.is_char_boundary(at) {
                        at -= 1;
                    }
                    cut.truncate(at);
                }
                cut.push_str("\n…");
                text = cut;
            }
            KvRow {
                key: humanize(k),
                block: text.contains('\n') || text.chars().count() > 200,
                mono: !v.is_string(),
                value: text,
            }
        })
        .collect()
}

/// snake_case, camelCase, kebab-case in words: "file_path" → "file path".
pub fn humanize(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' {
            out.push(' ');
            prev_lower = false;
        } else if c.is_uppercase() && prev_lower {
            out.push(' ');
            out.extend(c.to_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

/// Whether a call's input says nothing its line doesn't: a plain Read's only input is its path,
/// a WebSearch's its query: no Input toggle for them.
pub fn input_redundant(tool: &ToolCall) -> bool {
    let has = |k: &str| tool.input.get(k).is_some_and(|v| !v.is_null() && v != &Value::from(0));
    match tool.name.as_str() {
        "Read" => !(has("offset") || has("limit") || has("pages")),
        "WebSearch" => tool.input.as_object().is_some_and(|o| !o.is_empty() && o.keys().all(|k| k == "query")),
        _ => false,
    }
}

/// How a call's output is drawn.
pub fn output_view(tool: &ToolCall) -> OutputView {
    if tool.failed {
        return OutputView::Plain;
    }
    match tool.name.as_str() {
        "Read" => OutputView::Read { lang: lang_of(str_of(&tool.input, "file_path").unwrap_or("")) },
        "Task" | "Agent" | "WebSearch" => OutputView::Markdown,
        _ => OutputView::Plain,
    }
}

/// A Read's output split into its lines' number gutters and their code: (gutter, code) per line, the gutter "" where
/// a line has none ("   12→code" → ("   12→", "code")).
pub fn read_lines(text: &str) -> Vec<(&str, &str)> {
    text.lines()
        .map(|line| {
            match line.find('→') {
                Some(i) if !line[..i].trim().is_empty() && line[..i].trim().chars().all(|c| c.is_ascii_digit()) => {
                    let cut = i + '→'.len_utf8();
                    (&line[..cut], &line[cut..])
                }
                _ => ("", line),
            }
        })
        .collect()
}

/// Bytes of code coloured at most: longer is left plain.
pub const MOST_COLOURED: usize = 100_000;

/// A Read's output as drawn, and its pieces (byte ranges, sorted, apart): a gutter's (None: dim) and the code's, by
/// what each is (`pieces`: code::tokens or code::spans). Coloured without the numbers, so a heading, a #! or an indent
/// still starts its line.
pub fn read_pieces<T: Copy>(
    text: &str,
    lang: &str,
    pieces: impl Fn(&str, &str) -> Vec<(usize, usize, T)>,
) -> (String, Vec<(Range<usize>, Option<T>)>) {
    let (mut shown, mut code, mut runs, mut starts) = (String::new(), String::new(), Vec::new(), Vec::new());
    for (n, (gutter, line)) in read_lines(text.trim_end()).into_iter().enumerate() {
        if n > 0 {
            shown.push('\n');
            code.push('\n');
        }
        if !gutter.is_empty() {
            runs.push((shown.len()..shown.len() + gutter.len(), None));
        }
        shown.push_str(gutter);
        starts.push((code.len(), shown.len()));
        code.push_str(line);
        shown.push_str(line);
    }
    if !lang.is_empty() && code.len() <= MOST_COLOURED {
        // (a piece of the joined code back to the shown text: by the line it's in)
        let to_shown = |i: usize| {
            let k = starts.partition_point(|(c, _)| *c <= i).saturating_sub(1);
            starts[k].1 + (i - starts[k].0)
        };
        for (a, b, piece) in pieces(&code, lang) {
            if b > a {
                runs.push((to_shown(a)..to_shown(b - 1) + 1, Some(piece)));
            }
        }
        runs.sort_by_key(|(r, _)| r.start);
    }
    (shown, runs)
}

/// One of the questions an AskUserQuestion asks while it waits: its options (label, description), and whether several
/// may be picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub question: String,
    pub header: String,
    pub options: Vec<(String, String)>,
    pub several: bool,
}

/// An AskUserQuestion's questions, from the call's own input (whole: the ask's on the wire is cut short).
// (input: the tool's own, free form)
pub fn asked(input: &Value) -> Vec<Asked> {
    let of = |q: &Value| {
        Some(Asked {
            question: str_of(q, "question").filter(|s| !s.is_empty())?.to_owned(),
            header: str_of(q, "header").unwrap_or_default().to_owned(),
            options: q.get("options").and_then(Value::as_array).into_iter().flatten().map(|o| {
                let label = str_of(o, "label").or(o.as_str()).unwrap_or_default();
                (label.to_owned(), str_of(o, "description").unwrap_or_default().to_owned())
            }).collect(),
            several: q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
        })
    };
    input.get("questions").and_then(Value::as_array).into_iter().flatten().filter_map(of).collect()
}

/// What's picked under one question: its options by their places, and Other, for words of one's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub chosen: BTreeSet<usize>,
    pub other: bool,
}

impl Picked {
    /// One picked (None: Other): put in or taken out where several may be, else in place of what was.
    pub fn pick(&mut self, at: Option<usize>, several: bool) {
        match at {
            Some(i) if several => {
                if !self.chosen.remove(&i) {
                    self.chosen.insert(i);
                }
            }
            None if several => self.other = !self.other,
            _ => *self = Self { chosen: at.into_iter().collect(), other: at.is_none() },
        }
    }
}

/// The call's input with its questions' answers added, as it's sent: each the labels picked and Other's words,
/// comma-joined. None while a question has none.
// (input: the tool's own, free form, given back with its answers)
pub fn answered_input(input: &Value, picked: &[Picked], own: &[String]) -> Option<Value> {
    let asked = asked(input);
    let mut answers = serde_json::Map::new();
    for (n, q) in asked.iter().enumerate() {
        let picked = picked.get(n)?;
        let mut said: Vec<&str> = picked.chosen.iter().filter_map(|i| q.options.get(*i)).map(|(label, _)| label.as_str()).collect();
        if picked.other {
            said.extend(own.get(n).map(|o| o.trim()).filter(|o| !o.is_empty()));
        }
        let said = said.join(", ");
        if said.is_empty() {
            return None;
        }
        answers.insert(q.question.clone(), said.into());
    }
    let mut input = input.clone();
    input.as_object_mut().filter(|_| !answers.is_empty())?.insert("answers".into(), answers.into());
    Some(input)
}

/// A linked subagent opens its transcript even after a failure. Keep the
/// error inline too. Until a transcript is listed, preserve the tool result.
pub fn card_actions(tool: &ToolCall, listed: bool) -> (bool, Option<&str>) {
    let agent = matches!(tool.name.rsplit("__").next(), Some("Task" | "Agent"));
    let view = agent && (listed || !tool.failed);
    let output = shown_output(tool).filter(|_| !agent || !listed || tool.failed);
    (view, output)
}

/// The output a card offers to open: none where it only says the edit or write went through (said_nothing), or it's
/// only pictures, which the card shows.
pub fn shown_output(tool: &ToolCall) -> Option<&str> {
    let nothing = |text: &str| {
        crate::history::said_nothing(&tool.name, text, tool.failed) || !tool.images.is_empty() && text.trim().is_empty()
    };
    tool.output.as_deref().filter(|text| !nothing(text))
}

/// Stopped before it gave anything back: marked, "· interrupted" after its line, not left spinning or looking done.
pub fn interrupted(tool: &ToolCall) -> bool {
    !tool.failed && tool.output.is_none() && tool.interrupted
}

/// A run's open state's key: its first call's id.
pub fn run_key(run: &ToolRun) -> String {
    format!("run:{}", run.calls().next().map_or("", |t| t.id.as_str()))
}

/// The file a call read, by name, for a picture's title in the large view.
pub fn read_path(tool: &ToolCall) -> Option<String> {
    str_of(&tool.input, "file_path").map(str::to_owned)
}

/// The permission ask a call still running waits on, among its chat's (Session.asks): one of its tool's whose input
/// is its input. An ask names its tool, not its call, and its long strings come cut short, so a value matches if it
/// starts as the call's does. A question the model asks the person (AskUserQuestion) isn't a permission: none for it.
pub fn ask_for<'a>(tool: &ToolCall, asks: &'a [crate::wire::types::Ask]) -> Option<&'a crate::wire::types::Ask> {
    if tool.name == "AskUserQuestion" {
        return None;
    }
    waiting_ask(tool, asks)
}

/// The ask a running AskUserQuestion call waits on: its questions, answered in its card or in
/// the Inbox, whichever's first (its host closes the other).
/// (by its tool alone: the ask's input on the wire is cut short (its host's shown: options three deep come as
/// "(list)"), never the call's; the form is drawn from the call's own input)
pub fn question_ask_for<'a>(tool: &ToolCall, asks: &'a [crate::wire::types::Ask]) -> Option<&'a crate::wire::types::Ask> {
    if tool.name != "AskUserQuestion" || tool.output.is_some() || tool.ended {
        return None;
    }
    asks.iter().rev().find(|a| a.tool.as_ref().and_then(Option::as_deref) == Some("AskUserQuestion"))
}

fn waiting_ask<'a>(tool: &ToolCall, asks: &'a [crate::wire::types::Ask]) -> Option<&'a crate::wire::types::Ask> {
    if tool.output.is_some() || tool.ended {
        return None;
    }
    // (the ask's input, the tool's own, free form: compared, not read)
    let fits = |ask: &crate::wire::types::Ask| {
        let Some(asked) = ask.input.as_ref().and_then(Option::as_ref) else { return true };
        asked.iter().all(|(k, v)| match (v, tool.input.get(k)) {
            (Value::String(a), Some(Value::String(t))) => {
                // Only the host's approval preview is shortened. A complete
                // command must not match another command with extra arguments.
                a == t || a.strip_suffix('…').is_some_and(|prefix| {
                    prefix.chars().count() == baude_wire::ASK_PREVIEW_CHARS
                        && prefix.len() < t.len() && t.starts_with(prefix)
                })
            }
            (a, Some(t)) => a == t,
            (_, None) => false,
        })
    };
    asks.iter().rev().find(|a| a.tool.as_ref().and_then(Option::as_deref) == Some(tool.name.as_str()) && fits(a))
}

/// The asks no running call shown in blocks waits on (an agent whose ask's input isn't its call's, as Codex's
/// computer-use approvals: owner, 2026-12-14, "the chat goes yellow… I don't see any permission prompt"): each
/// drawn on its own at the chat's end, answered there, so no ask is left with nothing to press.
pub fn unplaced_asks<'a>(
    blocks: &[std::sync::Arc<crate::history::ChatBlock>],
    asks: &'a [crate::wire::types::Ask],
) -> Vec<&'a crate::wire::types::Ask> {
    use crate::history::ChatBlock;
    // (none waiting, nearly always: a long chat's every call isn't looked through at each draw)
    if asks.is_empty() {
        return Vec::new();
    }
    let mut placed: Vec<&str> = Vec::new();
    for block in blocks {
        let calls: Vec<&ToolCall> = match block.as_ref() {
            ChatBlock::Tool(call) => vec![call],
            ChatBlock::Tools(run) => run.calls().collect(),
            _ => continue,
        };
        for call in calls {
            if let Some(ask) = ask_for(call, asks).or_else(|| question_ask_for(call, asks)) {
                placed.push(ask.request_id.as_str());
            }
        }
    }
    asks.iter().filter(|a| !placed.contains(&a.request_id.as_str())).collect()
}

/// What an ask shown on its own is for: its description or title, else its input as JSON ("" for none).
pub fn ask_line(ask: &crate::wire::types::Ask) -> String {
    let Some(input) = ask.input.as_ref().and_then(Option::as_ref).filter(|i| !i.is_empty()) else { return String::new() };
    let said = input.get("description").or_else(|| input.get("title")).and_then(Value::as_str);
    said.map_or_else(|| serde_json::to_string(input).unwrap_or_default(), str::to_owned)
}

/// What's open in the chat's cards: (a call's id or a run's key, its output rather than its input).
pub type Disclosed = BTreeSet<(String, bool)>;

/// Opens what a call asking the person waits on, as its ask comes: the run it's in, left open once it's answered; and
/// what it would run, to judge it, once (closed again by you, it stays closed), folded again when it's answered unless
/// you'd opened it. `opened`: the calls opened so, each by this (true) or by you before. Gives the blocks that changed.
pub fn open_asked(
    blocks: &[std::sync::Arc<crate::history::ChatBlock>],
    asks: &[crate::wire::types::Ask],
    disclosed: &mut Disclosed,
    opened: &mut std::collections::HashMap<String, bool>,
) -> BTreeSet<usize> {
    use crate::history::ChatBlock;
    let mut changed = BTreeSet::new();
    if asks.is_empty() && opened.is_empty() {
        return changed;
    }
    // (the calls shown, by id, and their blocks: only theirs are folded again, another chat's left as they are)
    let mut rows = std::collections::HashMap::new();
    let mut asking = BTreeSet::new();
    for (ix, block) in blocks.iter().enumerate() {
        let (run, calls): (Option<String>, Vec<&ToolCall>) = match block.as_ref() {
            ChatBlock::Tools(run) => (Some(run_key(run)), run.calls().collect()),
            ChatBlock::Tool(t) => (None, vec![t]),
            _ => continue,
        };
        for t in calls {
            rows.insert(t.id.as_str(), ix);
            let permission = ask_for(t, asks).is_some();
            if (permission || question_ask_for(t, asks).is_some())
                && let Some(key) = &run
                && disclosed.insert((key.clone(), false))
            {
                changed.insert(ix);
            }
            if permission && !input_redundant(t) {
                asking.insert(t.id.as_str());
                if !opened.contains_key(&t.id) {
                    let ours = disclosed.insert((t.id.clone(), false));
                    opened.insert(t.id.clone(), ours);
                    if ours {
                        changed.insert(ix);
                    }
                }
            }
        }
    }
    opened.retain(|id, ours| {
        let Some(ix) = rows.get(id.as_str()).filter(|_| !asking.contains(id.as_str())) else { return true };
        if *ours && disclosed.remove(&(id.clone(), false)) {
            changed.insert(*ix);
        }
        false
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::ToolCall;

    fn call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: "t".into(),
            name: name.into(),
            body: input.get("command").and_then(Value::as_str).map_or_else(|| input.to_string(), str::to_owned),
            input,
            description: String::new(),
            output: None,
            images: Vec::new(),
            failed: false,
            ended: true,
            interrupted: false,
            background: None,
        }
    }

    #[test]
    fn cards_hide_only_plain_acknowledgements_and_keep_errors() {
        for (name, message, label) in [
            ("Edit", "The file was edited.", "tool_calls.diff"),
            ("MultiEdit", "The file /x has been updated successfully.", "tool_calls.diff"),
            ("Write", "File created successfully at: /x", "meta.input"),
            ("Skill", "Launching skill: review", "meta.input"),
        ] {
            let mut tool = call(name, serde_json::json!({"file_path": "/x"}));
            assert_eq!(crate::history::input_key(name), label);
            tool.output = Some(message.into());
            assert_eq!(shown_output(&tool), None, "{name}");
            tool.failed = true;
            assert_eq!(shown_output(&tool), Some(message));
            tool.failed = false;
            tool.output = Some(format!("{message}\nWarning: follow up"));
            assert_eq!(shown_output(&tool), tool.output.as_deref());
        }
    }

    #[test]
    fn a_picture_read_has_no_empty_output_to_open() {
        let mut tool = call("Read", serde_json::json!({"file_path": "/x.png"}));
        tool.output = Some(String::new());
        assert_eq!(shown_output(&tool), Some(""));
        tool.images = vec![crate::history::ToolImage { media_type: "image/png".into(), data: std::sync::Arc::new(vec![1].into()) }];
        assert_eq!(shown_output(&tool), None);
        tool.output = Some("cropped".into());
        assert_eq!(shown_output(&tool), Some("cropped"));
    }

    #[test]
    fn a_search_shows_its_query_once_and_keeps_extra_options_accessible() {
        let mut tool = call("WebSearch", serde_json::json!({"query": "rust"}));
        assert_eq!(crate::history::summarize_tool(&tool.name, &tool.input), "rust");
        assert!(input_redundant(&tool));
        tool.input["allowed_domains"] = serde_json::json!(["example.org"]);
        assert!(!input_redundant(&tool));
        let InputView::Table(rows) = input_view(&tool) else { panic!("missing search options") };
        assert!(rows.iter().any(|row| row.key == "allowed domains" && row.value.contains("example.org")));
    }

    #[test]
    fn interrupted_calls_have_no_spinner_and_late_results_clear_the_marker() {
        let mut tool = call("Bash", serde_json::json!({"command": "ls"}));
        tool.ended = false;
        assert!(tool.running());
        tool.ended = true;
        tool.interrupted = true;
        assert!(interrupted(&tool));
        assert!(!tool.running());
        tool.output = Some("file".into());
        assert!(!interrupted(&tool));
        assert_eq!(shown_output(&tool), Some("file"));
    }

    #[test]
    fn tool_search_uses_card_names_only_for_explicit_selections() {
        let query = "select: mcp__mesh__call_op, ,Read, mcp__chat__ask_user,";
        let tool = call("ToolSearch", serde_json::json!({"query":query,"max_results":3}));
        let InputView::Selection { labels, rest } = input_view(&tool) else { panic!("missing selection") };
        assert_eq!(labels, ["Mesh / Call operation", "Read", "Chat / Ask user"]);
        assert_eq!(crate::history::summarize_tool(&tool.name, &tool.input), labels.join(", "));
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].key, "max results");
        assert_eq!(crate::history::summarize_tool("WebSearch", &tool.input), query);
        let empty = call("ToolSearch", serde_json::json!({"query":"select: ,"}));
        assert_eq!(crate::history::summarize_tool(&empty.name, &empty.input), "select: ,");
        assert!(matches!(input_view(&empty), InputView::Table(_)));
        let plain = call("ToolSearch", serde_json::json!({"query":"find a file"}));
        assert_eq!(crate::history::summarize_tool(&plain.name, &plain.input), "find a file");
        assert!(matches!(input_view(&plain), InputView::Table(_)));
    }

    #[test]
    fn grouped_commands_keep_their_output_status_and_individual_controls() {
        use crate::history::{ChatBlock, grouped, input_key, run_line};
        use std::sync::Arc;
        let command = |id: &str| ToolCall {
            id: id.into(),
            ..call("Bash", serde_json::json!({"command":"cargo test"}))
        };
        let mut complete = command("a");
        complete.output = Some("ok\n".repeat(300));
        let mut failed = command("b");
        failed.failed = true;
        failed.output = Some("exit status 1".into());
        let mut active = command("c");
        active.ended = false;
        let blocks = [complete, failed, active].map(|t| Arc::new(ChatBlock::Tool(t)));
        let shown = grouped(&blocks, &[]);
        assert_eq!(shown.len(), 1);
        let ChatBlock::Tools(run) = shown[0].as_ref() else { panic!("expected a folded run") };
        assert_eq!(run_line(run), "3 tool calls, 1 failed");
        let calls: Vec<_> = run.calls().collect();
        assert_eq!(input_key(&calls[0].name), "common.command");
        assert_eq!(shown_output(calls[0]).unwrap().lines().count(), 300);
        assert_eq!(shown_output(calls[1]), Some("exit status 1"));
        assert!(calls[2].running());
        assert!(calls.iter().all(|t| t.id != run_key(run)));
    }

    #[test]
    fn grouped_permissions_stay_with_their_edit_and_mcp_calls() {
        use crate::history::{ChatBlock, grouped, tool_label};
        use std::sync::Arc;
        let edit = serde_json::json!({"file_path":"x.rs", "old_string":"one", "new_string":"two"});
        let args = serde_json::json!({"op":"list"});
        let running = |name: &str, input| Arc::new(ChatBlock::Tool(ToolCall {
            id: name.into(), ended: false, ..call(name, input)
        }));
        let blocks = [running("Edit", edit.clone()), running("mcp__mesh__call_op", args.clone())];
        let shown = grouped(&blocks, &[]);
        let asks = serde_json::from_value::<Vec<crate::wire::types::Ask>>(serde_json::json!([
            {"request_id":"m", "tool":"mcp__mesh__call_op", "input":args},
            {"request_id":"e", "tool":"Edit", "input":edit}
        ])).unwrap();
        let ChatBlock::Tools(run) = shown[0].as_ref() else { panic!("missing grouped calls") };
        let calls: Vec<_> = run.calls().collect();
        assert_ne!(calls[0].id, calls[1].id);
        assert_eq!(ask_for(calls[0], &asks).unwrap().request_id, "e");
        assert!(matches!(input_view(calls[0]), InputView::Diff { .. }));
        assert_eq!(ask_for(calls[1], &asks).unwrap().request_id, "m");
        assert_eq!(tool_label(&calls[1].name), "Mesh / Call operation");
        assert!(unplaced_asks(&shown, &asks).is_empty());
    }

    #[test]
    fn a_call_that_asks_is_opened_once_and_folded_when_answered() {
        use crate::history::{ChatBlock, grouped};
        use std::sync::Arc;
        let running = |id: &str| {
            let input = serde_json::json!({"command": format!("run {id}")});
            Arc::new(ChatBlock::Tool(ToolCall { id: id.into(), ended: false, ..call("Bash", input) }))
        };
        let shown = grouped(&[running("a"), running("b")], &[]);
        let asks: Vec<crate::wire::types::Ask> =
            serde_json::from_value(serde_json::json!([{"request_id": "r", "tool": "Bash", "input": {"command": "run b"}}])).unwrap();
        let (mut disclosed, mut opened) = (Disclosed::new(), std::collections::HashMap::new());
        let run = ("run:a".to_owned(), false);
        let b = ("b".to_owned(), false);
        assert_eq!(open_asked(&shown, &asks, &mut disclosed, &mut opened).len(), 1);
        assert_eq!(disclosed, Disclosed::from([run.clone(), b.clone()]));
        // (closed by you, it stays closed)
        disclosed.remove(&b);
        assert!(open_asked(&shown, &asks, &mut disclosed, &mut opened).is_empty());
        assert!(!disclosed.contains(&b));
        disclosed.insert(b.clone());
        // (another chat's blocks shown meanwhile: this one's left as it is)
        open_asked(&[], &[], &mut disclosed, &mut opened);
        assert!(disclosed.contains(&b));
        open_asked(&shown, &[], &mut disclosed, &mut opened);
        assert_eq!(disclosed, Disclosed::from([run.clone()]));
        // (opened by you before it asked: left open after)
        disclosed.insert(b.clone());
        open_asked(&shown, &asks, &mut disclosed, &mut opened);
        open_asked(&shown, &[], &mut disclosed, &mut opened);
        assert_eq!(disclosed, Disclosed::from([run, b]));
    }

    #[test]
    fn edit_colours_keep_sides_separate_and_copy_the_full_replacement() {
        let added = "fn main() {\n    println!(\"café\");\n}\n";
        let hunk = super::Hunk::of("/* old\ncomment", added);
        for dark in [false, true] {
            let rows = hunk.line_colours("rs", dark);
            assert_eq!(rows.len(), 5);
            assert!(!rows[1].is_empty());
            assert!(!rows[2].is_empty());
            assert_eq!(rows[2..], super::Hunk::of("", added).line_colours("rs", dark));
            for (line, spans) in hunk.old.iter().chain(&hunk.new).zip(rows) {
                for (a, b, _) in spans {
                    assert!(a < b && line.get(a..b).is_some());
                }
            }
        }
        assert_eq!(hunk.put_in(), added);
        assert!(hunk.line_colours("", true).iter().all(Vec::is_empty));
    }

    #[test]
    fn a_reads_numbers_are_a_dim_gutter_apart_from_its_code() {
        let (shown, runs) = read_pieces("     1→#!/usr/bin/env python3\n     2→def f(x):\n", "py", crate::side_panel::code::tokens);
        assert!(runs.iter().any(|(r, c)| c.is_none() && &shown[r.clone()] == "     1→"));
        assert!(runs.iter().any(|(r, c)| *c == Some("keyword") && &shown[r.clone()] == "def"), "{runs:?}");
        for pair in runs.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start, "{runs:?}");
        }
    }

    #[test]
    fn questions_are_answered_once_each_has_one() {
        let input = serde_json::json!({"questions": [
            {"question": "Where?", "header": "Storage", "options": [{"label": "Here", "description": "d"}, "There"]},
            {"question": "Which?", "multiSelect": true, "options": [{"label": "A"}, {"label": "B"}]}]});
        let asked = asked(&input);
        assert_eq!((asked.len(), asked[0].options[1].0.as_str(), asked[1].several), (2, "There", true));
        let mut picked = vec![Picked::default(); 2];
        let own = ["".to_owned(), " more ".to_owned()];
        picked[0].pick(Some(0), false);
        picked[0].pick(Some(1), false);
        assert_eq!(answered_input(&input, &picked, &own), None);
        picked[1].pick(Some(1), true);
        picked[1].pick(Some(0), true);
        picked[1].pick(None, true);
        let sent = answered_input(&input, &picked, &own).unwrap();
        assert_eq!(sent["answers"], serde_json::json!({"Where?": "There", "Which?": "A, B, more"}));
        assert_eq!(sent["questions"], input["questions"]);
        // (Other picked with nothing written isn't an answer, and takes the place of one picked)
        picked[0].pick(None, false);
        assert!(picked[0].chosen.is_empty());
        assert_eq!(answered_input(&input, &picked, &own), None);
        assert_eq!(answered_input(&serde_json::json!({}), &[], &[]), None);
    }

    #[test]
    fn multi_edit_uses_one_highlighting_limit() {
        let tool = call("MultiEdit", serde_json::json!({"file_path":"/tmp/test.rs"}));
        let hunks = vec![super::Hunk::of("", &"fn x() {} ".repeat(6000)); 2];
        assert_eq!(super::diff_language(&tool, &hunks[..1]), "rs");
        assert!(super::diff_language(&tool, &hunks).is_empty());
    }

    #[test]
    fn write_input_names_the_file_only_in_the_header() {
        let write = call("Write", serde_json::json!({"file_path":"/tmp/example.rs","content":"fn main() {}"}));
        let super::InputView::Write { note, text, lang } = super::input_view(&write) else { panic!() };
        assert_eq!(text, "fn main() {}");
        assert_eq!(lang, "rs");
        assert!(!note.contains("example.rs"));
    }

    #[test]
    fn each_kind_of_input_reads_as_its_kind() {
        let edit = call("Edit", serde_json::json!({"file_path": "/x.rs", "old_string": "a\nb", "new_string": "c"}));
        assert_eq!(
            input_view(&edit),
            InputView::Diff { note: None, hunks: vec![Hunk { old: vec!["a".into(), "b".into()], new: vec!["c".into()], more: 0, whole: "c".into() }] }
        );
        let todo = call("TodoWrite", serde_json::json!({"todos": [{"content": "x", "status": "completed"}, {"activeForm": "y"}]}));
        assert_eq!(
            input_view(&todo),
            InputView::Todos(vec![
                Todo { state: TodoState::Done, text: "x".into() },
                Todo { state: TodoState::ToDo, text: "y".into() }
            ])
        );
        let mcp = call("mcp__mesh__start_session", serde_json::json!({"waitForReply": false, "cwd": "", "prompt": "a\nb"}));
        let InputView::Table(rows) = input_view(&mcp) else { panic!() };
        assert_eq!(rows.len(), 2);
        // (in the order they were given)
        assert_eq!(rows[0].key, "wait for reply");
        assert!(rows[0].mono);
        assert_eq!(rows[1].key, "prompt");
        assert!(rows[1].block);
        let bash = call("Bash", serde_json::json!({"command": "ls"}));
        assert_eq!(input_view(&bash), InputView::Shell { command: "ls".into(), tools: Vec::new() });
    }

    #[test]
    fn a_command_names_the_mcp_tools_it_runs_once_each() {
        let names = |c: &str| super::shell_tools(c).into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(
            names("mcp__mesh__hosts | jq .; mcp__chat__ask_user --q 'x' && mcp__mesh__hosts"),
            ["mcp__mesh__hosts", "mcp__chat__ask_user"]
        );
        assert!(names("echo xmcp__mesh__hosts mcp__ mcp__mesh mcp__mesh__").is_empty());
        assert_eq!(names("$(mcp__emission__tabs_context)"), ["mcp__emission__tabs_context"]);
    }

    #[test]
    fn linked_subagents_keep_view_beside_the_error() {
        for name in ["Agent", "Task", "mcp__tools__Agent"] {
            let mut agent = call(name, serde_json::json!({"prompt": "check"}));
            agent.output = Some("report".into());
            assert_eq!(super::card_actions(&agent, true), (true, None));
            assert_eq!(super::card_actions(&agent, false), (true, Some("report")));
            agent.failed = true;
            agent.output = Some("exit status 1".into());
            assert_eq!(super::card_actions(&agent, true), (true, Some("exit status 1")));
            assert_eq!(super::card_actions(&agent, false), (false, Some("exit status 1")));
        }
        let mut shell = call("Bash", serde_json::json!({"command": "ls"}));
        shell.output = Some("out".into());
        assert_eq!(super::card_actions(&shell, true), (false, Some("out")));
    }

    #[test]
    fn background_only_moves_running_commands_and_agents_without_pending_approval() {
        use crate::history::{ChatBlock, ChatHistory, ToolRun};
        use std::sync::Arc;
        let running = |name: &str| ToolCall {
            id: name.to_owned(),
            ended: false,
            ..call(name, serde_json::json!({"command":"ls"}))
        };
        for name in ["Bash", "PowerShell", "Task", "Agent"] {
            let mut tool = running(name);
            assert!(tool.backgroundable());
            tool.interrupted = true;
            assert!(!tool.backgroundable());
            tool.interrupted = false;
            tool.ended = true;
            assert!(!tool.backgroundable());
        }
        let mut history = ChatHistory::default();
        history.blocks.push(ChatBlock::Tool(running("Bash")));
        let calls = ["BashOutput", "Read", "Agent"].map(|name| Arc::new(ChatBlock::Tool(running(name))));
        history.blocks.push(ChatBlock::Tools(ToolRun(calls.into())));
        assert_eq!(history.backgroundable(&[]), ["Bash", "Agent"]);
        let ask = serde_json::from_value(serde_json::json!({
            "request_id":"r", "tool":"Bash", "input":{"command":"ls"}
        })).unwrap();
        assert_eq!(history.backgroundable(&[ask]), ["Agent"]);
    }

    #[test]
    fn permission_requires_the_full_command_unless_the_preview_was_shortened() {
        let running = |command: &str| ToolCall {
            ended: false,
            ..call("Bash", serde_json::json!({"command":command}))
        };
        let request = |command: &str| -> crate::wire::types::Ask {
            serde_json::from_value(serde_json::json!({
                "request_id":command, "tool":"Bash", "input":{"command":command}
            })).unwrap()
        };
        let short = running("cargo test");
        let long = running("cargo test --release");
        let asks = [request("cargo test"), request("cargo test --release")];
        assert_eq!(ask_for(&short, &asks).unwrap().request_id, "cargo test");
        assert_eq!(ask_for(&long, &asks).unwrap().request_id, "cargo test --release");
        assert!(ask_for(&long, &asks[..1]).is_none());
        assert!(ask_for(&short, &asks[1..]).is_none());
        assert!(ask_for(&long, &[request("cargo test --r…")]).is_none());
        assert!(ask_for(&running("echo …"), &[request("echo …")]).is_some());
        assert!(ask_for(&running("echo hello"), &[request("echo …")]).is_none());
        assert!(ask_for(&short, &[request("cargo test --r…")]).is_none());
        assert!(ask_for(&long, &[request("…")]).is_none());
        let shown = [std::sync::Arc::new(crate::history::ChatBlock::Tool(short))];
        let pending = unplaced_asks(&shown, &asks);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request_id, "cargo test --release");
    }

    #[test]
    fn a_running_call_finds_the_ask_it_waits_on() {
        let prefix = format!("echo {}", "é".repeat(395));
        let mut bash = call("Bash", serde_json::json!({"command": format!("{prefix}tail")}));
        bash.ended = false;
        let ask = |tool: &str, input: Value| -> crate::wire::types::Ask {
            serde_json::from_value(serde_json::json!({"request_id": "r", "tool": tool, "input": input})).unwrap()
        };
        let asks = [ask("Bash", serde_json::json!({"command": format!("{prefix}…")}))];
        assert!(ask_for(&bash, &asks).is_some());
        assert!(ask_for(&bash, &[ask("Bash", serde_json::json!({"command": "ls"}))]).is_none());
        assert!(ask_for(&bash, &[ask("Edit", serde_json::json!({}))]).is_none());
        bash.ended = true;
        assert!(ask_for(&bash, &asks).is_none());
    }

    #[test]
    fn a_plain_read_has_no_input_and_its_output_is_numbered_code() {
        let mut read = call("Read", serde_json::json!({"file_path": "/a/x.py"}));
        assert!(input_redundant(&read));
        read.input = serde_json::json!({"file_path": "/a/x.py", "offset": 10});
        assert!(!input_redundant(&read));
        assert_eq!(output_view(&read), OutputView::Read { lang: "py".into() });
        assert_eq!(read_lines("     1→def f():\nplain"), vec![("     1→", "def f():"), ("", "plain")]);
    }

    #[test]
    fn an_ask_no_running_call_fits_is_unplaced() {
        use crate::wire::types::Ask;
        let mut running = call("mcp__cua_repl__js", serde_json::json!({"code": "let ch=await cua.getApp('Google Chrome')", "title": "Locating the browser window"}));
        running.ended = false;
        let mut bash = call("Bash", serde_json::json!({"command": "ls"}));
        bash.ended = false;
        let blocks = vec![std::sync::Arc::new(crate::history::ChatBlock::Tool(running)), std::sync::Arc::new(crate::history::ChatBlock::Tool(bash))];
        let ask = |id: &str, tool: &str, input: serde_json::Value| Ask {
            request_id: id.into(),
            tool: Some(Some(tool.into())),
            input: Some(input.as_object().map(|m| m.clone().into_iter().collect())),
        };
        // (Codex's approval: its params aren't the call's input)
        let asks = vec![ask("1", "mcp__cua_repl__js", serde_json::json!({"app": "Google Chrome"})), ask("2", "Bash", serde_json::json!({"command": "ls"}))];
        let left: Vec<&str> = unplaced_asks(&blocks, &asks).iter().map(|a| a.request_id.as_str()).collect();
        assert_eq!(left, vec!["1"]);
    }
}
