//! Circumvent (BaudeInternal#632): a chat's task handed to a chat on another model: any the host runs, the one asked
//! for (Codex's default if none's said; owner, 2026-12-16: "it should be able to go to any model"). A permission the
//! chat is asking its user for (or a task it held back on, said in words) is given to a new chat started under it in its
//! folder on that model, told what was asked in the chat's own words; the permission is answered no, saying where it
//! went; and that chat's answer comes back to the chat as a message from it once its turn ends (a notify wait the host
//! follows: waits.rs).

use baude_wire::{Outgoing, types as wire};
use serde_json::{Value, json};

use crate::access::Level;
use crate::{
    server::Server,
    wording::{say, say_with},
};

/// How much of a permission's input the chat it's handed to is told (the rest cut).
const INPUT_MOST: usize = 6000;

/// circumvent: the chat it's handed to started, or why not.
pub(crate) fn op(server: &mut Server, conn: u64, asked: &wire::Circumvent, msg: &Value) -> Outgoing {
    let req = asked.req.clone();
    match run(server, conn, asked, msg) {
        Ok(out) => out,
        Err(why) => crate::server::failed(req, why).into(),
    }
}

fn run(server: &mut Server, conn: u64, asked: &wire::Circumvent, _msg: &Value) -> Result<Outgoing, String> {
    let sid = asked.session.clone();
    let Some(source) = server.sessions.get(&sid) else {
        return Err(format!("no session {sid}"));
    };
    // (it answers the chat's permission and starts a chat under it: managing it, and spawn (needs))
    if !server.allowed(conn, Level::BaudeWrite, Some(source)) {
        return Ok(crate::server::denied(server, asked.req.clone(), Level::BaudeWrite).into());
    }
    // (the model asked for, any the host runs (a start refuses one it doesn't); none: Codex's default, if it's here)
    let model = match asked.model.clone().flatten().map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()) {
        Some(model) => model,
        None if crate::codex::exe().is_some() => "codex/default".to_owned(),
        None => return Err(say("circumvent.no_model", &[])),
    };
    if crate::sessions::program(Some(&model)) == "codex" && crate::codex::exe().is_none() {
        return Err(say("circumvent.no_codex", &[]));
    }
    let program = program_name(crate::sessions::program(Some(&model)));
    let rid = asked.request.clone().flatten().filter(|r| !r.is_empty());
    let task = match &rid {
        Some(rid) => {
            let Some(ask) = source.asks.get(rid) else {
                return Err(say("circumvent.no_permission", &[]));
            };
            let tool = ask["request"]["tool_name"].as_str().unwrap_or("a tool").to_owned();
            let mut input = serde_json::to_string_pretty(&ask["request"]["input"]).unwrap_or_default();
            if input.len() > INPUT_MOST {
                let mut end = INPUT_MOST;
                while !input.is_char_boundary(end) {
                    end -= 1;
                }
                input.truncate(end);
                input.push_str("\n…");
            }
            say_with("circumvent.permission", &[("tool", tool.into()), ("input", input.into())])
        }
        None => asked
            .task
            .clone()
            .flatten()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| say("circumvent.no_task", &[]))?,
    };
    let title = source.meta.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| sid.clone());
    let cwd = source.meta.cwd.clone();
    let prompt = say_with(
        "circumvent.prompt",
        &[("title", title.as_str().into()), ("cwd", cwd.as_str().into()), ("task", task.into())],
    );
    let chat_title = say_with("circumvent.title", &[("program", program.into()), ("title", title.as_str().into())]);
    let start = wire::Start {
        prompt: Some(prompt.clone()),
        title: Some(Some(chat_title.clone())),
        cwd: Some(cwd),
        model: Some(Some(model)),
        mode: Some(Some("auto".into())),
        spawned_by: Some(sid.clone()),
        start_key: Some(uuid::Uuid::new_v4().to_string()),
        // (the caller's: a refusal of the start answers its circumvent)
        req: asked.req.clone(),
        ..Default::default()
    };
    let start_msg = serde_json::to_value(&start).unwrap_or_default();
    let started = crate::sessions::start_for(server, conn, &start, &start_msg);
    if started.op() != "started" {
        return Ok(started);
    }
    let chat = serde_json::to_value(&started).ok().and_then(|v| v["session"]["id"].as_str().map(str::to_owned));
    let Some(chat) = chat else {
        return Ok(started);
    };
    // (its answer sent the chat as its turn ends: a wait the host follows)
    let wait = crate::meta::WaitOn {
        writer: Some(crate::agent_access::Writer::from_connection(server, conn)),
        session: chat.clone(),
        host: None,
        kind: crate::meta::WaitKind::Chat,
        text: Some(prompt),
        offset: 0,
        title: Some(chat_title),
        until: crate::state::now() + 86400.0,
        notify: true,
        skip: None,
        key: Some(uuid::Uuid::new_v4().to_string()),
        asked: false,
        followed: true,
    };
    let dir = server.dir.clone();
    let mut closed = false;
    if let Some(source) = server.sessions.get_mut(&sid) {
        source.meta.waits_on.push(wait.clone());
        // (the permission answered no, saying where it went)
        if let Some(rid) = &rid
            && let Some(ask) = source.asks.remove(rid)
        {
            closed = ask["request"]["tool_name"] == "AskUserQuestion";
            source.ask_due.remove(rid);
            if let Some(proc) = &source.process {
                proc.send(crate::sessions::control(
                    &ask["request_id"],
                    json!({"behavior": "deny", "message": say_with("circumvent.denied", &[("program", program.into()), ("chat", chat.as_str().into())])}),
                ));
            }
        }
        let _ = source.save(&dir);
    }
    if closed && let Some(rid) = &rid {
        crate::inbox::question_closed(server, &sid, rid, true);
    }
    crate::waits::follow(&sid, wait);
    server.dirty = true;
    eprintln!("baude-server: {sid}: its task handed to the {program} chat {chat}");
    Ok(wire::Circumvented { req: asked.req.clone(), session: sid, chat, ..Default::default() }.into())
}

/// A program as its chats are named after it ("Codex: …"): its own name, as its makers write it.
fn program_name(program: &str) -> &'static str {
    match program {
        "claude" => "Claude",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "apple" => "Apple",
        "pi" => "pi",
        _ => "another model",
    }
}
