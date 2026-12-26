//! What one of this machine's own apps asks for that the lock over the host's state isn't needed for: answered from
//! what's published (ownwatch::Fixed) and from disk, before the host takes the request (BaudeInternal#618). Every
//! access rule lets such an app read; a member's requests, a chat's own tools' and a task's are the host's to check and
//! answer, with the same functions.

use baude_wire::Request;

use crate::{outbox::Answerer, server::Host};

/// Answered, or its answer being made? If not, it's the host's: it changes something the lock's over, or needs what
/// isn't published.
pub(crate) fn answered(host: &Host, to: &Answerer, conn: u64, request: &Request) -> bool {
    let fixed = &host.fixed;
    // (the host going: it takes nothing more, and a transcript's still read)
    let reads = matches!(request, Request::Transcript(_) | Request::ChatSize(_) | Request::Subagents(_));
    if fixed.stopped.is_set() && !reads {
        return false;
    }
    let req = || Some(request.req().cloned());
    match request {
        _ if crate::terminal::takes(request) => {
            if let Some(bad) = crate::terminal::take(&fixed.terminals, &fixed.stopped, to, conn, request) {
                let _ = to.send(crate::server::failed(req(), bad));
            }
        }
        _ if crate::hostops::off_lock(request) => crate::hostops::answer(host, to.clone(), false, request.clone(), req()),
        Request::Deps(_) => crate::hostsetup::deps(to.clone(), req()),
        Request::Themes(_) | Request::ThemeFile(_) | Request::ThemeSave(_) | Request::ThemeRemove(_) => {
            crate::themes::answer(to.clone(), request.clone())
        }
        Request::Catalogue(asked) => {
            let cwds = fixed.chats.all().iter().map(|chat| chat.cwd.clone()).collect();
            crate::hostsetup::catalogue(to.clone(), asked.clone(), cwds, (true, true));
        }
        Request::Deciders(asked) => crate::deciders::op(host, to.clone(), asked),
        Request::Decide(asked) => crate::deciders::decide(host, to.clone(), asked),
        Request::Fixes(asked) => crate::fixes::fixes(to.clone(), asked, &fixed.checkout),
        Request::Feedback(asked) => crate::fixes::feedback(to.clone(), asked, &fixed.checkout, &fixed.dir, &fixed.name),
        Request::Multiplex(asked) => {
            if let Some(bad) = crate::server::multiplex(to.clone(), &fixed.checkout, asked) {
                let _ = to.send(bad);
            }
        }
        Request::ReadFile(asked) => {
            let chats = fixed.chats.all().to_vec();
            made(to, crate::sessions::file_read(chats, fixed.dir.clone(), false, asked.clone()));
        }
        Request::Emission(_) | Request::BrowserOpen(_) | Request::EmissionWatch(_) | Request::EmissionWatchSay(_) => {
            if let Some(answer) = crate::emission::take(host, to, conn, request, true) {
                let _ = to.send(answer);
            }
        }
        Request::EmissionAnswer(asked) => fixed.phones.answer(conn, asked),
        Request::Inbox(_) => crate::inbox::list(fixed.asks.clone(), to.clone(), req()),
        Request::InboxPictureGet(asked) => return crate::inbox::picture_read(&fixed.asks, &fixed.dir, to, asked, req()),
        Request::Memory(_) | Request::BotDocs(_) | Request::Bookmarks(_) if !crate::docs::writes(request) => {
            return docs(host, to, request);
        }
        Request::Tasks(_) | Request::TaskGet(_) | Request::TaskRunGet(_) if crate::tasks::reads(request) => {
            return tasks(host, to, request);
        }
        _ => {
            let Some(chat) = chat(host, request) else { return false };
            let Some(answer) = crate::chats::transcript_op(&chat, &fixed.dir, request) else { return false };
            made(to, answer);
        }
    }
    true
}

/// A page of a Bot's docs, or of the Shared ones.
fn docs(host: &Host, to: &Answerer, request: &Request) -> bool {
    let fixed = &host.fixed;
    let (dir, request) = (fixed.dir.clone(), request.clone());
    if request.session() == Some(crate::shared::SESSION) {
        if matches!(request, Request::Bookmarks(_)) {
            return false;
        }
        let (shared, me) = (fixed.shared.clone(), fixed.id.clone());
        crate::sessions::docs_answered(host, to.clone(), move || shared.answer(&dir, &me, &request), |_, _| {});
        return true;
    }
    let Some(chat) = chat(host, &request) else { return false };
    let deleting = fixed.deleting.clone();
    let work = move || {
        // (its turn come after the chat's begun to go: its folder isn't to be made again)
        if deleting.has(&chat.id) {
            let why = format!("session {} is being deleted", chat.id);
            return crate::server::failed(Some(request.req().cloned()), why).into();
        }
        crate::sessions::docs_reply(&dir, &chat, &request)
    };
    crate::sessions::docs_answered(host, to.clone(), work, |_, _| {});
    true
}

/// A Bot's tasks, one of them, or a run with its log. The host answers till it's opened them where the Bot's folder is.
fn tasks(host: &Host, to: &Answerer, request: &Request) -> bool {
    let Some(chat) = chat(host, request).filter(|chat| chat.bot.is_some() && chat.routines.is_empty()) else {
        return false;
    };
    let folder = crate::state::bot_dir(&host.fixed.dir, &chat).join("tasks");
    let Some(mut seen) = host.fixed.tasks.get(&chat.id).filter(|seen| seen.folder == folder) else { return false };
    let (request, tasks, deleting) = (request.clone(), host.fixed.tasks.clone(), host.fixed.deleting.clone());
    made(to, move || {
        let mut again = 3;
        loop {
            let answer = seen.answer(&chat.id, chat.bot_name(), &request).expect("one of those that only read");
            if deleting.has(&chat.id) {
                let why = format!("session {} is being deleted", chat.id);
                return crate::server::failed(Some(request.req().cloned()), why).into();
            }
            // (read again if they changed meanwhile: its script or its log may have gone as it was read)
            match tasks.get(&chat.id) {
                Some(now) if again > 0 && !std::sync::Arc::ptr_eq(&now, &seen) => (seen, again) = (now, again - 1),
                _ => return answer,
            }
        }
    });
    true
}

/// The chat a request's of, to be read as it's published: not one listed only, or being deleted (the host's to answer).
fn chat(host: &Host, request: &Request) -> Option<std::sync::Arc<crate::meta::SessionMeta>> {
    let chat = host.fixed.chats.get(request.session()?)?;
    (!chat.listed_only && !host.fixed.deleting.has(&chat.id)).then_some(chat)
}

/// An answer that reads files, made on a blocking thread.
fn made(to: &Answerer, answer: impl FnOnce() -> baude_wire::Outgoing + Send + 'static) {
    let to = to.clone();
    tokio::task::spawn_blocking(move || {
        let _ = to.send(answer());
    });
}
