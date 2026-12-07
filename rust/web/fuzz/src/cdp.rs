//! Headless Chrome, driven over its DevTools protocol (JSON over a WebSocket): a page to load, run script in,
//! size, emulate light or dark in, and screenshot. Console errors and uncaught exceptions are collected, so a
//! walk can say nothing blew up.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

pub struct Chrome {
    _process: Child,
    _profile: tempfile::TempDir,
    outgoing: mpsc::Sender<String>,
    waiting: Waiting,
    next: AtomicU64,
    session: Mutex<Option<String>>,
    /// What the page said went wrong: console errors, uncaught exceptions, a Rust panic's message.
    pub problems: Arc<Mutex<Vec<String>>>,
}

/// Chrome on this machine: $BAUDE_CHROME, else where macOS or Linux keeps it.
fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("BAUDE_CHROME") {
        return path.into();
    }
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|path| path.exists())
    .unwrap_or_else(|| "chromium".into())
}

impl Chrome {
    pub async fn launch() -> Result<Self, String> {
        let profile = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut process = Command::new(binary())
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-gpu",
                "--hide-scrollbars",
                "--force-device-scale-factor=1",
                "--font-render-hinting=none",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("starting Chrome: {e}"))?;
        let mut lines = BufReader::new(process.stderr.take().expect("piped")).lines();
        let address = tokio::time::timeout(Duration::from_secs(20), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(url) = line.strip_prefix("DevTools listening on ") {
                    return Some(url.trim().to_owned());
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
        .ok_or("Chrome didn't say where its DevTools are")?;
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        let (socket, _) = connect_async(&address).await.map_err(|e| e.to_string())?;
        let (mut tx, mut rx) = socket.split();
        let (outgoing, mut queue) = mpsc::channel::<String>(64);
        tokio::spawn(async move {
            while let Some(line) = queue.recv().await {
                if tx.send(Message::Text(line.into())).await.is_err() {
                    break;
                }
            }
        });
        let waiting = Waiting::default();
        let problems = Arc::new(Mutex::new(Vec::new()));
        let (w, p) = (Arc::clone(&waiting), Arc::clone(&problems));
        tokio::spawn(async move {
            while let Some(Ok(Message::Text(text))) = rx.next().await {
                let message: Value = serde_json::from_str(&text).unwrap_or_default();
                if let Some(id) = message["id"].as_u64() {
                    if let Some(reply) = w.lock().unwrap().remove(&id) {
                        let _ = reply.send(message);
                    }
                    continue;
                }
                let params = &message["params"];
                let problem = match message["method"].as_str() {
                    Some("Runtime.exceptionThrown") => {
                        Some(params["exceptionDetails"]["exception"]["description"].to_string())
                    }
                    Some("Runtime.consoleAPICalled") if params["type"] == "error" => Some(
                        params["args"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|arg| {
                                arg["value"]
                                    .as_str()
                                    .map_or_else(|| arg.to_string(), str::to_owned)
                            })
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                    Some("Log.entryAdded") if params["entry"]["level"] == "error" => Some(
                        params["entry"]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                    ),
                    _ => None,
                };
                if let Some(problem) = problem {
                    p.lock().unwrap().push(problem);
                }
            }
        });
        let chrome = Self {
            _process: process,
            _profile: profile,
            outgoing,
            waiting,
            next: AtomicU64::new(1),
            session: Mutex::new(None),
            problems,
        };
        let targets = chrome.call("Target.getTargets", json!({})).await?;
        let page = targets["targetInfos"]
            .as_array()
            .and_then(|targets| targets.iter().find(|t| t["type"] == "page"))
            .and_then(|t| t["targetId"].as_str())
            .ok_or("Chrome has no page")?
            .to_owned();
        let attached = chrome
            .call(
                "Target.attachToTarget",
                json!({"targetId": page, "flatten": true}),
            )
            .await?;
        *chrome.session.lock().unwrap() = attached["sessionId"].as_str().map(str::to_owned);
        for domain in ["Page.enable", "Runtime.enable", "Log.enable"] {
            chrome.call(domain, json!({})).await?;
        }
        Ok(chrome)
    }

    /// One protocol call on the page (or the browser, before a page is attached), and its result.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = self.session.lock().unwrap().clone() {
            message["sessionId"] = json!(session);
        }
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        self.outgoing
            .send(message.to_string())
            .await
            .map_err(|_| "Chrome has gone".to_owned())?;
        let reply = tokio::time::timeout(Duration::from_secs(30), rx)
            .await
            .map_err(|_| format!("{method}: no answer"))?
            .map_err(|_| "Chrome has gone".to_owned())?;
        if let Some(error) = reply.get("error") {
            return Err(format!("{method}: {error}"));
        }
        Ok(reply["result"].clone())
    }

    /// Runs script in the page, awaiting a promise it gives back, and its value.
    pub async fn eval(&self, script: &str) -> Result<Value, String> {
        let result = self
            .call(
                "Runtime.evaluate",
                json!({"expression": script, "awaitPromise": true, "returnByValue": true}),
            )
            .await?;
        if let Some(details) = result.get("exceptionDetails") {
            return Err(format!(
                "script failed: {}",
                details["exception"]["description"]
            ));
        }
        Ok(result["result"]["value"].clone())
    }

    /// Waits until script gives back something truthy, ten seconds at most.
    pub async fn wait_for(&self, script: &str, what: &str) -> Result<(), String> {
        self.wait_longer(script, what, 200).await
    }

    /// Waits until script gives back something truthy, for this many 50 ms tries.
    pub async fn wait_longer(&self, script: &str, what: &str, tries: usize) -> Result<(), String> {
        for _ in 0..tries {
            if self.eval(script).await?.as_bool() == Some(true) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(format!("timed out waiting for {what}"))
    }

    pub async fn navigate(&self, url: &str) -> Result<(), String> {
        self.call("Page.navigate", json!({"url": url})).await?;
        self.wait_for("document.readyState === 'complete'", "the page to load")
            .await
    }

    /// The viewport at this size, light or dark, with a phone's touch and scale when mobile.
    pub async fn emulate(
        &self,
        width: u32,
        height: u32,
        dark: bool,
        mobile: bool,
    ) -> Result<(), String> {
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": mobile}),
        )
        .await?;
        self.call(
            "Emulation.setEmulatedMedia",
            json!({"features": [{"name": "prefers-color-scheme", "value": if dark { "dark" } else { "light" }}]}),
        )
        .await?;
        Ok(())
    }

    pub async fn screenshot(&self, path: &Path) -> Result<(), String> {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let shot = self
            .call("Page.captureScreenshot", json!({"format": "png"}))
            .await?;
        let bytes = STANDARD
            .decode(shot["data"].as_str().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }

    pub fn take_problems(&self) -> Vec<String> {
        std::mem::take(&mut self.problems.lock().unwrap())
    }
}
