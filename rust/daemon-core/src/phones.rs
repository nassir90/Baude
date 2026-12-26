//! A Bot's browser on a phone: the Android app says it's showing a Bot of this host's
//! browser (emission_serve), and from then on that Bot's browser tools' requests here are carried to it on its
//! connection (emission_call), its answer back (emission_answer), instead of to this host's Emission. Once it's
//! Emission's again, the Bot's next request there is told so.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard, PoisonError},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::types as wire;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::{
    emission::HOST_WAIT,
    outbox::Answerer,
    server::{Host, Server},
    wording::say,
};

const GONE: &str = "the phone's browser closed before it answered";

/// A note to a Bot's Emission here: (bot, why, urls, note).
type Note = (String, Option<String>, Vec<String>, String);

/// Which phones show which Bots' browsers, and what's asked of them: their own state, no lock of the host's needed to ask
/// one or to take its answer (BaudeInternal#618).
#[derive(Default)]
pub(crate) struct Phones(Mutex<State>);

struct State {
    /// By Bot: the connection of the phone that shows its browser.
    serving: BTreeMap<String, (u64, Answerer)>,
    waiting: BTreeMap<String, (u64, String, oneshot::Sender<Result<Free, String>>)>,
    prefix: String,
    ids: u64,
    notes: Option<mpsc::UnboundedSender<Note>>,
}

impl Default for State {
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
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Is a Bot's browser on a phone now?
    pub fn shows(&self, bot: &str) -> bool {
        self.state().serving.contains_key(bot)
    }

    /// emission_answer {id, result | error}: a request's answer, from the phone it went to.
    pub fn answer(&self, conn: u64, a: &wire::EmissionAnswer) {
        let mut state = self.state();
        let Some(rid) = a.id.as_deref().filter(|rid| state.waiting.get(*rid).is_some_and(|(c, ..)| *c == conn)) else {
            return;
        };
        let (.., tx) = state.waiting.remove(rid).unwrap();
        let _ = tx.send(match &a.result {
            Some(result) => Ok(result.clone()),
            None => Err(a.error.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| "no answer".into())),
        });
    }
}

impl State {
    fn listed(&self) {
        *ON_PHONE.lock().unwrap() = self.serving.keys().cloned().collect();
    }

    /// conn's requests (bot's only, if it's given) answered as gone.
    fn fail(&mut self, conn: u64, bot: Option<&str>) {
        self.waiting
            .retain(|_, (c, b, _)| !(*c == conn && bot.is_none_or(|bot| bot == b)));
    }

    fn note(&mut self, n: Note) {
        let notes = self.notes.get_or_insert_with(|| {
            let (tx, mut rx) = mpsc::unbounded_channel::<Note>();
            tokio::spawn(async move {
                while let Some((bot, why, urls, note)) = rx.recv().await {
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::emission::noted(&bot, why.as_deref(), &urls, &note)
                    })
                    .await;
                }
            });
            tx
        });
        let _ = notes.send(n);
    }
}

/// What Emission's ops are asked and answer: an object of any JSON (each op's own fields), as the schema has the
/// emission request's call and its reply's result.
pub(crate) type Free = BTreeMap<String, Value>;

/// emission_serve {bot, on}: a phone showing that Bot's browser (on), or not now (urls, note).
pub(crate) fn serve(server: &mut Server, conn: u64, s: &wire::EmissionServe) {
    let req = s.req.clone();
    let Some(bot) = s.bot.clone().filter(|b| !b.is_empty()) else {
        server.send(conn, crate::server::failed(req, "emission_serve needs a Bot's id"));
        return;
    };
    if s.on != Some(true) {
        let had = {
            let mut state = server.phones.state();
            let had = state.serving.get(&bot).is_some_and(|(c, _)| *c == conn);
            if had {
                state.serving.remove(&bot);
                let (urls, said) = (s.urls.clone().unwrap_or_default(), s.note.clone().unwrap_or_default());
                state.note((bot.clone(), Some("the phone closed it".to_owned()), urls, said));
                state.listed();
            }
            state.fail(conn, Some(&bot));
            had
        };
        server.dirty |= had;
        server.send(conn, wire::EmissionServing { req, bot: Some(bot), on: Some(false), ..Default::default() });
        return;
    }
    if !server
        .sessions
        .get(&bot)
        .is_some_and(|s| s.meta.bot.is_some())
    {
        server.send(conn, crate::server::failed(req, say("host_errors.no_such_bot", &[])));
        return;
    }
    server.send(conn, wire::EmissionServing { req, bot: Some(bot.clone()), on: Some(true), ..Default::default() });
    let to = server.connections[&conn].tx.answerer();
    let was = {
        let mut state = server.phones.state();
        state.note((bot.clone(), None, Vec::new(), String::new()));
        let was = state.serving.insert(bot.clone(), (conn, to)).filter(|(was, _)| *was != conn);
        if let Some((was, _)) = &was {
            state.fail(*was, Some(&bot));
        }
        state.listed();
        was
    };
    if let Some((_, was)) = was {
        let _ = was.send(wire::EmissionUnserved { bot: Some(bot), why: Some(say("host_errors.another_phone", &[])), ..Default::default() });
    }
    server.dirty = true;
}

/// call (a Bot's tools' request) carried to the phone showing bot's browser: its answer, or what went wrong.
pub(crate) async fn call(host: &Host, bot: &wire::BotRef, call: &Free) -> Result<Free, String> {
    let phones = &host.fixed.phones;
    let (rx, rid) = {
        let mut state = phones.state();
        let bid = bot.id.clone();
        let Some((conn, to)) = state.serving.get(&bid).cloned() else {
            return Err(GONE.to_owned());
        };
        state.ids += 1;
        let rid = format!("{}-{}", state.prefix, state.ids);
        let (tx, rx) = oneshot::channel();
        state.waiting.insert(rid.clone(), (conn, bid.clone(), tx));
        let _ = to.send(wire::EmissionCall {
            id: Some(rid.clone()),
            bot: Some(wire::BotRef { id: bid, name: bot.name.clone() }),
            call: Some(call.clone()),
            ..Default::default()
        });
        (rx, rid)
    };
    let got = tokio::time::timeout(HOST_WAIT, rx).await;
    phones.state().waiting.remove(&rid);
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

/// A connection gone: the Bots it was showing, Emission's again.
pub(crate) fn gone(server: &mut Server, conn: u64) {
    let mut state = server.phones.state();
    let bots: Vec<String> = state.serving.iter().filter(|(_, (c, _))| *c == conn).map(|(b, _)| b.clone()).collect();
    for bot in &bots {
        state.serving.remove(bot);
        state.note((bot.clone(), Some("the phone's connection went".to_owned()), Vec::new(), String::new()));
    }
    state.fail(conn, None);
    if !bots.is_empty() {
        state.listed();
        drop(state);
        server.dirty = true;
    }
}
