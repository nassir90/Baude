use std::{fs, io, path::Path};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{
    constants,
    types::{self as wire, BotOf},
};
use baude_wire::Request;

use crate::{
    server::{Req, Server},
    state::{Session, bot_dir, mkdir, now, shorten, tidy, write_atomic, write_strict},
};

pub(crate) fn set(server: &Server, session: &mut Session, asked: &wire::Bot) -> Result<wire::BotSetReply, String> {
    if let Some(Some(bot)) = &asked.bot {
        let name = tidy(&bot.name, 80);
        if name.is_empty() {
            return Err("a Bot has a name".into());
        }
        let picture = bot.picture.as_ref().and_then(|p| p.as_deref());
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
        let was_bot = session.meta.bot.is_some();
        let since = session.meta.bot.as_ref().and_then(|b| b.since).unwrap_or_else(now);
        session.meta.bot = Some(crate::meta::BotMeta { name: name.clone(), since: Some(since) });
        // (made of a new chat nothing's been said in: there for good all the same, so kept on disk and listed)
        if std::mem::take(&mut session.meta.draft) {
            session.meta.bot_child_reused = true; // (its user's own: not archived for time if it's no Bot later)
        }
        session.meta.bot_child_done = false;
        session.meta.bot_child_archive_at = None;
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
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        session.scan.picture_mtime = fs::metadata(&path).ok().map(|st| crate::state::mtime(&st));
    } else {
        session.meta.bot = Default::default();
    }
    session.save(&server.dir).map_err(|e| e.to_string())?;
    Ok(wire::BotSetReply { req: asked.req.clone(), session: Some(listing(server, session)), ..Default::default() })
}

/// The name a Bot's folder is given after it: what a file name can't have made '-', at most 64 characters, "Bot" if
/// nothing's left (P536).
fn folder_base(name: &str) -> String {
    let base: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|()[]{}".contains(c) { '-' } else { c })
        .collect();
    let base = shorten(base.trim_matches([' ', '.']), 64);
    let base = base.trim_matches([' ', '.']);
    if base.is_empty() { "Bot".to_owned() } else { base.to_owned() }
}

/// A Bot's folder (bot_dir) named after it (bots/<Name>, a number after it if another Bot's has it), as it's named:
/// the one it has moved there, or made; if_renamed: only if its name's changed. Left where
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
    let previous_name = session.meta.bot_name();
    if (!if_renamed || previous_name != Some(name)) && !session.busy {
        let base = folder_base(name);
        let base = base.as_str();
        let taken = |name: &str| {
            server.sessions.values().any(|session| {
                session.meta.bot_folder
                    .as_deref()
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
                let old = session.meta.bot_folder.clone();
                session.meta.bot_folder = Some(name.clone());
                session.meta.bot_moving = before.file_name().map(|f| f.to_string_lossy().into_owned());
                session.save(&server.dir).map_err(|e| e.to_string())?;
                if let Err(issue) = fs::rename(&before, &to) {
                    session.meta.bot_folder = old;
                    session.meta.bot_moving = Default::default();
                    let _ = session.save(&server.dir);
                    return Err(issue.to_string());
                }
            } else {
                mkdir(&to).map_err(|e| e.to_string())?;
            }
            folder = to;
            session.meta.bot_folder = Some(name);
            session.meta.bot_moving = Default::default();
        }
    }
    Ok(folder)
}

/// (as the host starts) Each Bot's folder settled: one a crash left between saving its folder's name and moving it,
/// moved (recover); one kept by its session's id till now, named after the Bot; its memory its docs' Home.
/// Never stops the host.
pub(crate) fn settle(server: &mut Server) {
    let ids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| s.meta.bot.is_some())
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        let Some(mut session) = server.sessions.remove(&id) else {
            continue;
        };
        let settled = (|| -> Result<(), String> {
            recover(&server.dir, &mut session).map_err(|e| e.to_string())?;
            if session.meta.bot_folder.as_deref().is_none_or(str::is_empty) {
                let name = session
                    .meta
                    .bot_name()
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

pub(crate) fn picture(server: &Server, session: &Session, req: Req) -> io::Result<wire::BotPictureReply> {
    let path = bot_dir(&server.dir, &session.meta).join("picture");
    let picture = match fs::read(path) {
        Ok(data) => Some(STANDARD.encode(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(wire::BotPictureReply { req, session: session.session_id().to_owned(), picture: Some(picture), ..Default::default() })
}

pub(crate) fn recover(dir: &Path, session: &mut Session) -> io::Result<()> {
    let Some(old) = session.meta.bot_moving.as_deref().filter(|name| {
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
    session.meta.bot_moving = Default::default();
    session.save(dir)
}

pub(crate) fn not_a_bot(req: Req) -> wire::Error {
    crate::server::failed(req, "not a Bot")
}

/// Each Bot's docs folder (docs_key's, listed under the lock).
pub(crate) fn docs_dirs(
    dir: &Path,
    sessions: &std::collections::BTreeMap<String, Session>,
) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<_> = sessions
        .values()
        .filter(|s| s.meta.bot.is_some())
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
                let modified = crate::platform::mtime_ns(&stat);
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
    (crate::platform::mtime_ns(st), st.len())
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
/// the file).
const MEMORY_TOLD: usize = 32 << 10;

/// A Bot as a chat of it names it: its id, its name in single spaces (60 at most, "Bot" if it has none), and its
/// host, default_host where it says none (none if that's empty too); None if its id isn't one.
pub(crate) fn clean_bot_of(bot: &BotOf, default_host: &str) -> Option<BotOf> {
    if !crate::state::is_id(&bot.id) {
        return None;
    }
    let name = bot.name.clone().flatten().filter(|n| !n.trim().is_empty());
    let name: String = name
        .as_deref()
        .unwrap_or("Bot")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect();
    let host = bot.host.clone().flatten().filter(|h| !h.is_empty());
    let host = host.or_else(|| (!default_host.is_empty()).then(|| default_host.to_owned()));
    Some(BotOf { id: bot.id.clone(), name: Some(Some(name)), host: Some(host) })
}

/// The BotOf a start names, cleaned (clean_bot_of); None if it isn't one.
pub(crate) fn bot_of_sent(bot: &wire::StartBotOf, default_host: &str) -> Option<BotOf> {
    let bot = BotOf { id: bot.id.clone(), name: Some(bot.name.clone()), host: Some(bot.host.clone()) };
    clean_bot_of(&bot, default_host)
}

/// A Bot chat itself, as a chat of it names it.
pub(crate) fn bot_itself(session: &Session, host: &str) -> Option<BotOf> {
    let name = session.meta.bot_name().filter(|n| !n.is_empty()).unwrap_or("Bot");
    clean_bot_of(
        &BotOf { id: session.session_id().to_owned(), name: Some(Some(name.to_owned())), host: None },
        host,
    )
}

/// The Bot a chat is of: its own, a Bot's; else the one it was started under (its bot_of, or the Bot here up its
/// spawned_by chain); None for a chat of no Bot's or a side question.
pub(crate) fn bot_of(server: &Server, session: &Session) -> Option<BotOf> {
    let me = server.id();
    if session.meta.ephemeral {
        return None;
    }
    if session.meta.bot.is_some() {
        return bot_itself(session, me);
    }
    if let Some(got) = session.meta.bot_of.as_ref().and_then(|b| clean_bot_of(b, me)) {
        return Some(got);
    }
    let mut seen = std::collections::BTreeSet::from([session.session_id().to_owned()]);
    let mut cur = session;
    while let Some(pid) = cur.meta.spawned_by.as_deref().filter(|p| !p.is_empty() && !seen.contains(*p)) {
        seen.insert(pid.to_owned());
        cur = server.sessions.get(pid)?;
        if cur.meta.ephemeral {
            return None;
        }
        if cur.meta.bot.is_some() {
            return bot_of(server, cur);
        }
        if let Some(got) = cur.meta.bot_of.as_ref().and_then(|b| clean_bot_of(b, me)) {
            return Some(got);
        }
    }
    None
}

/// A sub-Bot's parent Bot: the Bot up its spawned_by chain, or its bot_of as the chat that started it said it; None
/// for a Bot of no Bot's, or a chat that isn't a Bot (BaudeInternal#451).
pub(crate) fn parent_bot(server: &Server, session: &Session) -> Option<BotOf> {
    session.meta.bot.as_ref()?;
    let me = server.id();
    let mut seen = std::collections::BTreeSet::from([session.session_id().to_owned()]);
    let mut cur = session;
    while let Some(pid) = cur.meta.spawned_by.as_deref().filter(|p| !p.is_empty() && !seen.contains(*p)) {
        seen.insert(pid.to_owned());
        let Some(next) = server.sessions.get(pid) else {
            break;
        };
        cur = next;
        if cur.meta.bot.is_some() {
            return bot_itself(cur, me);
        }
    }
    session.meta.bot_of.as_ref().and_then(|b| clean_bot_of(b, me))
}

/// A session's listing, with its Bot as every head's told it (a Bot's subchat: its Bot; a sub-Bot: its parent).
pub(crate) fn listing_snapshot(server: &Server, session: &Session) -> crate::state::ListingSnapshot {
    let bot_of = if session.meta.bot.is_some() {
        parent_bot(server, session)
    } else {
        bot_of(server, session)
    };
    session.listing_snapshot(
        bot_of,
        crate::agenttools::browser_as(server, session),
        crate::agent_access::delivery_hold(server, session),
        (crate::policy::policy(server, session).wire(), crate::policy::state(server, session)),
    )
}

pub(crate) fn listing(server: &Server, session: &Session) -> wire::Session {
    listing_snapshot(server, session).into_session(&server.dir)
}

/// Its listing as it's told one connection: what they may do with it, and what they've seen of it.
pub(crate) fn listing_to(server: &Server, conn: u64, session: &Session) -> wire::Session {
    let listed = listing(server, session);
    match server.view(conn, session) {
        Some(view) => wire::Session { can: Some(view.can), seen: Some(view.seen), ..listed },
        None => listed,
    }
}

/// A memory's first `most` bytes, trimmed and cut at a line's end; and whether it was cut.
fn memory_cut(memory: &str, most: usize) -> (String, bool) {
    let told = str::trim(memory);
    if told.len() <= most {
        return (told.to_owned(), false);
    }
    let mut end = most;
    while !told.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &told[..end];
    (cut.rfind('\n').map_or(cut, |at| &cut[..at]).to_owned(), true)
}

/// What a Bot's agent is told at each start, after its harness's own instructions: who it is, and its memory (its first
/// MEMORY_TOLD bytes, cut at a line's end; the rest it's told is in the file).
pub(crate) fn bot_system(name: &str, memory_path: &Path, memory: &str) -> String {
    let (told, cut) = memory_cut(memory, MEMORY_TOLD);
    let mut rest = String::new();
    if cut {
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
         What the user picked out to keep (passages they bookmarked, each with their note and where it came from) \
         is your docs' Bookmarks.md, newest first: look there when they mention something they saved.\n\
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
fn memory_of(server: &Server, meta: &crate::meta::SessionMeta) -> Result<(std::path::PathBuf, String), String> {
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
    // (its docs kept in its folder's git history as it's read; git off the lock)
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
/// and the Inbox; and the Bot's memory, where the Bot's here.
pub(crate) fn child_told(server: &Server, bot: &BotOf, memory: Option<&str>) -> String {
    let mut told = format!(
        "You are working as a child of the Bot {}. Its memory is its docs' Home.md (below, if it's given you here). \
         Its docs are in docs/ (mcp__mesh__bot_docs lists and reads them): read Home.md if it isn't below, and the \
         ones relevant to your task before you work. Its tasks are yours to create and run (mcp__mesh__set_task, \
         run_task), and a script runs once with inline_task (task_sdk: what a script can call). If the owner must \
         decide something, raise it with mcp__chat__ask_user. What the owner picked out to keep (passages they \
         bookmarked, with their notes) is its docs' Bookmarks.md.",
        bot.name.clone().flatten().unwrap_or_default()
    );
    let fetched;
    let memory = match memory {
        Some(m) => m,
        None => {
            fetched = server
                .sessions
                .get(&bot.id)
                .filter(|home| home.meta.bot.is_some())
                .and_then(|home| memory_of(server, &home.meta).ok())
                .map(|(_, text)| text)
                .unwrap_or_default();
            &fetched
        }
    };
    let kept = str::trim(memory);
    if !kept.is_empty() {
        told.push_str(&format!(
            "\n\nThe Bot's memory as this run starts:\n<memory>\n{kept}\n</memory>"
        ));
    }
    told.push_str(&forebears_told(server, bot));
    told
}

/// How many Bots up a line are told of (a Bot's parent's parent and on: BaudeInternal#638).
const FOREBEARS_MOST: usize = 4;
/// How much of each forebear's memory is told (the rest: bot_docs reads it).
const FOREBEAR_TOLD: usize = 8 << 10;

/// The Bots above bot, nearest first: its parent Bot, that one's, and on, as far as they're here (a Bot on another host
/// ends the line: its own parent isn't known here), at most FOREBEARS_MOST.
fn forebears(server: &Server, bot: &BotOf) -> Vec<(BotOf, Result<String, String>)> {
    let mut seen = std::collections::BTreeSet::from([bot.id.clone()]);
    let mut out = Vec::new();
    let mut cur = server.sessions.get(&bot.id).filter(|s| s.meta.bot.is_some());
    while let Some(session) = cur
        && out.len() < FOREBEARS_MOST
    {
        let Some(up) = parent_bot(server, session).filter(|up| seen.insert(up.id.clone())) else { break };
        let home = server.sessions.get(&up.id).filter(|s| s.meta.bot.is_some());
        // (Err: why its memory isn't told: on another host, gone from here, or not readable)
        let elsewhere = up.host.clone().flatten().is_some_and(|h| h != server.id());
        let memory = match home {
            Some(h) => memory_of(server, &h.meta)
                .map(|(_, text)| text)
                .map_err(|e| format!("its memory couldn't be read here ({e})")),
            None if elsewhere => Err("on another host; bot_docs reads its memory there".to_owned()),
            None => Err("no longer a Bot on this host".to_owned()),
        };
        out.push((up, memory));
        cur = home;
    }
    out
}

/// What a Bot's child (or a sub-Bot) is told of the Bots its own Bot came from: each one's name, id and memory (its
/// first FOREBEAR_TOLD bytes), nearest first, so what they learned reaches it (BaudeInternal#638). "" for none.
fn forebears_told(server: &Server, bot: &BotOf) -> String {
    let line = forebears(server, bot);
    if line.is_empty() {
        return String::new();
    }
    let mut told = String::from(
        "\n\nThat Bot came from other Bots, nearest first. What they learned holds for you too unless the Bot's own \
         memory says otherwise; mcp__mesh__bot_docs with a Bot's session reads its docs.",
    );
    for (up, memory) in line {
        let name = up.name.clone().flatten().unwrap_or_default();
        let memory = match memory {
            Ok(memory) => memory,
            Err(why) => {
                told.push_str(&format!("\n\n{name} ({}): {why}.", up.id));
                continue;
            }
        };
        let (kept, cut) = memory_cut(&memory, FOREBEAR_TOLD);
        if kept.is_empty() {
            told.push_str(&format!("\n\n{name} ({}): its memory is empty.", up.id));
            continue;
        }
        let more = if cut { "\n(its memory goes on: bot_docs reads the rest)" } else { "" };
        told.push_str(&format!("\n\n{name} ({})'s memory:\n<memory>\n{kept}\n</memory>{more}", up.id));
    }
    told
}

/// What a chat's agent is told as it starts, after its own system prompt: a
/// Bot's, who it is and its memory (a sub-Bot's, its parent Bot's too); a Bot's chat's, child_told; then, every
/// chat's but a side question's and a head's own tools', the Shared docs. And, for a Bot, the folder its memory's in
/// (its agent's to edit).
pub(crate) fn told(
    server: &Server,
    session: &Session,
) -> (Option<String>, Option<std::path::PathBuf>) {
    // (Meta on a local model: its own prompt says it all, and its window's small)
    if session.meta.local_meta() {
        return (None, None);
    }
    let program = crate::sessions::program(session.meta.model.as_deref());
    let mut told = None;
    let mut folder = None;
    if matches!(program, "claude" | "pi" | "codex" | "apple" | "antigravity") {
        if session.meta.bot.is_some() {
            let (path, text) = memory_of(server, &session.meta).unwrap_or_else(|_| {
                (
                    bot_dir(&server.dir, &session.meta)
                        .join("docs")
                        .join(crate::docs::MEMORY),
                    String::new(),
                )
            });
            folder = path.parent().map(Path::to_path_buf);
            let mut said = bot_system(session.meta.bot_name().filter(|n| !n.is_empty()).unwrap_or("Bot"), &path, &text);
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
    // (its tools as commands in its shell: shellmcp, BaudeInternal#688)
    if crate::shellmcp::here(session) && crate::agenttools::supports_tools(session) {
        let said = crate::shellmcp::TOLD;
        told = Some(match told {
            Some(t) => format!("{t}\n\n{said}"),
            None => said.to_owned(),
        });
    }
    if matches!(program, "claude" | "pi" | "codex" | "antigravity")
        && !session.meta.ephemeral
        && let Some(said) = crate::shared::told(server)
    {
        told = Some(match told {
            Some(t) => format!("{t}\n\n{said}"),
            None => said,
        });
    }
    (told, folder)
}

/// A finished Bot child's time to be talked to again before it's archived.
const CHILD_ARCHIVE_S: f64 = 600.0;

/// Is a chat doing anything: at a turn, asking, running a command, a background task or a subagent, running a task of
/// its Bot's, or a chat it started that is (BaudeInternal#466, #522)?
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
            c.meta.spawned_by.as_deref() == Some(session.session_id())
                && !c.meta.archived
                && at_work(server, c, depth + 1)
        })
}

/// Has a chat something kept for it till its subscription is back (its queue, another chat's answer, an Inbox ask's,
/// what Auto-fix found), or has one it started? It isn't finished: archived, it'd never be sent any of it.
fn waits_on_subscription(server: &Server, session: &Session, depth: usize) -> bool {
    let m = &session.meta;
    let kept = m.queue.as_ref().is_some_and(|q| !q.turns.is_empty())
        || !m.reports.is_empty()
        || m.autofix.as_ref().is_some_and(|a| a.owes())
        || server.inbox.owes(session.session_id());
    kept && crate::sessions::queue_paused(&server.dir, session)
        || depth < 4
            && server.sessions.values().any(|c| {
                c.meta.spawned_by.as_deref() == Some(session.session_id())
                    && !c.meta.archived
                    && waits_on_subscription(server, c, depth + 1)
            })
}

/// A Bot child's first finished turn starts its archive clock, unless another message follows it (followed); one at
/// work (at_work) is held off the clock till it isn't (archive_children).
pub(crate) fn child_finished(server: &mut Server, session: &mut Session, followed: bool) {
    let m = &session.meta;
    if m.spawned_by.is_none()
        || m.bot_of.is_none()
        || m.bot.is_some()
        || followed
        || m.bot_child_reused
        || m.archived
        || m.resume_at.is_some()
    {
        return;
    }
    session.meta.bot_child_done = true;
    if !at_work(server, session, 0) && !waits_on_subscription(server, session, 0) {
        session.meta.bot_child_archive_at = Some(now() + CHILD_ARCHIVE_S);
    }
    let _ = session.save(&server.dir);
    server.dirty = true;
}

/// Finished Bot children, ten minutes after they were last at work (at_work) or waiting for their subscription: their clock is off while they are, so
/// they aren't shown fading meanwhile. One written in by its user, or spoken to, is
/// kept.
pub(crate) fn archive_children(server: &mut Server) {
    let now = now();
    let looked: Vec<(String, bool)> = server
        .sessions
        .values()
        .filter(|s| {
            let m = &s.meta;
            !(m.archived
                || m.bot_child_reused
                || m.bot.is_some()
                || m.bot_child_archive_at.is_none() && !m.bot_child_done)
        })
        .map(|s| (s.session_id().to_owned(), at_work(server, s, 0) || waits_on_subscription(server, s, 0)))
        .collect();
    for (sid, working) in looked {
        let dir = server.dir.clone();
        let Some(s) = server.sessions.get_mut(&sid) else {
            continue;
        };
        let due = s.meta.bot_child_archive_at;
        let has_due = s.meta.bot_child_archive_at.is_some();
        if working {
            if has_due {
                s.meta.bot_child_archive_at = Default::default();
                s.meta.bot_child_done = true;
                let _ = s.save(&dir);
                server.dirty = true;
            }
        } else if !has_due {
            s.meta.bot_child_archive_at = Some(now + CHILD_ARCHIVE_S);
            let _ = s.save(&dir);
            server.dirty = true;
        } else if due.is_some_and(|due| due <= now) {
            s.meta.archived = true;
            s.meta.bot_child_archive_at = Default::default();
            s.meta.reports.clear();
            if let Some(proc) = &mut s.process {
                proc.stop(false, false);
            }
            let _ = s.save(&dir);
            server.dirty = true;
        }
    }
}

/// (not under the lock) A Bot's Home.md fetched over the mesh from the host the Bot lives on (bot: {id, host}), or ""
async fn remote_memory(socket: &Path, bot: &BotOf) -> String {
    let (Some(member), bot_id) = (bot.host.clone().flatten(), bot.id.clone()) else {
        return String::new();
    };
    let fetch = async {
        let (mut r, mut w, _) = crate::proxied::reach(socket, &member).await.ok()?;
        let read = wire::BotDocs {
            req: Some(Some(1.into())),
            session: bot_id,
            action: wire::BotDocsAction::Read,
            path: Some(crate::docs::MEMORY.to_owned()),
            ..Default::default()
        };
        baude_wire::write_line(&mut w, &read)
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

/// An id given, if it's one.
fn given_id(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| crate::state::is_id(s))
}

/// (not under the lock) A remote Bot's Home.md fetched before a chat's agent is started for msg, for its child (or
/// its sub-Bot) to be told it: an input or a held message sent, or a chat started with
/// a prompt under a Bot elsewhere (start's prefetched_memory: kept for conn's start, Server.prefetched).
pub(crate) async fn prefetch(host: &crate::server::Host, conn: u64, request: &Request) {
    if let Request::Start(start) = request {
        if start.ephemeral == Some(true) || start.prompt.as_deref().is_none_or(|p| p.trim().is_empty()) {
            return;
        }

        let (bot, socket) = {
            let server = host.lock().unwrap();
            let origin = given_id(&start.fork_from).and_then(|sid| server.sessions.get(sid));
            let spawned_by = given_id(&start.spawned_by);
            let parent = origin.or_else(|| spawned_by.and_then(|sid| server.sessions.get(sid)));
            let bot = start.bot_of.as_ref().and_then(|b| bot_of_sent(b, "")).or_else(|| {
                parent
                    .filter(|_| spawned_by.is_some() || origin.is_some())
                    .and_then(|p| bot_of(&server, p))
            });
            let Some(bot) = bot.filter(|b| b.host.clone().flatten().is_some_and(|h| h != server.id()))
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
    let sid = match request {
        Request::Input(i) => i.session.as_str(),
        Request::HeldOp(h) if h.send == Some(true) => h.session.as_str(),
        _ => return,
    };
    let (bot, socket) = {
        let server = host.lock().unwrap();
        let Some(s) = server.sessions.get(sid) else {
            return;
        };
        if s.process.as_ref().is_some_and(|p| !p.stopping) {
            return;
        }
        let bot = if s.meta.bot.is_some() {
            parent_bot(&server, s)
        } else {
            bot_of(&server, s)
        };
        let Some(bot) = bot.filter(|b| {
            !server.sessions.contains_key(&b.id)
                && b.host.clone().flatten().is_some_and(|h| !h.is_empty() && h != server.id())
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

#[cfg(test)]
mod memory_cut_tests {
    #[test]
    fn cuts_at_a_line_end_within_the_limit() {
        assert_eq!(super::memory_cut("  short  ", 100), ("short".to_owned(), false));
        assert_eq!(super::memory_cut("one\ntwo\nthree", 9), ("one\ntwo".to_owned(), true));
        // (no line end within it: cut at a character's edge, never inside one)
        assert_eq!(super::memory_cut("ééé", 3), ("é".to_owned(), true));
    }
}

#[cfg(test)]
mod folder_names {
    #[test]
    fn a_bots_folder_is_named_after_it() {
        use super::folder_base as base;
        assert_eq!(base("Baude"), "Baude");
        assert_eq!(base("Call / Bot: v2?"), "Call - Bot- v2-");
        assert_eq!(base("  ..  "), "Bot");
        assert_eq!(base(&"x".repeat(100)).chars().count(), 64);
    }
}

