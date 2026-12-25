//! Signal through the language servers (LspServer, RefCode, SignalCode): pyright and
//! typescript-language-server, fetched once with npm at pinned versions into Baude's own folder (or on PATH, or
//! BAUDE_LSP_PYTHON / BAUDE_LSP_TYPESCRIPT, as the tests' fake_lsp.py), run read-only over stdio, say which
//! definition a code name means where the code uses it (previous.job_id: whatever previous is there). The
//! protocol's messages are lsp-types'; the framing (Content-Length, JSON-RPC) is here.

use crate::copy::say;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use lsp_types::{
    ClientCapabilities, DidOpenTextDocumentParams, DocumentSymbolParams, GotoDefinitionParams,
    InitializeParams, InitializedParams, Position, TextDocumentIdentifier, TextDocumentItem,
    TextDocumentPositionParams, Uri, WorkspaceFolder, WorkspaceSymbolParams,
};
use serde::{Deserialize, Serialize};
// JSON-RPC 2.0 params and result payloads are arbitrary JSON per LSP spec.

use super::{
    Signal,
    refs::{Loc, Ref},
    resolve::{self, Repo},
};

/// The servers Baude fetches, at these versions (REF_LSP_PACKAGES).
pub const PACKAGES: &[(&str, &str)] = &[
    ("pyright", "1.1.414"),
    ("typescript-language-server", "5.3.0"),
    ("typescript", "5.9.3"),
];

/// Each server: its language, the variable that overrides it, its package, its script in there, its command on PATH.
const SERVERS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "python",
        "BAUDE_LSP_PYTHON",
        "pyright",
        "langserver.index.js",
        "pyright-langserver",
    ),
    (
        "typescript",
        "BAUDE_LSP_TYPESCRIPT",
        "typescript-language-server",
        "lib/cli.mjs",
        "typescript-language-server",
    ),
];

/// Where Baude keeps the servers it fetched (an npm folder of its own: lsp_dir).
pub fn lsp_dir() -> PathBuf {
    resolve::tool_dir()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("lsp")
}

/// Node.js, which runs both: on PATH, else the newest nvm installed.
pub fn node() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(found) = std::env::split_paths(&path)
        .map(|d| d.join("node"))
        .find(|p| p.is_file())
    {
        return Some(found);
    }
    let nvm = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".nvm/versions/node");
    let mut found: Vec<PathBuf> = std::fs::read_dir(nvm)
        .ok()?
        .flatten()
        .map(|e| e.path().join("bin/node"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop()
}

fn on_path(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

#[derive(Deserialize)]
struct PackageJson {
    version: Option<String>,
}

/// How to start each server that's there (lsp_commands): the variable's command, else Baude's own (at its pin), else
/// one on PATH.
pub fn commands() -> BTreeMap<&'static str, Vec<String>> {
    let mut out = BTreeMap::new();
    let pins: BTreeMap<&str, &str> = PACKAGES.iter().copied().collect();
    for (lang, var, package, script, exe) in SERVERS {
        let mine = lsp_dir().join("node_modules").join(package);
        let version = std::fs::read_to_string(mine.join("package.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<PackageJson>(&t).ok())
            .and_then(|v| v.version);
        if let Ok(cmd) = std::env::var(var)
            && let Ok(words) = shell_words::split(&cmd)
            && !words.is_empty()
        {
            out.insert(*lang, words);
        } else if let (Some(node), Some(v)) = (node(), &version)
            && pins.get(package) == Some(&v.as_str())
        {
            out.insert(
                *lang,
                vec![
                    node.to_string_lossy().into_owned(),
                    mine.join(script).to_string_lossy().into_owned(),
                    "--stdio".into(),
                ],
            );
        } else if let Some(found) = on_path(exe).filter(|_| version.is_none()) {
            out.insert(
                *lang,
                vec![found.to_string_lossy().into_owned(), "--stdio".into()],
            );
        }
    }
    out
}

/// The pinned servers installed into lsp_dir() with npm (lsp_fetch): Ok(what) or Err(why). A minute or so: run it
/// off the main loop.
pub fn fetch() -> Result<String, String> {
    let node = node().ok_or_else(|| say("signal_reason.lsp_no_node", &[]))?;
    let npm = node.with_file_name("npm");
    if !npm.is_file() {
        return Err(say("signal_reason.lsp_no_node", &[]));
    }
    let folder = lsp_dir();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if !folder.join("package.json").exists() {
        let _ = std::fs::write(
            folder.join("package.json"),
            r#"{"private": true, "description": "Language servers for Baude's Signal"}"#,
        );
    }
    let path = format!(
        "{}:{}",
        node.parent().unwrap_or(Path::new("/")).display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(&npm)
        .args([
            "install",
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
            "--save-exact",
        ])
        .args(PACKAGES.iter().map(|(n, v)| format!("{n}@{v}")))
        .current_dir(&folder)
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| say("signal_reason.npm_not_run", &[("why", e.to_string().into())]))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(say("signal_reason.npm_failed", &[("why", (err.lines()
                .last()
                .unwrap_or("")
                .chars()
                .take(200)
                .collect::<String>()).to_string().into())]));
    }
    Ok(say("signal_reason.npm_fetched", &[("what", (PACKAGES
            .iter()
            .map(|(n, v)| format!("{n} {v}"))
            .collect::<Vec<_>>()
            .join(", ")).to_string().into())]))
}

/// A file's language, as the servers name it (REF_LSP_LANG).
pub fn language(path: &str) -> Option<(&'static str, &'static str)> {
    let ext = path.rsplit('.').next()?;
    Some(match ext {
        "py" | "pyi" => ("python", "python"),
        "ts" | "mts" | "cts" => ("typescript", "typescript"),
        "tsx" => ("typescript", "typescriptreact"),
        "js" | "mjs" | "cjs" => ("typescript", "javascript"),
        "jsx" => ("typescript", "javascriptreact"),
        _ => return None,
    })
}

fn uri(path: &Path) -> Option<Uri> {
    let mut s = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s.parse().ok()
}

fn path_of(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&rest[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum RpcId {
    Int(i64),
    Str(String),
}

/// One of a language server's messages: its id and method (its params, or a reply's result, are decoded from its
/// body as the method, or the request it answers, says they are).
#[derive(Deserialize)]
struct RpcIncoming {
    id: Option<RpcId>,
    method: Option<String>,
}

/// A message's params (as T), or a reply's result (as T): their Default if they aren't that.
fn params_of<T: serde::de::DeserializeOwned + Default>(body: &[u8]) -> T {
    #[derive(Deserialize)]
    struct Params<T> {
        #[serde(default = "Option::default")]
        params: Option<T>,
    }
    serde_json::from_slice::<Params<T>>(body).ok().and_then(|p| p.params).unwrap_or_default()
}

fn result_of<T: serde::de::DeserializeOwned>(body: &[u8]) -> Option<T> {
    #[derive(Deserialize)]
    struct Answered<T> {
        #[serde(default = "Option::default")]
        result: Option<T>,
    }
    serde_json::from_slice::<Answered<T>>(body).ok().and_then(|a| a.result)
}

#[derive(Serialize)]
struct RpcRequest<'a, P: Serialize> {
    jsonrpc: &'static str,
    id: i64,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct RpcNotification<'a, P: Serialize> {
    jsonrpc: &'static str,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct RpcResponse<R: Serialize> {
    jsonrpc: &'static str,
    id: RpcId,
    result: R,
}

#[derive(Default, Deserialize)]
struct ConfigParams {
    #[serde(default)]
    items: Vec<ConfigItem>,
}

#[derive(Default, Deserialize)]
struct ConfigItem {
    section: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PyrightAnalysis {
    type_checking_mode: &'static str,
    diagnostic_mode: &'static str,
    auto_search_paths: bool,
    use_library_code_for_types: bool,
}

impl PyrightAnalysis {
    fn defaults() -> Self {
        Self {
            type_checking_mode: "off",
            diagnostic_mode: "openFilesOnly",
            auto_search_paths: true,
            use_library_code_for_types: true,
        }
    }
}

#[derive(Serialize)]
struct PythonConfig {
    analysis: PyrightAnalysis,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ConfigSectionReply {
    Analysis(PyrightAnalysis),
    Python(PythonConfig),
}

#[derive(Default, Deserialize)]
struct ProgressParams {
    token: Option<RpcId>,
    #[serde(default)]
    value: ProgressValue,
}

#[derive(Default, Deserialize)]
struct ProgressValue {
    kind: Option<String>,
}

#[derive(Default, Deserialize)]
struct LspPos {
    line: Option<i64>,
    character: Option<u64>,
}

#[derive(Default, Deserialize)]
struct LspRange {
    start: Option<LspPos>,
}

#[derive(Default, Deserialize)]
struct LspLoc {
    uri: Option<String>,
    range: Option<LspRange>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocSymbol {
    name: Option<String>,
    kind: Option<i64>,
    selection_range: Option<LspRange>,
    range: Option<LspRange>,
    location: Option<LspLoc>,
    container_name: Option<String>,
    #[serde(default)]
    children: Vec<DocSymbol>,
}

#[derive(Default, Deserialize)]
struct WorkspaceSymbolItem {
    name: Option<String>,
    location: Option<LspLoc>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DefItem {
    target_selection_range: Option<LspRange>,
    target_range: Option<LspRange>,
    range: Option<LspRange>,
    target_uri: Option<String>,
    uri: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DefResponse {
    Many(Vec<DefItem>),
    One(DefItem),
}

#[derive(Default)]
struct Inbox {
    /// Replies' bodies, by request id, till the caller decodes their result as it wants it.
    replies: HashMap<i64, Vec<u8>>,
    progress: BTreeSet<String>,
    closed: bool,
}

/// One language server, running (LspServer): its stdin, what it's answered, what it's working on.
pub struct Server {
    _child: baude_children::Kept,
    stdin: Mutex<ChildStdin>,
    inbox: Arc<(Mutex<Inbox>, Condvar)>,
    next: Mutex<i64>,
    opened: Mutex<BTreeSet<String>>,
}

fn write_msg<T: Serialize>(w: &mut impl Write, msg: &T) -> std::io::Result<()> {
    let body = serde_json::to_string(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write!(w, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    w.flush()
}

impl Server {
    pub fn start(argv: &[String], root: &str) -> Option<Server> {
        let (exe, args) = argv.split_first()?;
        let mut child = Command::new(exe)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let inbox: Arc<(Mutex<Inbox>, Condvar)> = Arc::default();
        let server = Server {
            _child: baude_children::Kept::new(child),
            stdin: Mutex::new(stdin),
            inbox: inbox.clone(),
            next: Mutex::new(1),
            opened: Mutex::default(),
        };
        // (what the server says, read as it comes: replies by id; its requests answered; its progress followed)
        let answers = server.stdin.lock().unwrap().try_clone_hack();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut size = None;
                loop {
                    let mut line = String::new();
                    if reader
                        .read_line(&mut line)
                        .ok()
                        .filter(|n| *n > 0)
                        .is_none()
                    {
                        let (lock, ready) = &*inbox;
                        lock.lock().unwrap().closed = true;
                        ready.notify_all();
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length:") {
                        size = v.trim().parse::<usize>().ok();
                    }
                }
                let Some(size) = size else { continue };
                let mut body = vec![0; size];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                let Ok(msg) = serde_json::from_slice::<RpcIncoming>(&body) else {
                    continue;
                };
                let (lock, ready) = &*inbox;
                match (msg.id, msg.method.as_deref()) {
                    (Some(id), Some(method)) => {
                        // (its requests: configuration has nothing set, progress tokens made)
                        // (pyright's analysis: no type checking, open files only)
                        if let Some(w) = &answers {
                            if method == "workspace/configuration" {
                                let cfg: ConfigParams = params_of(&body);
                                let items: Vec<Option<ConfigSectionReply>> = cfg
                                    .items
                                    .iter()
                                    .map(|i| match i.section.as_deref() {
                                        Some("python.analysis") => {
                                            Some(ConfigSectionReply::Analysis(
                                                PyrightAnalysis::defaults(),
                                            ))
                                        }
                                        Some("python") => Some(ConfigSectionReply::Python(
                                            PythonConfig {
                                                analysis: PyrightAnalysis::defaults(),
                                            },
                                        )),
                                        _ => None,
                                    })
                                    .collect();
                                let _ = write_msg(
                                    &mut &*w,
                                    &RpcResponse {
                                        jsonrpc: "2.0",
                                        id,
                                        result: items,
                                    },
                                );
                            } else {
                                let _ = write_msg(
                                    &mut &*w,
                                    &RpcResponse {
                                        jsonrpc: "2.0",
                                        id,
                                        result: Option::<()>::None,
                                    },
                                );
                            }
                        }
                    }
                    (Some(RpcId::Int(n)), None) => {
                        lock.lock().unwrap().replies.insert(n, body.clone());
                        ready.notify_all();
                    }
                    (None, Some("$/progress")) => {
                        let p: ProgressParams = params_of(&body);
                        let token = match p.token {
                            Some(RpcId::Int(n)) => n.to_string(),
                            Some(RpcId::Str(s)) => serde_json::to_string(&s).unwrap_or(s),
                            None => "null".into(),
                        };
                        let kind = p.value.kind.as_deref().unwrap_or("");
                        let mut inbox = lock.lock().unwrap();
                        if kind == "begin" {
                            inbox.progress.insert(token);
                        } else if kind == "end" {
                            inbox.progress.remove(&token);
                        }
                        ready.notify_all();
                    }
                    _ => {}
                }
            }
        });
        let root_uri = uri(Path::new(root))?;
        #[allow(deprecated)]
        let init = InitializeParams {
            process_id: Some(std::process::id()),
            root_uri: Some(root_uri.clone()),
            capabilities: ClientCapabilities {
                window: Some(lsp_types::WindowClientCapabilities {
                    work_done_progress: Some(true),
                    ..Default::default()
                }),
                ..Default::default()
            },
            workspace_folders: Some(vec![WorkspaceFolder {
                uri: root_uri,
                name: crate::side_panel::files::base(root),
            }]),
            ..Default::default()
        };
        server.request::<_, serde::de::IgnoredAny>("initialize", &init, Duration::from_secs(30))?;
        server.notify_typed("initialized", &InitializedParams {});
        Some(server)
    }

    pub fn notify_typed<P: Serialize>(&self, method: &str, params: &P) {
        let _ = write_msg(
            &mut *self.stdin.lock().unwrap(),
            &RpcNotification {
                jsonrpc: "2.0",
                method,
                params,
            },
        );
    }

    /// method asked, and its reply waited for, till timeout: None if none came; else its result, if it's a T.
    fn request<P: Serialize, T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout: Duration,
    ) -> Option<Option<T>> {
        let id = {
            let mut n = self.next.lock().unwrap();
            *n += 1;
            *n
        };
        write_msg(
            &mut *self.stdin.lock().unwrap(),
            &RpcRequest {
                jsonrpc: "2.0",
                id,
                method,
                params,
            },
        )
        .ok()?;
        let (lock, ready) = &*self.inbox;
        let end = Instant::now() + timeout;
        let mut inbox = lock.lock().unwrap();
        loop {
            if let Some(body) = inbox.replies.remove(&id) {
                return Some(result_of(&body));
            }
            if inbox.closed || Instant::now() >= end {
                return None;
            }
            inbox = ready.wait_timeout(inbox, end - Instant::now()).unwrap().0;
        }
    }

    /// A file opened in the server (once), and what it's working on let finish (a project load: settle).
    pub fn open(&self, full: &Path, lang: &str) {
        let key = full.to_string_lossy().into_owned();
        if !self.opened.lock().unwrap().insert(key) {
            return;
        }
        let Some(uri) = uri(full) else { return };
        let text = std::fs::read_to_string(full).unwrap_or_default();
        let params = DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri,
                language_id: lang.into(),
                version: 1,
                text,
            },
        };
        self.notify_typed("textDocument/didOpen", &params);
        self.settle();
    }

    /// Wait (a while at most) for the work it's reporting to end.
    fn settle(&self) {
        let (lock, ready) = &*self.inbox;
        let end = Instant::now() + Duration::from_secs(15);
        std::thread::sleep(Duration::from_millis(150));
        let mut inbox = lock.lock().unwrap();
        while !inbox.progress.is_empty() && !inbox.closed && Instant::now() < end {
            inbox = ready.wait_timeout(inbox, end - Instant::now()).unwrap().0;
        }
    }

    /// A file's symbols (RefCode.symbols): (name, kind, 1-based line, character, the names of the symbols around it).
    pub fn symbols(&self, full: &Path, lang: &str) -> Vec<(String, i64, i64, u32, Vec<String>)> {
        self.open(full, lang);
        let Some(uri) = uri(full) else {
            return Vec::new();
        };
        let params = DocumentSymbolParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let Some(items) = self
            .request::<_, Vec<DocSymbol>>("textDocument/documentSymbol", &params, Duration::from_secs(20))
            .flatten()
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        fn walk(
            items: &[DocSymbol],
            parents: &[String],
            out: &mut Vec<(String, i64, i64, u32, Vec<String>)>,
        ) {
            for s in items {
                let Some(name) = s.name.as_deref() else {
                    continue;
                };
                let at = s
                    .selection_range
                    .as_ref()
                    .or(s.range.as_ref())
                    .or(s.location.as_ref().and_then(|l| l.range.as_ref()));
                let start = at.and_then(|a| a.start.as_ref());
                let around = match s.container_name.as_deref() {
                    Some(c) if s.location.is_some() && !c.is_empty() => vec![c.to_owned()],
                    _ => parents.to_vec(),
                };
                out.push((
                    name.to_owned(),
                    s.kind.unwrap_or(0),
                    start.and_then(|x| x.line).unwrap_or(0) + 1,
                    start.and_then(|x| x.character).unwrap_or(0) as u32,
                    around,
                ));
                let mut deeper = parents.to_vec();
                deeper.push(name.to_owned());
                walk(&s.children, &deeper, out);
            }
        }
        walk(&items, &[], &mut out);
        out
    }

    /// The symbols named exactly name in the project (RefCode.workspace): (absolute path, 1-based line).
    pub fn workspace(&self, full: &Path, lang: &str, name: &str) -> Vec<(String, i64)> {
        self.open(full, lang);
        let params = WorkspaceSymbolParams {
            query: name.to_owned(),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let ask = || -> Vec<WorkspaceSymbolItem> {
            self.request::<_, Vec<WorkspaceSymbolItem>>("workspace/symbol", &params, Duration::from_secs(20))
                .flatten()
                .unwrap_or_default()
        };
        let mut items = ask();
        if items.is_empty() {
            self.settle();
            items = ask();
        }
        items
            .into_iter()
            .filter(|s| s.name.as_deref() == Some(name))
            .filter_map(|s| {
                let loc = s.location?;
                Some((path_of(loc.uri.as_deref()?)?, loc.range?.start?.line? + 1))
            })
            .collect()
    }

    /// Where the server says what's at (line, character) of a file is defined: [(absolute path, 1-based line)].
    pub fn definitions(
        &self,
        full: &Path,
        line: u32,
        character: u32,
        lang: &str,
        method: &str,
    ) -> Vec<(String, i64)> {
        self.open(full, lang);
        let Some(uri) = uri(full) else {
            return Vec::new();
        };
        let params = GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position { line, character },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let items = match self.request::<_, DefResponse>(method, &params, Duration::from_secs(20)).flatten() {
            Some(DefResponse::Many(a)) => a,
            Some(DefResponse::One(x)) => vec![x],
            None => Vec::new(),
        };
        items
            .into_iter()
            .filter_map(|x| {
                let range = x.target_selection_range.or(x.target_range).or(x.range)?;
                let uri = x.target_uri.or(x.uri)?;
                Some((path_of(&uri)?, range.start?.line? + 1))
            })
            .collect()
    }
}

trait CloneHack {
    fn try_clone_hack(&self) -> Option<std::fs::File>;
}

impl CloneHack for ChildStdin {
    /// A second handle on the server's stdin, for the reader thread's answers to its requests.
    fn try_clone_hack(&self) -> Option<std::fs::File> {
        #[cfg(unix)]
        {
            use std::os::fd::{AsFd, OwnedFd};
            let fd: OwnedFd = self.as_fd().try_clone_to_owned().ok()?;
            Some(std::fs::File::from(fd))
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::{AsHandle, OwnedHandle};
            let handle: OwnedHandle = self.as_handle().try_clone_to_owned().ok()?;
            Some(std::fs::File::from(handle))
        }
        #[cfg(not(any(unix, windows)))]
        {
            None
        }
    }
}

/// The servers running for a Signal (RefCode): one a language and repository.
#[derive(Default)]
pub struct Code {
    servers: HashMap<(&'static str, String), Arc<Server>>,
}

impl Code {
    pub fn running(&self) -> usize {
        self.servers.len()
    }

    pub fn stop(&mut self) {
        self.servers.clear();
    }
}

/// A column as the servers count them: UTF-16 units (lsp_col).
fn col(text: &str, byte: usize) -> u32 {
    text[..byte.min(text.len())].encode_utf16().count() as u32
}

impl Signal {
    /// Where a language server for path starts: the nearest package of path's
    /// within the chat's folder (a pyproject.toml, setup.py or setup.cfg; a package.json or tsconfig.json), else the
    /// chat's folder only when it's a git checkout that isn't the home folder. None: no server at all, as one started
    /// on a folder like the home folder indexes everything under it (gigabytes of memory and disk).
    fn package_root(&self, lang: &str, path: &str) -> Option<String> {
        let root = Path::new(&self.root);
        let markers: &[&str] = if lang == "python" {
            &["pyproject.toml", "setup.py", "setup.cfg"]
        } else {
            &["package.json", "tsconfig.json"]
        };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let mut dir = root.join(path);
        while dir.pop() && dir.starts_with(root) {
            // (never the home folder, whatever's in it)
            if home.as_deref() != Some(dir.as_path())
                && markers.iter().any(|m| dir.join(m).is_file())
            {
                return Some(dir.display().to_string());
            }
            if dir == root {
                break;
            }
        }
        (root.join(".git").exists() && home.as_deref() != Some(root) && root != Path::new("/"))
            .then(|| self.root.clone())
    }

    fn server(&self, lang: &'static str, path: &str) -> Option<Arc<Server>> {
        let start_in = self.package_root(lang, path)?;
        let key = (lang, start_in.clone());
        if let Some(s) = self.code.lock().unwrap().servers.get(&key) {
            return Some(s.clone());
        }
        let argv = commands().get(lang)?.clone();
        let server = Arc::new(Server::start(&argv, &start_in)?);
        self.code
            .lock()
            .unwrap()
            .servers
            .insert(key, server.clone());
        Some(server)
    }

    /// The language servers stopped (Activate Signal off; started again when a code name next needs one).
    pub fn stop_lsp(&self) -> usize {
        let mut code = self.code.lock().unwrap();
        let n = code.running();
        code.stop();
        n
    }

    /// A code name through the language servers (_symbol_lsp, _lsp_bare): the definition they give where the code
    /// uses it; one outside the repository (the standard library, a dependency) is external. None if they don't know.
    pub fn symbol_lsp(&self, repo: &mut Repo, surface: &str, touched: &[String]) -> Option<Ref> {
        let name = regex::Regex::new(r"\([^()]*\)$")
            .unwrap()
            .replace(surface, "")
            .into_owned();
        let last = name.rsplit('.').next().unwrap_or(&name).to_owned();
        let mut used = repo.grep(
            &["-F", "-e", &name],
            &["*.py", "*.pyi", "*.ts", "*.tsx", "*.js", "*.jsx", "*.mjs"],
            3000,
        );
        used.sort_by_key(|(p, _, _)| !touched.iter().any(|t| t.ends_with(&format!("/{p}"))));
        let (mut found, mut outside) = (
            Vec::<(String, i64)>::new(),
            Vec::<(String, i64, String)>::new(),
        );
        for (path, n, text) in used.iter().take(4) {
            let Some((lang, id)) = language(path) else {
                continue;
            };
            let Some(i) = text.find(&name) else { continue };
            let Some(server) = self.server(lang, path) else {
                continue;
            };
            self.update(|st| {
                st.activity = Some(say("signal_reason.asking_lsp", &[("name", name.to_string().into()), ("path", path.to_string().into()), ("n", n.to_string().into())]))
            });
            let full = Path::new(&self.root).join(path);
            let at = col(text, i + name.len() - last.len());
            for (p, line) in
                server.definitions(&full, (*n - 1) as u32, at, id, "textDocument/definition")
            {
                match self.lsp_place(&p) {
                    Ok(rel) => {
                        if !found.contains(&(rel.clone(), line)) {
                            found.push((rel, line));
                        }
                    }
                    Err(what) => outside.push((p, line, what)),
                }
            }
            if !found.is_empty() || !outside.is_empty() {
                break;
            }
        }
        let parts: Vec<&str> = name.split('.').collect();
        let mut how = say("signal_reason.how_used", &[]);
        // (Class.member.member: each member in its class, on through its type: _lsp_chain)
        if found.is_empty()
            && outside.is_empty()
            && parts.len() >= 2
            && parts[0].starts_with(|c: char| c.is_ascii_uppercase())
        {
            found = self.lsp_chain(repo, &parts);
            how = say("signal_reason.how_members", &[]);
        }
        // (a name the patterns found no definition of: a symbol of that name in the project of a file that uses it)
        if found.is_empty()
            && outside.is_empty()
            && parts.len() == 1
            && let Some((path, _, _)) = used.first()
            && let Some((lang, id)) = language(path)
            && let Some(server) = self.server(lang, path)
        {
            let full = Path::new(&self.root).join(path);
            for (p, line) in server.workspace(&full, id, &name) {
                if let Ok(rel) = self.lsp_place(&p)
                    && !found.contains(&(rel.clone(), line))
                {
                    found.push((rel, line));
                }
            }
            how = say("signal_reason.how_symbols", &[]);
        }
        self.update(|st| st.activity = None);
        if !found.is_empty() {
            let mut locs: Vec<Loc> = found
                .iter()
                .take(12)
                .map(|(p, n)| {
                    let text =
                        std::fs::read_to_string(Path::new(&self.root).join(p)).unwrap_or_default();
                    let line = text.lines().nth((*n - 1) as usize).unwrap_or("");
                    let role = resolve::def_role(p, line, &last).unwrap_or(
                        if p.ends_with(".py") || p.ends_with(".pyi") {
                            if line.starts_with([' ', '\t']) {
                                "attribute"
                            } else {
                                "variable"
                            }
                        } else {
                            "definition"
                        },
                    );
                    let mut l = Loc::new(role, p, Some(*n));
                    l.resolver = Some(if p.ends_with(".py") || p.ends_with(".pyi") {
                        "lsp:pyright".into()
                    } else {
                        "lsp:typescript".into()
                    });
                    l
                })
                .collect();
            locs.extend(
                used.iter()
                    .filter(|(p, n, _)| !found.contains(&(p.clone(), *n)))
                    .take(8)
                    .map(|(p, n, _)| {
                        let mut l = Loc::new("used", p, Some(*n));
                        l.resolver = Some("grep".into());
                        l
                    }),
            );
            let mut r = Ref::new(
                surface,
                "symbol",
                if found.len() == 1 {
                    "resolved"
                } else {
                    "ambiguous"
                },
            );
            r.canonical = if found.len() == 1 {
                format!("{}::{name}", found[0].0)
            } else {
                name.clone()
            };
            if found.len() > 1 {
                r.reason = say("signal_reason.lsp_definitions", &[("n", found.len().to_string().into()), ("how", how.to_string().into())]);
            }
            r.data.lsp = Some(how.into());
            r.locations = locs;
            return Some(r);
        }
        let (path, line, what) = outside.into_iter().next()?;
        let mut r = Ref::new(surface, "external", "resolved");
        r.canonical = name;
        r.data.note = Some(say("signal_reason.defined", &[("what", what.to_string().into())]));
        r.data.lsp = Some(how.into());
        r.locations.push(Loc::new("definition", &path, Some(line)));
        Some(r)
    }

    /// Class.member.member (_lsp_chain): the class's definition, then each member in it (its file's symbols), the type
    /// of each member but the last (textDocument/typeDefinition: its class) to look in next. The last member's places.
    fn lsp_chain(&self, repo: &mut Repo, parts: &[&str]) -> Vec<(String, i64)> {
        let heads: Vec<String> = repo
            .grep(
                &["-w", "-F", "-e", parts[0]],
                &["*.py", "*.pyi", "*.ts", "*.tsx"],
                5000,
            )
            .into_iter()
            .filter(|(p, _, t)| matches!(resolve::def_role(p, t, parts[0]), Some("class" | "type")))
            .map(|(p, _, _)| p)
            .collect();
        let mut out = Vec::new();
        for head in heads.iter().take(3) {
            let mut path = head.clone();
            let mut cls = parts[0].to_owned();
            for (i, part) in parts.iter().enumerate().skip(1) {
                let Some((lang, id)) = language(&path) else {
                    break;
                };
                let Some(server) = self.server(lang, &path) else {
                    break;
                };
                let full = Path::new(&self.root).join(&path);
                let member = server
                    .symbols(&full, id)
                    .into_iter()
                    .find(|(s, _, _, _, around)| s == part && around.last() == Some(&cls));
                let Some((_, _, line, ch, _)) = member else {
                    break;
                };
                if i == parts.len() - 1 {
                    if !out.contains(&(path.clone(), line)) {
                        out.push((path.clone(), line));
                    }
                    break;
                }
                let types: Vec<String> = server
                    .definitions(
                        &full,
                        (line - 1) as u32,
                        ch,
                        id,
                        "textDocument/typeDefinition",
                    )
                    .into_iter()
                    .filter_map(|(p, n)| self.lsp_place(&p).ok().map(|rel| (rel, n)))
                    .map(|(rel, n)| format!("{rel}\u{1}{n}"))
                    .collect();
                let Some((next, n)) = types.first().and_then(|t| t.split_once('\u{1}')) else {
                    break;
                };
                let n: i64 = n.parse().unwrap_or(0);
                path = next.to_owned();
                let full = Path::new(&self.root).join(&path);
                let Some((lang, id)) = language(&path) else {
                    break;
                };
                let Some(server) = self.server(lang, &path) else {
                    break;
                };
                match server
                    .symbols(&full, id)
                    .into_iter()
                    .find(|(_, _, l, _, _)| *l == n)
                {
                    Some((name, ..)) => cls = name,
                    None => break,
                }
            }
        }
        out
    }

    /// Where a definition a server gave is (_lsp_place): Ok(repository-relative path), or Err(what it is) outside.
    fn lsp_place(&self, path: &str) -> Result<String, String> {
        let real = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_owned());
        let root = std::fs::canonicalize(&self.root)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| self.root.clone());
        if let Some(rel) = real.strip_prefix(&format!("{root}/"))
            && !rel.contains("site-packages/")
            && !rel.contains("node_modules/")
        {
            return Ok(rel.to_owned());
        }
        if let Some(c) = regex::Regex::new(r"/site-packages/([^/.-]+)")
            .unwrap()
            .captures(&real)
        {
            return Err(say("signal_reason.in_python", &[("name", (&c[1]).to_string().into())]));
        }
        if regex::Regex::new(r"/typeshed[^/]*/stdlib/|/lib/python3[\d.]*/")
            .unwrap()
            .is_match(&real)
        {
            return Err(say("signal_reason.in_stdlib", &[]));
        }
        if let Some(c) = regex::Regex::new(r"/node_modules/((?:@[^/]+/)?[^/]+)/")
            .unwrap()
            .captures(&real)
        {
            return Err(if &c[1] == "typescript" {
                say("signal_reason.in_typescript", &[])
            } else {
                say("signal_reason.in_npm", &[("name", (&c[1]).to_string().into())])
            });
        }
        Err(say("signal_reason.outside", &[]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_uris() {
        assert_eq!(col("aé b", 4), 3);
        let u = uri(Path::new("/a b/c.py")).unwrap();
        assert_eq!(path_of(u.as_str()).unwrap(), "/a b/c.py");
        assert_eq!(language("x.tsx"), Some(("typescript", "typescriptreact")));
    }
}
