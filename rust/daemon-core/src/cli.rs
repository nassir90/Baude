//! `baude-daemon list|models|stop|archive|unarchive|delete|link|unlink|activate|deactivate|mesh`: a host's chats
//! and the mesh, from a terminal. This machine's host process (BAUDE_SOCKET inside a task's run), another
//! machine's over ssh (--host), or a member of the mesh through this machine's (--member).

use std::io::{Error, ErrorKind, Result};

use baude_wire::types as wire;
use serde::{Deserialize, Serialize, de::{DeserializeOwned, IgnoredAny}};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use baude_wire::text::is_ssh_dest;

use crate::mesh::{Transport, said_where};

/// The commands here, for the launcher and the usage line.
pub const COMMANDS: &[&str] = &[
    "list",
    "models",
    "stop",
    "archive",
    "unarchive",
    "delete",
    "link",
    "unlink",
    "deactivate",
    "activate",
    "mesh",
];

#[derive(Deserialize)]
struct Bot {
    name: Option<String>,
}

#[derive(Deserialize)]
struct Chat {
    id: String,
    state: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    bot: Option<Bot>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    draft: bool,
}

#[derive(Deserialize)]
struct Chats {
    sessions: Vec<Chat>,
}

#[derive(Deserialize)]
struct Model {
    value: String,
    #[serde(rename = "displayName")]
    display_name: String,
}

#[derive(Deserialize)]
struct Provider {
    name: String,
    /// (only counted)
    #[serde(default)]
    models: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct Member {
    id: String,
    name: String,
    #[serde(default)]
    through: Option<String>,
    #[serde(default)]
    providers: Vec<Provider>,
}

#[derive(Deserialize)]
struct Link {
    #[serde(rename = "where")]
    place: baude_wire::types::Where,
    #[serde(default)]
    active: Option<bool>,
    state: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    id: String,
    name: String,
    state: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Mesh {
    members: Vec<Member>,
    links: Vec<Link>,
    found: Vec<Found>,
    inactive: Vec<String>,
}

#[derive(Deserialize)]
struct Server {
    #[serde(default)]
    models: Vec<Model>,
    #[serde(default)]
    mesh: Option<Mesh>,
}

#[derive(Deserialize)]
struct Subscribed {
    server: Server,
}

#[derive(Deserialize)]
struct Any {
    #[serde(default)]
    any: bool,
}

#[derive(Deserialize)]
struct Trashed {
    #[serde(default)]
    trashed: Vec<String>,
}

/// The answer's head, to tell an answer or refusal from what else comes on the connection.
#[derive(Deserialize)]
struct Head {
    op: String,
    #[serde(default, deserialize_with = "crate::given::lenient")]
    req: Option<u64>,
    #[serde(default)]
    error: Option<String>,
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, text.into())
}

/// A host process's connection: this machine's, another's over ssh, or a member's through this machine's.
pub(crate) struct Line {
    read: tokio::io::Lines<BufReader<Box<dyn tokio::io::AsyncRead + Unpin + Send>>>,
    write: Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
    _transport_ssh: Option<Transport>,
}

impl Line {
    pub(crate) async fn open(host: Option<&str>, member: Option<&str>) -> Result<Self> {
        let place = match host {
            Some(dest) if is_ssh_dest(dest) => baude_wire::types::Where {
                via: baude_wire::types::WhereVia::Ssh,
                dest: Some(dest.to_owned()),
                ..Default::default()
            },
            Some(dest) => return Err(invalid(format!("not somewhere ssh can go: {dest}"))),
            None => {
                let socket = std::env::var_os("BAUDE_SOCKET")
                    .filter(|_| std::env::var_os("BAUDE_TASK_RUN").is_some())
                    .map_or_else(|| crate::state::runtime_dir().join("host.sock"), Into::into);
                baude_wire::types::Where {
                    via: baude_wire::types::WhereVia::Unix,
                    path: Some(std::path::PathBuf::from(socket).to_string_lossy().into_owned()),
                    ..Default::default()
                }
            }
        };
        let mut transport = Transport::open(&place, false).await.map_err(|e| {
            if host.is_none() {
                Error::other(format!("no host process is running here ({e})"))
            } else {
                Error::other(e)
            }
        })?;
        let read = std::mem::replace(&mut transport.read, Box::new(tokio::io::empty()));
        let write = std::mem::replace(&mut transport.write, Box::new(tokio::io::sink()));
        let mut line = Self {
            read: BufReader::new(read).lines(),
            write,
            _transport_ssh: Some(transport),
        };
        if let Some(id) = member {
            // (through this machine's host process: relay, then what it relays is the member's)
            line.put(&wire::Relay { req: Some(Some(0.into())), to: Some(id.to_owned()), ..Default::default() }).await?;
            line.answer::<IgnoredAny>(0, "relayed").await?;
        }
        Ok(line)
    }

    /// The next line from the host, or None once it's closed.
    pub(crate) async fn next(&mut self) -> Result<Option<String>> {
        self.read.next_line().await
    }

    /// A message as given, a line of its own.
    pub(crate) async fn put(&mut self, msg: &impl Serialize) -> Result<()> {
        let mut bytes = serde_json::to_vec(msg)?;
        bytes.push(b'\n');
        self.write.write_all(&bytes).await?;
        self.write.flush().await
    }

    /// The answer to req (refused: its words), what else comes before it passed over; if want's given, its op.
    async fn answer<T: DeserializeOwned>(&mut self, req: u64, want: &str) -> Result<T> {
        while let Some(text) = self.read.next_line().await? {
            let Ok(head) = serde_json::from_str::<Head>(&text) else {
                continue;
            };
            if head.req != Some(req) {
                continue;
            }
            if head.op == "error" || (!want.is_empty() && head.op != want) {
                return Err(Error::other(
                    head.error.unwrap_or_else(|| "it refused".into()),
                ));
            }
            return serde_json::from_str(&text).map_err(|e| Error::new(ErrorKind::InvalidData, e));
        }
        Err(Error::new(ErrorKind::UnexpectedEof, "no answer"))
    }

    /// A request (its req: 1) asked, its answer.
    async fn ask<T: DeserializeOwned>(&mut self, request: &impl Serialize) -> Result<T> {
        self.put(request).await?;
        self.answer(1, "").await
    }
}

/// The number a request's answer carries back.
fn first() -> Option<Option<baude_wire::Integer>> {
    Some(Some(1.into()))
}

/// Where ssh goes, as the wire has it.
fn ssh(dest: &str) -> wire::Where {
    wire::Where { via: wire::WhereVia::Ssh, dest: Some(dest.to_owned()), ..Default::default() }
}

/// A mesh member or link named: by its id, or where ssh goes (id, where).
fn target(text: &str) -> (Option<String>, Option<wire::Where>) {
    (crate::state::is_id(text).then(|| text.to_owned()), is_ssh_dest(text).then(|| ssh(text)))
}

/// One command, its arguments after its name: what it prints.
pub async fn run(command: &str, args: &[String]) -> Result<()> {
    let mut host = None;
    let mut member = None;
    let mut archived = false;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--host" => {
                host = Some(
                    it.next()
                        .ok_or_else(|| invalid("--host needs where ssh goes"))?
                        .clone(),
                )
            }
            "--member" => {
                member = Some(
                    it.next()
                        .ok_or_else(|| invalid("--member needs a member's id"))?
                        .clone(),
                )
            }
            "--archived" if command == "list" => archived = true,
            _ => rest.push(a.clone()),
        }
    }
    let one = |what: &str| -> Result<String> {
        match rest.as_slice() {
            [x] => Ok(x.clone()),
            _ => Err(invalid(format!("{command} takes {what}"))),
        }
    };
    let mesh_only = matches!(
        command,
        "link" | "unlink" | "activate" | "deactivate" | "mesh"
    );
    if mesh_only && (host.is_some() || member.is_some()) {
        return Err(invalid(format!(
            "{command} is this machine's host process's: no --host or --member"
        )));
    }
    let mut line = Line::open(host.as_deref(), member.as_deref()).await?;
    match command {
        "list" => {
            let got: Chats = line.ask(&wire::Subscribe { req: first(), archived: Some(archived), ..Default::default() }).await?;
            for c in got.sessions.into_iter().filter(|c| !c.draft) {
                let name = c.bot.and_then(|b| b.name).or(c.title).unwrap_or_default();
                println!(
                    "{}  {:8}  {:12}  {:14}  {}  ({}){}",
                    c.id,
                    c.state,
                    c.group.unwrap_or_default(),
                    c.model.unwrap_or_else(|| "default".into()),
                    name,
                    c.cwd.unwrap_or_default(),
                    if c.archived { "  [archived]" } else { "" }
                );
            }
        }
        "models" => {
            let got: Subscribed = line.ask(&wire::Subscribe { req: first(), ..Default::default() }).await?;
            for m in got.server.models {
                println!("{:24}  {}", m.value, m.display_name);
            }
        }
        "link" => {
            let dest = one("where ssh goes")?;
            line.ask::<IgnoredAny>(&wire::Link { req: first(), r#where: Some(ssh(&dest)), ..Default::default() }).await?;
            println!("linking to {dest}: `baude-daemon mesh` says how it goes");
        }
        "unlink" => {
            let dest = one("a link's destination or id")?;
            let unlink = if crate::state::is_id(&dest) {
                wire::Unlink { req: first(), id: Some(dest.clone()), ..Default::default() }
            } else {
                wire::Unlink { req: first(), r#where: Some(ssh(&dest)), ..Default::default() }
            };
            let got: Any = line.ask(&unlink).await?;
            println!(
                "{}",
                if got.any {
                    format!("no longer linked to {dest}")
                } else {
                    format!("no link to {dest} here")
                }
            );
        }
        "activate" | "deactivate" => {
            let name = one("a member's id or where ssh goes")?;
            let (id, place) = target(&name);
            let got: Any = if command == "activate" {
                line.ask(&wire::Activate { req: first(), id, r#where: place, ..Default::default() }).await?
            } else {
                line.ask(&wire::Deactivate { req: first(), id, r#where: place, ..Default::default() }).await?
            };
            println!(
                "{}",
                if got.any {
                    format!("{name} {command}d")
                } else {
                    format!("no member or link {name} here")
                }
            );
        }
        "mesh" => {
            let got: Subscribed = line.ask(&wire::Subscribe { req: first(), ..Default::default() }).await?;
            let mesh = got.server.mesh.unwrap_or_default();
            for m in &mesh.members {
                let via = m
                    .through
                    .as_ref()
                    .map_or_else(|| "linked".to_owned(), |t| format!("through {t}"));
                let providers: String = m
                    .providers
                    .iter()
                    .map(|p| format!("  [{}: {} models]", p.name, p.models.len()))
                    .collect();
                println!("{}  {:16}  {via}{providers}", m.id, m.name);
            }
            for x in &mesh.links {
                let state = if x.active == Some(false) {
                    "deactivated"
                } else {
                    x.state.as_str()
                };
                let error = x
                    .error
                    .as_ref()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default();
                println!("link to {}: {state}{error}", said_where(&x.place));
            }
            for x in &mesh.found {
                let error = x
                    .error
                    .as_ref()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default();
                println!(
                    "{}  link straight to {} (found through the mesh): {}{error}",
                    x.id, x.name, x.state
                );
            }
            for i in &mesh.inactive {
                println!("{i}  deactivated");
            }
            if mesh.members.is_empty()
                && mesh.links.is_empty()
                && mesh.inactive.is_empty()
                && mesh.found.is_empty()
            {
                println!("in no mesh: link to another host with `link DEST`");
            }
        }
        "stop" | "archive" | "unarchive" => {
            let session = one("a chat's id")?;
            let _: IgnoredAny = match command {
                "stop" => line.ask(&wire::Stop { req: first(), session, ..Default::default() }).await?,
                "archive" => line.ask(&wire::Archive { req: first(), session, ..Default::default() }).await?,
                _ => line.ask(&wire::Unarchive { req: first(), session, ..Default::default() }).await?,
            };
        }
        "delete" => {
            let session = one("a chat's id")?;
            let got: Trashed = line.ask(&wire::Delete { req: first(), session, ..Default::default() }).await?;
            for path in got.trashed {
                println!("moved to the trash: {path}");
            }
        }
        other => return Err(invalid(format!("unknown command: {other}"))),
    }
    Ok(())
}
