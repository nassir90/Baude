//! The account's settings, the desktop's settings.json for the web: kept by the server, the same on every page signed
//! in to it. A change shows here at once and goes to the server key by key, one request at a time; what another page
//! changes comes in over the hosts' socket.

use std::collections::BTreeMap;

use client_core::state::Settings;
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Map, Value};

use crate::{overlay::Over, server};

#[derive(Default)]
struct Kept {
    /// As the server last said them.
    server: Map<String, Value>,
    /// Changes the server hasn't answered yet, oldest first.
    waiting: Vec<Map<String, Value>>,
    sending: bool,
}

#[derive(Clone, Copy)]
pub struct Saved {
    now: RwSignal<Settings>,
    /// The server has said them: till it has there's nothing to change (a key would be written over unread).
    known: RwSignal<bool>,
    kept: StoredValue<Kept>,
    over: Over,
}

fn put(into: &mut Map<String, Value>, change: &Map<String, Value>) {
    for (key, value) in change {
        if value.is_null() {
            into.remove(key);
        } else {
            into.insert(key.clone(), value.clone());
        }
    }
}

fn as_map(settings: &Settings) -> Map<String, Value> {
    match serde_json::to_value(settings) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

impl Saved {
    pub fn new(over: Over) -> Self {
        Self { now: RwSignal::new(Settings::default()), known: RwSignal::new(false), kept: StoredValue::new(Kept::default()), over }
    }

    /// Reads them, and is read again when they change.
    pub fn with<R>(&self, read: impl FnOnce(&Settings) -> R) -> R {
        self.now.with(read)
    }

    pub fn with_untracked<R>(&self, read: impl FnOnce(&Settings) -> R) -> R {
        self.now.with_untracked(read)
    }

    /// Whether the server has said them yet.
    pub fn known(&self) -> bool {
        self.known.get()
    }

    /// The server's, as it sends them.
    pub fn came(&self, settings: BTreeMap<String, Value>) {
        self.kept.update_value(|k| k.server = settings.into_iter().collect());
        self.show();
        self.known.set(true);
    }

    /// The server's with what's still to reach it over them.
    fn show(&self) {
        let shown = self.kept.with_value(|k| {
            let mut all = k.server.clone();
            k.waiting.iter().for_each(|change| put(&mut all, change));
            all
        });
        if let Ok(settings) = serde_json::from_value::<Settings>(Value::Object(shown))
            && self.now.with_untracked(|now| as_map(now) != as_map(&settings))
        {
            self.now.set(settings);
        }
    }

    /// Changes them, here and at the server; one it doesn't take is put back, and why said in the status line.
    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        if !self.known.get_untracked() {
            return;
        }
        let mut settings = self.now.get_untracked();
        let before = as_map(&settings);
        change(&mut settings);
        let mut changed = as_map(&settings);
        for key in before.keys().filter(|k| !changed.contains_key(*k)).cloned().collect::<Vec<_>>() {
            changed.insert(key, Value::Null);
        }
        changed.retain(|key, value| before.get(key) != Some(value));
        if changed.is_empty() {
            return;
        }
        self.kept.update_value(|k| k.waiting.push(changed));
        self.show();
        self.send();
    }

    fn send(&self) {
        let saved = *self;
        let Some(first) = self.kept.try_update_value(|k| {
            let first = k.waiting.first().filter(|_| !k.sending).cloned();
            k.sending |= first.is_some();
            first
        }).flatten() else {
            return;
        };
        spawn_local(async move {
            let answer = server::change_settings(&first).await;
            // (signed out meanwhile: there's no window to tell)
            let there = saved.kept.try_update_value(|k| {
                k.sending = false;
                k.waiting.remove(0);
                if answer.is_ok() {
                    put(&mut k.server, &first);
                }
            });
            if there.is_none() {
                return;
            }
            if let Err(why) = answer {
                saved.over.say(why);
            }
            saved.show();
            saved.send();
        });
    }
}
