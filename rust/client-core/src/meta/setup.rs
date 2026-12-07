//! Setting models up (metaagent's SETUP_TOOLS): what runs models here, Ollama's checked and pruned, an MLX model or
//! an OpenAI-compatible server added (actions, undone as settings are), a model's files found or fetched from another
//! host, Apple's adapter built. What they find and do is Baude's own model code (baudelib.providers, models,
//! modelfiles), run in a Python of its own (setup_helper.py), off the main loop; the user's asked (a Deny / yes card)
//! where they're asked in the Python app.

use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

use serde_json::{Value, json};

use super::{
    agent,
    core::{Answer, Confirmer, Event, MetaCore},
    text::say,
};

const HELPER: &str = include_str!("setup_helper.py");

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": schema})
}

pub fn tools() -> Vec<Value> {
    let models = json!({"type": "array", "items": {"type": "string"}});
    vec![
        tool("local_models", "What runs models here besides Claude's: Ollama (installed, running, its models: window, tools), MLX (pi's models, and MLX models downloaded but not added), Apple's adapter, and the OpenAI-compatible servers.",
            json!({"type": "object", "properties": {}})),
        tool("check_models", "Load Ollama's models (all, if none are named) for a one-token reply each: which are unhealthy, and why. Slow: one at a time.",
            json!({"type": "object", "properties": {"models": models}})),
        tool("prune_models", "Remove Ollama models, by name. The user's asked first; it can't be undone (they'd be downloaded again).",
            json!({"type": "object", "required": ["models"], "properties": {"models": models}})),
        tool("add_mlx_model", "Name a downloaded MLX model (local_models: its repo, or its folder's path) among MLX's models: every one downloaded is listed already, as its folder's named. thinking: it thinks (Qwen3's do); name: as it's listed.",
            json!({"type": "object", "required": ["repo"], "properties": {"repo": {"type": "string"}, "name": {"type": "string"}, "thinking": {"type": "boolean"}}})),
        tool("add_endpoint", "Add an OpenAI-compatible server (LM Studio, llama.cpp, vLLM), once it answers: name, url (to /v1); key_env: the environment variable its key is in; window: its context window.",
            json!({"type": "object", "required": ["name", "url"], "properties": {"name": {"type": "string"}, "url": {"type": "string"}, "key_env": {"type": "string"}, "window": {"type": "integer"}}})),
        tool("model_files", "Where a model's files are: an Ollama model's (its manifest and blobs, in Ollama's models folder) or an MLX model's (its Hugging Face cache snapshot), with their sizes; here, or on host (another host in the mesh, by name). For copying them some other way (rsync, scp) when fetch_model can't.",
            json!({"type": "object", "required": ["model"], "properties": {
                "model": {"type": "string", "description": "Ollama's name (qwen3:4b), or a Hugging Face repo (org/name)"},
                "host": {"type": "string"}, "kind": {"type": "string", "enum": ["ollama", "mlx"]}}})),
        tool("fetch_model", "Copy a model from another host in the mesh to this one, over the mesh (no download from the internet): an Ollama model (one of Ollama's library's: qwen3:4b), which this machine's Ollama pulls from that host's and checks; or an MLX model (its Hugging Face repo), into the Hugging Face cache here. The user's asked first; it copies in the background (local_models says how it's going).",
            json!({"type": "object", "required": ["model", "host"], "properties": {"model": {"type": "string"}, "host": {"type": "string"}, "kind": {"type": "string", "enum": ["ollama", "mlx"]}}})),
        tool("build_apple_adapter", "Build apple-claude, which runs Apple's on-device model (macOS 26.4 or later, with swift). The user's asked first; it builds in the background (local_models: how it went).",
            json!({"type": "object", "properties": {}})),
    ]
}

pub fn names() -> BTreeSet<String> {
    tools().iter().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect()
}

/// fetch_model's copies going and done: {host, model, kind, state, done, total, error}.
fn fetches() -> &'static Mutex<Vec<Value>> {
    static FETCHES: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();
    FETCHES.get_or_init(|| Mutex::new(Vec::new()))
}

/// The helper run for a tool: its answer (the first {"text"}, {"error"} or {"data"} line), the user asked on its
/// way; what it says after that (a fetch's progress, a build's end) followed on a thread of its own.
fn run(name: &str, args: &Value, confirmer: &Confirmer) -> Value {
    let Some(repo) = agent::repo() else {
        return json!({"error": "Baude's checkout isn't here, which sets models up."});
    };
    let python = std::env::var("BAUDE_PYTHON").unwrap_or_else(|_| "python3".into());
    let known = serde_json::to_string(&*fetches().lock().unwrap()).unwrap_or_default();
    let child = Command::new(python)
        .args(["-I", "-c", HELPER, &repo.to_string_lossy(), name, &args.to_string()])
        .env("BAUDE_META_FETCHES", known)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return json!({"error": format!("Its Python didn't start: {e}")}),
    };
    let mut stdin = child.stdin.take();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let answer = loop {
        let Some(Ok(line)) = lines.next() else {
            break json!({"error": "It ended without an answer."});
        };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(text) = msg["ask"].as_str() {
            let yes = confirmer.confirm(text, msg["yes"].as_str().unwrap_or("OK"), None);
            if let Some(s) = stdin.as_mut() {
                let _ = writeln!(s, "{}", if yes { "y" } else { "n" });
                let _ = s.flush();
            }
            continue;
        }
        if msg.get("text").is_some() || msg.get("error").is_some() || msg.get("data").is_some() {
            break msg;
        }
    };
    let fetch = answer.get("fetch").cloned();
    if let Some(f) = fetch.as_ref() {
        let mut list = fetches().lock().unwrap();
        list.retain(|x| !(x["host"] == f["host"] && x["model"] == f["model"]));
        list.push(json!({"host": f["host"], "model": f["model"], "kind": f["kind"], "state": "starting", "done": 0,
            "total": f["total"], "error": null}));
    }
    let events = confirmer.events();
    std::thread::spawn(move || {
        let _keep = stdin;
        for line in lines.map_while(Result::ok) {
            let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(f) = fetch.as_ref() {
                let mut list = fetches().lock().unwrap();
                if let Some(x) = list.iter_mut().find(|x| x["host"] == f["host"] && x["model"] == f["model"]) {
                    if let Some(done) = msg["progress"].as_u64() {
                        x["state"] = json!("copying");
                        x["done"] = json!(done.min(x["total"].as_u64().unwrap_or(done)));
                    }
                    if let Some(state) = msg["state"].as_str() {
                        x["state"] = json!(state);
                        x["error"] = msg["error"].clone();
                        if state == "done" {
                            x["done"] = x["total"].clone();
                        }
                    }
                }
            }
            if let Some(note) = msg["note"].as_str() {
                let _ = events.send(Event::Told(note.to_owned()));
            }
        }
        let _ = child.wait();
    });
    let mut answer = answer;
    if let Some(o) = answer.as_object_mut() {
        o.remove("fetch");
    }
    answer
}

pub fn handle(_core: &mut MetaCore, name: &str, args: &Value) -> Result<Answer, String> {
    let (name, args) = (name.to_owned(), args.clone());
    let asked = args.clone();
    let done: Option<Box<dyn FnOnce(&mut MetaCore, Value) -> Value>> = match name.as_str() {
        "add_mlx_model" => Some(Box::new(move |core: &mut MetaCore, out: Value| {
            let Some(data) = out.get("data") else { return out };
            let (entry, shown) = (data["entry"].clone(), data["shown"].as_str().unwrap_or("").to_owned());
            let redo = json!({"key": "mlx_models", "entry": entry, "present": true});
            if let Err(e) = apply_models(core, &redo) {
                return json!({"error": e});
            }
            let id = core.act(&say("meta_actions.added_mlx", &[("model", &shown)]), "models",
                json!({"key": "mlx_models", "entry": entry, "present": false}), redo, vec![]);
            json!({"text": format!("Added {shown} ({}) to MLX's models (action {id}): it's in the model pickers now. MLX's server loads it when it's first asked.",
                entry["value"].as_str().unwrap_or(""))})
        })),
        "add_endpoint" => Some(Box::new(move |core: &mut MetaCore, out: Value| {
            let Some(data) = out.get("data") else { return out };
            let entry = data["entry"].clone();
            let name = asked["name"].as_str().unwrap_or("").trim().to_owned();
            let redo = json!({"key": "endpoints", "entry": entry, "present": true});
            if let Err(e) = apply_models(core, &redo) {
                return json!({"error": e});
            }
            let id = core.act(&say("meta_actions.added_server", &[("name", &name)]), "models",
                json!({"key": "endpoints", "entry": entry, "present": false}), redo, vec![]);
            let models: Vec<String> = data["models"].as_array().into_iter().flatten().take(12).filter_map(|m| m.as_str().map(str::to_owned)).collect();
            json!({"text": format!("Added {name} at {} (action {id}); its models: {}. It's a provider in the pickers now.",
                entry["url"].as_str().unwrap_or(""), if models.is_empty() { "none yet".to_owned() } else { models.join(", ") })})
        })),
        _ => None,
    };
    Ok(Answer::Later { work: Box::new(move |c: &Confirmer| run(&name, &args, c)), done })
}

/// An MLX model or a server added or taken away (settings.json's mlx_models or endpoints), whatever else is there.
pub fn apply_models(core: &mut MetaCore, data: &Value) -> Result<(), String> {
    let key = data["key"].as_str().unwrap_or("");
    let field = if key == "mlx_models" { "value" } else { "id" };
    let entry = &data["entry"];
    let st = core.settings.current();
    let mut now: Vec<Value> = st.0.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    now.retain(|x| x.is_object() && x[field] != entry[field]);
    if data["present"] == true {
        now.push(entry.clone());
    }
    let mut map = serde_json::Map::new();
    map.insert(key.to_owned(), Value::Array(now));
    core.settings.update(map).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn helper_parses() {
        let ok = std::process::Command::new("python3")
            .args(["-I", "-c", "import ast,sys; ast.parse(sys.stdin.read())"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin.take().unwrap().write_all(super::HELPER.as_bytes())?;
                c.wait()
            });
        if let Ok(status) = ok {
            assert!(status.success());
        }
    }
}
