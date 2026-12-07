use std::{fs, io, os::unix::fs::MetadataExt, path::Path};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::constants;
use serde_json::{Value, json};

use crate::{
    server::{Server, error, reply},
    state::{Session, bot_dir, mkdir, now, shorten, tidy, truthy, write_atomic, write_strict},
};

pub(crate) fn set(server: &Server, session: &mut Session, msg: &Value) -> Result<Value, String> {
    let bot = &msg["bot"];
    if bot.is_null() {
        session.meta.as_object_mut().unwrap().shift_remove("bot");
    } else {
        let name = tidy(bot["name"].as_str().unwrap_or_default(), 80);
        if name.is_empty() {
            return Err("a Bot has a name".into());
        }
        let picture = bot["picture"].as_str();
        let data = picture
            .filter(|picture| !picture.is_empty())
            .map(|picture| {
                if picture.len() > (constants::BOT_PICTURE_MAX as usize).div_ceil(3) * 4 {
                    return Err("the picture is too big (2 MB at most)".to_owned());
                }
                let bytes = STANDARD
                    .decode(picture)
                    .map_err(|e| format!("invalid base64 picture: {e}"))?;
                if bytes.len() > constants::BOT_PICTURE_MAX as usize {
                    return Err("the picture is too big (2 MB at most)".into());
                }
                Ok(bytes)
            })
            .transpose()?;
        let folder = name_folder(server, session, &name, true)?;
        let was_bot = session.meta["bot"].is_object();
        let since = session.meta["bot"]["since"].as_f64().unwrap_or_else(now);
        session.meta["bot"] = json!({"name":name,"since":since});
        for key in ["bot_child_done", "bot_child_archive_at"] {
            session.meta.as_object_mut().unwrap().shift_remove(key);
        }
        let docs = crate::docs::docs_folder(&folder)?;
        if !was_bot {
            // (a new Bot: its docs as they are now are what its changes are reviewed against, docs.seen.json)
            crate::docs::reviewed_from_now(&docs)?;
        }
        let seen = folder.join("memory.seen.md");
        if !seen.exists() {
            write_atomic(&seen, b"").map_err(|e| e.to_string())?;
        }
        let path = folder.join("picture");
        if let Some(bytes) = data {
            write_strict(&path, &bytes, None).map_err(|e| e.to_string())?;
        } else if picture == Some("") && path.symlink_metadata().is_ok() {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    session.save(&server.dir).map_err(|e| e.to_string())?;
    Ok(reply(
        msg,
        "bot_set",
        json!({"session":listing(server, session)}),
    ))
}

/// A Bot's folder (bot_dir) named after it (bots/<Name>, a number after it if another Bot's has it), as it's named:
/// the one it has moved there, or made (serverrun.name_bot_folder); if_renamed: only if its name's changed. Left where
/// it is while its agent's at a turn.
fn name_folder(
    server: &Server,
    session: &mut Session,
    name: &str,
    if_renamed: bool,
) -> Result<std::path::PathBuf, String> {
    let root = server.dir.join("bots");
    let before = bot_dir(&server.dir, &session.meta);
    let mut folder = before.clone();
    let previous_name = session.meta["bot"]["name"].as_str();
    if (!if_renamed || previous_name != Some(name)) && !session.busy {
        let base: String = name
            .chars()
            .map(|c| {
                if c.is_control() || "/\\:*?\"<>|()[]{}".contains(c) {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let base = shorten(base.trim_matches([' ', '.']), 64);
        let base = if base.is_empty() {
            "Bot"
        } else {
            base.trim_matches([' ', '.'])
        };
        let taken = |name: &str| {
            server.sessions.values().any(|session| {
                session.meta["bot_folder"]
                    .as_str()
                    .is_some_and(|f| f.to_lowercase() == name.to_lowercase())
            })
        };
        mkdir(&root).map_err(|e| e.to_string())?;
        if let Some((name, to)) = (1..100).find_map(|index| {
            let name = if index == 1 {
                base.to_owned()
            } else {
                format!("{base} {index}")
            };
            let to = root.join(&name);
            (!taken(&name) && (to == before || to.symlink_metadata().is_err()))
                .then_some((name, to))
        }) && to != before
        {
            if before.is_dir() {
                let old = session.meta["bot_folder"].clone();
                session.meta["bot_folder"] = json!(name);
                session.meta["bot_moving"] = json!(before.file_name());
                session.save(&server.dir).map_err(|e| e.to_string())?;
                if let Err(issue) = fs::rename(&before, &to) {
                    session.meta["bot_folder"] = old;
                    session
                        .meta
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("bot_moving");
                    let _ = session.save(&server.dir);
                    return Err(issue.to_string());
                }
            } else {
                mkdir(&to).map_err(|e| e.to_string())?;
            }
            folder = to;
            session.meta["bot_folder"] = json!(name);
            session
                .meta
                .as_object_mut()
                .unwrap()
                .shift_remove("bot_moving");
        }
    }
    Ok(folder)
}

/// (as the host starts) Each Bot's folder settled: one a crash left between saving its folder's name and moving it,
/// moved (recover); one kept by its session's id till now, named after the Bot; its memory its docs' Home
/// (serverrun.settle_bot_folders). Never stops the host.
pub(crate) fn settle(server: &mut Server) {
    let ids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| s.meta["bot"].is_object())
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        let Some(mut session) = server.sessions.remove(&id) else {
            continue;
        };
        let settled = (|| -> Result<(), String> {
            recover(&server.dir, &mut session).map_err(|e| e.to_string())?;
            if session.meta["bot_folder"]
                .as_str()
                .is_none_or(str::is_empty)
            {
                let name = session.meta["bot"]["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("Bot")
                    .to_owned();
                name_folder(server, &mut session, &name, false)?;
                session.save(&server.dir).map_err(|e| e.to_string())?;
            }
            let folder = bot_dir(&server.dir, &session.meta);
            if folder.is_dir() {
                crate::docs::docs_folder(&folder)?;
            }
            Ok(())
        })();
        if let Err(issue) = settled {
            eprintln!("baude-server: {id}: its Bot's folder not settled: {issue}");
        }
        server.sessions.insert(id, session);
    }
}

pub(crate) fn picture(server: &Server, session: &Session, msg: &Value) -> io::Result<Value> {
    let path = bot_dir(&server.dir, &session.meta).join("picture");
    let picture = match fs::read(path) {
        Ok(data) => Some(STANDARD.encode(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(reply(
        msg,
        "bot_picture",
        json!({"session":session.session_id(),"picture":picture}),
    ))
}

pub(crate) fn recover(dir: &Path, session: &mut Session) -> io::Result<()> {
    let Some(old) = session.meta["bot_moving"].as_str().filter(|name| {
        let mut parts = Path::new(name).components();
        matches!(parts.next(), Some(std::path::Component::Normal(_))) && parts.next().is_none()
    }) else {
        return Ok(());
    };
    let before = dir.join("bots").join(old);
    let after = bot_dir(dir, &session.meta);
    if before.is_dir() && !after.exists() {
        fs::rename(before, after)?;
    }
    session
        .meta
        .as_object_mut()
        .unwrap()
        .shift_remove("bot_moving");
    session.save(dir)
}

pub(crate) fn not_a_bot(msg: &Value) -> Value {
    error(msg, "ValueError: not a Bot")
}

/// Each Bot's docs folder (docs_key's, listed under the lock).
pub(crate) fn docs_dirs(
    dir: &Path,
    sessions: &std::collections::BTreeMap<String, Session>,
) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<_> = sessions
        .values()
        .filter(|s| s.meta["bot"].is_object())
        .map(|s| bot_dir(dir, &s.meta).join("docs"))
        .collect();
    dirs.sort();
    dirs
}

/// Bots' docs as written last, in a word (their files' times and sizes): another once one's written. Off the lock.
pub(crate) fn docs_key(dirs: &[std::path::PathBuf]) -> String {
    fn walk(hash: &mut sha1_smol::Sha1, root: &Path) {
        let mut files: Vec<_> = fs::read_dir(root).into_iter().flatten().flatten().collect();
        files.sort_by_key(|file| file.file_name());
        for file in &files {
            if let Ok(stat) = fs::metadata(file.path())
                && stat.is_file()
            {
                let modified =
                    i128::from(stat.mtime()) * 1_000_000_000 + i128::from(stat.mtime_nsec());
                hash.update(
                    format!("{}:{modified}:{};", file.path().display(), stat.len()).as_bytes(),
                );
            }
        }
        for file in files {
            if file.file_type().is_ok_and(|ty| ty.is_dir()) {
                walk(hash, &file.path());
            }
        }
    }
    let mut hash = sha1_smol::Sha1::new();
    for dir in dirs {
        walk(&mut hash, dir);
    }
    hash.digest().to_string()[..12].to_owned()
}

/// Each Bot's memory as last read off the lock (look_memories), by its Home's path: (its time and size, its text). A
/// chat's start reads it from here while its Home's time and size are still these (one stat under the lock).
static MEMORIES: std::sync::Mutex<
    Option<std::collections::HashMap<std::path::PathBuf, (i128, u64, String)>>,
> = std::sync::Mutex::new(None);
/// Bot folders whose docs folder's been made and their memory folded into Home (docs_folder) since the host started.
static SETTLED: std::sync::Mutex<Option<std::collections::HashSet<std::path::PathBuf>>> =
    std::sync::Mutex::new(None);

fn stat_key(st: &fs::Metadata) -> (i128, u64) {
    (
        i128::from(st.mtime()) * 1_000_000_000 + i128::from(st.mtime_nsec()),
        st.len(),
    )
}

/// Each Bot's Home read again where it's changed (dirs: docs_dirs'), off the lock: what memory_of gives a chat's start.
pub(crate) fn look_memories(dirs: &[std::path::PathBuf]) {
    let mut read = std::collections::HashMap::new();
    for docs in dirs {
        let path = docs.join(crate::docs::MEMORY);
        let Ok(st) = fs::metadata(&path) else {
            continue;
        };
        let (at, size) = stat_key(&st);
        let had = MEMORIES
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|m| m.get(&path).cloned());
        let entry = match had {
            Some(e) if e.0 == at && e.1 == size => e,
            _ => match fs::read(&path).ok().and_then(|b| String::from_utf8(b).ok()) {
                Some(text) => (at, size, text),
                None => continue,
            },
        };
        read.insert(path, entry);
    }
    *MEMORIES.lock().unwrap() = Some(read);
}

/// Bytes of a Bot's memory put in what its agent's told (an argument, 128 KiB at most on Linux; the rest it reads in
/// the file): serverstate.BOT_MEMORY_TOLD.
const MEMORY_TOLD: usize = 32 << 10;

/// A BotOf ({id, name, host?}) validated and normalised, default_host filling host when it's absent; else None
/// (serverstate.clean_bot_of).
pub(crate) fn clean_bot_of(bot: &Value, default_host: &str) -> Option<Value> {
    let bot_id = crate::state::id(&bot["id"])?;
    let host = bot["host"]
        .as_str()
        .filter(|h| !h.is_empty())
        .unwrap_or(default_host);
    let given = &bot["name"];
    let falsy = given.is_null()
        || given == ""
        || given == false
        || given == 0
        || given.as_array().is_some_and(Vec::is_empty)
        || given.as_object().is_some_and(serde_json::Map::is_empty);
    let name: String = (if falsy {
        "Bot".to_owned()
    } else {
        baude_wire::py::py_str(given)
    })
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .chars()
    .take(60)
    .collect();
    let mut out = json!({"id": bot_id, "name": name});
    if !host.is_empty() {
        out["host"] = json!(host);
    }
    Some(out)
}

fn named(meta: &Value) -> String {
    meta["bot"]["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .unwrap_or("Bot")
        .to_owned()
}

/// The Bot a chat is of ({id, name, host}): its own, a Bot's; else the one it was started under (its bot_of, or the
/// Bot here up its spawned_by chain); None for a chat of no Bot's or a side question (Session.bot_of).
pub(crate) fn bot_of(server: &Server, session: &Session) -> Option<Value> {
    let me = server.id();
    if session.meta["ephemeral"] == true {
        return None;
    }
    if session.meta["bot"].is_object() {
        return clean_bot_of(
            &json!({"id": session.session_id(), "name": named(&session.meta)}),
            me,
        );
    }
    if let Some(got) = clean_bot_of(&session.meta["bot_of"], me) {
        return Some(got);
    }
    let mut seen = std::collections::BTreeSet::from([session.session_id().to_owned()]);
    let mut cur = session;
    while let Some(pid) = cur.meta["spawned_by"]
        .as_str()
        .filter(|p| !p.is_empty() && !seen.contains(*p))
    {
        seen.insert(pid.to_owned());
        cur = server.sessions.get(pid)?;
        if cur.meta["ephemeral"] == true {
            return None;
        }
        if cur.meta["bot"].is_object() {
            return bot_of(server, cur);
        }
        if let Some(got) = clean_bot_of(&cur.meta["bot_of"], me) {
            return Some(got);
        }
    }
    None
}

/// A sub-Bot's parent Bot: the Bot up its spawned_by chain, or its bot_of as the chat that started it said it; None
/// for a Bot of no Bot's, or a chat that isn't a Bot (Session.parent_bot, BaudeInternal#451).
pub(crate) fn parent_bot(server: &Server, session: &Session) -> Option<Value> {
    if !session.meta["bot"].is_object() {
        return None;
    }
    let me = server.id();
    let mut seen = std::collections::BTreeSet::from([session.session_id().to_owned()]);
    let mut cur = session;
    while let Some(pid) = cur.meta["spawned_by"]
        .as_str()
        .filter(|p| !p.is_empty() && !seen.contains(*p))
    {
        seen.insert(pid.to_owned());
        let Some(next) = server.sessions.get(pid) else {
            break;
        };
        cur = next;
        if cur.meta["bot"].is_object() {
            return clean_bot_of(
                &json!({"id": cur.session_id(), "name": named(&cur.meta)}),
                me,
            );
        }
    }
    clean_bot_of(&session.meta["bot_of"], me)
}

/// A session's listing, with its Bot as every head's told it (a Bot's subchat: its Bot; a sub-Bot: its parent).
pub(crate) fn listing(server: &Server, session: &Session) -> Value {
    let mut out = session.listing(&server.dir);
    out["bot_of"] = if session.meta["bot"].is_object() {
        parent_bot(server, session)
    } else {
        bot_of(server, session)
    }
    .unwrap_or(Value::Null);
    out["browser"] = browser_as(server, session);
    out
}

/// What a Bot's agent is told at each start, after its harness's own instructions: who it is, and its memory (its first
/// MEMORY_TOLD bytes, cut at a line's end; the rest it's told is in the file): serverstate.bot_system.
pub(crate) fn bot_system(name: &str, memory_path: &Path, memory: &str) -> String {
    let mut told = baude_wire::py::strip(memory).to_owned();
    let mut rest = String::new();
    if told.len() > MEMORY_TOLD {
        let mut end = MEMORY_TOLD;
        while !told.is_char_boundary(end) {
            end -= 1;
        }
        let cut = told[..end].to_owned();
        told = match cut.rfind('\n') {
            Some(at) => cut[..at].to_owned(),
            None => cut,
        };
        rest = format!(
            "\n\nThat's the first {} KB of your memory: the rest is in the file. Read it before you rely on what's \
             there, and make the memory shorter.",
            told.len() >> 10
        );
    }
    let memory = if told.is_empty() {
        "Your memory is empty so far.".to_owned()
    } else {
        format!("Your memory as this run starts:\n<memory>\n{told}\n</memory>{rest}")
    };
    format!(
        "You are {name}, a Bot: a chat the user keeps coming back to, with a name and a memory that last.\n\
         Your memory is the Markdown file {}. It is yours to keep: read it, and edit it with your file tools when you \
         learn something worth keeping (who the user is, what they want, how they like to work, what's in progress), \
         and take out what's no longer true. Keep it short and current; the user can read and edit it too.\n\
         Changes of yours the user rejects disappear from the file: don't put them back unless they ask you to \
         (memory.seen.md in the Bot folder is their copy of what they've accepted: leave it as it is).\n\
         When the person answers an ask in their Inbox, it comes to you as a <baude-inbox ask=… title=… task=…> \
         block: <pressed> (a button) with its <field>s, or <wrote> (their own words, which answer it as a button \
         would); <ask> holds the ask itself the first time. Act on it, and don't raise again what they've answered. \
         Asks you raised with ask_user are revised with mcp__chat__revise_ask; asks your tasks raised, with \
         mcp__mesh__revise_ask.\n\n{memory}",
        memory_path.display()
    )
}

/// A Bot's memory as its agent's told it: its Home's path and text (bot_memory's, read: "" if there's none). Its docs
/// folder's made once (docs_folder) and its Home's text taken from what look_memories read off the lock while it's
/// unchanged since: read here only if it's changed since the last look.
fn memory_of(server: &Server, meta: &Value) -> Result<(std::path::PathBuf, String), String> {
    let folder = bot_dir(&server.dir, meta);
    let mut docs = folder.join("docs");
    let settled = SETTLED
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.contains(&folder))
        && docs.symlink_metadata().is_ok_and(|st| st.is_dir());
    if !settled {
        docs = crate::docs::docs_folder(&folder)?;
        SETTLED
            .lock()
            .unwrap()
            .get_or_insert_default()
            .insert(folder.clone());
    }
    // (its docs kept in its folder's git history as it's read, as Python's bot_memory keeps them; git off the lock)
    std::thread::spawn(move || {
        let _ = crate::docs::version(&folder);
    });
    let path = docs.join(crate::docs::MEMORY);
    let st = match fs::metadata(&path) {
        Ok(st) => st,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((path, String::new())),
        Err(e) => return Err(crate::state::os_text(&e, Some(&path))),
    };
    let (at, size) = stat_key(&st);
    if let Some((_, _, text)) = MEMORIES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&path))
        .filter(|e| e.0 == at && e.1 == size)
    {
        return Ok((path, text.clone()));
    }
    let text = match fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(crate::state::os_text(&e, Some(&path))),
    };
    Ok((path, text))
}

/// What a chat a Bot started (bot: bot_of's) is told as it starts: that it's the Bot's, with the Bot's docs, tasks
/// and the Inbox; and the Bot's memory, where the Bot's here (serversessions.child_told).
pub(crate) fn child_told(server: &Server, bot: &Value, memory: Option<&str>) -> String {
    let mut told = format!(
        "You are working as a child of the Bot {}. Its memory is its docs' Home.md (below, if it's given you here). \
         Its docs are in docs/ (mcp__mesh__bot_docs lists and reads them): read Home.md if it isn't below, and the \
         ones relevant to your task before you work. Its tasks are yours to create and run (mcp__mesh__set_task, \
         run_task), and a script runs once with inline_task (task_sdk: what a script can call). If the owner must \
         decide something, raise it with mcp__chat__ask_user.",
        baude_wire::py::py_str(&bot["name"])
    );
    let fetched;
    let memory = match memory {
        Some(m) => m,
        None => {
            fetched = bot["id"]
                .as_str()
                .and_then(|bid| server.sessions.get(bid))
                .filter(|home| home.meta["bot"].is_object())
                .and_then(|home| memory_of(server, &home.meta).ok())
                .map(|(_, text)| text)
                .unwrap_or_default();
            &fetched
        }
    };
    let kept = baude_wire::py::strip(memory);
    if !kept.is_empty() {
        told.push_str(&format!(
            "\n\nThe Bot's memory as this run starts:\n<memory>\n{kept}\n</memory>"
        ));
    }
    told
}

/// What a chat's agent is told as it starts, after its own system prompt (serversessions.ensure_proc's told): a
/// Bot's, who it is and its memory (a sub-Bot's, its parent Bot's too); a Bot's chat's, child_told; then, every
/// chat's but a side question's and a head's own tools', the Shared docs. And, for a Bot, the folder its memory's in
/// (its agent's to edit).
pub(crate) fn told(
    server: &Server,
    session: &Session,
) -> (Option<String>, Option<std::path::PathBuf>) {
    let program = crate::sessions::program(&session.meta["model"]);
    let mut told = None;
    let mut folder = None;
    if matches!(program, "claude" | "pi" | "codex" | "apple" | "antigravity") {
        if session.meta["bot"].is_object() {
            let (path, text) = memory_of(server, &session.meta).unwrap_or_else(|_| {
                (
                    bot_dir(&server.dir, &session.meta)
                        .join("docs")
                        .join(crate::docs::MEMORY),
                    String::new(),
                )
            });
            folder = path.parent().map(Path::to_path_buf);
            let mut said = bot_system(&named(&session.meta), &path, &text);
            if let Some(parent) = parent_bot(server, session) {
                said += "\n\n";
                said += &child_told(server, &parent, session.remote_bot_memory.as_deref());
            }
            told = Some(said);
        } else if let Some(bot) = bot_of(server, session) {
            told = Some(child_told(
                server,
                &bot,
                session.remote_bot_memory.as_deref(),
            ));
        }
    }
    if matches!(program, "claude" | "pi" | "codex" | "antigravity")
        && session.meta["ephemeral"] != true
        && let Some(said) = crate::shared::told(server)
    {
        told = Some(match told {
            Some(t) => format!("{t}\n\n{said}"),
            None => said,
        });
    }
    (told, folder)
}

/// The browser profile a chat's browser tools drive, as {id, name}: one it was started with (browser_profile); its
/// Bot's, a Bot's or a Bot's chat's; else the chats' shared one (Session.browser_as).
pub(crate) fn browser_as(server: &Server, session: &Session) -> Value {
    if let Some(named) = session.meta["browser_profile"]
        .as_str()
        .filter(|n| !n.trim().is_empty())
    {
        let named: String = named
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(60)
            .collect();
        return json!({"id": format!("profile:{named}"), "name": named});
    }
    match bot_of(server, session) {
        Some(bot) => json!({"id": bot["id"], "name": bot["name"]}),
        None => json!({"id": "chats", "name": "Chats"}),
    }
}

/// A finished Bot child's time to be talked to again before it's archived (Python's BOT_CHILD_ARCHIVE_S).
const CHILD_ARCHIVE_S: f64 = 600.0;

/// Is a chat doing anything: at a turn, asking, running a command, a background task or a subagent, running a task of
/// its Bot's, or a chat it started that is (Python's at_work, BaudeInternal#466, #522)?
pub(crate) fn at_work(server: &Server, session: &Session, depth: usize) -> bool {
    if session.busy
        || !session.asks.is_empty()
        || !session.running_commands().is_empty()
        || !session.track.running_tasks().is_empty()
        || crate::tasks::running_for(server, session.session_id())
    {
        return true;
    }
    depth < 4
        && server.sessions.values().any(|c| {
            c.meta["spawned_by"].as_str() == Some(session.session_id())
                && !truthy(&c.meta["archived"])
                && at_work(server, c, depth + 1)
        })
}

/// A Bot child's first finished turn starts its archive clock, unless another message follows it (followed); one at
/// work (at_work) is held off the clock till it isn't (archive_children).
pub(crate) fn child_finished(server: &mut Server, session: &mut Session, followed: bool) {
    let m = &session.meta;
    if !truthy(&m["spawned_by"])
        || !truthy(&m["bot_of"])
        || truthy(&m["bot"])
        || followed
        || truthy(&m["bot_child_reused"])
        || truthy(&m["archived"])
        || truthy(&m["resume_at"])
    {
        return;
    }
    session.meta["bot_child_done"] = json!(true);
    if !at_work(server, session, 0) {
        session.meta["bot_child_archive_at"] = json!(now() + CHILD_ARCHIVE_S);
    }
    let _ = session.save(&server.dir);
    server.dirty = true;
}

/// Finished Bot children, ten minutes after they were last at work (at_work): their clock is off while they are, so
/// they aren't shown fading meanwhile. One written in by its user, or spoken to, is kept (Python's
/// archive_bot_children).
pub(crate) fn archive_children(server: &mut Server) {
    let now = now();
    let looked: Vec<(String, bool)> = server
        .sessions
        .values()
        .filter(|s| {
            let m = &s.meta;
            !(truthy(&m["archived"])
                || truthy(&m["bot_child_reused"])
                || truthy(&m["bot"])
                || m["bot_child_archive_at"].is_null() && !truthy(&m["bot_child_done"]))
        })
        .map(|s| (s.session_id().to_owned(), at_work(server, s, 0)))
        .collect();
    for (sid, working) in looked {
        let dir = server.dir.clone();
        let Some(s) = server.sessions.get_mut(&sid) else {
            continue;
        };
        let due = s.meta["bot_child_archive_at"].as_f64();
        let has_due = !s.meta["bot_child_archive_at"].is_null();
        if working {
            if has_due {
                s.meta
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("bot_child_archive_at");
                s.meta["bot_child_done"] = json!(true);
                let _ = s.save(&dir);
                server.dirty = true;
            }
        } else if !has_due {
            s.meta["bot_child_archive_at"] = json!(now + CHILD_ARCHIVE_S);
            let _ = s.save(&dir);
            server.dirty = true;
        } else if due.is_some_and(|due| due <= now) {
            s.meta["archived"] = json!(true);
            s.meta
                .as_object_mut()
                .unwrap()
                .shift_remove("bot_child_archive_at");
            if let Some(proc) = &mut s.process {
                proc.stop(false, false);
            }
            let _ = s.save(&dir);
            server.dirty = true;
        }
    }
}

/// (not under the lock) A Bot's Home.md fetched over the mesh from the host the Bot lives on (bot: {id, host}), or ""
/// (Python's remote_bot_memory).
async fn remote_memory(socket: &Path, bot: &Value) -> String {
    let (Some(member), bot_id) = (bot["host"].as_str(), bot["id"].clone()) else {
        return String::new();
    };
    let fetch = async {
        let (mut r, mut w, _) = crate::proxied::reach(socket, member).await.ok()?;
        baude_wire::write_line(
            &mut w,
            &json!({"op": "bot_docs", "session": bot_id, "action": "read", "path": "Home.md", "req": 1}),
        )
        .await
        .ok()?;
        loop {
            let got = tokio::time::timeout(std::time::Duration::from_secs(5), r.read())
                .await
                .ok()?
                .ok()??;
            if got["req"] != 1 {
                continue;
            }
            return Some(if got["op"] == "bot_docs" {
                got["text"].as_str().unwrap_or_default().to_owned()
            } else {
                String::new()
            });
        }
    };
    fetch.await.unwrap_or_default()
}

/// (not under the lock) A remote Bot's Home.md fetched before a chat's agent is started for msg, for its child (or
/// its sub-Bot) to be told it: an input or a held message sent (Python's prefetch_bot_memory), or a chat started with
/// a prompt under a Bot elsewhere (start's prefetched_memory: kept for conn's start, Server.prefetched).
pub(crate) async fn prefetch(host: &crate::server::Host, conn: u64, msg: &Value) {
    if msg["op"] == "start" {
        if msg["ephemeral"] == true || msg["prompt"].as_str().is_none_or(|p| p.trim().is_empty()) {
            return;
        }
        let (bot, socket) = {
            let server = host.lock().unwrap();
            let origin =
                crate::state::id(&msg["fork_from"]).and_then(|sid| server.sessions.get(sid));
            let spawned_by = crate::state::id(&msg["spawned_by"]);
            let parent = origin.or_else(|| spawned_by.and_then(|sid| server.sessions.get(sid)));
            let bot = clean_bot_of(&msg["bot_of"], "").or_else(|| {
                parent
                    .filter(|_| spawned_by.is_some() || origin.is_some())
                    .and_then(|p| bot_of(&server, p))
            });
            let Some(bot) = bot.filter(|b| b["host"].as_str().is_some_and(|h| h != server.id()))
            else {
                return;
            };
            (bot, server.setup.socket.clone())
        };
        let text = remote_memory(&socket, &bot).await;
        if !text.is_empty() {
            host.lock().unwrap().prefetched = Some((conn, text));
        }
        return;
    }
    if !(msg["op"] == "input" || msg["op"] == "held" && truthy(&msg["send"])) {
        return;
    }
    let Some(sid) = msg["session"].as_str() else {
        return;
    };
    let (bot, socket) = {
        let server = host.lock().unwrap();
        let Some(s) = server.sessions.get(sid) else {
            return;
        };
        if s.process.as_ref().is_some_and(|p| !p.stopping) {
            return;
        }
        let bot = if s.meta["bot"].is_object() {
            parent_bot(&server, s)
        } else {
            bot_of(&server, s)
        };
        let Some(bot) = bot.filter(|b| {
            b["id"]
                .as_str()
                .is_some_and(|id| !server.sessions.contains_key(id))
                && b["host"]
                    .as_str()
                    .is_some_and(|h| !h.is_empty() && h != server.id())
        }) else {
            return;
        };
        (bot, server.setup.socket.clone())
    };
    let text = remote_memory(&socket, &bot).await;
    if !text.is_empty()
        && let Some(s) = host.lock().unwrap().sessions.get_mut(sid)
    {
        s.remote_bot_memory = Some(text);
    }
}
