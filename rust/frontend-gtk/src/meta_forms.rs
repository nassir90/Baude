//! Meta's forms in its pane (metachat.form_card, metalook.Form): a form Meta brought up (open_form), pinned over the
//! box till it's submitted or cancelled, for the user to finish: its heading, what it says, its fields (filled as
//! Meta fills them: fill_form), what's still wrong, Cancel and its own button (Add, Create, Start); then what came of
//! it. client_core::meta_forms says what each form has and does; this draws it and does it.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
};

use client_core::{
    copy::say,
    meta_forms::{self as mf, Kind, Submit, Values},
    state::HostItem,
};
use gtk::{glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

/// A field's widget, read and put as its kind is.
enum Input {
    Text(gtk::Entry),
    Long(gtk::TextView),
    Choice(gtk::DropDown, Vec<String>),
}

impl Input {
    fn get(&self) -> String {
        match self {
            Input::Text(e) => e.text().to_string(),
            Input::Long(t) => {
                let b = t.buffer();
                b.text(&b.start_iter(), &b.end_iter(), true).to_string()
            }
            Input::Choice(d, values) => values.get(d.selected() as usize).cloned().unwrap_or_default(),
        }
    }

    fn put(&self, value: &str) {
        match self {
            Input::Text(e) => {
                if e.text() != value {
                    e.set_text(value);
                }
            }
            Input::Long(t) => t.buffer().set_text(value),
            Input::Choice(d, values) => {
                if let Some(at) = values.iter().position(|v| v == value) {
                    d.set_selected(at as u32);
                }
            }
        }
    }
}

/// A form up in Meta's pane.
pub struct FormCard {
    pub root: gtk::Box,
    name: String,
    values: RefCell<Values>,
    fields: gtk::Grid,
    inputs: RefCell<Vec<(&'static str, Input)>>,
    problem: gtk::Label,
    submit: gtk::Button,
    cancel: gtk::Button,
    /// Submitted or cancelled: what came of it said, its fields off.
    over: RefCell<Option<String>>,
    /// Putting values in itself (fill_form, a rebuild): not the user's typing.
    putting: std::cell::Cell<bool>,
    /// Its id (open_form's), to find its place by.
    id: RefCell<String>,
}

thread_local! {
    /// The forms up (and done), by id.
    static FORMS: RefCell<HashMap<String, Rc<FormCard>>> = RefCell::default();
    /// Each form's place in Meta's conversation: under the open_form call that brought it up (its card's, made
    /// again as the conversation's drawn again: the latest).
    static SLOTS: RefCell<HashMap<String, gtk::glib::WeakRef<gtk::Box>>> = RefCell::default();
}

/// A form's place in the conversation, under the call that brought it up (metachat.form_slot): it's there once it's
/// done, interleaved with what was said; while it's open it's pinned over the box, where it's worked on.
pub fn slot(holder: &gtk::Box, id: &str) {
    SLOTS.with_borrow_mut(|s| s.insert(id.to_owned(), holder.downgrade()));
    place(id);
}

/// A form put where it goes now: done, in its slot (if it has one yet); open, pinned.
fn place(id: &str) {
    let Some(card) = FORMS.with_borrow(|f| f.get(id).cloned()) else { return };
    if card.over.borrow().is_none() {
        return;
    }
    let Some(slot) = SLOTS.with_borrow(|s| s.get(id).and_then(gtk::glib::WeakRef::upgrade)) else { return };
    if card.root.parent().as_ref() == Some(slot.upcast_ref()) {
        return;
    }
    if let Some(parent) = card.root.parent().and_downcast::<gtk::Box>() {
        parent.remove(&card.root);
    }
    slot.append(&card.root);
}

/// open_form: the form made and pinned over the box.
pub fn open(shell: &Rc<Shell>, holder: &gtk::Box, id: &str, name: &str, values: &Values) -> Result<(), String> {
    let card = FormCard::new(shell, name, values.clone()).ok_or_else(|| format!("No form {name}"))?;
    holder.append(&card.root);
    *card.id.borrow_mut() = id.to_owned();
    FORMS.with_borrow_mut(|f| f.insert(id.to_owned(), card));
    Ok(())
}

/// fill_form: values put in a form that's up; its name and values now.
pub fn fill(shell: &Rc<Shell>, id: &str, given: &Values) -> Result<(String, Values), String> {
    let card = FORMS.with_borrow(|f| f.get(id).cloned()).ok_or_else(|| format!("No form {id:?} of yours: open_form gives a form's id."))?;
    if let Some(over) = card.over.borrow().as_ref() {
        return Err(format!("That form's done already ({over}): open_form brings up another."));
    }
    // (another host: what it offers and its home follow it, as picking one does, unless they're given too)
    let moved = given.get("host").is_some_and(|h| card.values.borrow().get("host") != Some(h));
    if moved {
        let mut values = card.values.borrow_mut();
        for k in ["agent", "folder"] {
            if !given.contains_key(k) {
                values.remove(k);
            }
        }
    }
    card.values.borrow_mut().extend(given.clone());
    let started = shell.network.read(|app| mf::start_values(&card.name, app, &card.values.borrow()));
    *card.values.borrow_mut() = started;
    card.rebuild(shell);
    let values = card.values.borrow().clone();
    Ok((card.name.clone(), values))
}

impl FormCard {
    fn new(shell: &Rc<Shell>, name: &str, values: Values) -> Option<Rc<Self>> {
        let form = shell.network.read(|app| mf::form(name, app, &values))?;
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).css_classes(["meta-form"]).build();
        root.set_margin_bottom(6);
        let pad = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).margin_start(12).margin_end(12).margin_top(10).margin_bottom(10).build();
        pad.append(&gtk::Label::builder().label(&form.heading).xalign(0.0).css_classes(["heading"]).build());
        if !form.body.is_empty() {
            pad.append(&gtk::Label::builder().label(&form.body).xalign(0.0).wrap(true).css_classes(["dim-label"]).build());
        }
        let fields = gtk::Grid::builder().row_spacing(8).column_spacing(12).build();
        pad.append(&fields);
        let problem = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["dim-label", "caption"]).build();
        pad.append(&problem);
        let buttons = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
        let cancel = gtk::Button::builder().label(say("common.cancel", &[])).build();
        let submit = gtk::Button::builder().label(&form.verb).css_classes(["suggested-action"]).build();
        buttons.append(&cancel);
        buttons.append(&submit);
        pad.append(&buttons);
        root.append(&pad);
        let card = Rc::new(Self {
            root,
            name: name.to_owned(),
            values: RefCell::new(values),
            fields,
            inputs: RefCell::default(),
            problem,
            submit: submit.clone(),
            cancel: cancel.clone(),
            over: RefCell::default(),
            putting: std::cell::Cell::new(false),
            id: RefCell::default(),
        });
        card.rebuild(shell);
        let (weak, me) = (Rc::downgrade(shell), Rc::downgrade(&card));
        submit.connect_clicked(move |_| {
            if let (Some(shell), Some(card)) = (weak.upgrade(), me.upgrade()) {
                card.submitted(&shell);
            }
        });
        let me = Rc::downgrade(&card);
        cancel.connect_clicked(move |_| {
            if let Some(card) = me.upgrade() {
                card.finish(say("meta.form_cancelled", &[]));
            }
        });
        Some(card)
    }

    /// Its fields made again for its values (a host picked: what it offers follows), what's wrong said.
    fn rebuild(self: &Rc<Self>, shell: &Rc<Shell>) {
        let values = self.values.borrow().clone();
        let Some(form) = shell.network.read(|app| mf::form(&self.name, app, &values)) else { return };
        while let Some(child) = self.fields.first_child() {
            self.fields.remove(&child);
        }
        let mut inputs = Vec::new();
        self.putting.set(true);
        for (row, field) in form.fields.iter().enumerate() {
            let label = gtk::Label::builder().label(&field.label).xalign(1.0).css_classes(["dim-label"]).build();
            let input = match &field.kind {
                Kind::Text { placeholder } => Input::Text(gtk::Entry::builder().placeholder_text(placeholder).hexpand(true).build()),
                Kind::Long => Input::Long(
                    gtk::TextView::builder()
                        .wrap_mode(gtk::WrapMode::WordChar)
                        .accepts_tab(false)
                        .top_margin(6)
                        .bottom_margin(6)
                        .left_margin(8)
                        .right_margin(8)
                        .hexpand(true)
                        .height_request(72)
                        .css_classes(["card"])
                        .build(),
                ),
                Kind::Choice(choices) => {
                    let labels: Vec<&str> = choices.iter().map(|(_, l)| l.as_str()).collect();
                    let dd = gtk::DropDown::from_strings(&labels);
                    dd.set_hexpand(true);
                    Input::Choice(dd, choices.iter().map(|(v, _)| v.clone()).collect())
                }
            };
            input.put(values.get(field.name).map(String::as_str).unwrap_or(""));
            let widget: gtk::Widget = match &input {
                Input::Text(e) => e.clone().upcast(),
                Input::Long(t) => t.clone().upcast(),
                Input::Choice(d, _) => d.clone().upcast(),
            };
            label.set_valign(if matches!(field.kind, Kind::Long) { gtk::Align::Start } else { gtk::Align::Center });
            self.fields.attach(&label, 0, row as i32, 1, 1);
            self.fields.attach(&widget, 1, row as i32, 1, 1);
            let (weak, me, name, rebuilds) = (Rc::downgrade(shell), Rc::downgrade(self), field.name, field.name == "host");
            let changed = move || {
                let (Some(shell), Some(card)) = (weak.upgrade(), me.upgrade()) else { return };
                if card.putting.get() {
                    return;
                }
                card.read_inputs();
                // (another host: what it offers, and its home for the folder)
                if rebuilds {
                    card.values.borrow_mut().remove("agent");
                    card.values.borrow_mut().remove("folder");
                    let started = shell.network.read(|app| mf::start_values(&card.name, app, &card.values.borrow()));
                    *card.values.borrow_mut() = started;
                    let card2 = Rc::clone(&card);
                    let weak = Rc::downgrade(&shell);
                    glib::idle_add_local_once(move || {
                        if let Some(shell) = weak.upgrade() {
                            card2.rebuild(&shell);
                        }
                    });
                } else {
                    card.check(&shell);
                }
                let _ = name;
            };
            match &input {
                Input::Text(e) => {
                    e.connect_changed(move |_| changed());
                }
                Input::Long(t) => {
                    t.buffer().connect_changed(move |_| changed());
                }
                Input::Choice(d, _) => {
                    d.connect_selected_notify(move |_| changed());
                }
            }
            inputs.push((field.name, input));
        }
        *self.inputs.borrow_mut() = inputs;
        self.putting.set(false);
        self.check(shell);
        if self.over.borrow().is_some() {
            self.fields.set_sensitive(false);
        }
    }

    fn read_inputs(&self) {
        let read: Vec<(String, String)> = self.inputs.borrow().iter().map(|(n, i)| ((*n).to_owned(), i.get())).collect();
        self.values.borrow_mut().extend(read);
    }

    /// What's still wrong said, its button off till nothing is.
    fn check(&self, shell: &Rc<Shell>) {
        if self.over.borrow().is_some() {
            return;
        }
        let settings = shell.settings.current();
        let problem = shell.network.read(|app| mf::check(&self.name, app, &settings, &self.values.borrow()));
        self.problem.set_text(problem.as_deref().unwrap_or(""));
        self.problem.set_visible(problem.is_some());
        self.submit.set_sensitive(problem.is_none());
    }

    fn submitted(self: &Rc<Self>, shell: &Rc<Shell>) {
        self.read_inputs();
        let settings = shell.settings.current();
        let done = shell.network.read(|app| mf::submit(&self.name, app, &settings, &self.values.borrow()));
        match done {
            Err(problem) => {
                self.problem.set_text(&problem);
                self.problem.set_visible(true);
            }
            Ok(Submit::AddHost { address, dest }) => {
                shell.network.add(address, true);
                shell.refresh();
                self.finish(say("hosts.looking_for_baude", &[("dest", dest.as_str().into())]));
            }
            Ok(Submit::NewGroup(name)) => {
                let n = name.clone();
                let _ = shell.settings.update(|s| {
                    let made = s.group_names.get_or_insert_with(Vec::new);
                    if !made.contains(&n) {
                        made.push(n.clone());
                    }
                });
                shell.refresh();
                self.finish(say("meta_chats.made_group", &[("name", name.as_str().into())]));
            }
            Ok(Submit::Spawn { host, model, folder, group, prompt }) => {
                let Some(client) = shell.network.client(&host) else {
                    self.problem.set_text(&say("host_status.connection_dropped", &[]));
                    self.problem.set_visible(true);
                    return;
                };
                self.submit.set_sensitive(false);
                let options = client_core::chat::ChatOptions { model: Some(model), ..client_core::chat::ChatOptions::new_chat() };
                let task = tokio::spawn(async move { client.start_chat_of(Some(&folder), &options, &prompt, Some(true), None).await });
                let (weak, me, name) = (Rc::downgrade(shell), Rc::downgrade(self), shell.host_name(&host));
                glib::spawn_future_local(async move {
                    let started = task.await;
                    let (Some(shell), Some(card)) = (weak.upgrade(), me.upgrade()) else { return };
                    match started {
                        Ok(Ok(session)) => {
                            if let Some(group) = group {
                                let id = session.id.clone();
                                let _ = shell.settings.update(|s| {
                                    s.chat_groups.get_or_insert_with(Default::default).insert(id.clone(), group.clone());
                                });
                            }
                            card.finish(say("meta.form_started", &[("host", name.as_str().into())]));
                            shell.open(HostItem { host, id: session.id });
                        }
                        Ok(Err(why)) => {
                            card.problem.set_text(&why.to_string());
                            card.problem.set_visible(true);
                            card.submit.set_sensitive(true);
                        }
                        Err(why) => {
                            card.problem.set_text(&why.to_string());
                            card.problem.set_visible(true);
                            card.submit.set_sensitive(true);
                        }
                    }
                });
            }
        }
    }

    /// Submitted or cancelled: what came of it said in its place, its fields and buttons off.
    fn finish(&self, said: String) {
        *self.over.borrow_mut() = Some(said.clone());
        self.fields.set_sensitive(false);
        self.submit.set_visible(false);
        self.cancel.set_visible(false);
        self.problem.set_text(&said);
        self.problem.set_visible(true);
        // (done: back in its place in the conversation, under the reply that brought it up)
        let id = self.id.borrow().clone();
        glib::idle_add_local_once(move || place(&id));
    }
}
