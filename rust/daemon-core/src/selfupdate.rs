//! Kept up to date from git: a look at the checkout
//! fetches and fast-forwards it if it's behind its upstream with nothing of its own (or, following: only its HEAD as
//! something else moves it), then the commit checked out is restarted onto if it isn't the one that started, nothing's
//! changed but what's committed, and it builds. What counts as changed is what baude-daemon builds
//! from (the binary restarted onto: restart_exe). A version that won't build is never restarted onto. Never on by
//! default: an update runs whatever the upstream has.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use crate::access::Level;
use crate::server::{Host, Sender, Server};

const CHECK_S: u64 = 30;
const READY_S: u64 = 2;
/// How long a build of an update may take before it's given up on (its processes stopped) as one that won't build.
const BUILD_S: u64 = 30 * 60;

/// How long an update waits for the work going on this host before it restarts onto it anyway, stopping that work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WaitLimit {
    /// Till nothing's running, however long that is.
    Never,
    After(Duration),
}

/// The limit there is.
const WAIT_LIMIT: WaitLimit = WaitLimit::Never;

/// WAIT_LIMIT, or a test's own (BAUDE_UPDATE_WAIT_S: seconds).
fn wait_limit() -> WaitLimit {
    std::env::var("BAUDE_UPDATE_WAIT_S")
        .ok()
        .and_then(|s| s.parse().ok())
        .map_or(WAIT_LIMIT, |s| WaitLimit::After(Duration::from_secs(s)))
}

impl WaitLimit {
    fn passed(self, waited: Duration) -> bool {
        matches!(self, WaitLimit::After(limit) if waited >= limit)
    }
}

/// Has the updater's own restart waited past the limit? (One only a head asked for waits till it's free.)
pub(crate) fn overdue(server: &Server) -> bool {
    server.setup.update_since.is_some_and(|since| wait_limit().passed(since.elapsed()))
}

static BROKEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static RESTART_EXE: Mutex<Option<PathBuf>> = Mutex::new(None);
static STARTED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// The commit the running code is from: its own checkout's as it started (BAUDE_CHECKOUT's HEAD then, for a copy).
fn started(server: &Server) -> Option<String> {
    STARTED
        .get_or_init(
            || match std::env::var_os("BAUDE_CHECKOUT").filter(|s| !s.is_empty()) {
                Some(root) => git(Path::new(&root), &["rev-parse", "HEAD"], 5),
                None => server.commit.clone(),
            },
        )
        .clone()
}

/// What a restart starts from now on (release.rs: a release put in place).
pub(crate) fn set_restart_exe(exe: PathBuf) {
    *RESTART_EXE.lock().unwrap() = Some(exe);
}

/// The binary a restart starts: the one an update built, else this one.
pub fn restart_exe() -> Option<PathBuf> {
    RESTART_EXE.lock().unwrap().clone()
}

fn log(text: &str) {
    eprintln!("baude-server: {text}");
}

/// The checkout this host's code is from (BAUDE_CHECKOUT, for a copy of it to try updates in; else its own).
pub(crate) fn root(server: &Server) -> PathBuf {
    std::env::var_os("BAUDE_CHECKOUT")
        .filter(|s| !s.is_empty())
        .map_or_else(|| server.checkout.clone(), PathBuf::from)
}

/// git in root: what it printed, stripped, or None if it failed (or took longer than timeout).
pub(crate) fn git(root: &Path, args: &[&str], timeout: u64) -> Option<String> {
    let mut cmd = Command::new(crate::lookupgit::git_exe());
    cmd.arg("-C")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never");
    let (code, out, _) = crate::lookupgit::output(&mut cmd, timeout)?;
    (code == 0).then(|| str::trim(&String::from_utf8_lossy(&out)).to_owned())
}

/// Not turned off for this process (BAUDE_UPDATE=0, off, no, false).
fn allowed() -> bool {
    !matches!(
        std::env::var("BAUDE_UPDATE")
            .unwrap_or_else(|_| "1".into())
            .to_lowercase()
            .as_str(),
        "0" | "off" | "no" | "false"
    )
}

/// Settings → Auto restart on update, as Baude on this machine last saved it.
fn setting_on() -> bool {
    crate::models::settings().auto_update
}

fn host_enabled(asked: bool) -> bool {
    allowed() && (asked || setting_on())
}

fn ahead_of(root: &Path, head: Option<&str>, up: Option<&str>) -> bool {
    matches!((head, up), (Some(h), Some(u)) if !h.is_empty() && !u.is_empty() && u != h)
        && git(
            root,
            &["merge-base", "--is-ancestor", "HEAD", up.unwrap()],
            30,
        )
        .is_some()
}

fn clean(root: &Path) -> bool {
    git(root, &["status", "--porcelain", "--untracked-files=no"], 30).as_deref() == Some("")
}

/// One look (it fetches): (the commit to restart onto, None), or (None, why): "dirty", "diverged" or "broken";
/// (None, None) if there's nothing newer.
pub(crate) fn check(
    started: Option<&str>,
    root: &Path,
    follow: bool,
) -> (Option<String>, Option<&'static str>) {
    if crate::install::follows_site() {
        // (installed from the site: the site's feed, not a checkout; install.rs)
        return crate::release::check();
    }
    if !follow {
        git(root, &["fetch", "--quiet"], 60); // (failing, offline or no credentials: what's here still counts)
    }
    let is_clean = clean(root);
    let mut head = git(root, &["rev-parse", "HEAD"], 30);
    let up = if follow {
        None
    } else {
        git(root, &["rev-parse", "@{upstream}"], 30)
    };
    let ahead = ahead_of(root, head.as_deref(), up.as_deref());
    let Some(h) = head.clone().filter(|h| !h.is_empty()) else {
        return (None, None);
    };
    if !is_clean {
        return (
            None,
            (ahead || Some(h.as_str()) != started).then_some("dirty"),
        );
    }
    if ahead {
        if git(
            root,
            &["merge", "--ff-only", "--quiet", up.as_deref().unwrap()],
            30,
        )
        .is_none()
        {
            return (None, Some("diverged"));
        }
        head = git(root, &["rev-parse", "HEAD"], 30);
        if !clean(root) {
            return (None, Some("dirty"));
        }
    }
    let head = head.unwrap_or_default();
    if Some(head.as_str()) == started {
        return (None, None);
    }
    if BROKEN.lock().unwrap().contains(&head) {
        return (None, Some("broken"));
    }
    if builds(root) {
        return (Some(head), None);
    }
    BROKEN.lock().unwrap().insert(head); // (not tried again: the next commit is)
    (None, Some("broken"))
}

/// baude-daemon built from root (BAUDE_BUILD: a command of its own, run there, for a copy that's tried), the binary
/// built kept as what a restart starts. Whether it built.
fn builds(root: &Path) -> bool {
    let rust = root.join("rust");
    let release = std::env::current_exe()
        .ok()
        .is_some_and(|e| e.components().any(|c| c.as_os_str() == "release"));
    // (the target dir the installed binary's in, install.json's (a checkout's install); else CARGO_TARGET_DIR's, else rust/target)
    let installed = crate::install::installed()
        .and_then(|i| i.exe)
        .and_then(|e| e.parent()?.parent().map(Path::to_path_buf));
    let target = installed
        .or_else(|| std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from))
        .unwrap_or_else(|| rust.join("target"));
    let mut cmd = match std::env::var("BAUDE_BUILD").ok().filter(|b| !b.is_empty()) {
        Some(build) => {
            let mut cmd = Command::new("/bin/sh");
            cmd.arg("-c").arg(build).current_dir(root);
            cmd
        }
        None => {
            let mut cmd = Command::new("cargo");
            cmd.args(["build", "--quiet", "-p", "baude-daemon"])
                .current_dir(&rust)
                .env("CARGO_TARGET_DIR", &target)
                .env("CARGO_BUILD_JOBS", "3")
                .env("CARGO_INCREMENTAL", "0");
            if release {
                cmd.arg("--release");
            }
            if cfg!(feature = "runtime") {
                // (built as this one was: baude-daemon's integrations, which turn daemon-core's runtime on)
                cmd.args(["--features", "integrations"]);
            }
            cmd
        }
    };
    if !built_in(&mut cmd, Duration::from_secs(BUILD_S)) {
        log("update: not restarting onto a version that won't build");
        return false;
    }
    let built = target
        .join(if release { "release" } else { "debug" })
        .join(format!("baude-daemon{}", std::env::consts::EXE_SUFFIX));
    if built.is_file() {
        baude_children::checked(&built);
        *RESTART_EXE.lock().unwrap() = Some(built);
    }
    true
}

/// Whether cmd ran to a clean exit within timeout. Run in a process group of its own, so a build that hangs has every
/// process it started (rustc, the linker, a BAUDE_BUILD script's) stopped with it.
fn built_in(cmd: &mut Command, timeout: Duration) -> bool {
    cmd.stdin(Stdio::null());
    crate::platform::detach_std(cmd);
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                log("update: its build took too long, stopped");
                crate::platform::kill_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// How many commits new has that old hadn't (0 if it can't say).
fn new_commits(root: &Path, old: &str, new: &str) -> u64 {
    git(root, &["rev-list", "--count", &format!("{old}..{new}")], 5)
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// A restart kept (by: "head" or "update"; to: the commit an update's onto), gone through once nothing's running and
/// no head's holding it (the server's tick). The restart as info says it.
pub(crate) fn restart_when_free(
    server: &mut Server,
    by: &'static str,
    to: Option<String>,
) -> Option<wire::RestartState> {
    if !server.restart_requested() {
        server.setup.restart_owners.clear();
        server.setup.restart_to = None;
        server.setup.update_since = None;
    }
    server.setup.restart_owners.insert(by);
    if by == "update" {
        // (since the first: a newer version in its place doesn't start the wait again)
        server.setup.update_since.get_or_insert_with(Instant::now);
    }
    if to.is_some() {
        server.setup.restart_to = to;
    }
    server.request_restart();
    server.info_dirty.set();
    restart_state(server)
}

/// by's restart let go of (its updater's): one a head asked for stays.
pub(crate) fn drop_restart(server: &mut Server, by: &'static str) {
    if !server.restart_requested() || !server.setup.restart_owners.contains(by) {
        return;
    }
    server.setup.restart_owners.remove(by);
    if by == "update" {
        server.setup.update_since = None;
    }
    if server.setup.restart_owners.is_empty() {
        server.setup.restart_to = None;
        server.cancel_restart();
    } else if by == "update" {
        server.setup.restart_to = None;
    }
    server.info_dirty.set();
}

/// info's restart: the restart kept, or None. by: a head's while one's asked for it, else its updater's.
pub(crate) fn restart_state(server: &Server) -> Option<wire::RestartState> {
    if !server.restart_requested() {
        return None;
    }
    let owners = &server.setup.restart_owners;
    let by = if owners.is_empty() || owners.contains("head") {
        wire::RestartStateBy::Head
    } else {
        wire::RestartStateBy::Update
    };
    Some(wire::RestartState {
        by,
        to: server.setup.restart_to.clone(),
        paused: server.restart_paused(),
        blockers: server.restart_blockers(),
    })
}

/// What holds a restart, or one ends, as conn may see it: a chat's, a task's (by its Bot's chat), an agent's and a
/// terminal's name and command are theirs whom the access rules let read them; that there's one is said to anybody
/// reached. Everything said of a restart to a connection goes through this.
pub(crate) fn shown(server: &Server, conn: u64, all: Vec<wire::RestartBlocker>) -> Vec<wire::RestartBlocker> {
    // (a connection gone since is told nothing it might not have seen)
    let Some(connection) = server.connections.get(&conn) else {
        return all.into_iter().map(|b| unnamed(b.kind)).collect();
    };
    let sees = |b: &wire::RestartBlocker| match b.kind {
        wire::RestartBlockerKind::Terminal => server.allowed(conn, Level::HostWrite, None),
        wire::RestartBlockerKind::Chat | wire::RestartBlockerKind::Task => {
            match b.session.as_ref().map(|s| server.sessions.get(s)) {
                Some(Some(session)) => server.allowed(conn, Level::BaudeRead, Some(session)),
                // (a chat gone since: its own rule went with it, so only this machine's heads are told)
                Some(None) => connection.origin.is_none(),
                None => server.allowed(conn, Level::BaudeRead, None),
            }
        }
        wire::RestartBlockerKind::Agent => server.allowed(conn, Level::BaudeRead, None),
    };
    all.into_iter()
        .map(|b| if sees(&b) { b } else { unnamed(b.kind) })
        .collect()
}

fn unnamed(kind: wire::RestartBlockerKind) -> wire::RestartBlocker {
    wire::RestartBlocker { kind, name: String::new(), ..Default::default() }
}

/// A pending restart as conn may see it.
pub(crate) fn restart_shown(server: &Server, conn: u64, state: wire::RestartState) -> wire::RestartState {
    wire::RestartState { blockers: shown(server, conn, state.blockers), ..state }
}

/// The commands an update waits for, as conn may see them: one its rules hide is counted, neither it nor its chat said.
fn waiting_shown(server: &Server, conn: u64, all: Vec<wire::Running>) -> Vec<wire::Running> {
    let here = server.connections.get(&conn).is_some_and(|c| c.origin.is_none());
    waiting_seen(all, |r| {
        here || server.sessions.get(&r.session).is_some_and(|s| server.allowed(conn, Level::BaudeRead, Some(s)))
    })
}

fn waiting_seen(all: Vec<wire::Running>, sees: impl Fn(&wire::Running) -> bool) -> Vec<wire::Running> {
    all.into_iter()
        .map(|r| if sees(&r) { r } else { wire::Running { session: String::new(), what: None } })
        .collect()
}

/// The host's Info as conn may see it: what its update and its restart wait for, the rest is the same to everyone (and
/// the same Info, uncopied, where nothing's left out).
pub(crate) fn info_shown(server: &Server, conn: u64, info: &std::sync::Arc<wire::Info>) -> std::sync::Arc<wire::Info> {
    // (somebody with no level here: which host it is and how it's spoken to; and one a chat's shared with, who's who)
    if !server.allowed(conn, Level::BaudeRead, None) {
        let people = info.mesh.as_ref().filter(|_| server.sees_people(conn));
        return std::sync::Arc::new(wire::Info {
            id: info.id.clone(),
            name: info.name.clone(),
            host: info.host.clone(),
            operator: info.operator.clone(),
            version: info.version.clone(),
            traces: info.traces,
            lists_changes: info.lists_changes,
            takes_once: info.takes_once,
            mesh: people.map(|m| wire::MeshView { operators: m.operators.clone(), ..Default::default() }),
            ..Default::default()
        });
    }
    let restart = info.restart.clone().map(|r| r.map(|state| restart_shown(server, conn, state)));
    let update = info.update.clone().map(|u| {
        u.map(|u| wire::Update { waiting: u.waiting.map(|w| waiting_shown(server, conn, w)), ..u })
    });
    if restart == info.restart && update == info.update {
        return info.clone();
    }
    std::sync::Arc::new(wire::Info { restart, update, ..wire::Info::clone(info) })
}

/// restart_status: where the restart stands, and what one forced would stop, as conn may see it.
pub(crate) fn restart_status(server: &Server, conn: u64, req: crate::server::Req) -> wire::RestartStatusReply {
    let cuts = server
        .sessions
        .values()
        .filter(|s| s.process.is_some() && (s.busy || !s.asks.is_empty()))
        .count();
    wire::RestartStatusReply {
        req,
        commit: server.commit.clone(),
        to: server.restart_requested().then(|| server.setup.restart_to.clone()).flatten(),
        pending: server.restart_requested(),
        paused: server.restart_paused(),
        blockers: shown(server, conn, server.restart_blockers()),
        left: shown(server, conn, crate::terminal::left(server)),
        cuts: (cuts as i64).into(),
        may_restart: server.allowed(conn, Level::HostWrite, None),
        ..Default::default()
    }
}

/// update: the checkout brought up to date, and restarted onto once nothing blocks it; the apps on this machine told
/// to, once they're idle. On a thread: it fetches (and builds).
pub(crate) fn update(host: &Host, server: &Server, conn: u64, tx: Sender, req: crate::server::Req) {
    let (started, root) = (started(server), root(server));
    let weak = std::sync::Arc::downgrade(host);
    tokio::task::spawn_blocking(move || {
        let (commit, why) = check(started.as_deref(), &root, false);
        let Some(commit) = commit else {
            let key = why.map_or("mesh_versions.update_none".to_owned(), |w| {
                format!("mesh_versions.update_{w}")
            });
            crate::server::send_on(
                &tx,
                wire::Error { req, error: crate::wording::say(&key, &[]), plain: Some(true), ..Default::default() },
            );
            return;
        };
        log(&format!(
            "update: {}, asked by a head",
            &commit[..12.min(commit.len())]
        ));
        let Some(host) = weak.upgrade() else { return };
        let mut server = host.lock().unwrap();
        let state = restart_when_free(&mut server, "head", Some(commit.clone()));
        let heads: Vec<u64> = server
            .connections
            .iter()
            .filter(|(_, c)| c.origin.is_none() && c.subscribed)
            .map(|(id, _)| *id)
            .collect();
        for c in heads {
            server.send(c, wire::AppsUpdate { to: commit.clone(), ..Default::default() });
        }
        let state = state.map(|s| restart_shown(&server, conn, s));
        crate::server::send_on(&tx, wire::Updating { req, to: commit, restart: Some(state), ..Default::default() });
    });
}

/// The host kept up to date (once it's asked for: --auto-update, or Baude's setting): every CHECK_S a look at its
/// checkout (installed from the site: a look at the site's feed as it starts, then every 5 minutes, an update waiting or not;
/// release.rs), and a new commit that builds restarted onto once nothing blocks it; info's update says what it waits
/// for.
pub(crate) fn updater(host: &Host, asked: bool, follow: bool) {
    started(&host.lock().unwrap());
    let weak = std::sync::Arc::downgrade(host);
    tokio::spawn(async move {
        let (mut ready, mut waited, mut looked): (
            Option<String>,
            Option<Vec<wire::Running>>,
            Option<Instant>,
        ) = (None, None, None);
        let mut first = true;
        loop {
            // (following the site: a look as it starts, once it's served long enough to be kept (release.rs's
            // CONFIRM_S), then every 5 minutes)
            let site = crate::install::follows_site();
            let wait = match (ready.is_some(), site, first) {
                (true, _, _) => READY_S,
                (false, true, true) => crate::release::look_s().min(crate::release::CONFIRM_S + 5),
                (false, true, false) => crate::release::look_s(),
                (false, false, _) => CHECK_S,
            };
            first = false;
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let Some(host) = weak.upgrade() else { return };
            let (started, root) = {
                let server = host.lock().unwrap();
                if server.stopped.is_set() {
                    return;
                }
                (started(&server), root(&server))
            };
            if !host_enabled(asked) {
                let mut server = host.lock().unwrap();
                if let Some(r) = &ready {
                    log(&format!(
                        "update to {} not waited for: updates turned off",
                        &r[..12.min(r.len())]
                    ));
                    drop_restart(&mut server, "update");
                }
                ready = None;
                waited = None;
                set_update(&mut server, None);
                continue;
            }
            if let Some(r) = ready.clone()
                && !crate::install::follows_site()
                && looked.is_some_and(|l| l.elapsed().as_secs() >= CHECK_S)
            {
                let root_c = root.clone();
                let head = tokio::task::spawn_blocking(move || git(&root_c, &["rev-parse", "HEAD"], 5))
                    .await
                    .ok()
                    .flatten();
                if head.as_deref() != Some(r.as_str()) {
                    ready = None; // (moved on since: looked at again)
                    waited = None;
                    let mut server = host.lock().unwrap();
                    drop_restart(&mut server, "update");
                    set_update(&mut server, None);
                }
            }
            // (following the site, looked at again as the restart waits: a newer version takes this one's place)
            // (after downloads that failed, less often: they'd start over)
            let resting = site && crate::release::resting();
            let again = site && looked.is_some_and(|l| l.elapsed().as_secs() >= crate::release::look_s());
            if !resting && (ready.is_none() || again) {
                let (started_c, root_c) = (started.clone(), root.clone());
                let found = tokio::task::spawn_blocking(move || check(started_c.as_deref(), &root_c, follow).0)
                    .await
                    .ok()
                    .flatten();
                looked = Some(Instant::now());
                if !host_enabled(asked) {
                    // (turned off as it looked: the restart let go of now, the rest at the next turn of the loop)
                    drop_restart(&mut host.lock().unwrap(), "update");
                    continue;
                }
                if let Some(r) = found.filter(|r| ready.as_ref() != Some(r)) {
                    let (started_c, root_c, r_c) = (started.clone(), root.clone(), r.clone());
                    let n = tokio::task::spawn_blocking(move || {
                        started_c.as_deref().map_or(0, |s| new_commits(&root_c, s, &r_c))
                    })
                    .await
                    .unwrap_or(0);
                    log(&format!(
                        "update: {}, {n} commit{} after {}{}",
                        &r[..12.min(r.len())],
                        if n != 1 { "s" } else { "" },
                        started.as_deref().map_or("?", |s| &s[..12.min(s.len())]),
                        ready.as_ref().map_or(String::new(), |was| format!(
                            ", in place of {}, which was still waiting",
                            &was[..12.min(was.len())]
                        ))
                    ));
                    restart_when_free(&mut host.lock().unwrap(), "update", Some(r.clone()));
                    ready = Some(r);
                }
            }
            let Some(r) = ready.clone() else { continue };
            let mut server = host.lock().unwrap();
            let waiting = running(&server);
            if Some(&waiting) != waited.as_ref() {
                waited = Some(waiting.clone());
            }
            // (a head's Update may have put a newer one in its place since)
            let r = server.setup.restart_to.clone().unwrap_or(r);
            set_update(
                &mut server,
                Some(wire::Update {
                    to: Some(r),
                    waiting: Some(waiting),
                }),
            );
        }
    });
}

/// Every command its sessions' agents are running: [{session, what}].
fn running(server: &Server) -> Vec<wire::Running> {
    server
        .sessions
        .values()
        .flat_map(|s| {
            let sid = s.session_id().to_owned();
            s.running_commands().into_iter().map(move |c| wire::Running {
                session: sid.clone(),
                what: c.what,
            })
        })
        .collect()
}

fn set_update(server: &mut Server, update: Option<wire::Update>) {
    if server.setup.update != update {
        server.setup.update = update;
        server.info_dirty.set();
    }
}

/// info's update: None, or {to, waiting}.
pub(crate) fn update_state(server: &Server) -> Option<wire::Update> {
    server.setup.update.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_an_update_waits_for_is_counted_not_told_where_its_chat_is_hidden() {
        let run = |session: &str, what: &str| wire::Running { session: session.into(), what: Some(what.into()) };
        let shown = waiting_seen(vec![run("open", "make"), run("hidden", "deploy secret")], |r| r.session == "open");
        assert_eq!(shown, [run("open", "make"), wire::Running { session: String::new(), what: None }]);
    }

    #[test]
    fn an_update_waits_for_work_without_a_limit() {
        assert_eq!(WAIT_LIMIT, WaitLimit::Never);
        assert!(!WaitLimit::Never.passed(Duration::from_secs(30 * 24 * 60 * 60)));
        let hour = WaitLimit::After(Duration::from_secs(60 * 60));
        assert!(!hour.passed(Duration::from_secs(59 * 60)) && hour.passed(Duration::from_secs(60 * 60)));
    }
}
