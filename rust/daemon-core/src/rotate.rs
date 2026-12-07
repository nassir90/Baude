//! rotate (Python's ServerRunning.rotate, rotate_to, demote, can_rotate and settle_rotations): a Bot's conversation
//! archived as a past thread of its own (a session, read-only, "<Bot> / <its title>"), or made a chat nested under
//! the Bot (demote), and the Bot carried on afresh, on another model if it's given. Kept in an order a crash can't
//! spoil: the thread's settings first (rotating), then its files moved, then the Bot's; one left half done is
//! finished or undone as the host next starts (settle).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use serde_json::{Value, json};

use crate::{
    server::{Server, reply},
    sessions::program,
    state::{Session, now, session_file, text, truthy},
    wording::say,
};

const THREAD_KEYS: &[&str] = &[
    "path",
    "cli_id",
    "title",
    "prompt",
    "said",
    "written",
    "cut",
    "context_usage",
    "codex_started",
    "fork_from",
    "adopted",
    "desktop",
    "ended",
    "seen",
];
const BOT_KEYS: &[&str] = &[
    "bot",
    "autofix",
    "held",
    "waits_on",
    "reports",
    "follow_ups",
    "routines",
    "task_run",
    "spawned_by",
    "start_key",
    "rotated",
    "last_thread",
    "composer",
    "bot_folder",
    "bot_moving",
    "queue",
];
const ROTATE_SLOW_S: f64 = 1.0;

/// Why it can't be rotated: a plain error, or BackgroundRunning (what it's running).
enum Refused {
    Plain(String),
    Background(Vec<String>),
}

impl From<String> for Refused {
    fn from(e: String) -> Self {
        Self::Plain(e)
    }
}

fn os(e: std::io::Error, path: &Path) -> Refused {
    Refused::Plain(crate::state::os_text(&e, Some(path)))
}

fn background(session: &Session) -> Vec<String> {
    let mut whats: Vec<String> = session
        .running_commands()
        .iter()
        .map(|c| text(&c["what"]).unwrap_or_default().to_owned())
        .collect();
    whats.extend(session.track.background_agents());
    whats
}

/// Refused if a session can't be rotated now (it isn't a Bot, it's at a turn or has turns queued, it runs something in
/// the background, or asking: a task's ask waits on it).
fn can_rotate(session: &Session, anyway: bool, asking: bool) -> Result<(), Refused> {
    if !truthy(&session.meta["bot"]) {
        return Err(say("host_errors.not_a_bot", &[]).into());
    }
    if session.busy || !session.asks.is_empty() || crate::sessions::queued(session) {
        return Err(say("host_errors.at_a_turn", &[]).into());
    }
    let whats = background(session);
    if !whats.is_empty() && !anyway {
        return Err(Refused::Background(whats));
    }
    if asking {
        return Err(say("host_errors.task_asking", &[]).into());
    }
    Ok(())
}

/// (from, to) of what a rotation moves from the Bot to its thread: the host's own transcript, its senders.
fn rotated_files(dir: &Path, bot: &str, thread: &str) -> [(PathBuf, PathBuf); 2] {
    let transcripts = dir.join("transcripts");
    [
        (
            transcripts.join(format!("{bot}.jsonl")),
            transcripts.join(format!("{thread}.jsonl")),
        ),
        (
            crate::sessions::senders_path(dir, bot),
            crate::sessions::senders_path(dir, thread),
        ),
    ]
}

/// A rotation not kept to its end: its files moved back to the Bot, and the thread gone.
fn undo(dir: &Path, bot: &str, thread: &str) {
    for (src, dst) in rotated_files(dir, bot, thread) {
        if dst.exists() && !src.exists() {
            let _ = fs::rename(&dst, &src);
        }
    }
    let _ = fs::remove_file(session_file(dir, thread));
}

/// (as the host starts) Rotations a crash left half done: one whose Bot's settings were kept, finished; any other
/// undone, its Bot as it was.
pub(crate) fn settle(dir: &Path, sessions: &mut BTreeMap<String, Session>) {
    let rotating: Vec<String> = sessions
        .iter()
        .filter(|(_, s)| truthy(&s.meta["rotating"]))
        .map(|(id, _)| id.clone())
        .collect();
    for tid in rotating {
        let of = text(&sessions[&tid].meta["thread_of"])
            .unwrap_or_default()
            .to_owned();
        if sessions
            .get(&of)
            .is_some_and(|b| b.meta["last_thread"] == json!(tid))
        {
            let t = sessions.get_mut(&tid).unwrap();
            t.meta.as_object_mut().unwrap().shift_remove("rotating");
            let _ = t.save(dir);
        } else {
            eprintln!("baude-server: rotating {of}: undone, the host stopped before it was");
            undo(dir, &of, &tid);
            sessions.remove(&tid);
        }
    }
}

/// Its agent between turns let go of, as a new one starts with its next message.
fn let_go(session: &mut Session) {
    if let Some(mut proc) = session.process.take() {
        proc.stop(false, false);
        session.track.forget();
        session.routes.clear();
    }
}

/// time.strftime("%-d %b %Y", localtime(at)).
fn day(at: f64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let t = at as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!(
        "{} {} {}",
        tm.tm_mday,
        MONTHS[tm.tm_mon.clamp(0, 11) as usize],
        tm.tm_year + 1900
    )
}

fn bot_of(server: &Server, session: &Session) -> Value {
    let name = text(&session.meta["bot"]["name"])
        .filter(|n| !n.is_empty())
        .unwrap_or("Bot");
    let name: String = baude_wire::py::split(name)
        .join(" ")
        .chars()
        .take(60)
        .collect();
    json!({"id": session.session_id(), "name": name, "host": server.id()})
}

/// The Bot's conversation archived as a past thread, and the Bot carried on afresh. The thread's id.
fn rotate(server: &mut Server, session: &mut Session, anyway: bool) -> Result<String, Refused> {
    let (mut took, mut at) = (Vec::new(), Instant::now());
    let mut step = |name: &'static str| {
        took.push((name, at.elapsed().as_secs_f64()));
        at = Instant::now();
    };
    can_rotate(
        session,
        anyway,
        crate::tasks::asking(server, session.session_id()),
    )?;
    if anyway {
        session.track.forget();
    }
    if session.transcript(&server.dir).is_none() {
        return Err(say("host_errors.nothing_to_rotate", &[]).into());
    }
    let _ = session.rescan(&server.dir);
    step("read");
    let sid = session.session_id().to_owned();
    let listed = crate::bot::listing(server, &session);
    let mut meta = session.meta.clone();
    {
        let m = meta.as_object_mut().unwrap();
        for key in BOT_KEYS {
            m.shift_remove(*key);
        }
    }
    let title = text(&listed["title"])
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            day(listed["created"]
                .as_f64()
                .filter(|c| *c != 0.0)
                .unwrap_or_else(now))
        });
    let tid = uuid::Uuid::new_v4().to_string();
    let bot_name = text(&session.meta["bot"]["name"])
        .unwrap_or_default()
        .to_owned();
    let native = |meta: &Value| matches!(program(&meta["model"]), "codex" | "antigravity");
    let cli_id = if truthy(&session.meta["cli_id"]) {
        session.meta["cli_id"].clone()
    } else if native(&session.meta) {
        Value::Null
    } else {
        json!(sid)
    };
    meta["id"] = json!(tid);
    meta["archived"] = json!(true);
    meta["thread_of"] = json!(sid);
    meta["title"] = json!(format!("{bot_name} / {title}"));
    meta["bot_of"] = bot_of(server, session);
    meta["rotating"] = json!(true);
    meta["cli_id"] = cli_id;
    if !truthy(&meta["cli_id"]) {
        meta.as_object_mut().unwrap().shift_remove("cli_id");
    }
    if truthy(&meta["ended"]) {
        meta["seen"] = meta["ended"].clone();
    }
    let mut thread = Session {
        meta,
        ..Session::default()
    };
    let was = session.meta.clone();
    let kept = (|| -> Result<(), Refused> {
        thread
            .save(&server.dir)
            .map_err(|e| os(e, &session_file(&server.dir, &tid)))?;
        for (src, dst) in rotated_files(&server.dir, &sid, &tid) {
            if src.exists() {
                if let Some(parent) = dst.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                fs::rename(&src, &dst).map_err(|e| os(e, &src))?;
            }
        }
        let ended = session.meta["ended"].clone();
        let m = session.meta.as_object_mut().unwrap();
        for key in THREAD_KEYS {
            m.shift_remove(*key);
        }
        if truthy(&ended) {
            session.meta["seen"] = ended;
        }
        if !native(&session.meta) {
            session.meta["cli_id"] = json!(uuid::Uuid::new_v4().to_string());
        }
        session.meta["said"] = listed["said"].clone();
        session.meta["rotated"] = baude_wire::py::float(now());
        session.meta["senders"] = json!(session.meta["senders"].as_i64().unwrap_or(0) + 1);
        session.meta["last_thread"] = json!(tid);
        session
            .save(&server.dir)
            .map_err(|e| os(e, &session_file(&server.dir, &sid)))?;
        Ok(())
    })();
    step("saved");
    if let Err(e) = kept {
        session.meta = was;
        undo(&server.dir, &sid, &tid);
        return Err(e);
    }
    let_go(session);
    thread
        .meta
        .as_object_mut()
        .unwrap()
        .shift_remove("rotating");
    if let Err(e) = thread.save(&server.dir) {
        eprintln!("baude-server: rotating {sid}: {tid} not marked done yet: {e}");
    }
    // (what's read of the Bot's transcript carried over to its thread, not read again from its start)
    thread.scan = std::mem::take(&mut session.scan);
    let _ = thread.rescan(&server.dir);
    step("thread");
    let _ = session.rescan(&server.dir);
    step("bot");
    server.sessions.insert(tid.clone(), thread);
    let total: f64 = took.iter().map(|(_, t)| t).sum();
    if total > ROTATE_SLOW_S {
        let said: Vec<String> = took.iter().map(|(n, t)| format!("{n} {t:.2}s")).collect();
        eprintln!("baude-server: rotating {sid} took {}", said.join(", "));
    }
    Ok(tid)
}

/// The Bot's conversation made a chat of its own nested under it; the Bot goes on afresh.
fn demote(server: &mut Server, session: &mut Session, anyway: bool) -> Result<String, Refused> {
    let tid = rotate(server, session, anyway)?;
    let prefix = format!(
        "{} / ",
        text(&session.meta["bot"]["name"]).unwrap_or_default()
    );
    let bot = bot_of(server, session);
    let thread = server.sessions.get_mut(&tid).unwrap();
    let m = thread.meta.as_object_mut().unwrap();
    for key in [
        "archived",
        "thread_of",
        "seen",
        "fork_from",
        "desktop",
        "bot_child_archive_at",
    ] {
        m.shift_remove(key);
    }
    let listed = text(&thread.meta["title"]).unwrap_or_default().to_owned();
    thread.meta["spawned_by"] = json!(session.session_id());
    thread.meta["title"] = json!(listed.strip_prefix(&prefix).unwrap_or(&listed));
    thread.meta["bot_of"] = bot;
    thread.meta["bot_child_reused"] = json!(true);
    thread
        .save(&server.dir)
        .map_err(|e| os(e, &session_file(&server.dir, &tid)))?;
    eprintln!(
        "baude-server: demoted {}: its conversation a chat of its own, {tid}",
        session.session_id()
    );
    Ok(tid)
}

/// models.program_mode, with whether the program has modes and effort (PROGRAMS).
fn launch(model: &Value, mode: &Value, effort: &Value) -> (&'static str, Value, Value) {
    let p = program(model);
    let (modes, efforts) = match p {
        "antigravity" => (true, false),
        "apple" => (false, false),
        "pi" => (false, true),
        _ => (true, true),
    };
    let mode = match p {
        "codex" => {
            if mode
                .as_str()
                .is_some_and(|m| ["default", "auto", "bypassPermissions"].contains(&m))
            {
                mode.clone()
            } else {
                json!("default")
            }
        }
        "antigravity" => {
            if mode.as_str().is_some_and(|m| {
                [
                    "default",
                    "acceptEdits",
                    "plan",
                    "auto",
                    "bypassPermissions",
                ]
                .contains(&m)
            }) {
                mode.clone()
            } else {
                json!("default")
            }
        }
        _ => mode.clone(),
    };
    (
        p,
        if modes { mode } else { json!("default") },
        if efforts { effort.clone() } else { Value::Null },
    )
}

/// The Bot moved onto model: rotated if anything's been said in it, and carried on afresh on it. Its past thread.
fn rotate_to(
    server: &mut Server,
    session: &mut Session,
    model: &Value,
    effort: &Value,
) -> Result<Option<String>, Refused> {
    let Some(name) = model
        .as_str()
        .filter(|m| !baude_wire::py::strip(m).is_empty())
    else {
        return Err("model is a model's name".to_owned().into());
    };
    if !crate::sessions::can_run(server, model) {
        return Err(say(
            "host_errors.cant_run",
            &[("host", json!(server.name())), ("model", json!(name))],
        )
        .into());
    }
    can_rotate(
        session,
        false,
        crate::tasks::asking(server, session.session_id()),
    )?;
    let thread = if session.transcript(&server.dir).is_some() {
        Some(rotate(server, session, false)?)
    } else {
        None
    };
    let was = program(&session.meta["model"]);
    let effort = if effort.as_str().is_some_and(|e| !e.is_empty()) {
        effort.clone()
    } else {
        session.meta["effort"].clone()
    };
    let (now_on, mode, effort) = launch(model, &session.meta["mode"], &effort);
    session.meta["model"] = model.clone();
    session.meta["mode"] = mode;
    session.meta["effort"] = effort;
    if now_on != was {
        let m = session.meta.as_object_mut().unwrap();
        for key in ["cli_id", "path", "codex_started", "context_usage", "init"] {
            m.shift_remove(key);
        }
        if !matches!(now_on, "codex" | "antigravity") {
            session.meta["cli_id"] = json!(uuid::Uuid::new_v4().to_string());
        }
    }
    session
        .save(&server.dir)
        .map_err(|e| os(e, &session_file(&server.dir, session.session_id())))?;
    let_go(session);
    eprintln!("baude-server: moved {} onto {name}", session.session_id());
    Ok(thread)
}

/// rotate: its reply (rotated, with the Bot and its past thread as they're listed; or why it can't be).
pub(crate) fn op(server: &mut Server, session: &mut Session, msg: &Value) -> Value {
    let anyway = truthy(&msg["anyway"]);
    let done = if truthy(&msg["demote"]) {
        demote(server, session, anyway).map(Some)
    } else if msg["model"].is_null() {
        rotate(server, session, anyway).map(Some)
    } else {
        rotate_to(server, session, &msg["model"], &msg["effort"])
    };
    match done {
        Ok(thread) => {
            if let Some(tid) = &thread {
                eprintln!(
                    "baude-server: rotated {}: its conversation archived as {tid}",
                    session.session_id()
                );
            }
            server.dirty = true;
            let thread = thread
                .and_then(|t| server.sessions.get(&t))
                .map(|t| crate::bot::listing(server, &t));
            reply(
                msg,
                "rotated",
                json!({"session": crate::bot::listing(server, &session), "thread": thread}),
            )
        }
        Err(Refused::Plain(e)) => reply(msg, "error", json!({"error": e, "plain": true})),
        Err(Refused::Background(mut whats)) => {
            whats.retain(|w| !w.is_empty());
            if whats.is_empty() {
                whats.push("?".into());
            }
            reply(
                msg,
                "error",
                json!({"error": say("host_errors.background_running", &[]), "plain": true, "code": "background_running",
                   "detail": whats.join(", ")}),
            )
        }
    }
}
