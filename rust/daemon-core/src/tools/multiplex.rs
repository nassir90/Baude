//! A Bot's terminal tools (baudelib/multiplextools.py): each call reaches the terminals of a host of the mesh (this one
//! if none's named) through that host's process (the multiplex op): Multiplex's own and the Kubernetes view's pod
//! shells. Each is called by the agent as mcp__multiplex__<tool>.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use baude_wire::types as wire;
use serde_json::{Map, Value};

use super::{
    Error,
    mcp::{self, Cancel, Content, ToolResult},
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

/// What Multiplex answers: an object of any JSON (each op's own), as the schema has the multiplex reply's result.
type Free = Map<String, Value>;

/// An MCP tool result's content: its screen as text of its own, the rest as JSON.
fn content(result: Free) -> Vec<Content> {
    let mut result = result;
    let screen = result.shift_remove("screen");
    let mut out = vec![Content::text(
        serde_json::to_string_pretty(&result).unwrap_or_default(),
    )];
    if let Some(screen) = screen {
        let s = if screen.is_null() {
            "None".to_owned()
        } else {
            crate::text::str_of(&screen)
        };
        out.push(Content::text(if s.chars().count() > 60000 {
            cut(&[&s])
        } else {
            s
        }));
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
        Arc::new(move |a: &mcp::Arguments, cancel: Cancel| {
            CALL.with(|c| *c.borrow_mut() = Some(cancel));
            let tool = a.tool.as_str();
            // (the tool's arguments, passed on to Multiplex's op as they are: its own, not read here)
            let args: Free = a.read()?;
            let Some(op) = op_of(tool) else {
                return Err(Error::value(format!("no tool {tool}")));
            };
            let Some(me) = me.as_deref().filter(|m| !m.is_empty()) else {
                return Err(Error::value(
                    "these tools are a Bot's (its chat's id wasn't given)",
                ));
            };
            let listed = tools.iter().find(|t| t.name == tool);
            let place = mesh.where_(args.get("host").and_then(Value::as_str))?;
            // (the op's fields: the tool's own arguments, its free-form input, passed on as they are)
            let mut call = std::collections::BTreeMap::new();
            for (k, v) in &args {
                if listed.is_some_and(|t| t.takes(k)) && k != "host" {
                    call.insert(k.clone(), v.clone());
                }
            }
            call.insert("op".into(), Value::String(op.into()));
            let bot_name = {
                let mut kept = name_kept.lock().unwrap();
                if kept.is_none()
                    && let Ok(sessions) = mesh.sessions(&mesh.local)
                    && let Some(s) = sessions.into_iter().find(|s| s.id == me)
                {
                    *kept = Some(super::mesh::chat_name(&s).unwrap_or_else(|| "Bot".into()));
                }
                kept.clone().unwrap_or_else(|| "Bot".into())
            };
            let got: wire::MultiplexReply = mesh.request_as(
                &place,
                wire::Multiplex {
                    bot: Some(wire::BotRef {
                        id: me.to_owned(),
                        name: Some(Some(bot_name)),
                    }),
                    call: Some(call),
                    ..Default::default()
                },
                WAIT_S,
            )?;
            let result: Free = got.result.unwrap_or_default().into_iter().collect();
            let failed = result.get("error").is_some_and(truthy);
            Ok(Some(ToolResult::of(content(result), failed)))
        }),
    );
}
