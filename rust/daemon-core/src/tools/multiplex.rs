//! A Bot's terminal tools (baudelib/multiplextools.py): each call reaches the terminals of a host of the mesh (this one
//! if none's named) through that host's process (the multiplex op): Multiplex's own and the Kubernetes view's pod
//! shells. Each is called by the agent as mcp__multiplex__<tool>.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use baude_wire::py;
use serde_json::{Value, json};

use super::{
    Error,
    mcp::{self, Cancel},
    mesh::{CALL, Mesh, cut},
};
use crate::state::truthy;

const NAME: &str = "multiplex";
const WAIT_S: f64 = 160.0;
const TOOLS: &str = super::lists::MULTIPLEX;

fn op_of(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "list_terminals" => "list",
        "open_terminal" => "open",
        "read_terminal" => "read",
        "send_text" => "type",
        "send_keys" => "key",
        "wait_for" => "wait",
        "close_terminal" => "close",
        _ => return None,
    })
}

/// An MCP tool result's content: its screen as text of its own, the rest as JSON.
fn content(result: Value) -> Vec<Value> {
    let mut result = result;
    let screen = result
        .as_object_mut()
        .and_then(|m| m.shift_remove("screen"));
    let mut out = vec![
        json!({"type": "text", "text": py::write(&result, py::Style { indent: Some(1), ..Default::default() })}),
    ];
    if let Some(screen) = screen {
        let s = if screen.is_null() {
            "None".to_owned()
        } else {
            py::py_str(&screen)
        };
        out.push(
            json!({"type": "text", "text": if s.chars().count() > 60000 { cut(&[&s]) } else { s }}),
        );
    }
    out
}

pub(crate) fn serve(me: Option<String>, socket: Option<PathBuf>) {
    let mesh = Mesh::new(me.clone(), socket, false, None);
    let list = mcp::listed(TOOLS, None);
    let tools = list.clone();
    let name_kept: Arc<Mutex<Option<String>>> = Arc::default();
    mcp::serve(
        NAME,
        "Multiplex",
        list,
        Arc::new(move |tool: &str, args: Value, cancel: Cancel| {
            CALL.with(|c| *c.borrow_mut() = Some(cancel));
            let Some(op) = op_of(tool) else {
                return Err(Error::value(format!("no tool {tool}")));
            };
            let Some(me) = me.as_deref().filter(|m| !m.is_empty()) else {
                return Err(Error::value(
                    "these tools are a Bot's (its chat's id wasn't given)",
                ));
            };
            let props = tools
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == tool)
                .map(|t| t["inputSchema"]["properties"].clone())
                .unwrap_or_default();
            let place = mesh.where_(args["host"].as_str())?;
            let mut call = serde_json::Map::new();
            for (k, v) in args.as_object().into_iter().flatten() {
                if props.get(k).is_some() && k != "host" {
                    call.insert(k.clone(), v.clone());
                }
            }
            call.insert("op".into(), json!(op));
            let bot_name = {
                let mut kept = name_kept.lock().unwrap();
                if kept.is_none()
                    && let Ok(sessions) = mesh.sessions(&mesh.local)
                    && let Some(s) = sessions.into_iter().find(|s| s["id"] == me)
                {
                    let n = if truthy(&s["bot"]["name"]) {
                        s["bot"]["name"].clone()
                    } else if truthy(&s["title"]) {
                        s["title"].clone()
                    } else {
                        json!("Bot")
                    };
                    *kept = Some(py::py_str(&n));
                }
                kept.clone().unwrap_or_else(|| "Bot".into())
            };
            let got = mesh.request(
                &place,
                json!({"op": "multiplex", "bot": {"id": me, "name": bot_name}, "call": call}),
                WAIT_S,
            )?;
            let result = if truthy(&got["result"]) {
                got["result"].clone()
            } else {
                json!({})
            };
            let failed = truthy(&result["error"]);
            let mut out = json!({"content": content(result)});
            if failed {
                out["isError"] = json!(true);
            }
            Ok(Some(out))
        }),
    );
}
