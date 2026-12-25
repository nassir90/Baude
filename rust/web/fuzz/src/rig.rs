//! The rig a walk runs against: a throwaway home with fixture chats, the Rust daemon as its host (with
//! rust/testkit's fake-claude for claude), a Baude server in this process serving Baude for the Web, and the host
//! paired with an account and dialled in, as a real host is. Nothing outside the temp folders is touched.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use baude_server::{dial, http, relay::Relay, store::Store};
use serde_json::{Value, json};
use tokio::process::{Child, Command};

pub const ACCOUNT: &str = "fixture";
/// How many steps the long chat's streamed turn has (the fake claude's STEPS), each FAKE_STEP_S apart.
pub const STEPS: usize = 300;
pub const PASSWORD: &str = "fixture password";

pub struct Rig {
    pub url: String,
    socket: PathBuf,
    claude: PathBuf,
    home: PathBuf,
    _folder: tempfile::TempDir,
    _runtime: tempfile::TempDir,
    _host: Child,
    _dial: tokio::task::JoinHandle<()>,
    /// What the host was started with, and the server's accounts: another is started alike.
    root: PathBuf,
    daemon: String,
    env: Vec<(String, String)>,
    store: Arc<Store>,
    others: std::sync::Mutex<Vec<(Child, tokio::task::JoinHandle<()>, tempfile::TempDir)>>,
}

/// The programs a host finds on its machine: the fake claude and stand-ins, in a folder of the walk's own, so what
/// Settings → Dependencies says is the same everywhere and names nobody's folders.
fn programs(bin: &Path, claude: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(bin)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::os::unix::fs::symlink(claude, bin.join("claude"))?;
        for name in ["kubectl", "node"] {
            std::fs::write(bin.join(name), "#!/bin/sh\nexit 1\n")?;
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755))?;
        }
    }
    #[cfg(not(unix))]
    let _ = claude;
    Ok(())
}

async fn listening(socket: &Path, root: &Path) -> Result<(), String> {
    for _ in 0..200 {
        if socket.exists() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let log = std::fs::read_to_string(root.join("host.log")).unwrap_or_default();
    Err(format!("the host didn't start:\n{log}"))
}

fn serve(daemon: &str, env: &[(String, String)], home: &Path, root: &Path) -> Result<Child, String> {
    Command::new(daemon)
        .arg("serve")
        .env_clear()
        .envs(env.iter().cloned())
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(std::fs::File::create(root.join("host.log")).map_err(|e| e.to_string())?))
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("starting the host: {e}"))
}

/// The host command the server's streams run: the same host, its connect.
fn connect_command(root: &Path, daemon: &str, env: &[(String, String)]) -> Result<PathBuf, String> {
    let command = root.join("host-command");
    let mut script = String::from("#!/bin/sh\nexec env -i");
    for (key, value) in env {
        script.push_str(&format!(" {key}='{}'", value.replace('\'', "'\\''")));
    }
    script.push_str(&format!(" '{daemon}' \"$@\"\n"));
    std::fs::write(&command, script).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    Ok(command)
}

/// Where this checkout is: the folder holding rust/.
fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("the checkout")
}

/// One record of a transcript as claude keeps it.
pub fn record(kind: &str, n: usize, session: &str, cwd: &str, message: Value) -> String {
    json!({
        "type": kind, "uuid": format!("{session}-{n}"), "parentUuid": (n > 0).then(|| format!("{session}-{}", n - 1)),
        "sessionId": session, "cwd": cwd, "timestamp": format!("2026-12-0{}T10:{:02}:00Z", 1 + n % 6, n % 60),
        "message": message,
    })
    .to_string()
}

/// The chat tests/scenes_chat.py's 02-turn-complete has: a thinking line, a markdown reply with a code block, a
/// Bash call with what it gave back, and the last word.
fn listing_turn(session: &str, cwd: &str, start: usize) -> Vec<String> {
    vec![
        record(
            "user",
            start,
            session,
            cwd,
            json!({"role": "user", "content": "list the files"}),
        ),
        record(
            "assistant",
            start + 1,
            session,
            cwd,
            json!({"id": format!("m{start}a"), "role": "assistant", "model": "claude-opus-5-5", "content": [
            {"type": "thinking", "thinking": "The user wants a file listing."},
            {"type": "text", "text": "## Plan\nI'll **list** the files with `ls`:\n```bash\nls -la\n```\n"},
            {"type": "tool_use", "id": format!("t{start}"), "name": "Bash", "input": {"command": "ls -la"}}]}),
        ),
        record(
            "user",
            start + 2,
            session,
            cwd,
            json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": format!("t{start}"), "content": "total 8\nREADME.md", "is_error": false}]}),
        ),
        record(
            "assistant",
            start + 3,
            session,
            cwd,
            json!({"id": format!("m{start}b"), "role": "assistant", "model": "claude-opus-5-5",
            "content": [{"type": "text", "text": "Done, one file."}]}),
        ),
    ]
}

/// Fixture chats in two folders, and one long chat (turns × 4 messages) for streaming and scrolling.
pub fn write_chats(
    claude: &Path,
    home: &Path,
    kept: &Path,
    long_turns: usize,
) -> std::io::Result<Vec<(String, String)>> {
    std::fs::create_dir_all(kept)?;
    let folders = [home.join("projects/shop"), home.join("projects/notes")];
    let chats = [
        ("0b1c2d3e-0000-4000-8000-000000000001", 0, "list the files"),
        (
            "0b1c2d3e-0000-4000-8000-000000000002",
            0,
            "Fix the checkout total",
        ),
        (
            "0b1c2d3e-0000-4000-8000-000000000003",
            1,
            "Summarise this week's notes",
        ),
        ("0b1c2d3e-0000-4000-8000-000000000004", 1, "Long chat"),
        (crate::cards::CHAT, 0, crate::cards::TITLE),
    ];
    let mut made = Vec::new();
    for (id, folder, title) in chats {
        let cwd = folders[folder].to_string_lossy().into_owned();
        std::fs::create_dir_all(&folders[folder])?;
        let projects = claude
            .join("projects")
            .join(cwd.replace(|c: char| !c.is_ascii_alphanumeric(), "-"));
        std::fs::create_dir_all(&projects)?;
        let mut lines = Vec::new();
        if title == "Long chat" {
            for turn in 0..long_turns {
                lines.extend(listing_turn(id, &cwd, turn * 4));
            }
        } else if id == crate::cards::CHAT {
            lines = crate::cards::transcript(&cwd);
        } else if title == "list the files" {
            lines = listing_turn(id, &cwd, 0);
        } else {
            lines.push(record(
                "user",
                0,
                id,
                &cwd,
                json!({"role": "user", "content": title}),
            ));
            lines.push(record(
                "assistant",
                1,
                id,
                &cwd,
                json!({"id": "m1", "role": "assistant", "model": "claude-opus-5-5",
                "content": [{"type": "text", "text": "On it."}]}),
            ));
        }
        std::fs::write(
            projects.join(format!("{id}.jsonl")),
            lines.join("\n") + "\n",
        )?;
        // The host's own record of it (Server.save), so it lists it as one of its chats.
        let meta = json!({"id": id, "cwd": cwd, "model": "claude-opus-5-5", "effort": null, "mode": "default", "group": null,
            "title": title, "prompt": title, "created": 1_796_000_000.0 + made.len() as f64 * 60.0, "options": {},
            "fork_from": null, "ask_timeout": null, "ask_default": "deny", "ephemeral": false, "grace": null,
            "spawned_by": (id.ends_with("003")).then_some("0b1c2d3e-0000-4000-8000-000000000002"), "bot": (id.ends_with("003")).then(|| json!({"name": "Juniper"})), "start_key": null, "draft": false});
        std::fs::write(kept.join(format!("{id}.json")), meta.to_string())?;
        made.push((id.to_owned(), title.to_owned()));
    }
    Ok(made)
}

impl Rig {
    pub async fn start(web: &Path, long_turns: usize) -> Result<Self, String> {
        let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
        let runtime = tempfile::Builder::new()
            .prefix("bw-")
            .tempdir_in("/tmp")
            .map_err(|e| e.to_string())?;
        // (its real path, as its processes see it: a chat's folder names its transcript's, and a link's isn't it)
        let root = &folder.path().canonicalize().map_err(|e| e.to_string())?;
        let home = root.join("home");
        let claude = root.join("claude-config");
        std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
        let kept = root.join("xdg-data/baude/server/sessions");
        write_chats(&claude, &home, &kept, long_turns).map_err(|e| e.to_string())?;
        let repo = checkout();
        // (rust/testkit's: BAUDE_FAKE_CLAUDE, else beside the daemon this rig runs)
        let fake = std::env::var_os("BAUDE_FAKE_CLAUDE").map_or_else(|| repo.join("rust/target/debug/fake-claude"), PathBuf::from);
        let bin = runtime.path().join("bin");
        programs(&bin, &fake).map_err(|e| e.to_string())?;
        let path = [bin.clone(), "/usr/bin".into(), "/bin".into(), "/usr/sbin".into(), "/sbin".into()];
        let env: Vec<(String, String)> = vec![
            ("HOME".into(), home.display().to_string()),
            (
                "XDG_DATA_HOME".into(),
                root.join("xdg-data").display().to_string(),
            ),
            (
                "XDG_CONFIG_HOME".into(),
                root.join("xdg-config").display().to_string(),
            ),
            (
                "XDG_CACHE_HOME".into(),
                root.join("xdg-cache").display().to_string(),
            ),
            (
                "XDG_STATE_HOME".into(),
                root.join("xdg-state").display().to_string(),
            ),
            ("CLAUDE_CONFIG_DIR".into(), claude.display().to_string()),
            (
                "BAUDE_RUNTIME_DIR".into(),
                runtime.path().display().to_string(),
            ),
            (
                "BAUDE_LAUNCHERS".into(),
                root.join("Applications").display().to_string(),
            ),
            ("BAUDE_BINS".into(), root.join("bin").display().to_string()),
            ("BAUDE_SSH".into(), "false".into()),
            ("BAUDE_MENU_BAR".into(), "0".into()),
            ("BAUDE_UPDATE".into(), "0".into()),
            ("BAUDE_GH".into(), String::new()),
            ("BAUDE_CLAUDE".into(), bin.join("claude").display().to_string()),
            ("FAKE_CLAUDE_SESSION_IDS".into(), "1".into()),
            ("FAKE_CLAUDE_TRANSCRIPTS".into(), "1".into()),
            ("FAKE_STEPS".into(), STEPS.to_string()),
            ("FAKE_STEP_S".into(), "0.01".into()),
            (
                "KUBECONFIG".into(),
                root.join("no-kubeconfig").display().to_string(),
            ),
            (
                "DOCKER_HOST".into(),
                format!("unix://{}", root.join("no-docker.sock").display()),
            ),
            (
                "PATH".into(),
                std::env::join_paths(path)
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ),
        ];
        // (the Rust daemon: BAUDE_DAEMON_BIN, else the one built beside this rig)
        let daemon = std::env::var("BAUDE_DAEMON_BIN").unwrap_or_else(|_| {
            repo.join("rust/target/debug/baude-daemon")
                .display()
                .to_string()
        });
        let host = serve(&daemon, &env, &home, root)?;
        let socket = runtime.path().join("host.sock");
        listening(&socket, root).await?;
        let command = connect_command(root, &daemon, &env)?;

        let store = Arc::new(Store::in_memory());
        store
            .add_account(ACCOUNT, PASSWORD)
            .map_err(|e| e.to_string())?;
        let code = store.pairing_code(ACCOUNT);
        let relay = Arc::new(Relay::new(store.clone()));
        let router = http::router(
            relay,
            http::Options {
                web: Some(web.to_path_buf()),
                public_url: None,
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| e.to_string())?;
        let url = format!(
            "http://{}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        tokio::spawn(async move { axum::serve(listener, router).await.ok() });
        let paired = dial::pair(&url, &code, "Fixture Host")
            .await
            .map_err(|e| e.to_string())?;
        let dialling = tokio::spawn(dial::run(paired, command));
        Ok(Self {
            socket: socket.clone(),
            claude: claude.clone(),
            home: home.clone(),
            url,
            _folder: folder,
            _runtime: runtime,
            _host: host,
            _dial: dialling,
            root: root.clone(),
            daemon,
            env,
            store,
            others: Default::default(),
        })
    }
}

/// The host reached through the server as the browser reaches it: signed in, its hello answered, and the chats
/// it lists. Says what went wrong on the way if anything did.
pub async fn probe(url: &str) -> Result<usize, String> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};
    let login = format!("{url}/api/login");
    let body = json!({"name": ACCOUNT, "password": PASSWORD}).to_string();
    let origin = url.to_owned();
    let out = tokio::process::Command::new("curl")
        .args(["-s", "-i", "-H", "Content-Type: application/json", "-H"])
        .arg(format!("Origin: {origin}"))
        .args(["-d", &body, &login])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let cookie = text
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .starts_with("set-cookie:")
                .then(|| line[11..].trim().split(';').next().unwrap_or("").to_owned())
        })
        .ok_or_else(|| format!("no sign-in cookie: {text}"))?;
    let open = |path: String| {
        let mut request = format!("{}{path}", url.replace("http://", "ws://"))
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("cookie", HeaderValue::from_str(&cookie).unwrap());
        request
            .headers_mut()
            .insert("origin", HeaderValue::from_str(url).unwrap());
        request
    };
    let (mut hosts, _) = tokio_tungstenite::connect_async(open("/api/hosts".into()))
        .await
        .map_err(|e| e.to_string())?;
    let mut id = None;
    for _ in 0..40 {
        if let Some(Ok(Message::Text(text))) = hosts.next().await {
            let listing: Value = serde_json::from_str(&text).unwrap_or_default();
            if listing["hosts"][0]["online"] == true {
                id = listing["hosts"][0]["id"].as_str().map(str::to_owned);
                break;
            }
        }
    }
    let id = id.ok_or("the host never showed as dialled in")?;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(open(format!("/api/hosts/{id}/connect")))
            .await
            .map_err(|e| e.to_string())?;
    socket
        .send(Message::Text(
            json!({"op": "hello", "client": "baude", "version": 1})
                .to_string()
                .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
    socket
        .send(Message::Text(
            json!({"op": "subscribe", "archived": true})
                .to_string()
                .into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(15), socket.next())
            .await
            .map_err(|_| "no answer from the host")?;
        match message {
            Some(Ok(Message::Text(text))) => {
                let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                if frame["op"] == "sessions" {
                    return Ok(frame["sessions"].as_array().map_or(0, Vec::len));
                }
                if frame["op"] != "hello" && frame["op"] != "ping" {
                    eprintln!("probe: {}", &text[..text.len().min(300)]);
                }
            }
            Some(Ok(Message::Close(frame))) => return Err(format!("closed: {frame:?}")),
            Some(Ok(_)) => {}
            other => return Err(format!("{other:?}")),
        }
    }
}

impl Rig {
    /// The Inbox's fixtures raised again: a walk's random clicks answer asks on the one host every walk shares.
    pub async fn reseed(&self) -> Result<(), String> {
        seed_inbox(&self.socket, &self.claude, &self.home).await
    }

    pub fn has_others(&self) -> bool {
        !self.others.lock().unwrap().is_empty()
    }

    /// Another host of the account's, with nothing on it.
    pub async fn add_host(&self, name: &str) -> Result<(), String> {
        let runtime = tempfile::Builder::new().prefix("bw-").tempdir_in("/tmp").map_err(|e| e.to_string())?;
        let root = self.root.join(name);
        std::fs::create_dir_all(root.join("home")).map_err(|e| e.to_string())?;
        let bin = runtime.path().join("bin");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        let (was, now) = (self.root.display().to_string(), root.display().to_string());
        let env: Vec<_> = self
            .env
            .iter()
            .map(|(key, value)| {
                let value = match key.as_str() {
                    "BAUDE_RUNTIME_DIR" => runtime.path().display().to_string(),
                    "BAUDE_CLAUDE" => bin.join("claude").display().to_string(),
                    "PATH" => format!("{}:/usr/bin:/bin", bin.display()),
                    _ => value.replace(&was, &now),
                };
                (key.clone(), value)
            })
            .collect();
        let host = serve(&self.daemon, &env, &root.join("home"), &root)?;
        listening(&runtime.path().join("host.sock"), &root).await?;
        let command = connect_command(&root, &self.daemon, &env)?;
        let paired = dial::pair(&self.url, &self.store.pairing_code(ACCOUNT), name).await.map_err(|e| e.to_string())?;
        let dialling = tokio::spawn(dial::run(paired, command));
        self.others.lock().unwrap().push((host, dialling, runtime));
        Ok(())
    }

    /// Messages to the host from a head on its own machine.
    pub async fn say(&self, messages: &[Value]) -> Result<Vec<Value>, String> {
        host_says(&self.socket, "", messages).await
    }

    /// The throwaway folder everything's in.
    pub fn folder(&self) -> &Path {
        self._folder.path()
    }

    /// A message sent to a chat from elsewhere than the page.
    pub async fn ask(&self, chat: &str, words: &str) -> Result<(), String> {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros();
        let message = json!({"op": "input", "session": chat, "msg": {
            "type": "user", "uuid": format!("44444444-4444-4444-8444-{:012x}", now & 0xffff_ffff_ffff), "message": {"role": "user", "content": words}}});
        host_says(&self.socket, "", &[message]).await.map(drop)
    }
}

/// One line-delimited JSON exchange on the host's own socket, as a chat's own tools make it.
async fn host_says(socket: &Path, chat: &str, messages: &[Value]) -> Result<Vec<Value>, String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let stream = tokio::net::UnixStream::connect(socket)
        .await
        .map_err(|e| e.to_string())?;
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut hello = json!({"op": "hello", "client": "baude", "version": baude_wire::constants::VERSION, "here": true});
    if !chat.is_empty() {
        hello["as"] = json!(chat);
    }
    let mut out = Vec::new();
    for (n, message) in std::iter::once(&hello).chain(messages).enumerate() {
        let mut message = message.clone();
        message["req"] = json!(n + 1);
        write
            .write_all(format!("{message}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
                .await
                .map_err(|_| format!("no answer to {}", message["op"]))?
                .map_err(|e| e.to_string())?
                .ok_or("the host closed the socket")?;
            let reply: Value = serde_json::from_str(&line).unwrap_or_default();
            if reply["req"] == json!(n + 1) {
                if reply["op"] == "error" {
                    return Err(format!("{}: {}", message["op"], reply["error"]));
                }
                out.push(reply);
                break;
            }
        }
    }
    Ok(out)
}

/// The Inbox's fixtures: two asks a chat raised (one with a form, one long), one dismissed, and a chat left waiting
/// on a permission.
pub async fn seed_inbox(socket: &Path, claude: &Path, home: &Path) -> Result<(), String> {
    let chat = "0b1c2d3e-0000-4000-8000-000000000002";
    let body = "The checkout total is off by the delivery fee on orders over €50.\n\n\
        I can fix it in `cart/total.py` and add a test for the threshold.\n\n| Order | Shown | Right |\n|---|---|---|\n\
        | €49 | €53.50 | €53.50 |\n| €51 | €55.50 | €51.00 |\n\nShall I go ahead?";
    let raised = host_says(socket, chat, &[
        json!({"op": "inbox_raise", "session": chat, "title": "Fix the delivery fee over €50?", "body": body,
               "buttons": [{"label": "Fix it", "style": "primary"}, {"label": "Not now"}],
               "form": [{"name": "branch", "label": "Branch", "type": "choice", "choices": ["main", "fix/total"], "default": "fix/total"},
                        {"name": "test", "label": "Add a test", "type": "bool", "default": true}]}),
        json!({"op": "inbox_raise", "session": chat, "title": "Which payment provider?",
               "body": "Stripe charges 1.4% here, the bank's terminal a flat 20c. Most orders are under €15.",
               "buttons": [{"label": "Stripe"}, {"label": "The bank's"}]}),
    ]).await?;
    // The chat's own ask, as its model made it: its ask_user call and the result naming the ask, in its transcript.
    let fee = raised
        .get(1)
        .and_then(|r| r["ask"].as_str())
        .unwrap_or_default()
        .to_owned();
    let cwd = home.join("projects/shop").to_string_lossy().into_owned();
    let transcript = claude
        .join("projects")
        .join(cwd.replace(|c: char| !c.is_ascii_alphanumeric(), "-"))
        .join(format!("{chat}.jsonl"));
    let lines = [
        record(
            "assistant",
            2,
            chat,
            &cwd,
            json!({"id": "m-ask", "role": "assistant", "model": "claude-opus-5-5", "content": [
            {"type": "text", "text": "I'll ask before changing the totals."},
            {"type": "tool_use", "id": "ask-call", "name": "mcp__chat__ask_user", "input": {"title": "Fix the delivery fee over €50?"}}]}),
        ),
        record(
            "user",
            3,
            chat,
            &cwd,
            json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "ask-call", "content": json!({"ask": fee, "status": "waiting"}).to_string()}]}),
        ),
    ];
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .and_then(|mut f| f.write_all((lines.join("\n") + "\n").as_bytes()))
        .map_err(|e| e.to_string())?;
    // Its history: what was written back to the payment ask, and the version it was revised to after.
    let payment = host_says(socket, chat, &[json!({"op": "inbox_raise", "session": chat, "title": "Which card terminal?",
        "body": "The bank's terminal costs a flat 20c.\nStripe charges 1.4%.\nMost orders are under €15.",
        "buttons": [{"label": "Stripe"}, {"label": "The bank's"}]})]).await?;
    let id = payment
        .last()
        .and_then(|r| r["ask"].as_str())
        .unwrap_or_default()
        .to_owned();
    host_says(
        socket,
        "",
        &[json!({"op": "inbox_say", "ask": id, "text": "What about refunds?"})],
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    host_says(socket, chat, &[json!({"op": "inbox_revise", "ask": id,
        "body": "The bank's terminal costs a flat 20c, refunds free.\nStripe charges 1.4%, refunds keep the fee.\nMost orders are under €15."})]).await?;
    // An ask with a picture in its body and a picture button (Baude's own screenshot of its Tasks page).
    let shot = std::fs::read(checkout().join("docs/screenshots/bot-tasks-light.png"))
        .map_err(|e| e.to_string())?;
    let shot = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(shot)
    };
    host_says(socket, chat, &[json!({"op": "inbox_raise", "session": chat, "title": "Keep this layout?",
        "body": "The tasks page as it is now:\n\n![The tasks page](tasks.png)\n\nKeep it, or try the compact one?",
        "pictures": [{"name": "tasks.png", "mime": "image/png", "data": shot}],
        "buttons": [{"label": "Keep it", "picture": "tasks.png", "style": "primary"}, {"label": "Try compact"}]})])
    .await?;
    let raised = host_says(
        socket,
        chat,
        &[
            json!({"op": "inbox_raise", "session": chat, "title": "Rename the shop?",
        "body": "A shorter name would fit the receipts.", "buttons": [{"label": "Rename"}]}),
        ],
    )
    .await?;
    let ask = raised
        .last()
        .and_then(|r| r["ask"].as_str())
        .unwrap_or_default()
        .to_owned();
    host_says(socket, "", &[json!({"op": "inbox_dismiss", "ask": ask})])
        .await
        .ok();
    // An ask a Bot made: its picture on the from line.
    host_says(
        socket,
        "0b1c2d3e-0000-4000-8000-000000000003",
        &[json!({"op": "inbox_raise",
        "session": "0b1c2d3e-0000-4000-8000-000000000003", "title": "Send this week's summary?",
        "body": "Three notes this week, all about the shop.", "buttons": [{"label": "Send"}]})],
    )
    .await?;
    // A chat another started (spawned_by), waiting on a permission too: under its starter in Pending's tree.
    host_says(socket, "", &[json!({"op": "input", "session": "0b1c2d3e-0000-4000-8000-000000000003", "msg": {
        "type": "user", "uuid": "33333333-3333-4333-8333-333333333333", "message": {"role": "user", "content": "list the files"}}})]).await?;
    // A chat waiting on a permission: the fake claude's listing turn asks for Bash.
    host_says(socket, "", &[json!({"op": "input", "session": "0b1c2d3e-0000-4000-8000-000000000001", "msg": {
        "type": "user", "uuid": "22222222-2222-4222-8222-222222222222", "message": {"role": "user", "content": "list the files"}}})]).await?;
    Ok(())
}
