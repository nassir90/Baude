use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::constants;
use serde_json::{Value, json};

use baude_wire::{Outgoing, Request, types as wire};
use wire::ChatQueue;

use crate::access::Level;
use crate::filelines::FileLines;
use crate::{
    agent_access::{self, Writer},
    meta::SessionMeta,
    agent::{self, Agent, Event},
    agentmsg::{Held, input::{ToAgent, Wanted}, out::{Answer, Applied, Decision, Out, RpcId}},
    bot, given,
    mesh::{clean_sender, relay_sender},
    server::{Server, denied, req_of},
    state::*,
};

#[derive(Debug)]
enum Failure {
    Value(String),
    Io(io::Error),
    Reply(Outgoing),
    /// A chat's folder that's gone and couldn't be made again (worktree.rs).
    Gone(crate::worktree::Gone),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The key a permission an agent asked for is held by: its request id, text as it is, a number (Codex's) as its digits.
pub(crate) fn ask_key(rid: &Option<RpcId>) -> Option<String> {
    rid.as_ref().map(RpcId::key)
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::Value(message.into())
}

/// An error reply to the request numbered req.
fn fail_out(req: crate::server::Req, detail: impl Into<String>) -> Outgoing {
    crate::server::failed(req, detail).into()
}

fn failure(msg: &Value, issue: Failure) -> Outgoing {
    match issue {
        Failure::Value(detail) => fail_out(req_of(msg), detail),
        Failure::Io(issue) => fail_out(req_of(msg), os_text(&issue, None)),
        Failure::Reply(reply) => reply,
        Failure::Gone(gone) => Outgoing::from(crate::worktree::refused(crate::server::req_of(msg), &gone)),
    }
}


/// A chat of Claude Code's here the host lists only taken up as one of its own, as starting it with adopt does, in its
/// own folder; one the host has already, or doesn't know, is left. What's said if it's refused.
pub(crate) fn taken_up(server: &mut Server, conn: u64, sid: &str, msg: &Value) -> Option<Outgoing> {
    if server.sessions.contains_key(sid) {
        return None;
    }
    let (listing, _) = crate::plain_chats::listed(sid)?;
    // (taking it up writes: only for one who may write here; titled and grouped as it was listed, Desktop's still
    // marked as Desktop's)
    if !server.allowed(conn, Level::BaudeWrite, None) {
        return Some(Outgoing::from(denied(server, req_of(msg), Level::BaudeWrite)));
    }
    let adopt = wire::Start {
        adopt: Some(sid.to_owned()),
        cwd: listing.cwd.clone().flatten(),
        title: Some(listing.title.clone().flatten()),
        group: Some(listing.group.clone().flatten()),
        ..Default::default()
    };
    if let Err(e) = start(server, conn, &adopt, msg) {
        return Some(failure(msg, e));
    }
    if let Some(taken) = server.sessions.get_mut(sid) {
        taken.meta.desktop = listing.desktop == Some(true);
        // Adoption resumes the existing transcript, retaining its sidebar parent.
        taken.meta.fork_from = listing.fork_from.clone().flatten();
        let _ = taken.save(&server.dir);
    }
    crate::plain_chats::forget(sid);
    None
}

pub(crate) fn handle(server: &mut Server, conn: u64, request: &Request, msg: &Value) -> Option<Outgoing> {
    match request {
        Request::Start(s) => return Some(start(server, conn, s, msg).unwrap_or_else(|e| failure(msg, e))),
        Request::ReadFile(asked) => return read_file(server, conn, asked),
        Request::Circumvent(c) => return Some(crate::circumvent::op(server, conn, c, msg)),
        _ => {}
    }
    let Some(sid) = request.session() else {
        // (a request no module here takes, past the dispatch's: one this host doesn't do)
        return Some(Outgoing::from(crate::server::refusal(
            req_of(msg),
            wire::ErrorCode::UnsupportedOperation,
            "unsupported operation",
            format!("no op {} here", request.op()),
        )));
    };
    if !crate::state::is_id(sid) {
        return Some(fail_out(req_of(msg), format!("no session {sid}")));
    }
    // (a chat of Claude Code's here the host lists only: read as it is; anything else takes it up first)
    if !server.sessions.contains_key(sid)
        && let Some((listing, path)) = crate::plain_chats::listed(sid)
    {
        let reads = matches!(
            request,
            Request::Attach(_) | Request::Detach(_) | Request::Transcript(_) | Request::Subagents(_) | Request::ChatSize(_)
        );
        if reads {
            // (its files are the machine's, not Baude's: as the listing has it)
            if !server.allowed(conn, Level::HostRead, None) {
                return Some(Outgoing::from(denied(server, req_of(msg), Level::HostRead)));
            }
            return Some(match request {
                Request::Attach(_) => Outgoing::from(wire::Attached {
                    req: Some(request.req().cloned()),
                    session: Some(listing),
                    ..Default::default()
                }),
                _ => {
                    let mut temp = Session::default();
                    temp.meta.id = sid.to_owned();
                    temp.meta.path = Some(path.to_string_lossy().into_owned());
                    let mut deleted = false;
                    session_request(server, conn, request, msg, &mut temp, &mut deleted)
                        .unwrap_or_else(|e| Some(failure(msg, e)))?
                }
            });
        }
    }
    if let Some(refused) = taken_up(server, conn, sid, msg) {
        return Some(refused);
    }
    let Some(mut session) = server.sessions.remove(sid) else {
        return Some(fail_out(req_of(msg), format!("no session {sid}")));
    };
    if session.deleting.is_some() {
        server.sessions.insert(sid.to_owned(), session);
        return Some(fail_out(req_of(msg), format!("session {sid} is being deleted")));
    }
    let mut deleted = false;
    let result = session_request(server, conn, request, msg, &mut session, &mut deleted)
        .unwrap_or_else(|e| Some(failure(msg, e)));
    if !deleted {
        server.sessions.insert(sid.to_owned(), session);
    }
    match request {
        Request::Archive(_) if result.as_ref().is_some_and(|r| r.op() == "archived") => {
            crate::inbox::chat_gone(server, sid, false)
        }
        Request::Delete(_) if result.as_ref().is_some_and(|r| r.op() == "deleted") => {
            crate::apptools::end(server, sid);
            crate::inbox::chat_gone(server, sid, true)
        }
        _ => {}
    }
    result
}

fn display(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| crate::text::json_str(value))
}

/// The program a model runs on: claude, codex, antigravity, apple, or pi (models::model_program also knows the MLX
/// models in this machine's folder).
pub(crate) fn program(model: Option<&str>) -> &'static str {
    let Some(model) = model else {
        return "claude";
    };
    if matches!(model, "opus" | "sonnet" | "haiku" | "fable") || model.starts_with("claude-") {
        return "claude";
    }
    if let Some(rest) = model.strip_prefix("agent/")
        && let Some((member, inner)) = rest.split_once('/')
        && !member.is_empty()
        && !inner.is_empty()
    {
        return if inner == "apple" { "apple" } else { "pi" };
    }
    if model.starts_with("codex/") {
        "codex"
    } else if model.starts_with("antigravity/") {
        "antigravity"
    } else if model == "apple" {
        "apple"
    } else if crate::models::SERVED.iter().any(|p| model.starts_with(p)) || model.starts_with("mlx-") {
        "pi"
    } else {
        "claude"
    }
}

pub(crate) fn can_run(server: &Server, model: Option<&str>) -> bool {
    // (another member's, run there: while it's in the mesh)
    if let Some((member, _)) = crate::models::proxied(model) {
        return server.mesh.view(server).members.iter().flatten().any(|m| m.id == member);
    }
    match program(model) {
        // (Claude's: always: one with no claude here starts, and its turn says what's missing)
        "claude" => true,
        "codex" => crate::codex::exe().is_some(),
        // (agy here isn't every Antigravity model: one it lists, (none listed: agy here gone))
        "antigravity" => {
            crate::antigravity::exe().is_some()
                && (model == Some("antigravity/default") || {
                    let listed = crate::antigravity::catalog(None);
                    listed.is_empty() || listed.iter().any(|m| model == Some(m.value.as_str()))
                })
        }
        // (one Ollama or an endpoint serves, with pi here; one of this machine's providers' models, or
        // one the host lists, as found now)
        _ => model.is_some_and(|m| crate::agentproxy::can_run_here(m) || listed(server, m)),
    }
}

fn listed(server: &Server, model: &str) -> bool {
    server.claude_models().iter().any(|m| m.value == model)
}

/// Whether a model's program takes a message mid-turn.
pub(crate) fn steers(model: Option<&str>) -> bool {
    program(model) != "apple"
}

fn failure_said(issue: Failure) -> String {
    match issue {
        Failure::Value(detail) => detail,
        Failure::Io(issue) => os_text(&issue, None),
        Failure::Reply(reply) => reply.to_json()["error"].as_str().unwrap_or_default().to_owned(),
        Failure::Gone(gone) => gone.said,
    }
}

/// What the host itself gives a chat: value, from sender.
pub(crate) fn take_input(
    server: &mut Server,
    sid: &str,
    value: Value,
    sender: Option<baude_wire::types::Sender>,
) -> Result<(), String> {
    let Some(mut session) = server.sessions.remove(sid) else {
        return Err(format!("no session {sid}"));
    };
    let sender = sender.map(|s| crate::mesh::clean_sender(&crate::mesh::SenderGiven::from(&s)));
    let result = input(
        server,
        0,
        &json!({"_sender": sender}),
        &mut session,
        value,
        false,
    );
    server.sessions.insert(sid.to_owned(), session);
    result.map_err(failure_said)
}

/// take_input's text, or, where the chat's subscription is out, kept in its queue till it's back, as writer's: whether
/// it waits there.
pub(crate) fn take_or_wait(
    server: &mut Server,
    sid: &str,
    id: String,
    text: &str,
    sender: Option<wire::Sender>,
    writer: Writer,
) -> Result<bool, String> {
    if server.sessions.get(sid).is_some_and(|s| queue_paused(&server.dir, s)) {
        let mut session = server.sessions.remove(sid).unwrap();
        let kept = put_off(server, &mut session, id, text, sender, writer);
        server.sessions.insert(sid.to_owned(), session);
        return kept.map(|()| true).map_err(|issue| os_text(&issue, None));
    }
    take_input(server, sid, ToAgent::user(id, text).line(), sender).map(|()| false)
}

/// A session the host starts itself (an Inbox ask's model's): Err with what went wrong.
pub(crate) fn start_from_host(server: &mut Server, s: &wire::Start) -> Result<(), String> {
    let msg = serde_json::to_value(s).unwrap_or_default();
    start(server, 0, s, &msg).map(drop).map_err(failure_said)
}

fn model_unavailable(server: &Server, model: Option<&str>) -> Failure {
    invalid(format!(
        "{} can't run {}: it, or its program, isn't here",
        server.name(),
        model.unwrap_or("the default model")
    ))
}

pub(crate) struct PendingMode {
    route: String,
    mode: String,
    superseded: bool,
    save_for_next_launch: bool,
    /// An earlier Bypass was accepted, but this request may replace it.
    bypass_accepted: bool,
}

const BYPASS: &str = "bypassPermissions";

/// Cancel a saved Bypass immediately. If the running process or the host
/// exits before answering, the next launch must still take the safer choice.
fn prepare_mode(session: &mut Session, mode: String) {
    let saved = session.meta.next_permission_mode.take();
    if session.process.as_ref().is_none_or(|proc| proc.stopping) {
        session.pending_modes.clear();
        session.meta.mode = Some(mode);
        return;
    }
    let active_bypass = session.meta.mode.as_deref() == Some(BYPASS);
    let leaving_bypass = active_bypass || saved.as_deref() == Some(BYPASS)
        || session.pending_modes.iter().any(|change| change.mode == BYPASS);
    if leaving_bypass && (safe_mode(Some(&mode)) || active_bypass && matches!(mode.as_str(), "auto" | "dontAsk")) {
        session.meta.next_permission_mode = Some(mode);
    }
}

/// A stopped agent has no active mode to preserve. Also called before
/// launch after a host restart and before translating modes across models.
pub(crate) fn apply_safer_mode(session: &mut Session) {
    if session.meta.next_permission_mode.as_deref().is_some_and(|mode| mode != BYPASS) {
        let mode = session.meta.next_permission_mode.take();
        session.meta.mode = mode;
    }
}

fn local_claude(model: Option<&str>) -> bool {
    crate::models::proxied(model).is_none() && crate::models::model_program(model) == "claude"
}

/// A saved choice belongs to the local Claude launch that refused it.
/// Never revive it when a chat comes back from a different provider.
pub(crate) fn cancel_incompatible_mode(server: &Server, session: &mut Session) -> bool {
    if session.meta.next_permission_mode.as_deref() == Some(BYPASS) && !local_claude(session.meta.model.as_deref()) {
        session.meta.next_permission_mode = None;
        let note = crate::wording::say("chat_header.mode_cancelled", &[]);
        server.session_event(session, crate::server::own(session.session_id(),
            &Out::Stderr { subtype: Some("mode_cancelled"), text: note }), false, None);
        return true;
    }
    false
}

/// A failed spawn must leave both the old mode and the saved choice intact.
fn launch_local<T, E>(session: &mut Session, deferred: bool, spawn: impl FnOnce(&Session) -> Result<T, E>) -> Result<T, E> {
    if !deferred {
        return spawn(session);
    }
    let previous = session.meta.mode.replace("bypassPermissions".into());
    let result = spawn(session);
    if result.is_ok() {
        session.meta.next_permission_mode = None;
    } else {
        session.meta.mode = previous;
    }
    result
}

pub(crate) fn cancel_routes(session: &mut Session, mut reply: impl FnMut(u64, wire::Claude)) {
    apply_safer_mode(session);
    session.pending_modes.clear();
    for (conn, request_id) in std::mem::take(&mut session.routes).into_values() {
        reply(conn, crate::server::own(session.session_id(),
            &Out::refused(request_id, crate::wording::say("host_errors.agent_replaced", &[]))));
    }
}

fn request_mode(pending: &mut Vec<PendingMode>, route: String, mode: String, save_for_next_launch: bool) {
    if let Some(previous) = pending.last_mut() {
        previous.superseded = true;
    }
    pending.push(PendingMode { route, mode, superseded: false, save_for_next_launch, bypass_accepted: false });
}

/// Apply only an acknowledged mode. An older success can never replace a
/// newer success or grant waiting permissions after another choice was made.
fn finish_mode(session: &mut Session, route: &str, accepted: bool, error: Option<&str>) -> bool {
    let Some(index) = session.pending_modes.iter().position(|change| change.route == route) else {
        return false;
    };
    let change = session.pending_modes.remove(index);
    let approved = if accepted { change.mode == BYPASS } else { change.bypass_accepted };
    if !accepted {
        // Only this specific Claude launch constraint permits deferral. In
        // particular a policy denial must never elevate the next process.
        if change.save_for_next_launch && !change.superseded && change.mode == BYPASS
            && local_claude(session.meta.model.as_deref())
            && error == Some("Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions")
        {
            session.meta.next_permission_mode = Some(BYPASS.into());
            return true;
        }
    } else {
        session.pending_modes.drain(..index);
        if !change.superseded || session.meta.next_permission_mode.as_ref() == Some(&change.mode) {
            session.meta.next_permission_mode = None;
        }
        session.meta.mode = Some(change.mode);
    }
    // A superseded Bypass can still be the last confirmed mode when
    // every newer choice was refused. Wait for those answers first.
    if approved {
        if let Some(newer) = session.pending_modes.first_mut() {
            newer.bypass_accepted = true;
        } else {
            allow_waiting(session);
        }
    }
    accepted
}

/// Every tool permission the chat's agent waits on allowed, as it was asked (its questions, AskUserQuestion, still
/// the user's to answer). Whether any was.
fn allow_waiting(session: &mut Session) -> bool {
    let Some(proc) = session.process.as_ref().filter(|p| !p.stopping) else {
        return false;
    };
    let waiting: Vec<String> = session
        .asks
        .iter()
        .filter(|(_, ask)| !ask.question())
        .map(|(rid, _)| rid.clone())
        .collect();
    for rid in &waiting {
        if let Some(ask) = session.asks.remove(rid) {
            proc.send(Out::decided(ask.id, ask.asked.allowed()).line());
        }
        session.ask_due.remove(rid);
    }
    !waiting.is_empty()
}

/// How much a permission mode lets an agent do without asking, least first.
fn mode_rank(mode: &str) -> u8 {
    match mode {
        "plan" => 0,
        "default" => 1,
        "acceptEdits" => 2,
        "auto" => 3,
        "dontAsk" => 4,
        "bypassPermissions" => 5,
        _ => 1,
    }
}

fn mode(program: &str, requested: &str) -> String {
    match (program, requested) {
        ("codex", "bypassPermissions" | "auto") => requested.to_owned(),
        ("codex", "acceptEdits") => "auto".into(),
        ("codex", _) => "default".into(),
        (_, mode) => mode.to_owned(),
    }
}

fn environment(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .filter(|(name, val)| !name.is_empty() && !name.contains(['\0', '=']) && !val.contains('\0'))
        .map(|(name, val)| (name.clone(), val.clone()))
        .collect()
}


/// A chat started for another module of the host's (circumvent's): its started, or what refused it.
pub(crate) fn start_for(server: &mut Server, conn: u64, s: &wire::Start, msg: &Value) -> Outgoing {
    start(server, conn, s, msg).unwrap_or_else(|e| failure(msg, e))
}

/// Does a start ask for more than Baude Write gives: anything that would loosen what contains its agent, or have it act
/// as this machine's user? Every field is named, so one added to the wire doesn't build here till it's been thought of.
fn widens(s: &wire::Start) -> bool {
    let wire::Start {
        env, allowed_tools, ask_default, mode, browser_profile, account, bot,
        // (a chat of the CLI's own taken up: judged where it is, before this)
        adopt: _,
        // (folders: each looked at as it's launched, by policy::launch, as its own is)
        cwd: _, add_dirs: _,
        // (another chat's: judged by that chat; a task's run, by its token)
        fork_from: _, spawned_by: _, bot_of: _, task_run: _,
        // (its starter's own words, tools their own app runs, and less of what it could do)
        prompt: _, system: _, app_tools: _, disallowed_tools: _,
        model: _, fast: _, effort: _, group: _, title: _, attach: _, answers: _, ask_timeout: _, draft: _, ephemeral: _,
        start_key: _, grace: _, as_meta: _, r#as: _, op: _, req: _, trace: _,
    } = s;
    env.as_ref().is_some_and(|e| !e.is_empty())
        || allowed_tools.as_ref().is_some_and(|t| !t.is_empty())
        || *ask_default == Some(wire::StartAskDefault::Allow)
        || !matches!(mode.clone().flatten().as_deref(), None | Some("" | "default" | "manual" | "plan" | "acceptEdits"))
        // (signed in as this machine's user)
        || browser_profile.is_some()
        || account.as_ref().is_some_and(|a| !a.is_empty())
        || bot.is_some()
}

fn start(server: &mut Server, conn: u64, s: &wire::Start, msg: &Value) -> Result<Outgoing, Failure> {
    let req = Some(s.req.clone().flatten());
    let model_given = s.model.clone().flatten().filter(|m| !m.is_empty());
    let mode_given = s.mode.clone().flatten().filter(|m| !m.is_empty());
    let title = s.title.clone().flatten().filter(|t| !t.is_empty());
    let effort = s.effort.clone().flatten().filter(|e| !e.is_empty());
    let group = s.group.clone().flatten().or_else(|| server.identity.group.clone());
    let env = s.env.as_ref().map(environment).unwrap_or_default();
    if let Some(adopt) = &s.adopt {
        if !crate::state::is_id(adopt) {
            return Err(invalid(format!("not a session's id: {adopt:?}")));
        }
        let sid = adopt.as_str();
        if let Some(session) = server.sessions.get(sid)
            && !server.allowed(conn, Level::BaudeWrite, Some(session))
        {
            return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::BaudeWrite))));
        }
        // (one of the CLI's own taken up, or given an environment: with this machine's user's own rights)
        if (s.env.is_some() || !server.sessions.contains_key(sid)) && !server.allowed(conn, Level::HostWrite, None) {
            return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::HostWrite))));
        }
        if !server.sessions.contains_key(sid) {
            let path = find_transcript(sid).ok_or_else(|| invalid(format!("no conversation {adopt} here to take up")))?;
            let cwd = folder(s.cwd.as_deref().filter(|c| !c.is_empty()).unwrap_or("~"))?;
            if !can_run(server, model_given.as_deref()) {
                return Err(model_unavailable(server, model_given.as_deref()));
            }
            let stat = fs::metadata(&path)?;
            let said = stat.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            let desktop = crate::plain_chats::listed(sid).is_some_and(|(l, _)| l.desktop == Some(true));
            if desktop && crate::desktopchats::active(stat.len(), said, None, now()) {
                return Err(invalid(crate::wording::say("host_errors.active_elsewhere", &[])));
            }
            let meta = SessionMeta {
                id: sid.to_owned(),
                cwd: cwd.to_string_lossy().into_owned(),
                model: model_given.clone(),
                profiles: [("claude".to_owned(), String::new())].into(),
                effort,
                mode: Some(mode(program(model_given.as_deref()), mode_given.as_deref().unwrap_or("default"))),
                group,
                title,
                prompt: Some(String::new()),
                created: now(),
                path: Some(path.to_string_lossy().into_owned()),
                desktop,
                written: desktop.then_some(stat.len()),
                said: Some(said),
                ask_default: Some("deny".into()),
                operator: crate::access::operator_of(server, conn),
                ..Default::default()
            };
            let session = Session { meta: meta.into(), ..Session::default() };
            session.save(&server.dir)?;
            server.sessions.insert(sid.to_owned(), session);
        }
        let session = server.sessions.get_mut(sid).unwrap();
        if s.env.is_some() {
            session.environment = env;
        }
        server.dirty = true;
        return Ok(Outgoing::from(wire::Started {
            req,
            session: Some(crate::bot::listing_to(server, conn, &server.sessions[sid])),
            ..Default::default()
        }));
    }

    // (sent again by whoever sent it, never told it was started: the chat it started. BaudeInternal#743)
    if let Some(key) = s.start_key.as_deref().filter(|k| crate::state::is_id(k)) {
        let asks = server.connections[&conn].origin.as_ref().map(|o| o.member.as_str());
        let started = server.sessions.values().find(|c| {
            c.meta.start_key.as_deref() == Some(key) && c.deleting.is_none()
                && c.meta.started_by.as_ref().map(|by| by.id.as_str()) == asks
        });
        if let Some(chat) = started {
            return Ok(Outgoing::from(wire::Started { req, session: Some(crate::bot::listing_to(server, conn, chat)), ..Default::default() }));
        }
    }

    let fork = s.fork_from.as_deref().filter(|f| !f.is_empty());
    let origin = fork.and_then(|sid| server.sessions.get(sid));
    if let Some(origin) = origin
        && !server.allowed(conn, Level::BaudeRead, Some(origin))
    {
        return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::BaudeRead))));
    }
    let ephemeral = s.ephemeral == Some(true);
    // Starting a chat needs Baude Write. Somebody a chat's shared with to ask may start only a copy of it that answers.
    let asks = !server.allowed(conn, Level::BaudeWrite, None);
    if asks && !(ephemeral && origin.is_some_and(|o| server.right(conn, o) >= crate::access::Right::Ask)) {
        return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::BaudeWrite))));
    }
    let mut source = origin;
    if let Some(fork) = fork {
        match origin {
            Some(o) if ephemeral && o.transcript(&server.dir).is_none() => source = None,
            Some(o) if !o.keeps_transcript() && o.transcript(&server.dir).is_some() => {}
            _ => return Err(invalid(format!("no conversation here to fork: {fork}"))),
        }
    }
    if asks && source.is_none() {
        return Err(invalid(format!("no conversation here to fork: {}", fork.unwrap_or_default())));
    }
    let cwd = folder(
        s.cwd
            .as_deref()
            .filter(|_| !asks)
            .filter(|c| !c.is_empty())
            .or_else(|| origin.map(|o| o.meta.cwd.as_str()).filter(|c| !c.is_empty()))
            .unwrap_or("~"),
    )?;
    if let Some(source) = source
        && cwd != real(&expand(&source.meta.cwd))
    {
        return Err(invalid(format!("a fork runs in its session's folder: {}", source.meta.cwd)));
    }
    let model_given = model_given.filter(|_| !asks);
    let mut model = model_given.or_else(|| source.and_then(|o| o.meta.model.clone().filter(|m| !m.is_empty())));
    if s.draft == Some(true) && model.is_some() && !can_run(server, model.as_deref()) {
        model = None;
    }
    if !can_run(server, model.as_deref()) {
        return Err(model_unavailable(server, model.as_deref()));
    }
    let program = program(model.as_deref());
    let words = |field: &str, given: &Option<Vec<String>>| -> Result<Vec<String>, Failure> {
        let given = given.clone().unwrap_or_default();
        if given.iter().any(|w| w.trim().is_empty() || w.starts_with('-')) {
            return Err(invalid(format!("{field} is a list of words, none starting with -")));
        }
        Ok(given)
    };
    let options = if asks { Default::default() } else { crate::meta::StartOptions {
        system: s.system.clone().filter(|t| !t.is_empty()),
        add_dirs: words("add_dirs", &s.add_dirs)?,
        allowed_tools: words("allowed_tools", &s.allowed_tools)?,
        disallowed_tools: words("disallowed_tools", &s.disallowed_tools)?,
    } };
    // Codex, pi and Apple's model expose the same app MCP relay and take
    // Meta's prompt. Keep Claude-only launch flags restricted.
    let relayed_meta = matches!(program, "codex" | "pi" | "apple") && s.app_tools.as_deref().is_some_and(|tools| tools == ["app"]);
    let mut fields: Vec<&str> = [
        ("system", options.system.is_some() && !relayed_meta),
        ("add_dirs", !options.add_dirs.is_empty()),
        ("allowed_tools", !options.allowed_tools.is_empty()),
        ("disallowed_tools", !options.disallowed_tools.is_empty()),
    ]
    .into_iter()
    .filter_map(|(field, given)| given.then_some(field))
    .collect();
    if program != "claude" && (!fields.is_empty() || source.is_some()) {
        fields.extend(source.map(|_| "fork_from"));
        return Err(invalid(format!("{}: claude's, not {}'s", fields.join(", "), model.as_deref().unwrap_or("default"))));
    }
    if let Some(tools) = s.app_tools.as_ref().filter(|_| !asks) {
        if tools.len() > 4 || tools.iter().any(|t| !crate::state::is_id(t)) {
            return Err(invalid("app_tools is a list of up to 4 names"));
        }
        if !tools.is_empty() && program != "claude" && !relayed_meta {
            return Err(invalid("app_tools are a head's own, Meta's (app), on every program but Antigravity"));
        }
        // (an ephemeral chat has no tool servers; and the host's own servers' names are theirs)
        if !tools.is_empty() && s.ephemeral == Some(true) {
            return Err(invalid("app_tools are for a chat that's kept, not an ephemeral one"));
        }
        if tools.iter().any(|t| crate::apptools::RESERVED.contains(&t.as_str())) {
            return Err(invalid(format!("app_tools can't be named {}", crate::apptools::RESERVED.join(", "))));
        }
    }
    // A task's run's: nested under its Bot, kept in its record, judged as the member that ran it.
    let came = match &s.task_run {
        None => None,
        Some(t) => Some(crate::tasks::run_came(server, &t.run, &t.token).ok_or_else(|| invalid(crate::wording::say("host_errors.no_run", &[])))?),
    };
    let spawned_by = came.as_ref().map(|c| c.sid.clone()).or_else(|| s.spawned_by.clone().filter(|p| crate::state::is_id(p)));
    // (what input reads of the start: as a task's run's, its sender the task's)
    let mut patched = msg.clone();
    // (only this host itself says who a message is from)
    if let Some(m) = patched.as_object_mut() {
        m.remove("_sender");
    }
    let msg = match &came {
        Some(c) => {
            let mut m = std::mem::take(&mut patched);
            m["spawned_by"] = json!(c.sid);
            m.as_object_mut().unwrap().remove("_sender");
            if sent_by(server, conn, &m).is_none() {
                m["_sender"] = json!({"kind": "host", "name": format!("Task \u{201c}{}\u{201d}", c.name),
                    "host": server.id(), "host_name": server.name(), "session": c.sid, "task": c.task, "run": c.run});
            }
            patched = m;
            &patched
        }
        None => &patched,
    };
    let origin_member = server.connections[&conn].origin.as_ref();
    let ask_default = s.ask_default.unwrap_or(wire::StartAskDefault::Deny);
    if widens(s) && !server.allowed(conn, Level::HostWrite, None) {
        return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::HostWrite))));
    }
    // (under another chat, what it says goes into that one as its turns end: as writing to it)
    if came.is_none()
        && let Some(under) = spawned_by.as_deref().and_then(|p| server.sessions.get(p))
        && !server.allowed(conn, Level::BaudeWrite, Some(under))
    {
        return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::BaudeWrite))));
    }
    let sid = new_id();
    let prompt = s.prompt.clone().unwrap_or_default();
    let forked = origin.is_some();
    let parent = origin.or_else(|| spawned_by.as_deref().and_then(|p| server.sessions.get(p)));
    // (a chat another started works as that one would, as anything it does its parent could have done: its mode
    // unless it asks for another, no stronger than its parent's; its parent's always-allowed tools; its folder
    // trusted where its parent's is: BaudeInternal#636. Not for a member that couldn't run a shell itself.)
    let inherits = origin_member.is_none() || server.allowed(conn, Level::HostWrite, None);
    let spawner = spawned_by.as_deref().and_then(|p| server.sessions.get(p)).filter(|_| inherits);
    let spawner_mode = spawner.and_then(|p| p.meta.mode.clone());
    let spawner_allowed = spawner.map(|p| p.allowed.clone()).unwrap_or_default();
    let spawner_tools = spawner.map(|p| p.meta.options.allowed_tools.clone()).unwrap_or_default();
    let spawner_cwd = spawner.map(|p| p.meta.cwd.clone());
    let requested = match (&spawner_mode, mode_given.as_deref()) {
        (Some(theirs), None) => theirs.as_str(),
        // (its parent on another host: auto, as an agent's start_session gave it)
        (None, None) if spawned_by.is_some() && inherits => "auto",
        _ => mode_given.as_deref().unwrap_or("default"),
    };
    let requested = if ephemeral && program == "codex" {
        "default"
    } else if (parent.is_some() && spawned_by.is_some() || s.as_meta == Some(true))
        && !matches!(requested, "auto" | "acceptEdits" | "default" | "plan")
        && !spawner_mode.as_deref().is_some_and(|theirs| mode_rank(requested) <= mode_rank(theirs))
    {
        "auto"
    } else {
        requested
    };
    let mut profiles = parent.map(|p| p.meta.profiles.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| {
        ["claude", "codex", "antigravity"].into_iter().map(|p| (p.to_owned(), String::new())).collect()
    });
    if !forked && let Some(p) = parent {
        // (picked for the chat that starts it, in the turn that does; a fork's conversation is still with the ones before)
        profiles.extend(p.meta.profiles_next.clone());
    }
    let number = |n: &Option<serde_json::Number>| n.as_ref().and_then(serde_json::Number::as_f64);
    let mut meta = SessionMeta {
        id: sid.clone(),
        cwd: cwd.to_string_lossy().into_owned(),
        model: model.clone(),
        effort,
        mode: Some(mode(program, requested)),
        group,
        title,
        prompt: Some(prompt.clone()),
        created: now(),
        options,
        fork_from: source.map(|o| o.meta.agent_id().to_owned()),
        ask_timeout: number(&s.ask_timeout).filter(|v| *v != 0.0),
        ask_default: Some(if ask_default == wire::StartAskDefault::Allow { "allow" } else { "deny" }.into()),
        ephemeral,
        grace: number(&s.grace).filter(|v| ephemeral && *v > 0.0).map(|v| v.min(constants::GRACE_MAX_S as f64)),
        spawned_by,
        start_key: s.start_key.clone().filter(|k| crate::state::is_id(k)),
        browser_profile: s.browser_profile.as_deref().and_then(crate::meta::profile_name),
        draft: s.draft == Some(true) && prompt.trim().is_empty(),
        profiles,
        fast: s.fast == Some(true) && matches!(program, "claude" | "codex"),
        ..Default::default()
    };
    if let Some(origin) = origin_member {
        meta.started_by = Some(crate::meta::StartedBy::of(origin));
    } else if let Some(c) = &came {
        meta.started_by = c.by.clone();
    }
    meta.operator = match (&came, &meta.started_by) {
        (Some(_), Some(by)) => server.access.who(&by.origin()).map(str::to_owned),
        _ => crate::access::operator_of(server, conn),
    };
    // (a chat a contained one starts here is contained as it is: its own policy would be the host's default)
    if let Some(parent) = meta.spawned_by.as_deref().and_then(|p| server.sessions.get(p)) {
        (meta.profile, meta.policy) = (parent.meta.profile.clone(), parent.meta.policy);
    }
    if asks {
        meta.asks = true;
        meta.mode = Some("plan".into());
    }
    if let Some(c) = &came {
        meta.task_run = Some(crate::meta::TaskRunKept {
            run: wire::TaskRunRef { bot: c.sid.clone(), task: c.task.clone(), run: c.run.clone(), name: Some(c.name.clone()) },
            ..Default::default()
        });
    }
    if !ephemeral {
        let sent = s.bot_of.as_ref().and_then(|b| {
            crate::bot::clean_bot_of(&wire::BotOf { id: b.id.clone(), name: b.name.clone().map(Some), host: b.host.clone().map(Some) }, "")
        });
        if let Some(sent) = sent {
            meta.bot_of = Some(sent);
        } else if let Some(parent) = parent {
            if parent.meta.bot.is_some() {
                meta.bot_of = crate::bot::bot_itself(parent, server.id());
            } else if parent.meta.bot_of.is_some() {
                meta.bot_of = parent.meta.bot_of.clone();
            }
        }
    }
    // (the subscription it's started on: "" its CLI's own sign-in, else an account here of its model's provider, as a
    // New session draft under another chat picks its parent's)
    if let Some(account) = &s.account {
        if !account.is_empty() && !baude_accounts::account(account).is_some_and(|a| a.provider == program) {
            return Err(invalid(format!("no subscription account {account:?}")));
        }
        // (a named one only for whoever may pick subscriptions here, as moving a chat onto one asks)
        if !account.is_empty() && !server.allowed(conn, Level::HostWrite, None) {
            return Err(Failure::Reply(Outgoing::from(denied(server, req_of(msg), Level::HostWrite))));
        }
        meta.profiles.insert(program.to_string(), account.clone());
    }
    if program == "codex" && meta.fast {
        let catalog = crate::codex::catalog(Some(&crate::accounts::profile(&meta)));
        meta.fast = crate::codex::fast_support(&catalog, meta.model.as_deref().unwrap_or_default()) != Some(false);
    }
    for tool in spawner_tools {
        if !meta.options.allowed_tools.contains(&tool) {
            meta.options.allowed_tools.push(tool);
        }
    }
    let source_id = source.map(|o| o.session_id().to_owned());
    let mut session = Session { meta: meta.into(), environment: env, ..Session::default() };
    session.allowed.extend(spawner_allowed);
    if let Some(theirs) = &spawner_cwd {
        crate::claudetrust::inherit(theirs, &session.meta.cwd);
    }
    if let Some(text) = server.ahead.memory(conn) {
        session.remote_bot_memory = Some(text);
    }
    // (its head's own tools, run by its claude as relays to it: apptools.rs)
    session.meta.app_tools = s.app_tools.clone().filter(|_| !asks).unwrap_or_default();
    // (said now, not at its first message: a program with no sandbox, a folder it can't have)
    crate::policy::launch(server, &session).map_err(invalid)?;
    crate::apptools::begin(server, conn, session.session_id(), &session.meta.app_tools);
    if s.attach == Some(true) {
        session.viewers.insert(conn, true);
        if s.answers != Some(false) {
            session.answerers.insert(conn);
        }
        session.attached = true;
    }
    if !prompt.trim().is_empty() {
        input(
            server,
            conn,
            msg,
            &mut session,
            json!({"type":"user","message":{"role":"user","content":prompt},"parent_tool_use_id":null,"session_id":""}),
            true,
        )
        .inspect_err(|_| crate::apptools::end(server, &sid))?;
    }
    // (not started after all: its app tools let go of, as nothing will end them)
    session.save(&server.dir).inspect_err(|_| crate::apptools::end(server, &sid))?;
    if let Some(source) = &source_id {
        let path = senders_path(&server.dir, source);
        if let Some(senders) = read_json(&path) {
            write_json_indented(&senders_path(&server.dir, &sid), &senders).inspect_err(|_| crate::apptools::end(server, &sid))?;
        }
    }
    let listing = crate::bot::listing_to(server, conn, &session);
    server.updated.insert(sid.clone(), Instant::now());
    server.sessions.insert(sid.clone(), session);
    if let Some(c) = &came {
        crate::tasks::add_chat(server, &c.run, &c.sid, &sid);
    }
    server.dirty = true;
    Ok(Outgoing::from(wire::Started { req, session: Some(listing), forked: Some(source_id.is_some()), ..Default::default() }))
}

fn folder(path: &str) -> Result<PathBuf, Failure> {
    let dir = real(&expand(path));
    if !dir.is_dir() {
        return Err(invalid(format!("not a folder here: {}", dir.display())));
    }
    Ok(dir)
}

/// memory's answer for a Bot (or the Shared notebook: meta its owner's): its memory, or why it was refused.
pub(crate) fn memory_reply(dir: &Path, asked: &wire::Memory, meta: &crate::meta::SessionMeta) -> baude_wire::Outgoing {
    let sid = meta.id.clone();
    let req = asked.req.clone();
    match crate::docs::memory(dir, meta, asked) {
        Ok((mem, None)) => wire::MemoryReply {
            req,
            session: sid,
            text: Some(mem.text),
            seen: Some(Some(mem.seen)),
            mtime: Some(mem.mtime),
            path: Some(mem.path),
            ..Default::default()
        }
        .into(),
        Ok((mem, Some(refused))) => wire::Error {
            req,
            error: refused,
            session: Some(sid),
            text: Some(mem.text),
            seen: Some(Some(mem.seen)),
            mtime: Some(mem.mtime),
            path: Some(mem.path),
            ..Default::default()
        }
        .into(),
        Err(issue) => crate::server::failed(req, issue).into(),
    }
}

/// Work on a Bot's docs (memory, bot_docs: files, and git keeping their history) off the host's lock: on a blocking
/// thread, one at a time (docs::one_at_a_time), its answer sent on conn's channel once after's run with the host's
/// lock held (info said anew, the Shared notebook looked at again). Its answer now where it can't be (no channel).
pub(crate) fn docs_off_lock(
    server: &Server,
    conn: u64,
    work: impl FnOnce() -> baude_wire::Outgoing + Send + 'static,
    after: impl FnOnce(&mut Server, &baude_wire::Outgoing) + Send + 'static,
) -> Option<Outgoing> {
    let (Some(tx), Some(host)) = (
        server.connections.get(&conn).map(|c| c.tx.clone()),
        crate::tasks::host_of(server),
    ) else {
        return Some(crate::docs::one_at_a_time(work));
    };
    tokio::task::spawn_blocking(move || {
        let answer = crate::docs::one_at_a_time(work);
        after(&mut host.lock().unwrap(), &answer);
        crate::server::send_on(&tx, answer);
    });
    None
}

/// A request's answer made off the host's lock (a file read, say) and sent its connection: on a blocking thread of the
/// host's runtime; made here, at once, where there's none (a test's).
pub(crate) fn off_lock_reply(
    server: &Server,
    conn: u64,
    work: impl FnOnce() -> Outgoing + Send + 'static,
) -> Option<Outgoing> {
    let tx = server.connections.get(&conn).map(|c| c.tx.clone());
    match (tx, tokio::runtime::Handle::try_current()) {
        (Some(tx), Ok(rt)) => {
            drop(rt.spawn_blocking(move || {
                let _ = tx.send(work().to_json());
            }));
            None
        }
        _ => Some(work()),
    }
}

pub(crate) fn senders_path(dir: &Path, sid: &str) -> PathBuf {
    dir.join("senders").join(format!("{sid}.json"))
}

// A hidden parent can make the sidebar fall back to the fork source.
// Check both chains so a move cannot close a cycle in either view.
fn valid_nest<'a>(child: &str, under: &'a str, parents: impl Fn(&str) -> [Option<&'a str>; 2]) -> bool {
    let mut pending = vec![under];
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if id == child { return false; }
        if id.is_empty() || !seen.insert(id) { continue; }
        let [spawned, fork] = parents(id);
        if spawned != Some("") {
            pending.extend([spawned, fork].into_iter().flatten());
        }
    }
    true
}

fn session_request(
    server: &mut Server,
    conn: u64,
    request: &Request,
    msg: &Value,
    session: &mut Session,
    deleted: &mut bool,
) -> Result<Option<Outgoing>, Failure> {
    let req = Some(request.req().cloned());
    let sid = session.session_id().to_owned();
    let op = request.op();
    let (level, may) = match crate::needs::needs(request) {
        crate::needs::Need::Chat(level) => (level, server.allowed(conn, level, Some(session))),
        crate::needs::Need::Owner => (Level::HostWrite, crate::access::owns(server, conn, session)),
        // (none of the others comes here: were one to, no less than writing to the chat)
        _ => (Level::BaudeWrite, server.allowed(conn, Level::BaudeWrite, Some(session))),
    };
    if !may {
        return Ok(Some(Outgoing::from(crate::access::denied_chat(server, conn, req_of(msg), level, session))));
    }
    if crate::tasks::takes(request) {
        return Ok(Some(crate::tasks::session_op(server, conn, request, session)));
    }
    let bad = |detail: &str| Ok(Some(fail_out(req_of(msg), detail)));
    let mut changed = false;
    let result = match request {
        Request::Attach(attach) => {
            let writes = server.allowed(conn, Level::BaudeWrite, Some(session));
            let tools = attach.always_allow.as_deref().unwrap_or_default();
            if (attach.env.is_some() || !tools.is_empty())
                && (!writes || !server.allowed(conn, Level::HostWrite, Some(session)))
            {
                return Ok(Some(Outgoing::from(denied(server, req_of(msg), Level::HostWrite))));
            }
            if writes {
                if let Some(env) = &attach.env {
                    session.environment = environment(env);
                }
                session.allowed.extend(tools.iter().cloned());
            }
            // (its head back: its app tools carried to it from now)
            // (its owner's app's: nobody else's app answers in its place)
            if attach.app_tools == Some(true) && crate::access::owns(server, conn, session) {
                // (none here for it, the host having restarted since it started: made again from what it keeps)
                if !crate::apptools::has(server, session.session_id()) {
                    let mut names = session.meta.app_tools.clone();
                    // Bots get frame and voice tools. Regular calls get voice only. Keep
                    // the relay out of the persisted config and Meta's server.
                    if names.is_empty()
                        && crate::agenttools::supports_tools(session)
                        && server.allowed(conn, Level::HostWrite, Some(session))
                    {
                        names.push(if session.meta.bot.is_some() { "frames" } else { "voice" }.into());
                        session.tools_changed = session.process.is_some();
                    }
                    crate::apptools::begin(server, conn, session.session_id(), &names);
                }
                crate::apptools::bind(server, conn, session.session_id());
            }
            if writes && attach.answers != Some(false) {
                session.answerers.insert(conn);
            } else if !writes || attach.app_tools != Some(true) {
                session.answerers.remove(&conn);
            }
            session.attached = true;
            let live = attach.live == Some(true);
            session.viewers.entry(conn).and_modify(|l| *l |= live).or_insert(live);
            crate::autofix::held(server, session, conn);
            Outgoing::from(wire::Attached {
                req,
                session: Some(crate::bot::listing_to(server, conn, session)),
                // (each its agent's own permission request: any JSON its agent sends)
                asks: Some(
                    session
                        .asks
                        .values()
                        .filter_map(|held| {
                            held.line.as_object()
                                .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                        })
                        .collect(),
                ),
                writes: Some(writes),
                login: Some(crate::accounts::attached(server, conn, session)),
                draft: Some(
                    session
                        .meta
                        .draft_of(crate::access::reader(server, conn).as_deref())
                        .filter(|_| writes)
                        .cloned(),
                ),
                queue: Some(session.meta.queue.clone().filter(|_| writes)),
                ..Default::default()
            })
        }
        Request::Detach(_) => {
            session.viewers.remove(&conn);
            session.answerers.remove(&conn);
            server.updated.insert(sid.clone(), Instant::now());
            if session.meta.ephemeral
                && session.attached
                && server.allowed(conn, Level::BaudeWrite, Some(session))
            {
                session.meta.grace = Some(constants::EPHEMERAL_S as f64);
            }
            return Ok(None);
        }
        Request::Stop(stop) => {
            if let Some(proc) = &mut session.process {
                proc.stop(false, stop.restart == Some(true));
            }
            Outgoing::from(wire::Stopped { req, session: sid, ..Default::default() })
        }
        Request::Input(_) => {
            input(server, conn, msg, session, msg["msg"].clone(), false)?;
            return Ok(request
                .req()
                .map(|_| Outgoing::from(wire::Accepted { req, session: sid, ..Default::default() })));
        }
        Request::Archive(_) | Request::Unarchive(_) => {
            let archive = matches!(request, Request::Archive(_));
            if archive && let Some(proc) = &mut session.process {
                proc.stop(false, false);
            }
            let meta = &mut session.meta;
            meta.archived = archive;
            meta.bot_child_archive_at = None;
            if archive {
                meta.waits_on.clear();
                // (what was kept to tell it: never sent to a chat put away, and not kept for ever either)
                meta.reports.clear();
            }
            if !archive && std::mem::take(&mut meta.bot_child_done) {
                meta.bot_child_reused = true;
            }
            changed = true;
            if archive {
                Outgoing::from(wire::Archived { req, session: sid, ..Default::default() })
            } else {
                Outgoing::from(wire::Unarchived { req, session: sid, ..Default::default() })
            }
        }
        Request::Delete(_) => {
            if let Some(proc) = &mut session.process {
                proc.stop(true, false);
                session.deleting = Some((conn, msg.clone()));
                return Ok(None);
            }
            let transcript = session.transcript(&server.dir);
            let mut paths = Vec::new();
            if let Some(path) = transcript {
                if path.extension().is_some_and(|s| s == "jsonl") {
                    paths.push(path.with_extension(""));
                }
                paths.insert(0, path);
            }
            paths.extend([
                bot_dir(&server.dir, &session.meta),
                senders_path(&server.dir, &sid),
            ]);
            paths.extend(crate::attached::places(&server.dir).map(|place| crate::attached::folder(&place, &sid)));
            // (its conversation's earlier copies too: left, they'd be listed as chats of their own)
            paths.extend(crate::plain_chats::copies(session.meta.agent_id()));
            let mut trashed: Vec<(PathBuf, Trashed)> = Vec::new();
            for path in paths.into_iter().filter(|p| p.exists()) {
                match trash(&path) {
                    Ok(there) => trashed.push((path, there)),
                    Err(issue) => {
                        // (all of it or none: the chat stays, so what went before this does too)
                        for (path, there) in trashed.iter().rev() {
                            put_back(there, path);
                        }
                        return Ok(Some(fail_out(
                            req_of(msg),
                            format!("{} couldn't be moved to the trash: {issue}", path.display()),
                        )));
                    }
                }
            }
            let _ = fs::remove_file(session_file(&server.dir, &sid));
            server.session_event(session, wire::Deleted { session: sid.clone(), ..Default::default() }, false, None);
            *deleted = true;
            server.dirty = true;
            let kept_in = trashed.iter().find_map(|(_, there)| there.kept_in.clone());
            let trashed = trashed.iter().map(|(_, there)| there.to.to_string_lossy().into_owned()).collect();
            Outgoing::from(wire::Deleted {
                req,
                session: sid,
                trashed: Some(trashed),
                kept_in: kept_in.map(|folder| crate::lookup::tilde(&folder.to_string_lossy())),
                ..Default::default()
            })
        }
        Request::AlwaysAllow(allow) => {
            if let Some(add) = &allow.add {
                session.allowed.extend(add.iter().cloned());
            } else {
                session.allowed.clear();
                session.allowed.extend(allow.tools.iter().flatten().cloned());
            }
            server.dirty = true;
            Outgoing::from(wire::Allowed {
                req,
                session: sid,
                tools: Some(session.allowed.iter().cloned().collect()),
                ..Default::default()
            })
        }
        Request::SetCwd(set) => {
            let cwd = match folder(set.cwd.as_deref().unwrap_or_default()) {
                Ok(cwd) => cwd,
                Err(Failure::Value(detail)) => return Ok(Some(fail_out(req_of(msg), detail))),
                Err(other) => return Err(other),
            };
            if session.busy {
                return bad("it's at a turn: stop it, or wait for its end, first");
            }
            let was = std::mem::replace(&mut session.meta.cwd, cwd.to_string_lossy().into_owned());
            // (a contained one: not somewhere it can't be)
            if let Err(why) = crate::policy::launch(server, session) {
                session.meta.cwd = was;
                return Err(invalid(why));
            }
            if let Some(proc) = &mut session.process {
                proc.stop(true, true);
            }
            changed = true;
            Outgoing::from(wire::CwdSet { req, session: sid, cwd: Some(cwd.to_string_lossy().into_owned()), ..Default::default() })
        }
        Request::AgentPolicySet(asked) => {
            server.dirty = true;
            crate::policy::set(server, session, req, asked)
        }
        Request::Rename(rename) => {
            let title = tidy(rename.title.as_deref().unwrap_or_default(), 200);
            if title.is_empty() {
                return Err(invalid("a title can't be empty"));
            }
            desktop_ready(server, session)?;
            // A running claude writes it in its transcript itself (rename_session); else it's written here.
            if !session.keeps_transcript()
                && let Some(proc) = session.process.as_ref().filter(|p| !p.stopping)
            {
                let key = format!("srv_{}", server.token());
                let request = Wanted::RenameSession { title: title.clone() };
                proc.send(ToAgent::ControlRequest { request_id: key.clone(), request }.line());
                let due = Instant::now() + Duration::from_secs(RENAME_S);
                session.renames.insert(key, (conn, req_of(msg), title, due));
                return Ok(None);
            }
            write_title(server, session, &title, false)?;
            changed = true;
            Outgoing::from(wire::Renamed {
                req,
                session: Some(crate::bot::listing_to(server, conn, session)),
                ..Default::default()
            })
        }
        Request::SendersOp(_) => {
            let path = senders_path(&server.dir, &sid);
            let senders: BTreeMap<String, wire::StoredSender> = if path.exists() {
                let Some(senders) = fs::read(&path)
                    .ok()
                    .and_then(|text| serde_json::from_slice::<BTreeMap<String, Value>>(&text).ok())
                else {
                    return bad("its sender store couldn't be read: see the host's log");
                };
                // (one a host wrote that isn't a sender, or under no message's id, left out)
                senders
                    .into_iter()
                    .filter(|(uuid, _)| crate::state::is_id(uuid))
                    .filter_map(|(uuid, s)| Some((uuid, serde_json::from_value(s).ok()?)))
                    .collect()
            } else {
                BTreeMap::new()
            };
            Outgoing::from(wire::SendersReply {
                req,
                session: sid,
                senders: Some(senders),
                rev: Some((session.meta.senders as i64).into()),
                ..Default::default()
            })
        }
        // (read off the host's lock: only where it is found under it. One of this machine's own apps' takes no lock at
        // all: chats::read)
        Request::ChatSize(_) | Request::Transcript(_) | Request::Subagents(_) => {
            let Some(answer) = crate::chats::transcript_op(&session.meta, &server.dir, request) else { return Ok(None) };
            return Ok(off_lock_reply(server, conn, answer));
        }
        Request::Seen(seen) => {
            let who = crate::access::reader(server, conn);
            let had = session.meta.seen_of(who.as_deref());
            if let Some(ended) = session.meta.ended.clone()
                && had.as_ref() != Some(&ended)
                && seen.upto.as_i64().unwrap_or(0) >= ended.size.as_i64().unwrap_or(i64::MAX)
            {
                session.meta.set_seen(who.as_deref(), Some(ended));
                changed = true;
            }
            let seen = session.meta.seen_of(who.as_deref());
            Outgoing::from(wire::SeenSet { req, session: sid, seen: Some(seen), ..Default::default() })
        }
        Request::Peek(_) => {
            // (what its turn's tools look at, small, for Running's pictures, #492: on a thread of its own)
            let peeks = if session.busy && session.asks.is_empty() {
                session.this_turns_peeks()
            } else {
                BTreeMap::new()
            };
            // (what its tools look at is as much the chat's as what they say)
            let shown: BTreeMap<String, crate::state::Peek> = ["browser", "terminal"]
                .into_iter()
                .filter_map(|k| Some((k.to_owned(), peeks.get(k)?.clone())))
                .collect();
            let browser = crate::agenttools::browser_as(server, session);
            let (Some(tx), Some(host)) = (
                server.connections.get(&conn).map(|c| c.tx.clone()),
                crate::tasks::host_of(server),
            ) else {
                return Ok(None);
            };
            let checkout = server.checkout.clone();
            let request = msg.clone();
            tokio::task::spawn_blocking(move || {
                let got = peek_cached(&host, &sid, &shown, &browser, &checkout);
                crate::server::send_on(&tx, Outgoing::from(wire::PeekReply {
                    req: crate::server::req_of(&request),
                    session: sid,
                    browser: shown.contains_key("browser").then_some(got.browser).flatten(),
                    terminal: shown.contains_key("terminal").then_some(got.terminal).flatten(),
                    ..Default::default()
                }));
            });
            return Ok(None);
        }
        Request::Persist(_) => {
            reuse(session);
            changed = true;
            Outgoing::from(wire::Persisted { req, session: sid, ..Default::default() })
        }
        Request::Nest(nest) => {
            let under = nest.under.clone();
            let new_of = if under.is_empty() {
                None
            } else {
                let Some(parent) = server.sessions.get(&under).filter(|s| !s.meta.ephemeral) else {
                    return bad("The parent chat is unavailable");
                };
                if !server.allowed(conn, Level::BaudeWrite, Some(parent)) {
                    return Ok(Some(Outgoing::from(denied(server, req_of(msg), Level::BaudeWrite))));
                }
                if !valid_nest(&sid, &under, |id| {
                    let Some(parent) = server.sessions.get(id) else { return [None, None] };
                    [parent.meta.spawned_by.as_deref(), parent.meta.fork_from.as_deref()]
                }) {
                    return bad("A chat cannot be moved under itself or its descendants");
                }
                crate::bot::bot_of(server, parent)
            };
            // An explicit root on a fork overrides its display parent
            // without discarding its fork provenance.
            session.meta.spawned_by = (!under.is_empty() || session.meta.fork_from.is_some()).then(|| under.clone());
            session.meta.bot_of = new_of;
            // A moved Bot still owns its own chats, even as a sub-Bot.
            let descendant_owner = crate::bot::bot_of(server, session);
            let mut children = vec![sid.clone()];
            let mut updated = BTreeSet::from([sid.clone()]);
            while let Some(parent) = children.pop() {
                for child in server
                    .sessions
                    .values_mut()
                    .filter(|s| s.meta.spawned_by.as_ref() == Some(&parent) && s.meta.bot.is_none())
                {
                    if updated.insert(child.session_id().to_owned()) {
                        children.push(child.session_id().to_owned());
                        child.meta.bot_of = descendant_owner.clone();
                        child.save(&server.dir)?;
                    }
                }
            }
            reuse(session);
            session.meta.bot_child_reused = true;
            changed = true;
            Outgoing::from(wire::Nested { req, session: sid, under: Some(under), ..Default::default() })
        }
        Request::ResumeCancel(_) => {
            session.meta.resume_at = None;
            changed = true;
            Outgoing::from(wire::ResumeCancelled { req, session: sid, ..Default::default() })
        }
        Request::Bot(asked) => {
            let was_bot = session.meta.bot.is_some();
            match bot::set(server, session, asked) {
                Ok(result) => {
                    if was_bot != session.meta.bot.is_some() {
                        session.tools_changed = session.process.is_some() && crate::agenttools::supports_tools(session);
                        if session.meta.app_tools.is_empty() {
                            crate::apptools::change_voice_scope(server, session.session_id(), !was_bot);
                        }
                    }
                    server.dirty = true;
                    Outgoing::from(result)
                }
                Err(detail) => return Err(invalid(detail)),
            }
        }
        Request::BotPicture(_) => Outgoing::from(bot::picture(server, session, req.clone())?),
        Request::Rotate(asked) => crate::rotate::op(server, session, asked),
        Request::Memory(asked) => {
            if session.meta.bot.is_none() {
                Outgoing::from(bot::not_a_bot(req.clone()))
            } else {
                let (dir, meta, request) = (server.dir.clone(), session.meta.clone(), asked.clone());
                let written = asked.text.is_some();
                return Ok(docs_off_lock(
                    server,
                    conn,
                    move || memory_reply(&dir, &request, &meta),
                    // Its docs changed: info's notes key with them.
                    move |server, _| if written { server.info_dirty.set() },
                ));
            }
        }
        Request::BotDocs(asked) => {
            let (dir, meta, request) = (server.dir.clone(), session.meta.clone(), asked.clone());
            let changed = matches!(asked.action, wire::BotDocsAction::Write | wire::BotDocsAction::Review);
            return Ok(docs_off_lock(
                server,
                conn,
                move || match crate::docs::bot_docs(&dir, &meta, &request) {
                    Ok(mut out) => {
                        out.req = request.req.clone();
                        out.session = sid;
                        out.into()
                    }
                    Err(issue) => crate::server::failed(request.req.clone(), issue).into(),
                },
                move |server, answer| if changed && answer.op() == "bot_docs" { server.info_dirty.set() },
            ));
        }
        Request::BookmarkAdd(_) | Request::Bookmarks(_) => {
            let (dir, meta, request) = (server.dir.clone(), session.meta.clone(), request.clone());
            let written = matches!(request, Request::BookmarkAdd(_));
            return Ok(docs_off_lock(
                server,
                conn,
                move || {
                    let (req, answered) = match &request {
                        Request::BookmarkAdd(asked) => (asked.req.clone(), crate::bookmarks::add(&dir, &meta, asked)),
                        Request::Bookmarks(asked) => (asked.req.clone(), crate::bookmarks::list(&dir, &meta, asked)),
                        _ => unreachable!("only bookmark ops come here"),
                    };
                    match answered {
                        Ok(out) => wire::BookmarksReply { req, ..out }.into(),
                        Err(issue) => crate::server::failed(req, issue).into(),
                    }
                },
                // Its docs changed: info's notes key with them.
                move |server, answer| if written && answer.op() == "bookmarks_reply" { server.info_dirty.set() },
            ));
        }
        Request::DraftSave(d) => return save_draft(server, conn, d, session).map(Some),
        Request::QueueOp(asked) => {
            // (one it has already, sent again, asks nothing new of it: answered as it was the first time)
            let sending = asked.add.iter().flatten().flatten().any(|t| !known(session, &t.id))
                || asked.upto.clone().flatten().is_some();
            if sending {
                Writer::from_connection(server, conn).check(server, session, false)
                    .map_err(|cap| Failure::Reply(agent_access::refusal(server, req, cap).into()))?;
                desktop_ready(server, session)?;
            }
            return queue_change(server, conn, asked, msg, session).map(Some);
        }
        Request::HeldOp(held) => {
            let Some(removed) = session.meta.held.iter().find(|h| h.id == held.id).cloned() else {
                return bad("no such message held for it");
            };
            if held.send == Some(true) {
                input(
                    server,
                    conn,
                    msg,
                    session,
                    json!({"type":"user","message":{"role":"user","content":removed.text}}),
                    false,
                )?;
            }
            session.meta.held.retain(|h| h.id != removed.id);
            changed = true;
            Outgoing::from(wire::HeldReply { req, session: sid, ..Default::default() })
        }
        Request::WaitsOnOp(waits_on) => {
            let Some(on) = waits_on.on.as_ref().filter(|on| {
                is_id(&on.session) && on.host.as_ref().is_none_or(|h| h.as_deref().is_none_or(is_id))
            }) else {
                return bad("waits_on needs on: {session, host (None: this one)}");
            };
            // A wait can deliver a report to this chat immediately or after
            // a restart. Cancelling an existing wait never supplies text.
            let writer = Writer::from_connection(server, conn);
            if waits_on.done != Some(true) {
                writer.check(server, session, false)
                    .map_err(|cap| Failure::Reply(agent_access::refusal(server, req.clone(), cap).into()))?;
            }
            let key = on.key.as_deref().map(|s| shorten(s, 64)).filter(|k| !k.is_empty());
            let (on_session, on_host) = (on.session.as_str(), on.host.clone().flatten());
            let on_host = on_host.as_deref();
            let waits = &mut session.meta.waits_on;
            let same = |w: &crate::meta::WaitOn| {
                w.session == on_session && w.host.as_deref() == on_host && w.key == key
            };
            let previous = waits.iter().find(|w| same(w));
            let asked = previous.is_some_and(|w| w.asked);
            if let Some(old) = previous.filter(|_| waits_on.done == Some(true) || on.notify != Some(true)) {
                crate::waits::cancel(&sid, old);
            }
            waits.retain(|w| !same(w));
            if waits_on.done != Some(true) {
                let notify = on.notify == Some(true);
                let wait = crate::meta::WaitOn {
                    writer: Some(writer),
                    session: on_session.to_owned(),
                    host: on_host.map(str::to_owned),
                    kind: if on.kind == Some(wire::WaitTargetKind::Chat) {
                        crate::meta::WaitKind::Chat
                    } else {
                        crate::meta::WaitKind::Subagent
                    },
                    text: on.text.clone().flatten(),
                    offset: int(&on.offset).unwrap_or(0),
                    title: on.title.as_deref().map(|s| shorten(s, 200)),
                    until: on.until.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.0),
                    notify,
                    skip: int(&on.skip).filter(|s| notify && (0..=1).contains(s)).map(|s| s as u8),
                    key,
                    asked,
                    followed: notify,
                };
                waits.push(wait.clone());
                session.save(&server.dir)?;
                // (one its chat didn't wait on: followed by the host, its answer sent the chat as its turn ends;
                // kept and saved first, so its answer can't come before it's there to be taken out)
                if notify {
                    crate::waits::follow(&sid, wait);
                }
            }
            session.save(&server.dir)?;
            Outgoing::from(wire::WaitsOnReply { req, session: sid, ..Default::default() })
        }
        _ => Outgoing::from(crate::server::refusal(
            req_of(msg),
            wire::ErrorCode::UnsupportedOperation,
            "unsupported operation",
            format!("no op {op} here"),
        )),
    };
    if changed {
        session.save(&server.dir)?;
        server.dirty = true;
    }
    Ok(Some(result))
}

fn reuse(session: &mut Session) {
    let meta = &mut session.meta;
    let had_clock = meta.bot_child_archive_at.take().is_some();
    if std::mem::take(&mut meta.bot_child_done) || had_clock {
        meta.bot_child_reused = true;
    }
}

fn save_draft(
    server: &Server,
    conn: u64,
    d: &wire::DraftSave,
    session: &mut Session,
) -> Result<Outgoing, Failure> {
    let sid = session.session_id().to_owned();
    let req = Some(d.req.clone().flatten());
    let who = crate::access::reader(server, conn);
    match crate::drafts::save(session.meta.draft_of(who.as_deref()), d) {
        crate::drafts::SaveOutcome::Invalid => Ok(Outgoing::from(wire::Error {
            req,
            error: "invalid data type".into(),
            code: Some(wire::ErrorCode::InvalidDataType),
            ..Default::default()
        })),
        crate::drafts::SaveOutcome::Stale { draft } => Ok(Outgoing::from(wire::Error {
            req,
            session: Some(sid),
            error: "written before the last send".into(),
            code: Some(wire::ErrorCode::StaleDraft),
            draft: Some(draft),
            ..Default::default()
        })),
        crate::drafts::SaveOutcome::Saved { draft, keep } => {
            if let Some(kept) = keep {
                session.meta.set_draft(who.as_deref(), kept.clone());
                session.save(&server.dir)?;
                let changed = Outgoing::from(wire::DraftChanged {
                    session: Some(sid.clone()),
                    draft: kept,
                    ..Default::default()
                });
                for &viewer in session.viewers.keys() {
                    // (each operator's draft is told their own apps alone)
                    if viewer != conn
                        && crate::access::reader(server, viewer) == who
                        && server.allowed(viewer, Level::BaudeWrite, Some(session))
                    {
                        server.send(viewer, changed.clone());
                    }
                }
            }
            Ok(Outgoing::from(wire::DraftSaved {
                req,
                session: Some(sid),
                draft,
                ..Default::default()
            }))
        }
    }
}

/// What a transcript links or names, read as far as its last whole line, kept per chat
/// and read on from where it was.
static LINKED: std::sync::Mutex<BTreeMap<String, (PathBuf, u64, BTreeSet<PathBuf>)>> =
    std::sync::Mutex::new(BTreeMap::new());

/// What linked_files kept for chats that are gone, let go of.
pub(crate) fn forget_linked(sessions: &BTreeMap<String, Session>) {
    LINKED
        .lock()
        .unwrap()
        .retain(|sid, _| sessions.contains_key(sid));
}

/// Absolute normalized paths linked or named in a chat's transcript (path), read on from where it was last.
fn linked_files(sid: &str, path: &Path, cwd: Option<&str>) -> BTreeSet<PathBuf> {
    let mut all = LINKED.lock().unwrap();
    let entry = all
        .entry(sid.to_owned())
        .or_insert_with(|| (path.to_owned(), 0, BTreeSet::new()));
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if entry.0 != path || size < entry.1 {
        *entry = (path.to_owned(), 0, BTreeSet::new());
    }
    if let Ok(mut lines) = FileLines::open(path, entry.1) {
        while let Some(line) = lines.next_whole() {
            entry.2.extend(crate::fileuri::transcript_paths(line, cwd));
        }
        entry.1 = lines.done;
    }
    entry.2.clone()
}

/// Whether path (absolute, ~ expanded) is a file a chat's transcript links or names.
fn has_linked_file(linked: &BTreeSet<PathBuf>, path: &Path) -> bool {
    let (norm, resolved) = (crate::fileuri::normpath(path), real(path));
    if linked.contains(&norm) || linked.contains(&resolved) {
        return true;
    }
    let base = resolved.file_name();
    linked
        .iter()
        .any(|p| p.file_name() == base && real(p) == resolved)
}

/// A file in one of its chats' folders, or linked or named in the chat msg.session's transcript (read in chunks via
/// offset), read off the lock.
fn read_file(server: &Server, conn: u64, asked: &wire::ReadFile) -> Option<Outgoing> {
    let path = expand(asked.path.as_deref().unwrap_or_default());
    let path_str = path.to_string_lossy().into_owned();
    let req = asked.req.clone().filter(Option::is_some); // (a req said as null: answered with none, as one not given is)
    if !path.is_absolute() {
        return Some(Outgoing::from(wire::File {
            req,
            path: Some(path_str),
            error: Some(crate::wording::say("host_errors.not_absolute", &[])),
            ..Default::default()
        }));
    }
    let resolved = real(&path);
    // (through the mesh, or a chat's tools for somebody else: whoever reads the host's files (needs.rs) reads any, but
    // those that would make them somebody else)
    let reads_any = server.connections[&conn].origin.is_some();
    if reads_any && crate::hostops::kept_from(server, conn, Some(&path_str)) {
        return Some(Outgoing::from(denied(server, req, Level::HostWrite)));
    }
    let managed = reads_any || server.sessions.values().any(|s| {
        Some(s.meta.cwd.as_str()).filter(|c| !c.is_empty()).is_some_and(|cwd| resolved.starts_with(real(&expand(cwd))))
            && server.allowed(conn, Level::BaudeRead, Some(s))
    });
    let linkable = (!managed)
        .then(|| asked.session.as_deref().filter(|sid| !sid.is_empty()).and_then(|sid| server.sessions.get(sid)))
        .flatten()
        .filter(|s| server.allowed(conn, Level::BaudeRead, Some(s)))
        .map(|s| {
            (
                s.session_id().to_owned(),
                s.transcript_finder(&server.dir),
                Some(s.meta.cwd.as_str()).filter(|c| !c.is_empty()).map(str::to_owned),
            )
        });
    if !managed && linkable.is_none() {
        return Some(Outgoing::from(not_in_folder(req, path_str)));
    }
    let (offset, limit) = (
        unsigned(&asked.offset).unwrap_or(0),
        int(&asked.limit)
            .filter(|n| *n != 0)
            .unwrap_or(4 << 20)
            .clamp(1, 4 << 20) as u64,
    );
    let work = move || -> Outgoing {
        if let Some((sid, finder, cwd)) = linkable {
            let linked = finder
                .find()
                .map(|t| linked_files(&sid, &t, cwd.as_deref()))
                .unwrap_or_default();
            if !has_linked_file(&linked, &path) {
                return Outgoing::from(not_in_folder(req, path_str));
            }
        }
        let read = || -> io::Result<wire::File> {
            if resolved.is_dir() {
                #[cfg(unix)]
                return Err(io::Error::from_raw_os_error(libc::EISDIR));
                #[cfg(not(unix))]
                return Err(io::Error::new(
                    io::ErrorKind::IsADirectory,
                    "Is a directory",
                ));
            }
            let mut file = File::open(&resolved)?;
            let size = file.metadata()?.len();
            file.seek(SeekFrom::Start(offset.min(size)))?;
            let mut bytes = Vec::new();
            file.take(limit).read_to_end(&mut bytes)?;
            Ok(wire::File {
                req: req.clone(),
                path: Some(path_str.clone()),
                size: Some((size as i64).into()),
                offset: Some((offset as i64).into()),
                truncated: Some(offset.saturating_add(bytes.len() as u64) < size),
                data: Some(STANDARD.encode(bytes)),
                ..Default::default()
            })
        };
        Outgoing::from(read().unwrap_or_else(|e| wire::File {
            req,
            path: Some(path_str.clone()),
            error: e.to_string().split(" (os error ").next().map(str::to_owned),
            ..Default::default()
        }))
    };
    let (Some(tx), Some(_)) = (
        server.connections.get(&conn).map(|c| c.tx.clone()),
        crate::tasks::host_of(server),
    ) else {
        return Some(work());
    };
    tokio::task::spawn_blocking(move || {
        crate::server::send_on(&tx, work());
    });
    None
}

/// read_file's refusal of a path in no chat's folder, nor linked in the chat it's asked for.
fn not_in_folder(req: crate::server::Req, path: String) -> wire::File {
    wire::File { req, path: Some(path), error: Some(crate::wording::say("host_errors.not_in_session_folder", &[])), ..Default::default() }
}

fn trash(path: &Path) -> io::Result<Trashed> {
    let freedesktop = !cfg!(target_os = "macos") || std::env::var_os("XDG_DATA_HOME").is_some();
    let data = xdg("XDG_DATA_HOME", ".local/share");
    let mac = if freedesktop { PathBuf::new() } else { home().join(".Trash") };
    trash_in(path, &data.join("Trash"), mac)
        .map(|to| Trashed { to, kept_in: None })
        .or_else(|_| keep_in(path, &data.join("baude").join("trash")))
}

/// Where something moved to the trash is now, and (no trash to take it: on another disk than the trash's, or one it
/// can't write to) the folder of Baude's own it was moved to instead.
#[derive(Debug)]
struct Trashed {
    to: PathBuf,
    kept_in: Option<PathBuf>,
}

/// What was trashed moved back to where it was.
fn put_back(there: &Trashed, path: &Path) {
    if let Err(issue) = move_to(&there.to, path) {
        eprintln!("{} couldn't be put back from {}: {issue}", path.display(), there.to.display());
        return;
    }
    // (freedesktop's note of where it came from, beside files/)
    if let (Some(name), Some(base)) = (there.to.file_name(), there.to.parent().and_then(Path::parent))
        && there.kept_in.is_none()
    {
        let _ = fs::remove_file(base.join("info").join(format!("{}.trashinfo", name.to_string_lossy())));
    }
}

/// path moved into folder, whatever disk it's on, under a name nothing there has.
fn keep_in(path: &Path, folder: &Path) -> io::Result<Trashed> {
    mkdir(folder)?;
    let to = (1..)
        .map(|n| folder.join(numbered(path, n)))
        .find(|to| to.symlink_metadata().is_err())
        .expect("a name no file has");
    move_to(path, &to)?;
    Ok(Trashed { to, kept_in: Some(folder.to_path_buf()) })
}

/// A file or a folder moved to a path nothing has. On another disk it's copied whole, and only then removed.
fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let folder = from.symlink_metadata()?.is_dir();
    if let Err(issue) = copy_all(from, to) {
        let _ = if folder { fs::remove_dir_all(to) } else { fs::remove_file(to) };
        return Err(issue);
    }
    if folder {
        // (some of it may be gone by the time one can't be removed: the copy stays)
        return fs::remove_dir_all(from);
    }
    fs::remove_file(from).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

/// A file or a folder and all in it copied, a link in it as a link.
fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    #[cfg(unix)]
    if kind.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if !kind.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    mkdir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_all(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// A file's name, the nth of it in a folder: a b.jsonl, a b 2.jsonl.
fn numbered(path: &Path, n: usize) -> std::ffi::OsString {
    if n == 1 {
        return path.file_name().unwrap_or_default().to_os_string();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().map(|ext| format!(".{}", ext.to_string_lossy())).unwrap_or_default();
    format!("{stem} {n}{extension}").into()
}

/// trash, its trash given: freedesktop's base (files/ and info/), or (mac's empty) the folder it's moved into.
fn trash_in(path: &Path, base: &Path, mac: PathBuf) -> io::Result<PathBuf> {
    let freedesktop = mac.as_os_str().is_empty();
    let dir = if freedesktop { base.join("files") } else { mac };
    mkdir(&dir)?;
    for index in 1.. {
        let file = numbered(path, index);
        let target = dir.join(&file);
        let info = base
            .join("info")
            .join(format!("{}.trashinfo", file.to_string_lossy()));
        if target.symlink_metadata().is_ok() || freedesktop && info.symlink_metadata().is_ok() {
            continue;
        }
        if freedesktop {
            let path: String = path
                .as_os_str()
                .as_encoded_bytes()
                .iter()
                .map(|&b| {
                    if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                        char::from(b).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect();
            let date = jiff::Zoned::now().strftime("%Y-%m-%dT%H:%M:%S");
            write_atomic(
                &info,
                format!("[Trash Info]\nPath={path}\nDeletionDate={date}\n").as_bytes(),
            )?;
        }
        if let Err(issue) = fs::rename(path, &target) {
            if freedesktop {
                let _ = fs::remove_file(info);
            }
            return Err(issue);
        }
        return Ok(target);
    }
    unreachable!()
}

fn needs_launch(server: &Server, session: &Session) -> bool {
    if session.process.as_ref().is_none_or(|proc| proc.stopping) || crate::policy::outgrown(server, session) {
        return true;
    }
    // (one with less round it than it may have now isn't waited for)
    let sandbox = crate::policy::policy(server, session).sandbox;
    let changed = session.tools_changed || session.contained.is_some_and(|had| had != sandbox);
    !owes_turn(session)
        && (changed && !bot::at_work(server, session, 0)
            || !session.busy && (session.login_changed || crate::accounts::unsettled(&session.meta)))
}

/// How long an agent has, once its turn's over, to begin one on a message sent at that turn: none begun, it took the
/// message into the turn.
const FOLLOWS_S: f64 = 10.0;

/// Whether an agent between turns may still have a message of the chat's to answer: another started now would lose it.
pub(crate) fn owes_turn(session: &Session) -> bool {
    !session.busy && session.followed_at.is_some_and(|at| now() - at < FOLLOWS_S)
}

fn ensure(server: &mut Server, session: &mut Session) -> Result<(), Failure> {
    if !needs_launch(server, session) {
        return Ok(());
    }
    if session.process.as_ref().is_some_and(|proc| !proc.stopping) {
        // Promotion and first voice attachment can both change the server
        // list. Our adapters get that list at launch. Resume on the next
        // safe turn, preserving ongoing work and background tasks.
        if let Some(proc) = &mut session.process {
            proc.stop(true, true);
        }
        // (what its background work asks goes with it)
        asks_gone(server, session);
    }
    crate::accounts::settle(server, session).map_err(invalid)?;
    apply_safer_mode(session);
    if cancel_incompatible_mode(server, session) {
        session.save(&server.dir)?;
    }
    let adapter = !matches!(program(session.meta.model.as_deref()), "claude" | "apple" | "pi");
    if let Some(cwd) = Some(session.meta.cwd.as_str()).filter(|c| !c.is_empty()).filter(|c| !Path::new(c).is_dir()) {
        // (gone, and not made again before this: restore_folder's)
        return Err(Failure::Gone(crate::worktree::missing(cwd)));
    }
    // What the claude before ran is gone with it; heads attached told of its background tasks.
    if session.track.is_tracking() {
        let ended = session.track.forget();
        if !ended.is_empty() && !server.stopped.is_set() {
            let sid = session.session_id().to_owned();
            server.session_event(
                session,
                crate::server::own(&sid, &Out::TasksEnded { task_ids: ended }),
                true,
                None,
            );
        }
        server.dirty = true;
    }
    let program_name = program(session.meta.model.as_deref());
    if matches!(program_name, "claude" | "codex" | "antigravity")
        && let Some(dep) = crate::deps::missing_seen(program_name)
    {
        let feature = if program_name == "claude" {
            "report.claude".to_owned()
        } else {
            format!("programs.{program_name}")
        };
        return Err(invalid(crate::deps::say(&dep, &feature)));
    }
    // (worked out again at every launch: whoever started it may do less here now, and its model may have changed)
    let contained = crate::policy::launch(server, session).map_err(invalid)?;
    let resumed = session.transcript(&server.dir).is_some();
    // (a new agent, its model's perhaps: how it says what it writes learned again; nothing of the last one's going)
    session.streamed = false;
    session.acting = false;
    session.acting_by.clear();
    session.doing.clear();
    session.peeks.clear();
    if session.process.is_some() {
        cancel_routes(session, |conn, reply| server.send(conn, reply));
    }
    session.process = Some(if adapter {
        // (Codex's App Server, agy's ACP: hostsetup.rs's adapters, said as claude's stream-json)
        crate::hostsetup::spawn_adapter(server, session).map_err(invalid)?
    } else if let Some(start) = {
        // (a model of another host's, run there as an agent whose tools are here: proxied.rs)
        let proxied = crate::models::proxied(session.meta.model.as_deref()).is_some();
        proxied
            .then(|| {
                let told = crate::bot::told(server, session).0;
                let tools = crate::agenttools::agent_tools(server, session);
                crate::proxied::start(server, session, told, tools)
            })
            .flatten()
    } {
        crate::proxied::spawn(start, server.agents.clone())
    } else {
        let (told, bot_folder) = crate::bot::told(server, session);
        let tools = crate::agenttools::agent_tools(server, session).filter(|_| !session.meta.asks);
        let settings = (session.meta.asks || contained != crate::policy::Sandbox::None).then(|| {
            crate::policy::claude_settings(&server.dir, contained, &session.meta.cwd, bot_folder.as_deref())
        });
        if program(session.meta.model.as_deref()) == "pi" {
            // (pi here writes its session itself: a run of it elsewhere no more)
            crate::proxied::release(session.meta.cli_id.as_deref().filter(|s| !s.is_empty()).unwrap_or(session.session_id()));
        }
        let deferred = session.meta.next_permission_mode.as_deref() == Some(BYPASS) && program_name == "claude";
        let agent = launch_local(session, deferred, |session| {
            Agent::spawn(session, resumed, told, bot_folder.as_deref(), server.agents.clone(), tools, settings)
        })?;
        if deferred {
            let _ = session.save(&server.dir);
        }
        agent
    });
    session.tools_changed = false;
    session.contained = Some(contained);
    session.login_changed = false;
    session.followed_at = None;
    session.queue_due = false;
    crate::accounts::agent_started(server, session);
    server
        .updated
        .insert(session.session_id().to_owned(), Instant::now());
    server.dirty = true;
    Ok(())
}

/// Rebuild the entire agent response, retaining only its original prompt ID.
fn restricted_denial(session: &Session, said: &crate::agentmsg::HeadSaid, value: &Value) -> Option<Value> {
    if !said.is("control_response") || said.response.response.behavior.as_deref() != Some("deny") {
        return None;
    }
    let pending = session.asks.get(&ask_key(&said.response.request_id)?)?;
    // A denial with text is the protocol for a free-form answer.
    if pending.question()
        && value["response"]["response"].get("message")
            .is_some_and(|text| !text.is_null() && text.as_str() != Some(""))
    {
        return None;
    }
    let message = crate::wording::say("agent_access.denied_tool", &[]);
    Some(Out::decided(pending.id.clone(), Decision::Deny { message }).line())
}

#[cfg(test)]
pub(crate) fn member_denial(request_id: &Value) -> Value {
    let mut session = Session::default();
    let held = Held::of(json!({"request_id":request_id, "request":{"tool_name":"Bash"}}));
    let raw = Out::decided(held.id.clone(), Decision::Deny { message: "member supplied text".into() }).line();
    session.asks.insert(ask_key(&held.id).unwrap(), held);
    restricted_denial(&session, &crate::agentmsg::HeadSaid::of(&raw), &raw).unwrap()
}

/// Check again at delivery because the periodic listing can be stale.
/// An idle Claude process must resume the newer transcript after Desktop
/// stops writing. Never replace a process in the middle of its own turn.
fn desktop_changed(session: &Session) -> io::Result<bool> {
    if !session.meta.desktop || session.busy || !session.asks.is_empty() {
        return Ok(false);
    }
    let Some(path) = session.meta.path.as_deref().or(session.scan.transcript_path.as_deref()) else {
        return Ok(false);
    };
    let stat = fs::metadata(path)?;
    let modified = crate::platform::mtime_ns(&stat) as f64 / 1e9;
    if crate::desktopchats::active(stat.len(), modified, session.meta.written, now()) {
        return Err(io::Error::other(crate::wording::say("host_errors.active_elsewhere", &[])));
    }
    Ok(session.process.is_some() && session.meta.written.is_some_and(|own| stat.len() > own))
}

fn desktop_ready(server: &Server, session: &mut Session) -> io::Result<()> {
    if desktop_changed(session)? {
        crate::rotate::let_go(server, session);
    }
    Ok(())
}

fn input(
    server: &mut Server,
    conn: u64,
    msg: &Value,
    session: &mut Session,
    mut value: Value,
    start: bool,
) -> Result<(), Failure> {
    let sid = session.session_id().to_owned();
    // (who it's from, as the host itself says: a queue it sends, a task's start. A head's own word for it isn't taken)
    let named = msg.get("_sender").filter(|_| start || conn == 0);
    // (what's read of it, read once: value itself is what's passed on, edited where it is)
    let said = crate::agentmsg::HeadSaid::of(&value);
    // Direct and held sends use the acting connection. The host's own
    // deliveries (conn 0) check their saved writers before joining text.
    if !start && conn != 0 && let Some(needs_shell) = input_access(&said, &value)
        && let Err(cap) = Writer::from_connection(server, conn).check(server, session, needs_shell)
    {
        let refused = || Failure::Reply(agent_access::refusal(server, req_of(msg), cap).into());
        value = restricted_denial(session, &said, &value).ok_or_else(refused)?;
    }
    // (a conversation lost is its owner's to lose)
    if conn != 0 && !start && said.request.subtype.as_deref() == Some("rewind_conversation") && !crate::access::owns(server, conn, session) {
        return Err(Failure::Reply(denied(server, req_of(msg), Level::HostWrite).into()));
    }
    // (who a message is from is this host's own to say: a start's, cleaned already, or a delivery of its own)
    let own;
    let msg = if conn != 0 && !start && msg.get("_sender").is_some() {
        let mut m = msg.clone();
        m.as_object_mut().map(|m| m.remove("_sender"));
        own = m;
        &own
    } else {
        msg
    };
    match said.kind.as_deref() {
        // A completed Realtime utterance is already answered by the audio
        // model. Append it to both histories without starting a second turn.
        Some("realtime_message") => {
            if program(session.meta.model.as_deref()) != "codex" || !session.keeps_transcript()
                || session.meta.ephemeral || session.meta.archived
                || !server.allowed(conn, Level::HostWrite, Some(session))
                || !server.allowed(conn, Level::BaudeWrite, Some(session))
                || !session.viewers.contains_key(&conn)
            {
                return Err(invalid("Cannot record voice in this chat"));
            }
            let role = match said.role.as_deref() {
                Some(role @ ("user" | "assistant")) => role,
                _ => return Err(invalid("Invalid voice role")),
            };
            let text = said.text.as_deref().map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 65536)
                .ok_or_else(|| invalid("Invalid voice text"))?;
            ensure(server, session)?;
            let uuid = new_id();
            let message = json!({"role":role,"content":[{"type":"text","text":text}]});
            crate::hostkept::keep(server, session, role, &message, Some(&uuid));
            server.session_event(session, crate::server::claude(&sid,
                &json!({"type":role,"uuid":uuid,"message":message})), true, None);
            session.process.as_ref().unwrap().send(value.clone());
            if role == "user" {
                written_in(&mut session.meta, || text.into());
                reuse(session);
                session.meta.said = Some(now());
                session.save(&server.dir)?;
                server.dirty = true;
            }
        }
        Some("user") => {
            let given = said.uuid.clone().filter(|u| is_id(u));
            // (a message sent again, its head unsure it arrived: taken once, whether it's gone to the agent or still
            // waits in the queue it was put in the first time; the phone resends by its uuid, P336)
            if given.as_ref().is_some_and(|g| known(session, g)) {
                return Ok(());
            }
            if program(session.meta.model.as_deref()) != "claude" {
                let place = crate::attached::place(&server.dir, crate::policy::contained(server, session));
                crate::attached::documents_as_files(&place, server.name(), &sid, &mut value["message"]["content"])
                    .map_err(|why| invalid(&why))?;
            }
            // (what the host gives a chat itself is held back by what gives it: conn 0 here is a queue being sent)
            if (start || conn != 0) && queue_paused(&server.dir, session) {
                // One that isn't kept may be gone before it's back, with nobody told: refused, saying why.
                if start && session.meta.ephemeral {
                    return Err(invalid(out_said(&session.meta)));
                }
                // Ordinary and held sends, and a start's own message, wait for the subscription.
                desktop_ready(server, session)?;
                keep_queued(server, conn, msg, named, session, &value)?;
                return Ok(());
            }
            let at_turn = session.busy;
            desktop_ready(server, session)?;
            ensure(server, session)?;
            // (behind one its agent's still to answer: owes_turn)
            let owed = owes_turn(session);
            if let Some(given) = &given {
                took(&mut session.meta, given);
            }
            let uuid = given.unwrap_or_else(new_id);
            value["uuid"] = json!(uuid);
            let meta = &mut session.meta;
            meta.cut = None;
            meta.resume_at = None;
            // A start's own prompt leaves its draft mark as it is; written in, it's a chat.
            if !start {
                written_in(meta, || said_text(&value["message"]["content"], "\n"));
            }
            let sender = named
                .cloned()
                .unwrap_or_else(|| serde_json::to_value(sender_of(server, conn, msg)).unwrap_or_default());
            let speaks = sender["kind"] == "operator";
            if conn != 0 && (sender.is_null() || speaks) && session.meta.ended.is_some() {
                let ended = session.meta.ended.clone();
                session.meta.set_seen(crate::access::reader(server, conn).as_deref(), ended);
            }
            // (a turn is theirs whose message began it: what its tokens are counted to, and who its questions are for)
            if !at_turn {
                session.meta.turn_by = sender["operator"].as_str().map(str::to_owned).or_else(|| session.meta.operator.clone());
            }
            if sender.is_object() {
                if !value["message"].is_object() {
                    value["message"] = json!({});
                }
                // (its agent's told who's speaking when it isn't the one whose chat it is)
                // (one from before there were operators is this machine's own)
                let own = server.operators.own().filter(|_| session.meta.started_by.is_none());
                let owner = session.meta.operator.as_deref().or(own);
                if !speaks {
                    value["message"]["content"] = said_by(&sender, None, &value["message"]["content"]);
                } else if owner.is_some() && sender["operator"].as_str() != owner {
                    let owner = server.operators.name(owner.unwrap_or_default());
                    value["message"]["content"] = said_by(&sender, Some(&owner), &value["message"]["content"]);
                }
                let path = senders_path(&server.dir, &sid);
                let mut senders = if path.exists() {
                    read_json(&path).filter(Value::is_object)
                } else {
                    Some(json!({}))
                };
                if let Some(senders) = senders.as_mut() {
                    senders[&uuid] = sender.clone();
                    if !session.meta.ephemeral {
                        write_json_indented(&path, senders)?;
                    }
                    session.meta.senders += 1;
                }
            }
            session.process.as_ref().unwrap().send(value.clone());
            // (a chat whose transcript the host keeps: kept in it, or held till it's taken in: hostkept.rs)
            crate::hostkept::sent(server, session, &value, start, at_turn);
            if (at_turn || owed) && !session.keeps_transcript() {
                session.sent_at_turn = true; // (claude's own to take into the turn, or after it)
            }
            // (told those attached at once, held or not: BaudeInternal#694)
            if !start {
                server.session_event(session, crate::server::own(&sid, &Out::Said { uuid: uuid.clone(), message: value["message"].clone() }), true, Some(conn));
            }
            reuse(session);
            session.busy = true;
            session.turn_began = Some(now());
            session.meta.said = Some(now());
            session.save(&server.dir)?;
            server.dirty = true;
        }
        Some("control_response") => {
            let rid = ask_key(&said.response.request_id).unwrap_or_default();
            let allows = said.response.response.behavior.as_deref() == Some("allow");
            // (the first answer counts)
            if conn != 0 && allows && !session.asks.contains_key(&rid) {
                return Err(invalid("That permission is no longer waiting"));
            }
            // Somebody who may write to it but not run a shell here allows what was asked, as it was asked: not another
            // command in its place, nor a rule for later.
            if conn != 0 && allows && server.level(conn) < Level::HostWrite {
                let held = &session.asks[&rid];
                let mut input = held.input();
                let answers = &value["response"]["response"]["updatedInput"]["answers"];
                if held.question() && input.is_object() && answers.is_object() {
                    input["answers"] = answers.clone();
                }
                value = Out::decided(held.id.clone(), Decision::Allow { updated_input: input }).line();
            }
            if said.response.response.behavior.as_deref() == Some("allow") && said.response.response.updated_input.is_none() {
                let Some(held) = session.asks.get(&rid) else {
                    return Err(invalid("That permission is no longer waiting"));
                };
                value["response"]["response"]["updatedInput"] = held.input();
            }
            if session
                .asks
                .remove(&rid)
                .is_some_and(|held| held.question())
            {
                crate::inbox::question_closed(server, &sid, &rid, true);
            }
            session.ask_due.remove(&rid);
            if let Some(proc) = &session.process {
                proc.send(value);
            }
            server.dirty = true;
        }
        Some("control_request") => {
            let rid = said.request_id.clone();
            let req = &said.request;
            let kind = req.subtype.as_deref().unwrap_or_default();
            if kind == "initialize" {
                if let Some(kept) = session.meta.init.as_ref().filter(|_| {
                    session
                        .process
                        .as_ref()
                        .is_none_or(|proc| !proc.initializing)
                }) {
                    let mut result = kept.value();
                    if !crate::claude_models::other_account(&server.identity, &session.meta) {
                        result["models"] = json!(server.claude_models());
                    }
                    result["current_permission_mode"] = json!(session.meta.mode);
                    server.send(
                        conn,
                        crate::server::own(&sid, &Out::answer(rid, Answer::Given(result))),
                    );
                } else {
                    let can_start = agent::claude().is_some();
                    if can_start && !start && conn != 0 && needs_launch(server, session) {
                        Writer::from_connection(server, conn).check(server, session, false)
                            .map_err(|cap| Failure::Reply(agent_access::refusal(server, req_of(msg), cap).into()))?;
                    }
                    session.init.push((conn, rid));
                    if can_start {
                        ensure(server, session)?;
                    }
                }
                return Ok(());
            }
            // A model of another program picked: a Bot is rotated onto it (its conversation archived as a past thread,
            // as rotate_to does; nothing said in it: just moved), and a chat with nothing said in it is moved onto it.
            // A chat with a conversation can't be carried on by another kind of model.
            if kind == "set_model"
                && let Some(model) = req.given("model")
                && program(Some(&model)) != program(session.meta.model.as_deref())
            {
                let moved = if session.meta.bot.is_some() {
                    crate::rotate::rotate_to(server, session, &model, None).map(|_| ())
                } else if session.transcript(&server.dir).is_none() {
                    crate::rotate::move_fresh(server, session, &model)
                } else {
                    Err(crate::wording::say("host_errors.other_model", &[]))
                };
                match moved {
                    Ok(()) => {
                        server.dirty = true;
                        server.send(conn, crate::server::own(&sid, &Out::answer(rid, Answer::Empty {})));
                        // (heads waiting on its initialize: the new program started for them)
                        if !session.init.is_empty() {
                            ensure(server, session)?;
                        }
                    }
                    Err(error) => {
                        server.send(conn, crate::server::own(&sid, &Out::refused(rid, error)));
                    }
                }
                return Ok(());
            }
            let set = |field: &str| req.given(field);
            match kind {
                "set_model" if set("model").is_some() => {
                    let next = set("model");
                    // A proxied process binds its destination when it starts.
                    // Keep the transcript and resume on the new route next turn.
                    if !session.busy && next != session.meta.model
                        && (crate::models::proxied(next.as_deref()).is_some()
                            || crate::models::proxied(session.meta.model.as_deref()).is_some())
                    {
                        crate::rotate::let_go(server, session);
                        session.meta.init = None;
                    }
                    session.meta.model = next;
                    cancel_incompatible_mode(server, session);
                }
                "set_permission_mode" => {
                    if let Some(mode) = set("mode") {
                        prepare_mode(session, mode);
                    }
                }
                "set_effort" if set("effort").is_some() => session.meta.effort = set("effort"),
                _ => {}
            }
            if kind == "apply_flag_settings" {
                if let Some(effort) = &req.settings.effort_level {
                    session.meta.effort = effort.as_ref().and_then(Value::as_str).map(str::to_owned);
                }
                if let Some(fast) = &req.settings.fast_mode {
                    session.meta.fast = *fast == Some(true) && matches!(program(session.meta.model.as_deref()), "claude" | "codex");
                }
            }
            if program(session.meta.model.as_deref()) == "codex" {
                // (Codex's effort: its model's own where the one kept isn't one it has; codex.rs)
                let catalog = crate::codex::catalog(Some(&crate::accounts::profile(&session.meta)));
                let model = session.meta.model.as_deref().filter(|s| !s.is_empty()).unwrap_or_default().to_owned();
                if kind == "set_model" || req.settings.fast_mode.is_some() {
                    session.meta.fast &= crate::codex::fast_support(&catalog, &model) != Some(false);
                }
                session.meta.effort = crate::codex::effort_of(
                    &catalog,
                    &model,
                    session.meta.effort.as_deref().filter(|s| !s.is_empty()).map(str::to_owned)
                );
            }
            session.save(&server.dir)?;
            if kind == "set_model" {
                // (another program's model: on another subscription)
                crate::accounts::tell(server, session);
            }
            if kind == "rewind_conversation" {
                session.queue_held = session.busy;
                ensure(server, session)?;
            }
            // (Stop while the agent waits on an ask: the ask refused first, as Claude Code's own Esc does; else the
            // interrupt waits behind the answer the agent's blocked on, and Stop seemed not to work: owner, 2026-12-14)
            if kind == "interrupt" && !session.asks.is_empty() && session.process.as_ref().is_some_and(|p| !p.stopping) {
                let waiting: Vec<String> = session.asks.keys().cloned().collect();
                for rid in waiting {
                    let Some(held) = session.asks.remove(&rid) else { continue };
                    session.ask_due.remove(&rid);
                    if held.question() {
                        crate::inbox::question_closed(server, &sid, &rid, false);
                    }
                    if let Some(proc) = &session.process {
                        let denied = Decision::Deny { message: "The user stopped this turn.".into() };
                        proc.send(Out::decided(held.id.or(Some(RpcId::Text(rid))), denied).line());
                    }
                }
                server.dirty = true;
            }
            if kind == "get_context_usage" && let Some(usage) = &session.meta.context_usage {
                // What it last said, categories too: the listing has its count only.
                server.send(
                    conn,
                    crate::server::own(&sid, &Out::answer(rid, Answer::Context(Box::new(usage.clone())))),
                );
            } else if let Some(proc) = session.process.as_ref().filter(|p| !p.stopping) {
                // (the turn has INTERRUPT_GRACE to end; pressed again meanwhile, it isn't put off)
                if kind == "interrupt" && session.busy && session.interrupted.is_none() {
                    session.interrupted = Some(Instant::now());
                }
                let changes = context_changes(kind, None);
                let key = format!("srv_{}", server.token());
                if kind == "set_permission_mode" && let Some(mode) = set("mode") {
                    request_mode(&mut session.pending_modes, key.clone(), mode, req.save_for_next_launch == Some(true));
                    // This is a host capability, not part of the CLI request.
                    if let Some(request) = value["request"].as_object_mut() {
                        request.remove("save_for_next_launch");
                    }
                }
                session.routes.insert(key.clone(), (conn, rid));
                value["request_id"] = json!(key);
                proc.send(value);
                // (its window changed: asked after it, so every app's count is the new one's)
                if changes {
                    ask_context(server, session);
                }
            } else {
                let result = match kind {
                    "get_settings" => Answer::Settings {
                        applied: Applied {
                            model: session.meta.model.clone(),
                            effort: session.meta.effort.clone(),
                            fast_mode: Some(session.meta.fast),
                        },
                    },
                    "interrupt" => Answer::Running { running: false },
                    // (Codex's: said by it as it goes, none yet)
                    "get_context_usage" if program(session.meta.model.as_deref()) == "codex" => {
                        Answer::NoContext { show_without_limit: true }
                    }
                    _ => Answer::Empty {},
                };
                server.send(
                    conn,
                    crate::server::own(&sid, &Out::answer(rid, result)),
                );
            }
            server.dirty = true;
        }
        _ => {
            if let Some(proc) = &session.process {
                proc.send(value);
            }
        }
    }
    server.updated.insert(sid, Instant::now());
    Ok(())
}

pub(crate) fn agent_event(server: &mut Server, event: Event) {
    let (sid, pid) = match &event {
        Event::Message(sid, pid, _) | Event::Exit(sid, pid, _) => (sid.clone(), *pid),
    };
    let Some(mut session) = server.sessions.remove(&sid) else {
        return;
    };
    if let Event::Message(_, _, msg) = &event
        && session.process.as_ref().is_some_and(|p| p.pid() == pid)
    {
        // (what's the host's own of it, an adapter's notes for it, taken here: not a head's)
        if crate::accounts::claude_message(server, &mut session, &crate::agentmsg::Said::of(msg), msg) {
            server.sessions.insert(sid, session);
            return;
        }
    }
    let Some(proc) = session.process.as_mut().filter(|proc| proc.pid() == pid) else {
        server.sessions.insert(sid, session);
        return;
    };
    match event {
        Event::Message(_, _, mut msg) => {
            // (what of it the host reads, read once: the message itself goes on to heads as it was said)
            let said = crate::agentmsg::Said::of(&msg);
            let kind = said.kind.clone().unwrap_or_default();
            if kind == "control_response" {
                let response = said.response.unwrap_or_default();
                let rid = response.request_id.as_deref().unwrap_or_default();
                let gave = response.response.as_ref().unwrap_or(&Value::Null);
                if rid == "baude_1" && proc.initializing {
                    proc.initializing = false;
                    if response.succeeded() {
                        let given = gave;
                        session.meta.init = Some(crate::agentinit::AgentInit::of(given));
                        let other = crate::claude_models::other_account(&server.identity, &session.meta);
                        if !other && crate::models::model_program(session.meta.model.as_deref()) == "claude" {
                            crate::claude_models::learn(server, given);
                        }
                        msg["response"]["response"] = if given.is_object() { given.clone() } else { json!({}) };
                        if !other {
                            msg["response"]["response"]["models"] = json!(server.all_models());
                        }
                        let _ = session.save(&server.dir);
                        server.info_dirty.set();
                        if session.meta.context_usage.is_none() {
                            ask_context(server, &mut session);
                        }
                    }
                    for (conn, theirs) in session.init.drain(..) {
                        msg["response"]["request_id"] = json!(theirs);
                        server.send(conn, crate::server::claude(&sid, &msg));
                    }
                } else if session.renames.contains_key(rid) {
                    let rid = rid.to_owned();
                    let by_claude = response.succeeded();
                    finish_rename(server, &mut session, &rid, by_claude);
                } else if session.context_route.as_deref() == Some(rid) {
                    session.context_route = None;
                    if response.succeeded() {
                        let given::Object(usage) = given::read_as(gave).unwrap_or_default();
                        keep_context(server, &mut session, usage);
                    }
                    if std::mem::take(&mut session.context_pending) {
                        ask_context(server, &mut session);
                    }
                    server.sessions.insert(sid, session);
                    return;
                } else {
                    if finish_mode(&mut session, rid, response.succeeded(), response.error.as_deref()) {
                        let saved = session.save(&server.dir);
                        if !response.succeeded() {
                            if saved.is_ok() {
                                msg["response"]["next_permission_mode"] = json!("bypassPermissions");
                            } else {
                                session.meta.next_permission_mode = None;
                            }
                        }
                    }
                    if let Some((conn, theirs)) = session.routes.remove(rid) {
                        if response.succeeded() && gave.get("running") == Some(&Value::Bool(false)) {
                            session.busy = false;
                            session.interrupted = None;
                        }
                        msg["response"]["request_id"] = json!(theirs);
                        server.send(conn, crate::server::claude(&sid, &msg));
                    }
                }
            } else if kind == "control_request" {
                // (its number said back as it came: a string or a number)
                let held = Held::of(msg.clone());
                let request = &held.asked;
                if request.subtype.as_deref() != Some("can_use_tool") {
                    let error = format!("baude-server: unsupported {}", display(&msg["request"]["subtype"]));
                    proc.send(Out::refused(held.id, error).line());
                } else if request.tool_name.as_deref().is_some_and(|tool| {
                    let input = request.input.as_ref().and_then(Option::as_ref).unwrap_or(&Value::Null);
                    session.allowed.contains(tool) || crate::agenttools::runs_unasked(&session.meta, tool, input)
                        || crate::attached::places(&server.dir).iter().any(|place| crate::attached::reads(place, &sid, tool, input))
                }) {
                    proc.send(Out::decided(held.id, held.asked.allowed()).line());
                } else if let Some(rid) = ask_key(&held.id) {
                    let rid = rid.as_str();
                    let question = held.question();
                    let input = held.input();
                    session.asks.insert(rid.to_owned(), held);
                    if question {
                        // (its questions in the Inbox too)
                        let input = crate::given::read_as(&input).unwrap_or_default();
                        crate::inbox::question(server, &session, rid, &input);
                    }
                    if let Some(wait) = ask_timeout(&session) {
                        session
                            .ask_due
                            .insert(rid.to_owned(), Instant::now() + wait);
                    }
                    server.session_event(
                        &session,
                        crate::server::claude(&sid, &msg),
                        false,
                        None,
                    );
                }
            } else {
                if kind == "system" && said.subtype_is("init") {
                    // The MCP servers it has, by their names: info's tool_names.
                    let had = server.identity.mcp_servers.clone();
                    let mut named: BTreeSet<String> = had.iter().flatten().cloned().collect();
                    named.extend(said.mcp_servers.iter().filter_map(|m| m.name.clone()));
                    let named: Vec<String> = named.into_iter().collect();
                    if had.as_ref() != Some(&named) && !(named.is_empty() && had.is_none()) {
                        server.identity.mcp_servers = Some(named);
                        let _ =
                            write_json_indented(&server.dir.join("server.json"), &server.identity);
                        server.info_dirty.set();
                    }
                }
                if kind == "system"
                    && said.subtype_is("init")
                    && program(session.meta.model.as_deref()) != "codex"
                    && let Some(cli) = said.session_id.as_deref().filter(|s| is_id(s))
                    && cli != session.meta.cli_id.as_deref().filter(|s| !s.is_empty()).unwrap_or(&sid)
                {
                    session.meta.cli_id = Some(cli.to_owned());
                    session.meta.path = Default::default();
                    let _ = session.save(&server.dir);
                }
                if matches!(kind.as_str(), "assistant" | "stream_event") && said.top() {
                    if !session.busy {
                        session.turn_began = Some(now());
                    }
                    session.busy = true;
                }
                if kind == "stream_event" && said.parent().is_none() {
                    // (its text said as it's written: the same text come whole after is late)
                    session.streamed = true;
                }
                if matches!(kind.as_str(), "stream_event" | "assistant") {
                    let streamed = session.streamed;
                    let acting = note_acting(&mut session.acting_by, &said, streamed);
                    if acting != session.acting {
                        session.acting = acting;
                        server.dirty = true;
                    }
                }
                if kind == "assistant" && said.top() {
                    server.dirty |= note_doing(&mut session, &said);
                }
                if kind == "assistant" && said.top() {
                    let began = session.meta.said;
                    crate::inbox::delivered(server, &sid, None, began);
                }
                server.dirty |= session.track.follow(&said);
                if kind == "result" {
                    crate::autofix::turn_over(&mut session, now());
                    let result: crate::telemetry::TurnResult = crate::given::read_as(&msg).unwrap_or_default();
                    crate::hostsetup::turn_ended(server, &mut session, &said, &result);
                    session.busy = false;
                    session.interrupted = None;
                    session.acting = false;
                    session.acting_by.clear();
                    crate::inbox::turn_over(server, &session, &said);
                    asks_gone(server, &mut session);
                    session.ask_due.clear();
                    session.meta.said = Some(now());
                    session.meta.cut = Default::default();
                    let mut end: Option<wire::TurnEnd> = None;
                    note_written(&server.dir, &mut session);
                    if let Some(path) = session.transcript(&server.dir)
                        && let Ok(stat) = fs::metadata(path)
                    {
                        if session.meta.spawned_by.is_none()
                            && session.meta.task_run.is_none()
                        {
                            let uuid = said.uuid.clone().filter(|u| crate::state::is_id(u)).unwrap_or_else(new_id);
                            msg["uuid"] = json!(uuid);
                            end = Some(wire::TurnEnd { uuid, size: (stat.len() as i64).into() });
                            session.meta.ended = end.clone();
                            let past = |s: &wire::TurnEnd| s.size.as_i64().unwrap_or(0) > stat.len() as i64;
                            if session.meta.seen.as_ref().is_some_and(past) {
                                session.meta.seen = Default::default();
                            }
                            session.meta.seen_by.retain(|_, seen| !past(seen));
                        }
                    }
                    // Told as it happens, so a turn too short for a listing to see isn't missed.
                    let ended = wire::TurnEnded {
                        session: sid.clone(),
                        uuid: Some(end.as_ref().map(|e| e.uuid.clone())),
                        size: Some(end.as_ref().map(|e| e.size.clone())),
                        result: Some(said.result_str().map(str::to_owned)),
                        is_error: Some(said.is_error.truthy()),
                        cost: Some(said.total_cost_usd.clone()),
                        turns: Some(said.num_turns.clone()),
                        duration_ms: Some(said.duration_ms.clone()),
                        ..Default::default()
                    };
                    let archived = session.meta.archived;
                    for (&conn, c) in &server.connections {
                        if c.subscribed
                            && (c.archived || !archived)
                            && server.allowed(conn, Level::BaudeRead, Some(&session))
                        {
                            server.send(conn, ended.clone());
                        }
                    }
                }
                // (what its agent's message wrote to its transcript read off the host's lock (a stream event writes
                // nothing): read under it, each message's new lines (a picture's base64, a MB at a time) held every
                // other request up: BaudeInternal#618)
                if kind != "stream_event" {
                    scan_soon(server, &mut session);
                }
                if kind == "result" {
                    let _ = session.save(&server.dir);
                }
                server.session_event(
                    &session,
                    crate::server::claude(&sid, &msg),
                    true,
                    None,
                );
                if context_progress(&said) {
                    // A burst of replies needs only one follow-up count. Let the
                    // current answer update the meter before asking again.
                    if session.context_route.is_some() {
                        session.context_pending = true;
                    } else {
                        ask_context(server, &mut session);
                    }
                } else if context_changes(&kind, said.subtype.as_deref()) && kind != "result" {
                    ask_context(server, &mut session);
                }
                if kind == "result" {
                    ask_context(server, &mut session);
                    // (its tasks' asks it took: answered; a task's run's chat: its Bot told)
                    let text = said.result_text();
                    crate::tasks::turn_over(server, &sid, &text, said.is_error.truthy());
                    let over = if said.subtype_is("error_during_execution") {
                        "stopped"
                    } else if said.is_error.truthy() {
                        "failed"
                    } else {
                        "finished"
                    };
                    crate::tasks::chat_over(server, &mut session, &text, over);
                    let followed = std::mem::take(&mut session.sent_at_turn)
                        || server
                            .setup
                            .kept
                            .get_mut(&sid)
                            .is_some_and(|k| std::mem::take(&mut k.followed));
                    session.followed_at = followed.then(now);
                    crate::bot::child_finished(server, &mut session, followed);
                    let held = std::mem::take(&mut session.queue_held);
                    session.queue_left = held && queued(&session);
                    // (an account picked meanwhile: this agent's done, and gone before the chat's carried there, so all
                    // it wrote is. One with work of its own going on is left to that till the chat's next message.)
                    if crate::accounts::unsettled(&session.meta)
                        && !owes_turn(&session)
                        && !crate::bot::at_work(server, &session, 0)
                        && let Some(proc) = session.process.as_mut().filter(|p| !p.stopping)
                    {
                        proc.stop(true, true);
                    }
                    if !held
                        && !session.busy
                        && !server.stopped.is_set()
                        && session.deleting.is_none()
                        && !session.meta.archived
                        && queued(&session)
                    {
                        let going = session.process.as_ref().is_some_and(|p| !p.stopping);
                        if going && !(owes_turn(&session) && crate::accounts::unsettled(&session.meta)) {
                            wait_or_send(server, &mut session);
                        } else {
                            // (as its agent's gone, or has answered what it was sent at the turn: waits_paused)
                            session.queue_due = true;
                        }
                    }
                }
            }
        }
        Event::Exit(_, _, code) => {
            // Renames it never answered: written here.
            for key in session.renames.keys().cloned().collect::<Vec<_>>() {
                finish_rename(server, &mut session, &key, false);
            }
            let Some(proc) = session.process.as_mut() else {
                server.sessions.insert(sid, session);
                return;
            };
            let stopping = proc.stopping;
            let restarting = proc.restarting;
            let at_turn = session.busy;
            if session.busy && !server.stopped.is_set() && !restarting {
                // (a task's run's chat, stopped or gone before its turn's end: its Bot told)
                let said = if stopping {
                    "stopped".to_owned()
                } else {
                    format!("claude exited ({})", code.map_or_else(|| "None".to_owned(), |c| c.to_string()))
                };
                crate::tasks::chat_over(
                    server,
                    &mut session,
                    &said,
                    if stopping { "stopped" } else { "failed" },
                );
            }
            crate::tasks::agent_gone(server, &sid);
            crate::shellmcp::release(&sid);
            session.process = None;
            cancel_routes(&mut session, |conn, reply| server.send(conn, reply));
            session.context_route = None;
            session.context_pending = false;
            session.busy = false;
            session.interrupted = None;
            session.acting = false;
            session.acting_by.clear();
            session.doing.clear();
            session.peeks.clear();
            // Its claude's gone: what it ran with it; heads told of background tasks only for a restart.
            let ended = session.track.forget();
            if restarting && !ended.is_empty() && !server.stopped.is_set() {
                server.session_event(
                    &session,
                    crate::server::own(&sid, &Out::TasksEnded { task_ids: ended }),
                    true,
                    None,
                );
            }
            asks_gone(server, &mut session);
            crate::inbox::agent_gone(server, &session);
            let error = format!(
                "claude exited ({})",
                code.map_or_else(|| "None".to_owned(), |code| code.to_string())
            );
            for (conn, theirs) in session.init.drain(..) {
                server.send(
                    conn,
                    crate::server::own(&sid, &Out::refused(theirs, error.clone())),
                );
            }
            // An idle exit must not claim another writer's growth.
            if !session.meta.desktop || at_turn {
                note_written(&server.dir, &mut session);
            }
            let _ = session.rescan(&server.dir);
            let _ = session.save(&server.dir);
            if !server.stopped.is_set() && !restarting {
                let exited = wire::Exited {
                    session: sid.clone(),
                    code: Some(code.map(|c| i64::from(c).into())),
                    stopped: stopping.then_some(true),
                    ..Default::default()
                };
                server.session_event(&session, exited, true, None);
            }
            let due = std::mem::take(&mut session.queue_due);
            if (at_turn || due) && !server.stopped.is_set() && session.deleting.is_none() {
                // (its turn over, stopped outright: what was queued at it sent now)
                let held = std::mem::take(&mut session.queue_held);
                session.queue_left = held && queued(&session);
                if !held && queued(&session) {
                    wait_or_send(server, &mut session);
                }
            }
        }
    }
    crate::hostkept::after(server, &session);
    server.dirty = true;
    server.updated.insert(sid.clone(), Instant::now());
    let pending = if session.process.is_none() {
        session.deleting.take()
    } else {
        None
    };
    server.sessions.insert(sid, session);
    if server.inbox.woken {
        // (an Inbox answer waiting on this chat, now its turn's over)
        crate::inbox::deliver(server);
    }
    if let Some((conn, request)) = pending {
        // A delete accepted earlier remains authorized when the requesting head disconnects.
        if let Ok(decoded) = Request::decode(&request)
            && let Some(answer) = handle(server, conn, &decoded, &request)
        {
            server.send(conn, answer);
        }
    }
}

/// How long its transcript is as its own claude left it: listed, so a head can tell another writer's lines.
fn note_written(dir: &Path, session: &mut Session) {
    session.meta.written = session
        .transcript(dir)
        .and_then(|path| fs::metadata(path).ok())
        .map(|stat| stat.len());
}

/// A chat's size from its transcript as it is now: (bytes, messages, images).
pub(crate) fn chat_size(path: Option<&Path>) -> io::Result<(u64, u64, u64)> {
    fn images(content: &Value) -> u64 {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b.is_object())
            .map(|b| u64::from(b["type"] == "image") + images(&b["content"]))
            .sum()
    }
    let Some(path) = path.filter(|p| p.exists()) else {
        return Ok((0, 0, 0));
    };
    let bytes = fs::metadata(path)?.len();
    let (mut messages, mut pictures) = (0u64, 0u64);
    let mut replies = BTreeSet::new();
    let mut lines = FileLines::open(path, 0)?;
    while let Some(line) = lines.next() {
        let Ok(d) = serde_json::from_str::<Value>(&String::from_utf8_lossy(line)) else {
            continue;
        };
        let kind = d["type"].as_str().unwrap_or_default();
        if !matches!(kind, "user" | "assistant") || truthy(&d["isMeta"]) || truthy(&d["turnCompanion"]) || truthy(&d["isCompactSummary"]) {
            continue;
        }
        let content = &d["message"]["content"];
        pictures += images(content);
        if kind == "assistant" {
            let mid = if truthy(&d["message"]["id"]) {
                &d["message"]["id"]
            } else {
                &d["uuid"]
            };
            if replies.insert(mid.to_string()) {
                messages += 1;
            }
        } else if content.as_str().is_some_and(|t| !baude_wire::is_image_scale_note(t))
            || content.as_array().is_some_and(|c| {
                c.iter().any(|b| match b["type"].as_str() {
                    Some("image") => true,
                    Some("text") => !baude_wire::is_image_scale_note(b["text"].as_str().unwrap_or_default()),
                    _ => false,
                })
            })
        {
            messages += 1;
        }
    }
    Ok((bytes, messages, pictures))
}

/// What a claude asked to rename its session is given to answer: then it's done without it.
const RENAME_S: u64 = 15;

/// A session's title, as Claude Code keeps it: by_claude, its claude wrote it in its transcript; else the record
/// claude writes for a rename, put in its transcript here; the server's own for a transcript it keeps.
fn write_title(
    server: &mut Server,
    session: &mut Session,
    title: &str,
    by_claude: bool,
) -> io::Result<()> {
    let path = session
        .transcript(&server.dir)
        .filter(|_| !session.keeps_transcript());
    if let Some(path) = &path
        && !by_claude
    {
        desktop_ready(server, session)?;
        let cli = session.meta.cli_id.as_deref().filter(|s| !s.is_empty())
            .unwrap_or(session.session_id())
            .to_owned();
        let mut file = OpenOptions::new().append(true).open(path)?;
        writeln!(
            file,
            "{}",
            json!({"type":"custom-title","customTitle":title,"sessionId":cli})
        )?;
        if session.process.is_none() {
            session.meta.written = Some(fs::metadata(path)?.len());
        }
    }
    if session.meta.desktop && session.process.is_some() {
        note_written(&server.dir, session);
    }
    if path.is_some() {
        session.meta.title = Default::default();
    } else {
        session.meta.title = Some(title.to_owned());
    }
    session.save(&server.dir)?;
    session.rescan(&server.dir)?;
    server.dirty = true;
    Ok(())
}

/// A rename its claude was asked for, done: by it (answered), or here (refused, gone, or not answered in time).
fn finish_rename(server: &mut Server, session: &mut Session, key: &str, by_claude: bool) {
    let Some((conn, req, title, _)) = session.renames.remove(key) else {
        return;
    };
    let answer = match write_title(server, session, &title, by_claude) {
        Ok(()) => Outgoing::from(wire::Renamed {
            req,
            session: Some(crate::bot::listing(server, session)),
            ..Default::default()
        }),
        Err(issue) => fail_out(req, os_text(&issue, None)),
    };
    server.send(conn, answer);
}

/// Renames whose claude didn't answer in time, done here.
pub(crate) fn rename_overdue(server: &mut Server) {
    let now = Instant::now();
    let due: Vec<(String, String)> = server
        .sessions
        .iter()
        .flat_map(|(sid, s)| {
            s.renames
                .iter()
                .filter(|(_, (.., at))| *at <= now)
                .map(|(key, _)| (sid.clone(), key.clone()))
        })
        .collect();
    for (sid, key) in due {
        if let Some(mut session) = server.sessions.remove(&sid) {
            finish_rename(server, &mut session, &key, false);
            server.sessions.insert(sid, session);
        }
    }
}

/// Complete messages in this conversation, excluding streamed fragments and subagent traffic.
fn context_progress(said: &crate::agentmsg::Said) -> bool {
    said.top()
        && (said.is("assistant")
            || said.is("user") && said.blocks().iter().any(|b| b.kind.as_deref() == Some("tool_result")))
}

/// Whether what's sent to an agent (a control request's subtype) or come from it (a message's type and subtype)
/// changes how much of its window it's used, asked again after: a turn's end, a compaction, a model picked, a revert
/// (P475: the count is the host's listing's, for every app; as it starts, it's asked once it's ready).
fn context_changes(kind: &str, subtype: Option<&str>) -> bool {
    matches!(kind, "result" | "set_model" | "rewind_conversation")
        || kind == "system" && subtype == Some("compact_boundary")
}

/// A chat's transcript scanned for what its agent's last message wrote (its path, its title, its counts), off the
/// host's lock: what's to be scanned taken under it, read on a blocking thread, kept under it again. One such scan at
/// a time for each chat, one wanted meanwhile done once it's over. (The look's own scan each second may land between:
/// each read carries where it's read to, so the next goes on from there; a path it found isn't kept over one the chat
/// has since that's still there.)
pub(crate) fn scan_soon(server: &Server, session: &mut Session) {
    if session.scanning {
        session.scan_again = true;
        return;
    }
    let (Some(host), Ok(rt)) = (crate::tasks::host_of(server), tokio::runtime::Handle::try_current()) else {
        // (no runtime or host to come back to (a test's server): read here)
        let _ = session.rescan(&server.dir);
        return;
    };
    session.scanning = true;
    let (sid, dir, to) = (session.session_id().to_owned(), server.dir.clone(), session.to_scan(&server.dir));
    drop(rt.spawn_blocking(move || {
        // (a read that panics still lets the chat be scanned again)
        let scanned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| to.scan())).ok();
        let mut server = host.lock().unwrap();
        let again = match server.sessions.get_mut(&sid) {
            Some(session) => {
                if let Some(mut scanned) = scanned {
                    // (a path found before the chat's moved on to another, still there: not put back over it)
                    if session.meta.path.as_deref().is_some_and(|p| Path::new(p).is_file() && scanned.path.as_deref() != Some(Path::new(p))) {
                        scanned.path = None;
                    }
                    let _ = session.scanned(&dir, scanned);
                }
                session.scanning = false;
                std::mem::take(&mut session.scan_again)
            }
            None => false,
        };
        if again {
            // (taken out to be scanned again: scan_soon takes the server and the chat apart)
            if let Some(mut session) = server.sessions.remove(&sid) {
                scan_soon(&server, &mut session);
                server.sessions.insert(sid, session);
            }
        }
    }));
}

/// How much of its window the agent has used, asked of it; Codex says it itself.
fn ask_context(server: &mut Server, session: &mut Session) {
    if program(session.meta.model.as_deref()) == "codex" {
        return;
    }
    let key = format!("srv_{}", server.token());
    if let Some(proc) = session.process.as_ref().filter(|p| !p.stopping) {
        session.context_pending = false;
        session.context_route = Some(key.clone());
        proc.send(ToAgent::ControlRequest { request_id: key, request: Wanted::GetContextUsage }.line());
    }
}

/// What the agent said of its context, kept as every head is told it.
pub(crate) fn keep_context(server: &mut Server, session: &mut Session, usage: ContextSaid) {
    let Some(kept) = usage.kept() else {
        return;
    };
    // (a listing leaves its categories out)
    let shown = |c: &wire::ContextUsage| wire::ContextUsage { categories: None, ..c.clone() };
    let listed = session.meta.context_usage.as_ref().map(shown) != Some(shown(&kept));
    session.meta.context_usage = Some(kept);
    if !session.busy {
        let _ = session.save(&server.dir);
    }
    server.dirty |= listed;
}

/// Who a message on conn is from: its tunnel's sender (a member's), or the chat or agent it says it's as.
fn sent_by(server: &Server, conn: u64, msg: &Value) -> Option<baude_wire::types::Sender> {
    let connection = server.connections.get(&conn)?;
    let Some(origin) = &connection.origin else {
        return relay_sender(server, msg["as"].as_str(), msg["as_meta"] == true, msg["as_agent"].as_str());
    };
    let mut said = if let Some(s) = &origin.sender {
        crate::mesh::SenderGiven::from(s)
    } else if let Some(sid) = id(&msg["as"]) {
        crate::mesh::SenderGiven { kind: Some("chat".into()), session: Some(sid.to_owned()), ..Default::default() }
    } else {
        return None;
    };
    said.host = Some(origin.member.clone());
    let name = server.mesh.name(server.id(), server.name(), &origin.member);
    if name != shorten(&origin.member, 8) {
        said.host_name = Some(name);
    }
    Some(clean_sender(&said))
}

/// sent_by, with whose doing it is; or, from a person's own app, that operator (None: not known who).
fn sender_of(server: &Server, conn: u64, msg: &Value) -> Option<wire::Sender> {
    let by = crate::access::operator_of(server, conn);
    if let Some(sender) = sent_by(server, conn, msg) {
        return Some(wire::Sender { operator: by.map(Some), ..sender });
    }
    let by = by?;
    let origin = server.connections.get(&conn)?.origin.as_ref();
    let host = origin.map_or(server.id(), |o| o.member.as_str());
    Some(wire::Sender {
        kind: wire::SenderKind::Operator,
        name: Some(server.operators.name(&by)),
        host: Some(host.to_owned()),
        host_name: Some(server.mesh.name(server.id(), server.name(), host)),
        operator: Some(Some(by)),
        ..Default::default()
    })
}

fn escape_markup(text: &str, attribute: bool) -> String {
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    if attribute {
        text.replace('"', "&quot;").replace('\'', "&#x27;")
    } else {
        text
    }
}

/// A message's content with who it's from said before it (owner: it's from an operator other than the chat's, this one).
fn said_by(sender: &Value, owner: Option<&str>, content: &Value) -> Value {
    let name = text(&sender["name"]);
    let mut who = match (sender["kind"].as_str(), name) {
        (Some("bot"), Some(name)) => format!("{name}, a Bot"),
        (Some("bot"), None) => "a Bot".into(),
        (Some("subagent"), Some(name)) => format!("subagent “{name}”"),
        (Some("subagent"), None) => "a subagent".into(),
        (Some("chat"), Some(name)) => format!("chat “{name}”"),
        (Some("chat"), None) => "a chat".into(),
        (_, name) => name.unwrap_or("the host").to_owned(),
    };
    if sender["kind"] != "host"
        && let Some(host) = text(&sender["host_name"])
    {
        who.push_str(&format!(" on {host}"));
    }
    let attrs: String = sender
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            Some(format!(
                " {key}=\"{}\"",
                escape_markup(value.as_str()?, true)
            ))
        })
        .collect();
    let line = match owner {
        Some(owner) => crate::wording::say_with("operators.speaks", &[("name", who.into()), ("owner", owner.into())]),
        None => format!("A message from {who}, not from your user"),
    };
    let head = format!("<baude-sender{attrs}>{}</baude-sender>\n\n", escape_markup(&line, false));
    if let Some(content) = content.as_str() {
        return json!(head + content);
    }
    let mut blocks = content.as_array().cloned().unwrap_or_default();
    if let Some(block) = blocks.iter_mut().find(|block| block["type"] == "text") {
        block["text"] = json!(head + block["text"].as_str().unwrap_or_default());
    } else {
        blocks.insert(0, json!({"type":"text","text":head.trim_end()}));
    }
    json!(blocks)
}

/// A message's words: its text, or its text blocks' with `between` them.
// (content: Claude Code's message content as a head sent it, any JSON)
fn said_text(content: &Value, between: &str) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join(between),
        _ => String::new(),
    }
}

/// A new chat written in for the first time, its message sent or waiting in its queue: a chat of its own from now on,
/// listed and kept, titled by what was said. Nothing for one that's been written in.
fn written_in(meta: &mut crate::meta::SessionMeta, said: impl FnOnce() -> String) {
    if std::mem::take(&mut meta.draft) && meta.prompt.as_deref().is_none_or(str::is_empty) {
        meta.prompt = Some(said());
        meta.bot_child_reused = true;
    }
}

/// A user message kept at the end of the chat's queue rather than sent (its subscription's disabled or used up), the queue
/// waiting for it to be back (send_ready). Every head that has the chat open is told (QueueChanged).
// value is the user message in the agent's own stream protocol, including any attachment blocks.
fn keep_queued(
    server: &mut Server,
    conn: u64,
    msg: &Value,
    named: Option<&Value>,
    session: &mut Session,
    value: &Value,
) -> io::Result<()> {
    let said = crate::agentmsg::HeadSaid::of(value);
    let content = value["message"]["content"].clone();
    let text = said_text(&content, "\n\n");
    let given = said.uuid.as_deref().filter(|u| crate::state::is_id(u));
    let id = given.map_or_else(new_id, str::to_owned);
    let named = named.filter(|s| s.is_object()).map(crate::state::from_json);
    let turn = wire::QueuedMessage {
        id,
        text,
        content: queued_content(&content),
        at: Some(Some(crate::state::number(now()))),
        sender: named.or_else(|| sender_of(server, conn, msg)).map(Some),
    };
    push_queued(server, session, turn, true, Writer::from_connection(server, conn))?;
    server.dirty = true;
    Ok(())
}

/// What the host itself gives a chat that can't take it now (a turn's going, or its subscription is out), put at the end
/// of its queue.
pub(crate) fn put_off(
    server: &Server,
    session: &mut Session,
    id: String,
    text: &str,
    sender: Option<wire::Sender>,
    writer: Writer,
) -> io::Result<()> {
    let turn = wire::QueuedMessage {
        id,
        text: text.to_owned(),
        content: wire::QueuedMessageContent::String(text.to_owned()),
        at: Some(Some(crate::state::number(now()))),
        sender: sender.map(Some),
    };
    let out = queue_paused(&server.dir, session);
    push_queued(server, session, turn, out, writer)
}

/// turn put at the end of the chat's queue; out: which waits for its subscription, the two saved in one (a message
/// refused is never one kept as well).
fn push_queued(server: &Server, session: &mut Session, turn: wire::QueuedMessage, out: bool, writer: Writer) -> io::Result<()> {
    let ChatQueue { mut turns, upto, .. } = queue(session);
    turns.push(turn);
    let was = session.meta.queue_paused;
    session.meta.queue_paused |= out;
    write_queue(server, session, &turns, upto.flatten().as_deref(), None, writer)
        .inspect_err(|_| session.meta.queue_paused = was)
}

/// A chat's queue as it is (empty if it has none).
pub(crate) fn queue(session: &Session) -> ChatQueue {
    session.meta.queue.clone().unwrap_or_default()
}

/// A user message's content (its text, or its blocks: the agent's own protocol's, passed through) as it's queued.
// (content: Claude Code's message content as a head sent it, any JSON)
fn queued_content(content: &Value) -> wire::QueuedMessageContent {
    match content {
        Value::Array(blocks) => wire::QueuedMessageContent::Array(
            blocks
                .iter()
                .filter_map(|b| b.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
                .collect(),
        ),
        Value::String(text) => wire::QueuedMessageContent::String(text.clone()),
        _ => wire::QueuedMessageContent::String(String::new()),
    }
}

fn queue_change(
    server: &mut Server,
    conn: u64,
    asked: &wire::QueueOp,
    msg: &Value,
    session: &mut Session,
) -> Result<Outgoing, Failure> {
    let was = queue(session);
    let sent = sender_of(server, conn, msg);
    let mut ids: BTreeSet<String> =
        asked.drop.clone().flatten().unwrap_or_default().into_iter().filter(|id| is_id(id)).collect();
    let mut turns: Vec<wire::QueuedMessage> = was
        .turns
        .iter()
        .filter(|turn| is_id(&turn.id) && ids.insert(turn.id.clone()))
        .cloned()
        .collect();
    let remaining = turns.len();
    let dropped = asked.drop.iter().flatten().flatten().filter(|id| is_id(id));
    let left = session.meta.dropped.len();
    for id in dropped {
        if !session.meta.dropped.contains(id) { session.meta.dropped.push(id.clone()); }
    }
    let noted = session.meta.dropped.len() != left;
    let over = session.meta.dropped.len().saturating_sub(64);
    session.meta.dropped.drain(..over);
    for turn in asked.add.clone().flatten().unwrap_or_default() {
        // (one its agent's been given already, sent again by a head that never heard so: not queued behind it, where
        // it'd go again joined with what's there; nor one deleted or edited since, from another. BaudeInternal#743)
        let gone = session.meta.taken.contains(&turn.id) || session.meta.dropped.contains(&turn.id);
        if is_id(&turn.id) && !gone && ids.insert(turn.id.clone()) {
            turns.push(wire::QueuedMessage {
                at: Some(Some(crate::state::number(now()))),
                sender: Some(sent.clone()),
                ..turn
            });
        }
    }
    let added = turns.len() > remaining;
    if added
        && serde_json::to_string(&turns)
            .map_or(true, |s| s.len() > constants::QUEUE_CHARS_MAX as usize)
    {
        return Ok(Outgoing::from(wire::Error {
            req: crate::server::req_of(msg),
            error: "invalid data type".into(),
            code: Some(wire::ErrorCode::InvalidDataType),
            ..Default::default()
        }));
    }
    let send_now = asked.upto.clone().flatten();
    // Only an explicit attempt to send a held item is refused. Appending
    // someone else's work behind it must still succeed and reach the caller.
    if let Some(id) = send_now.as_deref().filter(|id| was.turns.iter().any(|t| &t.id == id))
        && let Err(cap) = agent_access::queue_access(server, session, id)
    {
        return Ok(agent_access::refusal(server, req_of(msg), cap).into());
    }
    let was_upto = was.upto.clone().flatten();
    let upto = send_now.as_deref().or(was_upto.as_deref());
    let paused = !turns.is_empty() && queue_paused(&server.dir, session);
    if paused {
        // (what's queued waits for the subscription: send_ready, as it's back)
        session.meta.queue_paused = true;
    }
    if was.turns != turns || was_upto.as_deref() != upto {
        write_queue(server, session, &turns, upto, None, Writer::from_connection(server, conn))?;
        server.dirty = true;
    } else if noted {
        session.save(&server.dir)?;
    }
    // (a send-now while a turn's going, to a program that takes a message mid-turn: given to the turn now, not
    // waiting for it to end; never an interrupt, which stops the tool call the agent's in and tells it to wait)
    // (not while a rewind holds the queue: its turn's process is being restarted)
    let steered = session.busy
        && !session.queue_held
        && send_now.is_some()
        && steers(session.meta.model.as_deref())
        && !subscription_off(&session.meta);
    if steered
        || !session.busy
            && (added && !session.queue_left && !paused
                || send_now.is_some() && !subscription_off(&session.meta))
    {
        // (none going: at once; its subscription out: once it's back, send_ready; a send-now goes while it's only
        // exhausted, its limit's reset maybe not known yet)
        send_queue(server, session)?;
    }
    Ok(Outgoing::from(wire::QueueReply {
        req: crate::server::req_of(msg),
        session: session.session_id().to_owned(),
        queue: session.meta.queue.clone().unwrap_or_default(),
        ..Default::default()
    }))
}

pub(crate) fn put_queue(
    server: &Server,
    session: &mut Session,
    turns: &[wire::QueuedMessage],
    upto: Option<&str>,
    except: Option<u64>,
) -> io::Result<()> {
    // The host's own task messages have no head connection.
    write_queue(server, session, turns, upto, except, Writer::Host)
}

fn write_queue(
    server: &Server,
    session: &mut Session,
    turns: &[wire::QueuedMessage],
    upto: Option<&str>,
    except: Option<u64>,
    writer: Writer,
) -> io::Result<()> {
    let previous = std::mem::take(&mut session.meta.queue_writers);
    let existing: BTreeSet<_> = session.meta.queue.iter().flat_map(|q| q.turns.iter().map(|t| t.id.as_str())).collect();
    session.meta.queue_writers = turns.iter().map(|t| {
        let author = previous.get(&t.id).cloned().unwrap_or_else(|| {
            if existing.contains(t.id.as_str()) { Writer::Unknown } else { writer.clone() }
        });
        (t.id.clone(), author)
    }).collect();
    let before = session.meta.queue.clone();
    let upto = upto.filter(|upto| turns.iter().any(|turn| turn.id == *upto));
    let rev = before.as_ref().and_then(|q| q.rev.as_i64()).unwrap_or(0).saturating_add(1);
    let parsed = ChatQueue { turns: turns.to_vec(), upto: Some(upto.map(str::to_owned)), rev: rev.into() };
    session.meta.queue = Some(parsed.clone());
    // (a new chat's first message: written in, whether it waits here or goes at once, BaudeInternal#787)
    let new = session.meta.draft.then(|| (session.meta.prompt.clone(), session.meta.bot_child_reused));
    if let Some(first) = turns.first() {
        written_in(&mut session.meta, || first.text.clone());
    }
    if let Err(issue) = session.save(&server.dir) {
        if let Some((prompt, reused)) = new {
            session.meta.draft = true;
            session.meta.prompt = prompt;
            session.meta.bot_child_reused = reused;
        }
        session.meta.queue = before;
        session.meta.queue_writers = previous;
        return Err(issue);
    }
    let changed = Outgoing::from(wire::QueueChanged {
        session: session.session_id().to_owned(),
        queue: parsed,
        ..Default::default()
    });
    for &viewer in session.viewers.keys() {
        if Some(viewer) != except && server.allowed(viewer, Level::BaudeWrite, Some(session)) {
            server.send(viewer, changed.clone());
        }
    }
    Ok(())
}

/// peek's browser frame at most this big, waited for this long; given every head that asks this soon after; its
/// terminal's last lines, cut to this wide.
const PEEK_W: u32 = 240;
const PEEK_H: u32 = 150;
const PEEK_WAIT: Duration = Duration::from_secs(3);
const PEEK_FRESH: Duration = Duration::from_millis(2500);
const PEEK_LINES: usize = 5;
const PEEK_COLS: usize = 60;

#[derive(Clone, Default)]
struct PeekData {
    browser: Option<wire::PeekReplyBrowser>,
    terminal: Option<Vec<String>>,
}

/// A chat's last peek: being fetched, when, of what, and what it was.
pub(crate) struct Peeked {
    busy: bool,
    at: Instant,
    kinds: BTreeSet<String>,
    out: PeekData,
}

/// peek's, for a chat, shared by every head that asks within PEEK_FRESH, and one at a time: one asked while another's
/// fetching gets the last there was. Fetched again when it's asked for more than was fetched (peek_cached).
fn peek_cached(
    host: &crate::server::Host,
    sid: &str,
    peeks: &BTreeMap<String, crate::state::Peek>,
    browser: &baude_wire::types::BotRef,
    checkout: &Path,
) -> PeekData {
    let kinds: BTreeSet<String> = peeks.keys().cloned().collect();
    {
        let mut peeked = host.fixed.peeked.lock().unwrap();
        if let Some(had) = peeked.get(sid)
            && (had.busy || had.at.elapsed() < PEEK_FRESH && kinds.is_subset(&had.kinds))
        {
            return had.out.clone();
        }
        let out = peeked
            .get(sid)
            .map_or_else(PeekData::default, |had| had.out.clone());
        peeked.insert(
            sid.to_owned(),
            Peeked {
                busy: true,
                at: Instant::now(),
                kinds: BTreeSet::new(),
                out,
            },
        );
    }
    // (the entry let go of even if peek panics, then the panic goes on)
    let peeked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        peek(peeks, browser, checkout)
    }));
    let out = peeked.as_ref().map_or_else(|_| PeekData::default(), Clone::clone);
    let mut all = host.fixed.peeked.lock().unwrap();
    all.insert(
        sid.to_owned(),
        Peeked {
            busy: false,
            at: Instant::now(),
            kinds,
            out: out.clone(),
        },
    );
    all.retain(|_, v| v.at.elapsed() <= Duration::from_secs(60));
    drop(all);
    if let Err(panic) = peeked {
        std::panic::resume_unwind(panic);
    }
    out
}

/// What a chat's turn's tools look at now, small: its browser's page (a frame of its Emission's, if that's running:
/// never started for this) and the last lines of the terminal it's at.
fn peek(peeks: &BTreeMap<String, crate::state::Peek>, browser: &baude_wire::types::BotRef, checkout: &Path) -> PeekData {
    let mut out = PeekData::default();
    if peeks.contains_key("browser")
        && let Ok(path) = crate::emission::profile_socket(&crate::emission::bot_profile_id(&browser.id))
    {
        out.browser = watch_frame(&path);
    }
    if let Some(terminal) = peeks.get("terminal").and_then(|t| t.id.as_deref())
        && let Ok(screen) = crate::multiplex::call(
            &crate::phones::Free::from([("op".to_owned(), "read".into()), ("terminal".to_owned(), terminal.into())]),
            None,
            checkout,
        )
    {
        let text = screen.get("screen").and_then(Value::as_str).unwrap_or_default();
        let lines: Vec<String> = crate::text::splitlines(text)
            .into_iter()
            .filter(|l| !str::trim(l).is_empty())
            .map(|l| {
                l.trim_end_matches(char::is_whitespace)
                    .chars()
                    .take(PEEK_COLS)
                    .collect()
            })
            .collect();
        out.terminal = Some(lines[lines.len().saturating_sub(PEEK_LINES)..].to_vec());
    }
    out
}

/// The first frame an Emission sends a watcher ({jpeg, w, h}), waited for PEEK_WAIT at most. Blocks its thread, one
/// of the runtime's for that.
fn watch_frame(path: &Path) -> Option<wire::PeekReplyBrowser> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let first = async {
        let mut sock = crate::platform::connect_local(path).await.ok()?;
        let ask = json!({"op": "watch", "from_pane": false, "max_w": PEEK_W, "max_h": PEEK_H});
        sock.write_all(format!("{ask}\n").as_bytes()).await.ok()?;
        let mut reader = BufReader::new(sock.take(8 << 20));
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).await.ok()? > 0 {
            if let Ok(said) = serde_json::from_slice::<Value>(&line)
                && let Some(jpeg) = said["jpeg"].as_str()
            {
                return Some(wire::PeekReplyBrowser {
                    jpeg: jpeg.to_owned(),
                    w: said["w"].as_i64().map(Into::into),
                    h: said["h"].as_i64().map(Into::into),
                });
            }
            line.clear();
        }
        None
    };
    tokio::runtime::Handle::current().block_on(async { tokio::time::timeout(PEEK_WAIT, first).await.ok().flatten() })
}

/// Emission's tools' names, as an agent calls them.
const EMISSION_TOOL: &str = "mcp__emission__";
/// Running's lines under a working chat: its latest tool calls (#492).
const DOING_KEEP: usize = 2;

/// Whether one of a turn's agents is at its browser's tools once msg has come, was being whether it was before: a
/// call of Emission's begun (its block started, as it's streamed; or come whole), and it is; another tool's call, or
/// text, begun, and it isn't. streamed: text come whole is what was streamed already, not looked at. Thinking, and the
/// rest, leave it as it was.
fn turn_acting(said: &crate::agentmsg::Said, was: bool, streamed: bool) -> bool {
    let stream = said.is("stream_event");
    let blocks: Vec<&crate::agentmsg::Block> = if stream {
        let Some(event) = said.event.as_ref().filter(|e| e.kind.as_deref() == Some("content_block_start")) else {
            return was;
        };
        event.content_block.iter().collect()
    } else {
        said.blocks().iter().collect()
    };
    let calls: Vec<&&crate::agentmsg::Block> =
        blocks.iter().filter(|b| matches!(b.kind.as_deref(), Some("tool_use" | "server_tool_use"))).collect();
    if !calls.is_empty() {
        return calls.iter().any(|b| b.name.as_deref().unwrap_or_default().starts_with(EMISSION_TOOL));
    }
    if !stream && streamed {
        return was;
    }
    if blocks.iter().any(|b| b.is("text")) { false } else { was }
}

/// Whether any of a turn's agents (its own, and its subagents: said's parent_tool_use_id) is at Emission's tools,
/// once said has come; by (whose call's begun) kept for it.
fn note_acting(by: &mut BTreeMap<Option<String>, bool>, said: &crate::agentmsg::Said, streamed: bool) -> bool {
    let who = said.parent().map(str::to_owned);
    if turn_acting(said, by.get(&who).copied().unwrap_or(false), streamed) {
        by.insert(who, true);
    } else {
        by.remove(&who);
    }
    !by.is_empty()
}

/// Its turn's own tool calls as Running says them (and what they look at, for peek): whether that's changed.
fn note_doing(session: &mut Session, said: &crate::agentmsg::Said) -> bool {
    let mut changed = false;
    for c in said.blocks() {
        if !c.is("tool_use") || c.id.is_none() {
            continue;
        }
        let Some(name) = c.name.as_deref() else {
            continue;
        };
        let began = session.turn_began.unwrap_or(0.0);
        if !session.busy || session.doing.last().is_some_and(|d| d.at < began) {
            // (a turn before's: gone)
            session.doing.clear();
            session.peeks.clear();
        }
        if name.starts_with("mcp__emission__") {
            session.peeks.insert("browser".into(), crate::state::Peek { at: now(), id: None });
        } else if name.starts_with("mcp__multiplex__")
            && let Some(terminal) = c.input_str("terminal")
            && !c.input.get("host").is_some_and(truthy)
        {
            session.peeks.insert("terminal".into(), crate::state::Peek { at: now(), id: Some(terminal.to_owned()) });
        }
        let inp = Value::Object(c.input.clone());
        session.doing.push(crate::state::Doing { text: crate::toolnames::doing(name, &inp), at: now() });
        let extra = session.doing.len().saturating_sub(DOING_KEEP);
        session.doing.drain(..extra);
        changed = true;
    }
    changed
}

/// Whether anything's queued in it.
pub(crate) fn queued(session: &Session) -> bool {
    session.meta.queue.as_ref().is_some_and(|q| !q.turns.is_empty())
}

/// Whether the subscription a chat runs on is disabled on this host (Session.subscription_off).
pub(crate) fn subscription_off(meta: &crate::meta::SessionMeta) -> bool {
    crate::accounts::subscription(meta).is_some_and(|key| baude_accounts::disabled(&key))
}

/// Whether a chat's subscription is out (disabled, or exhausted till it resets): its queue waits, sent once it's back
/// (send_ready), every head's banner saying so. What the host itself has for it waits too.
pub(crate) fn queue_paused(dir: &Path, session: &Session) -> bool {
    crate::accounts::subscription(&session.meta).is_some_and(|key| {
        baude_accounts::disabled(&key)
            || crate::hostresume::exhausted(dir, &key, session.meta.model.as_deref()).is_some()
    })
}

/// Why a chat whose subscription is out was sent nothing.
fn out_said(meta: &crate::meta::SessionMeta) -> String {
    let (account, _, disabled) = crate::accounts::listed(meta);
    let name = account.map(|a| a.name).filter(|n| !n.is_empty())
        .unwrap_or_else(|| crate::wording::say("subscriptions.cli_default", &[]));
    let said = if disabled { "subscriptions.disabled_chat" } else { "subscriptions.exhausted_chat_open" };
    crate::wording::say(said, &[("name", name.into())])
}

/// Its queue sent now, or kept for its subscription to be back.
fn wait_or_send(server: &mut Server, session: &mut Session) {
    if queue_paused(&server.dir, session) {
        session.meta.queue_paused = true;
        let _ = session.save(&server.dir);
    } else {
        let _ = send_queue(server, session);
    }
}

/// The idle watch also notices mode and access changes. Recheck only
/// queues previously held for access, leaving deliberately stopped turns alone.
fn waits_paused(server: &Server, s: &Session) -> bool {
    let due = s.queue_due && !owes_turn(s) && s.process.as_ref().is_some_and(|p| !p.stopping);
    if (!s.meta.queue_paused && s.queue_access_held.is_empty() && !due) || s.busy || s.deleting.is_some()
        || s.queue_left || s.queue_held || s.meta.archived
    {
        return false;
    }
    // A permitted message restored after a failed launch is not a reason
    // to retry. Wait for a previously held writer to regain access.
    s.meta.queue.as_ref().is_some_and(|q| q.turns.iter().any(|t| {
        (due || s.meta.queue_paused || s.queue_access_held.contains(&t.id))
            && agent_access::queue_access(server, s, &t.id).is_ok()
    }))
}

/// The chats whose queues wait for their subscription, with it and their model (under the lock), and the host's
/// folder: what ready_back looks at off it.
pub(crate) fn ready_asked(server: &Server) -> (PathBuf, Vec<(String, Option<String>, Option<String>)>) {
    let asked = server
        .sessions
        .iter()
        .filter(|(_, s)| waits_paused(server, s))
        .map(|(id, s)| {
            (
                id.clone(),
                crate::accounts::subscription(&s.meta),
                s.meta.model.clone(),
            )
        })
        .collect();
    (server.dir.clone(), asked)
}

/// Those of them whose subscription's back (enabled again, or its window reset), read off the lock (the accounts
/// file, the exhaustion cache).
pub(crate) fn ready_back(
    (dir, asked): (PathBuf, Vec<(String, Option<String>, Option<String>)>),
) -> Vec<String> {
    asked
        .into_iter()
        .filter(|(_, key, model)| {
            key.as_deref().is_none_or(|key| {
                !baude_accounts::disabled(key)
                    && crate::hostresume::exhausted(&dir, key, model.as_deref()).is_none()
            })
        })
        .map(|(id, _, _)| id)
        .collect()
}

/// Each chat's queue that waited for its subscription sent, now it's back (back: ready_back's): as at a turn's end,
/// where no turn's going (each look).
pub(crate) fn send_ready(server: &mut Server, back: Vec<String>) {
    for id in back {
        let Some(mut s) = server.sessions.remove(&id) else {
            continue;
        };
        if waits_paused(server, &s) {
            let _ = send_queue(server, &mut s);
        }
        server.sessions.insert(id, s);
    }
}

/// Each chat's queue a restart cut short sent now, as at a turn's end, where no turn's going.
pub(crate) fn send_left(server: &mut Server) {
    let ids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| queued(s) && !s.busy && s.deleting.is_none())
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        let Some(mut s) = server.sessions.remove(&id) else {
            continue;
        };
        wait_or_send(server, &mut s);
        server.sessions.insert(id, s);
    }
}

/// Keep the relative order of both the permitted messages and those
/// left for a later access change. Never join a held turn into a sender run.
pub(crate) fn send_queue(server: &mut Server, session: &mut Session) -> io::Result<()> {
    let ChatQueue { turns, upto, .. } = queue(session);
    let upto = upto.flatten();
    let count = turns.iter().position(|t| Some(t.id.as_str()) == upto.as_deref())
        .map_or(turns.len(), |index| index + 1);
    let mut going = Vec::new();
    let mut rest = Vec::new();
    session.queue_access_held.clear();
    for (index, turn) in turns.iter().enumerate() {
        if index < count {
            if agent_access::queue_access(server, session, &turn.id).is_ok() {
                going.push(turn);
                continue;
            }
            session.queue_access_held.insert(turn.id.clone());
        }
        rest.push(turn.clone());
    }
    if going.is_empty() {
        // A stale Send now boundary must not keep later appends behind it.
        if upto.is_some() {
            put_queue(server, session, &turns, None, None)?;
        }
        return Ok(());
    }
    // Leave the entire queue intact for the next ready_back pass.
    if let Err(error) = desktop_ready(server, session) {
        if !session.meta.queue_paused {
            session.meta.queue_paused = true;
            session.save(&server.dir)?;
        }
        return Err(error);
    }
    session.meta.queue_paused = false;
    let writers = session.meta.queue_writers.clone();
    put_queue(server, session, &rest, None, None)?;
    session.queue_held = false;
    session.queue_left = false;
    let mut offset = 0;
    // (no sender, kept or said as none: the same; a run from one sender joined in one message)
    for run in going.chunk_by(|a, b| a.sender.clone().flatten() == b.sender.clone().flatten()) {
        // (blocks: Claude Code's message content blocks, passed through as they were queued)
        let mut blocks: Vec<Value> = Vec::new();
        let mut texts = Vec::new();
        for turn in run {
            match &turn.content {
                wire::QueuedMessageContent::String(content) if !content.is_empty() => texts.push(content.as_str()),
                wire::QueuedMessageContent::String(_) => {}
                wire::QueuedMessageContent::Array(items) => {
                    for block in items {
                        if block.get("type").and_then(Value::as_str) != Some("text") {
                            blocks.push(json!(block));
                        } else if let Some(text) = block.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                            texts.push(text);
                        }
                    }
                }
            }
        }
        let text = texts.join("\n\n");
        let content = if blocks.is_empty() {
            json!(text)
        } else {
            if !text.is_empty() {
                blocks.push(json!({"type":"text","text":text}));
            }
            json!(blocks)
        };
        let uuid = if run.len() == 1 { run[0].id.clone() } else { new_id() };
        let result = input(
            server,
            0,
            &json!({"_sender": run[0].sender.clone().flatten()}),
            session,
            ToAgent::user(uuid, content).line(),
            false,
        );
        if result.is_err() {
            // Restore unsent work without losing which turns await access.
            session.meta.queue_writers = writers;
            let taken: BTreeSet<_> = going[..offset].iter().map(|t| t.id.as_str()).collect();
            let remaining: Vec<_> = turns.iter().filter(|t| !taken.contains(t.id.as_str())).cloned().collect();
            put_queue(server, session, &remaining, None, None)?;
            break;
        }
        // (a task's asks it held: sent, their waits on, joined in one message or not)
        let ids: Vec<String> = run.iter().map(|t| t.id.clone()).collect();
        // (each of a joined run's own ids taken too, as one sent alone is (input): a head resending one isn't
        // passed on again under the run's new id)
        if run.len() > 1 {
            ids.iter().for_each(|id| took(&mut session.meta, id));
            session.save(&server.dir)?;
        }
        crate::tasks::unqueued(server, session.session_id(), &ids);
        offset += run.len();
    }
    Ok(())
}

/// A request's integer, as i64 (None: not given, or past i64).
pub(crate) fn int(given: &Option<baude_wire::Integer>) -> Option<i64> {
    given.as_ref().and_then(baude_wire::Integer::as_i64)
}

/// A request's non-negative integer, as u64 (None: not given, negative, or past u64).
fn unsigned(given: &Option<baude_wire::Integer>) -> Option<u64> {
    given.as_ref().and_then(|n| n.as_number().as_u64())
}

/// A user message's uuid kept as taken (the last 64, in its saved meta): one sent again is answered and not passed on.
fn took(meta: &mut crate::meta::SessionMeta, id: &str) {
    meta.taken.push(id.to_owned());
    meta.taken.drain(..meta.taken.len().saturating_sub(64));
}

/// Whether a message is one this chat has: taken already, or waiting in its queue.
fn known(session: &Session, id: &str) -> bool {
    session.meta.taken.iter().any(|t| t == id) || session.meta.queue.iter().flat_map(|q| &q.turns).any(|t| t.id == id)
}

/// None for reads, stopping and reducing permissions. Other requests
/// need send access, plus shell access when they can configure tools.
fn input_access(said: &crate::agentmsg::HeadSaid, raw: &Value) -> Option<bool> {
    if said.is("user") || said.is("realtime_message") {
        return Some(false);
    }
    Some(match said.kind.as_deref() {
        // A deny can carry a message. Require ordinary send access for the original payload.
        // (allowing what its agent asks is what writing to it is: its agent does what it may, contained as it is)
        Some("control_response") => false,
        Some("control_request") => match said.request.subtype.as_deref() {
            Some("get_settings" | "get_context_usage" | "interrupt" | "stop_task" | "initialize") => return None,
            Some("set_permission_mode") if said.request.mode.is_some() && safe_mode(said.request.mode.as_deref()) => return None,
            // Inspect the whole forwarded settings object, including keys
            // the typed view of the agent protocol doesn't consume.
            Some("apply_flag_settings") => !raw["request"]["settings"].as_object().is_some_and(|settings| {
                !settings.is_empty() && settings.keys().all(|key| matches!(key.as_str(), "effortLevel" | "fastMode"))
            }),
            Some("rewind_conversation" | "set_model" | "set_effort" | "background_tasks") => false,
            // Includes apply_flag_settings, mcp_set_servers, environment
            // changes and unknown operations forwarded to a new agent.
            _ => true,
        },
        _ => true,
    })
}

fn safe_mode(mode: Option<&str>) -> bool {
    matches!(mode, None | Some("default" | "plan" | "acceptEdits"))
}

fn ask_timeout(session: &Session) -> Option<Duration> {
    Duration::try_from_secs_f64(session.meta.ask_timeout?)
        .ok()
        .filter(|wait| !wait.is_zero() && *wait < Duration::from_secs(31_536_000))
}

/// What a session's agent asked and wasn't answered, gone with its turn or itself: its questions' asks in the Inbox
/// stopped too.
fn asks_gone(server: &mut Server, session: &mut Session) {
    let sid = session.session_id().to_owned();
    for (rid, held) in std::mem::take(&mut session.asks) {
        if held.question() {
            crate::inbox::question_closed(server, &sid, &rid, false);
        }
    }
    session.ask_due.clear();
}

/// How long one who answers a chat's asks, their connection dropped, is waited for still (a head reconnecting as its
/// host restarts): no ask of the chat is answered for them meanwhile (P612).
const ANSWERER_BACK: Duration = Duration::from_secs(120);

/// Whether someone's there to answer a chat's asks: attached to answer them, or gone less than ANSWERER_BACK ago.
fn someone_answers(attached: bool, left: Option<Instant>, now: Instant) -> bool {
    attached || left.is_some_and(|left| now.saturating_duration_since(left) < ANSWERER_BACK)
}

/// An ask nobody answered in time, answered as its chat's ask_default says: allowed as asked, or refused saying why.
fn unanswered(ask: &Held, allow: bool, wait: Duration) -> Decision {
    if allow {
        ask.asked.allowed()
    } else {
        Decision::Deny { message: format!("Nobody answered within {} s.", wait.as_secs_f64()) }
    }
}

/// Asks nobody answered in time, answered as the session's ask_default says; (session, request) of its questions'
/// ones put in closed.
pub(crate) fn resolve_asks(
    sessions: &mut BTreeMap<String, Session>,
    closed: &mut Vec<(String, String)>,
) -> bool {
    let now = Instant::now();
    let mut changed = false;
    for session in sessions.values_mut() {
        let sid = session.session_id().to_owned();
        let Some(wait) = ask_timeout(session) else {
            continue;
        };
        let Some(proc) = session.process.as_ref().filter(|p| !p.stopping) else {
            continue;
        };
        let answered = someone_answers(!session.answerers.is_empty(), session.answerer_left, now);
        let allow = session.meta.ask_default.as_deref() == Some("allow");
        session.ask_due.retain(|rid, due| {
            if now < *due {
                return true;
            }
            if answered {
                *due = now + wait;
                return true;
            }
            if let Some(ask) = session.asks.remove(rid) {
                if ask.question() {
                    closed.push((sid.clone(), rid.clone()));
                }
                let decision = unanswered(&ask, allow, wait);
                proc.send(Out::decided(ask.id, decision).line());
                changed = true;
            }
            false
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Baude Write may not ask of a start: each would have the agent act as this machine's user.
    #[test]
    fn a_start_that_would_loosen_its_agent_is_told_from_one_that_would_not() {
        let start = |more: Value| -> wire::Start { serde_json::from_value(more).unwrap() };
        for plain in [
            json!({"op": "start", "prompt": "hello", "cwd": "/tmp", "model": "opus", "effort": "high"}),
            json!({"op": "start", "mode": "plan", "env": {}, "allowed_tools": []}),
            json!({"op": "start", "mode": "acceptEdits", "disallowed_tools": ["Bash"], "ask_default": "deny"}),
        ] {
            assert!(!widens(&start(plain.clone())), "{plain}");
        }
        for wide in [
            json!({"op": "start", "mode": "bypassPermissions"}),
            json!({"op": "start", "mode": "auto"}),
            json!({"op": "start", "mode": "one nobody knows"}),
            json!({"op": "start", "env": {"PATH": "/tmp"}}),
            json!({"op": "start", "allowed_tools": ["Bash"]}),
            json!({"op": "start", "ask_default": "allow"}),
            json!({"op": "start", "browser_profile": "Work"}),
            json!({"op": "start", "account": "somebody"}),
        ] {
            assert!(widens(&start(wide.clone())), "{wide}");
        }
    }

    /// The first picture an Emission sends is what a peek has, whatever it says before; none when it goes without one,
    /// or nothing's there.
    #[test]
    fn a_peek_is_the_first_picture_sent() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e.sock");
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let mut emission = crate::platform::LocalListener::bind(&path).unwrap();
            let peek = |path: &Path| {
                let path = path.to_owned();
                tokio::task::spawn_blocking(move || watch_frame(&path))
            };
            let asked = peek(&path);
            let mut client = BufReader::new(emission.accept().await.unwrap());
            let mut ask = String::new();
            client.read_line(&mut ask).await.unwrap();
            assert_eq!(serde_json::from_str::<Value>(&ask).unwrap()["op"], "watch");
            client.write_all(b"{\"state\":{}}\n{\"jpeg\":\"abc\",\"w\":240,\"h\":150}\n").await.unwrap();
            let got = asked.await.unwrap().unwrap();
            assert_eq!((got.jpeg.as_str(), got.w, got.h), ("abc", Some(240.into()), Some(150.into())));
            let asked = peek(&path);
            drop(emission.accept().await.unwrap());
            assert!(asked.await.unwrap().is_none());
            assert!(peek(&dir.path().join("none.sock")).await.unwrap().is_none());
        });
    }

    #[test]
    fn permission_mode_idle_stopping_and_pending_gate() {
        let mut session = Session::default();
        prepare_mode(&mut session, "default".into());
        assert_eq!(session.meta.mode.as_deref(), Some("default"));
        let (input, _sent) = tokio::sync::mpsc::unbounded_channel();
        session.process = Some(agent::Agent::proxied(1, input));
        prepare_mode(&mut session, "auto".into());
        request_mode(&mut session.pending_modes, "one".into(), "auto".into(), true);
        assert_eq!(session.meta.mode.as_deref(), Some("default"));
        assert!(!finish_mode(&mut session, "one", false, Some("denied")));
        session.process.as_mut().unwrap().stopping = true;
        prepare_mode(&mut session, "plan".into());
        assert_eq!(session.meta.mode.as_deref(), Some("plan"));
    }

    #[test]
    fn permission_mode_only_defers_the_claude_launch_refusal() {
        assert!(!local_claude(Some("agent/remote/sonnet")));
        let why = "Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions";
        let mut session = Session::default();
        session.meta.mode = Some("default".into());
        let (input, mut sent) = tokio::sync::mpsc::unbounded_channel();
        session.process = Some(agent::Agent::proxied(1, input));
        session.asks.insert("waiting".into(), Held::of(json!({"request_id":"waiting","request":{"tool_name":"Read"}})));
        request_mode(&mut session.pending_modes, "one".into(), "bypassPermissions".into(), true);
        assert!(!finish_mode(&mut session, "one", false, Some("denied by policy")));
        assert!(session.meta.next_permission_mode.is_none());
        request_mode(&mut session.pending_modes, "two".into(), "bypassPermissions".into(), true);
        assert!(finish_mode(&mut session, "two", false, Some(why)));
        assert_eq!(session.meta.mode.as_deref(), Some("default"));
        assert!(session.meta.next_permission_mode.as_deref() == Some(BYPASS));
        assert!(sent.try_recv().is_err() && session.asks.contains_key("waiting"));
        let mut restart = Session::default();
        restart.meta = serde_json::from_slice(&serde_json::to_vec(&session.meta).unwrap()).unwrap();
        assert!(restart.meta.next_permission_mode.as_deref() == Some(BYPASS));
        let failed = launch_local(&mut restart, true, |chat| {
            assert_eq!(chat.meta.mode.as_deref(), Some("bypassPermissions"));
            Err::<(), _>("spawn failed")
        });
        assert!(failed.is_err() && restart.meta.next_permission_mode.as_deref() == Some(BYPASS));
        assert_eq!(restart.meta.mode.as_deref(), Some("default"));
        launch_local(&mut restart, true, |_| Ok::<_, ()>(())).unwrap();
        assert_eq!(restart.meta.mode.as_deref(), Some("bypassPermissions"));
        assert!(restart.meta.next_permission_mode.is_none());
        prepare_mode(&mut session, "plan".into());
        assert_eq!(session.meta.next_permission_mode.as_deref(), Some("plan"));
        apply_safer_mode(&mut session);
        assert_eq!(session.meta.mode.as_deref(), Some("plan"));
        request_mode(&mut session.pending_modes, "old".into(), "bypassPermissions".into(), true);
        request_mode(&mut session.pending_modes, "new".into(), "plan".into(), true);
        assert!(!finish_mode(&mut session, "old", false, Some(why)));
        assert!(session.meta.next_permission_mode.is_none());
    }

    #[test]
    fn permission_mode_replacement_replies_to_each_waiting_route() {
        let mut session = Session::default();
        session.routes.insert("route".into(), (22, Some(RpcId::Text("mode-request".into()))));
        request_mode(&mut session.pending_modes, "route".into(), "bypassPermissions".into(), true);
        let mut replies = Vec::new();
        cancel_routes(&mut session, |conn, frame| replies.push((conn, frame)));
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].0, 22);
        let message = replies[0].1.msg.as_ref().unwrap();
        assert_eq!(message["response"]["request_id"], "mode-request");
        assert_eq!(message["response"]["subtype"], "error");
        assert!(session.routes.is_empty() && session.pending_modes.is_empty());
    }

    #[test]
    fn permission_mode_waits_for_a_matching_success() {
        let mut session = Session::default();
        session.meta.mode = Some("default".into());
        let (input, mut sent) = tokio::sync::mpsc::unbounded_channel();
        session.process = Some(agent::Agent::proxied(1, input));
        session.asks.insert("waiting".into(), Held::of(json!({"request_id":"waiting","request":{"tool_name":"Read"}})));
        session.asks.insert("question".into(), Held::of(json!({"request_id":"question","request":{"tool_name":"AskUserQuestion"}})));
        request_mode(&mut session.pending_modes, "one".into(), "bypassPermissions".into(), true);
        assert_eq!(session.meta.mode.as_deref(), Some("default"));
        assert!(!finish_mode(&mut session, "other", true, None));
        assert!(!finish_mode(&mut session, "one", false, None));
        assert_eq!(session.meta.mode.as_deref(), Some("default"));
        assert!(session.asks.contains_key("waiting"));
        assert!(session.pending_modes.is_empty());
        request_mode(&mut session.pending_modes, "two".into(), "plan".into(), true);
        assert!(finish_mode(&mut session, "two", true, None));
        assert_eq!(session.meta.mode.as_deref(), Some("plan"));
        assert!(sent.try_recv().is_err());
        request_mode(&mut session.pending_modes, "three".into(), "bypassPermissions".into(), true);
        assert!(sent.try_recv().is_err());
        assert!(finish_mode(&mut session, "three", true, None));
        let Ok(agent::Input::Message(reply)) = sent.try_recv() else { panic!("missing approval") };
        assert_eq!(reply["response"]["request_id"], "waiting");
        assert_eq!(reply["response"]["response"]["behavior"], "allow");
        assert!(session.asks.contains_key("question"));
        assert!(!session.asks.contains_key("waiting"));
        assert!(sent.try_recv().is_err());
    }

    #[test]
    fn permission_mode_refused_downgrade_never_grants_waiting_tools() {
        for saved in [true, false] {
            let mut session = Session::default();
            let (input, mut sent) = tokio::sync::mpsc::unbounded_channel();
            session.process = Some(agent::Agent::proxied(1, input));
            session.meta.mode = Some(if saved { "default" } else { BYPASS }.into());
            session.meta.next_permission_mode = saved.then(|| BYPASS.into());
            session.asks.insert("waiting".into(), Held::of(json!({"request_id":"waiting","request":{"tool_name":"Read"}})));
            prepare_mode(&mut session, "plan".into());
            request_mode(&mut session.pending_modes, "plan".into(), "plan".into(), false);
            assert_eq!(session.meta.next_permission_mode.as_deref(), Some("plan"));
            assert!(!finish_mode(&mut session, "plan", false, Some("denied")));
            assert!(sent.try_recv().is_err() && session.asks.contains_key("waiting"));
            prepare_mode(&mut session, "default".into());
            request_mode(&mut session.pending_modes, "manual".into(), "default".into(), false);
            cancel_routes(&mut session, |_, _| unreachable!());
            assert_eq!(session.meta.mode.as_deref(), Some("default"));
            assert!(session.meta.next_permission_mode.is_none());
            assert!(sent.try_recv().is_err());
        }
    }

    #[test]
    fn permission_mode_superseded_bypass_waits_until_newer_choices_fail() {
        for newer_first in [true, false] {
            let mut session = Session::default();
            let (input, mut sent) = tokio::sync::mpsc::unbounded_channel();
            session.process = Some(agent::Agent::proxied(1, input));
            session.asks.insert("waiting".into(), Held::of(json!({"request_id":"waiting","request":{"tool_name":"Read"}})));
            request_mode(&mut session.pending_modes, "old".into(), "bypassPermissions".into(), true);
            request_mode(&mut session.pending_modes, "new".into(), "plan".into(), true);
            let order = if newer_first { ["new", "old"] } else { ["old", "new"] };
            finish_mode(&mut session, order[0], order[0] == "old", None);
            assert!(sent.try_recv().is_err());
            finish_mode(&mut session, order[1], order[1] == "old", None);
            assert_eq!(session.meta.mode.as_deref(), Some("bypassPermissions"));
            assert!(sent.try_recv().is_ok());
            assert!(session.asks.is_empty());
        }
    }

    #[test]
    fn permission_mode_out_of_order_replies_preserve_the_last_accepted_choice() {
        let mut session = Session::default();
        request_mode(&mut session.pending_modes, "old".into(), "bypassPermissions".into(), true);
        request_mode(&mut session.pending_modes, "new".into(), "default".into(), true);
        assert!(finish_mode(&mut session, "new", true, None));
        assert!(!finish_mode(&mut session, "old", true, None));
        assert_eq!(session.meta.mode.as_deref(), Some("default"));
        request_mode(&mut session.pending_modes, "first".into(), "plan".into(), true);
        request_mode(&mut session.pending_modes, "second".into(), "auto".into(), true);
        assert!(!finish_mode(&mut session, "second", false, None));
        assert!(finish_mode(&mut session, "first", true, None));
        assert_eq!(session.meta.mode.as_deref(), Some("plan"));
        assert!(session.pending_modes.is_empty());
    }

    #[test]
    fn sidebar_nesting_checks_both_parent_paths() {
        let parents = |id: &str| match id {
            "leaf" => [Some("middle"), None],
            "middle" => [Some("root"), None],
            "fork" => [Some("hidden"), Some("root")],
            "detached" => [Some(""), Some("root")],
            _ => [None, None],
        };
        assert!(!valid_nest("root", "leaf", parents));
        assert!(!valid_nest("leaf", "leaf", parents));
        assert!(!valid_nest("root", "fork", parents));
        assert!(valid_nest("root", "detached", parents));
        assert!(valid_nest("leaf", "root", parents));
        assert!(valid_nest("leaf", "", parents));
    }

    #[test]
    fn a_messages_content_is_queued_as_it_was_sent() {
        assert_eq!(queued_content(&json!("hi")), wire::QueuedMessageContent::String("hi".into()));
        let blocks = json!([{"type": "image", "source": {"type": "base64"}}, "not a block", {"type": "text", "text": "x"}]);
        let wire::QueuedMessageContent::Array(kept) = queued_content(&blocks) else { panic!("blocks kept as blocks") };
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0]["type"], "image");
        assert_eq!(kept[1]["text"], "x");
        assert_eq!(queued_content(&json!(null)), wire::QueuedMessageContent::String(String::new()));
        // (as the wire has it: a queued message reads back as it was written)
        let m = wire::QueuedMessage {
            id: "a".into(),
            text: "x".into(),
            content: queued_content(&blocks),
            at: Some(Some(crate::state::number(1.5))),
            sender: Some(None),
        };
        let back: wire::QueuedMessage = serde_json::from_value(json!(m)).unwrap();
        assert_eq!(back, m);
    }
}

/// How long an interrupt has to end the turn: a program at work answers one in well under a second; this covers one
/// still loading a chat taken up again. One that hasn't ended its turn by then is stuck (P258: each press only added a
/// line, and the chat stayed busy for good).
const INTERRUPT_GRACE: Duration = Duration::from_secs(5);

/// Whether a chat's interrupt is overdue: its turn not ended INTERRUPT_GRACE after, its program not being stopped.
fn interrupt_overdue(interrupted: Option<Instant>, busy: bool, stopping: bool, now: Instant) -> bool {
    busy && !stopping && interrupted.is_some_and(|at| now.duration_since(at) >= INTERRUPT_GRACE)
}

/// The chats whose interrupt is overdue: their program stopped as Stop does (the next message starts another), the
/// turn told over to those attached at once, and why, in a quiet line (the host's look, each second).
pub(crate) fn interrupts_overdue(server: &mut crate::server::Server) {
    let now = Instant::now();
    let overdue: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| interrupt_overdue(s.interrupted, s.busy, s.process.as_ref().is_none_or(|p| p.stopping), now))
        .map(|(sid, _)| sid.clone())
        .collect();
    for sid in overdue {
        let Some(session) = server.sessions.get_mut(&sid) else { continue };
        session.interrupted = None;
        if let Some(proc) = &mut session.process {
            proc.stop(false, false);
        }
        let name = match program(session.meta.model.as_deref()) {
            "claude" => "claude".to_owned(),
            other => crate::wording::say(&format!("programs.{other}"), &[]),
        };
        let note = crate::wording::say("chat_notes.interrupt_overdue", &[("program", name.into())]);
        let session = &server.sessions[&sid];
        server.session_event(session, crate::server::own(&sid, &Out::Stderr { subtype: None, text: note }), false, None);
        server.session_event(
            session,
            crate::server::own(&sid, &Out::Interrupted { subtype: "interrupted", is_error: false }),
            false,
            None,
        );
        server.dirty = true;
    }
}

#[cfg(test)]
mod interrupt_grace {
    use super::*;

    #[test]
    fn an_interrupt_has_five_seconds_to_end_its_turn() {
        let now = Instant::now();
        let at = |s: u64| Some(now - Duration::from_secs(s));
        assert!(!interrupt_overdue(at(4), true, false, now), "still in its grace");
        assert!(interrupt_overdue(at(5), true, false, now), "5 s on, still at its turn: stopped");
        assert!(!interrupt_overdue(at(9), false, false, now), "its turn ended");
        assert!(!interrupt_overdue(at(9), true, true, now), "being stopped already");
        assert!(!interrupt_overdue(None, true, false, now), "never interrupted");
    }
}

#[cfg(test)]
mod deleted_to_trash {
    use super::*;

    #[test]
    fn a_deleted_chats_files_go_to_the_trash_never_over_another() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("Trash");
        let make = |name: &str| {
            let p = dir.path().join(name);
            fs::write(&p, name).unwrap();
            p
        };
        let first = trash_in(&make("a b.jsonl"), &base, PathBuf::new()).unwrap();
        assert_eq!(first, base.join("files/a b.jsonl"));
        let info = fs::read_to_string(base.join("info/a b.jsonl.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=") && info.contains("a%20b.jsonl"), "{info}");
        // (a second of the same name: numbered, the first left as it was)
        let second = trash_in(&make("a b.jsonl"), &base, PathBuf::new()).unwrap();
        assert_eq!(second, base.join("files/a b 2.jsonl"));
        assert_eq!(fs::read_to_string(&first).unwrap(), "a b.jsonl");
        // (macOS: into ~/.Trash, no info)
        let mac = dir.path().join(".Trash");
        fs::create_dir(&mac).unwrap();
        assert_eq!(trash_in(&make("c.json"), &base, mac.clone()).unwrap(), mac.join("c.json"));
    }

    #[test]
    fn whats_trashed_can_be_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let (chat, base) = (dir.path().join("a.jsonl"), dir.path().join("Trash"));
        fs::write(&chat, "a").unwrap();
        let to = trash_in(&chat, &base, PathBuf::new()).unwrap();
        assert!(!chat.exists() && base.join("info/a.jsonl.trashinfo").exists());
        put_back(&Trashed { to, kept_in: None }, &chat);
        assert_eq!(fs::read_to_string(&chat).unwrap(), "a");
        assert!(!base.join("info/a.jsonl.trashinfo").exists());
    }

    #[test]
    fn with_no_trash_to_take_it_its_kept_in_baudes_own() {
        let dir = tempfile::tempdir().unwrap();
        let keep = dir.path().join("baude/trash");
        let chat = dir.path().join("a.jsonl");
        for (n, name) in [(1, "a.jsonl"), (2, "a 2.jsonl")] {
            fs::write(&chat, n.to_string()).unwrap();
            let Trashed { to, kept_in } = keep_in(&chat, &keep).unwrap();
            assert_eq!((to, kept_in), (keep.join(name), Some(keep.clone())));
            assert!(!chat.exists() && fs::read_to_string(keep.join(name)).unwrap() == n.to_string());
        }
        // (another disk: a folder copied whole)
        fs::create_dir_all(dir.path().join("a/b")).unwrap();
        fs::write(dir.path().join("a/b/c"), "c").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("gone", dir.path().join("a/b/link")).unwrap();
        copy_all(&dir.path().join("a"), &keep.join("a")).unwrap();
        #[cfg(unix)]
        assert_eq!(fs::read_link(keep.join("a/b/link")).unwrap(), Path::new("gone"));
        assert_eq!(fs::read_to_string(keep.join("a/b/c")).unwrap(), "c");
    }
}

#[cfg(test)]
mod unanswered_asks {
    use super::*;

    #[test]
    fn an_ask_nobody_answers_in_time_is_answered_as_its_default_says() {
        // (P123: ask_timeout and ask_default)
        let ask = Held::of(json!({"request_id": "r1", "request": {"tool_name": "Bash", "input": {"command": "ls"}}}));
        let wait = Duration::from_secs(90);
        assert_eq!(json!(unanswered(&ask, true, wait)), json!({"behavior": "allow", "updatedInput": {"command": "ls"}}));
        assert_eq!(json!(unanswered(&ask, false, wait)), json!({"behavior": "deny", "message": "Nobody answered within 90 s."}));
        let mut session = Session::default();
        assert_eq!(ask_timeout(&session), None, "none set: asks wait");
        session.meta.ask_timeout = Some(90.0);
        assert_eq!(ask_timeout(&session), Some(wait));
        session.meta.ask_timeout = Some(0.0);
        assert_eq!(ask_timeout(&session), None, "0: none");
    }

    #[test]
    fn claude_aliases_and_ids_route_to_claude() {
        // (P576: told apart by their names alone, no program's models listed for it)
        for m in [None, Some("opus"), Some("sonnet"), Some("haiku"), Some("fable"), Some("claude-opus-5-5")] {
            assert_eq!(program(m), "claude", "{m:?}");
        }
        assert_eq!(program(Some("codex/gpt-5.5")), "codex");
        assert_eq!(program(Some("antigravity/gemini-4")), "antigravity");
        assert_eq!(program(Some("agent/studio/apple")), "apple");
        assert_eq!(program(Some("agent/studio/qwen3")), "pi");
    }

    #[test]
    fn an_ask_waits_for_one_whose_connection_just_dropped() {
        // (P612: their head reconnecting as the host restarted: not answered for them meanwhile)
        let now = Instant::now();
        assert!(someone_answers(true, None, now));
        assert!(someone_answers(false, Some(now - Duration::from_secs(90)), now), "dropped 90 s ago: waited for");
        assert!(!someone_answers(false, Some(now - Duration::from_secs(121)), now), "gone two minutes: answered as its default says");
        assert!(!someone_answers(false, None, now));
    }
}



#[cfg(test)]
mod context_asked {
    #[test]
    fn replies_and_tool_results_advance_only_their_own_meter() {
        use crate::agentmsg::Said;
        use serde_json::json;
        let advances = |msg| super::context_progress(&Said::of(&msg));
        assert!(advances(json!({"type":"assistant","message":{"content":[{"type":"text","text":"Done"}]}})));
        let mut tool = json!({"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}});
        assert!(advances(tool.clone()));
        tool["parent_tool_use_id"] = json!("child");
        assert!(!advances(tool));
        assert!(!advances(json!({"type":"assistant","parent_tool_use_id":"child"})));
        assert!(!advances(json!({"type":"user","message":{"content":"hi"}})));
        assert!(!advances(json!({"type":"stream_event"})));
    }

    #[test]
    fn the_context_count_is_asked_again_as_it_changes() {
        use super::context_changes as asked;
        assert!(asked("result", Some("success")), "a turn's end");
        assert!(asked("system", Some("compact_boundary")), "a compaction");
        assert!(asked("set_model", None) && asked("rewind_conversation", None), "a model picked, a revert");
        assert!(!asked("system", Some("init")) && !asked("assistant", None) && !asked("interrupt", None));
    }
}


#[test]
fn desktop_guard_checks_at_delivery_and_exempts_host_turns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.jsonl");
    fs::write(&path, "abc").unwrap();
    let mut session = Session::default();
    session.meta.path = Some(path.to_string_lossy().into_owned());
    assert!(desktop_changed(&session).is_ok());
    session.meta.desktop = true;
    assert!(desktop_changed(&session).is_err());
    session.meta.written = Some(3);
    assert!(desktop_changed(&session).is_ok());
    fs::write(&path, "abcd").unwrap();
    assert!(desktop_changed(&session).is_err());
    session.busy = true;
    assert!(desktop_changed(&session).is_ok());
    session.busy = false;
    session.asks.insert("question".into(), Held::default());
    assert!(desktop_changed(&session).is_ok());

}
