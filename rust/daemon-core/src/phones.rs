//! A Bot's browser on a phone (baudelib/phonebrowser.py): the Android app says it's showing a Bot of this host's
//! browser (emission_serve), and from then on that Bot's browser tools' requests here are carried to it on its
//! connection (emission_call), its answer back (emission_answer), instead of to this host's Emission. Once it's
//! Emission's again, the Bot's next request there is told so.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::types as wire;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::{
    emission::HOST_WAIT,
    server::{Host, Server, error, req_of},
    state::{encode, truthy},
    wording::say,
};

const GONE: &str = "the phone's browser closed before it answered";

/// A note to a Bot's Emission here: (bot, why, urls, note).
type Note = (String, Option<String>, Vec<String>, String);

pub(crate) struct Phones {
    serving: BTreeMap<String, u64>,
    waiting: BTreeMap<String, (u64, String, oneshot::Sender<Value>)>,
    prefix: String,
    ids: u64,
    notes: Option<mpsc::UnboundedSender<Note>>,
}

impl Default for Phones {
    fn default() -> Self {
        let mut bytes = [0u8; 4];
        let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
        Self {
            serving: BTreeMap::new(),
            waiting: BTreeMap::new(),
            prefix: hex::encode(bytes),
            ids: 0,
            notes: None,
        }
    }
}

/// The Bots whose browser is on a phone now, as listings say (on_phone).
static ON_PHONE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(crate) fn on_phone(sid: &str) -> bool {
    ON_PHONE.lock().unwrap().contains(sid)
}

impl Phones {
    pub fn phone(&self, bot: &str) -> Option<u64> {
        self.serving.get(bot).copied()
    }

    fn listed(&self) {
        *ON_PHONE.lock().unwrap() = self.serving.keys().cloned().collect();
    }

    /// conn's requests (bot's only, if it's given) answered as gone.
    fn fail(&mut self, conn: u64, bot: Option<&str>) {
        self.waiting
            .retain(|_, (c, b, _)| !(*c == conn && bot.is_none_or(|bot| bot == b)));
    }
}

fn note(server: &mut Server, n: Note) {
    if server.phones.notes.is_none() {
        let (tx, mut rx) = mpsc::unbounded_channel::<Note>();
        tokio::spawn(async move {
            while let Some((bot, why, urls, note)) = rx.recv().await {
                let _ = tokio::task::spawn_blocking(move || {
                    crate::emission::noted(&bot, why.as_deref(), &urls, &note)
                })
                .await;
            }
        });
        server.phones.notes = Some(tx);
    }
    let _ = server.phones.notes.as_ref().unwrap().send(n);
}

/// emission_serve {bot, on}: a phone showing that Bot's browser (on), or not now (urls, note).
pub(crate) fn serve(server: &mut Server, conn: u64, msg: &Value) {
    let Some(bot) = msg["bot"]
        .as_str()
        .filter(|b| !b.is_empty())
        .map(str::to_owned)
    else {
        server.send(conn, error(msg, "emission_serve needs a Bot's id"));
        return;
    };
    if !truthy(&msg["on"]) {
        let had = server.phones.serving.get(&bot) == Some(&conn);
        if had {
            server.phones.serving.remove(&bot);
        }
        server.phones.fail(conn, Some(&bot));
        if had {
            let urls = msg["urls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|u| u.as_str().map(str::to_owned))
                .collect();
            let said = msg["note"].as_str().unwrap_or_default().to_owned();
            note(
                server,
                (
                    bot.clone(),
                    Some("the phone closed it".to_owned()),
                    urls,
                    said,
                ),
            );
            server.phones.listed();
            server.dirty = true;
        }
        server.send(
            conn,
            encode(wire::EmissionServing {
                req: req_of(msg),
                bot: Some(bot),
                on: Some(false),
                ..Default::default()
            }),
        );
        return;
    }
    if !server
        .sessions
        .get(&bot)
        .is_some_and(|s| s.meta.bot.is_some())
    {
        server.send(conn, error(msg, say("host_errors.no_such_bot", &[])));
        return;
    }
    server.send(
        conn,
        encode(wire::EmissionServing {
            req: req_of(msg),
            bot: Some(bot.clone()),
            on: Some(true),
            ..Default::default()
        }),
    );
    note(server, (bot.clone(), None, Vec::new(), String::new()));
    let was = server.phones.serving.insert(bot.clone(), conn);
    if let Some(was) = was.filter(|w| *w != conn) {
        server.phones.fail(was, Some(&bot));
        server.send(
            was,
            encode(wire::EmissionUnserved {
                bot: Some(bot),
                why: Some(say("host_errors.another_phone", &[])),
                ..Default::default()
            }),
        );
    }
    server.phones.listed();
    server.dirty = true;
}

/// call (a Bot's tools' request) carried to the phone showing bot's browser: its answer, or what went wrong.
pub(crate) async fn call(host: &Host, bot: &Value, call: &Value) -> Result<Value, String> {
    let (rx, rid) = {
        let mut server = host.lock().unwrap();
        let bid = bot["id"].as_str().unwrap_or_default().to_owned();
        let Some(conn) = server.phones.phone(&bid) else {
            return Err(GONE.to_owned());
        };
        server.phones.ids += 1;
        let rid = format!("{}-{}", server.phones.prefix, server.phones.ids);
        let (tx, rx) = oneshot::channel();
        server
            .phones
            .waiting
            .insert(rid.clone(), (conn, bid.clone(), tx));
        server.send(
            conn,
            json!({"op": "emission_call", "id": rid, "bot": {"id": bid, "name": bot["name"]}, "call": call}),
        );
        (rx, rid)
    };
    let got = tokio::time::timeout(HOST_WAIT, rx).await;
    host.lock().unwrap().phones.waiting.remove(&rid);
    let got = match got {
        Err(_) => return Err("the phone's browser didn't answer in time".to_owned()),
        Ok(Err(_)) => return Err(GONE.to_owned()),
        Ok(Ok(got)) => got,
    };
    if truthy(&got["error"]) {
        return Err(crate::tasks::text_of(&got["error"]));
    }
    let mut result = if got["result"].is_object() {
        got["result"].clone()
    } else {
        json!({})
    };
    if call["op"] == "save_pdf" && !truthy(&call["data"]) {
        let given = result.as_object_mut().unwrap().shift_remove("data");
        let data = given
            .and_then(|d| d.as_str().map(str::to_owned))
            .and_then(|d| STANDARD.decode(d.as_bytes()).ok())
            .unwrap_or_default();
        if !data.starts_with(b"%PDF") {
            return Err("no PDF: the phone's answer had none".to_owned());
        }
        let path = crate::emission::pdf_path(&call["path"], &result["title"], &result["url"])?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, &data))
            .map_err(|e| crate::state::os_text(&e, Some(&path)))?;
        result.as_object_mut().unwrap().shift_remove("name");
        result["path"] = json!(path);
        result["bytes"] = json!(data.len());
    }
    Ok(result)
}

/// emission_answer {id, result | error}: a request's answer, from the phone it went to.
pub(crate) fn answer(server: &mut Server, conn: u64, msg: &Value) {
    let Some(rid) = msg["id"].as_str() else {
        return;
    };
    if server
        .phones
        .waiting
        .get(rid)
        .is_none_or(|(c, _, _)| *c != conn)
    {
        return;
    }
    let (_, _, tx) = server.phones.waiting.remove(rid).unwrap();
    let got = if msg.get("result").is_some() {
        json!({"result": msg["result"]})
    } else {
        json!({"error": if truthy(&msg["error"]) { msg["error"].clone() } else { json!("no answer") }})
    };
    let _ = tx.send(got);
}

/// A connection gone: the Bots it was showing, Emission's again.
pub(crate) fn gone(server: &mut Server, conn: u64) {
    let bots: Vec<String> = server
        .phones
        .serving
        .iter()
        .filter(|(_, c)| **c == conn)
        .map(|(b, _)| b.clone())
        .collect();
    for bot in &bots {
        server.phones.serving.remove(bot);
    }
    server.phones.fail(conn, None);
    for bot in &bots {
        note(
            server,
            (
                bot.clone(),
                Some("the phone's connection went".to_owned()),
                Vec::new(),
                String::new(),
            ),
        );
    }
    if !bots.is_empty() {
        server.phones.listed();
        server.dirty = true;
    }
}
