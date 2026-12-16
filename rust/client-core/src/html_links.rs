//! An HTML file linked in a chat, opened as a page (BaudeInternal#695): one on this machine in the person's browser
//! (file://); one on another host served here through that host (read_file) by a small server on 127.0.0.1 and
//! opened in Emission, Baude's own browser, so it's seen as it's meant to be, its stylesheets, scripts and pictures
//! beside it read the same way. A link's right-click menu's Copy Path, Open in Your Browser and Open in Internal
//! Browser are these too. Any head draws the links and the menu; this says what they open and serves the pages.

use std::path::{Component, Path, PathBuf};

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};

/// What's escaped in a path put in a URL (or a link's href): all but its slashes and what's safe in a URL's path.
const IN_PATH: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'|')
    .add(b'\\')
    .add(b'^')
    .add(b'[')
    .add(b']')
    .add(b'\'')
    .add(b'&');

/// What's escaped in one part of a remote link's href (a host's key, a chat's id, a path): the slashes too.
const IN_PART: &AsciiSet = &IN_PATH.add(b'/').add(b':');

/// A remote link's href: the host, the chat (whose transcript links it: read_file's session) and the path.
const REMOTE: &str = "baude-remote:";

/// Whether path names an HTML page (.html, .htm: any case).
pub fn is_html(path: impl AsRef<Path>) -> bool {
    path.as_ref()
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// A file on this machine as a file:// URL (what a browser opens).
pub fn file_url(path: impl AsRef<Path>) -> String {
    format!("file://{}", utf8_percent_encode(&path.as_ref().to_string_lossy(), IN_PATH))
}

/// A link to a file on another host, in a chat there: its href (a head's link, read back by parse_remote_href).
pub fn remote_href(host: &str, session: &str, path: impl AsRef<Path>) -> String {
    let part = |s: &str| utf8_percent_encode(s, IN_PART).to_string();
    format!("{REMOTE}{}/{}/{}", part(host), part(session), part(&path.as_ref().to_string_lossy()))
}

/// A remote link's host, chat and path, if href is one (remote_href's).
pub fn parse_remote_href(href: &str) -> Option<(String, String, PathBuf)> {
    let mut parts = href.strip_prefix(REMOTE)?.splitn(3, '/');
    let mut next = || Some(percent_decode_str(parts.next()?).decode_utf8().ok()?.into_owned());
    let (host, session, path) = (next()?, next()?, next()?);
    (!host.is_empty() && Path::new(&path).is_absolute()).then(|| (host, session, PathBuf::from(path)))
}

/// A web page in the person's own browser (the desktop's default for it).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_in_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(opener).arg(url).spawn();
}

/// A web page in Emission, Baude's own browser (on its Default profile): the one that has it open, else Emission
/// started with it (beside this app, else its command in ~/.local/bin). Blocks for as long as an open Emission takes
/// to answer (a few seconds at most): call it off the interface's thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_in_emission(url: &str) -> Result<(), String> {
    use crate::emission::{
        profiles::{DEFAULT, call, hand_over, profile_id},
        protocol::{OkReply, OpenRequest},
    };
    if let Some(pid) = profile_id(DEFAULT)
        && hand_over(&pid, &[url.to_owned()])
    {
        // (its window brought to the front, the page in a tab of it)
        let _ = call::<_, OkReply>(&pid, &OpenRequest { op: "show".into(), urls: Vec::new() }, std::time::Duration::from_secs(5));
        return Ok(());
    }
    let beside = std::env::current_exe().ok().and_then(|exe| {
        let gpui = exe.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.contains("gpui"));
        let dir = exe.parent()?.to_path_buf();
        // (the one for this app's frontend first: emission-gpui beside Baude GPUI)
        let names = if gpui { ["emission-gpui", "emission-gtk"] } else { ["emission-gtk", "emission-gpui"] };
        names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
    });
    let installed = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/emission")).filter(|p| p.is_file());
    let exe = beside.or(installed).ok_or_else(|| crate::copy::say("html_links.no_emission", &[]))?;
    std::process::Command::new(exe).arg(url).spawn().map(drop).map_err(|e| e.to_string())
}

/// A path asked for under a served folder (a request's, %-escaped), as a path under it: None if it'd leave it (..),
/// or names nothing.
fn under(root: &Path, asked: &str) -> Option<PathBuf> {
    let asked = asked.split(['?', '#']).next().unwrap_or_default();
    let asked = percent_decode_str(asked).decode_utf8().ok()?;
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in Path::new(asked.as_ref()).components() {
        match part {
            Component::Normal(p) => {
                out.push(p);
                any = true;
            }
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    any.then_some(out)
}

/// What a file is, as a browser's told (Content-Type), by its extension.
fn content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use serve::serve;

#[cfg(not(target_arch = "wasm32"))]
mod serve {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
        sync::{Arc, LazyLock, Mutex},
    };

    use base64::{Engine, engine::general_purpose::STANDARD};
    use baude_wire::{
        Integer,
        types::{File, ReadFile, ReadFileOp},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    use super::{IN_PATH, content_type, under};
    use crate::connection::Client;

    /// The most a page or one of its files is read (larger: refused).
    const MOST: u64 = 64 * 1024 * 1024;
    /// Read through its host this much at a time.
    const CHUNK: u64 = 4 * 1024 * 1024;

    /// A folder served: what reads it (its host's client, the newest one asked with, and the chat that links it) and
    /// where (its port, and the secret its URLs start with: no other program here guesses them).
    struct Served {
        port: u16,
        secret: String,
        reader: Arc<Mutex<(Client, String)>>,
    }

    static SERVED: LazyLock<Mutex<HashMap<(String, PathBuf), Served>>> = LazyLock::new(Mutex::default);

    /// path (an HTML file on host, linked in its chat session) served here: the URL Emission (or any browser here)
    /// opens it at. Its folder is served, everything under it read through client as it's asked for, never above it.
    /// One server per host and folder, kept while the app runs; asked again, its client's the one given.
    pub async fn serve(host: &str, client: Client, session: &str, path: &Path) -> Result<String, String> {
        let root = path.parent().filter(|p| p.is_absolute()).ok_or_else(|| format!("{} isn't a file's path", path.display()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let key = (host.to_owned(), root.to_path_buf());
        let link = |port: u16, secret: &str| {
            format!("http://127.0.0.1:{port}/{secret}/{}", percent_encoding::utf8_percent_encode(&name, IN_PATH))
        };
        if let Some(served) = SERVED.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            *served.reader.lock().unwrap_or_else(|e| e.into_inner()) = (client, session.to_owned());
            return Ok(link(served.port, &served.secret));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let secret = uuid::Uuid::new_v4().simple().to_string();
        let reader = Arc::new(Mutex::new((client.clone(), session.to_owned())));
        // (served meanwhile, by a click as quick as this one: that one's kept, this listener dropped)
        let mut served = SERVED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(served) = served.get(&key) {
            *served.reader.lock().unwrap_or_else(|e| e.into_inner()) = (client, session.to_owned());
            return Ok(link(served.port, &served.secret));
        }
        let (root, prefix, readers) = (root.to_path_buf(), format!("/{secret}/"), Arc::clone(&reader));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (root, prefix, reader) = (root.clone(), prefix.clone(), Arc::clone(&readers));
                tokio::spawn(async move {
                    let _ = answer(stream, &root, &prefix, &reader).await;
                });
            }
        });
        let url = link(port, &secret);
        served.insert(key, Served { port, secret, reader });
        Ok(url)
    }

    /// One request answered: the file it asks for under root, read through the host, or why not.
    async fn answer(mut stream: TcpStream, root: &Path, prefix: &str, reader: &Mutex<(Client, String)>) -> std::io::Result<()> {
        let mut head = Vec::new();
        let mut buf = [0u8; 4096];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buf).await?;
            if n == 0 || head.len() > 64 * 1024 {
                return Ok(());
            }
            head.extend_from_slice(&buf[..n]);
        }
        let head = String::from_utf8_lossy(&head);
        let mut first = head.lines().next().unwrap_or_default().split_whitespace();
        let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        if method != "GET" && method != "HEAD" {
            return reply(&mut stream, "405 Method Not Allowed", "text/plain", b"GET only", false).await;
        }
        let Some(path) = target.strip_prefix(prefix).and_then(|rest| under(root, rest)) else {
            return reply(&mut stream, "404 Not Found", "text/plain", b"Not here", false).await;
        };
        let (client, session) = reader.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match read(&client, &session, &path).await {
            Ok(data) => reply(&mut stream, "200 OK", content_type(&path), &data, method == "HEAD").await,
            Err(why) => reply(&mut stream, "404 Not Found", "text/plain; charset=utf-8", why.as_bytes(), false).await,
        }
    }

    async fn reply(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8], head_only: bool) -> std::io::Result<()> {
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).await?;
        if !head_only {
            stream.write_all(body).await?;
        }
        stream.shutdown().await
    }

    /// A file on the host, whole (read_file, a chunk at a time), or why it can't be.
    async fn read(client: &Client, session: &str, path: &Path) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        loop {
            let ask = ReadFile {
                op: ReadFileOp::Value,
                req: None,
                trace: None,
                path: Some(path.to_string_lossy().into_owned()),
                limit: Some(Integer::from(CHUNK as i64)),
                offset: Some(Integer::from(data.len() as i64)),
                session: (!session.is_empty()).then(|| session.to_owned()),
            };
            let got: File = client.call(&ask).await.map_err(|e| e.to_string())?;
            if let Some(why) = got.error {
                return Err(why);
            }
            let chunk = STANDARD.decode(got.data.as_deref().unwrap_or_default()).map_err(|e| e.to_string())?;
            let size = got.size.as_ref().and_then(|n| n.as_i64()).unwrap_or(0).max(0) as u64;
            if size > MOST {
                return Err(format!("{} is too big to open here", path.display()));
            }
            let read = chunk.len();
            data.extend_from_slice(&chunk);
            if read == 0 || data.len() as u64 >= size || got.truncated != Some(true) && read < CHUNK as usize {
                return Ok(data);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_paths_and_their_urls() {
        assert!(is_html("/a/Report.HTML") && is_html("x/index.htm") && !is_html("/a/b.md") && !is_html("/a/html"));
        assert_eq!(file_url("/a b/r#1.html"), "file:///a%20b/r%231.html");
    }

    #[test]
    fn remote_hrefs_read_back() {
        let href = remote_href("host:1", "s-1", "/srv/a b/x.html");
        assert!(!href[REMOTE.len()..].contains(' '));
        assert_eq!(parse_remote_href(&href), Some(("host:1".into(), "s-1".into(), PathBuf::from("/srv/a b/x.html"))));
        assert_eq!(parse_remote_href("file:///x.html"), None);
    }

    #[test]
    fn served_paths_stay_under_their_folder() {
        let root = Path::new("/srv/site");
        assert_eq!(under(root, "css/a%20b.css?v=1"), Some(PathBuf::from("/srv/site/css/a b.css")));
        assert_eq!(under(root, "index.html#top"), Some(PathBuf::from("/srv/site/index.html")));
        assert_eq!(under(root, "../etc/passwd"), None);
        assert_eq!(under(root, "a/%2e%2e/%2e%2e/etc/passwd"), None);
        assert_eq!(under(root, ""), None);
        assert_eq!(content_type(Path::new("a.CSS")), "text/css; charset=utf-8");
    }
}
