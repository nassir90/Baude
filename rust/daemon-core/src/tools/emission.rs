//! A chat's browser tools (baudelib/emissiontools.py): each call drives a Bot's own Emission profile (a Bot's chat
//! that Bot's, one started with a named profile that, any other chat the chats' shared one: BAUDE_BROWSER_AS) on a host
//! of the mesh, through that host's process (the emission op). Each is called as mcp__emission__<tool>.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
};

use baude_wire::constants;
use serde_json::{Map, Value, json};

use super::{
    Error,
    mcp::{self, Cancel},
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

fn tools() -> &'static Vec<Value> {
    static LIST: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| serde_json::from_str(TOOLS).expect("tools list"))
}

fn props(tool: &str) -> Option<&'static Map<String, Value>> {
    tools()
        .iter()
        .find(|t| t["name"] == tool)
        .and_then(|t| t["inputSchema"]["properties"].as_object())
}

struct Browser {
    me: Option<String>,
    mesh: Mesh,
    name: Mutex<Option<String>>,
    said: Mutex<Map<String, Value>>,
    tabs: Mutex<HashMap<String, Value>>,
    as_: Option<Value>,
}

/// The tool's request, its arguments named as the ops name them; its op the tool's.
fn request(tool: &str, args: &Map<String, Value>) -> R<Value> {
    let props = props(tool).ok_or_else(|| Error::key(tool))?;
    if tool == "javascript_tool"
        && args
            .get("action")
            .is_some_and(|a| !a.is_null() && a != "javascript_exec")
    {
        return Err(Error::value("javascript_tool's action is javascript_exec"));
    }
    let mut out = Map::new();
    for (k, v) in args {
        if props.contains_key(k) && k != "host" && k != "action" {
            let name = match k.as_str() {
                "tabId" => "tab",
                "ref_id" => "ref",
                other => other,
            };
            out.insert(name.into(), v.clone());
        }
    }
    out.insert("op".into(), json!(op_of(tool)));
    Ok(Value::Object(out))
}

/// Emission's answer with tabId for its tab (as the tools take it).
fn answered(result: Value) -> Value {
    fn named(d: Value) -> Value {
        match d {
            Value::Object(m) => Value::Object(
                m.into_iter()
                    .map(|(k, v)| (if k == "tab" { "tabId".into() } else { k }, v))
                    .collect(),
            ),
            other => other,
        }
    }
    let mut out = named(result);
    if !out.is_object() {
        return out;
    }
    for key in NAMING_TABS {
        if let Some(list) = out[key].as_array().cloned() {
            let list: Vec<Value> = list
                .into_iter()
                .map(named)
                .map(|mut e| {
                    if let Some(prompts) = e["prompts"].as_array().cloned() {
                        e["prompts"] = json!(prompts.into_iter().map(named).collect::<Vec<_>>());
                    }
                    e
                })
                .collect();
            out[key] = json!(list);
        }
    }
    out
}

/// result as MCP content: its picture, then its JSON; a page's text, a scroll's view or an action's change as text.
fn content(tool: &str, result: Value) -> Vec<Value> {
    let mut result = result;
    let map = result.as_object_mut();
    let Some(map) = map else {
        return vec![json!({"type": "text", "text": crate::text::json_str(&result)})];
    };
    if matches!(tool, "screenshot" | "zoom") && map.get("image").is_some_and(truthy) {
        let image = map.shift_remove("image").unwrap();
        let mime = map
            .shift_remove("mime")
            .map_or("image/jpeg".to_owned(), |m| crate::text::str_of(&m));
        return vec![
            mcp::image(&image, &mime),
            json!({"type": "text", "text": crate::text::json_str(&Value::Object(map.clone()))}),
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
    let mut out =
        vec![json!({"type": "text", "text": crate::text::json_str(&Value::Object(map.clone()))})];
    if let Some(text) = text {
        let t = crate::text::str_of(&text);
        let t = if text.is_null() { "None".to_owned() } else { t };
        out.push(
            json!({"type": "text", "text": if t.chars().count() > 60000 { cut(&[&t]) } else { t }}),
        );
    }
    out
}

impl Browser {
    fn identity(&self) -> Value {
        match &self.as_ {
            Some(as_) => {
                json!({"id": as_["id"], "name": if truthy(&as_["name"]) { as_["name"].clone() } else { json!("Chats") }})
            }
            None => json!({"id": self.me, "name": self.bot_name()}),
        }
    }

    fn bot_name(&self) -> String {
        let mut name = self.name.lock().unwrap();
        if name.is_none()
            && let Ok(sessions) = self.mesh.sessions(&self.mesh.local)
        {
            for s in sessions {
                if s["id"].as_str() == self.me.as_deref() {
                    let n = if truthy(&s["bot"]["name"]) {
                        &s["bot"]["name"]
                    } else if truthy(&s["title"]) {
                        &s["title"]
                    } else {
                        &json!("Bot")
                    };
                    *name = Some(crate::text::str_of(n));
                    break;
                }
            }
        }
        name.clone().unwrap_or_else(|| "Bot".into())
    }

    fn call(&self, tool: &str, args: &Value) -> R<Value> {
        if self.me.as_deref().is_none_or(str::is_empty) && self.as_.is_none() {
            return Err(Error::value(
                "these tools are a chat's (its chat's id wasn't given)",
            ));
        }
        let mut args = args.as_object().cloned().unwrap_or_default();
        let host = args.shift_remove("host");
        let place = self.mesh.where_(host.as_ref().and_then(Value::as_str))?;
        let key = place.key();
        let mine = self.tabs.lock().unwrap().get(&key).cloned();
        let has_tab = props(tool).is_some_and(|p| p.contains_key("tabId"));
        let injected = has_tab
            && !args.get("tabId").is_some_and(truthy)
            && mine.is_some()
            && tool != "tabs_close";
        if injected {
            args.insert("tabId".into(), mine.clone().unwrap());
        }
        let ask = |args: &Map<String, Value>| {
            self.mesh.request(
                &place,
                json!({"op": "emission", "bot": self.identity(), "call": request(tool, args)?}),
                WAIT_S,
            )
        };
        let no_tab = format!(
            "no tab {}",
            mine.as_ref().map(crate::text::str_of).unwrap_or_default()
        );
        let (mut got, gone) = match ask(&args) {
            Ok(got) => {
                let gone = injected
                    && crate::text::str_of(&got["result"]["error"]).contains(&no_tab)
                    && truthy(&got["result"]["error"]);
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
        let got = got.unwrap();
        let mut result = answered(if truthy(&got["result"]) {
            got["result"].clone()
        } else {
            json!({})
        });
        {
            let mut tabs = self.tabs.lock().unwrap();
            if tool == "tabs_close" {
                if args.get("tabId").is_some_and(|t| Some(t) == tabs.get(&key)) {
                    tabs.remove(&key);
                }
            } else if tool != "tabs_context" && result["tabId"].is_string() {
                tabs.insert(key.clone(), result["tabId"].clone());
            }
        }
        if tool == "tabs_context" && args.get("sites").is_some_and(truthy) {
            let sites = self.mesh.request(
                &place,
                json!({"op": "emission", "bot": self.identity(), "call": {"op": "sites"}}),
                WAIT_S,
            )?;
            let sites = if truthy(&sites["result"]) {
                sites["result"].clone()
            } else {
                json!({})
            };
            result["sites"] = sites.get("sites").cloned().unwrap_or(json!([]));
        }
        Ok(result)
    }

    /// result with its tab's description cut to what's changed since the last one given.
    fn brief(&self, result: Value) -> Value {
        let mut result = result;
        let Some(map) = result.as_object_mut() else {
            return result;
        };
        if !map.contains_key("tabId") {
            return result;
        }
        let mut said = self.said.lock().unwrap();
        if said.get("tabId") != map.get("tabId") {
            said.clear();
        }
        let now: Map<String, Value> = SAID
            .iter()
            .filter_map(|k| map.get(*k).map(|v| ((*k).to_owned(), v.clone())))
            .collect();
        for k in SAID {
            if map.get(k).is_some_and(|v| said.get(k) == Some(v)) {
                map.shift_remove(k);
            }
        }
        said.extend(now);
        result
    }

    /// browser_batch: each action called as that tool would be, in order, till one fails.
    fn batch(&self, actions: &Value, cancel: &Cancel) -> R<Option<(Vec<Value>, bool)>> {
        let Some(actions) = actions.as_array().filter(|a| !a.is_empty()) else {
            return Err(Error::value(
                "browser_batch needs actions: a list of {name, input}",
            ));
        };
        let max = constants::BATCH_MAX as usize;
        if actions.len() > max {
            return Err(Error::value(format!("a batch takes {max} actions at most")));
        }
        let mut steps = Vec::new();
        for (i, a) in actions.iter().enumerate() {
            let i = i + 1;
            let name = a["name"].as_str().map(|n| {
                n.strip_prefix(&format!("mcp__{NAME}__"))
                    .unwrap_or(n)
                    .to_owned()
            });
            if let Some(n) = name.as_deref().filter(|n| NOT_BATCHED.contains(n)) {
                return Err(Error::value(format!(
                    "action {i}: {n} isn't done in a batch: call it on its own"
                )));
            }
            let Some(name) = name.filter(|n| props(n).is_some()) else {
                let names: Vec<&str> = tools()
                    .iter()
                    .filter_map(|t| t["name"].as_str())
                    .filter(|n| !NOT_BATCHED.contains(n))
                    .collect();
                let shown = match a.get("name") {
                    Some(Value::String(s)) => {
                        format!(
                            "{:?}",
                            s.strip_prefix(&format!("mcp__{NAME}__")).unwrap_or(s)
                        )
                    }
                    Some(other) if a.is_object() => crate::text::json_str(other),
                    _ => "null".into(),
                };
                return Err(Error::value(format!(
                    "action {i}: no tool {shown} (the tools: {})",
                    names.join(", ")
                )));
            };
            let input = a.get("input").cloned().unwrap_or(json!({}));
            if !input.is_object() {
                return Err(Error::value(format!(
                    "action {i}: its input is an object of {name}'s arguments"
                )));
            }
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
                let cap = if truthy(&args["max_chars"]) {
                    args["max_chars"].as_f64().map_or(30000, |f| f as i64)
                } else {
                    30000
                };
                if room - 600 < cap {
                    args["max_chars"] = json!(1.max(cap.min(room - 600)));
                }
            }
            let result = match self.call(name, &args) {
                Ok(r) => r,
                Err(e) => {
                    let said = e.said();
                    out.push(
                        json!({"type": "text", "text": format!("{i}. {name} failed: {said}")}),
                    );
                    failed = Some(said);
                    break;
                }
            };
            done = i;
            let result = self.brief(result);
            let size = result["width"].as_i64().unwrap_or(0)
                * result["height"].as_i64().unwrap_or(0)
                / 750
                * 4;
            let had = result.as_object().is_some_and(|m| !m.is_empty());
            let got = content(name, result);
            let mut texts: Vec<Value> = got
                .iter()
                .filter(|c| c["type"] == "text")
                .cloned()
                .collect();
            let first = texts[0]["text"].as_str().unwrap_or_default().to_owned();
            texts[0]["text"] = json!(format!(
                "{i}. {name}{}",
                if had {
                    format!(": {first}")
                } else {
                    String::new()
                }
            ));
            for (j, c) in texts.iter_mut().enumerate() {
                let t = c["text"].as_str().unwrap_or_default().to_owned();
                let mut t2 = t.clone();
                if t.chars().count() as i64 > room {
                    t2 = if room > 0 {
                        t.chars().take(room as usize).collect()
                    } else if j == 0 {
                        format!("{i}. {name}")
                    } else {
                        String::new()
                    };
                    if !trimmed {
                        t2.push_str(trim_note);
                    }
                    trimmed = true;
                }
                room -= t2.chars().count() as i64;
                c["text"] = json!(t2);
            }
            texts.retain(|c| !c["text"].as_str().unwrap_or_default().is_empty());
            let mut pictures: Vec<Value> = got
                .iter()
                .filter(|c| c["type"] == "image")
                .cloned()
                .collect();
            if !pictures.is_empty() && size > room {
                if !trimmed {
                    texts.push(json!({"type": "text", "text": "(… the rest trimmed: the batch's answer is at its limit)"}));
                }
                pictures.clear();
                trimmed = true;
            }
            if !pictures.is_empty() {
                room -= size;
            }
            let mut rest = texts.clone();
            let head: Vec<Value> = if rest.is_empty() {
                vec![]
            } else {
                vec![rest.remove(0)]
            };
            out.extend(head);
            out.extend(pictures);
            out.extend(rest);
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
        out.push(json!({"type": "text", "text": summary}));
        Ok(Some((out, failed.is_some())))
    }
}

pub(crate) fn serve(me: Option<String>, socket: Option<PathBuf>) {
    let as_: Option<Value> =
        serde_json::from_str::<Value>(&std::env::var("BAUDE_BROWSER_AS").unwrap_or_default())
            .ok()
            .filter(|v| v["id"].is_string());
    let browser = Arc::new(Browser {
        me: me.clone(),
        mesh: Mesh::new(me, socket, false, None),
        name: Mutex::default(),
        said: Mutex::default(),
        tabs: Mutex::default(),
        as_,
    });
    let list = Value::Array(tools().clone());
    mcp::serve(
        NAME,
        "Emission",
        list,
        Arc::new(move |name: &str, args: Value, cancel: Cancel| {
            CALL.with(|c| *c.borrow_mut() = Some(cancel.clone()));
            if props(name).is_none() {
                return Err(Error::value(format!("no tool {name}")));
            }
            if name == "browser_batch" {
                return Ok(browser
                    .batch(&args["actions"], &cancel)?
                    .map(|(got, failed)| {
                        let mut out = json!({"content": got});
                        if failed {
                            out["isError"] = json!(true);
                        }
                        out
                    }));
            }
            if cancel.load(Ordering::SeqCst) {
                return Ok(None);
            }
            let result = browser.call(name, &args)?;
            let failed = result.is_object() && truthy(&result["error"]);
            let mut out = json!({"content": content(name, browser.brief(result))});
            if failed {
                out["isError"] = json!(true);
            }
            Ok(Some(out))
        }),
    );
}
