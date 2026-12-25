//! The left bar walked: New session, Open folder, a row's menu and each thing in it, chats picked together, groups
//! made, filtered, renamed and deleted, rows dragged, the host deactivated, and what's picked there after a reload.
//! With the pointer's own events on the desktop, a finger's on a phone.

use std::time::Duration;

use serde_json::{Value, json};

use crate::{Walk, click_text, rig};

const LISTING: &str = "list the files";
const CHECKOUT: &str = "Fix the checkout total";

/// A row by its words, its button.
fn row(title: &str) -> String {
    format!("[...document.querySelectorAll('.session-sidebar .chat-row')].find(r => r.querySelector('.row-title')?.textContent.trim() == {})?.querySelector('.row-button')", json!(title))
}

fn item(label: &str) -> String {
    format!("[...document.querySelectorAll('.menu-panel button')].find(b => b.textContent.trim() == {})", json!(label))
}

/// A button in the dialog open, or the bar, by its words.
fn button(within: &str, label: &str) -> String {
    format!("[...document.querySelectorAll('{within} button')].find(b => b.textContent.trim().startsWith({}))", json!(label))
}

struct Bar<'w, 'a> {
    walk: &'w mut Walk<'a>,
    mobile: bool,
}

impl Bar<'_, '_> {
    async fn eval(&self, script: &str) -> Value {
        self.walk.chrome.eval(script).await.unwrap_or_default()
    }

    async fn sees(&mut self, what: &str, script: &str) -> bool {
        let seen = self.walk.chrome.wait_for(&format!("!!({script})"), what).await;
        self.walk.step(what, seen).await
    }

    /// Where something is: its middle, once it's in view.
    async fn middle(&mut self, what: &str, find: &str) -> Option<(f64, f64)> {
        if !self.sees(what, find).await {
            return None;
        }
        let at = self.eval(&format!("(() => {{ const e = {find}; e.scrollIntoView({{block: 'nearest'}}); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()")).await;
        Some((at[0].as_f64()?, at[1].as_f64()?))
    }

    async fn mouse(&self, kind: &str, (x, y): (f64, f64), button: &str, held: u32) {
        let _ = self.walk.chrome.call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": 1, "modifiers": held})).await;
    }

    async fn touch(&self, kind: &str, points: Value) {
        let _ = self.walk.chrome.call("Input.dispatchTouchEvent", json!({"type": kind, "touchPoints": points})).await;
    }

    /// Pressed, with a finger or the mouse. held: the modifiers' bits (1 Alt, 2 Ctrl, 4 ⌘, 8 Shift).
    async fn press(&mut self, what: &str, find: &str, held: u32) -> bool {
        let Some(at) = self.middle(what, find).await else { return false };
        if self.mobile {
            self.touch("touchStart", json!([{"x": at.0, "y": at.1}])).await;
            self.touch("touchEnd", json!([])).await;
        } else {
            self.mouse("mouseMoved", at, "none", held).await;
            self.mouse("mousePressed", at, "left", held).await;
            self.mouse("mouseReleased", at, "left", held).await;
        }
        true
    }

    /// Its menu: a right-click, or a finger held.
    async fn menu(&mut self, what: &str, find: &str) -> bool {
        let Some(at) = self.middle(what, find).await else { return false };
        if self.mobile {
            self.touch("touchStart", json!([{"x": at.0, "y": at.1}])).await;
            tokio::time::sleep(Duration::from_millis(700)).await;
            self.touch("touchEnd", json!([])).await;
        } else {
            self.mouse("mouseMoved", at, "none", 0).await;
            self.mouse("mousePressed", at, "right", 0).await;
            self.mouse("mouseReleased", at, "right", 0).await;
        }
        self.sees(&format!("{what}, its menu"), "document.querySelector('.menu-panel')").await
    }

    async fn pick(&mut self, label: &str) -> bool {
        self.press(&format!("menu item {label}"), &item(label), 0).await
    }

    async fn key(&self, key: &str, held: u32) {
        for kind in ["keyDown", "keyUp"] {
            let mut press = json!({"type": kind, "key": key, "code": key, "modifiers": held,
                "windowsVirtualKeyCode": match key { "Enter" => 13, "Escape" => 27, "Tab" => 9, "ArrowUp" => 38, "ArrowDown" => 40, "F2" => 113, _ => 0 }});
            if key == "Enter" && kind == "keyDown" {
                press["text"] = json!("\r");
            }
            let _ = self.walk.chrome.call("Input.dispatchKeyEvent", press).await;
        }
    }

    /// Typed in what has the keys, in place of what's in it.
    async fn types(&self, words: &str) {
        self.eval("document.activeElement?.select?.()").await;
        let _ = self.walk.chrome.call("Input.insertText", json!({"text": words})).await;
    }

    /// Asked for a name: typed, and taken.
    async fn names(&mut self, what: &str, name: &str) {
        if self.sees(what, "document.querySelector('dialog[open] .dialog-field') == document.activeElement").await {
            self.types(name).await;
            self.key("Enter", 0).await;
            self.sees(&format!("{what}, closed"), "!document.querySelector('dialog[open]')").await;
        }
    }

    async fn page(&mut self, name: &str) {
        self.walk.shot(name).await;
        self.walk.check(name).await;
    }

    async fn back(&mut self) {
        if self.mobile {
            self.eval("document.querySelector('.headerbar .start button')?.click()").await;
            self.sees("the list again", "document.querySelector('.session-sidebar')?.offsetParent").await;
        }
    }
}

pub async fn walk(walk: &mut Walk<'_>, rig: &rig::Rig, mobile: bool) {
    let _ = walk.chrome.call("Emulation.setTouchEmulationEnabled", json!({"enabled": mobile, "maxTouchPoints": 1})).await;
    let mut bar = Bar { walk, mobile };
    let b = &mut bar;
    b.page("bar").await;

    // New session: a blank chat at once, listed from what's written in it.
    b.press("New session", &button(".session-sidebar", "New session"), 0).await;
    if b.sees("a blank chat", "document.querySelector('.headerbar h1')?.textContent == 'New session' && document.querySelector('.composer textarea')?.offsetParent").await {
        b.eval("(() => { const t = document.querySelector('.composer textarea'); t.focus(); t.value = 'Plan the summer sale'; t.dispatchEvent(new Event('input', {bubbles: true})); })()").await;
        // (a phone shows the chat or the list, never both)
        if !mobile {
            b.sees("the unsent chat listed, grey", "document.querySelector('.chat-row.pending')").await;
        }
        b.page("bar-new-session").await;
        b.eval("document.querySelector('.composer .send').click()").await;
        b.back().await;
        b.sees("the chat once it's sent", &row("Plan the summer sale")).await;
    }

    // The host beside it: those there are; its own menu.
    b.press("the host beside New session", "document.querySelector('.new-host > button')", 0).await;
    b.sees("the hosts to start on", "document.querySelector('.new-host .popover li')?.offsetParent").await;
    b.page("bar-host").await;
    b.press("the host picked", "document.querySelector('.new-host .popover li button')", 0).await;
    if b.menu("the host's button", "document.querySelector('.new-host > button')").await {
        b.page("bar-host-menu").await;
        b.pick("Deactivate").await;
        b.sees("the host deactivated, said over its chats", "document.querySelector('.host-note')?.textContent.includes('deactivated')").await;
        b.page("bar-deactivated").await;
        b.menu("the host's button", "document.querySelector('.new-host > button')").await;
        b.pick("Activate").await;
        b.sees("the host activated", "!document.querySelector('.host-note')").await;
    }

    // Open folder: its folders listed as it's typed, the keys going through them.
    b.press("Open folder", &button(".session-sidebar", "Open folder"), 0).await;
    if b.sees("the host's folders", "document.querySelectorAll('.folder-rows li').length > 0 && document.activeElement.closest('.open-folder')").await {
        b.types("~/pro").await;
        b.sees("the folders it begins", "document.querySelectorAll('.folder-rows li').length == 1").await;
        b.key("Tab", 0).await;
        b.sees("gone into", "document.querySelector('.open-folder input').value.endsWith('/projects/') && document.querySelectorAll('.folder-rows li').length == 3").await;
        b.key("ArrowDown", 0).await;
        b.sees("the first folder picked", "document.querySelector('.folder-rows li.picked')?.textContent == 'notes'").await;
        b.page("bar-open-folder").await;
        b.key("Enter", 0).await;
        b.sees("gone into the one picked", "document.querySelector('.open-folder input').value.endsWith('/projects/notes/')").await;
        b.key("ArrowUp", 1).await;
        b.sees("the folder above", "document.querySelector('.open-folder input').value.endsWith('/projects/')").await;
        b.types("~/projects/notes").await;
        b.key("Enter", 0).await;
        b.sees("a blank chat there", "!document.querySelector('dialog[open]') && document.querySelector('.headerbar h1')?.textContent == 'New session'").await;
        b.back().await;
    }

    // A row's menu, and Rename from it and with F2 (of one that isn't running: a running one's agent is asked, and the
    // stand-in, waiting on a permission, never answers).
    if b.menu("a chat's row", &row(crate::cards::TITLE)).await {
        b.page("bar-menu").await;
        b.pick("Rename").await;
        b.names("Rename", "Each kind of call").await;
        b.sees("the new name", &row("Each kind of call")).await;
        b.eval(&format!("{}.focus()", row("Each kind of call"))).await;
        b.key("F2", 0).await;
        b.names("Rename with F2", crate::cards::TITLE).await;
        b.sees("the old name", &row(crate::cards::TITLE)).await;
    }

    // Move to Group: a new one, its chat in it; the filter; renamed, deleted, brought back.
    if b.menu("a chat's row", &row(LISTING)).await {
        b.pick("Move to Group").await;
        b.sees("the groups", &item("New Group…")).await;
        b.page("bar-move-to-group").await;
        b.pick("New Group…").await;
        b.names("New Group", "Errands").await;
        b.press("the groups' filter", "document.querySelectorAll('.bar-filters .filter-button')[1]", 0).await;
        let errands = "[...document.querySelectorAll('.bar-filters .filter-menu li button')].find(b => b.textContent.trim() == 'Errands')";
        b.sees("the group in the filter", errands).await;
        b.page("bar-groups").await;
        b.press("the group", errands, 0).await;
        b.sees("only its chats", &format!("{} && document.querySelectorAll('.session-sidebar .chat-row:not(.selected)').length == 1", row(LISTING))).await;
        b.menu("the group's row", errands).await;
        b.page("bar-group-menu").await;
        b.pick("Rename Group…").await;
        b.names("Rename Group", "Chores").await;
        let chores = errands.replace("Errands", "Chores");
        b.sees("its new name", &chores).await;
        b.menu("the group's row", &chores).await;
        b.pick("Delete Group").await;
        b.sees("said, with Undo", "document.querySelector('.status-line .link-button')").await;
        b.press("Undo", "document.querySelector('.status-line .link-button')", 0).await;
        b.press("the groups' filter", "document.querySelectorAll('.bar-filters .filter-button')[1]", 0).await;
        b.sees("the group back", &chores).await;
        b.menu("the group's row", &chores).await;
        b.pick("Delete Group").await;
        b.sees("the group gone", &format!("!({chores})")).await;
        b.page("bar-group-deleted").await;
        b.press("Created", "[...document.querySelectorAll('.group-by button')].find(b => b.textContent.trim() == 'Created')", 0).await;
        b.sees("grouped by day", "[...document.querySelectorAll('.sidebar-folder')].every(h => h.textContent.trim() != 'shop')").await;
        b.page("bar-by-day").await;
        // (as it was picked, after a reload)
        b.eval("location.reload()").await;
        b.sees("the page again, by day still", "document.querySelectorAll('.chat-row').length >= 4 && [...document.querySelectorAll('.sidebar-folder')].every(h => h.textContent.trim() != 'shop')").await;
        b.back_if_open().await;
        b.press("the groups' filter", "document.querySelectorAll('.bar-filters .filter-button')[1]", 0).await;
        b.press("Folder", "[...document.querySelectorAll('.group-by button')].find(b => b.textContent.trim() == 'Folder')", 0).await;
        b.sees("grouped by folder", "[...document.querySelectorAll('.sidebar-folder')].some(h => h.textContent.trim() == 'shop')").await;
    }
    b.press("the hosts' filter", "document.querySelector('.bar-filters .filter-button')", 0).await;
    b.sees("the hosts", "document.querySelector('.bar-filters .filter-menu li')?.offsetParent").await;
    b.page("bar-hosts").await;
    b.press("the hosts' filter", "document.querySelector('.bar-filters .filter-button')", 0).await;

    // Promoted, its settings, turned back.
    if b.menu("a chat's row", &row(LISTING)).await {
        b.pick("Promote").await;
        b.sees("Promote", "document.querySelector('.bot-settings .avatar')").await;
        b.types("Otter").await;
        b.page("bar-promote").await;
        b.key("Enter", 0).await;
        b.sees("the Bot's tall row", &format!("{}?.closest('.bot-row')", row("Otter"))).await;
        b.page("bar-bot").await;
        if b.menu("the Bot's row", &row("Otter")).await {
            b.page("bar-bot-menu").await;
            b.pick("Bot Settings").await;
            b.sees("Bot Settings", "document.querySelector('.bot-settings .avatar')").await;
            // (a picture drawn here, as one chosen would be read)
            b.eval("(async () => { const c = document.createElement('canvas'); c.width = 600; c.height = 400; const g = c.getContext('2d'); g.fillStyle = '#2a7'; g.fillRect(0, 0, 600, 400);
                const blob = await new Promise(r => c.toBlob(r)); const d = new DataTransfer(); d.items.add(new File([blob], 'otter.png', {type: 'image/png'}));
                const i = document.querySelector('.bot-settings input[type=file]'); i.files = d.files; i.dispatchEvent(new Event('change', {bubbles: true})); })()").await;
            b.sees("the picture chosen", "document.querySelector('.bot-face img')?.naturalWidth == 256").await;
            b.page("bar-bot-settings").await;
            b.press("Save", &button("dialog", "Save"), 0).await;
            b.sees("its picture in its row", &format!("{}?.querySelector('.avatar img')", row("Otter"))).await;
        }
        if b.menu("the Bot's row", &row("Otter")).await {
            b.pick("Access").await;
            b.sees("who may manage it", "document.querySelectorAll('.access-pill').length >= 2").await;
            b.press("the field", "document.querySelector('.access-field input')", 0).await;
            b.sees("who may be added", "document.querySelector('.access-offers li')?.offsetParent").await;
            b.page("bar-access").await;
            b.types("Every").await;
            b.key("Enter", 0).await;
            b.sees("Everybody let in", "document.querySelector('.access-field').textContent.includes('Everybody')").await;
            b.press("Close", &button("dialog", "Close"), 0).await;
        }
        if b.menu("the Bot's row", &row("Otter")).await {
            b.pick("Turn Back into a Chat").await;
            b.sees("a chat again", &format!("{} && !({})?.closest('.bot-row')", row(LISTING), row(LISTING))).await;
        }
    }

    // New session under a chat: shown there before it's sent.
    if b.menu("a chat's row", &row(CHECKOUT)).await {
        b.pick("New session").await;
        b.sees("the child's blank chat", "document.querySelector('.headerbar h1')?.textContent == 'New session'").await;
        b.back().await;
        // (a phone shows the chat or the list, never both)
        if !mobile {
            b.sees("under its parent", "document.querySelector('.chat-row.pending.sub-row')").await;
            b.page("bar-child").await;
        }
    }

    // Several picked together (a pointer's: a phone has no Ctrl).
    if !mobile {
        b.press("a chat picked", &row(LISTING), 2).await;
        b.press("another picked", &row("Long chat"), 2).await;
        b.sees("both picked", "document.querySelectorAll('.chat-row.picked').length == 2").await;
        if b.menu("the chats picked", &row(LISTING)).await {
            b.page("bar-picked").await;
            b.pick("Move 2 Chats to Trash…").await;
            b.sees("asked first", "document.querySelector('dialog[open] .destructive-action')").await;
            b.page("bar-trash-picked").await;
            b.key("Escape", 0).await;
            b.sees("let be", "!document.querySelector('dialog[open]')").await;
        }
        b.eval(&format!("{}.focus()", row(LISTING))).await;
        b.key("Escape", 0).await;
        b.sees("none picked", "!document.querySelector('.chat-row.picked')").await;

        // Dragged under another, then into a group's heading at the foot.
        let drag = |from: &str, to: &str| format!("(async () => {{ const d = new DataTransfer(), from = {from}; const send = (e, kind) => e.dispatchEvent(new DragEvent(kind, {{bubbles: true, cancelable: true, dataTransfer: d}}));
            send(from, 'dragstart'); await new Promise(r => setTimeout(r, 150)); const to = {to}; send(to, 'dragover'); await new Promise(r => setTimeout(r, 100)); window.__over = !!document.querySelector('.drop-here');
            return [window.__over, !!document.querySelector('.group-drops')]; }})()");
        let end = |from: &str, to: &str| format!("(() => {{ const d = new DataTransfer(); const send = (e, kind) => e.dispatchEvent(new DragEvent(kind, {{bubbles: true, cancelable: true, dataTransfer: d}})); const from = {from}; send({to}, 'drop'); send(from, 'dragend'); }})()");
        let (from, to) = (row("Long chat"), row(LISTING));
        let lit = b.eval(&drag(&from, &to)).await;
        if lit != json!([true, true]) {
            b.walk.failures.push(format!("drag {}: the row under it and the groups at the foot lit: {lit}", b.walk.name));
        }
        b.page("bar-drag").await;
        b.eval(&end(&from, &to)).await;
        b.sees("put under it", &format!("{}?.closest('.sub-row')", row("Long chat"))).await;
        let none = "[...document.querySelectorAll('.group-drop')].at(-1)";
        b.eval(&drag(&from, none)).await;
        b.eval(&end(&from, none)).await;
        b.sees("out from under it", &format!("{} && !({})?.closest('.sub-row')", row("Long chat"), row("Long chat"))).await;
    }

    // Archived and back; the chat written in here, to the trash.
    if b.menu("a chat's row", &row("Long chat")).await {
        b.pick("Archive").await;
        let archived = "[...document.querySelectorAll('.sidebar-group')].find(g => g.querySelector('.sidebar-folder')?.textContent.trim() == 'Archived')";
        b.sees("Archived, folded", &format!("({archived})?.classList.contains('folded')")).await;
        b.press("Archived opened", &format!("({archived})?.querySelector('.folder-arrow')"), 0).await;
        b.sees("the chat in it", &format!("({archived})?.contains({})", row("Long chat"))).await;
        b.page("bar-archived").await;
        if b.menu("the archived chat", &row("Long chat")).await {
            b.pick("Unarchive").await;
            b.sees("back in its folder", &format!("{} && !({archived})?.contains({})", row("Long chat"), row("Long chat"))).await;
        }
    }
    if b.menu("the chat begun here", &row("Plan the summer sale")).await {
        b.pick("Move to Trash").await;
        b.sees("asked first", "document.querySelector('dialog[open] .destructive-action')").await;
        b.page("bar-trash").await;
        b.press("Move to Trash", &button("dialog", "Move to Trash"), 0).await;
        b.sees("gone", &format!("!({})", row("Plan the summer sale"))).await;
    }
    let _ = b.eval(&click_text("Inbox")).await;
    b.back().await;
    let _ = rig;
}

impl Bar<'_, '_> {
    /// A phone's reload puts back the chat that was open over the list.
    async fn back_if_open(&mut self) {
        if self.mobile && self.eval("document.querySelector('.baude-window').classList.contains('chat-open')").await == json!(true) {
            self.back().await;
        }
    }
}
