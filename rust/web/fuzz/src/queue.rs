//! What's written while a chat's agent is busy, walked: queued under the conversation, there still after a reload,
//! deleted, put back in the box, sent now, and sent by itself as the turn ends.

use serde_json::json;

use crate::{Walk, click_text, files::{said, send}};

/// How many messages wait in the queue that say `words`.
fn waiting(words: &str) -> String {
    format!("[...document.querySelectorAll('.message.waiting')].filter(m => m.textContent.includes({})).length", json!(words))
}

/// The nth button beside the queued message that says `words`: delete, send now, edit.
fn press(words: &str, nth: usize) -> String {
    format!("[...document.querySelectorAll('.message.waiting')].find(m => m.textContent.includes({}))?.querySelectorAll('.waiting-buttons button')[{nth}]?.click()", json!(words))
}

const ASKING: &str = "!!document.querySelector('.tool-card.asking .suggested-action:not(:disabled)')";
const ALLOW: &str = "document.querySelector('.tool-card.asking .suggested-action:not(:disabled)')?.click()";

pub async fn walk(walk: &mut Walk<'_>, mobile: bool) {
    let chrome = walk.chrome;
    if mobile {
        let _ = chrome.eval("document.querySelector('.headerbar .start button')?.click()").await;
    }
    let _ = chrome.eval(&click_text(crate::cards::TITLE)).await;
    let ready = chrome.wait_for("!!document.querySelector('.composer textarea')", "the box").await;
    if !walk.step("queue box", ready).await { return; }
    let name = walk.name.clone();
    let [first, second, third, jump] = ["Drop this", "Change this", "Then **tidy** the tests", "Before the rest"].map(|w| format!("{w} ({name})"));
    // (as the page says it: its Markdown drawn)
    let third_said = format!("Then tidy the tests ({name})");

    // The agent waits on a permission: what's written waits behind it.
    let _ = chrome.eval(&send(&format!("list the files ({name})"))).await;
    let asks = chrome.wait_for(ASKING, "the permission").await;
    if !walk.step("queue busy", asks).await { return; }
    for words in [&first, &second, &third] {
        let _ = chrome.eval(&send(words)).await;
    }
    let all = format!("{} == 1 && {} == 1 && {} == 1 && document.querySelectorAll('.message.waiting').length == 3", waiting(&first), waiting(&second), waiting(&third_said));
    let queued = chrome.wait_for(&all, "three messages queued").await;
    walk.step("queued", queued).await;
    let _ = chrome.eval("document.querySelector('.message.waiting .waiting-buttons button')?.focus()").await;
    walk.shot("queued").await;
    walk.check("queued").await;
    let _ = chrome.navigate(&walk.url.clone()).await;
    let queued = chrome.wait_for(&all, "them queued still after a reload").await;
    walk.step("queued reloaded", queued).await;

    let _ = chrome.eval(&press(&first, 0)).await;
    let gone = chrome.wait_for(&format!("{} == 0 && document.querySelectorAll('.message.waiting').length == 2", waiting(&first)), "the one deleted gone").await;
    walk.step("queue delete", gone).await;
    let _ = chrome.eval("(() => { const t = document.querySelector('.composer textarea'); t.value = 'Typed already'; t.dispatchEvent(new Event('input', {bubbles: true})); })()").await;
    let _ = chrome.eval(&press(&second, 2)).await;
    let back = chrome.wait_for(
        &format!("{} == 0 && (t => t.value === 'Typed already\\n\\n' + {} && document.activeElement === t)(document.querySelector('.composer textarea'))", waiting(&second), json!(second)),
        "the one to be edited in the box, after what was typed",
    ).await;
    walk.step("queue edit", back).await;
    let _ = chrome.eval("(() => { const t = document.querySelector('.composer textarea'); t.value = ''; t.dispatchEvent(new Event('input', {bubbles: true})); })()").await;

    // The turn over: the one left goes by itself, and asks in its turn.
    let _ = chrome.eval(ALLOW).await;
    let went = chrome.wait_longer(&format!("document.querySelectorAll('.message.waiting').length == 0 && {} == 1 && {ASKING}", said(&third_said)), "the last sent as the turn ended", 400).await;
    walk.step("queue sent", went).await;
    let _ = chrome.eval(ALLOW).await;
    let idle = chrome.wait_for(&format!("!({ASKING}) && !document.querySelector('.chat-column .spinner')"), "its turn's end").await;
    walk.step("queue idle", idle).await;

    // Sent now, into the turn going.
    let steps = format!("STEPS for the queue {name}");
    let _ = chrome.eval(&send(&steps)).await;
    let _ = chrome.wait_for("!!document.querySelector('.chat-column .spinner')", "the steps going").await;
    let _ = chrome.eval(&send(&jump)).await;
    let queued = chrome.wait_for(&format!("{} == 1", waiting(&jump)), "one queued behind the steps").await;
    walk.step("queue steps", queued).await;
    let _ = chrome.eval(&press(&jump, 1)).await;
    let over = format!("(t => t.slice(t.lastIndexOf({})).includes('All 300 steps done'))(document.querySelector('.chat-column').textContent)", json!(steps));
    let sent = chrome.wait_for(&format!("{} == 0 && {} == 1 && !{over}", waiting(&jump), said(&jump)), "it said while the steps go on").await;
    walk.step("queue send now", sent).await;
    let done = chrome.wait_longer(&over, "the steps' end", 1800).await;
    walk.step("queue steps over", done).await;
    let once = chrome.wait_for(&format!("{} == 1", said(&jump)), "it said once").await;
    walk.step("queue said once", once).await;
    walk.problems("queue");
}
