//! A chat's own tools (baudelib/chattools.py): every chat's agent has them, for what's the chat's alone: Auto-fix for
//! its pull request, the Inbox's asks it raises itself (ask_user, revise_ask, reply_ask, withdraw_ask, read_ask), and
//! the Shared docs. Each call is a request of the chat's host process, which does the work; an ask's pictures given as
//! files are read here, on the chat's host, as its agent would. Each is called as mcp__chat__<tool>.

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{io::Read, path::PathBuf};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};

use super::{
    Error, field,
    mesh::{Mesh, serve_tools},
};
use crate::state::{expand, text, truthy};

const NAME: &str = "chat";
pub(crate) const WAIT_MAX_S: i64 = 600;
const PICTURE_MAX: usize = 20_000_000;
const TOOLS: &str = super::lists::CHAT;
const SHARED: &str = "shared";

type R<T> = Result<T, Error>;

struct Chat {
    me: Option<String>,
    mesh: Mesh,
}

fn picked(got: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|k| ((*k).to_owned(), got.get(*k).cloned().unwrap_or(Value::Null)))
            .collect(),
    )
}

/// Has a Shared notebook anything in it: a page besides Home, or Home with words in it (shared.has_pages).
fn has_pages(entries: &Value, home: &str) -> bool {
    entries.as_array().into_iter().flatten().any(|e| {
        !truthy(&e["directory"])
            && e["path"]
                .as_str()
                .is_some_and(|p| p.ends_with(".md") && p != "Home.md")
    }) || !home.trim().is_empty()
}

impl Chat {
    fn mine(&self) -> R<&str> {
        self.me
            .as_deref()
            .filter(|m| !m.is_empty())
            .ok_or_else(|| Error::value("these tools are a chat's (its id wasn't given)"))
    }

    fn autofix(&self, a: &Value) -> R<Value> {
        let me = self.mine()?;
        let mut msg = json!({"op": "autofix", "session": me});
        if let Some(on) = a["on"].as_bool() {
            msg["on"] = json!(on);
        }
        let got = self.mesh.request(&self.mesh.local, msg, 90.0)?;
        Ok(json!({"autofix": got.get("autofix").cloned().unwrap_or(Value::Null)}))
    }

    /// Where the Shared notebook's kept: this host if its own has pages, else the first other that has.
    fn keeper(&self) -> R<super::client::Where> {
        for (_, _, place) in self.mesh.places(None)? {
            let listed = self.mesh.request(
                &place,
                json!({"op": "bot_docs", "session": SHARED, "action": "list"}),
                30.0,
            );
            let home = listed.and_then(|l| {
                self.mesh
                    .request(&place, json!({"op": "bot_docs", "session": SHARED, "action": "read", "path": "Home.md"}), 30.0)
                    .map(|h| (l, h))
            });
            let Ok((listed, home)) = home else { continue };
            let home_text = if truthy(&home["text"]) {
                crate::text::str_of(&home["text"])
            } else {
                String::new()
            };
            if has_pages(&listed["entries"], &home_text) {
                return Ok(place);
            }
        }
        Ok(self.mesh.local.clone())
    }

    fn shared_docs(&self, a: &Value) -> R<Value> {
        let action = text(&a["action"])
            .filter(|x| matches!(*x, "list" | "read" | "write"))
            .ok_or_else(|| Error::value("action is list, read or write"))?;
        let mut msg = json!({"op": "bot_docs", "session": SHARED, "action": action});
        if action != "list" {
            if !truthy(&a["path"]) {
                return Err(Error::value("which page? (path)"));
            }
            msg["path"] = a["path"].clone();
        }
        if action == "write" {
            msg["text"] = if truthy(&a["text"]) {
                a["text"].clone()
            } else {
                json!("")
            };
        }
        let got = self.mesh.request(&self.keeper()?, msg, 30.0)?;
        Ok(match action {
            "list" => json!({"pages": got["entries"].as_array().into_iter().flatten()
                .filter(|e| !truthy(&e["directory"]) && e["path"].as_str().is_some_and(|p| p.ends_with(".md")))
                .map(|e| e["path"].clone()).collect::<Vec<_>>()}),
            "write" => {
                json!({"path": got.get("path").cloned().unwrap_or(Value::Null), "proposed": true})
            }
            _ => picked(&got, &["path", "text"]),
        })
    }

    fn wait(&self, ask: &Value, wait_s: &Value) -> R<Value> {
        let wait_s = match wait_s {
            Value::Number(n) => n
                .as_i64()
                .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
                .unwrap_or(0),
            Value::String(s) => crate::text::parse_int(s).unwrap_or(0),
            Value::Bool(b) => *b as i64,
            _ => 0,
        }
        .clamp(0, WAIT_MAX_S);
        let got = self.mesh.request(
            &self.mesh.local,
            json!({"op": "inbox_wait", "session": self.me, "ask": ask, "timeout": wait_s}),
            wait_s as f64 + 30.0,
        )?;
        Ok(picked(&got, &["ask", "status", "answer", "version"]))
    }

    /// This chat's folder on its host, as its host lists it now.
    fn folder(&self) -> Option<String> {
        let me = self.me.as_deref()?;
        self.mesh
            .sessions(&self.mesh.local)
            .ok()?
            .into_iter()
            .find(|s| s["id"] == me)
            .and_then(|s| s["cwd"].as_str().map(str::to_owned))
    }

    fn ask_fields(&self, a: &Value) -> R<Map<String, Value>> {
        let mut out = Map::new();
        for k in ["title", "body", "buttons", "form"] {
            if a.get(k).is_some_and(|v| !v.is_null()) {
                out.insert(k.into(), a[k].clone());
            }
        }
        if let Some(buttons) = out.get_mut("buttons").and_then(Value::as_array_mut) {
            for b in buttons.iter_mut() {
                if b.is_string() {
                    *b = json!({"label": b.clone()});
                }
            }
        }
        if a.get("pictures").is_some_and(|v| !v.is_null()) {
            let Some(pictures) = a["pictures"].as_array() else {
                return Err(Error::value(
                    "pictures is a list: each {name, path} or {name, data}",
                ));
            };
            let mut base: Option<String> = None;
            let mut list = Vec::new();
            for p in pictures {
                list.push(picture(p, &mut || {
                    if base.is_none() {
                        base = Some(self.folder().unwrap_or_else(|| {
                            std::env::current_dir()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned()
                        }));
                    }
                    base.clone().unwrap()
                })?);
            }
            out.insert("pictures".into(), json!(list));
        }
        Ok(out)
    }

    fn ask_user(&self, a: &Value) -> R<Value> {
        let mut msg = json!({"op": "inbox_raise", "session": self.mine()?});
        for (k, v) in self.ask_fields(a)? {
            msg[k] = v;
        }
        let got = self.mesh.request(&self.mesh.local, msg, 60.0)?;
        let mut out = json!({"ask": field(&got, "ask")?, "version": got.get("version").cloned().unwrap_or(Value::Null), "status": "waiting"});
        if truthy(&a["wait_s"]) {
            for (k, v) in self.wait(&got["ask"], &a["wait_s"])?.as_object().unwrap() {
                out[k] = v.clone();
            }
        }
        Ok(out)
    }

    fn revise_ask(&self, a: &Value) -> R<Value> {
        self.mine()?;
        let mut msg =
            json!({"op": "inbox_revise", "ask": a.get("ask").cloned().unwrap_or(Value::Null)});
        for (k, v) in self.ask_fields(a)? {
            msg[k] = v;
        }
        let got = self.mesh.request(&self.mesh.local, msg, 60.0)?;
        let mut out = json!({"ask": field(&got, "ask")?, "version": got.get("version").cloned().unwrap_or(Value::Null)});
        if truthy(&got["answered"]) {
            out["answered"] = got["answered"].clone();
        }
        Ok(out)
    }

    fn reply_ask(&self, a: &Value) -> R<Value> {
        self.mine()?;
        let text = if truthy(&a["text"]) {
            a["text"].clone()
        } else {
            json!("")
        };
        let got = self.mesh.request(&self.mesh.local, json!({"op": "inbox_thread_reply", "ask": a.get("ask").cloned().unwrap_or(Value::Null), "text": text}), 30.0)?;
        Ok(json!({"ask": field(&got, "ask")?, "status": "waiting"}))
    }

    fn withdraw_ask(&self, a: &Value) -> R<Value> {
        let got = self.mesh.request(
            &self.mesh.local,
            json!({"op": "inbox_withdraw", "session": self.mine()?, "ask": a.get("ask").cloned().unwrap_or(Value::Null)}),
            30.0,
        )?;
        Ok(json!({"ask": field(&got, "ask")?, "status": "withdrawn"}))
    }

    fn read_ask(&self, a: &Value) -> R<Value> {
        self.mine()?;
        self.wait(&a.get("ask").cloned().unwrap_or(Value::Null), &a["wait_s"])
    }
}

/// A picture as the tools give it ({name, path} or {name, data}) as the host takes it ({name, data}).
fn picture(p: &Value, base: &mut dyn FnMut() -> String) -> R<Value> {
    let p = if p.is_string() {
        json!({"path": p})
    } else {
        p.clone()
    };
    if !p.is_object() {
        return Err(Error::value("a picture is {name, path} or {name, data}"));
    }
    let path_text = if truthy(&p["path"]) {
        crate::text::str_of(&p["path"])
    } else {
        String::new()
    };
    let name = if truthy(&p["name"]) {
        crate::text::str_of(&p["name"])
    } else {
        path_text.rsplit('/').next().unwrap_or_default().to_owned()
    };
    if let Some(data) = p["data"].as_str().filter(|d| !d.is_empty()) {
        let data = if data.starts_with("data:") && data.contains(',') {
            data.split_once(',').unwrap().1
        } else {
            data
        };
        return Ok(json!({"name": name, "data": data.split_whitespace().collect::<String>()}));
    }
    let Some(path) = p["path"].as_str().filter(|x| !x.is_empty()) else {
        let who = if name.is_empty() { "a picture" } else { &name };
        return Err(Error::value(format!("{who}: give its path or its data")));
    };
    let path = expand(path);
    let path = if path.is_absolute() {
        path
    } else {
        PathBuf::from(base()).join(path)
    };
    let read = || -> std::io::Result<Result<Vec<u8>, String>> {
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true);
        #[cfg(unix)]
        opts.custom_flags(libc::O_NONBLOCK);
        let mut f = opts.open(&path)?;
        if !f.metadata()?.is_file() {
            return Ok(Err(format!("{name}: not a regular file")));
        }
        let mut data = Vec::new();
        (&mut f)
            .take(PICTURE_MAX as u64 + 1)
            .read_to_end(&mut data)?;
        if data.len() > PICTURE_MAX {
            return Ok(Err(format!("{name}: larger than {PICTURE_MAX} bytes")));
        }
        Ok(Ok(data))
    };
    match read() {
        Ok(Ok(data)) => Ok(json!({"name": name, "data": STANDARD.encode(data)})),
        Ok(Err(why)) => Err(Error::value(why)),
        Err(e) => {
            let said = e.to_string();
            Err(Error::value(format!(
                "{name}: {}",
                said.split(" (os error ").next().unwrap_or_default()
            )))
        }
    }
}

pub(crate) fn serve(me: Option<String>, socket: Option<PathBuf>) {
    let chat = Chat {
        me: me.clone(),
        mesh: Mesh::new(me, socket, false, None),
    };
    serve_tools(
        NAME,
        super::mcp::listed(TOOLS, None),
        move |name, a| match name {
            "autofix" => chat.autofix(a),
            "shared_docs" => chat.shared_docs(a),
            "ask_user" => chat.ask_user(a),
            "revise_ask" => chat.revise_ask(a),
            "reply_ask" => chat.reply_ask(a),
            "withdraw_ask" => chat.withdraw_ask(a),
            _ => chat.read_ask(a),
        },
    );
}
