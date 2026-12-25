//! A task script's way to its host's MCP servers (BaudeInternal#577): the ones this host's Claude Code is set up with
//! (its user settings' mcpServers, and each project's, in .claude.json), listed (mcp_servers), and one started, its
//! tools listed or one of them called, and stopped again (mcp_call), as a one-off over its stdin and stdout. Only
//! servers run as a command: one reached by URL needs a sign-in this doesn't do (no new sign-in machinery, owner
//! 2026-12-05). Both need the shell rule: the servers are commands run here.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{agentmsg::out::RpcId, given, hostops::Failure};

/// How long a call waits, starting the server included, unless it's asked for another (at most MOST_S).
const WAIT_S: f64 = 60.0;
const MOST_S: f64 = 600.0;
/// MCP's protocol version asked for (a server answers with the one it speaks).
const PROTOCOL: &str = "2025-06-18";

/// Claude Code's .claude.json, the part read here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct ClaudeConfig {
    #[serde(rename = "mcpServers", deserialize_with = "crate::given::lenient")]
    mcp_servers: BTreeMap<String, crate::given::Lenient<ServerConfig>>,
    #[serde(deserialize_with = "crate::given::lenient")]
    projects: BTreeMap<String, crate::given::Lenient<Project>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Project {
    #[serde(rename = "mcpServers", deserialize_with = "crate::given::lenient")]
    mcp_servers: BTreeMap<String, crate::given::Lenient<ServerConfig>>,
}

/// An MCP server as Claude Code is set up with it: a command (stdio) or a URL (http, sse).
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct ServerConfig {
    #[serde(deserialize_with = "crate::given::string")]
    command: Option<String>,
    #[serde(deserialize_with = "crate::given::lenient")]
    args: Vec<String>,
    #[serde(deserialize_with = "crate::given::lenient")]
    env: BTreeMap<String, String>,
    #[serde(deserialize_with = "crate::given::string")]
    url: Option<String>,
}

/// A server found: its name, the project whose it is (None: the user's), and how it's run.
struct Found {
    name: String,
    project: Option<String>,
    config: ServerConfig,
}

fn config_path() -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir).join(".claude.json"),
        None => crate::state::home().join(".claude.json"),
    }
}

/// Every MCP server Claude Code here is set up with: the user's first, then each project's.
fn found(path: &std::path::Path) -> Result<Vec<Found>, Failure> {
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Failure::value(crate::state::os_text(&e, Some(path)))),
    };
    let config: ClaudeConfig = serde_json::from_str(&text).unwrap_or_default();
    let mut out: Vec<Found> = config
        .mcp_servers
        .into_iter()
        .map(|(name, c)| Found { name, project: None, config: c.0 })
        .collect();
    for (folder, project) in config.projects {
        out.extend(project.0.mcp_servers.into_iter().map(|(name, c)| Found {
            name,
            project: Some(folder.clone()),
            config: c.0,
        }));
    }
    Ok(out)
}

/// A server's URL as it's shown: its query and any user or password in it left out (a token may be there).
fn shown_url(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            if path.is_empty() { format!("{scheme}://{host}") } else { format!("{scheme}://{host}/{path}") }
        }
        None => url.to_owned(),
    }
}

/// mcp_servers: the servers, by name.
pub(crate) fn servers() -> Result<wire::McpServersReply, Failure> {
    let servers = found(&config_path())?
        .into_iter()
        .map(|f| wire::McpServer {
            name: f.name,
            project: Some(f.project),
            command: Some(f.config.command),
            url: Some(f.config.url.as_deref().map(shown_url)),
        })
        .collect();
    Ok(wire::McpServersReply { servers, ..Default::default() })
}

/// ${NAME} and ${NAME:-default} in a server's command, arguments and environment, as Claude Code expands them.
fn expanded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[at..]);
            return out;
        };
        let inner = &after[..end];
        let (name, default) = inner.split_once(":-").map_or((inner, None), |(n, d)| (n, Some(d)));
        match std::env::var(name).ok().filter(|v| !v.is_empty()).or(default.map(str::to_owned)) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[at..at + 3 + end]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The server asked for: by name, from the project named, else the user's, else the only one of that name.
fn pick(asked: &wire::McpCall, config: &std::path::Path) -> Result<Found, Failure> {
    let project = asked.project.clone().flatten().filter(|p| !p.is_empty());
    let mut named: Vec<Found> = found(config)?.into_iter().filter(|f| f.name == asked.server).collect();
    if let Some(project) = &project
        && named.iter().any(|f| f.project.as_deref() == Some(project.as_str()))
    {
        named.retain(|f| f.project.as_deref() == Some(project.as_str()));
    } else if named.iter().any(|f| f.project.is_none()) {
        named.retain(|f| f.project.is_none());
    }
    match named.len() {
        0 => Err(Failure::value(format!("no MCP server called {} here (mcp_servers lists them)", asked.server))),
        1 => Ok(named.pop().unwrap()),
        n => Err(Failure::value(format!(
            "{n} projects here have an MCP server called {}: say which project",
            asked.server
        ))),
    }
}

/// A tool's arguments, by name: the tool's own (any JSON).
pub(crate) type Arguments = BTreeMap<String, Value>;

/// A line for the server, JSON-RPC's: a request (id), or a notification.
#[derive(Serialize)]
struct Asked<P> {
    jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    method: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<P>,
}

/// {}
#[derive(Serialize)]
struct Nothing {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Initialize {
    protocol_version: &'static str,
    capabilities: Nothing,
    client_info: ClientInfo,
}

#[derive(Serialize)]
struct ClientInfo {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct CallTool<'a> {
    name: &'a str,
    arguments: &'a Arguments,
}

#[derive(Serialize)]
struct ListTools {
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<String>,
}

/// tools/list's answer: a page of them.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Page {
    // (each as the server gives it: any JSON, read by the caller)
    #[serde(deserialize_with = "given::each")]
    tools: Vec<Value>,
    #[serde(rename = "nextCursor", deserialize_with = "given::string")]
    next_cursor: Option<String>,
}

/// An answer to a request of the server's own.
#[derive(Serialize)]
struct Answered {
    jsonrpc: &'static str,
    id: RpcId,
    #[serde(flatten)]
    said: Said,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Said {
    Result(Nothing),
    Error { code: i64, message: &'static str },
}

/// A line of the server's: a JSON-RPC answer, its result the server's own (any JSON, read by the caller), or a request
/// or notification.
#[derive(Deserialize)]
struct Answer {
    #[serde(default, deserialize_with = "given::lenient")]
    id: Option<RpcId>,
    /// A request or notification of the server's own (not an answer).
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

#[derive(Deserialize)]
struct RpcError {
    #[serde(default)]
    message: String,
}

fn line_of(msg: &impl Serialize) -> String {
    serde_json::to_string(msg).unwrap_or_default()
}

fn request(id: i64, method: &'static str, params: impl Serialize) -> String {
    line_of(&Asked { jsonrpc: "2.0", id: Some(id), method, params: Some(params) })
}

/// mcp_call: the server started, its tools listed (no tool asked) or the tool called, and stopped.
pub(crate) fn call(asked: &wire::McpCall) -> Result<wire::McpCallReply, Failure> {
    call_with(asked, &config_path())
}

fn call_with(asked: &wire::McpCall, config: &std::path::Path) -> Result<wire::McpCallReply, Failure> {
    let found = pick(asked, config)?;
    let Some(command) = found.config.command.as_deref().filter(|c| !c.is_empty()) else {
        return Err(Failure::value(format!(
            "{} is reached by URL ({}), which needs a sign-in Baude doesn't do: only servers run as a command",
            found.name,
            found.config.url.as_deref().map_or_else(|| "no URL either".to_owned(), shown_url)
        )));
    };
    let wait = asked.timeout.clone().flatten().and_then(|t| t.as_f64()).filter(|t| *t > 0.0).map_or(WAIT_S, |t| t.min(MOST_S));
    let folder = found.project.as_deref().map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(crate::state::home);
    let mut command = Command::new(expanded(command));
    command
        .args(found.config.args.iter().map(|a| expanded(a)))
        .envs(found.config.env.iter().map(|(k, v)| (k.clone(), expanded(v))))
        .current_dir(folder);
    let tool = asked.tool.clone().flatten().filter(|t| !t.is_empty());
    exchange(&found.name, command, wait, tool.as_deref(), &asked.arguments.clone().flatten().unwrap_or_default())
}

/// A server run as command: started, initialized, its tools listed (no tool) or the tool called with arguments, and
/// stopped, all within wait seconds. Its answer's its own (any JSON, read by its caller).
pub(crate) fn exchange(
    name: &str,
    mut command: Command,
    wait: f64,
    tool: Option<&str>,
    arguments: &Arguments,
) -> Result<wire::McpCallReply, Failure> {
    let end = Instant::now() + Duration::from_secs_f64(wait);
    let found_name = name.to_owned();
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    // (a group of its own: an npx or uvx wrapper's server stopped with it)
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .spawn()
        .map_err(|e| Failure::value(format!("{found_name} didn't start: {}", crate::state::os_text(&e, None))))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    // (written on a thread of its own: a server that stops reading can't hold the call past its time)
    let (to_server, outbox) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for msg in outbox {
            if writeln!(stdin, "{msg}").and_then(|()| stdin.flush()).is_err() {
                break;
            }
        }
    });
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let name = found_name.clone();
    let send = |msg: String| to_server.send(msg).map_err(|_| Failure::value(format!("{name} stopped taking requests")));
    // (the answer to request id, the server's other lines (notifications, logs) passed over)
    let answer = |id: i64| -> Result<Option<Value>, Failure> {
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = match rx.recv_timeout(left) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(Failure::value(format!("{} didn't answer within {wait} s", found_name)));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Failure::value(format!("{} stopped before it answered", found_name)));
                }
            };
            let Some(got) = given::parse::<Answer>(line.as_bytes()) else { continue };
            // (a request of the server's own: ping answered, any other refused, so it never waits on us)
            if let Some(method) = &got.method {
                if let Some(id) = got.id {
                    let said = if method == "ping" {
                        Said::Result(Nothing {})
                    } else {
                        Said::Error { code: -32601, message: "not supported" }
                    };
                    let _ = to_server.send(line_of(&Answered { jsonrpc: "2.0", id, said }));
                }
                continue;
            }
            if got.id != Some(RpcId::Num(id)) {
                continue;
            }
            if let Some(error) = got.error {
                return Err(Failure::value(format!("{}: {}", found_name, error.message)));
            }
            return Ok(got.result);
        }
    };
    let done = (|| {
        let client_info = ClientInfo { name: "baude-task", version: env!("CARGO_PKG_VERSION") };
        send(request(1, "initialize", Initialize { protocol_version: PROTOCOL, capabilities: Nothing {}, client_info }))?;
        answer(1)?;
        send(line_of(&Asked::<()> { jsonrpc: "2.0", id: None, method: "notifications/initialized", params: None }))?;
        match tool {
            Some(tool) => {
                send(request(2, "tools/call", CallTool { name: tool, arguments }))?;
                Ok(wire::McpCallReply { result: Some(answer(2)?.unwrap_or_default()), ..Default::default() })
            }
            None => {
                // (every page of them: tools/list's nextCursor)
                let (mut tools, mut cursor, mut id) = (Vec::new(), None::<String>, 2);
                let mut cursor_seen: Vec<String> = Vec::new();
                loop {
                    send(request(id, "tools/list", ListTools { cursor: cursor.take() }))?;
                    let page = answer(id)?.and_then(|p| given::read_as::<Page>(&p).ok()).unwrap_or_default();
                    tools.extend(page.tools);
                    match page.next_cursor {
                        None => break,
                        Some(_) if id >= 50 => {
                            return Err(Failure::value(format!("{} lists more than 50 pages of tools", found_name)));
                        }
                        Some(next) if cursor_seen.contains(&next) => {
                            return Err(Failure::value(format!("{} lists the same page of tools again", found_name)));
                        }
                        Some(next) => {
                            cursor_seen.push(next.clone());
                            cursor = Some(next);
                        }
                    }
                    id += 1;
                }
                Ok(wire::McpCallReply { tools: Some(Some(tools)), ..Default::default() })
            }
        }
    })();
    drop(to_server);
    #[cfg(unix)]
    // SAFETY: killpg on the group the child leads (process_group(0) above).
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    done
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_servers_settings_are_expanded_as_claude_code_does() {
        // SAFETY: a test's own variable, set before any thread reads it.
        unsafe { std::env::set_var("BAUDE_MCPCALL_TEST", "here") };
        assert_eq!(super::expanded("a ${BAUDE_MCPCALL_TEST} b"), "a here b");
        assert_eq!(super::expanded("${BAUDE_MCPCALL_UNSET:-fallback}"), "fallback");
        assert_eq!(super::expanded("${BAUDE_MCPCALL_UNSET}"), "${BAUDE_MCPCALL_UNSET}");
        assert_eq!(super::expanded("no ${ end"), "no ${ end");
    }

    #[test]
    fn a_url_is_shown_without_its_secrets() {
        assert_eq!(super::shown_url("https://u:p@mcp.example.com/sse?token=x#a"), "https://mcp.example.com/sse");
        assert_eq!(super::shown_url("https://mcp.example.com"), "https://mcp.example.com");
    }

    #[test]
    fn a_config_lists_the_users_and_projects_servers() {
        let config: super::ClaudeConfig = serde_json::from_str(
            r#"{"mcpServers": {"linear": {"command": "npx", "args": ["-y", "mcp-remote"], "env": {"K": "v"}},
                               "web": {"type": "http", "url": "https://example.com/mcp"}},
                "projects": {"/p": {"mcpServers": {"db": {"command": "db-mcp"}}}, "/q": {}}}"#,
        )
        .unwrap();
        assert_eq!(config.mcp_servers["linear"].0.args, ["-y", "mcp-remote"]);
        assert_eq!(config.mcp_servers["web"].0.url.as_deref(), Some("https://example.com/mcp"));
        assert_eq!(config.projects["/p"].0.mcp_servers["db"].0.command.as_deref(), Some("db-mcp"));
    }

    /// A server run as a command, started, its tools listed (both pages) and called, through a fake one (python3).
    #[test]
    fn a_server_is_started_listed_and_called() {
        if std::process::Command::new("python3").arg("-c").arg("pass").status().is_err() {
            return; // (no python3 here to be the fake server)
        }
        let dir = std::env::temp_dir().join(format!("baude-mcpcall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fake.py"), FAKE).unwrap();
        let config = dir.join(".claude.json");
        let fake = dir.join("fake.py").display().to_string();
        std::fs::write(
            &config,
            serde_json::json!({"mcpServers": {"fake": {"command": "python3", "args": ["-u", fake]},
                                              "web": {"type": "http", "url": "https://example.com/mcp"}}})
            .to_string(),
        )
        .unwrap();
        let ask = |tool: Option<&str>, arguments: Option<serde_json::Value>| super::wire::McpCall {
            server: "fake".into(),
            tool: Some(tool.map(str::to_owned)),
            arguments: Some(arguments.map(|a| serde_json::from_value(a).unwrap())),
            ..Default::default()
        };
        let listed = super::call_with(&ask(None, None), &config).unwrap();
        let names: Vec<String> =
            listed.tools.flatten().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(names, ["add", "fail"]);
        let added = super::call_with(&ask(Some("add"), Some(serde_json::json!({"a": 2, "b": 3}))), &config).unwrap();
        assert_eq!(added.result.unwrap()["content"][0]["text"], "5");
        let failed = super::call_with(&ask(Some("fail"), None), &config).unwrap();
        assert_eq!(failed.result.unwrap()["isError"], true);
        let refused = super::call_with(&ask(Some("nope"), None), &config).unwrap_err();
        assert!(refused.0.contains("no such method"), "{}", refused.0);
        let web = super::call_with(&super::wire::McpCall { server: "web".into(), ..Default::default() }, &config);
        assert!(web.unwrap_err().0.contains("reached by URL"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    const FAKE: &str = r#"
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if mid is None or method is None:
        continue
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "ping"}), flush=True)
        res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}}
    elif method == "tools/list":
        if not msg.get("params", {}).get("cursor"):
            res = {"tools": [{"name": "add", "inputSchema": {"type": "object"}}], "nextCursor": "p2"}
        else:
            res = {"tools": [{"name": "fail", "inputSchema": {"type": "object"}}]}
    elif method == "tools/call" and msg["params"]["name"] in ("add", "fail"):
        p = msg["params"]
        if p["name"] == "add":
            res = {"content": [{"type": "text", "text": str(p["arguments"]["a"] + p["arguments"]["b"])}]}
        else:
            res = {"content": [{"type": "text", "text": "it failed"}], "isError": True}
    else:
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "no such method"}}), flush=True)
        continue
    print(json.dumps({"jsonrpc": "2.0", "method": "notifications/message", "params": {"data": "noise"}}), flush=True)
    print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}), flush=True)
"#;
}
