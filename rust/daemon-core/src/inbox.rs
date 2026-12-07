//! The Inbox (Python's inbox.py): what a Bot's task, or a chat's model, asks of a person, kept by its host. A chat
//! raises an ask with its own tools (inbox_raise with its session, on its tools' connection: `as`), or its model's
//! AskUserQuestion call puts its questions in one; a task's script raises one with its run's token (the tasks port's).
//! Every head that may manage the asking chat is told it, and told again as it changes (inbox_changed). A person
//! answers by pressing a button (inbox_press), has a model propose an answer (inbox_route model), sends it to a Bot
//! (inbox_route bot), writes back to the asker (inbox_say), or dismisses it. A chat's ask is answered back into that
//! chat as a message from the Inbox once it's idle (deliver), unless its model waits for it (inbox_wait).
//!
//! Kept in the host's state folder, inbox/: asks.json, and pictures/<sha256's first 16 hex>.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use base64::Engine as _;
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use crate::{
    forms,
    server::{Host, Server, deny, error, reply},
    state::{id, now, read_json, text, truthy},
    wording::say,
};

const BODY_MAX: usize = 200_000;
const TITLE_MAX: usize = 200;
const BUTTONS_MAX: usize = 30;
const LABEL_MAX: usize = 200;
const PICTURES_MAX: usize = 24;
const ATTACHMENTS_MOST: usize = 10;
const ATTACHMENT_MAX: usize = 10_000_000;
const VIDEO_MAX: usize = 20_000_000;
const FRESH: Duration = Duration::from_secs(120);
const VERSIONS_MAX: usize = 50;
const TEXT_MAX: usize = 20_000;
const REPLY_MAX: usize = 4000;
const WAIT_MAX_S: f64 = 600.0;
const DONE_KEEP_S: f64 = 7.0 * 86400.0;
const DISMISSED_S: f64 = 2.0 * 86400.0;
const STYLES: &[&str] = &[
    "primary",
    "secondary",
    "blue",
    "teal",
    "green",
    "yellow",
    "orange",
    "red",
    "pink",
    "purple",
    "slate",
];
const SCRIPT_OPS: &[&str] = &["inbox_raise", "inbox_withdraw", "inbox_wait"];
/// The Inbox's ops, which Python's serverrun takes before its chats' path.
pub(crate) const OPS: &[&str] = &[
    "inbox",
    "inbox_press",
    "inbox_route",
    "inbox_say",
    "inbox_dismiss",
    "inbox_send_now",
    "inbox_remove",
    "inbox_picture",
    "inbox_revise",
    "inbox_thread_reply",
    "inbox_raise",
    "inbox_withdraw",
    "inbox_wait",
];

type Asks = Map<String, Value>;

#[derive(Default)]
pub(crate) struct Inbox {
    folder: PathBuf,
    asks: Asks,
    /// Pictures just kept and not yet in an ask: sha -> when, so save() leaves them.
    fresh: BTreeMap<String, Instant>,
    /// The start_key of a model's session asked to answer an ask -> that ask's id.
    proposing: BTreeMap<String, String>,
    /// A chat's ask's id -> how many of its model's inbox_waits wait on it.
    waiters: BTreeMap<String, usize>,
    /// A chat's id -> how many of its turns have ended (or its agent gone): a wait ends with its turn.
    turns: BTreeMap<String, u64>,
    /// A chat's ask's id -> why it couldn't be sent its answer, as last logged.
    untold: BTreeMap<String, String>,
    /// An ask changed: waits look again.
    changed: Arc<Notify>,
    /// Asks answered to tell their chats: deliver soon (Python's woken).
    pub woken: bool,
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// An ask as the wire has it: its pictures without where they're kept, nothing private (`_` keys).
fn shown(ask: &Value) -> Value {
    let mut out = Map::new();
    for (k, v) in ask.as_object().into_iter().flatten() {
        if k.starts_with('_') {
            continue;
        }
        if k == "versions" {
            let versions: Vec<Value> = v
                .as_array()
                .into_iter()
                .flatten()
                .map(|version| {
                    let mut version = version.clone();
                    if let Some(pictures) = version["pictures"].as_array_mut() {
                        for p in pictures {
                            if let Some(p) = p.as_object_mut() {
                                p.shift_remove("sha");
                            }
                        }
                    }
                    version
                })
                .collect();
            out.insert(k.clone(), json!(versions));
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// shown, with its box's draft if it's told one who may write back to it.
fn drafted(ask: &Value, writes: bool) -> Value {
    let mut out = shown(ask);
    if writes {
        out["draft"] = ask.get("_draft").cloned().unwrap_or(Value::Null);
    }
    out
}

fn last(ask: &Value) -> &Value {
    ask["versions"]
        .as_array()
        .and_then(|v| v.last())
        .unwrap_or(&Value::Null)
}

/// What an ask's called in the list: its title, else its body's first line that says something.
pub(crate) fn title_of(version: &Value) -> String {
    if let Some(t) = text(&version["title"]) {
        return t.to_owned();
    }
    for line in baude_wire::py::splitlines(s(&version["body"])) {
        let line = baude_wire::py::strip(baude_wire::py::strip(line).trim_start_matches('#'));
        if !line.is_empty() && !line.starts_with("![") && !line.starts_with('|') {
            return line.chars().take(TITLE_MAX).collect();
        }
    }
    String::new()
}

fn is_chats(ask: &Value) -> bool {
    !truthy(&ask["run"])
}

fn dismissed(ask: &Value) -> bool {
    matches!(s(&ask["status"]), "answered" | "withdrawn")
        && now()
            - ask["_done"]
                .as_f64()
                .filter(|d| *d != 0.0)
                .or_else(|| ask["answer"]["at"].as_f64())
                .unwrap_or(0.0)
            < DISMISSED_S
}

fn quiet(ask: &Value) -> bool {
    truthy(&ask["answer"]["quiet"])
}

/// An ask's status and answer as its asker's told them (a quiet dismissal: waiting, unanswered).
fn asker_sees(ask: &Value) -> (Value, Value) {
    if quiet(ask) {
        (json!("waiting"), Value::Null)
    } else {
        (
            ask["status"].clone(),
            ask.get("answer").cloned().unwrap_or(Value::Null),
        )
    }
}

fn x(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// The number of an ask's latest version.
fn version_n(ask: &Value) -> Value {
    last(ask)
        .get("n")
        .cloned()
        .unwrap_or_else(|| json!(ask["versions"].as_array().map_or(0, Vec::len)))
}

/// An ask's answer as its asker's told it: one <baude-inbox> block.
fn answer_said(ask: &Value, whole: bool) -> String {
    let a = &ask["answer"];
    let v = last(ask);
    let mut attrs = format!(
        "ask=\"{}\" title=\"{}\" version=\"{}\"",
        x(s(&ask["id"])),
        x(&title_of(v)),
        baude_wire::py::py_str(&version_n(ask))
    );
    if !is_chats(ask) {
        attrs += &format!(" task=\"{}\"", x(s(&ask["task_name"])));
    }
    if truthy(&a["by"]) {
        attrs += &format!(" by=\"{}\"", x(&baude_wire::py::py_str(&a["by"])));
    }
    let mut lines = vec![format!("<baude-inbox {attrs}>")];
    if a["button"].as_i64().unwrap_or(0) >= 0 && truthy(&a["label"]) {
        lines.push(format!(
            "<pressed index=\"{}\">{}</pressed>",
            baude_wire::py::py_str(&a["button"]),
            x(s(&a["label"]))
        ));
    }
    let labels: BTreeMap<&str, &Value> = v["form"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| (s(&f["name"]), &f["label"]))
        .collect();
    for (k, val) in a["values"].as_object().into_iter().flatten() {
        let label = labels
            .get(k.as_str())
            .filter(|l| truthy(l))
            .map(|l| format!(" label=\"{}\"", x(s(l))))
            .unwrap_or_default();
        let said = match val {
            Value::String(t) => t.clone(),
            other => baude_wire::py::dumps(other),
        };
        lines.push(format!(
            "<field name=\"{}\"{label}>{}</field>",
            x(k),
            x(&said)
        ));
    }
    if truthy(&a["text"]) {
        lines.push(format!("<wrote>{}</wrote>", x(s(&a["text"]))));
    }
    if truthy(&a["dismissed"]) {
        lines.push(format!(
            "<dismissed>{}</dismissed>",
            x(&say("inbox.dismissed_said", &[]))
        ));
    }
    if whole {
        lines.push(format!("<ask>\n{}\n</ask>", x(&said(ask, None))));
    }
    lines.push("</baude-inbox>".into());
    lines.join("\n")
}

/// An ask as a model or a Bot is told it.
fn said(ask: &Value, version: Option<&Value>) -> String {
    let v = version.unwrap_or_else(|| last(ask));
    let mut lines = vec![
        format!("## {}", title_of(v)),
        String::new(),
        baude_wire::py::strip(s(&v["body"])).to_owned(),
        String::new(),
        say("inbox.buttons_said", &[]),
    ];
    for (i, b) in v["buttons"].as_array().into_iter().flatten().enumerate() {
        lines.push(format!("- {i}: {}", s(&b["label"])));
    }
    if let Some(form) = v["form"].as_array().filter(|f| !f.is_empty()) {
        lines.push(String::new());
        lines.push(say("inbox.form_said", &[]));
        lines.extend(form.iter().map(forms::field_said));
    }
    lines.join("\n")
}

fn options(q: &Value) -> Vec<Value> {
    q["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| truthy(o))
        .map(|o| {
            if o.is_object() {
                o.clone()
            } else {
                json!({"label": baude_wire::py::py_str(o)})
            }
        })
        .collect()
}

fn questions(inp: &Value) -> Vec<&Value> {
    inp["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|q| {
            q["question"]
                .as_str()
                .is_some_and(|t| !baude_wire::py::strip(t).is_empty())
        })
        .collect()
}

fn option_line(o: &Value) -> String {
    let label = o
        .get("label")
        .map(baude_wire::py::py_str)
        .unwrap_or_default();
    match o.get("description").filter(|d| truthy(d)) {
        Some(d) => format!("- **{label}**: {}", baude_wire::py::py_str(d)),
        None => format!("- **{label}**"),
    }
}

/// An AskUserQuestion's questions as an Inbox ask, or None if it has none.
fn question_version(inp: &Value) -> Option<Value> {
    let qs = questions(inp);
    if qs.is_empty() {
        return None;
    }
    let label_of = |o: &Value| {
        o.get("label")
            .map(baude_wire::py::py_str)
            .unwrap_or_default()
    };
    if qs.len() == 1 && !truthy(&qs[0]["multiSelect"]) {
        let opts: Vec<Value> = options(qs[0])
            .into_iter()
            .filter(|o| !baude_wire::py::strip(&label_of(o)).is_empty())
            .collect();
        if opts.is_empty() || opts.len() > 30 {
            return None;
        }
        let body = opts.iter().map(option_line).collect::<Vec<_>>().join("\n");
        let buttons: Vec<Value> = opts
            .iter()
            .map(|o| {
                let l = label_of(o);
                json!({"label": if l.is_empty() { "?".to_owned() } else { l }})
            })
            .collect();
        return Some(
            json!({"title": qs[0]["question"], "body": body, "buttons": buttons, "form": []}),
        );
    }
    let mut form = Vec::new();
    let mut parts = Vec::new();
    let other = say("common.other", &[]);
    for (i, q) in qs.iter().enumerate() {
        let opts = options(q);
        parts.push(format!(
            "**{}**\n\n{}",
            s(&q["question"]),
            opts.iter().map(option_line).collect::<Vec<_>>().join("\n")
        ));
        let label = if truthy(&q["header"]) {
            baude_wire::py::py_str(&q["header"])
        } else {
            s(&q["question"]).to_owned()
        };
        if truthy(&q["multiSelect"]) {
            for (j, o) in opts.iter().enumerate() {
                form.push(json!({"name": format!("q{i}_{j}"), "type": "bool",
                                 "label": format!("{label}: {}", label_of(o))}));
            }
        } else if !opts.is_empty() {
            let choices: Vec<String> = opts
                .iter()
                .map(|o| {
                    let l = label_of(o);
                    if l.is_empty() { "?".to_owned() } else { l }
                })
                .collect();
            form.push(json!({"name": format!("q{i}"), "type": "choice", "label": label, "choices": choices}));
        }
        form.push(json!({"name": format!("q{i}_other"), "type": "text", "label": format!("{label}: {other}")}));
    }
    let title = if qs.len() > 1 {
        json!(say("asks.has_question", &[("name", json!("Claude"))]))
    } else {
        qs[0]["question"].clone()
    };
    Some(
        json!({"title": title, "body": parts.join("\n\n"), "form": form,
                "buttons": [{"label": say("asks.answer", &[]), "style": "primary"},
                            {"label": say("asks.skip", &[])}]}),
    )
}

/// What an AskUserQuestion's call is given for a press of its ask: {question: answer}, or None for Skip.
fn question_answers(
    inp: &Value,
    version: &Value,
    button: usize,
    values: &Map<String, Value>,
) -> Option<Value> {
    let qs = questions(inp);
    if version["form"].as_array().is_none_or(Vec::is_empty) {
        let opts = qs.first().map(|q| options(q)).unwrap_or_default();
        return Some(match opts.get(button) {
            Some(o) => {
                json!({s(&qs[0]["question"]): o.get("label").map(baude_wire::py::py_str).unwrap_or_default()})
            }
            None => json!({}),
        });
    }
    if button == 1 {
        return None;
    }
    let mut out = Map::new();
    for (i, q) in qs.iter().enumerate() {
        let other = values
            .get(&format!("q{i}_other"))
            .map(|v| baude_wire::py::strip(&baude_wire::py::py_str(v)).to_owned())
            .unwrap_or_default();
        let said = if truthy(&q["multiSelect"]) {
            let mut picked: Vec<String> = options(q)
                .iter()
                .enumerate()
                .filter(|(j, _)| values.get(&format!("q{i}_{j}")).is_some_and(truthy))
                .map(|(_, o)| {
                    o.get("label")
                        .map(baude_wire::py::py_str)
                        .unwrap_or_default()
                })
                .collect();
            if !other.is_empty() {
                picked.push(other);
            }
            picked.join(", ")
        } else if !other.is_empty() {
            other
        } else {
            values
                .get(&format!("q{i}"))
                .map(baude_wire::py::py_str)
                .unwrap_or_default()
        };
        if !said.is_empty() {
            out.insert(s(&q["question"]).to_owned(), json!(said));
        }
    }
    Some(Value::Object(out))
}

/// What a chat's called, as an ask from it says: its Bot's name, else its title.
fn chat_of(server: &Server, sid: &str) -> Value {
    let Some(session) = server.sessions.get(sid) else {
        return Value::Null;
    };
    if let Some(name) = text(&session.meta["bot"]["name"]) {
        return json!(name);
    }
    let title = session.listing(&server.dir)["title"].clone();
    if truthy(&title) { title } else { Value::Null }
}

fn bot_name(server: &Server, sid: &str) -> Value {
    server
        .sessions
        .get(sid)
        .and_then(|s| text(&s.meta["bot"]["name"]))
        .map_or(Value::Null, |n| json!(n))
}

fn new_ask_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_owned()
}

type Result<T> = std::result::Result<T, String>;

impl Inbox {
    /// The asks kept, as Python's Inbox.__init__ reads them: one waiting as the host stopped is stopped, unless it's a
    /// chat's still there (not a question's); those done with, let go of.
    pub fn load(dir: &Path, server_sessions: &BTreeMap<String, crate::state::Session>) -> Self {
        let folder = dir.join("inbox");
        let mut asks = Asks::new();
        let kept = read_json(&folder.join("asks.json")).unwrap_or(Value::Null);
        for a in kept["asks"].as_array().into_iter().flatten() {
            if !a.is_object() || id(&a["id"]).is_none() || !truthy(&a["versions"]) {
                continue;
            }
            let mut a = a.clone();
            let chat = if is_chats(&a) {
                text(&a["session"]).and_then(|sid| server_sessions.get(sid))
            } else {
                None
            };
            let status = s(&a["status"]).to_owned();
            if matches!(status.as_str(), "answered" | "withdrawn")
                && !dismissed(&a)
                && !(chat.is_some()
                    && (truthy(&a["_tell"])
                        || now() - a["_done"].as_f64().unwrap_or(0.0) < DONE_KEEP_S))
            {
                continue;
            }
            let archived = chat.is_some_and(|c| truthy(&c.meta["archived"]));
            if status == "waiting"
                && (!is_chats(&a) || chat.is_none() || archived || truthy(&a["question"]))
            {
                a["status"] = json!("stopped");
            }
            if status == "answered" && truthy(&a["_tell"]) && chat.is_some() && archived {
                a.as_object_mut().unwrap().shift_remove("_tell");
                a["status"] = json!("stopped");
            }
            if a["proposal"]["status"] == "answering" {
                a["proposal"] = Value::Null;
            }
            a["sent_to"] = Value::Null;
            a["sent_to_name"] = Value::Null;
            asks.insert(s(&a["id"]).to_owned(), a);
        }
        Self {
            folder,
            asks,
            ..Self::default()
        }
    }

    fn save(&mut self) {
        let path = self.folder.join("asks.json");
        let all: Vec<Value> = self.asks.values().cloned().collect();
        let _ = crate::state::write_json_indented(&path, &json!({"asks": all}));
        self.fresh.retain(|_, t| t.elapsed() < FRESH);
        let mut used: std::collections::BTreeSet<String> = self.fresh.keys().cloned().collect();
        for a in self.asks.values() {
            for v in a["versions"].as_array().into_iter().flatten() {
                for p in v["pictures"].as_array().into_iter().flatten() {
                    used.insert(s(&p["sha"]).to_owned());
                }
            }
            for c in a["comments"].as_array().into_iter().flatten() {
                for x in c["attachments"].as_array().into_iter().flatten() {
                    used.insert(s(&x["sha"]).to_owned());
                }
            }
        }
        let pictures = self.folder.join("pictures");
        for entry in fs::read_dir(&pictures).into_iter().flatten().flatten() {
            if !used.contains(&*entry.file_name().to_string_lossy()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// data kept under pictures/ by its hash: its sha.
    fn keep(&mut self, data: &[u8]) -> Result<String> {
        let digest = ring::digest::digest(&ring::digest::SHA256, data);
        let sha = hex::encode(digest.as_ref())[..16].to_owned();
        let path = self.folder.join("pictures").join(&sha);
        self.fresh.insert(sha.clone(), Instant::now());
        if !path.exists() {
            let folder = self.folder.join("pictures");
            let _ = std::os::unix::fs::DirBuilderExt::mode(
                fs::DirBuilder::new().recursive(true),
                0o700,
            )
            .create(&folder);
            crate::state::write_strict(&path, data, None).map_err(|e| e.to_string())?;
        }
        Ok(sha)
    }

    fn picture_kept(&mut self, p: &Value) -> Result<Value> {
        let name = p["name"].as_str().filter(|n| valid_name(n));
        let Some(name) = name else {
            return Err(say(
                "inbox.bad_name",
                &[("name", json!(baude_wire::py::py_str(&p["name"])))],
            ));
        };
        let bad = || say("inbox.bad_picture", &[("name", json!(name))]);
        let data = base64::engine::general_purpose::STANDARD
            .decode(p["data"].as_str().unwrap_or_default())
            .map_err(|_| bad())?;
        let mime = crate::imagehead::mime_of(&data).ok_or_else(bad)?;
        let limit = if mime == "video/mp4" {
            VIDEO_MAX
        } else {
            baude_wire::constants::IMAGE_BYTES_MAX as usize
        };
        if data.len() > limit {
            return Err(say(
                "inbox.too_big",
                &[("name", json!(name)), ("max", json!(limit))],
            ));
        }
        let (w, h) = crate::imagehead::size_of(&data, mime)
            .map_or((Value::Null, Value::Null), |(w, h)| (json!(w), json!(h)));
        let sha = self.keep(&data)?;
        Ok(
            json!({"name": name, "mime": mime, "size": data.len(), "width": w, "height": h, "sha": sha}),
        )
    }

    /// An ask's version from what a request gives, each left out taken from last (the version before).
    fn version(&mut self, msg: &Value, last: Option<&Value>, by: Value) -> Result<Value> {
        let empty = json!({});
        let last_v = last.unwrap_or(&empty);
        let body = if msg["body"].is_null() {
            &last_v["body"]
        } else {
            &msg["body"]
        };
        let Some(body) = body
            .as_str()
            .filter(|b| !baude_wire::py::strip(b).is_empty())
        else {
            return Err("an ask needs a body".into());
        };
        let title = if msg.get("title").is_some_and(|t| !t.is_null()) {
            &msg["title"]
        } else {
            &last_v["title"]
        };
        let mut pictures: Vec<Value> = last_v["pictures"].as_array().cloned().unwrap_or_default();
        if !msg["pictures"].is_null() {
            let Some(given) = msg["pictures"]
                .as_array()
                .filter(|p| p.len() <= PICTURES_MAX)
            else {
                return Err(format!("an ask has {PICTURES_MAX} pictures at most"));
            };
            let mut by_name = Map::new();
            for p in given {
                let got = self.picture_kept(p)?;
                by_name.insert(s(&got["name"]).to_owned(), got);
            }
            pictures = by_name.into_iter().map(|(_, v)| v).collect();
        }
        let names: Vec<&str> = pictures.iter().map(|p| s(&p["name"])).collect();
        let buttons = if msg["buttons"].is_null() {
            &last_v["buttons"]
        } else {
            &msg["buttons"]
        };
        let Some(buttons) = buttons.as_array().filter(|b| !b.is_empty()) else {
            return Err(say("inbox.no_buttons", &[]));
        };
        if buttons.len() > BUTTONS_MAX {
            return Err(format!("an ask has {BUTTONS_MAX} buttons at most"));
        }
        let mut clean = Vec::new();
        for b in buttons {
            let b = if b.is_string() {
                json!({"label": b})
            } else {
                b.clone()
            };
            let Some(label) = b["label"]
                .as_str()
                .filter(|l| !baude_wire::py::strip(l).is_empty())
            else {
                return Err("a button needs a label".into());
            };
            let label: String = baude_wire::py::split(label)
                .join(" ")
                .chars()
                .take(LABEL_MAX)
                .collect();
            let style = b["style"]
                .as_str()
                .filter(|st| STYLES.contains(st))
                .unwrap_or("secondary");
            let mut out = json!({"label": label, "style": style});
            if !b["picture"].is_null() {
                if !b["picture"].as_str().is_some_and(|p| names.contains(&p)) {
                    return Err(format!(
                        "{label}: no picture named {}",
                        baude_wire::py::py_str(&b["picture"])
                    ));
                }
                out["picture"] = b["picture"].clone();
            }
            clean.push(out);
        }
        let form = if msg["form"].is_null() {
            last_v["form"].clone()
        } else {
            msg["form"].clone()
        };
        let form = if form.is_null() { json!([]) } else { form };
        let Some(form) = form.as_array().filter(|f| f.len() <= forms::FIELDS_MAX) else {
            return Err(format!("a form has {} fields at most", forms::FIELDS_MAX));
        };
        let form: Vec<Value> = form.iter().map(forms::clean_field).collect::<Result<_>>()?;
        let n = if last.is_some() {
            last_v["n"].as_i64().unwrap_or(0) + 1
        } else {
            1
        };
        let title = title
            .as_str()
            .filter(|t| !baude_wire::py::strip(t).is_empty())
            .map_or(Value::Null, |t| {
                json!(
                    baude_wire::py::split(t)
                        .join(" ")
                        .chars()
                        .take(TITLE_MAX)
                        .collect::<String>()
                )
            });
        Ok(json!({"n": n, "at": now(), "by": by, "title": title,
                  "body": body.chars().take(BODY_MAX).collect::<String>(), "pictures": pictures,
                  "buttons": clean, "form": form}))
    }

    fn get(&self, aid: &str) -> Option<&Value> {
        self.asks.get(aid)
    }
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 100
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Every subscribed head that may read the asking chat told the ask as it is (inbox_changed); waits woken.
fn tell(server: &Server, aid: &str, removed: bool) {
    let Some(ask) = server.inbox.get(aid).cloned() else {
        return;
    };
    tell_ask(server, &ask, removed);
}

fn tell_ask(server: &Server, ask: &Value, removed: bool) {
    server.inbox.changed.notify_waiters();
    let session = server.sessions.get(s(&ask["session"]));
    for (&conn, c) in &server.connections {
        if !c.subscribed || !server.allowed(conn, "manage_read", session) {
            continue;
        }
        let writes = server.allowed(conn, "manage_write", session);
        let mut message = json!({"op": "inbox_changed", "ask": drafted(ask, writes)});
        if removed {
            message["removed"] = json!(true);
        }
        server.send(conn, message);
    }
}

fn listing(server: &Server, conn: u64) -> Vec<Value> {
    let mut asks: Vec<&Value> = server
        .inbox
        .asks
        .values()
        .filter(|a| matches!(s(&a["status"]), "waiting" | "stopped") || dismissed(a))
        .collect();
    asks.sort_by(|a, b| {
        a["at"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b["at"].as_f64().unwrap_or(0.0))
    });
    asks.into_iter()
        .filter_map(|a| {
            let session = server.sessions.get(s(&a["session"]));
            server
                .allowed(conn, "manage_read", session)
                .then(|| drafted(a, server.allowed(conn, "manage_write", session)))
        })
        .collect()
}

fn acting(server: &Server, conn: u64) -> Option<&str> {
    server
        .connections
        .get(&conn)
        .and_then(|c| c.acting.as_deref())
}

fn has_task(server: &Server, conn: u64) -> bool {
    server
        .connections
        .get(&conn)
        .is_some_and(|c| c.task.is_some())
}

/// A connection come through the mesh (Python's conn.origin), not a chat's own tools judged as its starter.
fn tunneled(server: &Server, conn: u64) -> bool {
    server
        .connections
        .get(&conn)
        .is_some_and(|c| c.origin.is_some() && c.acting.is_none())
}

fn mut_ask<'a>(server: &'a mut Server, aid: &str) -> &'a mut Value {
    server.inbox.asks.get_mut(aid).expect("an ask found")
}

fn set(ask: &mut Value, fields: Value) {
    for (k, v) in fields.as_object().into_iter().flatten() {
        ask[k] = v.clone();
    }
}

fn unset(ask: &mut Value, keys: &[&str]) {
    if let Some(o) = ask.as_object_mut() {
        for k in keys {
            o.shift_remove(*k);
        }
    }
}

/// The chat sid, as its own tools ask of it: Err if conn isn't its tools', may not write to it, or it's gone or
/// archived.
fn own(server: &Server, conn: u64, sid: Option<&str>) -> Result<String> {
    let session = sid.and_then(|sid| server.sessions.get(sid));
    match session {
        Some(session)
            if session.deleting.is_none()
                && acting(server, conn) == sid
                && !has_task(server, conn)
                && server.allowed(conn, "manage_write", Some(session)) =>
        {
            if truthy(&session.meta["archived"]) {
                return Err(say("inbox.chat_archived", &[]));
            }
            Ok(session.session_id().to_owned())
        }
        _ => Err(say("inbox.not_own", &[])),
    }
}

fn no_ask(msg: &Value) -> String {
    say(
        "inbox.no_ask",
        &[("ask", json!(baude_wire::py::py_str(&msg["ask"])))],
    )
}

/// The ask a chat's request names: Err if it isn't that chat's own, or conn isn't its tools'.
fn chat_ask(server: &Server, conn: u64, msg: &Value) -> Result<String> {
    let aid = text(&msg["ask"]).unwrap_or_default();
    let Some(ask) = server.inbox.get(aid) else {
        return Err(no_ask(msg));
    };
    if !is_chats(ask) || ask["session"] != msg["session"] {
        return Err(say("inbox.not_own", &[]));
    }
    let session = server.sessions.get(s(&ask["session"]));
    match session {
        Some(session)
            if acting(server, conn) == Some(session.session_id())
                && !has_task(server, conn)
                && server.allowed(conn, "manage_read", Some(session)) =>
        {
            Ok(aid.to_owned())
        }
        _ => Err(say("inbox.not_own", &[])),
    }
}

/// The ask msg names: Err if there's none, or conn may not manage the asking chat (or the Bot it's sent to).
fn find(server: &Server, conn: u64, msg: &Value, write: bool) -> Result<String> {
    let aid = text(&msg["ask"]).unwrap_or_default();
    let Some(ask) = server.inbox.get(aid) else {
        return Err(no_ask(msg));
    };
    let session = server.sessions.get(s(&ask["session"]));
    let sent = text(&ask["sent_to"]).and_then(|sid| server.sessions.get(sid));
    let rule = if write { "manage_write" } else { "manage_read" };
    let origin = server
        .connections
        .get(&conn)
        .and_then(|c| c.origin.as_ref())
        .map(|o| o.member.clone());
    let forwarded = truthy(&ask["sent_to"])
        && msg["as"] == ask["sent_to"]
        && truthy(&ask["_sent_to_host"])
        && origin.is_some_and(|o| ask["_sent_to_host"] == json!(o));
    if !server.allowed(conn, rule, session)
        && !sent.is_some_and(|b| acting(server, conn) == Some(b.session_id()))
        && !forwarded
    {
        return Err(no_ask(msg));
    }
    Ok(aid.to_owned())
}

/// The ask a script's request names, and its run's Bot: Err if the run isn't going with that token, or the ask isn't
/// its own.
fn run_ask(server: &Server, msg: &Value) -> Result<(String, String)> {
    let (sid, ..) =
        crate::tasks::run_of(server, msg).ok_or_else(|| say("host_errors.no_run", &[]))?;
    let aid = text(&msg["ask"]).unwrap_or_default();
    let Some(ask) = server.inbox.get(aid) else {
        return Err(say(
            "inbox.no_ask",
            &[("ask", json!(baude_wire::py::py_str(&msg["ask"])))],
        ));
    };
    if ask["run"] != msg["run"] {
        return Err(say("inbox.not_yours", &[]));
    }
    Ok((aid.to_owned(), sid))
}

/// A line in the asking run's log, for an ask of a task's run.
fn run_log(server: &Server, ask: &Value, kind: &str, said: &str, values: Value) {
    if let Some(rid) = text(&ask["run"]) {
        crate::tasks::run_log(server, s(&ask["session"]), rid, kind, said, values);
    }
}

/// A run ended: its asks still waiting, stopped; those it's done with (answered, withdrawn), let go of.
pub(crate) fn run_over(server: &mut Server, rid: &str) {
    let mut changed = Vec::new();
    let mut dropped = false;
    let ids: Vec<String> = server.inbox.asks.keys().cloned().collect();
    for aid in ids {
        let a = server.inbox.asks.get_mut(&aid).unwrap();
        if a["run"] != json!(rid) {
            continue;
        }
        if a["status"] == "waiting" {
            set(
                a,
                json!({"status": "stopped", "proposal": null, "sent_to": null, "sent_to_name": null}),
            );
            changed.push(aid);
        } else if matches!(s(&a["status"]), "answered" | "withdrawn") && !dismissed(a) {
            server.inbox.asks.shift_remove(&aid);
            dropped = true;
        }
    }
    if !changed.is_empty() || dropped {
        server.inbox.save();
    }
    for aid in changed {
        tell(server, &aid, false);
    }
}

/// A run's asks masked again as a secret of it is kept; the heads told.
pub(crate) fn masked(server: &mut Server, sid: &str, rid: &str) {
    let mine: Vec<String> = server
        .inbox
        .asks
        .iter()
        .filter(|(_, a)| a["run"] == json!(rid))
        .map(|(k, _)| k.clone())
        .collect();
    for aid in &mine {
        let versions: Vec<Value> = server.inbox.asks[aid]["versions"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|v| crate::tasks::mask_ask(server, sid, rid, v))
            .collect();
        server.inbox.asks.get_mut(aid).unwrap()["versions"] = json!(versions);
    }
    if !mine.is_empty() {
        server.inbox.save();
        for aid in &mine {
            tell(server, aid, false);
        }
    }
}

/// A task's script's ask: raised for its run's Bot.
fn run_raise(server: &mut Server, msg: &Value) -> Result<Value> {
    let (sid, task, name) =
        crate::tasks::run_of(server, msg).ok_or_else(|| say("host_errors.no_run", &[]))?;
    let rid = s(&msg["run"]).to_owned();
    let asked = crate::tasks::mask_ask(server, &sid, &rid, msg);
    let version = server.inbox.version(&asked, None, Value::Null)?;
    let bot = bot_name(server, &sid);
    let aid = new_ask_id();
    let ask = json!({"id": aid, "session": sid, "bot": bot, "task": task, "task_name": name, "run": rid,
                     "at": version["at"], "status": "waiting", "versions": [version], "proposal": null,
                     "sent_to": null, "sent_to_name": null, "answer": null});
    server.inbox.asks.insert(aid.clone(), ask);
    server.inbox.save();
    crate::tasks::run_log(server, &sid, &rid, "ask", &title_of(&version), Value::Null);
    tell(server, &aid, false);
    Ok(json!({"ask": aid, "version": 1}))
}

/// inbox_wait of a task's script: the ask as it is once it isn't waiting, or timeout's up (its run waiting for input
/// meanwhile, its clock stopped), or its run's stopped.
fn run_wait(host: &Host, server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    let (aid, _sid) = match run_ask(server, msg) {
        Ok(got) => got,
        Err(issue) => return Some(error(msg, issue)),
    };
    let rid = s(&msg["run"]).to_owned();
    let timeout = msg["timeout"].as_f64().map(|t| t.max(0.0));
    let end = timeout.map(|t| tokio::time::Instant::now() + Duration::from_secs_f64(t));
    let waits = server
        .inbox
        .get(&aid)
        .is_some_and(|a| a["status"] == "waiting")
        && timeout.is_none_or(|t| t > 0.0);
    if waits {
        crate::tasks::run_waiting(server, &rid, true);
    }
    let changed = server.inbox.changed.clone();
    let (host, msg) = (host.clone(), msg.clone());
    tokio::spawn(async move {
        loop {
            let notified = changed.notified();
            {
                let server = host.lock().unwrap();
                let waiting = server
                    .inbox
                    .get(&aid)
                    .is_some_and(|a| asker_sees(a).0 == "waiting");
                if !waiting
                    || crate::tasks::run_stopping(&server, &rid)
                    || end.is_some_and(|e| tokio::time::Instant::now() >= e)
                {
                    break;
                }
            }
            let until =
                end.unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_millis(500));
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep(Duration::from_millis(500)) => {}
                () = tokio::time::sleep_until(until) => {}
            }
        }
        let mut server = host.lock().unwrap();
        let (status, answer) = server
            .inbox
            .get(&aid)
            .map_or((json!("stopped"), Value::Null), asker_sees);
        if waits {
            crate::tasks::run_waiting(&mut server, &rid, false);
        }
        let answer = reply(
            &msg,
            "inbox_answered",
            json!({"ask": aid, "status": status, "answer": answer}),
        );
        server.send(conn, answer);
    });
    None
}

fn raise(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    if !msg["run"].is_null() {
        return run_raise(server, msg);
    }
    let version = server.inbox.version(msg, None, Value::Null)?;
    let sid = own(server, conn, text(&msg["session"]))?;
    let (bot, chat) = (bot_name(server, &sid), chat_of(server, &sid));
    let aid = new_ask_id();
    let ask = json!({"id": aid, "session": sid, "bot": bot, "chat": chat, "task": null, "task_name": null,
                     "run": null, "at": version["at"], "status": "waiting", "versions": [version],
                     "proposal": null, "sent_to": null, "sent_to_name": null, "answer": null});
    server.inbox.asks.insert(aid.clone(), ask);
    server.inbox.save();
    tell(server, &aid, false);
    Ok(json!({"ask": aid, "version": 1}))
}

fn withdraw(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = if msg["run"].is_null() {
        chat_ask(server, conn, msg)?
    } else {
        run_ask(server, msg)?.0
    };
    let ask = mut_ask(server, &aid);
    if ask["status"] == "waiting" {
        set(
            ask,
            json!({"status": "withdrawn", "proposal": null, "_done": now()}),
        );
    }
    server.inbox.save();
    tell(server, &aid, false);
    Ok(json!({"ask": aid}))
}

fn picked(ask: &Value, msg: &Value) -> Result<(Value, usize, Map<String, Value>)> {
    let v = last(ask).clone();
    if !msg["version"].is_null() && msg["version"] != version_n(ask) {
        return Err(say("inbox.changed", &[]));
    }
    let buttons = v["buttons"].as_array().map_or(0, Vec::len);
    let Some(n) = msg["button"]
        .as_i64()
        .filter(|_| !msg["button"].is_boolean())
        .filter(|n| (0..buttons as i64).contains(n))
    else {
        return Err(say(
            "inbox.no_button",
            &[("n", json!(baude_wire::py::py_str(&msg["button"])))],
        ));
    };
    let mut values = Map::new();
    if let Some(form) = v["form"].as_array().filter(|f| !f.is_empty()) {
        let mut given = Map::new();
        for f in form {
            if let Some(d) = f.get("default") {
                given.insert(s(&f["name"]).to_owned(), d.clone());
            }
        }
        for (k, val) in msg["values"].as_object().into_iter().flatten() {
            given.insert(k.clone(), val.clone());
        }
        values = forms::answered(&Value::Object(given), form)?;
    }
    Ok((v, n as usize, values))
}

fn answer_question(
    server: &mut Server,
    sid: &str,
    rid: &str,
    answers: Option<Value>,
    said: Option<&str>,
) -> Result<()> {
    let Some(session) = server.sessions.get_mut(sid) else {
        return Err(say("inbox.not_waiting", &[]));
    };
    let Some(held) = session.asks.get(rid).cloned() else {
        return Err(say("inbox.not_waiting", &[]));
    };
    let Some(process) = session.process.as_ref() else {
        return Err(say("inbox.not_waiting", &[]));
    };
    let inp = held["request"]["input"].clone();
    let decision = if let Some(answers) = answers {
        let mut updated = if inp.is_object() { inp } else { json!({}) };
        updated["answers"] = answers;
        json!({"behavior": "allow", "updatedInput": updated})
    } else if let Some(said) = said.filter(|t| !t.is_empty()) {
        json!({"behavior": "deny", "message": format!("The user didn't pick from your questions; they wrote instead:\n\n{said}")})
    } else {
        json!({"behavior": "deny", "message": "The user chose not to answer. Carry on without their answers, or ask in your reply."})
    };
    process.send(json!({"type": "control_response",
                        "response": {"subtype": "success", "request_id": rid, "response": decision}}));
    session.asks.remove(rid);
    session.ask_due.remove(rid);
    server.dirty = true;
    Ok(())
}

fn answer_by_question(server: &mut Server, aid: &str, msg: &Value) -> Result<Value> {
    let ask = server.inbox.get(aid).cloned().unwrap();
    if ask["status"] != "waiting" {
        return Err(say("inbox.not_waiting", &[]));
    }
    let (v, n, values) = picked(&ask, msg)?;
    let answers = question_answers(&ask["_question_input"], &v, n, &values);
    answer_question(
        server,
        s(&ask["session"]),
        s(&ask["question"]),
        answers,
        None,
    )?;
    let at = now();
    let a = mut_ask(server, aid);
    a["answer"] = json!({"button": n, "label": v["buttons"][n]["label"], "values": values, "by": null, "at": at});
    set(
        a,
        json!({"status": "answered", "proposal": null, "sent_to": null, "sent_to_name": null, "_done": at}),
    );
    server.inbox.save();
    tell(server, aid, false);
    Ok(json!({"ask": aid}))
}

fn press(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    if truthy(&ask["question"]) {
        return answer_by_question(server, &aid, msg);
    }
    let mut by = Value::Null;
    if !msg["as"].is_null() {
        let acts = acting(server, conn);
        if (msg["as"] != ask["session"] && msg["as"] != ask["sent_to"])
            || acts.is_some_and(|a| json!(a) != msg["as"])
        {
            return Err(say("inbox.no_ask", &[("ask", ask["id"].clone())]));
        }
        let name = bot_name(server, s(&msg["as"]));
        by = if truthy(&name) {
            name
        } else if msg["as"] == ask["sent_to"] && truthy(&ask["sent_to_name"]) {
            ask["sent_to_name"].clone()
        } else {
            json!("Bot")
        };
    }
    if ask["status"] != "waiting" {
        return Err(say("inbox.not_waiting", &[]));
    }
    let (v, n, values) = picked(&ask, msg)?;
    let mut done = false;
    {
        let a = mut_ask(server, &aid);
        if !by.is_null() && msg["as"] != a["sent_to"] {
            a["proposal"] = json!({"model": by, "name": by, "status": "ready", "button": n, "values": values,
                                   "text": null});
        } else {
            let at = now();
            a["answer"] = json!({"button": n, "label": v["buttons"][n]["label"], "values": values, "by": by, "at": at});
            set(
                a,
                json!({"status": "answered", "proposal": null, "sent_to": null, "sent_to_name": null}),
            );
            if is_chats(a) {
                set(a, json!({"_tell": true, "_done": at}));
            }
            done = true;
        }
    }
    server.inbox.save();
    if done && is_chats(&ask) {
        server.inbox.woken = true;
    }
    if done {
        let label = s(&v["buttons"][n]["label"]).to_owned();
        let said = if values.is_empty() {
            label
        } else {
            format!("{label} {}", baude_wire::py::dumps(&json!(values)))
        };
        let values = if values.is_empty() {
            Value::Null
        } else {
            json!(values)
        };
        run_log(server, &ask, "answer", &said, values);
    }
    tell(server, &aid, false);
    Ok(json!({"ask": aid}))
}

fn revise(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let scripts = !msg["run"].is_null();
    let masked_msg;
    let (aid, by, msg) = if scripts {
        let (aid, sid) = run_ask(server, msg)?;
        masked_msg = crate::tasks::mask_ask(server, &sid, s(&msg["run"]), msg);
        (aid, Value::Null, &masked_msg)
    } else {
        if server
            .inbox
            .get(text(&msg["ask"]).unwrap_or_default())
            .is_some_and(|a| truthy(&a["question"]))
        {
            return Err("a chat's questions are its model's call's: they aren't revised".into());
        }
        let aid = find(server, conn, msg, true)?;
        let by = bot_name(server, s(&server.inbox.get(&aid).unwrap()["session"]));
        (aid, by, msg)
    };
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let own = scripts
        || is_chats(&ask)
            && acting(server, conn) == Some(s(&ask["session"]))
            && !has_task(server, conn);
    let reopens = own && ask["status"] == "answered";
    let before = if reopens && truthy(&ask["_tell"]) {
        ask["answer"].clone()
    } else {
        Value::Null
    };
    if ask["status"] != "waiting" && !reopens {
        return Err(say("inbox.not_waiting", &[]));
    }
    let version = server.inbox.version(msg, Some(last(&ask)), by)?;
    let a = mut_ask(server, &aid);
    let versions = a["versions"].as_array_mut().unwrap();
    versions.push(version);
    if versions.len() > VERSIONS_MAX {
        let first = versions[0].clone();
        let keep = versions.split_off(versions.len() - (VERSIONS_MAX - 1));
        *versions = std::iter::once(first).chain(keep).collect();
    }
    let n = versions.len();
    set(
        a,
        json!({"status": "waiting", "answer": null, "proposal": null}),
    );
    unset(a, &["_tell"]);
    server.inbox.save();
    tell(server, &aid, false);
    let mut out = json!({"ask": aid, "version": n});
    if truthy(&before) {
        out["answered"] = before;
    }
    Ok(out)
}

fn thread_reply(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let reply_text = msg["text"].as_str().unwrap_or_default();
    if baude_wire::py::strip(reply_text).is_empty() {
        return Err("nothing to reply".into());
    }
    if truthy(&ask["question"])
        || !is_chats(&ask)
        || acting(server, conn) != Some(s(&ask["session"]))
        || has_task(server, conn)
    {
        return Err(say("inbox.reply_not_yours", &[]));
    }
    let by = server.sessions.get(s(&ask["session"])).map(|session| {
        text(&session.meta["bot"]["name"])
            .map(|n| json!(n))
            .unwrap_or_else(|| session.listing(&server.dir)["title"].clone())
    });
    let comments = ask["comments"].as_array().cloned().unwrap_or_default();
    if !matches!(s(&ask["status"]), "waiting" | "answered")
        || !comments.iter().any(|c| !truthy(&c["by"]))
    {
        return Err(say("inbox.reply_nothing_written", &[]));
    }
    if comments.iter().any(|c| truthy(&c["pending"]))
        || ask["status"] == "answered" && ask["answer"]["button"].as_i64().unwrap_or(-1) != -1
    {
        return Err(say("inbox.reply_answered_since", &[]));
    }
    let by = by.filter(truthy).unwrap_or_else(|| json!("?"));
    let a = mut_ask(server, &aid);
    a["comments"].as_array_mut().unwrap().push(json!({
        "id": uuid::Uuid::new_v4().to_string(), "text": reply_text.chars().take(REPLY_MAX).collect::<String>(),
        "at": now(), "pending": false, "by": by}));
    set(
        a,
        json!({"status": "waiting", "answer": null, "proposal": null}),
    );
    unset(a, &["_tell", "_comment", "replied"]);
    server.inbox.save();
    tell(server, &aid, false);
    Ok(json!({"ask": aid}))
}

fn remove(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    if server.inbox.get(&aid).unwrap()["status"] != "stopped" {
        return Err(say("inbox.not_stopped", &[]));
    }
    let ask = server.inbox.asks.shift_remove(&aid).unwrap();
    server.inbox.save();
    tell_ask(server, &ask, true);
    Ok(json!({"ask": aid}))
}

fn attachment(server: &mut Server, block: &Value) -> Result<Value> {
    let src = &block["source"];
    let kind = s(&block["type"]);
    let only = || "only images and PDFs can be attached here".to_owned();
    if !matches!(kind, "image" | "document") || !src.is_object() || src["type"] != "base64" {
        return Err(only());
    }
    let mime = s(&src["media_type"]);
    if kind == "image" && !mime.starts_with("image/")
        || kind == "document" && mime != "application/pdf"
    {
        return Err(only());
    }
    let name = if truthy(&block["title"]) {
        block["title"].clone()
    } else {
        json!(kind)
    };
    let too_big = || {
        say(
            "inbox.too_big",
            &[("name", name.clone()), ("max", json!(ATTACHMENT_MAX))],
        )
    };
    let Some(data) = src["data"].as_str() else {
        return Err(too_big());
    };
    if data.len() > ATTACHMENT_MAX * 4 / 3 + 4 {
        return Err(too_big());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "an attachment that isn't base64".to_owned())?;
    if bytes.len() > ATTACHMENT_MAX {
        return Err(too_big());
    }
    let sha = server.inbox.keep(&bytes)?;
    Ok(
        json!({"kind": kind, "media_type": mime, "name": text(&block["title"]).unwrap_or_default(),
              "sha": sha, "size": bytes.len()}),
    )
}

fn say_op(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let written = msg["text"].as_str().unwrap_or_default();
    if truthy(&ask["question"]) {
        if baude_wire::py::strip(written).is_empty() {
            return Err("nothing to send".into());
        }
        if ask["status"] != "waiting" {
            return Err(say("inbox.not_waiting", &[]));
        }
        let cut: String = written.chars().take(TEXT_MAX).collect();
        answer_question(
            server,
            s(&ask["session"]),
            s(&ask["question"]),
            None,
            Some(&cut),
        )?;
        let at = now();
        let a = mut_ask(server, &aid);
        a["answer"] =
            json!({"button": -1, "label": "", "values": {}, "text": cut, "by": null, "at": at});
        set(
            a,
            json!({"status": "answered", "proposal": null, "sent_to": null, "sent_to_name": null, "_done": at}),
        );
        server.inbox.save();
        tell(server, &aid, false);
        return Ok(json!({"ask": aid}));
    }
    let blocks: Vec<Value> = msg["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .take(ATTACHMENTS_MOST)
        .cloned()
        .collect();
    if blocks.iter().any(|b| b["type"] == "document")
        && server
            .sessions
            .get(s(&ask["session"]))
            .is_some_and(|asking| crate::sessions::program(&asking.meta["model"]) != "claude")
    {
        return Err("this chat's model takes images, not PDFs".into());
    }
    let kept: Vec<Value> = blocks
        .iter()
        .map(|b| attachment(server, b))
        .collect::<Result<_>>()?;
    if baude_wire::py::strip(written).is_empty() && kept.is_empty() {
        return Err("nothing to send".into());
    }
    let n = last(&ask).get("n").cloned().unwrap_or(Value::Null);
    let busy = match server.sessions.get(s(&ask["session"])) {
        Some(session) if session.deleting.is_none() => {
            if is_chats(&ask) && truthy(&session.meta["archived"]) {
                return Err(say("inbox.chat_archived", &[]));
            }
            session.busy
        }
        _ => return Err(say("host_errors.no_task", &[])),
    };
    if !matches!(s(&ask["status"]), "waiting" | "answered") {
        return Err(say("inbox.not_waiting", &[]));
    }
    let at = now();
    let cid = uuid::Uuid::new_v4().to_string();
    let a = mut_ask(server, &aid);
    if !a["comments"].is_array() {
        a["comments"] = json!([]);
    }
    let mut comment = json!({"id": cid, "text": written.chars().take(TEXT_MAX).collect::<String>(), "at": at,
                             "pending": true});
    if !kept.is_empty() {
        comment["attachments"] = json!(kept);
    }
    a["comments"].as_array_mut().unwrap().push(comment);
    let combined: String = a["comments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| truthy(&c["pending"]) && truthy(&c["text"]))
        .map(|c| s(&c["text"]).to_owned())
        .collect::<Vec<_>>()
        .join("\n\n")
        .chars()
        .take(TEXT_MAX)
        .collect();
    a["replied"] = n;
    a["answer"] =
        json!({"button": -1, "label": "", "values": {}, "text": combined, "by": null, "at": at});
    set(
        a,
        json!({"status": "answered", "proposal": null, "sent_to": null, "sent_to_name": null, "_done": at,
                  "_tell": true, "_comment": cid}),
    );
    let said: String = written.chars().take(200).collect();
    run_log(server, &ask, "answer", &said, Value::Null);
    server.inbox.save();
    tell(server, &aid, false);
    server.inbox.woken = true;
    let _ = busy; // (delivered once it's idle: the watch, woken)
    Ok(json!({"ask": aid}))
}

fn dismiss(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let at = now();
    let mut hush = truthy(&msg["quiet"]);
    if truthy(&ask["question"]) {
        if ask["status"] != "waiting" {
            return Err(say("inbox.not_waiting", &[]));
        }
        answer_question(server, s(&ask["session"]), s(&ask["question"]), None, None)?;
        hush = true;
    }
    if server.inbox.get(&aid).unwrap()["status"] != "waiting" {
        return Err(say("inbox.not_waiting", &[]));
    }
    let a = mut_ask(server, &aid);
    let mut answer =
        json!({"button": -2, "label": "", "values": {}, "dismissed": true, "by": null, "at": at});
    if hush {
        answer["quiet"] = json!(true);
    }
    a["answer"] = answer;
    set(
        a,
        json!({"status": "answered", "proposal": null, "sent_to": null, "sent_to_name": null, "_done": at,
                  "_tell": !hush}),
    );
    if hush {
        unset(a, &["_tell"]);
    }
    run_log(
        server,
        &ask,
        "answer",
        if hush {
            "dismissed quietly"
        } else {
            "dismissed"
        },
        Value::Null,
    );
    server.inbox.save();
    tell(server, &aid, false);
    server.inbox.woken = true;
    Ok(json!({"ask": aid}))
}

fn send_now(server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let pending: Vec<&Value> = ask["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| truthy(&c["pending"]))
        .collect();
    if pending.is_empty()
        || (!msg["comment"].is_null() && !pending.iter().any(|c| c["id"] == msg["comment"]))
    {
        return Err("no pending comment".into());
    }
    if ask["status"] != "answered" || !ask["answer"].is_object() {
        return Err("the ask isn't answered: it was revised since".into());
    }
    mut_ask(server, &aid)["_tell"] = json!(true);
    let sent = deliver_one(server, &aid, true)?;
    server.inbox.save();
    if sent {
        tell(server, &aid, false);
    } else {
        server.inbox.woken = true;
    }
    Ok(json!({"ask": aid}))
}

fn sent_text(server: &Server, ask: &Value, note: &Value, host: bool) -> String {
    let mut head = if is_chats(ask) {
        say(
            "inbox.chat_sent",
            &[
                ("chat", json!(text(&ask["chat"]).unwrap_or_default())),
                ("ask", ask["id"].clone()),
            ],
        )
    } else {
        say(
            "inbox.bot_sent",
            &[
                ("task", ask["task_name"].clone()),
                ("ask", ask["id"].clone()),
                ("bot", json!(text(&ask["bot"]).unwrap_or("Bot"))),
            ],
        )
    };
    if host {
        head += " ";
        head += &say(
            "inbox.sent_host",
            &[("host", json!(server.name())), ("id", json!(server.id()))],
        );
    }
    let mut parts = Vec::new();
    if let Some(note) = note
        .as_str()
        .map(baude_wire::py::strip)
        .filter(|n| !n.is_empty())
    {
        parts.push(say("inbox.forward_note", &[("note", json!(note))]));
    }
    parts.push(head);
    parts.push(said(ask, None));
    parts.join("\n\n")
}

fn route(host: &Host, server: &mut Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, true)?;
    if server.inbox.get(&aid).unwrap()["status"] != "waiting" {
        return Err(say("inbox.not_waiting", &[]));
    }
    if truthy(&msg["bot"]) && truthy(&msg["bot_host"]) && msg["bot_host"] != json!(server.id()) {
        let a = mut_ask(server, &aid);
        let name = if truthy(&msg["bot_name"]) {
            msg["bot_name"].clone()
        } else {
            json!("Bot")
        };
        set(
            a,
            json!({"sent_to": msg["bot"], "sent_to_name": name, "_sent_to_host": msg["bot_host"]}),
        );
        server.inbox.save();
        tell(server, &aid, false);
        let ask = server.inbox.get(&aid).cloned().unwrap();
        return Ok(json!({"ask": aid, "deliver": sent_text(server, &ask, &msg["note"], true)}));
    }
    if truthy(&msg["bot"]) {
        return to_bot(server, conn, &aid, s(&msg["bot"]), &msg["note"]);
    }
    if truthy(&msg["model"]) {
        return to_model(host, server, &aid, &msg["model"], &msg["effort"]);
    }
    mut_ask(server, &aid)["proposal"] = Value::Null;
    server.inbox.save();
    tell(server, &aid, false);
    Ok(json!({"ask": aid}))
}

fn to_bot(server: &mut Server, conn: u64, aid: &str, sid: &str, note: &Value) -> Result<Value> {
    let ask = server.inbox.get(aid).cloned().unwrap();
    let name = match server.sessions.get(sid) {
        Some(b)
            if b.deleting.is_none()
                && truthy(&b.meta["bot"])
                && server.allowed(conn, "manage_write", Some(b)) =>
        {
            text(&b.meta["bot"]["name"]).unwrap_or("Bot").to_owned()
        }
        _ => return Err(format!("no Bot {sid} here")),
    };
    let message = sent_text(server, &ask, note, false);
    let sender = if is_chats(&ask) {
        json!({"kind": if truthy(&ask["bot"]) { "bot" } else { "chat" }, "name": text(&ask["chat"]).unwrap_or_default(),
               "host": server.id(), "host_name": server.name(), "session": ask["session"]})
    } else {
        json!({"kind": "host", "name": say("tasks.sender", &[("name", ask["task_name"].clone())]),
               "host": server.id(), "host_name": server.name(), "session": ask["session"],
               "task": ask["task"], "run": ask["run"]})
    };
    crate::sessions::take_input(
        server,
        sid,
        json!({"type": "user", "uuid": uuid::Uuid::new_v4().to_string(), "message": {"role": "user", "content": message}}),
        sender,
    )?;
    let a = mut_ask(server, aid);
    set(a, json!({"sent_to": sid, "sent_to_name": name}));
    server.inbox.save();
    tell(server, aid, false);
    Ok(json!({"ask": aid}))
}

fn to_model(
    host: &Host,
    server: &mut Server,
    aid: &str,
    model: &Value,
    effort: &Value,
) -> Result<Value> {
    if !crate::sessions::can_run(server, model) {
        return Err(say(
            "host_errors.cant_run",
            &[("host", json!(server.name())), ("model", model.clone())],
        ));
    }
    let name = server
        .models
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["value"] == *model)
        .and_then(|m| m.get("displayName").cloned())
        .unwrap_or_else(|| model.clone());
    mut_ask(server, aid)["proposal"] = json!({"model": model, "name": name, "status": "answering", "button": null,
                                              "values": null, "text": null});
    server.inbox.save();
    tell(server, aid, false);
    let ask = server.inbox.get(aid).cloned().unwrap();
    let prompt = format!("{}\n\n{}", say("inbox.model_prompt", &[]), said(&ask, None));
    let key = uuid::Uuid::new_v4().simple().to_string();
    server.inbox.proposing.insert(key.clone(), aid.to_owned());
    let title: String = title_of(last(&ask)).chars().take(60).collect();
    let start = json!({"op": "start", "prompt": prompt, "model": model, "effort": effort, "ephemeral": true,
                       "mode": "default", "ask_timeout": 1, "ask_default": "deny", "start_key": key, "title": title});
    let host = host.clone();
    let owned = aid.to_owned();
    tokio::spawn(async move {
        let mut server = host.lock().unwrap();
        let answer = crate::sessions::start_from_host(&mut server, &start);
        if let Err(issue) = answer {
            server.inbox.proposing.remove(&key);
            proposed(&mut server, &owned, None, Some(issue));
        }
    });
    Ok(json!({"ask": aid}))
}

/// A model's answer to the ask aid (what it said), or why it failed: its proposal.
fn proposed(server: &mut Server, aid: &str, said_text: Option<&str>, failed: Option<String>) {
    let Some(ask) = server.inbox.get(aid).cloned() else {
        return;
    };
    if ask["proposal"].is_null()
        || ask["proposal"]["status"] != "answering"
        || ask["status"] != "waiting"
    {
        return;
    }
    let v = last(&ask).clone();
    let said_text = said_text.unwrap_or_default();
    let got = if failed.is_none() {
        match (said_text.find('{'), said_text.rfind('}')) {
            (Some(a), Some(b)) if a < b => serde_json::from_str::<Value>(&said_text[a..=b]).ok(),
            _ => None,
        }
    } else {
        None
    };
    let buttons = v["buttons"].as_array().cloned().unwrap_or_default();
    let mut button = got.as_ref().map_or(Value::Null, |g| g["button"].clone());
    if let Some(label) = button.as_str() {
        button = buttons
            .iter()
            .position(|b| b["label"] == label)
            .map_or(Value::Null, |i| json!(i));
    }
    let p = &mut mut_ask(server, aid)["proposal"];
    match button
        .as_i64()
        .filter(|_| !button.is_boolean())
        .filter(|b| (0..buttons.len() as i64).contains(b))
    {
        None => {
            let fallback = baude_wire::py::strip(said_text)
                .chars()
                .take(500)
                .collect::<String>();
            let why = failed.unwrap_or(if fallback.is_empty() {
                "no answer".into()
            } else {
                fallback
            });
            set(p, json!({"status": "failed", "text": why}));
        }
        Some(b) => {
            let got = got.unwrap_or(Value::Null);
            let form: Vec<Value> = v["form"].as_array().cloned().unwrap_or_default();
            let values = if form.is_empty() {
                Map::new()
            } else {
                forms::answered(&got["values"], &form).unwrap_or_else(|_| {
                    let mut fit = Map::new();
                    for f in &form {
                        let name = s(&f["name"]);
                        if let Some(given) = got["values"].get(name)
                            && let Ok(mut one) =
                                forms::answered(&json!({name: given}), std::slice::from_ref(f))
                            && let Some(val) = one.remove(name)
                        {
                            fit.insert(name.to_owned(), val);
                        }
                    }
                    fit
                })
            };
            let why = got["why"]
                .as_str()
                .map(baude_wire::py::strip)
                .unwrap_or_default();
            let why: String = why.chars().take(1000).collect();
            set(
                p,
                json!({"status": "ready", "button": b, "values": values,
                          "text": if why.is_empty() { Value::Null } else { json!(why) }}),
            );
        }
    }
    server.inbox.save();
    tell(server, aid, false);
}

/// Deliver one answered ask's reply to its asking chat; force (Send to model now): at once, or Err for a refusal.
fn deliver_one(server: &mut Server, aid: &str, force: bool) -> Result<bool> {
    let ask = server.inbox.get(aid).cloned().unwrap();
    let sid = s(&ask["session"]).to_owned();
    let (exists, deleting, archived, busy, model) = match server.sessions.get(&sid) {
        Some(session) => (
            true,
            session.deleting.is_some(),
            truthy(&session.meta["archived"]),
            session.busy,
            session.meta["model"].clone(),
        ),
        None => (false, false, false, false, Value::Null),
    };
    if exists && !deleting && archived {
        chat_gone(server, &sid, false);
        return if force {
            Err(say("inbox.chat_archived", &[]))
        } else {
            Ok(false)
        };
    }
    if !exists || deleting {
        if force {
            return Err(say("host_errors.no_task", &[]));
        }
        let a = mut_ask(server, aid);
        let had = a
            .as_object_mut()
            .unwrap()
            .shift_remove("_tell")
            .is_some_and(|t| truthy(&t));
        return Ok(had);
    }
    if busy {
        if !force {
            return Ok(false);
        }
        if !crate::sessions::steers(&model) {
            mut_ask(server, aid)["_urgent"] = json!(true);
            if let Some(process) = server.sessions.get(&sid).and_then(|s| s.process.as_ref()) {
                process.send(json!({"type": "control_request", "request_id": format!("inbox_{}", uuid::Uuid::new_v4()),
                                    "request": {"subtype": "interrupt"}}));
            }
            return Ok(false);
        }
    }
    if !ask["answer"].is_object() {
        unset(mut_ask(server, aid), &["_tell", "_urgent"]);
        return Ok(false);
    }
    let mut ask = ask;
    let pending: Vec<String> = ask["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| truthy(&c["pending"]) && truthy(&c["text"]))
        .map(|c| s(&c["text"]).to_owned())
        .collect();
    if !pending.is_empty() && ask["answer"]["button"] == -1 {
        let joined: String = pending.join("\n\n").chars().take(TEXT_MAX).collect();
        ask["answer"]["text"] = json!(joined.clone());
        mut_ask(server, aid)["answer"]["text"] = json!(joined);
    }
    let seed = format!(
        "{} {} {}",
        s(&ask["id"]),
        baude_wire::py::py_str(&ask["answer"]["at"]),
        text(&ask["_comment"]).unwrap_or_default()
    );
    let said_id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, seed.as_bytes()).to_string();
    let whole = !is_chats(&ask)
        && truthy(&ask["answer"]["text"])
        && ask.get("_said_version") != last(&ask).get("n");
    let words = answer_said(&ask, whole);
    let sent: Vec<Value> = ask["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| truthy(&c["pending"]))
        .flat_map(|c| c["attachments"].as_array().cloned().unwrap_or_default())
        .collect();
    let content = if sent.is_empty() {
        json!(words)
    } else {
        let mut blocks = vec![json!({"type": "text", "text": words})];
        blocks.extend(sent.iter().filter_map(|k| block(&server.inbox.folder, k)));
        json!(blocks)
    };
    let sender = json!({"kind": "host", "name": say("inbox.title", &[]), "host": server.id(),
                        "host_name": server.name(), "session": sid});
    let given =
        json!({"type": "user", "uuid": said_id, "message": {"role": "user", "content": content}});
    if let Err(issue) = crate::sessions::take_input(server, &sid, given, sender) {
        if force {
            return Err(issue);
        }
        if server.inbox.untold.get(aid) != Some(&issue) {
            eprintln!("telling {sid} its ask {aid} was answered: {issue}");
            server.inbox.untold.insert(aid.to_owned(), issue);
        }
        return Ok(false);
    }
    server.inbox.untold.remove(aid);
    let n = last(&ask).get("n").cloned();
    let a = mut_ask(server, aid);
    unset(a, &["_tell", "_urgent", "_comment"]);
    if whole {
        a["_said_version"] = n.unwrap_or(Value::Null);
    }
    for c in a
        .get_mut("comments")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        c["pending"] = json!(false);
    }
    Ok(true)
}

/// A kept attachment as its agent's sent it, None if its bytes are gone.
fn block(folder: &Path, kept: &Value) -> Option<Value> {
    let data = fs::read(folder.join("pictures").join(s(&kept["sha"]))).ok()?;
    let src = json!({"type": "base64", "media_type": s(&kept["media_type"]),
                     "data": base64::engine::general_purpose::STANDARD.encode(data)});
    let mut out = json!({"type": kept["kind"], "source": src});
    if kept["kind"] == "document" && truthy(&kept["name"]) {
        out["title"] = kept["name"].clone();
    }
    Some(out)
}

/// Whether any ask's answer waits to be told its chat.
pub(crate) fn due(server: &Server) -> bool {
    server.inbox.asks.values().any(|a| truthy(&a["_tell"]))
}

/// Each chat's asks answered and not yet told it, sent it once it's idle (the watch's, as Python's tasks.due).
pub(crate) fn deliver(server: &mut Server) {
    server.inbox.woken = false;
    let mut due: Vec<(bool, f64, String)> = server
        .inbox
        .asks
        .values()
        .filter(|a| truthy(&a["_tell"]) && !server.inbox.waiters.contains_key(s(&a["id"])))
        .map(|a| {
            (
                !truthy(&a["_urgent"]),
                a["answer"]["at"].as_f64().unwrap_or(0.0),
                s(&a["id"]).to_owned(),
            )
        })
        .collect();
    due.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut changed = Vec::new();
    for (_, _, aid) in due {
        if server.inbox.get(&aid).is_some() && deliver_one(server, &aid, false).unwrap_or(false) {
            changed.push(aid);
        }
    }
    if !changed.is_empty() {
        server.inbox.save();
        for aid in changed {
            tell(server, &aid, false);
        }
    }
}

/// A chat archived or deleted: its asks still waiting, stopped; those it's done with let go of.
pub(crate) fn chat_gone(server: &mut Server, sid: &str, deleted: bool) {
    let mut changed = Vec::new();
    let mut dropped = Vec::new();
    let ids: Vec<String> = server.inbox.asks.keys().cloned().collect();
    for aid in ids {
        let a = server.inbox.asks.get_mut(&aid).unwrap();
        if a["session"] != sid || !is_chats(a) {
            continue;
        }
        let status = s(&a["status"]).to_owned();
        if status == "waiting" || status == "answered" && truthy(&a["_tell"]) {
            unset(a, &["_tell"]);
            set(
                a,
                json!({"status": "stopped", "proposal": null, "sent_to": null, "sent_to_name": null}),
            );
            changed.push(aid);
        } else if matches!(status.as_str(), "answered" | "withdrawn")
            && (deleted || baude_wire::py::strip(s(&a["_draft"]["text"])).is_empty())
        {
            dropped.push(server.inbox.asks.shift_remove(&aid).unwrap());
        }
    }
    if !changed.is_empty() || !dropped.is_empty() {
        server.inbox.save();
    }
    for aid in changed {
        tell(server, &aid, false);
    }
    for ask in dropped {
        tell_ask(server, &ask, true);
    }
}

/// A chat's model asked the person questions (its AskUserQuestion call, waiting as permission request rid): an ask of
/// the chat's for them. The session is the caller's, out of the map as it's handled.
pub(crate) fn question(
    server: &mut Server,
    session: &crate::state::Session,
    rid: &str,
    inp: &Value,
) {
    let Some(msg) = question_version(inp) else {
        return;
    };
    let version = match server.inbox.version(&msg, None, Value::Null) {
        Ok(v) => v,
        Err(issue) => {
            eprintln!(
                "{}: its questions not put in the Inbox: {issue}",
                session.session_id()
            );
            return;
        }
    };
    let bot = text(&session.meta["bot"]["name"]).map_or(Value::Null, |n| json!(n));
    let chat = if bot.is_null() {
        let title = session.listing(&server.dir)["title"].clone();
        if truthy(&title) { title } else { Value::Null }
    } else {
        bot.clone()
    };
    let aid = new_ask_id();
    let ask = json!({"id": aid, "session": session.session_id(), "bot": bot, "chat": chat, "task": null,
                     "task_name": null, "run": null, "at": version["at"], "status": "waiting", "versions": [version],
                     "proposal": null, "sent_to": null, "sent_to_name": null, "answer": null, "question": rid,
                     "_question_input": inp});
    server.inbox.asks.insert(aid.clone(), ask.clone());
    server.inbox.save();
    tell_ask(server, &ask, false);
}

/// A chat's questions answered in the chat, or gone unanswered: its ask so too.
pub(crate) fn question_closed(server: &mut Server, sid: &str, rid: &str, answered: bool) {
    let Some(aid) = server
        .inbox
        .asks
        .values()
        .find(|a| a["question"] == rid && a["session"] == sid && a["status"] == "waiting")
        .map(|a| s(&a["id"]).to_owned())
    else {
        return;
    };
    let at = now();
    let a = mut_ask(server, &aid);
    if answered {
        a["answer"] = json!({"button": -1, "label": say("asks.answered_in_chat", &[]), "values": {}, "by": null,
                             "at": at});
    }
    set(
        a,
        json!({"status": if answered { "answered" } else { "stopped" }, "proposal": null, "sent_to": null,
                  "sent_to_name": null, "_done": at}),
    );
    server.inbox.save();
    tell(server, &aid, false);
}

/// Comments taken into the asking chat's turn, as its messages are taken or its turn ends.
pub(crate) fn delivered(
    server: &mut Server,
    sid: &str,
    ids: Option<&[String]>,
    before: Option<f64>,
) {
    let mut changed = Vec::new();
    for (aid, ask) in server.inbox.asks.iter_mut() {
        if ask["session"] != sid || truthy(&ask["_tell"]) {
            continue;
        }
        for c in ask
            .get_mut("comments")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let taken = ids.is_some_and(|ids| ids.iter().any(|i| c["id"] == json!(i)))
                || before.is_some_and(|b| c["at"].as_f64().unwrap_or(0.0) < b);
            if truthy(&c["pending"]) && taken {
                c["pending"] = json!(false);
                if !changed.contains(aid) {
                    changed.push(aid.clone());
                }
            }
        }
    }
    if !changed.is_empty() {
        server.inbox.save();
        for aid in changed {
            tell(server, &aid, false);
        }
    }
}

/// A chat's turn ended (the session out of the map, the caller's): one asked to answer an ask, its answer taken; a
/// chat with an answer to be told, the watch woken. Its model's waits end.
pub(crate) fn turn_over(server: &mut Server, session: &crate::state::Session, msg: &Value) -> bool {
    let sid = session.session_id().to_owned();
    *server.inbox.turns.entry(sid.clone()).or_default() += 1;
    server.inbox.changed.notify_waiters();
    let key = s(&session.meta["start_key"]).to_owned();
    let aid = server.inbox.proposing.remove(&key);
    if server
        .inbox
        .asks
        .values()
        .any(|a| truthy(&a["_tell"]) && a["session"] == sid)
    {
        server.inbox.woken = true;
    }
    let Some(aid) = aid else { return false };
    let result = baude_wire::py::py_str(&msg["result"]);
    let failed = truthy(&msg["is_error"]).then(|| {
        if truthy(&msg["result"]) {
            result.clone()
        } else {
            "error".into()
        }
    });
    proposed(server, &aid, Some(&result), failed);
    true
}

/// A session asked to answer an ask ended first: failed; its model's waits on its own asks end.
pub(crate) fn agent_gone(server: &mut Server, session: &crate::state::Session) {
    let sid = session.session_id().to_owned();
    *server.inbox.turns.entry(sid).or_default() += 1;
    server.inbox.changed.notify_waiters();
    if let Some(aid) = server.inbox.proposing.remove(s(&session.meta["start_key"])) {
        proposed(server, &aid, None, Some(say("tasks.agent_gone", &[])));
    }
}

fn save_draft(server: &mut Server, conn: u64, msg: &Value) -> Result<(&'static str, Value)> {
    let aid = find(server, conn, msg, true)?;
    let was = server
        .inbox
        .get(&aid)
        .unwrap()
        .get("_draft")
        .cloned()
        .unwrap_or(Value::Null);
    let (kind, fields, draft) = crate::drafts::save(&was, msg);
    if let Some(draft) = draft {
        mut_ask(server, &aid)["_draft"] = draft.clone();
        server.inbox.save();
        let session = server
            .sessions
            .get(s(&server.inbox.get(&aid).unwrap()["session"]));
        for (&other, c) in &server.connections {
            if other != conn && c.subscribed && server.allowed(other, "manage_write", session) {
                server.send(
                    other,
                    json!({"op": "draft_changed", "ask": aid, "draft": draft}),
                );
            }
        }
    }
    Ok((kind, crate::drafts::keyed("ask", &aid, fields)))
}

fn picture_op(server: &Server, conn: u64, msg: &Value) -> Result<Value> {
    let aid = find(server, conn, msg, false)?;
    let ask = server.inbox.get(&aid).unwrap();
    let versions = ask["versions"].as_array().cloned().unwrap_or_default();
    let n = msg["version"]
        .as_i64()
        .filter(|_| !msg["version"].is_boolean())
        .filter(|n| (1..=versions.len() as i64).contains(n));
    let Some(n) = n else {
        return Err(format!(
            "no version {}",
            baude_wire::py::py_str(&msg["version"])
        ));
    };
    let Some(p) = versions[n as usize - 1]["pictures"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == msg["name"])
    else {
        return Err(format!(
            "no picture {}",
            baude_wire::py::py_str(&msg["name"])
        ));
    };
    let data = fs::read(server.inbox.folder.join("pictures").join(s(&p["sha"])))
        .map_err(|e| e.to_string())?;
    Ok(json!({"mime": p["mime"], "data": base64::engine::general_purpose::STANDARD.encode(data)}))
}

/// A chat's model waiting on its ask (inbox_wait with its session): answered as it isn't waiting, or the time's up,
/// or its turn's over. Done off the lock, on a task of its own.
fn chat_wait(host: &Host, server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    let aid = match chat_ask(server, conn, msg) {
        Ok(aid) => aid,
        Err(issue) => return Some(error(msg, issue)),
    };
    let timeout = match &msg["timeout"] {
        Value::Null => WAIT_MAX_S,
        t => t.as_f64().unwrap_or(0.0),
    }
    .clamp(0.0, WAIT_MAX_S);
    let sid = s(&server.inbox.get(&aid).unwrap()["session"]).to_owned();
    let began = server.inbox.turns.get(&sid).copied().unwrap_or(0);
    *server.inbox.waiters.entry(aid.clone()).or_default() += 1;
    let changed = server.inbox.changed.clone();
    let host = host.clone();
    let msg = msg.clone();
    tokio::spawn(async move {
        let end = tokio::time::Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            let notified = changed.notified();
            {
                let server = host.lock().unwrap();
                let live = server.connections.contains_key(&conn)
                    && server.inbox.turns.get(&sid).copied().unwrap_or(0) == began;
                let waiting = server
                    .inbox
                    .get(&aid)
                    .is_some_and(|a| asker_sees(a).0 == "waiting");
                if !waiting || !live || tokio::time::Instant::now() >= end {
                    break;
                }
            }
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep(Duration::from_millis(500)) => {}
                () = tokio::time::sleep_until(end) => {}
            }
        }
        let mut server = host.lock().unwrap();
        let live = server.connections.contains_key(&conn)
            && server.inbox.turns.get(&sid).copied().unwrap_or(0) == began;
        let mut told = false;
        let mut out = Value::Null;
        if let Some(a) = server.inbox.asks.get_mut(&aid) {
            if live {
                told = a
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("_tell")
                    .is_some_and(|t| truthy(&t));
            }
            let (status, answer) = asker_sees(a);
            out = json!({"ask": aid, "status": status, "answer": answer,
                         "version": a["versions"].as_array().map_or(0, Vec::len)});
        }
        if let Some(n) = server.inbox.waiters.get_mut(&aid) {
            *n -= 1;
            if *n == 0 {
                server.inbox.waiters.remove(&aid);
            }
        }
        if told {
            server.inbox.save();
            tell(&server, &aid, false);
        } else if server.inbox.get(&aid).is_some_and(|a| truthy(&a["_tell"])) {
            server.inbox.woken = true;
        }
        let answer = reply(&msg, "inbox_answered", out);
        server.send(conn, answer);
    });
    None
}

/// One of the Inbox's ops (OPS, or draft_save of an ask's box): its reply, or None for one answered later.
pub(crate) fn op(host: &Host, server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    let op = s(&msg["op"]);
    let script = SCRIPT_OPS.contains(&op) || op == "inbox_revise";
    if script
        && !msg["run"].is_null()
        && server
            .connections
            .get(&conn)
            .is_some_and(|c| c.origin.is_some())
    {
        return Some(deny(msg, "shell"));
    }
    if SCRIPT_OPS.contains(&op) && msg["run"].is_null() && tunneled(server, conn) {
        return Some(deny(msg, "manage_write"));
    }
    if op == "inbox" {
        return Some(reply(
            msg,
            "inbox_reply",
            json!({"asks": listing(server, conn)}),
        ));
    }
    if op == "draft_save" {
        return Some(match save_draft(server, conn, msg) {
            Ok((kind, fields)) => reply(msg, kind, fields),
            Err(issue) => error(msg, issue),
        });
    }
    if op == "inbox_wait" {
        if !msg["run"].is_null() {
            return run_wait(host, server, conn, msg);
        }
        return chat_wait(host, server, conn, msg);
    }
    let (result, kind) = match op {
        "inbox_raise" => (raise(server, conn, msg), "inbox_raised"),
        "inbox_revise" => (revise(server, conn, msg), "inbox_raised"),
        "inbox_thread_reply" => (thread_reply(server, conn, msg), "inbox_done"),
        "inbox_withdraw" => (withdraw(server, conn, msg), "inbox_done"),
        "inbox_press" => (press(server, conn, msg), "inbox_done"),
        "inbox_route" => (route(host, server, conn, msg), "inbox_done"),
        "inbox_say" => (say_op(server, conn, msg), "inbox_done"),
        "inbox_dismiss" => (dismiss(server, conn, msg), "inbox_done"),
        "inbox_send_now" => (send_now(server, conn, msg), "inbox_done"),
        "inbox_remove" => (remove(server, conn, msg), "inbox_done"),
        "inbox_picture" => (picture_op(server, conn, msg), "inbox_picture_data"),
        _ => return None,
    };
    Some(match result {
        Ok(fields) => reply(msg, kind, fields),
        Err(issue) => error(
            msg,
            if issue.is_empty() {
                "ValueError".to_owned()
            } else {
                issue
            },
        ),
    })
}
