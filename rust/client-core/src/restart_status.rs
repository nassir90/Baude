//! Where a host's restart stands (the wire's restart_status): the version waiting, and what holds its restart or would
//! be stopped by one forced. The one source for the restart dialog and for ☰ → Mesh, of this machine's host and every
//! other: asked of each host itself (look), kept on its Remote (HostState::restart), read from there.

use baude_wire::types::{
    ErrorCode, Restart, RestartBlocker, RestartBlockerKind, RestartDo, RestartOp, RestartPending, RestartStatus, RestartStatusOp,
    RestartStatusReply,
};

use crate::{connection::Client, copy::say, host_ask, network::Network, state::{AppState, HostItem}};

/// The wire's "unsupported operation" code: an older host's answer to restart.
pub const UNSUPPORTED: ErrorCode = ErrorCode::UnsupportedOperation;

/// A pending restart, said: how many things it waits for, or that it's paused.
pub fn waits(paused: bool, n: usize) -> String {
    if paused { say("hosts.restart_paused", &[]) } else { say("hosts.restart_waiting", &[("n", n.into())]) }
}

/// What a host said, as last asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Known {
    Told(RestartStatusReply),
    /// Its code is older than the question: whether anything's waiting or running there isn't known.
    Older,
    /// It didn't answer, and why.
    Unanswered(String),
}

/// A host's answer, of the connection it came by (one gone since says nothing of the host now), and whether it's
/// being asked again.
#[derive(Debug, Default)]
pub struct Asked {
    pub(crate) known: Option<(u64, Known)>,
    pub(crate) asking: bool,
    /// How many of this app's views show what its restart waits for (Shown), which pauses it.
    pub(crate) shown: usize,
    /// The connection the pause was asked on: it goes with that.
    pub(crate) paused_on: Option<u64>,
}

/// What a host's restart waits for is shown (its dialog, or a chat of its See Thread being looked at): the restart's
/// paused till this is dropped (BaudeInternal#253). Only one that's pending is: none is asked for by it, or by its end.
pub struct Shown {
    network: Network,
    key: String,
    /// The host's slot: its key may change while it's shown.
    slot: Option<u64>,
}

impl Shown {
    pub fn new(network: &Network, key: &str) -> Self {
        let slot = network.read(|app| app.hosts.remotes.get(key).map(|r| r.slot));
        if let Some(slot) = slot {
            network.restart_shown(slot, true);
        }
        Self { network: network.clone(), key: key.to_owned(), slot }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// Whether this app's pause of it holds a restart, as the host last said: one not reached now, or not asked since
    /// it's back, may still have it pending (look pauses it again).
    pub fn pausing(&self) -> bool {
        self.network.read(|app| {
            let paused = app.hosts.remotes.get(&self.key).is_some_and(|r| r.restart.paused_on.is_some());
            paused
                && match known(app, &self.key) {
                    None | Some(Known::Unanswered(_)) => true,
                    Some(_) => pending(app, &self.key),
                }
        })
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Some(slot) = self.slot {
            self.network.restart_shown(slot, false);
        }
    }
}

/// Whether a restart is pending on the host at key, as it last answered.
pub(crate) fn pending(app: &AppState, key: &str) -> bool {
    status(app, key).is_some_and(|s| s.pending)
}

/// Whether the restart of the host at key is to be paused now: shown, pending, this app's to change, and not paused
/// by it on the connection there is (one made since the pause was asked needs it asked again, as does a restart let go
/// of or withdrawn since).
pub(crate) fn to_pause(app: &AppState, key: &str) -> bool {
    let Some(remote) = app.hosts.remotes.get(key).filter(|r| r.alive()) else { return false };
    remote.restart.shown > 0
        && status(app, key).is_some_and(|s| {
            s.pending && s.may_restart && (!s.paused || remote.restart.paused_on != Some(remote.connection))
        })
}

/// A pending restart paused, or this app's pause of it let go of.
async fn pause(client: Client, on: bool) -> bool {
    let msg = if on { pause_msg() } else { Restart { r#do: RestartDo::Free, ..pause_msg() } };
    matches!(host_ask::call_or_error::<Restart, RestartPending>(Some(client), &msg).await, Ok(Ok(_)))
}

pub fn pause_msg() -> Restart {
    Restart { op: RestartOp::Value, req: None, trace: None, r#do: RestartDo::Pause }
}

/// This app's pause let go of, by the connection it was asked on. (The wire's "free" asks for a restart where none is
/// pending: only said where the host says one still is; older: whether one was by its info, of one too old to ask.)
pub(crate) async fn let_go(client: Client, older: bool) {
    if match ask(client.clone()).await {
        Known::Told(status) => status.pending,
        Known::Older => older,
        Known::Unanswered(_) => false,
    } {
        pause(client, false).await;
    }
}

async fn ask(client: Client) -> Known {
    let msg = RestartStatus { op: RestartStatusOp::Value, req: None, trace: None };
    match host_ask::call_or_error::<RestartStatus, RestartStatusReply>(Some(client), &msg).await {
        Ok(Ok(status)) => Known::Told(status),
        Ok(Err(error)) if error.code == Some(UNSUPPORTED) => Known::Older,
        Ok(Err(error)) => Known::Unanswered(error.error),
        Err(why) => Known::Unanswered(why),
    }
}

/// The host at key asked where its restart stands, unless it's being asked already; a pending one paused where what it
/// waits for is shown (Shown).
pub async fn look(network: &Network, key: &str) {
    let Some((slot, connection, client)) = network.restart_asking(key) else { return };
    let known = ask(client.clone()).await;
    network.restart_known(slot, connection, known);
    if network.restart_pausing(slot, connection) {
        let paused = pause(client.clone(), true).await;
        if network.restart_paused(slot, connection, paused) {
            // (closed while it was being asked)
            let_go(client.clone(), network.read(|app| pending(app, key))).await;
        }
        let known = ask(client).await;
        network.restart_known(slot, connection, known);
    }
}

/// The hosts to look at for ☰ → Mesh: each reached that's a host process (a phone has none).
pub fn askable(app: &AppState) -> Vec<String> {
    app.hosts.remotes.values().filter(|r| r.alive() && !r.phone()).map(|r| r.key.clone()).collect()
}

/// What the host at key last said on the connection there's now, or None: not asked yet, or not reached.
pub fn known<'a>(app: &'a AppState, key: &str) -> Option<&'a Known> {
    let remote = app.hosts.remotes.get(key).filter(|r| r.alive())?;
    remote.restart.known.as_ref().filter(|(connection, _)| *connection == remote.connection).map(|(_, known)| known)
}

/// What the host at key said, as status; one on code older than the question by what its info says of a restart
/// waiting there, if it does.
fn status(app: &AppState, key: &str) -> Option<RestartStatusReply> {
    match known(app, key)? {
        Known::Told(status) => Some(status.clone()),
        Known::Older => {
            let info = app.hosts.remotes.get(key)?.info.as_ref()?;
            let restart = info.restart.clone().flatten()?;
            Some(RestartStatusReply {
                to: restart.to,
                pending: true,
                paused: restart.paused,
                blockers: restart.blockers,
                // (whether it lets this one is its own to say, as it's asked)
                may_restart: true,
                ..Default::default()
            })
        }
        Known::Unanswered(_) => None,
    }
}

/// The Bot whose picture a row has: the chat itself, or the Bot its subchat works for.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockerBot {
    pub chat: HostItem,
    pub name: String,
    /// Its picture's stamp, if it has one.
    pub picture: Option<String>,
}

/// A row of the restart dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocker {
    pub title: String,
    /// Its tooltip: its name, then what it runs.
    pub tip: String,
    pub icon: &'static str,
    /// A task's run waiting for input: drawn in the warning colour.
    pub waiting: bool,
    /// See Thread's target: the chat.
    pub session: Option<String>,
    /// The host that chat is on, by its id, where it's another's (an agent run's).
    pub host: Option<String>,
    /// A Bot's (the chat's own, or the Bot its subchat works for): drawn as its picture.
    pub bot: Option<BlockerBot>,
}

/// The restart dialog's rows: what holds a restart, as the host says it. bot: the Bot a chat is or works for, by the
/// chat's id.
pub fn blockers(
    blockers: &[RestartBlocker],
    bot: impl Fn(&str) -> Option<BlockerBot>,
) -> Vec<Blocker> {
    blockers
        .iter()
        .map(|b| {
            let bot = b.session.as_deref().and_then(&bot);
            let title = bot
                .as_ref()
                // (a subchat has its own name beside its Bot's picture)
                .filter(|bot| b.kind == RestartBlockerKind::Chat && b.session.as_ref() == Some(&bot.chat.id))
                .map(|bot| bot.name.clone())
                .into_iter()
                .chain([b.name.clone()])
                .chain(b.what.clone())
                .find(|t| !t.is_empty())
                .unwrap_or_else(|| say("hosts.restart_hidden", &[]));
            let tip = match b.what.as_deref().filter(|what| *what != title && !what.is_empty()) {
                Some(what) => format!("{title}\n{what}"),
                None => title.clone(),
            };
            let waiting = b.waiting == Some(true);
            Blocker {
                title,
                tip,
                icon: if waiting {
                    "baude-waiting-symbolic"
                } else {
                    match b.kind {
                        RestartBlockerKind::Task => "media-playback-start-symbolic",
                        RestartBlockerKind::Agent => "emblem-system-symbolic",
                        RestartBlockerKind::Terminal => "input-keyboard-symbolic",
                        RestartBlockerKind::Chat => "utilities-terminal-symbolic",
                    }
                },
                waiting,
                session: b.session.clone(),
                host: b.host.clone(),
                bot,
            }
        })
        .collect()
}

/// These as rows: a Bot's by its name and picture; an agent run's by the host its chat is on (none known: no chat to
/// see).
fn rows(app: &AppState, key: &str, these: &[RestartBlocker]) -> Vec<Blocker> {
    let mut rows = blockers(these, |id| {
        let chat = app.hosts.remotes.get(key)?.chats.iter().find(|c| c.id == id)?;
        let of = app.hosts.bot_behind(&HostItem { host: key.to_owned(), id: id.to_owned() }, chat)?;
        let bot = app.hosts.remotes.get(&of.host)?.chats.iter().find(|c| c.id == of.id)?.bot.as_ref()?.as_ref()?;
        Some(BlockerBot {
            chat: of,
            name: bot.name.clone(),
            picture: bot.picture.as_ref().and_then(Option::as_ref).map(ToString::to_string),
        })
    });
    for row in &mut rows {
        if let Some(id) = row.host.take() {
            row.host = app.hosts.remotes.values().find(|r| r.id() == Some(&id)).map(|r| r.key.clone());
            if row.host.is_none() {
                row.session = None;
            }
        }
    }
    rows
}

/// How many of what holds a restart ☰ → Mesh names.
const NAMED: usize = 3;

/// ☰ → Mesh's lines under a host, dim: its update waiting and for what, by name; or that it can't say.
pub fn mesh_lines(app: &AppState, key: &str, host: &str) -> Vec<String> {
    let status = match (known(app, key), status(app, key)) {
        (None, _) => return vec![],
        (_, Some(status)) => status,
        (Some(Known::Unanswered(why)), None) => {
            return vec![say("hosts.restart_unanswered", &[("host", host.into()), ("why", why.as_str().into())])];
        }
        (Some(_), None) => return vec![say("hosts.restart_older", &[("host", host.into())])],
    };
    let Some(line) = waiting_line(&status) else { return vec![] };
    let names: Vec<String> = rows(app, key, &status.blockers).into_iter().map(|r| r.title).collect();
    let mut lines = vec![line];
    if !names.is_empty() {
        let named = names[..names.len().min(NAMED)].join(", ");
        lines.push(match names.len().saturating_sub(NAMED) {
            0 => named,
            more => say("mesh_versions.holding_more", &[("names", named.into()), ("n", more.into())]),
        });
    }
    lines
}

/// What a host's pending restart is onto, and what it waits for; None with none pending.
fn waiting_line(status: &RestartStatusReply) -> Option<String> {
    if !status.pending {
        return None;
    }
    let n = status.blockers.len();
    let Some(to) = status.to.as_deref() else {
        // (one only a head asked for: onto the code it runs)
        return Some(waits(status.paused, n));
    };
    // (a commit, short as the rows have it; one without a name says its version code)
    let commit = to.chars().all(|c| c.is_ascii_hexdigit());
    let version: String = to.chars().take(if commit { 7 } else { usize::MAX }).collect();
    let key = match (status.paused, n) {
        (true, _) => "mesh_versions.update_held",
        (false, 0) => "mesh_versions.update_ready",
        (false, _) => "mesh_versions.update_waiting",
    };
    Some(say(key, &[("version", version.into()), ("n", n.into())]))
}

/// The restart dialog's: its lines under the heading, its rows, and what can be done.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dialog {
    pub heading: String,
    /// What waits, and what a restart forced would stop, said before it's pressed.
    pub lines: Vec<String>,
    /// None: what's running isn't known (it's being asked, didn't answer, or can't say).
    pub rows: Option<Vec<Blocker>>,
    /// Restart and Force Restart are offered.
    pub can: bool,
}

pub fn dialog(app: &AppState, key: &str) -> Dialog {
    let remote = app.hosts.remotes.get(key);
    let host = remote.and_then(|r| r.label()).unwrap_or(key).to_owned();
    let on_host = |k: &str| say(k, &[("host", host.as_str().into())]);
    let heading = on_host("hosts.restart_heading");
    if !remote.is_some_and(|r| r.alive()) {
        return Dialog { heading, lines: vec![on_host("hosts.down")], rows: None, can: false };
    }
    match known(app, key) {
        None => Dialog { heading, lines: vec![on_host("hosts.restart_asking")], rows: None, can: false },
        Some(Known::Unanswered(why)) => Dialog {
            heading,
            lines: vec![say("hosts.restart_unanswered", &[("host", host.as_str().into()), ("why", why.as_str().into())])],
            rows: None,
            can: false,
        },
        Some(known) => {
            let older = *known == Known::Older;
            let Some(status) = status(app, key) else {
                // (it takes a restart as it always has: whether it lets this one is its own to say)
                return Dialog { heading, lines: vec![on_host("hosts.restart_older")], rows: None, can: true };
            };
            let mut lines: Vec<String> = waiting_line(&status).into_iter().collect();
            if status.may_restart {
                if !status.blockers.is_empty() {
                    lines.push(say("hosts.force_stops", &[]));
                }
                if !status.left.is_empty() {
                    lines.push(say("hosts.restart_left", &[("n", status.left.len().into())]));
                }
                if let Some(cuts) = status.cuts.as_i64().filter(|n| *n > 0) {
                    lines.push(say("hosts.force_cuts", &[("n", cuts.into())]));
                }
                if older {
                    lines.push(on_host("hosts.restart_older_lists"));
                }
            } else {
                lines.push(on_host("hosts.restart_refused"));
            }
            let listed = [status.blockers, status.left].concat();
            Dialog { heading, lines, rows: Some(rows(app, key, &listed)), can: status.may_restart }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "ssh:studio";

    /// An app reaching one host, which said this.
    fn app(known: Option<Known>) -> AppState {
        let mut app = AppState::default();
        let key = app.hosts.add(crate::hosts::ssh_where("studio").unwrap(), true);
        assert_eq!(key, HOST);
        let remote = app.hosts.remotes.get_mut(&key).unwrap();
        remote.alias = Some("Studio".into());
        remote.link = crate::state::LinkState::Connected;
        remote.connection = 4;
        remote.chats = serde_json::from_str(r#"[{"id": "b", "title": "its first message", "bot": {"name": "Juniper"}}]"#).unwrap();
        remote.restart.known = known.map(|k| (4, k));
        app
    }

    fn told(text: &str) -> Option<Known> {
        Some(Known::Told(serde_json::from_str(text).unwrap()))
    }

    const WAITING: &str = r#"{"op": "restart_status", "commit": "0a1b2c3d4", "to": "7d71fac59", "pending": true,
        "paused": false, "left": [], "cuts": 2, "may_restart": true, "blockers": [
        {"kind": "chat", "session": "b", "name": "its first message", "what": "cargo build"},
        {"kind": "terminal", "terminal": "t", "name": "Release build", "what": "make"},
        {"kind": "task", "session": "b", "name": "Nightly"}, {"kind": "chat", "name": ""}]}"#;

    #[test]
    fn mesh_and_the_dialog_say_the_same_of_a_host_waiting() {
        let app = app(told(WAITING));
        let line = "7d71fac is ready: it starts once 4 things running there are done";
        assert_eq!(mesh_lines(&app, HOST, "Studio"), [line, "Juniper, Release build, Nightly and 1 more"]);
        let d = dialog(&app, HOST);
        assert_eq!(d.heading, "Restart Studio");
        assert_eq!(
            d.lines,
            [line, "Force Restart stops what's listed now", "2 chats are at work: Force Restart cuts their turns short"]
        );
        let titles: Vec<String> = d.rows.unwrap().into_iter().map(|r| r.title).collect();
        assert_eq!(titles, ["Juniper", "Release build", "Nightly", "Something you don't have access to see"]);
        assert!(d.can);
    }

    #[test]
    fn a_subchat_has_its_own_name_and_its_bots_picture() {
        let mut app = app(told(&WAITING.replacen(r#""session": "b""#, r#""session": "kid""#, 1)));
        let remote = app.hosts.remotes.get_mut(HOST).unwrap();
        remote.chats = serde_json::from_str(
            r#"[{"id": "b", "bot": {"name": "Juniper", "picture": 12.5}}, {"id": "kid", "bot_of": {"id": "b"}}]"#,
        ).unwrap();
        let rows = dialog(&app, HOST).rows.unwrap();
        let juniper = BlockerBot {
            chat: HostItem { host: HOST.into(), id: "b".into() },
            name: "Juniper".into(),
            picture: Some("12.5".into()),
        };
        assert_eq!((rows[0].title.as_str(), &rows[0].bot), ("its first message", &Some(juniper.clone())));
        assert_eq!((rows[2].title.as_str(), &rows[2].bot), ("Nightly", &Some(juniper)));
        assert_eq!(rows[1].bot, None);
    }

    #[test]
    fn a_version_without_a_commit_is_said_whole() {
        let app = app(told(&WAITING.replace("7d71fac59", "version code 12")));
        assert_eq!(mesh_lines(&app, HOST, "Studio")[0], "version code 12 is ready: it starts once 4 things running there are done");
    }

    #[test]
    fn terminals_nobody_has_open_are_listed_as_ended_too() {
        let quiet = r#"{"op": "restart_status", "commit": "0a", "to": null, "pending": false, "paused": false,
            "blockers": [], "left": [{"kind": "terminal", "name": "Index rebuild"}], "cuts": 0, "may_restart": true}"#;
        let app = app(told(quiet));
        let d = dialog(&app, HOST);
        assert_eq!(d.lines, ["1 terminal nobody has open is listed too: any restart ends it"]);
        assert_eq!(d.rows.unwrap()[0].title, "Index rebuild");
        assert!(mesh_lines(&app, HOST, "Studio").is_empty(), "it holds nothing up");
    }

    #[test]
    fn an_older_host_that_says_a_restart_waits_is_believed() {
        let mut app = app(Some(Known::Older));
        let info = r#"{"id": "s", "name": "studio", "restart": {"by": "update", "to": "7d71fac59", "paused": false,
            "blockers": [{"kind": "terminal", "name": "Release build"}]}}"#;
        app.hosts.remotes.get_mut(HOST).unwrap().info = Some(serde_json::from_str(info).unwrap());
        let line = "7d71fac is ready: it starts once 1 thing running there is done";
        assert_eq!(mesh_lines(&app, HOST, "Studio"), [line, "Release build"]);
        let d = dialog(&app, HOST);
        assert!(d.can && d.rows.unwrap().len() == 1);
        assert!(d.lines.last().unwrap().starts_with("Studio runs an older version: it lists"), "{:?}", d.lines);
    }

    #[test]
    fn an_agents_chat_is_seen_on_the_host_its_on() {
        let agent = WAITING.replace(r#"{"kind": "chat", "session": "b", "name""#, r#"{"kind": "agent", "session": "b", "host": "HERE", "name""#);
        let mut app = app(told(&agent));
        let first = |app: &AppState| dialog(app, HOST).rows.unwrap().remove(0);
        assert_eq!((first(&app).session, first(&app).host), (None, None), "a host not known here");
        let key = app.hosts.add(crate::hosts::ssh_where("attic").unwrap(), true);
        app.hosts.remotes.get_mut(&key).unwrap().info = Some(serde_json::from_str(r#"{"id": "HERE", "name": "attic"}"#).unwrap());
        assert_eq!((first(&app).session, first(&app).host), (Some("b".into()), Some(key)));
    }

    #[test]
    fn a_host_that_refuses_a_restart_offers_none() {
        let app = app(told(&WAITING.replace("\"may_restart\": true", "\"may_restart\": false")));
        let d = dialog(&app, HOST);
        assert!(!d.can && d.lines[1].starts_with("Studio doesn't let you restart it"), "{:?}", d.lines);
    }

    #[test]
    fn nothing_waiting_isnt_said_of_a_host_that_cant_say() {
        let quiet = r#"{"op": "restart_status", "commit": "0a", "to": null, "pending": false, "paused": false,
            "blockers": [], "left": [], "cuts": 0, "may_restart": true}"#;
        assert!(mesh_lines(&app(told(quiet)), HOST, "Studio").is_empty());
        assert_eq!(dialog(&app(told(quiet)), HOST).rows, Some(vec![]));
        for (known, says) in [
            (Known::Older, "Studio runs an older version, which can't say"),
            (Known::Unanswered("no".into()), "Studio didn't say what's running: no"),
        ] {
            let app = app(Some(known));
            assert!(mesh_lines(&app, HOST, "Studio")[0].starts_with(says));
            assert_eq!(dialog(&app, HOST).rows, None);
        }
    }

    #[test]
    fn what_a_connection_gone_since_said_isnt_kept() {
        let mut app = app(told(WAITING));
        app.hosts.remotes.get_mut(HOST).unwrap().connection = 5;
        assert_eq!(known(&app, HOST), None);
        assert!(!dialog(&app, HOST).can);
    }
}
