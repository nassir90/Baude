//! Settings walked: opened from ☰ and with its keys; General's rows each changed and seen on the page, and in another
//! page signed in beside it; Dependencies' rows, its Hosts filter and a Decider; Access's fields, their list and keys,
//! and a Host Group made, renamed and removed.

use serde_json::{Value, json};

use crate::{Walk, click_text, rig};

/// The account's other host.
const ATTIC: &str = "Attic";

fn press(on: &str, key: &str) -> String {
    format!("(() => {{ const e = {on}; if (!e) return false; e.dispatchEvent(new KeyboardEvent('keydown', {{key: {}, bubbles: true, cancelable: true}})); return true; }})()", json!(key))
}

fn click(selector: &str) -> String {
    format!("(() => {{ const e = document.querySelector({}); if (e) e.click(); return !!e; }})()", json!(selector))
}

/// The row with this title in it, in script.
fn row(title: &str) -> String {
    format!("[...document.querySelectorAll('.settings .setting-row')].find(r => (r.querySelector('.setting-title span') || r.querySelector('.setting-title') || r).textContent.trim() == {})", json!(title))
}

fn typed(input: &str, words: &str) -> String {
    format!("(() => {{ const e = {input}; e.focus(); e.value = {}; e.dispatchEvent(new Event('input', {{bubbles: true}})); return true; }})()", json!(words))
}

/// An Access field by its name.
fn field(called: &str) -> String {
    format!("document.querySelector('.settings .access-field input[aria-label=\"{called}\"]')")
}

fn pills(called: &str) -> String {
    format!("[...{}.closest('.access-field').querySelectorAll('.access-pill:not(.access-more) .row-title')].map(p => p.textContent).join('|')", field(called))
}

const LOOK: &str = "(() => { const r = getComputedStyle(document.documentElement); return r.getPropertyValue('--libadwaita-accent_color').trim(); })()";

async fn tab(walk: &mut Walk<'_>, page: &str, there: &str) -> bool {
    let chrome = walk.chrome;
    let _ = chrome.eval(&format!("(() => {{ const t = [...document.querySelectorAll('.settings-tab')].find(t => t.textContent.trim() == {}); t?.click(); return !!t; }})()", json!(page))).await;
    let shown = chrome.wait_for(there, &format!("Settings' {page}")).await;
    walk.step(&format!("settings {page}"), shown).await
}

/// Waits for script, a failure said as `what`.
async fn see(walk: &mut Walk<'_>, script: &str, what: &str) -> bool {
    let seen = walk.chrome.wait_for(script, what).await;
    walk.step(what, seen).await
}

/// The settings as the server keeps them, back as they were at first.
async fn usual(walk: &Walk<'_>) {
    let _ = walk.chrome.eval("fetch('/api/settings', {method: 'PATCH', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({accent: null, code_font: null, full_width: null,
        code_wrap: null, text_scale: null, icon_scale: null, zoom_default: null, deps_hosts: null, access_hosts: null})}).then(r => r.ok)").await;
}

pub async fn walk(walk: &mut Walk<'_>, rig: &rig::Rig, mobile: bool) {
    let chrome = walk.chrome;
    if !rig.has_others() && let Err(error) = rig.add_host(ATTIC).await {
        walk.failures.push(format!("{}: another host: {error}", walk.name));
        return;
    }
    let everyone = json!({"who": "everybody"});
    let mut said = vec![json!({"op": "access_set", "groups": {"Studio": ["studio", "laptop"], "Family": ["kitchen"]}})];
    for (rule, who) in [("shell", json!({"who": "chosen", "members": ["studio", "laptop"]})), ("providers", everyone.clone()), ("spawn", json!({"who": "nobody"})),
        ("model_files", json!({"who": "chosen", "members": ["studio", "laptop", "kitchen", "garage", "workshop", "library", "group:Family", "group:Studio"]}))] {
        said.push(json!({"op": "access_set", "capability": rule, "rule": who}));
    }
    if let Err(error) = rig.say(&said).await {
        walk.failures.push(format!("{}: the host's rules: {error}", walk.name));
    }
    let _ = rig.say(&[json!({"op": "deciders", "what": "remove", "id": "triage"})]).await;
    usual(walk).await;

    // ☰ → Settings…
    if mobile {
        let _ = chrome.eval("document.querySelector('.headerbar .start button')?.click()").await;
    }
    let _ = chrome.eval(&click("button[aria-label=Menu], .headerbar .end .menu-button")).await;
    if !see(walk, "!!document.querySelector('.menu-panel')", "the main menu").await {
        return;
    }
    walk.shot("settings-menu").await;
    let _ = chrome.eval(&click_text("Settings…")).await;
    if !see(walk, "!!document.querySelector('.dialog.settings[open] .settings-page')", "Settings").await {
        return;
    }
    walk.shot("settings-general").await;
    walk.check("settings general").await;
    general(walk, mobile).await;

    // Its keys: again leaves it, and once more opens it.
    let comma = "(window.dispatchEvent(new KeyboardEvent('keydown', {key: ',', ctrlKey: true, bubbles: true, cancelable: true})), true)";
    let _ = chrome.eval(comma).await;
    see(walk, "!document.querySelector('.dialog.settings')", "Settings left with its keys").await;
    let _ = chrome.eval(comma).await;
    if !see(walk, "!!document.querySelector('.dialog.settings[open]')", "Settings opened with its keys").await {
        return;
    }
    dependencies(walk).await;
    access(walk, rig).await;
    // (left while an answer's still on its way: nothing goes wrong)
    for page in ["Dependencies", "Access", "Dependencies"] {
        let _ = chrome.eval(&format!("[...document.querySelectorAll('.settings-tab')].find(t => t.textContent.trim() == {}).click()", json!(page))).await;
    }
    let _ = chrome.eval(&click(".settings-close")).await;
    see(walk, "!document.querySelector('.dialog.settings')", "Settings closed").await;
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    usual(walk).await;
    walk.problems("settings");
}

async fn general(walk: &mut Walk<'_>, mobile: bool) {
    let chrome = walk.chrome;
    // The accent: its list, a pick with the keys, faded into, and on another page signed in beside this one.
    let before = chrome.eval(LOOK).await.unwrap_or_default();
    let _ = chrome.eval(&format!("{}.querySelector('.pick-button').click()", row("Accent Colour"))).await;
    if see(walk, "document.activeElement?.getAttribute('role') == 'option'", "the accents, the picked one with the keys").await {
        walk.shot("settings-accents").await;
        walk.check("settings accents").await;
        for key in ["ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowUp", "ArrowDown", "Enter"] {
            let _ = chrome.eval(&press("document.activeElement", key)).await;
        }
        let faded = chrome.eval(&format!("(async () => {{ const seen = new Set(); for (let i = 0; i < 40; i++) {{ seen.add({LOOK}); await new Promise(r => requestAnimationFrame(r)); }} return seen.size; }})()"))
            .await.unwrap_or_default().as_u64().unwrap_or(0);
        if faded < 4 {
            walk.failures.push(format!("settings {}: the accent changed in {faded} steps, not a fade", walk.name));
        }
        see(walk, &format!("{}.querySelector('.pick-button').textContent.trim() == 'Orange'", row("Accent Colour")), "Orange picked").await;
        if chrome.eval(LOOK).await.unwrap_or_default() == before {
            walk.failures.push(format!("settings {}: the accent stayed {before}", walk.name));
        }
        walk.shot("settings-orange").await;
        walk.check("settings orange").await;
    }
    // Another page of the account's: a change made there is drawn here.
    let _ = chrome.eval("fetch('/api/settings', {method: 'PATCH', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({accent: 'purple'})}).then(r => r.ok)").await;
    see(walk, &format!("{}.querySelector('.pick-button').textContent.trim() == 'Purple'", row("Accent Colour")), "an accent picked elsewhere").await;
    // Every accent readable: axe's contrast rule on each.
    for accent in ["yellow", "green", "slate", "red"] {
        let _ = chrome.eval(&format!("fetch('/api/settings', {{method: 'PATCH', headers: {{'Content-Type': 'application/json'}}, body: JSON.stringify({{accent: '{accent}'}})}}).then(r => r.ok)")).await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        walk.check(&format!("settings {accent}")).await;
    }
    // The sizes.
    let size = |of: &str| format!("parseFloat(getComputedStyle({of}).fontSize)");
    let text = size("document.body");
    let was = chrome.eval(&text).await.unwrap_or_default().as_f64().unwrap_or(0.0);
    for title in ["Text Scale", "Text Scale", "Icon Scale", "Global Scale"] {
        let _ = chrome.eval(&format!("{}.querySelector('button[aria-label$=Larger]').click()", row(title))).await;
    }
    see(walk, &format!("Math.abs({text} - {was} * 1.2) < 0.1 && {}.textContent.includes('1.20')", row("Text Scale")), "text a fifth larger").await;
    see(walk, "getComputedStyle(document.querySelector('.settings-tab .icon')).width.startsWith('17.6')", "icons a tenth larger").await;
    walk.shot("settings-larger").await;
    // The code font, and what the chat does with the switches: seen on the chat's own code.
    let _ = chrome.eval(&format!("{}.querySelector('.pick-button').click()", row("Code Font"))).await;
    if see(walk, "document.querySelectorAll('.pick-list:not([hidden]) [role=option]').length >= 8", "the code fonts").await {
        walk.shot("settings-fonts").await;
        let _ = chrome.eval("[...document.querySelectorAll('.pick-list:not([hidden]) [role=option]')].find(o => o.textContent.trim() == 'Fira Code').click()").await;
    }
    let _ = chrome.eval(&format!("{}.querySelector('input').click()", row("Full-width text"))).await;
    let _ = chrome.eval(&format!("{}.querySelector('input').click()", row("Wrap long lines"))).await;
    see(walk, "!document.documentElement.classList.contains('full-width') && document.documentElement.classList.contains('long-lines')", "the switches off").await;
    let _ = chrome.eval(&click(".settings-close")).await;
    let _ = chrome.eval(&click_text(crate::cards::TITLE)).await;
    if see(walk, "!!document.querySelector('.chat-column .tool-card')", "the chat behind Settings").await {
        let _ = chrome.eval("document.querySelectorAll('.chat-column .tool-toggle').forEach(t => { if (t.getAttribute('aria-expanded') != 'true') t.click(); })").await;
        see(walk, "document.fonts.check('13px \"Fira Code\"') && getComputedStyle(document.querySelector('.code-block code')).fontFamily.startsWith('\"Fira Code\"')", "code in Fira Code").await;
        let long = "[...document.querySelectorAll('.chat-column .code-block')].some(c => c.scrollWidth > c.clientWidth + 4)";
        see(walk, long, "a long line scrolled").await;
        let _ = chrome.eval("([...document.querySelectorAll('.chat-column .code-block')].find(c => c.scrollWidth > c.clientWidth + 4)?.scrollIntoView({block: 'center'}), true)").await;
        walk.shot("chat-long-lines").await;
        walk.check("chat long lines").await;
        // Both on again, over the server, as another page would.
        let _ = chrome.eval("fetch('/api/settings', {method: 'PATCH', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({code_wrap: true, full_width: true})}).then(r => r.ok)").await;
        see(walk, &format!("!({long})"), "long lines wrapped").await;
        if !mobile {
            see(walk, "document.querySelector('.chat-column').clientWidth >= document.querySelector('.chat-scroll').clientWidth - 1", "text the pane's whole width").await;
        }
        walk.shot("chat-wrapped").await;
    }
    usual(walk).await;
    see(walk, &format!("Math.abs({text} - {was}) < 0.1"), "the usual text").await;
}

async fn pick_hosts(walk: &mut Walk<'_>) {
    let chrome = walk.chrome;
    // Shift-click adds the other: a section for each; a plain click picks one and closes the list.
    let _ = chrome.eval(&click(".settings .filter-button")).await;
    see(walk, "document.querySelectorAll('.settings .filter-menu:not([hidden]) li').length == 2", "both hosts to pick").await;
    walk.shot("settings-hosts").await;
    let _ = chrome.eval("(() => { const b = document.querySelector('.settings .filter-menu:not([hidden]) li button:not(.picked)'); b.dispatchEvent(new MouseEvent('click', {bubbles: true, shiftKey: true})); return true; })()").await;
    see(walk, "document.querySelectorAll('.settings .host-heading').length == 2 && !!document.querySelector('.settings .filter-menu:not([hidden])')", "a section for each host, the list still open").await;
    // (a press elsewhere in the dialog closes it)
    let _ = chrome.eval("(document.querySelector('.settings-page').dispatchEvent(new PointerEvent('pointerdown', {bubbles: true})), true)").await;
    see(walk, "!document.querySelector('.settings .filter-menu:not([hidden])')", "the list closed by a press beside it").await;
}

async fn one_host(walk: &mut Walk<'_>, name: &str) {
    let chrome = walk.chrome;
    let _ = chrome.eval(&click(".settings .filter-button")).await;
    let _ = chrome.eval(&format!("[...document.querySelectorAll('.settings .filter-menu:not([hidden]) li button')].find(b => b.textContent.trim() == {})?.click()", json!(name))).await;
    see(walk, &format!("document.querySelectorAll('.settings .host-heading').length == 0 && !document.querySelector('.settings .filter-menu:not([hidden])') && document.querySelector('.settings .filter-label').textContent == {}", json!(name)),
        "one host picked, the list closed").await;
}

async fn dependencies(walk: &mut Walk<'_>) {
    let chrome = walk.chrome;
    if !tab(walk, "Dependencies", "document.querySelectorAll('.settings .setting-group').length >= 4").await {
        return;
    }
    see(walk, &format!("{}?.textContent.includes('Installed')", row("kubectl")), "kubectl there").await;
    see(walk, &format!("!!{}?.querySelector('.setting-fix')", row("GitHub CLI")), "gh's command").await;
    walk.shot("dependencies").await;
    walk.check("dependencies").await;
    pick_hosts(walk).await;
    see(walk, &format!("[...document.querySelectorAll('.settings .setting-row')].filter(r => r.textContent.includes('kubectl')).length >= 2 && !!{}", row("kubectl")), "each host's own").await;
    walk.shot("dependencies-both").await;
    walk.check("dependencies both").await;
    one_host(walk, "Fixture Host").await;
    // A Decider: refused without a name, added, there though it isn't running, removed.
    let input = |n: usize| format!("document.querySelectorAll('.settings .entry-row input')[{n}]");
    see(walk, "document.querySelectorAll('.settings .entry-row input').length == 2", "a Decider's boxes").await;
    let _ = chrome.eval(&click_text("Add Decider")).await;
    see(walk, "document.querySelector('.settings .status-words')?.textContent.includes('name')", "a Decider wanting a name").await;
    let _ = chrome.eval(&typed(&input(0), "triage")).await;
    let _ = chrome.eval(&typed(&input(1), "http://127.0.0.1:9")).await;
    let _ = chrome.eval(&click_text("Add Decider")).await;
    if see(walk, &format!("!!{} && {}.value == ''", row("triage"), input(0)), "the Decider added").await {
        let _ = chrome.eval("(document.querySelector('.settings .entry-row').scrollIntoView({block: 'end'}), true)").await;
        walk.shot("deciders").await;
        walk.check("deciders").await;
        let _ = chrome.eval("document.querySelector('.settings button[aria-label=\"Remove triage\"]').click()").await;
        see(walk, &format!("!{}", row("triage")), "the Decider removed").await;
    }
}

async fn access(walk: &mut Walk<'_>, rig: &rig::Rig) {
    let chrome = walk.chrome;
    if !tab(walk, "Access", "document.querySelectorAll('.settings .access-row').length == 11").await {
        return;
    }
    see(walk, "!!document.querySelector('.settings .access-more')", "a field's pills on one line, the rest counted").await;
    walk.shot("access").await;
    walk.check("access").await;
    // The line folded holds one line's worth.
    let lines = format!("new Set([...{}.closest('.access-field').querySelectorAll('.access-pill')].filter(p => p.offsetParent).map(p => p.offsetTop)).size", field("Model Files"));
    see(walk, &format!("{lines} == 1"), "one line of pills").await;
    let _ = chrome.eval(&format!("({}.focus(), true)", field("Model Files"))).await;
    see(walk, "!document.querySelector('.settings .access-field:focus-within .access-more')", "every pill once typed in").await;
    // Typing lists who may be added; Return adds the first.
    let _ = chrome.eval(&typed(&field("Agent Spawn"), "gar")).await;
    see(walk, "document.querySelector('.settings .access-offers:not([hidden]) li.picked')?.textContent.trim().endsWith('garage')", "who may be added").await;
    let _ = chrome.eval("(document.querySelector('.settings .access-offers:not([hidden])').scrollIntoView({block: 'center'}), true)").await;
    walk.shot("access-typing").await;
    walk.check("access typing").await;
    let _ = chrome.eval(&press(&field("Agent Spawn"), "Enter")).await;
    see(walk, &format!("{} == 'garage'", pills("Agent Spawn")), "a member added").await;
    kept(walk, rig, "spawn", &json!({"who": "chosen", "members": ["garage"]})).await;
    // Everybody in its place, then out of it with Backspace.
    let _ = chrome.eval(&typed(&field("Agent Spawn"), "every")).await;
    let _ = chrome.eval(&press(&field("Agent Spawn"), "Enter")).await;
    see(walk, &format!("{} == 'Everybody'", pills("Agent Spawn")), "everybody").await;
    kept(walk, rig, "spawn", &json!({"who": "everybody"})).await;
    let _ = chrome.eval(&press(&field("Agent Spawn"), "Backspace")).await;
    see(walk, &format!("{} == '' && {}.placeholder == 'Nobody'", pills("Agent Spawn"), field("Agent Spawn")), "nobody").await;
    kept(walk, rig, "spawn", &json!({"who": "nobody"})).await;
    let _ = chrome.eval("(document.activeElement.blur(), true)").await;
    // A Host Group made, then removed.
    let _ = chrome.eval(&click_text("New Host Group")).await;
    if see(walk, "!!document.querySelector('.group-editor[open]')", "a new group's dialog").await {
        let _ = chrome.eval(&typed("document.querySelector('.group-editor .dialog-field')", "Upstairs")).await;
        let _ = chrome.eval("[...document.querySelectorAll('.group-editor .choice')].filter(c => /studio|library/.test(c.textContent)).forEach(c => c.querySelector('input').click())").await;
        walk.shot("access-group").await;
        walk.check("access group").await;
        let _ = chrome.eval(&click_text("Save")).await;
        see(walk, "[...document.querySelectorAll('.settings .group-row')].some(r => r.textContent.includes('Upstairs') && r.textContent.includes('library'))", "the group made").await;
        let _ = chrome.eval("[...document.querySelectorAll('.settings .group-row')].find(r => r.textContent.includes('Upstairs')).click()").await;
        see(walk, "!!document.querySelector('.group-editor[open] .destructive-action')", "the group's dialog").await;
        let _ = chrome.eval(&click(".group-editor .destructive-action")).await;
        see(walk, "![...document.querySelectorAll('.settings .group-row')].some(r => r.textContent.includes('Upstairs')) && !document.querySelector('.group-editor')", "the group removed").await;
    }
    pick_hosts(walk).await;
    see(walk, "document.querySelectorAll('.settings .access-row').length == 22", "each host's rules").await;
    walk.shot("access-both").await;
    walk.check("access both").await;
    one_host(walk, "Fixture Host").await;
}

/// The host keeps this rule now.
async fn kept(walk: &mut Walk<'_>, rig: &rig::Rig, rule: &str, want: &Value) {
    let mut last = Value::Null;
    for _ in 0..40 {
        match rig.say(&[json!({"op": "access"})]).await {
            Ok(replies) => last = replies.last().map(|r| r["state"]["rules"][rule].clone()).unwrap_or_default(),
            Err(error) => last = json!(error),
        }
        if last["who"] == want["who"] && last["members"] == want["members"] {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    walk.failures.push(format!("access {}: the host keeps {last} for {rule}, not {want}", walk.name));
}
