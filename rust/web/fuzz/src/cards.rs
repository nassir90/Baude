//! The chat's cards walked: a fixture chat with a call of each kind its card draws differently, each part opened, a
//! folded run, a permission answered in its card, and claude's questions answered in theirs.

use std::path::Path;

use serde_json::{Value, json};

use crate::{Walk, click_text, rig};

pub const CHAT: &str = "0b1c2d3e-0000-4000-8000-000000000005";
pub const TITLE: &str = "Every kind of call";

/// A small picture (a PNG of a blue square), as a Read of one gives back.
fn picture() -> String {
    use base64::Engine;
    let shot = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/screenshots/bot-tasks-light.png");
    base64::engine::general_purpose::STANDARD.encode(std::fs::read(shot).unwrap_or_default())
}

/// The calls, each with what it gave back and whether it failed: a word between two that shouldn't fold together.
fn calls() -> Vec<(&'static str, Value, Value, bool)> {
    let long = "/// Three, whose line is longer than the card is wide: it wraps in the card, its colour under all of it, on a phone too.";
    vec![
        ("Edit", json!({"file_path": "/home/ada/shop/total.rs", "old_string": "fn one() {}\nfn two() {}",
            "new_string": format!("fn one() -> u8 {{ 1 }}\nfn two() {{}}\n{long}\nfn three() {{}}")}), json!("The file has been updated successfully."), false),
        ("TodoWrite", json!({"todos": [{"content": "Read the code", "status": "completed"},
            {"content": "Write the fix", "status": "in_progress"}, {"content": "Ship it", "status": "pending"}]}), json!("Todos kept"), false),
        ("mcp__mesh__start_session", json!({"model": "opus", "waitForReply": false, "prompt": "Do the thing.\nThen the other."}), json!("Started."), false),
        ("Read", json!({"file_path": "/home/ada/shop/total.py"}),
            json!("     1→#!/usr/bin/env python3\n     2→# a comment\n     3→def total(x):\n     4→    return x + 1  # one more\n"), false),
        ("Write", json!({"file_path": "/home/ada/shop/fee.py", "content": "FEE = 4.5\n\n\ndef fee(total):\n    return 0 if total > 50 else FEE\n"}), json!("File created successfully."), false),
        ("WebFetch", json!({"url": "https://example.org/fees", "prompt": "What **fee** applies over €50?"}), json!("None over €50."), false),
        ("Bash", json!({"command": "for id in $(mcp__mesh__chats | jq -r '.[].id'); do\n  mcp__mesh__read_chat --session \"$id\" | tail -1\ndone", "description": "Read each chat's last message"}), json!("Done, one file."), false),
        ("Bash", json!({"command": "python -m pytest tests/test_total.py", "description": "Run the total's tests"}), json!("E   assert 55.5 == 51.0\n1 failed, 12 passed"), true),
        ("Read", json!({"file_path": "/home/ada/shop/tasks.png"}),
            json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": picture()}}]), false),
    ]
}

/// The chat's transcript: each call on its own, a word before it, then three in a row that fold.
pub fn transcript(cwd: &str) -> Vec<String> {
    let mut lines = vec![rig::record("user", 0, CHAT, cwd, json!({"role": "user", "content": "Fix the total, and show me every kind of call"}))];
    let mut say = |blocks: Vec<Value>, results: Vec<Value>| {
        let n = lines.len();
        lines.push(rig::record("assistant", n, CHAT, cwd, json!({"id": format!("c{n}"), "role": "assistant", "model": "claude-opus-5-5", "content": blocks})));
        lines.push(rig::record("user", n + 1, CHAT, cwd, json!({"role": "user", "content": results})));
    };
    let called = |id: &str, name: &str, input: Value| json!({"type": "tool_use", "id": id, "name": name, "input": input});
    let gave = |id: &str, content: Value, failed: bool| json!({"type": "tool_result", "tool_use_id": id, "content": content, "is_error": failed});
    for (n, (name, input, output, failed)) in calls().into_iter().enumerate() {
        let id = format!("card{n}");
        say(vec![json!({"type": "text", "text": format!("Step {}.", n + 1)}), called(&id, name, input)], vec![gave(&id, output, failed)]);
    }
    let run = [("Grep", json!({"pattern": "fn main", "path": "src"}), "src/main.rs", false),
        ("Glob", json!({"pattern": "**/*.rs"}), "src/main.rs\nsrc/lib.rs", false), ("Bash", json!({"command": "false"}), "exit status 1", true)];
    let mut blocks = vec![json!({"type": "text", "text": "Then three in a row."})];
    blocks.extend(run.iter().enumerate().map(|(n, (name, input, ..))| called(&format!("run{n}"), name, input.clone())));
    say(blocks, run.iter().enumerate().map(|(n, (.., said, failed))| gave(&format!("run{n}"), json!(said), *failed)).collect());
    let n = lines.len();
    lines.push(rig::record("assistant", n, CHAT, cwd, json!({"id": "last", "role": "assistant", "model": "claude-opus-5-5",
        "content": [{"type": "text", "text": "All shown:\n\n```rust\nfn total(cents: u64) -> u64 {\n    // no fee over €50\n    if cents > 5_000 { cents } else { cents + 450 }\n}\n```"}]})));
    lines
}

/// Scrolls the chat so what `find` finds is at its top.
fn show(find: &str) -> String {
    format!("(() => {{ const e = {find}; if (e) e.scrollIntoView({{block: 'start'}}); return !!e; }})()")
}

/// The words of the card or run that says `text`.
fn card(text: &str) -> String {
    format!("[...document.querySelectorAll('.tool-card')].find(c => c.textContent.includes({}))", json!(text))
}

async fn back(walk: &Walk<'_>, mobile: bool) {
    if mobile {
        let _ = walk.chrome.eval("document.querySelector('.headerbar .start button')?.click()").await;
    }
}

/// The cards, opened: every kind's input, the outputs that say something, the run; then what's asked, answered.
pub async fn walk(walk: &mut Walk<'_>, rig: &rig::Rig, mobile: bool) {
    let chrome = walk.chrome;
    let _ = chrome.eval(&click_text(TITLE)).await;
    let drawn = chrome.wait_for("document.querySelectorAll('.tool-card').length >= 9", "the chat's cards").await;
    if !walk.step("cards", drawn).await {
        return back(walk, mobile).await;
    }
    walk.shot("cards").await;
    walk.check("cards").await;
    let _ = chrome.eval("(document.querySelector('.run-head') || document.querySelector('.tool-group summary'))?.click()").await;
    walk.shot("cards-run").await;
    let _ = chrome.eval("[...document.querySelectorAll('.tool-toggle[aria-expanded=false]')].forEach(b => b.click())").await;
    for (name, find) in [("edit", card("shop/total.rs")), ("table", card("Mesh / Start session")), ("write", card("fee.py")),
        ("shell", card("last message")), ("picture", card("tasks.png")), ("run", "document.querySelector('.tool-run, .tool-group')".into())] {
        let _ = chrome.eval(&show(&find)).await;
        // (its code is coloured as it comes into view)
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        walk.shot(&format!("cards-{name}")).await;
    }
    walk.check("cards-open").await;
    // A picture opened large is over the whole window, wherever in the chat it is.
    let _ = chrome.eval("document.querySelector('.tool-pictures .picture-button')?.click()").await;
    let large = chrome.wait_for("(() => { const l = document.querySelector('.lightbox'); if (!l || !l.querySelector('img')?.naturalWidth) return false; const r = l.getBoundingClientRect(); return r.top == 0 && r.left == 0 && r.width == innerWidth && r.height == innerHeight; })()", "the picture large over the window").await;
    walk.step("picture large", large).await;
    walk.shot("picture-large").await;
    let _ = chrome.eval("document.querySelector('.lightbox')?.click()").await;
    let wide = chrome.eval("[...document.querySelectorAll('.chat-column .code-wrap')].filter(e => e.scrollWidth > e.clientWidth + 1).length").await.unwrap_or_default();
    if wide != json!(0) {
        walk.failures.push(format!("cards {}: {wide} boxes of code run past their side", walk.name));
    }
    let coloured = chrome.wait_for("document.querySelectorAll('.tool-card .diff-line [style*=\"--syntax\"]').length > 3", "the diff's colours").await;
    walk.step("colours", coloured).await;

    // claude's questions: Answer waits for one each, and what's picked is what's sent.
    if let Err(error) = rig.ask(CHAT, "QUESTION").await {
        walk.failures.push(format!("questions {}: {error}", walk.name));
    }
    let asked = chrome.wait_for("document.querySelectorAll('.question').length == 2", "the questions").await;
    if walk.step("questions", asked).await {
        let pick = |words: &str| format!("[...document.querySelectorAll('.choice')].find(c => c.textContent.includes({}))?.querySelector('input').click()", json!(words));
        let _ = chrome.eval(&pick("Client only")).await;
        let early = chrome.eval("document.querySelector('.questions .suggested-action').disabled").await.unwrap_or_default();
        if early != json!(true) {
            walk.failures.push(format!("questions {}: Answer before each has one", walk.name));
        }
        // What's picked is there after a look at the Inbox.
        let _ = chrome.eval("[...document.querySelectorAll('.sidebar-action')].find(b => b.textContent.includes('Inbox')).click()").await;
        let _ = chrome.wait_for("!!document.querySelector('.inbox-page')", "the Inbox").await;
        let _ = chrome.eval(&click_text(TITLE)).await;
        let kept = chrome.wait_for("document.querySelectorAll('.question input:checked').length == 1", "what was picked, after a look at the Inbox").await;
        walk.step("form kept", kept).await;
        for words in ["Docked", "Uncategorised"] {
            let _ = chrome.eval(&pick(words)).await;
        }
        let _ = chrome.eval("document.querySelector('.questions').scrollIntoView({block: 'end'})").await;
        walk.shot("questions").await;
        walk.check("questions").await;
        let _ = chrome.eval("document.querySelector('.questions .suggested-action').click()").await;
        let gone = chrome.wait_for("!document.querySelector('.question') && document.body.textContent.includes('Docked, Uncategorised')", "the answers said back").await;
        walk.step("answer", gone).await;
    }
    back(walk, mobile).await;

    // A permission, in the card of the call that waits on it: what it would run open, by itself.
    let _ = chrome.eval(&click_text("list the files")).await;
    // (the one the rig left it waiting on, else asked again: an earlier walk allowed that)
    if chrome.wait_for("!!document.querySelector('.tool-card.asking')", "a permission waiting").await.is_err()
        && let Err(error) = rig.ask("0b1c2d3e-0000-4000-8000-000000000001", "list the files").await
    {
        walk.failures.push(format!("permission {}: {error}", walk.name));
    }
    let asking = chrome.wait_for("!!document.querySelector('.tool-card.asking .destructive-action') && !!document.querySelector('.tool-card.asking .code-wrap')", "the permission in its card").await;
    if walk.step("permission", asking).await {
        walk.shot("permission").await;
        walk.check("permission").await;
        let _ = chrome.eval("document.querySelector('.tool-card.asking .suggested-action').click()").await;
        let gone = chrome.wait_for("!document.querySelector('.tool-card.asking') && !document.querySelector('.chat-column .spinner')", "the call going on once it's allowed").await;
        walk.step("allow", gone).await;
        walk.shot("allowed").await;
    }
    back(walk, mobile).await;
}
