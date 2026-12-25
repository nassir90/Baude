//! What's sent from the box, walked: a message drawn once, however often its chat is left and come back to, and a
//! file of BAUDE_FUZZ_FILE_MB (100) megabytes, whole on its host as it was here.

use std::{io::Write, path::{Path, PathBuf}, time::Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Walk, click_text, rig};

/// How many of your messages say `words`: on the way or in the transcript, each counts.
pub fn said(words: &str) -> String {
    format!("[...document.querySelectorAll('.message.user')].filter(m => m.textContent.includes({})).length", json!(words))
}

pub fn send(words: &str) -> String {
    format!("(() => {{ const t = document.querySelector('.composer textarea'); t.value = {}; t.dispatchEvent(new Event('input', {{bubbles: true}}));
        document.querySelector('.composer .send').click(); return true; }})()", json!(words))
}

/// A file named `name` under `dir`, wherever its host put it.
fn found(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        // (a link, of a chat's folder say, isn't gone into)
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => found(&path, name),
            Ok(kind) if kind.is_file() && entry.file_name().to_string_lossy().ends_with(name) => Some(path),
            _ => None,
        }
    })
}

fn digest(path: &Path) -> Result<(u64, String), String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    let size = std::io::copy(&mut file, &mut sha).map_err(|e| e.to_string())?;
    Ok((size, sha.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

pub async fn walk(walk: &mut Walk<'_>, rig: &rig::Rig, mobile: bool) -> Vec<Value> {
    let chrome = walk.chrome;
    let mut report = Vec::new();
    let open = |title: &'static str| async move {
        if mobile {
            let _ = chrome.eval("document.querySelector('.headerbar .start button')?.click()").await;
        }
        chrome.eval(&click_text(title)).await
    };
    let _ = open(crate::cards::TITLE).await;
    let ready = chrome.wait_for("!!document.querySelector('.composer textarea')", "the box").await;
    if !walk.step("box", ready).await {
        return report;
    }
    // (STEPS: a turn that goes on a while, so the message is looked at before its reply and after)
    let words = format!("STEPS once only {}", walk.name);
    let _ = chrome.eval(&send(&words)).await;
    // (every frame till it's settled: never none after it's first shown, never two)
    let counts = chrome.eval(&format!("(async () => {{ const seen = []; for (let i = 0; i < 180; i++) {{ seen.push({}); await new Promise(r => requestAnimationFrame(r)); }}
        const from = seen.findIndex(n => n > 0); return {{first: from, least: Math.min(...seen.slice(from)), most: Math.max(...seen)}}; }})()", said(&words))).await.unwrap_or_default();
    let mut drawn = vec![json!({"sent": counts})];
    for how in ["left and back", "left and back again", "reloaded"] {
        if how == "reloaded" {
            let _ = chrome.navigate(&rig.url).await;
        } else {
            let _ = open("Fix the checkout total").await;
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            let _ = open(crate::cards::TITLE).await;
        }
        let there = chrome.wait_for(&format!("{} >= 1", said(&words)), "the message sent, back in its chat").await;
        walk.step(how, there).await;
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        drawn.push(json!({how: chrome.eval(&said(&words)).await.unwrap_or_default()}));
    }
    let once = counts["least"] == json!(1) && counts["most"] == json!(1) && drawn[1..].iter().all(|d| d.as_object().is_some_and(|d| d.values().all(|n| n == &json!(1))));
    if !once {
        walk.failures.push(format!("sent once {}: drawn {}", walk.name, json!(drawn)));
    }
    walk.shot("sent-once").await;
    // (that turn over before anything's sent after it: what's sent while it goes on joins it or waits behind it, and
    // the next walk is in this chat too)
    let over = format!("(t => t.slice(t.lastIndexOf({})).includes('All 300 steps done'))(document.querySelector('.chat-column').textContent)", json!(words));
    let over = chrome.wait_longer(&over, "the turn's end", 1800).await;
    walk.step("steps over", over).await;
    report.push(json!({"walk": walk.name, "a_sent_message_drawn": drawn}));
    if mobile {
        return report;
    }

    let megabytes: usize = std::env::var("BAUDE_FUZZ_FILE_MB").ok().and_then(|n| n.parse().ok()).unwrap_or(100);
    let name = format!("takings-{}.bin", walk.name);
    let given = rig.folder().join("to-send").join(&name);
    let made = (|| {
        std::fs::create_dir_all(given.parent()?).ok()?;
        let mut out = std::io::BufWriter::new(std::fs::File::create(&given).ok()?);
        // (no two pieces of it alike: one lost, said twice or out of its place changes its hash)
        let mut n = walk.seed;
        for _ in 0..megabytes * 1_000_000 / 8 {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            out.write_all(&n.to_le_bytes()).ok()?;
        }
        out.flush().ok()
    })();
    if made.is_none() {
        walk.failures.push(format!("file {}: it couldn't be written", walk.name));
        return report;
    }
    let asked = chrome.call("Runtime.evaluate", json!({"expression": "document.querySelector('.composer input[type=file]')"})).await;
    let object = asked.unwrap_or_default()["result"]["objectId"].clone();
    let attached = chrome.call("DOM.setFileInputFiles", json!({"files": [given], "objectId": object})).await.map(drop);
    walk.step("attach", attached).await;
    let chip = chrome.wait_for("!!document.querySelector('.attachment-chip')", "the file's chip").await;
    if !walk.step("attached", chip).await {
        return report;
    }
    walk.shot("file-attached").await;
    let started = Instant::now();
    let words = format!("The takings, whole, {}", walk.name);
    let _ = chrome.eval(&send(&words)).await;
    let _ = chrome.wait_for("!!document.querySelector('.attachment-chip.going')", "the file on its way").await;
    walk.shot("file-going").await;
    let gone = chrome.wait_longer(&format!("!document.querySelector('.attachment-chip') && {} == 1", said(&words)), "the file sent", 4800).await;
    let took = started.elapsed();
    if walk.step("file sent", gone).await {
        let want = digest(&given);
        let aside = given.with_extension("sent");
        // (out of the way, so the one found is its host's)
        let _ = std::fs::rename(&given, &aside);
        let have = found(rig.folder(), &name).map(|path| digest(&path));
        match (want, have) {
            (Ok(want), Some(Ok(have))) if want == have => {
                report.push(json!({"walk": walk.name, "file_bytes": have.0, "sha256": have.1, "sent_ms": took.as_millis()}));
            }
            (want, have) => walk.failures.push(format!("file {}: {want:?} sent, its host has {have:?}", walk.name)),
        }
        walk.shot("file-sent").await;
        let _ = std::fs::remove_file(aside);
        // (and what its turn asks answered)
        let asking = chrome.wait_for("!!document.querySelector('.tool-card.asking .suggested-action')", "the permission it asks").await;
        if walk.step("file's permission", asking).await {
            let _ = chrome.eval("document.querySelector('.tool-card.asking .suggested-action').click()").await;
            let gone = chrome.wait_for("!document.querySelector('.tool-card.asking') && !document.querySelector('.chat-column .spinner')", "its turn's end").await;
            walk.step("file's turn", gone).await;
        }
    }
    walk.problems("files");
    report
}
