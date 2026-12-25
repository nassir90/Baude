//! Walks Baude for the Web's pages in headless Chrome against a real host behind a real server: signing in, the
//! sessions list, a chat, a long chat streaming in, at desktop and phone width, light and dark. At each page it
//! screenshots, runs axe-core's accessibility checks, and clicks and types at random, and fails if the page
//! logged an error, panicked or broke an accessibility rule.
//!
//!     web/build.sh && cargo run -p baude-web-fuzz -- --out /tmp/web-shots
//!
//! axe-core is fetched once from npm (a pinned version, checked against its hash) into the target folder.

mod bar;
mod cards;
mod cdp;
mod files;
mod rig;

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use cdp::Chrome;
use serde_json::{Value, json};

const AXE_VERSION: &str = "4.10.3";
const AXE_SHA256: &str = "880970c081707360e64f34cea25ff91892f5bc95675b0776925b9709dd8a68bb";

struct Walk<'a> {
    chrome: &'a Chrome,
    out: &'a Path,
    axe: &'a str,
    name: String,
    failures: Vec<String>,
    seed: u64,
}

impl Walk<'_> {
    async fn shot(&mut self, page: &str) {
        let path = self.out.join(format!("{page}-{}.png", self.name));
        if let Err(error) = self.chrome.screenshot(&path).await {
            self.failures
                .push(format!("{page} {}: screenshot: {error}", self.name));
        }
    }

    /// axe-core's rules on the page as it is; each violation is a failure.
    async fn check(&mut self, page: &str) {
        let script = format!(
            "(async () => {{ if (!window.axe) {{ {} }} const r = await axe.run(document, {{resultTypes: ['violations']}});
              return r.violations.map(v => ({{id: v.id, impact: v.impact, nodes: v.nodes.map(n => n.target.join(' ')).slice(0, 3)}})); }})()",
            self.axe
        );
        match self.chrome.eval(&script).await {
            Ok(Value::Array(violations)) => {
                for violation in violations {
                    self.failures
                        .push(format!("{page} {}: axe {violation}", self.name));
                }
            }
            Ok(other) => self
                .failures
                .push(format!("{page} {}: axe gave {other}", self.name)),
            Err(error) => self
                .failures
                .push(format!("{page} {}: axe: {error}", self.name)),
        }
        self.problems(page);
    }

    fn problems(&mut self, page: &str) {
        for problem in self.chrome.take_problems() {
            self.failures
                .push(format!("{page} {}: the page said {problem}", self.name));
        }
    }

    fn random(&mut self) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }

    /// Clicks and keys at random among what's on screen (sign-out aside), then checks nothing went wrong.
    async fn fuzz(&mut self, page: &str, steps: usize) {
        for _ in 0..steps {
            let pick = self.random() % 1000;
            let key = ["Tab", "Enter", "Escape", "ArrowDown", " "][(self.random() % 5) as usize];
            let script = format!(
                "(() => {{ const all = [...document.querySelectorAll('button, a[href], input, textarea, [tabindex]')]
                    .filter(e => e.offsetParent !== null && !/Sign out/.test(e.textContent));
                  if (!all.length) return 0; const e = all[{pick} % all.length];
                  if ({pick} % 3 == 0) {{ e.focus(); e.dispatchEvent(new KeyboardEvent('keydown', {{key: '{key}', bubbles: true}})); }}
                  else if (e.tagName == 'INPUT' || e.tagName == 'TEXTAREA') {{ e.focus(); e.value += 'x'; e.dispatchEvent(new Event('input', {{bubbles: true}})); }}
                  else e.click();
                  return all.length; }})()"
            );
            if let Err(error) = self.chrome.eval(&script).await {
                self.failures
                    .push(format!("{page} {}: fuzz: {error}", self.name));
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
        self.problems(page);
    }

    async fn step(&mut self, what: &str, result: Result<(), String>) -> bool {
        if let Err(error) = result {
            let shot = format!("failed-{}", what.replace(' ', "-"));
            self.shot(&shot).await;
            self.failures.push(format!("{what} {}: {error} (the page: {shot}-{}.png)", self.name, self.name));
            self.problems(what);
            return false;
        }
        true
    }
}

fn click_text(text: &str) -> String {
    format!(
        "(() => {{ const e = [...document.querySelectorAll('button')].find(b => b.textContent.trim() == {}); if (e) e.click(); return !!e; }})()",
        json!(text)
    )
}

async fn axe_source(cache: &Path) -> Result<String, String> {
    let file = cache.join(format!("axe-{AXE_VERSION}.min.js"));
    if !file.exists() {
        std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
        let url = format!("https://registry.npmjs.org/axe-core/-/axe-core-{AXE_VERSION}.tgz");
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "curl -fsSL '{url}' | tar -xzO package/axe.min.js > '{}'",
                file.display()
            ))
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            let _ = std::fs::remove_file(&file);
            return Err(format!("couldn't fetch axe-core {AXE_VERSION}"));
        }
    }
    let source = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(source.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.starts_with(AXE_SHA256) {
        let _ = std::fs::remove_file(&file);
        return Err(format!(
            "axe-core {AXE_VERSION} isn't the file pinned: its hash is {}",
            digest.split(' ').next().unwrap_or("")
        ));
    }
    Ok(source)
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("fixtures") {
        // The fixture chats alone, for the desktop app to open.
        let dir = args
            .nth(1)
            .map(PathBuf::from)
            .unwrap_or_else(|| "web-fixtures".into());
        let made = rig::write_chats(
            &dir.join("claude-config"),
            &dir.join("home"),
            &dir.join("kept"),
            1500,
        );
        return if made.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let mut out = PathBuf::from("web-shots");
    let mut long_turns = 1500;
    let (mut web, mut only_cards, mut only_files, mut only_bar) = (None, false, false, false);
    let mut at = None::<String>;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            // (another build of the page, to picture beside this one; only the chat's cards, what's sent, or the
            // left bar, walked)
            "--web" => web = args.next().map(PathBuf::from),
            "--cards" => only_cards = true,
            "--files" => only_files = true,
            "--bar" => only_bar = true,
            // (one of the four walks alone: desktop-light, phone-dark…)
            "--at" => at = args.next(),
            "--out" => out = args.next().map(PathBuf::from).unwrap_or(out),
            "--long" => {
                long_turns = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(long_turns)
            }
            _ => {}
        }
    }
    std::fs::create_dir_all(&out).expect("the output folder");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let web = web.unwrap_or_else(|| manifest.join("../dist"));
    if !web.join("baude_bg.wasm").exists() {
        eprintln!("build Baude for the Web first: web/build.sh");
        return ExitCode::FAILURE;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| manifest.join("../../target"), PathBuf::from);
    let axe = match axe_source(&target.join("web-fuzz")).await {
        Ok(axe) => axe,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let rig = match rig::Rig::start(&web, long_turns).await {
        Ok(rig) => rig,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    match rig::probe(&rig.url).await {
        Ok(chats) => eprintln!("the host lists {chats} chats through the server"),
        Err(error) => eprintln!("the host through the server: {error}"),
    }
    let chrome = match Chrome::launch().await {
        Ok(chrome) => chrome,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mut failures = Vec::new();
    let mut report = Vec::new();
    for (name, width, height, mobile) in [("desktop", 1250, 760, false), ("phone", 390, 844, true)]
    {
        for dark in [false, true] {
            let name = format!("{name}-{}", if dark { "dark" } else { "light" });
            if at.as_ref().is_some_and(|at| *at != name) {
                continue;
            }
            let mut walk = Walk {
                chrome: &chrome,
                out: &out,
                axe: &axe,
                name,
                failures: Vec::new(),
                seed: 0x9e3779b97f4a7c15 ^ width as u64 ^ dark as u64,
            };
            let _ = chrome.call("Network.clearBrowserCookies", json!({})).await;
            if let Err(error) = rig.reseed().await {
                failures.push(format!("{}: the Inbox's fixtures: {error}", walk.name));
            }
            let ok = walk
                .step("emulate", chrome.emulate(width, height, dark, mobile).await)
                .await
                && walk.step("load", chrome.navigate(&rig.url).await).await
                && walk
                    .step(
                        "sign-in page",
                        chrome
                            .wait_for(
                                "!!document.querySelector('form.sign-in-card')",
                                "the sign-in form",
                            )
                            .await,
                    )
                    .await;
            if !ok {
                failures.extend(walk.failures);
                continue;
            }
            walk.shot("sign-in").await;
            walk.check("sign-in").await;
            let sign_in = format!(
                "(() => {{ const set = (n, v) => {{ const e = document.querySelector(`input[name=${{n}}]`); e.value = v; e.dispatchEvent(new Event('input', {{bubbles: true}})); }};
                   set('username', {}); set('password', {}); document.querySelector('form.sign-in-card button[type=submit]').click(); return true; }})()",
                json!(rig::ACCOUNT), json!(rig::PASSWORD)
            );
            let _ = chrome.eval(&sign_in).await;
            if walk
                .step(
                    "sessions",
                    chrome
                        .wait_for(
                            "document.querySelectorAll('.chat-row').length >= 4",
                            "the fixture chats",
                        )
                        .await,
                )
                .await
            {
                walk.shot("sessions").await;
                walk.check("sessions").await;
                let search = "(v) => { const e = document.querySelector('.sidebar-top > .search-entry input'); e.value = v; e.dispatchEvent(new Event('input', {bubbles: true})); return true; }";
                let _ = chrome.eval(&format!("({search})('checkout')")).await;
                if walk
                    .step(
                        "search",
                        chrome
                            .wait_for(
                                "!!document.querySelector('.sidebar-list mark.find-match')",
                                "the search's match shaded",
                            )
                            .await,
                    )
                    .await
                {
                    walk.shot("sessions-search").await;
                    walk.check("sessions-search").await;
                }
                let _ = chrome.eval(&format!("({search})('')")).await;
            }
            if only_files {
                report.extend(files::walk(&mut walk, &rig, mobile).await);
                failures.extend(walk.failures);
                continue;
            }
            if only_bar {
                bar::walk(&mut walk, &rig, mobile).await;
                walk.problems("bar");
                failures.extend(walk.failures);
                continue;
            }
            if only_cards {
                cards::walk(&mut walk, &rig, mobile).await;
                walk.problems("cards");
                failures.extend(walk.failures);
                continue;
            }
            // The Inbox: the fixture asks, Queued and Dismissed, Pending's chat waiting on Bash.
            let _ = chrome.eval("[...document.querySelectorAll('.sidebar-action')].find(b => b.textContent.includes('Inbox'))?.click()").await;
            if walk
                .step(
                    "inbox",
                    chrome
                        .wait_for(
                            "document.querySelectorAll('.ask-card').length >= 2",
                            "the Inbox's asks",
                        )
                        .await,
                )
                .await
            {
                walk.shot("inbox").await;
                walk.check("inbox").await;
                let _ = chrome
                    .eval("document.querySelector('.inbox-top .filter-button')?.click()")
                    .await;
                if walk
                    .step(
                        "bots filter",
                        chrome
                            .wait_for(
                                "!!document.querySelector('.filter-menu:not([hidden]) li')",
                                "the Bots filter's list",
                            )
                            .await,
                    )
                    .await
                {
                    let _ = chrome.eval("document.querySelector('.filter-menu:not([hidden]) li button')?.click()").await;
                    walk.shot("inbox-filter").await;
                    walk.check("inbox-filter").await;
                    let _ = chrome.eval("document.querySelector('.filter-menu:not([hidden]) li button')?.click()").await;
                    let _ = chrome
                        .eval("document.querySelector('.inbox-top .filter-button')?.click()")
                        .await;
                }
                let _ = chrome.eval("(() => { const l = document.querySelector('.inbox-list'); l.scrollTop = l.scrollHeight; return true; })()").await;
                walk.shot("inbox-groups").await;
                let _ = chrome.eval("(() => { document.querySelector('.inbox-list').scrollTop = 0; return true; })()").await;
                // An ask opened in its tab: its History, its box.
                if walk
                    .step(
                        "pictures",
                        chrome
                            .wait_for(
                                "document.querySelectorAll('.ask-picture img').length >= 2",
                                "an ask's pictures",
                            )
                            .await,
                    )
                    .await
                {
                    walk.shot("inbox-pictures").await;
                    let _ = chrome
                        .eval("document.querySelector('.ask-picture .picture-button')?.click()")
                        .await;
                    if walk
                        .step(
                            "large view",
                            chrome
                                .wait_for(
                                    "!!document.querySelector('.lightbox img')",
                                    "the large view",
                                )
                                .await,
                        )
                        .await
                    {
                        walk.shot("lightbox").await;
                        walk.check("lightbox").await;
                        let _ = chrome.eval("document.querySelector('.lightbox')?.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}))").await;
                    }
                    let _ = chrome.eval(&click_text("Pictures")).await;
                    if walk
                        .step(
                            "gallery",
                            chrome
                                .wait_for(
                                    "document.querySelectorAll('.gallery-tile img').length >= 1",
                                    "the Inbox's pictures",
                                )
                                .await,
                        )
                        .await
                    {
                        walk.shot("gallery").await;
                        walk.check("gallery").await;
                    }
                    let _ = chrome.eval(&click_text("Asks")).await;
                }
                let _ = chrome
                    .eval("[...document.querySelectorAll('.ask-title .link-button')].find(b => b.textContent.includes('card terminal'))?.click()")
                    .await;
                if walk
                    .step(
                        "ask",
                        chrome
                            .wait_for("!!document.querySelector('.ask-page')", "the ask's tab")
                            .await,
                    )
                    .await
                {
                    let _ = chrome
                        .eval("document.querySelector('.ask-thread .ask-more')?.click()")
                        .await;
                    walk.shot("ask").await;
                    walk.check("ask").await;
                    // What's typed in its box is kept by its host: a reload puts the window back as it was, the
                    // Inbox with this ask's tab open, and the words back in its box.
                    let typed = format!("a draft from {}", walk.name);
                    let _ = chrome
                        .eval(&format!("(() => {{ const t = document.querySelector('.ask-page textarea'); t.value = {};
                            t.dispatchEvent(new Event('input', {{bubbles: true}})); return true; }})()", json!(typed)))
                        .await;
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    let _ = chrome.navigate(&rig.url).await;
                    let back = chrome
                        .wait_for(
                            "!!document.querySelector('.ask-page')",
                            "the ask's tab after a reload",
                        )
                        .await;
                    if walk.step("reload", back).await {
                        let kept = chrome
                            .wait_for(
                                &format!(
                                    "document.querySelector('.ask-page textarea')?.value == {}",
                                    json!(typed)
                                ),
                                "the box's draft after a reload",
                            )
                            .await;
                        walk.step("draft", kept).await;
                        // Sent from its box: written back to it, and its tab closes.
                        let _ = chrome
                            .eval("(() => { const t = document.querySelector('.ask-page textarea'); t.value = 'What about refunds on the bank terminal?';
                                t.dispatchEvent(new Event('input', {bubbles: true})); document.querySelector('.ask-page .send').click(); return true; })()")
                            .await;
                        let closed = chrome
                            .wait_for(
                                "!document.querySelector('.ask-page')",
                                "the ask's tab closing once sent",
                            )
                            .await;
                        walk.step("ask send", closed).await;
                        let _ = chrome
                            .eval("(() => { const t = document.querySelector('.ask-page textarea'); t.value = '';
                                t.dispatchEvent(new Event('input', {bubbles: true})); return true; })()")
                            .await;
                        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                    }
                    let _ = chrome
                        .eval("document.querySelector('.tab.pinned')?.click()")
                        .await;
                }
            }
            if mobile {
                let _ = chrome
                    .eval("document.querySelector('.headerbar .start button')?.click()")
                    .await;
            }
            // A chat's own ask under its call, with Reply; replying puts its line over the box.
            let _ = chrome.eval(&click_text("Fix the checkout total")).await;
            if walk
                .step(
                    "ask in chat",
                    chrome
                        .wait_for(
                            "!!document.querySelector('.ask-in-chat')",
                            "the chat's own ask",
                        )
                        .await,
                )
                .await
            {
                let _ = chrome
                    .eval("document.querySelector('.ask-in-chat .ask-reply')?.click()")
                    .await;
                let _ = chrome
                    .wait_for(
                        "!document.querySelector('.reply-bar').hidden",
                        "the reply line",
                    )
                    .await;
                walk.shot("ask-in-chat").await;
                walk.check("ask-in-chat").await;
            }
            if mobile {
                let _ = chrome
                    .eval("document.querySelector('.headerbar .start button')?.click()")
                    .await;
            }
            let _ = chrome.eval(&click_text("list the files")).await;
            if walk
                .step(
                    "chat",
                    chrome
                        .wait_for(
                            "!!document.querySelector('.tool-card')",
                            "the chat's tool card",
                        )
                        .await,
                )
                .await
            {
                walk.shot("chat").await;
                walk.check("chat").await;
                // The box's list keys: Enter goes on with a list, Tab moves its item in a level.
                let keys = chrome
                    .eval("(() => { const t = document.querySelector('.composer textarea'); t.focus(); t.value = '- one';
                        t.dispatchEvent(new Event('input', {bubbles: true})); t.setSelectionRange(5, 5);
                        t.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', bubbles: true, cancelable: true}));
                        t.dispatchEvent(new KeyboardEvent('keydown', {key: 'Tab', bubbles: true, cancelable: true}));
                        const v = t.value; t.value = ''; t.dispatchEvent(new Event('input', {bubbles: true})); return v; })()")
                    .await
                    .unwrap_or_default();
                if keys != json!("- one\n  - ") {
                    walk.failures
                        .push(format!("composer {}: the list keys made {keys}", walk.name));
                }
                let _ = chrome
                    .eval("document.querySelector('.tool-toggle')?.click()")
                    .await;
                walk.shot("chat-command").await;
            }
            if mobile {
                let _ = chrome
                    .eval("document.querySelector('.headerbar .start button')?.click()")
                    .await;
            }
            cards::walk(&mut walk, &rig, mobile).await;
            report.extend(files::walk(&mut walk, &rig, mobile).await);
            if mobile {
                let _ = chrome
                    .eval("document.querySelector('.headerbar .start button')?.click()")
                    .await;
            }
            // The long chat: how long until all of it is drawn, and how smooth scrolling it is.
            let started = Instant::now();
            let _ = chrome.eval(&click_text("Long chat")).await;
            let expected = long_turns * 3;
            let drawn = chrome
                .wait_for(
                    &format!(
                        "document.querySelectorAll('.chat-column .message').length >= {expected}"
                    ),
                    "the long chat",
                )
                .await;
            if walk.step("long chat", drawn).await {
                let took = started.elapsed();
                let frames = chrome
                    .eval("(async () => { const s = document.querySelector('.chat-scroll'); const times = []; let last = performance.now();
                        for (let i = 0; i < 60; i++) { s.scrollTop = Math.random() * s.scrollHeight; await new Promise(r => requestAnimationFrame(r));
                        const now = performance.now(); times.push(now - last); last = now; } times.sort((a, b) => a - b);
                        return {median: times[30], worst: times[59]}; })()")
                    .await
                    .unwrap_or_default();
                report.push(json!({"walk": walk.name, "long_chat_messages": expected, "drawn_ms": took.as_millis(), "scroll_frame_ms": frames}));
                // Streaming in: a turn of the host's claude streaming STEPS (a message and a Bash call each) into
                // the open long chat, sent from the composer; how long until the last is drawn, and the frames meanwhile.
                // (counted from the last run alone: a selector over every message would cost the page more than it
                // measures)
                let count = "((r) => (r.length - 1) * 64 + (r.length ? r[r.length - 1].childElementCount : 0))(document.querySelector('.chat-column').children)";
                let before = chrome
                    .eval(count)
                    .await
                    .unwrap_or_default()
                    .as_u64()
                    .unwrap_or(0);
                let _ = chrome.eval("(() => { window.__frames = []; let last = performance.now();
                    const tick = now => { window.__frames.push(now - last); last = now; if (window.__frames.length < 100000) requestAnimationFrame(tick); };
                    requestAnimationFrame(tick); return true; })()").await;
                // Light walks watch the end as it grows; dark ones scroll up first, and the message in view must stay put.
                let anchor = "(() => { const s = document.querySelector('.chat-scroll').getBoundingClientRect();
                    const m = [...document.querySelectorAll('.chat-column .message')].find(e => e.getBoundingClientRect().top >= s.top);
                    return m ? [m.dataset.at || '', Math.round(m.getBoundingClientRect().top)] : null; })()";
                if dark {
                    let _ = chrome.eval("(() => { const s = document.querySelector('.chat-scroll'); s.scrollTop -= 1500; return s.scrollTop; })()").await;
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
                let _ = chrome.eval("document.querySelectorAll('.chat-column .message').forEach((e, i) => e.dataset.at = i)").await;
                let held = chrome.eval(anchor).await.unwrap_or_default();
                if let Ok(rate) = std::env::var("BAUDE_FUZZ_CPU_THROTTLE") {
                    let _ = chrome
                        .call(
                            "Emulation.setCPUThrottlingRate",
                            json!({"rate": rate.parse::<f64>().unwrap_or(1.0)}),
                        )
                        .await;
                }
                let profiling = std::env::var("BAUDE_FUZZ_PROFILE").is_ok() && !dark && !mobile;
                if profiling {
                    let _ = chrome.call("Profiler.enable", json!({})).await;
                    let _ = chrome
                        .call("Profiler.setSamplingInterval", json!({"interval": 200}))
                        .await;
                    let _ = chrome.call("Profiler.start", json!({})).await;
                }
                let streamed = std::time::Instant::now();
                let _ = chrome.eval("(() => { const t = document.querySelector('.composer textarea'); t.value = 'STEPS';
                    t.dispatchEvent(new Event('input', {bubbles: true})); document.querySelector('.composer .send').click(); return true; })()").await;
                let caught_up = chrome
                    .wait_longer(
                        &format!("{count} >= {}", before + 2 * rig::STEPS as u64),
                        "the streamed steps",
                        1600,
                    )
                    .await;
                let took = streamed.elapsed();
                if profiling && let Ok(profile) = chrome.call("Profiler.stop", json!({})).await {
                    // Self time by function, the heaviest first.
                    let nodes = profile["profile"]["nodes"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let mut hits: std::collections::HashMap<String, u64> = Default::default();
                    for node in &nodes {
                        let name = node["callFrame"]["functionName"]
                            .as_str()
                            .unwrap_or("")
                            .to_owned();
                        let name = if name.is_empty() {
                            node["callFrame"]["url"].as_str().unwrap_or("?").to_owned()
                        } else {
                            name
                        };
                        *hits.entry(name).or_default() += node["hitCount"].as_u64().unwrap_or(0);
                    }
                    let mut hits: Vec<_> = hits.into_iter().collect();
                    hits.sort_by(|a, b| b.1.cmp(&a.1));
                    let top: Vec<String> = hits
                        .iter()
                        .take(40)
                        .map(|(n, h)| format!("{h:6} {n}"))
                        .collect();
                    std::fs::write(out.join("profile.txt"), top.join("\n")).ok();
                }
                let _ = chrome
                    .call("Emulation.setCPUThrottlingRate", json!({"rate": 1}))
                    .await;
                let stream_frames = chrome
                    .eval("(() => { const t = window.__frames.slice(1).sort((a, b) => a - b); window.__frames = [1e9];
                        return {frames: t.length, median: t[t.length >> 1], p95: t[Math.floor(t.length * 0.95)], worst: t[t.length - 1]}; })()")
                    .await
                    .unwrap_or_default();
                if caught_up.is_ok()
                    && let Err(error) = chrome
                        .wait_for(
                            "!document.querySelector('.chat-column .spinner')",
                            "every tool card's output",
                        )
                        .await
                {
                    walk.failures
                        .push(format!("streaming {}: {error}", walk.name));
                }
                let now = chrome.eval(anchor).await.unwrap_or_default();
                let at_end = chrome
                    .eval("(() => { const s = document.querySelector('.chat-scroll'); return Math.abs(s.scrollTop) < 4; })()")
                    .await
                    .unwrap_or_default();
                if dark && now != held {
                    walk.failures.push(format!(
                        "streaming {}: the message in view moved from {held} to {now}",
                        walk.name
                    ));
                }
                if !dark && at_end != json!(true) {
                    walk.failures.push(format!(
                        "streaming {}: the chat didn't stay at its end",
                        walk.name
                    ));
                }
                if walk.step("streaming", caught_up).await {
                    report.push(json!({"walk": walk.name, "streamed_steps": rig::STEPS, "all_drawn_ms": took.as_millis(), "frame_ms_while_streaming": stream_frames}));
                }
                walk.shot("long-chat").await;
                walk.problems("long chat");
            }
            walk.fuzz("fuzz", 40).await;
            walk.shot("after-fuzz").await;
            // Signed out and in again: the window that went leaves nothing behind to sign the new one out.
            let _ = chrome.eval("(() => { document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}));
                const b = [...document.querySelectorAll('button')].find(b => b.textContent.trim() == 'Sign out'); if (b) b.click(); return !!b; })()").await;
            let again = chrome
                .wait_for(
                    "!!document.querySelector('form.sign-in-card')",
                    "the sign-in after signing out",
                )
                .await;
            if walk.step("sign out", again).await {
                let _ = chrome.eval(&sign_in).await;
                let back = chrome
                    .wait_for(
                        "document.querySelectorAll('.chat-row').length >= 4",
                        "the chats after signing in again",
                    )
                    .await;
                if walk.step("sign in again", back).await {
                    tokio::time::sleep(std::time::Duration::from_secs(8)).await;
                    let still = chrome
                        .eval("!document.querySelector('form.sign-in-card')")
                        .await
                        .unwrap_or_default();
                    if still != json!(true) {
                        walk.failures.push(format!(
                            "sign in again {}: signed out again by itself",
                            walk.name
                        ));
                    }
                }
            }
            walk.problems("sign out and in");
            failures.extend(walk.failures);
        }
    }
    let summary = json!({"failures": failures, "measured": report});
    std::fs::write(
        out.join("report.json"),
        serde_json::to_string_pretty(&summary).unwrap_or_default(),
    )
    .ok();
    println!(
        "{}",
        serde_json::to_string_pretty(&summary).unwrap_or_default()
    );
    drop(rig);
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
