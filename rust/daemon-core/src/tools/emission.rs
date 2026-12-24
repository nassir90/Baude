//! A chat's browser tools (baudelib/emissiontools.py): each call drives a Bot's own Emission profile (a Bot's chat
//! that Bot's, one started with a named profile that, any other chat the chats' shared one: BAUDE_BROWSER_AS) on a host
//! of the mesh, through that host's process (the emission op). Each is called as mcp__emission__<tool>.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
};

use baude_wire::{constants, types as wire};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{
    Error, args,
    mcp::{self, Cancel, Content, ToolResult},
    mesh::{CALL, Mesh, cut},
};
use crate::state::truthy;

const NAME: &str = "emission";
const WAIT_S: f64 = 130.0;
const TOOLS: &str = super::lists::EMISSION;
const NOT_BATCHED: [&str; 2] = ["browser_batch", "javascript_tool"];
const SAID: [&str; 6] = ["tabId", "title", "url", "loading", "selected", "acted"];
const NAMING_TABS: [&str; 2] = ["tabs", "prompts"];

type R<T> = Result<T, Error>;

/// What Emission does or answers: an object of any JSON (each op's own fields, each answer's own), as the schema
/// has the emission request's call and its reply's result.
type Free = Map<String, Value>;

/// Each tool's op: the ops keep their own names.
fn op_of(tool: &str) -> &'static str {
    match tool {
        "tabs_context" => "tabs",
        "tabs_create" => "new_tab",
        "navigate" => "navigate",
        "tabs_close" => "close_tab",
        "screenshot" => "screenshot",
        "zoom" => "zoom",
        "read_page" => "read_page",
        "find" => "find",
        "get_page_text" => "get_text",
        "click" => "click",
        "hover" => "hover",
        "drag" => "drag",
        "type" => "type",
        "key" => "key",
        "scroll" => "scroll",
        "form_input" => "form_input",
        "javascript_tool" => "javascript",
        "read_console_messages" => "console",
        "read_network_requests" => "network",
        "resize_window" => "resize",
        "save_pdf" => "save_pdf",
        "prompts" => "prompts",
        "answer_prompt" => "answer_prompt",
        _ => "wait",
    }
}

fn tools() -> &'static Vec<mcp::Tool> {
    static LIST: std::sync::OnceLock<Vec<mcp::Tool>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| mcp::listed(TOOLS, None))
}

fn tool(name: &str) -> Option<&'static mcp::Tool> {
    tools().iter().find(|t| t.name == name)
}

struct Browser {
    me: Option<String>,
    mesh: Mesh,
    name: Mutex<Option<String>>,
    said: Mutex<Free>,
    tabs: Mutex<HashMap<String, String>>,
    as_: Option<wire::BotRef>,
}

/// The tool's request, its arguments named as the ops name them; its op the tool's.
fn request(name: &str, args: &Free) -> R<Free> {
    let t = tool(name).ok_or_else(|| Error::key(name))?;
    if name == "javascript_tool"
        && args
            .get("action")
            .is_some_and(|a| !a.is_null() && a != "javascript_exec")
    {
        return Err(Error::value("javascript_tool's action is javascript_exec"));
    }
    let mut out = Map::new();
    for (k, v) in args {
        if t.takes(k) && k != "host" && k != "action" {
            let name = match k.as_str() {
                "tabId" => "tab",
                "ref_id" => "ref",
                other => other,
            };
            out.insert(name.into(), v.clone());
        }
    }
    out.insert("op".into(), Value::String(op_of(name).into()));
    Ok(out)
}

/// Emission's answer with tabId for its tab (as the tools take it).
fn answered(result: Free) -> Free {
    fn named(d: Free) -> Free {
        d.into_iter()
            .map(|(k, v)| (if k == "tab" { "tabId".into() } else { k }, v))
            .collect()
    }
    let mut out = named(result);
    for key in NAMING_TABS {
        if let Some(Value::Array(list)) = out.get(key).cloned() {
            let list: Vec<Value> = list
                .into_iter()
                .map(|e| match e {
                    Value::Object(e) => {
                        let mut e = named(e);
                        if let Some(Value::Array(prompts)) = e.get("prompts").cloned() {
                            let prompts = prompts
                                .into_iter()
                                .map(|p| match p {
                                    Value::Object(p) => Value::Object(named(p)),
                                    other => other,
                                })
                                .collect();
                            e.insert("prompts".into(), Value::Array(prompts));
                        }
                        Value::Object(e)
                    }
                    other => other,
                })
                .collect();
            out.insert(key.into(), Value::Array(list));
        }
    }
    out
}

/// A value Emission said (any JSON its op's answer has), as text: a string as it is, null as None, else as JSON.
fn text_of(v: &Value) -> String {
    if v.is_null() {
        "None".to_owned()
    } else {
        crate::text::str_of(v)
    }
}

/// result as MCP content: its picture, then its JSON; a page's text, a scroll's view or an action's change as text.
fn content(tool: &str, result: Free) -> Vec<Content> {
    let mut map = result;
    let json = |m: &Free| crate::text::json_str(&Value::Object(m.clone()));
    if matches!(tool, "screenshot" | "zoom") && map.get("image").is_some_and(truthy) {
        let image = map.shift_remove("image").unwrap();
        let mime = map
            .shift_remove("mime")
            .map_or("image/jpeg".to_owned(), |m| crate::text::str_of(&m));
        return vec![
            Content::image(crate::text::str_of(&image), mime),
            Content::text(json(&map)),
        ];
    }
    let mut text = None;
    if matches!(tool, "read_page" | "get_page_text") {
        let page = map.shift_remove("page").filter(truthy);
        text = match page {
            Some(page) => Some(page),
            None => map.shift_remove("text"),
        };
    }
    if tool == "scroll" {
        text = map.shift_remove("in_view");
    } else if map.contains_key("changed") {
        text = map.shift_remove("changed");
    }
    let mut out = vec![Content::text(json(&map))];
    if let Some(text) = text {
        let t = text_of(&text);
        out.push(Content::text(if t.chars().count() > 60000 {
            cut(&[&t])
        } else {
            t
        }));
    }
    out
}

/// What a step's answer says of its picture's size, and whether it failed.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Shown {
    #[serde(deserialize_with = "args::whole")]
    width: Option<i64>,
    #[serde(deserialize_with = "args::whole")]
    height: Option<i64>,
    #[serde(deserialize_with = "args::truthy")]
    error: bool,
    #[serde(rename = "tabId", deserialize_with = "args::string")]
    tab: Option<String>,
}

impl Shown {
    fn of(result: &Free) -> Shown {
        Shown::deserialize(Value::Object(result.clone())).unwrap_or_default()
    }
}

/// A browser_batch step as given: {name, input}.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Step {
    /// The tool's name; anything else said as what it is.
    name: Option<StepName>,
    input: Option<StepInput>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StepName {
    Text(String),
    Not(crate::given::Scalar),
}

/// A step's input: the tool's own arguments (passed on to Emission's op as they are), or something that isn't any.
#[derive(Deserialize)]
#[serde(untagged)]
enum StepInput {
    Arguments(Free),
    Not(serde::de::IgnoredAny),
}

impl Browser {
    fn identity(&self) -> wire::BotRef {
        match &self.as_ {
            Some(as_) => wire::BotRef {
                id: as_.id.clone(),
                name: Some(Some(
                    as_.name
                        .clone()
                        .flatten()
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "Chats".into()),
                )),
            },
            None => wire::BotRef {
                id: self.me.clone().unwrap_or_default(),
                name: Some(Some(self.bot_name())),
            },
        }
    }

    fn bot_name(&self) -> String {
        let mut name = self.name.lock().unwrap();
        if name.is_none()
            && let Ok(sessions) = self.mesh.sessions(&self.mesh.local)
        {
            for s in sessions {
                if Some(s.id.as_str()) == self.me.as_deref() {
                    *name = Some(super::mesh::chat_name(&s).unwrap_or_else(|| "Bot".into()));
                    break;
                }
            }
        }
        name.clone().unwrap_or_else(|| "Bot".into())
    }

    /// call made of Emission on place: its answer's result.
    fn emission(&self, place: &super::client::Where, call: Free) -> R<Free> {
        let got: wire::EmissionReply = self.mesh.request_as(
            place,
            wire::Emission {
                bot: Some(self.identity()),
                call: Some(call.into_iter().collect()),
                ..Default::default()
            },
            WAIT_S,
        )?;
        Ok(got.result.unwrap_or_default().into_iter().collect())
    }

    /// A tool's call (args: the tool's own arguments, passed on to Emission's op as they are).
    fn call(&self, tool: &str, args: &Free) -> R<Free> {
        if self.me.as_deref().is_none_or(str::is_empty) && self.as_.is_none() {
            return Err(Error::value(
                "these tools are a chat's (its chat's id wasn't given)",
            ));
        }
        let mut args: Free = args.clone();
        let host = args.shift_remove("host");
        let place = self.mesh.where_(host.as_ref().and_then(Value::as_str))?;
        let key = place.key();
        let mine = self.tabs.lock().unwrap().get(&key).cloned();
        let has_tab = self::tool(tool).is_some_and(|t| t.takes("tabId"));
        let injected = has_tab
            && !args.get("tabId").is_some_and(truthy)
            && mine.is_some()
            && tool != "tabs_close";
        if injected {
            args.insert("tabId".into(), Value::String(mine.clone().unwrap()));
        }
        let ask = |args: &Free| self.emission(&place, request(tool, args)?);
        let no_tab = format!("no tab {}", mine.clone().unwrap_or_default());
        let (mut got, gone) = match ask(&args) {
            Ok(got) => {
                let gone = injected
                    && got
                        .get("error")
                        .filter(|e| truthy(e))
                        .is_some_and(|e| crate::text::str_of(e).contains(&no_tab));
                (Some(got), gone)
            }
            Err(e) if injected && e.text.contains(&no_tab) => (None, true),
            Err(e) => return Err(e),
        };
        if gone {
            self.tabs.lock().unwrap().remove(&key);
            args.shift_remove("tabId");
            got = Some(ask(&args)?);
        }
        let mut result = answered(got.unwrap());
        {
            let mut tabs = self.tabs.lock().unwrap();
            if tool == "tabs_close" {
                let closed = args.get("tabId").and_then(Value::as_str);
                if closed.is_some() && closed == tabs.get(&key).map(String::as_str) {
                    tabs.remove(&key);
                }
            } else if tool != "tabs_context"
                && let Some(tab) = Shown::of(&result).tab
            {
                tabs.insert(key.clone(), tab);
            }
        }
        if tool == "tabs_context" && args.get("sites").is_some_and(truthy) {
            let mut call = Map::new();
            call.insert("op".into(), Value::String("sites".into()));
            let sites = self.emission(&place, call)?;
            result.insert(
                "sites".into(),
                sites
                    .get("sites")
                    .cloned()
                    .unwrap_or(Value::Array(Vec::new())),
            );
        }
        Ok(result)
    }

    /// result with its tab's description cut to what's changed since the last one given.
    fn brief(&self, result: Free) -> Free {
        let mut map = result;
        if !map.contains_key("tabId") {
            return map;
        }
        let mut said = self.said.lock().unwrap();
        if said.get("tabId") != map.get("tabId") {
            said.clear();
        }
        let now: Free = SAID
            .iter()
            .filter_map(|k| map.get(*k).map(|v| ((*k).to_owned(), v.clone())))
            .collect();
        for k in SAID {
            if map.get(k).is_some_and(|v| said.get(k) == Some(v)) {
                map.shift_remove(k);
            }
        }
        said.extend(now);
        map
    }

    /// browser_batch: each action called as that tool would be, in order, till one fails.
    fn batch(&self, actions: Vec<Step>, cancel: &Cancel) -> R<Option<(Vec<Content>, bool)>> {
        if actions.is_empty() {
            return Err(Error::value(
                "browser_batch needs actions: a list of {name, input}",
            ));
        }
        let max = constants::BATCH_MAX as usize;
        if actions.len() > max {
            return Err(Error::value(format!("a batch takes {max} actions at most")));
        }
        let prefix = format!("mcp__{NAME}__");
        let mut steps = Vec::new();
        for (i, a) in actions.into_iter().enumerate() {
            let i = i + 1;
            let name = match &a.name {
                Some(StepName::Text(n)) => Some(n.strip_prefix(&prefix).unwrap_or(n).to_owned()),
                _ => None,
            };
            if let Some(n) = name.as_deref().filter(|n| NOT_BATCHED.contains(n)) {
                return Err(Error::value(format!(
                    "action {i}: {n} isn't done in a batch: call it on its own"
                )));
            }
            let Some(name) = name.filter(|n| tool(n).is_some()) else {
                let names: Vec<&str> = tools()
                    .iter()
                    .map(|t| t.name.as_str())
                    .filter(|n| !NOT_BATCHED.contains(n))
                    .collect();
                let shown = match &a.name {
                    Some(StepName::Text(s)) => format!("{:?}", s.strip_prefix(&prefix).unwrap_or(s)),
                    Some(StepName::Not(other)) => other.py_str(),
                    None => "null".into(),
                };
                return Err(Error::value(format!(
                    "action {i}: no tool {shown} (the tools: {})",
                    names.join(", ")
                )));
            };
            let input = match a.input {
                None => Map::new(),
                Some(StepInput::Arguments(input)) => input,
                Some(StepInput::Not(_)) => {
                    return Err(Error::value(format!(
                        "action {i}: its input is an object of {name}'s arguments"
                    )));
                }
            };
            steps.push((name, input));
        }
        let (mut out, mut room, mut trimmed, mut failed, mut done) =
            (Vec::new(), constants::BATCH_CHARS as i64, false, None, 0);
        let trim_note = "\n(… the rest trimmed: the batch's answer is at its limit)";
        for (i, (name, args)) in steps.iter().enumerate() {
            let i = i + 1;
            if cancel.load(Ordering::SeqCst) {
                return Ok(None);
            }
            let mut args = args.clone();
            if matches!(name.as_str(), "read_page" | "get_page_text") {
                let cap = match args.get("max_chars") {
                    Some(m) if truthy(m) => m.as_f64().map_or(30000, |f| f as i64),
                    _ => 30000,
                };
                if room - 600 < cap {
                    args.insert("max_chars".into(), 1.max(cap.min(room - 600)).into());
                }
            }
            let result = match self.call(name, &args) {
                Ok(r) => r,
                Err(e) => {
                    let said = e.said();
                    out.push(Content::text(format!("{i}. {name} failed: {said}")));
                    failed = Some(said);
                    break;
                }
            };
            done = i;
            let result = self.brief(result);
            let shown = Shown::of(&result);
            let size = shown.width.unwrap_or(0) * shown.height.unwrap_or(0) / 750 * 4;
            let had = !result.is_empty();
            let got = content(name, result);
            let mut texts: Vec<String> = got
                .iter()
                .filter_map(Content::as_text)
                .map(str::to_owned)
                .collect();
            let first = std::mem::take(&mut texts[0]);
            texts[0] = format!(
                "{i}. {name}{}",
                if had {
                    format!(": {first}")
                } else {
                    String::new()
                }
            );
            for (j, t) in texts.iter_mut().enumerate() {
                if t.chars().count() as i64 > room {
                    *t = if room > 0 {
                        t.chars().take(room as usize).collect()
                    } else if j == 0 {
                        format!("{i}. {name}")
                    } else {
                        String::new()
                    };
                    if !trimmed {
                        t.push_str(trim_note);
                    }
                    trimmed = true;
                }
                room -= t.chars().count() as i64;
            }
            texts.retain(|t| !t.is_empty());
            let mut pictures: Vec<Content> = got
                .into_iter()
                .filter(|c| matches!(c, Content::Image { .. }))
                .collect();
            if !pictures.is_empty() && size > room {
                if !trimmed {
                    texts.push("(… the rest trimmed: the batch's answer is at its limit)".into());
                }
                pictures.clear();
                trimmed = true;
            }
            if !pictures.is_empty() {
                room -= size;
            }
            let mut texts = texts.into_iter().map(Content::text);
            out.extend(texts.next());
            out.extend(pictures);
            out.extend(texts);
        }
        let names: Vec<&str> = steps.iter().map(|(n, _)| n.as_str()).collect();
        let mut summary = format!("Done {done} of {}", steps.len());
        if failed.is_some() {
            summary += &format!("; {} failed", names[done]);
            if done + 1 < names.len() {
                summary += &format!("; not done: {}", names[done + 1..].join(", "));
            }
        }
        if trimmed {
            summary += "; later answers trimmed";
        }
        summary += ".";
        out.push(Content::text(summary));
        Ok(Some((out, failed.is_some())))
    }
}

/// browser_batch's arguments: its steps, each {name, input} (any JSON: a step that isn't one is said so).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Batch {
    #[serde(deserialize_with = "args::every")]
    actions: Vec<Step>,
}

pub(crate) fn serve(me: Option<String>, socket: Option<PathBuf>) {
    let as_: Option<wire::BotRef> =
        serde_json::from_str(&std::env::var("BAUDE_BROWSER_AS").unwrap_or_default()).ok();
    let browser = Arc::new(Browser {
        me: me.clone(),
        mesh: Mesh::new(me, socket, false, None),
        name: Mutex::default(),
        said: Mutex::default(),
        tabs: Mutex::default(),
        as_,
    });
    mcp::serve(
        NAME,
        "Emission",
        tools().clone(),
        Arc::new(move |call: &mcp::Arguments, cancel: Cancel| {
            CALL.with(|c| *c.borrow_mut() = Some(cancel.clone()));
            let name = call.tool.as_str();
            if tool(name).is_none() {
                return Err(Error::value(format!("no tool {name}")));
            }
            if name == "browser_batch" {
                let batch: Batch = call.read()?;
                return Ok(browser
                    .batch(batch.actions, &cancel)?
                    .map(|(got, failed)| ToolResult::of(got, failed)));
            }
            if cancel.load(Ordering::SeqCst) {
                return Ok(None);
            }
            // (the tool's arguments, passed on to Emission's op as they are: its own, not read here)
            let a: Free = call.read()?;
            let result = browser.call(name, &a)?;
            let failed = Shown::of(&result).error;
            Ok(Some(ToolResult::of(
                content(name, browser.brief(result)),
                failed,
            )))
        }),
    );
}

#[test]
fn emission_host_routes_the_call_without_reaching_the_page() {
    let mut args = Free::new();
    args.insert("host".into(), "test-host".into());
    args.insert("tabId".into(), "tab-2".into());
    args.insert("url".into(), "https://example.invalid/".into());
    let call = request("navigate", &args).unwrap();
    assert_eq!(call["op"], "navigate");
    assert_eq!(call["tab"], "tab-2");
    assert_eq!(call["url"], "https://example.invalid/");
    assert!(!call.contains_key("host"));
    assert!(!call.contains_key("tabId"));
    args.shift_remove("host");
    assert_eq!(request("navigate", &args).unwrap(), call);
}
