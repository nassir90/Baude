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
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::{
    emission::HOST_WAIT,
    server::{Host, Server},
    wording::say,
};

const GONE: &str = "the phone's browser closed before it answered";

/// A note to a Bot's Emission here: (bot, why, urls, note).
type Note = (String, Option<String>, Vec<String>, String);

pub(crate) struct Phones {
    serving: BTreeMap<String, u64>,
    waiting: BTreeMap<String, (u64, String, oneshot::Sender<Result<Free, String>>)>,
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

/// What Emission's ops are asked and answer: an object of any JSON (each op's own fields), as the schema has the
/// emission request's call and its reply's result.
pub(crate) type Free = BTreeMap<String, Value>;

/// emission_serve {bot, on}: a phone showing that Bot's browser (on), or not now (urls, note).
pub(crate) fn serve(server: &mut Server, conn: u64, s: &wire::EmissionServe) {
    let req = s.req.clone();
    let Some(bot) = s.bot.clone().filter(|b| !b.is_empty()) else {
        server.send_out(conn, crate::server::failed(req, "emission_serve needs a Bot's id"));
        return;
    };
    if s.on != Some(true) {
        let had = server.phones.serving.get(&bot) == Some(&conn);
        if had {
            server.phones.serving.remove(&bot);
        }
        server.phones.fail(conn, Some(&bot));
        if had {
            let urls = s.urls.clone().unwrap_or_default();
            let said = s.note.clone().unwrap_or_default();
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
        server.send_out(conn, wire::EmissionServing { req, bot: Some(bot), on: Some(false), ..Default::default() });
        return;
    }
    if !server
        .sessions
        .get(&bot)
        .is_some_and(|s| s.meta.bot.is_some())
    {
        server.send_out(conn, crate::server::failed(req, say("host_errors.no_such_bot", &[])));
        return;
    }
    server.send_out(conn, wire::EmissionServing { req, bot: Some(bot.clone()), on: Some(true), ..Default::default() });
    note(server, (bot.clone(), None, Vec::new(), String::new()));
    let was = server.phones.serving.insert(bot.clone(), conn);
    if let Some(was) = was.filter(|w| *w != conn) {
        server.phones.fail(was, Some(&bot));
        server.send_out(
            was,
            wire::EmissionUnserved { bot: Some(bot), why: Some(say("host_errors.another_phone", &[])), ..Default::default() },
        );
    }
    server.phones.listed();
    server.dirty = true;
}

/// call (a Bot's tools' request) carried to the phone showing bot's browser: its answer, or what went wrong.
pub(crate) async fn call(host: &Host, bot: &wire::BotRef, call: &Free) -> Result<Free, String> {
    let (rx, rid) = {
        let mut server = host.lock().unwrap();
        let bid = bot.id.clone();
        let Some(conn) = server.phones.phone(&bid) else {
            return Err(GONE.to_owned());
        };
        server.phones.ids += 1;
        let rid = format!("{}-{}", server.phones.prefix, server.phones.ids);
        let (tx, rx) = oneshot::channel();
        server.phones.waiting.insert(rid.clone(), (conn, bid.clone(), tx));
        server.send_out(
            conn,
            wire::EmissionCall {
                id: Some(rid.clone()),
                bot: Some(wire::BotRef { id: bid, name: bot.name.clone() }),
                call: Some(call.clone()),
                ..Default::default()
            },
        );
        (rx, rid)
    };
    let got = tokio::time::timeout(HOST_WAIT, rx).await;
    host.lock().unwrap().phones.waiting.remove(&rid);
    let mut result = match got {
        Err(_) => return Err("the phone's browser didn't answer in time".to_owned()),
        Ok(Err(_)) => return Err(GONE.to_owned()),
        Ok(Ok(got)) => got?,
    };
    /// What a save_pdf call says, as far as it's read here: its path, whether it carries its PDF itself.
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct PdfAsked {
        #[serde(deserialize_with = "crate::given::string")]
        op: Option<String>,
        #[serde(deserialize_with = "crate::given::string")]
        path: Option<String>,
        #[serde(deserialize_with = "crate::given::truthy")]
        data: bool,
    }
    /// A save_pdf's answer, as far as it's read: the PDF, the page's title and address.
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct PdfSaid {
        #[serde(deserialize_with = "crate::given::string")]
        data: Option<String>,
        #[serde(deserialize_with = "crate::given::string")]
        title: Option<String>,
        #[serde(deserialize_with = "crate::given::string")]
        url: Option<String>,
    }
    let as_json = |m: &Free| serde_json::to_value(m).unwrap_or_default();
    let asked: PdfAsked = crate::given::read_as(&as_json(call)).unwrap_or_default();
    if asked.op.as_deref() == Some("save_pdf") && !asked.data {
        let said: PdfSaid = crate::given::read_as(&as_json(&result)).unwrap_or_default();
        result.remove("data");
        let data = said.data.and_then(|d| STANDARD.decode(d.as_bytes()).ok()).unwrap_or_default();
        if !data.starts_with(b"%PDF") {
            return Err("no PDF: the phone's answer had none".to_owned());
        }
        let path = crate::emission::pdf_path(
            asked.path.as_deref().unwrap_or_default(),
            said.title.as_deref().unwrap_or_default(),
            said.url.as_deref().unwrap_or_default(),
        )?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, &data))
            .map_err(|e| crate::state::os_text(&e, Some(&path)))?;
        result.remove("name");
        result.insert("path".into(), Value::String(path.to_string_lossy().into_owned()));
        result.insert("bytes".into(), Value::from(data.len()));
    }
    Ok(result)
}

/// emission_answer {id, result | error}: a request's answer, from the phone it went to.
pub(crate) fn answer(server: &mut Server, conn: u64, a: &wire::EmissionAnswer) {
    let Some(rid) = a.id.as_deref() else {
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
    let got = match &a.result {
        Some(result) => Ok(result.clone()),
        None => Err(a.error.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| "no answer".into())),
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
