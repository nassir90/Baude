//! The box's calls to its chat's host, driven by client-core's draft machine and queue: draft saves and their
//! timers, queue changes, the @ list's catalogue. Each runs on the runtime and its reply comes back on the main loop.

use std::{rc::Rc, time::Duration};

use client_core::{
    composer::{draft::Do, mentions::Space},
    connection::Client,
};
use gtk::glib;
use gtk4 as gtk;
use serde_json::Value;

use super::{Boxed, Composer};

/// A request run on the runtime, its reply (Null for a dropped connection or a timeout) given to done on the main loop.
pub fn ask(client: Client, message: Value, done: impl FnOnce(Value) + 'static) {
    let task = tokio::spawn(async move { client.reply(message).await });
    glib::spawn_future_local(async move {
        let reply = match task.await {
            Ok(Ok(reply)) => reply,
            _ => Value::Null,
        };
        done(reply);
    });
}

impl Composer {
    /// The host the box's draft is saved on (its chat's), for the draft machine's saves.
    pub fn set_client(&self, client: Option<Client>) {
        *self.client.borrow_mut() = client;
    }

    /// What the draft machine asked for, done: saves sent, timers set.
    pub fn run(self: &Rc<Self>, dos: Vec<Do>) {
        for action in dos {
            match action {
                Do::Timer { id, ms } => {
                    let weak = Rc::downgrade(self);
                    glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                        if let Some(me) = weak.upgrade() {
                            let dos = me.draft.borrow_mut().fire(id, &mut Boxed(&me));
                            me.run(dos);
                        }
                    });
                }
                Do::Save { message, ticket } => {
                    let Some(client) = self.client.borrow().clone() else {
                        continue;
                    };
                    let weak = Rc::downgrade(self);
                    ask(client, message, move |reply| {
                        if let Some(me) = weak.upgrade() {
                            let (_left, dos) =
                                me.draft.borrow_mut().saved(ticket, &reply, &mut Boxed(&me));
                            me.run(dos);
                        }
                    });
                }
            }
        }
    }

    /// Typed by hand (not put in): the draft machine told, its save timed.
    pub fn typed(self: &Rc<Self>) {
        if self.is_putting() {
            return;
        }
        let send = self.state.borrow_mut().send_id.take();
        let dos = self
            .draft
            .borrow_mut()
            .typed(send.as_deref(), &mut Boxed(self));
        self.run(dos);
    }

    /// The box shown for a chat (key: its id; None: a new chat), its host's draft d: the draft machine opened on it.
    pub fn open_draft(
        self: &Rc<Self>,
        key: Option<&str>,
        hosted: bool,
        d: Option<&Value>,
        dirty: bool,
        epoch: i64,
        base: &str,
    ) {
        let dos =
            self.draft
                .borrow_mut()
                .open(key, hosted, d, dirty, epoch, base, &mut Boxed(self));
        self.run(dos);
    }

    /// Another head's draft for the open chat (draft_changed).
    pub fn draft_came(self: &Rc<Self>, d: &Value) {
        let dos = self.draft.borrow_mut().came(d, &mut Boxed(self));
        self.run(dos);
    }

    /// A queue change sent to the chat's host; its reply given to done.
    pub fn queue_op(self: &Rc<Self>, session: &str, op: Value, done: impl FnOnce(Value) + 'static) {
        let Some(client) = self.client.borrow().clone() else {
            done(Value::Null);
            return;
        };
        let mut message = serde_json::json!({"op": "queue", "session": session});
        if let Some(fields) = op.as_object() {
            for (k, v) in fields {
                message[k] = v.clone();
            }
        }
        ask(client, message, done);
    }

    /// The @ list's catalogue for the chat's folder fetched from its host (catalogue): asked again while it's busy
    /// finding, so the list fills in.
    pub fn fetch_catalogue(self: &Rc<Self>, cwd: String, host: String) {
        let Some(client) = self.client.borrow().clone() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let message = serde_json::json!({"op": "catalogue", "cwd": cwd, "wait": false});
        ask(client, message, move |reply| {
            let Some(me) = weak.upgrade() else { return };
            let items: Vec<_> = reply["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(client_core::composer::mentions::RefItem::from_catalogue)
                .collect();
            let busy = reply["busy"] == true;
            if items.is_empty() && reply.is_null() {
                return;
            }
            me.state.borrow_mut().space = Some(Space::new(items, Some(host.clone()), busy));
            me.restyle();
            if busy {
                let weak = Rc::downgrade(&me);
                glib::timeout_add_local_once(Duration::from_secs(1), move || {
                    if let Some(me) = weak.upgrade() {
                        me.fetch_catalogue(cwd, host);
                    }
                });
            }
        });
    }
}
