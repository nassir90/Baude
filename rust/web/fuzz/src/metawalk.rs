//! Meta's walk: its page opened from its row, a message sent to its session on the host (fake claude calls Meta's
//! tools, served by the page through the host's relay), what they did marked in the left bar, a change undone,
//! done again and kept, the conversation back after a reload, and Rotate.

use serde_json::json;

use crate::{Walk, click_text};

/// What's typed in Meta's box and sent.
fn send(text: &str) -> String {
    format!(
        "(() => {{ const t = document.querySelector('.meta-page textarea'); t.value = {};
            t.dispatchEvent(new Event('input', {{bubbles: true}})); document.querySelector('.meta-page .send').click(); return true; }})()",
        json!(text)
    )
}

/// The left bar's row of the chat titled title: how Meta's marked it ("" for not).
fn marked(title: &str, how: &str) -> String {
    format!(
        "[...document.querySelectorAll('.chat-row')].some(r => r.textContent.includes({}) && !!r.querySelector('.meta-mark.meta-{how}'))",
        json!(title)
    )
}

pub async fn walk(walk: &mut Walk<'_>, mobile: bool) {
    let chrome = walk.chrome;
    let _ = chrome
        .eval("[...document.querySelectorAll('.sidebar-action')].find(b => b.textContent.includes('Meta'))?.click()")
        .await;
    if !walk
        .step(
            "meta",
            chrome
                .wait_for(
                    "!!document.querySelector('.meta-page textarea')",
                    "Meta's page",
                )
                .await,
        )
        .await
    {
        return;
    }
    let _ = chrome
        .eval("document.querySelector('.meta-foot button')?.click()")
        .await;
    walk.shot("meta-empty").await;
    walk.check("meta-empty").await;
    // Its session starts on the host; fake claude calls highlight_chats, which the page runs.
    let _ = chrome
        .eval(&send(
            r#"META TOOL highlight_chats {"chats": ["Long chat"]}"#,
        ))
        .await;
    let reply = "[...document.querySelectorAll('.meta-page .message')].some(m => m.textContent.includes('highlight_chats: Highlighted'))";
    if !walk
        .step(
            "meta highlight",
            chrome.wait_longer(reply, "Meta's reply", 300).await,
        )
        .await
    {
        return;
    }
    // (its card has what the tool gave back, as its result came)
    let answered = chrome
        .wait_for(
            "[...document.querySelectorAll('.meta-page .tool-toggle')].some(t => t.textContent == 'Output')",
            "the call's output",
        )
        .await;
    if answered.is_err() {
        let kept = chrome
            .eval("localStorage.getItem('baude.meta')")
            .await
            .unwrap_or_default();
        walk.step(
            "meta output",
            answered.map_err(|e| format!("{e}; Meta kept {kept}")),
        )
        .await;
    }
    if !mobile {
        walk.step(
            "meta highlighted",
            chrome
                .wait_for(&marked("Long chat", "highlighted"), "the highlighted row")
                .await,
        )
        .await;
    }
    // A change to the chats: its box with Keep and Undo, the changes bar, the row marked moved.
    let _ = chrome
        .eval(&send(
            r#"META TOOL move_chats {"chats": ["Long chat"], "group": "Work"}"#,
        ))
        .await;
    let moved = "!!document.querySelector('.meta-page .change-box') && !document.querySelector('.changes-bar').hidden";
    if !walk
        .step(
            "meta move",
            chrome
                .wait_longer(moved, "the change's box and the changes bar", 300)
                .await,
        )
        .await
    {
        return;
    }
    if !mobile {
        walk.step(
            "meta marked",
            chrome
                .wait_for(&marked("Long chat", "moved"), "the moved row's mark")
                .await,
        )
        .await;
    }
    walk.shot("meta-change").await;
    walk.check("meta-change").await;
    // Undone from its box: said so, the bar and the mark gone; done again: back.
    let _ = chrome
        .eval("document.querySelector('.change-box .tool-line button:last-child')?.click()")
        .await;
    let undone = "!!document.querySelector('.change-box.undone') && document.querySelector('.changes-bar').hidden";
    if walk
        .step(
            "meta undo",
            chrome.wait_for(undone, "the change undone").await,
        )
        .await
    {
        let _ = chrome
            .eval("document.querySelector('.change-box .tool-line button:last-child')?.click()")
            .await;
        let redone = "!document.querySelector('.change-box.undone') && !document.querySelector('.changes-bar').hidden";
        walk.step(
            "meta redo",
            chrome.wait_for(redone, "the change done again").await,
        )
        .await;
    }
    // Kept from the bar: the marks go, the change stays.
    let _ = chrome.eval(&click_text("Keep")).await;
    walk.step(
        "meta keep",
        chrome
            .wait_for(
                &format!(
                    "document.querySelector('.changes-bar').hidden && !({})",
                    marked("Long chat", "moved")
                ),
                "the change kept",
            )
            .await,
    )
    .await;
    // A reload: Meta's page and its conversation as they were.
    let _ = chrome.navigate(&walk.url).await;
    walk.step(
        "meta reload",
        chrome
            .wait_for(
                "!!document.querySelector('.meta-page .change-box')",
                "Meta's conversation after a reload",
            )
            .await,
    )
    .await;
    // Its tools still reach the page after the reload: attached again, the host's relay comes to the new connection.
    let _ = chrome
        .wait_for(
            "document.querySelectorAll('.chat-row').length >= 4 && !document.querySelector('.chat-row [title=\"No connection\"]')",
            "the host connected again",
        )
        .await;
    let _ = chrome
        .eval(&send(
            r#"META TOOL highlight_chats {"chats": ["list the files"]}"#,
        ))
        .await;
    let again = "[...document.querySelectorAll('.meta-page .message')].some(m => m.textContent.includes('Highlighted “list the files”'))";
    let after = chrome
        .wait_longer(again, "a tool call after the reload", 300)
        .await;
    let said = chrome
        .eval("document.querySelector('.meta-column')?.innerText ?? ''")
        .await
        .unwrap_or_default();
    walk.step(
        "meta tools after reload",
        after.map_err(|e| format!("{e}; Meta's page said {said}")),
    )
    .await;
    walk.fuzz("meta", 30).await;
    let _ = chrome
        .eval("[...document.querySelectorAll('.sidebar-action')].find(b => b.textContent.includes('Meta'))?.click()")
        .await;
    // Rotate: a new conversation.
    let _ = chrome
        .eval("document.querySelector('.meta-foot button')?.click()")
        .await;
    walk.step(
        "meta rotate",
        chrome
            .wait_for(
                "!document.querySelector('.meta-page .message')",
                "an empty conversation",
            )
            .await,
    )
    .await;
    // Ctrl+M from the Inbox: Meta, its box focused; again: the Inbox back.
    let ctrl_m = "window.dispatchEvent(new KeyboardEvent('keydown', {key: 'm', ctrlKey: true, bubbles: true}))";
    let _ = chrome
        .eval("[...document.querySelectorAll('.sidebar-action')].find(b => b.textContent.includes('Inbox'))?.click()")
        .await;
    let _ = chrome
        .wait_for(
            "!!document.querySelector('.inbox-page, .inbox-list')",
            "the Inbox",
        )
        .await;
    let _ = chrome.eval(ctrl_m).await;
    let shown = chrome
        .wait_for(
            "document.activeElement === document.querySelector('.meta-page textarea')",
            "Meta's box focused by Ctrl+M",
        )
        .await;
    if walk.step("ctrl+m", shown).await {
        let _ = chrome.eval(ctrl_m).await;
        walk.step(
            "ctrl+m again",
            chrome
                .wait_for(
                    "!document.querySelector('.meta-page') && !!document.querySelector('.inbox-page')",
                    "the Inbox back after Ctrl+M again",
                )
                .await,
        )
        .await;
    }
    if mobile {
        let _ = chrome
            .eval("document.querySelector('.headerbar .start button')?.click()")
            .await;
    }
}
