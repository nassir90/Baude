//! A box's draft kept by its host (boxdraft.py's BoxDraft), for the web's boxes: client-core's BoxDraft given the
//! box's text, the host's connection and the browser's timers. What's typed is saved to the host a moment after
//! typing stops; another device's typing comes in; the draft is back in the box after a reload, on any device.

use std::{cell::RefCell, rc::Rc, time::Duration};

use client_core::{
    boxdraft::{BoxDraft, Draft, Flight, Io},
    rt,
};
use leptos::{prelude::*, task::spawn_local};
use serde_json::Value;

/// Which box: a chat's (draft_save's session) or an ask's (its ask), on its host.
#[derive(Clone, PartialEq)]
pub struct Whose {
    pub host: String,
    pub field: &'static str,
    pub key: String,
}

struct Inner {
    draft: BoxDraft,
    /// Bumped whenever a timer is set or cancelled: a timer that fires late finds it changed and does nothing.
    timer: u64,
    retry: u64,
}

#[derive(Clone)]
struct WebIo {
    whose: Whose,
    /// Its own handle on the hosts: its timers and saves run outside the page's reactive scope.
    network: client_core::network::Network,
    text: RwSignal<String>,
    inner: Rc<RefCell<Inner>>,
    /// The timers set while BoxDraft had the box (they're started once it's let go of).
    later: Rc<RefCell<Vec<(bool, Option<u32>)>>>,
    saves: Rc<RefCell<Vec<(Value, Flight)>>>,
    /// Text BoxDraft put in the box, put there once it's let go of (setting it runs the page's effects).
    putting: Rc<RefCell<Option<String>>>,
}

impl Io for WebIo {
    fn read(&self) -> String {
        self.putting
            .borrow()
            .clone()
            .unwrap_or_else(|| self.text.get_untracked())
    }

    fn caret(&self) -> [usize; 2] {
        let end = self.text.with_untracked(|t| t.chars().count());
        [end, end]
    }

    fn put(&mut self, text: &str, _caret: Option<[usize; 2]>) {
        *self.putting.borrow_mut() = Some(text.to_owned());
    }

    fn hosted(&self) -> bool {
        self.network.client(&self.whose.host).is_some()
    }

    fn save(&mut self, message: Value, flight: Flight) {
        self.saves.borrow_mut().push((message, flight));
    }

    fn timer(&mut self, ms: Option<u32>) {
        self.later.borrow_mut().push((false, ms));
    }

    fn retry(&mut self, ms: Option<u32>) {
        self.later.borrow_mut().push((true, ms));
    }
}

impl WebIo {
    /// What BoxDraft asked for while it had the box, done now: its saves sent, its timers started.
    fn run(&self) {
        if let Some(text) = self.putting.borrow_mut().take() {
            self.text.set(text);
        }
        let saves = std::mem::take(&mut *self.saves.borrow_mut());
        for (message, flight) in saves {
            let io = self.clone();
            let client = self.network.client(&self.whose.host);
            spawn_local(async move {
                let reply = match client {
                    Some(client) => match client.request(message).await {
                        Ok(mut replies) => rt::timeout(Duration::from_secs(30), replies.recv())
                            .await
                            .ok()
                            .and_then(Result::ok),
                        Err(_) => None,
                    },
                    None => None,
                };
                io.with(move |draft, io| draft.done(io, flight, reply.as_ref()));
            });
        }
        let timers = std::mem::take(&mut *self.later.borrow_mut());
        for (retry, ms) in timers {
            let generation = {
                let Ok(mut inner) = self.inner.try_borrow_mut() else {
                    continue;
                };
                let slot = if retry {
                    &mut inner.retry
                } else {
                    &mut inner.timer
                };
                *slot += 1;
                *slot
            };
            let Some(ms) = ms else { continue };
            let io = self.clone();
            spawn_local(async move {
                rt::sleep(Duration::from_millis(ms.into())).await;
                let now = io
                    .inner
                    .try_borrow()
                    .map(|inner| if retry { inner.retry } else { inner.timer });
                if now.is_ok_and(|now| now == generation) {
                    io.with(move |draft, io| {
                        if retry {
                            draft.retry_due(io)
                        } else {
                            draft.due(io)
                        }
                    });
                }
            });
        }
    }

    /// BoxDraft given the box, then what it asked for done. A box edit can set off another of its handlers while
    /// one runs (the page runs effects as the text changes): that one waits for the next turn.
    fn with(&self, act: impl FnOnce(&mut BoxDraft, &mut WebIo) + 'static) {
        self.with_tries(act, 3);
    }

    fn with_tries(&self, act: impl FnOnce(&mut BoxDraft, &mut WebIo) + 'static, tries: u32) {
        let mut io = self.clone();
        match self.inner.try_borrow_mut() {
            Ok(mut inner) => act(&mut inner.draft, &mut io),
            Err(_) if tries > 0 => {
                let again = self.clone();
                spawn_local(async move { again.with_tries(act, tries - 1) });
                return;
            }
            Err(_) => return,
        }
        self.run();
    }
}

/// A box's draft, kept by its host while the box is shown: give it what's typed (typed) and what's sent (sent).
#[derive(Clone)]
pub struct HostDraft {
    io: Option<WebIo>,
}

impl HostDraft {
    /// The draft of whose box, its words in text: its host's draft put in as it's opened, and kept up as it comes.
    pub fn open(whose: Option<Whose>, text: RwSignal<String>) -> Self {
        let Some(whose) = whose else {
            return Self { io: None };
        };
        let io = WebIo {
            network: crate::app::shell().network.clone(),
            whose: whose.clone(),
            text,
            inner: Rc::new(RefCell::new(Inner {
                draft: BoxDraft::new(whose.field, whose.key.clone()),
                timer: 0,
                retry: 0,
            })),
            later: Rc::default(),
            saves: Rc::default(),
            putting: Rc::default(),
        };
        let shell = crate::app::shell();
        // (the host's draft of this box, as the network has it now)
        let hosted = Memo::new({
            let (shell, whose) = (shell.clone(), whose.clone());
            move |_| {
                shell.read(|app| {
                    let host = app.hosts.remotes.get(&whose.host)?;
                    let kept = match whose.field {
                        "ask" => host
                            .ask_drafts
                            .get(&whose.key)
                            .cloned()
                            .flatten()
                            .or_else(|| {
                                host.inbox
                                    .iter()
                                    .find(|a| a.id == whose.key)?
                                    .draft
                                    .clone()
                                    .flatten()
                            }),
                        _ => host.chat_drafts.get(&whose.key).cloned().flatten(),
                    }?;
                    serde_json::to_string(&kept).ok()
                })
            }
        });
        let first = hosted
            .get_untracked()
            .and_then(|json| Draft::from_json(&serde_json::from_str(&json).ok()?));
        io.with(|draft, io| draft.open(io, first, false, 0, ""));
        {
            let io = io.clone();
            Effect::new(move |previous: Option<Option<String>>| {
                let now = hosted.get();
                if previous.is_some_and(|p| p != now) {
                    let came = now
                        .as_deref()
                        .and_then(|json| Draft::from_json(&serde_json::from_str(json).ok()?));
                    io.with(|draft, io| draft.came(io, came));
                }
                now
            });
        }
        {
            // (the page has one thread: the box's state goes with the box)
            let io = send_wrapper::SendWrapper::new(io.clone());
            on_cleanup(move || {
                io.with(|draft, io| {
                    draft.flush(io);
                    draft.close(io);
                })
            });
        }
        Self { io: Some(io) }
    }

    /// Something typed (sent: the words a send just took out of the box).
    pub fn typed(&self, sent: Option<&str>) {
        if let Some(io) = &self.io {
            let sent = sent.map(str::to_owned);
            io.with(move |draft, io| draft.typed(io, sent.as_deref()));
        }
    }
}
