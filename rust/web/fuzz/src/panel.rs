//! The side panel walked: opened and shut from the header and by its keys, its pages picked, its edge dragged; what a
//! chat runs in the background followed there, stopped, and folded away; the artifacts it published.

use std::time::Duration;

use serde_json::json;

use crate::{Walk, click_text, rig};

pub const CHAT: &str = "0b1c2d3e-0000-4000-8000-000000000006";
pub const TITLE: &str = "Fix the storefront";

/// The chat's transcript: three artifacts, one of them published twice, and one only linked.
pub fn transcript(cwd: &str) -> Vec<String> {
    let published = [
        ("receipt.html", "Receipt", "The receipt a customer is sent", "1a2b3c4d", 1),
        ("prices.html", "Prices by country", "", "2b3c4d5e", 1),
        ("receipt.html", "Receipt", "The receipt a customer is sent, the fee on a line of its own", "1a2b3c4d", 2),
    ];
    let mut lines = vec![rig::record("user", 0, CHAT, cwd, json!({"role": "user", "content": "Fix the storefront, and show me the receipt"}))];
    for (at, (file, title, about, id, version)) in published.into_iter().enumerate() {
        let (n, call) = (lines.len(), format!("artifact{at}"));
        let url = format!("https://claude.ai/artifact/{id}-0000-4000-8000-000000000000");
        lines.push(rig::record("assistant", n, CHAT, cwd, json!({"id": format!("p{n}"), "role": "assistant", "model": "claude-opus-5-5", "content": [
            {"type": "tool_use", "id": call, "name": "Artifact", "input": {"file_path": format!("/home/ada/shop/{file}"), "title": title, "description": about}}]})));
        lines.push(rig::record("user", n + 1, CHAT, cwd, json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": call, "is_error": false,
            "content": format!("Published /home/ada/shop/{file} at {url} (Version {version})")}]})));
    }
    lines.push(rig::record("assistant", lines.len(), CHAT, cwd, json!({"id": "last", "role": "assistant", "model": "claude-opus-5-5",
        "content": [{"type": "text", "text": "The receipt has the fee on a line of its own now. The old one is still at https://claude.ai/artifact/3c4d5e6f-0000-4000-8000-000000000000."}]})));
    lines
}

/// A row of the page shown, by its title.
fn row(title: &str) -> String {
    format!("[...document.querySelectorAll('.panel-list .panel-row')].find(r => r.querySelector('.row-press')?.textContent == {})", json!(title))
}

fn button(within: &str, tip: &str) -> String {
    format!("[...({within})?.querySelectorAll('button') ?? []].find(b => (b.title || b.getAttribute('aria-label')) == {})", json!(tip))
}

const WIDTH: &str = "Math.round(document.querySelector('.side-panel').getBoundingClientRect().width)";
const RESTED: &str = "!document.querySelector('.side-panel.moves')";

impl Walk<'_> {
    async fn press(&mut self, what: &str, find: &str) -> bool {
        let pressed = self.chrome.eval(&format!("(() => {{ const e = {find}; if (e) e.click(); return !!e; }})()")).await;
        let found = if pressed == Ok(json!(true)) { Ok(()) } else { Err("it isn't there".to_owned()) };
        self.step(what, found).await
    }

    async fn sees(&mut self, what: &str, script: &str) -> bool {
        let seen = self.chrome.wait_for(script, what).await;
        self.step(what, seen).await
    }

    async fn number(&self, script: &str) -> i64 {
        self.chrome.eval(script).await.unwrap_or_default().as_f64().unwrap_or(-1.) as i64
    }

    /// A key pressed as a person's is: with what's held down, by its place on the keyboard.
    async fn key(&self, key: &str, code: &str, modifiers: u32) {
        for kind in ["rawKeyDown", "keyUp"] {
            let _ = self.chrome.call("Input.dispatchKeyEvent", json!({"type": kind, "key": key, "code": code, "modifiers": modifiers,
                "windowsVirtualKeyCode": match key { "ArrowLeft" => 37, "ArrowRight" => 39, "Enter" => 13, _ => 66 }})).await;
        }
    }

    /// The panel's edge dragged by `by`, let go of only if `drop`.
    async fn drag(&self, by: i64, drop: bool) {
        let edge = self.number("(() => { const r = document.querySelector('.split-edge').getBoundingClientRect(); return r.left + r.width / 2; })()").await;
        let mouse = |kind: &'static str, x: i64| self.chrome.call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": 400, "button": "left",
            "buttons": u8::from(kind != "mouseReleased"), "clickCount": 1}));
        let _ = mouse("mousePressed", edge).await;
        for step in 1..=8 {
            let _ = mouse("mouseMoved", edge + by * step / 8).await;
        }
        if drop {
            let _ = mouse("mouseReleased", edge + by).await;
        }
    }
}

pub async fn walk(walk: &mut Walk<'_>, rig: &rig::Rig, mobile: bool) {
    let chrome = walk.chrome;
    let _ = chrome.eval(&click_text(TITLE)).await;
    if !walk.sees("panel's chat", "document.querySelector('.chat-column')?.textContent.includes('The old one is still at')").await {
        return;
    }
    walk.shot("panel-shut").await;
    // Opened: from the header, or on a phone from its foot; and by its keys.
    if mobile {
        walk.press("the foot's Processes", "document.querySelector('#panel-tab-processes')").await;
    } else {
        walk.press("the header's button", "document.querySelector('.panel-toggle button')").await;
    }
    if !walk.sees("panel open", &format!("!!document.querySelector('.side-panel.open .side-panel-page') && {RESTED}")).await {
        return;
    }
    // (on Subagents, one of an earlier look's still running)
    walk.press("Processes", "document.querySelector('#panel-tab-processes')").await;
    walk.shot("panel-empty").await;
    walk.check("panel-empty").await;
    if !mobile {
        for (what, open) in [("shut by its keys", false), ("opened by its keys", true)] {
            // (Ctrl+Alt+B)
            walk.key("b", "KeyB", 3).await;
            walk.sees(what, &format!("!!document.querySelector('.side-panel.open') == {open} && {RESTED}")).await;
        }
    }

    walk.press("Processes again", "document.querySelector('#panel-tab-processes')").await;

    // What it leaves running: a row each as they start, then how they ended.
    if let Err(error) = rig.ask(CHAT, "SHELLS").await {
        walk.failures.push(format!("processes {}: {error}", walk.name));
    }
    let (tests, site, log) = (row("Run the tests"), row("Build the site"), row("Watch the log"));
    if walk.sees("processes", &format!("!!({tests})?.querySelector('.row-mark.done') && !!({site})?.querySelector('.row-mark.failed') && !!({log})?.querySelector('.spinner')")).await {
        walk.shot("processes").await;
        walk.check("processes").await;
        let sizes = walk.chrome.eval("[...new Set([...document.querySelectorAll('.panel-line')].map(l => Math.round(l.getBoundingClientRect().height)))].length").await;
        if sizes != Ok(json!(1)) {
            walk.failures.push(format!("processes {}: rows of {sizes:?} heights", walk.name));
        }
        // Its command and what it wrote, under its line.
        walk.press("a process", &format!("({site})?.querySelector('.row-press')")).await;
        walk.sees("its output", &format!("({site})?.textContent.includes('Could not resolve') && ({site}).textContent.includes('npm run build')")).await;
        walk.shot("process-open").await;
        walk.check("process-open").await;
        // Filling the page: its row goes up to be the page's header, and Back puts it where it was.
        walk.press("open a process", &button(&site, "Open this process in the whole panel")).await;
        walk.sees("a process's page", "document.querySelector('.panel-detail .page-title')?.textContent == 'Build the site' && !document.querySelector('.panel-stack.opening')").await;
        walk.sees("Back has the focus", "!!document.activeElement.closest('.page-back')").await;
        walk.shot("process-page").await;
        walk.check("process-page").await;
        walk.press("Back", "document.querySelector('.page-back button')").await;
        walk.sees("the list again", &format!("!document.querySelector('.panel-detail') && !!({site})?.querySelector('.process-body') && ({site}).contains(document.activeElement)")).await;
        walk.press("a process shut", &format!("({site})?.querySelector('.row-press')")).await;
        walk.sees("its output gone", &format!("!({site})?.querySelector('.process-body')")).await;
        // Stopped: it says so, and has no Stop any more.
        walk.press("stop", &button(&log, "Stop this process")).await;
        walk.sees("stopped", &format!("!({log})?.querySelector('.spinner') && !{}", button(&log, "Stop this process"))).await;
        // Finished five minutes ago: folded away. (The page's clock put on; what's pressed has the list made again.)
        let _ = chrome.eval("(() => { const now = performance.now.bind(performance); performance.now = () => now() + 301000; })()").await;
        walk.press("a press", &format!("({site})?.querySelector('.row-press')")).await;
        if walk.sees("Finished", "!!document.querySelector('.finished-head') && !document.querySelector('.panel-list .panel-row')").await {
            walk.shot("finished-folded").await;
            walk.press("Finished opened", "document.querySelector('.finished-head')").await;
            walk.sees("what's finished", "document.querySelectorAll('.panel-row.finished').length >= 3").await;
            walk.shot("finished").await;
            walk.check("finished").await;
            walk.press("a press", &format!("({site})?.querySelector('.row-press')")).await;
        }
    }

    agents(walk, rig).await;

    // The artifacts: newest first, one published twice in its place with its version. (Not opened: they'd leave here.)
    walk.press("Artifacts", "document.querySelector('#panel-tab-artifacts')").await;
    let titles = "JSON.stringify([...document.querySelectorAll('.panel-row .row-press')].map(a => a.textContent))";
    if walk.sees("artifacts", "document.querySelectorAll('a.row-press').length == 3").await {
        walk.shot("artifacts").await;
        walk.check("artifacts").await;
        let listed = chrome.eval(titles).await.unwrap_or_default();
        let line = chrome.eval(&format!("({})?.querySelector('.panel-sub')?.textContent", row("Receipt"))).await.unwrap_or_default();
        eprintln!("{}: artifacts {listed}, the receipt's line {line}", walk.name);
        let apart = chrome.eval("[...document.querySelectorAll('.panel-row a')].every(a => a.target == '_blank' && a.rel.includes('noopener'))").await;
        if apart != Ok(json!(true)) {
            walk.failures.push(format!("artifacts {}: a link that would open over Baude", walk.name));
        }
    }

    if mobile {
        walk.press("the chat again", "document.querySelector('.chat-tab')").await;
        walk.sees("the chat", "document.querySelector('.baude-main').offsetHeight > 300 && !document.querySelector('.side-panel.open')").await;
        let _ = chrome.eval("document.querySelector('.headerbar .start button')?.click()").await;
        return;
    }
    // Its pages by the arrow keys.
    let _ = chrome.eval("document.querySelector('#panel-tab-artifacts').focus()").await;
    walk.key("ArrowLeft", "ArrowLeft", 0).await;
    walk.sees("the page before", "document.activeElement.id == 'panel-tab-processes' && document.activeElement.ariaSelected == 'true'").await;
    // Its edge: dragged wide it stops where the chat has its least, narrow at its own; the arrow keys move it.
    let before = walk.number(WIDTH).await;
    walk.drag(-2000, true).await;
    let (wide, chat) = (walk.number(WIDTH).await, walk.number("document.querySelector('.baude-main').getBoundingClientRect().width").await);
    walk.shot("panel-wide").await;
    // (its last width is the account's: there on every page signed in to it)
    walk.drag(wide - 420, true).await;
    let kept = walk.number(WIDTH).await;
    walk.press("shut at that width", "document.querySelector('.panel-toggle button')").await;
    walk.sees("shut", &format!("!document.querySelector('.side-panel.open') && {RESTED}")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _ = chrome.navigate(&rig.url).await;
    walk.sees("the chat after a reload", "!!document.querySelector('.panel-toggle button')").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    walk.press("open after a reload", "document.querySelector('.panel-toggle button')").await;
    walk.sees("as wide as it was", &format!("{RESTED} && !!document.querySelector('.side-panel.open') && {WIDTH} == {kept}")).await;
    walk.drag(kept - 260, true).await;
    let narrow = walk.number(WIDTH).await;
    walk.shot("panel-narrow").await;
    let _ = chrome.eval("document.querySelector('.split-edge').focus()").await;
    walk.key("ArrowLeft", "ArrowLeft", 0).await;
    let keyed = walk.number(WIDTH).await;
    eprintln!("{}: the panel {before} wide, dragged to {wide} (the chat {chat}), {narrow}, by a key {keyed}", walk.name);
    if wide <= before || !(270..=290).contains(&chat) || narrow >= wide || keyed != narrow + 16 {
        walk.failures.push(format!("panel's edge {}: {before}, then {wide} (the chat {chat}), {narrow}, {keyed}", walk.name));
    }
    // Dragged on past its least it slides shut.
    walk.drag(2000, true).await;
    walk.sees("dragged shut", &format!("!document.querySelector('.side-panel.open') && {RESTED}")).await;
}

/// Its subagents: a row each under the one that started it, one opened into its page, its transcript kept at its end.
async fn agents(walk: &mut Walk<'_>, rig: &rig::Rig) {
    let chrome = walk.chrome;
    if let Err(error) = rig.ask(CHAT, "SUBAGENTS").await {
        walk.failures.push(format!("subagents {}: {error}", walk.name));
    }
    walk.press("Subagents", "document.querySelector('#panel-tab-agents')").await;
    let (login, token, notes) = (row("Trace the login redirect"), row("Find where the token is refreshed"), row("Read the deploy notes"));
    if !walk.sees("subagents", &format!("!!({login}) && !!({token}) && ({login}).nextElementSibling == ({token}) && !!({token}).querySelector('.tree-lines') && !!({notes})?.querySelector('.row-mark.done')")).await {
        return;
    }
    walk.shot("subagents").await;
    walk.check("subagents").await;
    // The move into its page, held half way for its picture. (Its end is a timer's: that's held off too.)
    let _ = chrome.eval(&format!("(() => {{ const later = window.setTimeout.bind(window); window.setTimeout = (f, ms, ...a) => later(f, ms == 260 ? 1500 : ms, ...a);
        ({login}).querySelector('.row-press').click(); later(() => {{ window.setTimeout = later; }}, 1000); }})()")).await;
    let _ = chrome.wait_for("!!document.querySelector('.panel-stack.opening')", "the move").await;
    let _ = chrome.eval("document.querySelector('.panel-stack').getAnimations({subtree: true}).filter(a => a.animationName?.startsWith('panel-')).forEach(a => { a.pause(); a.currentTime = 90; })").await;
    walk.shot("subagent-moving").await;
    let read = "document.querySelectorAll('.agent-talk .tool-card').length > 0 && !document.querySelector('.panel-stack.opening')";
    if walk.sees("a subagent's page", read).await {
        walk.sees("its numbers", "/tool use/.test(document.querySelector('.page-head .panel-sub')?.textContent)").await;
        walk.sees("its end in view", "Math.abs(document.querySelector('.agent-talk .chat-scroll').scrollTop) < 4").await;
        walk.shot("subagent-page").await;
        walk.check("subagent-page").await;
        // Scrolled up, what came before is read, back to what it was asked.
        let up = "(() => { const s = document.querySelector('.agent-talk .chat-scroll'); s.scrollTop = -s.scrollHeight; return s.textContent.includes('and say what you find'); })()";
        walk.sees("its start", up).await;
        walk.shot("subagent-start").await;
    }
    walk.press("back to the subagents", "document.querySelector('.page-back button')").await;
    walk.sees("the subagents again", "!document.querySelector('.panel-detail') && document.querySelectorAll('.panel-row').length >= 4").await;
}
