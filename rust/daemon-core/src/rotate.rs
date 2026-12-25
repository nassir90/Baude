//! rotate: a Bot's conversation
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

use baude_wire::{Outgoing, types as wire};

use crate::{
    server::Server,
    sessions::program,
    state::{Session, now, session_file},
    wording::{say, say_with},
};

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
        .into_iter()
        .map(|c| c.what.unwrap_or_default())
        .collect();
    whats.extend(session.track.background_agents());
    whats
}

/// Refused if a session can't be rotated now (it isn't a Bot, it's at a turn or has turns queued, it runs something in
/// the background, or asking: a task's ask waits on it).
fn can_rotate(session: &Session, anyway: bool, asking: bool) -> Result<(), Refused> {
    if session.meta.bot.is_none() {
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
        .filter(|(_, s)| s.meta.rotating)
        .map(|(id, _)| id.clone())
        .collect();
    for tid in rotating {
        let of = sessions[&tid].meta.thread_of.clone().unwrap_or_default();
        if sessions
            .get(&of)
            .is_some_and(|b| b.meta.last_thread.as_deref() == Some(tid.as_str()))
        {
            let t = sessions.get_mut(&tid).unwrap();
            t.meta.rotating = Default::default();
            let _ = t.save(dir);
        } else {
            eprintln!("baude-server: rotating {of}: undone, the host stopped before it was");
            undo(dir, &of, &tid);
            sessions.remove(&tid);
        }
    }
}

/// Its agent between turns let go of, as a new one starts with its next message.
pub(crate) fn let_go(server: &Server, session: &mut Session) {
    if let Some(mut proc) = session.process.take() {
        proc.stop(false, false);
        session.track.forget();
        crate::sessions::cancel_routes(session, |conn, reply| server.send(conn, reply));
    }
}

/// time.strftime("%-d %b %Y", localtime(at)).
fn day(at: f64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let z = crate::platform::local_zoned(at as i64);
    format!(
        "{} {} {}",
        z.day(),
        MONTHS[(z.month() - 1).clamp(0, 11) as usize],
        z.year()
    )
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
    let listed = crate::bot::listing(server, session);
    let mut meta = session.meta.clone();
    meta.clear_bot();
    let created = listed.created.clone().flatten().and_then(|c| c.as_f64()).filter(|c| *c != 0.0);
    let title = session
        .title()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| day(created.unwrap_or_else(now)));
    let tid = uuid::Uuid::new_v4().to_string();
    let bot_name = session.meta.bot_name().filter(|n| !n.is_empty())
        .unwrap_or_default()
        .to_owned();
    let native = |meta: &crate::meta::SessionMeta| matches!(program(meta.model.as_deref()), "codex" | "antigravity");
    let cli_id = if session.meta.cli_id.as_deref().is_some_and(|s| !s.is_empty()) {
        session.meta.cli_id.clone()
    } else if native(&session.meta) {
        None
    } else {
        Some(sid.clone())
    };
    meta.id = tid.clone();
    meta.archived = true;
    meta.next_permission_mode = None;
    meta.thread_of = Some(sid.clone());
    meta.title = Some(format!("{bot_name} / {title}"));
    meta.bot_of = crate::bot::bot_itself(session, server.id());
    meta.rotating = true;
    meta.cli_id = cli_id;
    if meta.ended.is_some() {
        meta.all_seen();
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
        let ended = session.meta.ended.clone();
        session.meta.clear_thread();
        session.meta.seen_by.clear();
        session.meta.seen = ended;
        if !native(&session.meta) {
            session.meta.cli_id = Some(uuid::Uuid::new_v4().to_string());
        }
        session.meta.said = listed.said.clone().flatten().and_then(|s| s.as_f64());
        session.meta.rotated = Some(now());
        session.meta.senders += 1;
        session.meta.last_thread = Some(tid.clone());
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
    let_go(server, session);
    thread.meta.rotating = Default::default();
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
        session.meta.bot_name().filter(|n| !n.is_empty()).unwrap_or_default()
    );
    let bot = crate::bot::bot_itself(session, server.id());
    let thread = server.sessions.get_mut(&tid).unwrap();
    let m = &mut thread.meta;
    m.archived = false;
    m.thread_of = None;
    m.seen = None;
    m.fork_from = None;
    m.desktop = false;
    m.bot_child_archive_at = None;
    let listed = m.title.clone().unwrap_or_default();
    m.spawned_by = Some(session.session_id().to_owned());
    m.title = Some(listed.strip_prefix(&prefix).unwrap_or(&listed).to_owned());
    m.bot_of = bot;
    thread.meta.bot_child_reused = true;
    thread
        .save(&server.dir)
        .map_err(|e| os(e, &session_file(&server.dir, &tid)))?;
    eprintln!(
        "baude-server: demoted {}: its conversation a chat of its own, {tid}",
        session.session_id()
    );
    Ok(tid)
}

/// The program model runs on, and the mode and effort it's started with: those of the program's that it has.
fn launch(model: &str, mode: Option<&str>, effort: Option<String>) -> (&'static str, String, Option<String>) {
    let p = program(Some(model));
    let (modes, efforts) = match p {
        "antigravity" => (true, false),
        "apple" => (false, false),
        "pi" => (false, true),
        _ => (true, true),
    };
    let known: &[&str] = match p {
        "codex" => &["default", "auto", "bypassPermissions"],
        "antigravity" => &["default", "acceptEdits", "plan", "auto", "bypassPermissions"],
        _ => &[],
    };
    let mode = match mode {
        Some(m) if modes && (known.is_empty() || known.contains(&m)) => m.to_owned(),
        _ => "default".to_owned(),
    };
    (p, mode, effort.filter(|_| efforts))
}

/// A session moved onto model (of whatever program), at effort if its program has one: a new program starts a new
/// native conversation, so what ties it to the old one is dropped.
pub(crate) fn move_onto(session: &mut Session, name: &str, effort: Option<String>) {
    let was = program(session.meta.model.as_deref());
    crate::sessions::apply_safer_mode(session);
    let (now_on, mode, effort) = launch(name, session.meta.mode.as_deref(), effort);
    session.meta.model = Some(name.to_owned());
    session.meta.mode = Some(mode);
    session.meta.effort = effort;
    // A speed choice for one provider must not opt in to another provider's paid tier.
    if now_on != was {
        session.meta.fast = false;
    }
    if now_on == "codex" {
        // (Codex's effort: its model's own where the one kept isn't one it has; codex.rs)
        let catalog = crate::codex::catalog(Some(&crate::accounts::profile(&session.meta)));
        session.meta.fast &= crate::codex::fast_support(&catalog, name) == Some(true);
        session.meta.effort = crate::codex::effort_of(
            &catalog,
            name,
            session.meta.effort.as_deref().filter(|s| !s.is_empty()).map(str::to_owned),
        );
    }
    if now_on != was {
        let m = &mut session.meta;
        m.cli_id = None;
        m.path = None;
        m.codex_started = false;
        m.context_usage = None;
        m.init = None;
        if !matches!(now_on, "codex" | "antigravity") {
            m.cli_id = Some(uuid::Uuid::new_v4().to_string());
        }
    }
}

/// The Bot moved onto model: rotated if anything's been said in it, and carried on afresh on it. Its past thread.
/// Err: why not, in words (what it's running in the background listed).
pub(crate) fn rotate_to(
    server: &mut Server,
    session: &mut Session,
    model: &str,
    effort: Option<&str>,
) -> Result<Option<String>, String> {
    rotate_onto(server, session, model, effort).map_err(|e| match e {
        Refused::Plain(e) => e,
        Refused::Background(whats) => {
            let whats: Vec<String> = whats.into_iter().filter(|w| !w.is_empty()).collect();
            let said = say("host_errors.background_running", &[]);
            if whats.is_empty() { said } else { format!("{said}: {}", whats.join(", ")) }
        }
    })
}

/// A chat with nothing said in it moved onto model (of whatever program), its agent, if one's starting, let go of.
pub(crate) fn move_fresh(server: &mut Server, session: &mut Session, model: &str) -> Result<(), String> {
    if !crate::sessions::can_run(server, Some(model)) {
        return Err(say_with(
            "host_errors.cant_run",
            &[("host", server.name().into()), ("model", model.into())],
        ));
    }
    move_onto(session, model, session.meta.effort.clone());
    crate::sessions::cancel_incompatible_mode(server, session);
    session
        .save(&server.dir)
        .map_err(|e| crate::state::os_text(&e, Some(&session_file(&server.dir, session.session_id()))))?;
    let_go(server, session);
    crate::accounts::tell(server, session); // (on another program's subscription)
    eprintln!("baude-server: moved {} onto {model}", session.session_id());
    Ok(())
}

fn rotate_onto(
    server: &mut Server,
    session: &mut Session,
    model: &str,
    effort: Option<&str>,
) -> Result<Option<String>, Refused> {
    let Some(name) = Some(model).filter(|m| !str::trim(m).is_empty()) else {
        return Err("model is a model's name".to_owned().into());
    };
    if !crate::sessions::can_run(server, Some(name)) {
        return Err(say_with(
            "host_errors.cant_run",
            &[("host", server.name().into()), ("model", name.into())],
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
    let effort = effort.filter(|e| !e.is_empty()).map(str::to_owned).or_else(|| session.meta.effort.clone());
    move_onto(session, name, effort);
    crate::sessions::cancel_incompatible_mode(server, session);
    session
        .save(&server.dir)
        .map_err(|e| os(e, &session_file(&server.dir, session.session_id())))?;
    let_go(server, session);
    crate::accounts::tell(server, session); // (on another program's subscription)
    eprintln!("baude-server: moved {} onto {name}", session.session_id());
    Ok(thread)
}

/// rotate: its reply (rotated, with the Bot and its past thread as they're listed; or why it can't be).
pub(crate) fn op(server: &mut Server, session: &mut Session, asked: &wire::Rotate) -> Outgoing {
    let req = asked.req.clone();
    let anyway = asked.anyway.flatten() == Some(true);
    let done = if asked.demote.flatten() == Some(true) {
        demote(server, session, anyway).map(Some)
    } else if let Some(model) = asked.model.clone().flatten() {
        rotate_onto(server, session, &model, asked.effort.clone().flatten().as_deref())
    } else {
        rotate(server, session, anyway).map(Some)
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
            Outgoing::from(wire::Rotated {
                req,
                session: crate::bot::listing(server, session),
                thread: Some(thread),
                ..Default::default()
            })
        }
        Err(Refused::Plain(e)) => Outgoing::from(wire::Error {
            req,
            error: e,
            plain: Some(true),
            ..Default::default()
        }),
        Err(Refused::Background(mut whats)) => {
            whats.retain(|w| !w.is_empty());
            if whats.is_empty() {
                whats.push("?".into());
            }
            Outgoing::from(wire::Error {
                req,
                error: say("host_errors.background_running", &[]),
                plain: Some(true),
                code: Some(wire::ErrorCode::BackgroundRunning),
                detail: Some(whats.join(", ")),
                ..Default::default()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P511: only a Bot is rotated, and not while it works, has an ask open, or a task's ask waits on it.
    #[test]
    fn a_bot_is_rotated_only_when_its_idle() {
        let mut s = Session::default();
        assert!(can_rotate(&s, false, false).is_err(), "not a Bot");
        s.meta.bot = Some(Default::default());
        assert!(can_rotate(&s, false, false).is_ok());
        s.busy = true;
        assert!(can_rotate(&s, true, false).is_err(), "at a turn, even anyway");
        s.busy = false;
        s.asks.insert("r1".into(), Default::default());
        assert!(can_rotate(&s, false, false).is_err(), "an ask open");
        s.asks.clear();
        assert!(can_rotate(&s, false, true).is_err(), "a task's ask waits on it");
    }

    /// P532: moved onto another kind of model, its mode and effort kept only where that program has them.
    #[test]
    fn a_bot_moved_onto_another_kind_of_model_keeps_what_that_program_takes() {
        assert_eq!(launch("opus", Some("plan"), Some("high".into())), ("claude", "plan".to_owned(), Some("high".into())));
        assert_eq!(launch("codex/gpt-5.5", Some("plan"), Some("high".into())).1, "default", "Codex has no plan mode");
        assert_eq!(launch("codex/gpt-5.5", Some("auto"), None).1, "auto");
        assert_eq!(launch("antigravity/gemini-3", Some("acceptEdits"), Some("high".into())), ("antigravity", "acceptEdits".to_owned(), None), "no effort");
        assert_eq!(launch("apple", Some("auto"), Some("high".into())), ("apple", "default".to_owned(), None));
    }
}
