//! Meta's forms on the web (the desktop's meta_forms.rs): a form Meta brought up, pinned over its box till it's
//! submitted or cancelled; then what came of it, in its place in the conversation. client-core says what each form has,
//! what's wrong with it and what submitting it does.

use client_core::{
    chat::{ChatOptions, start_request},
    copy::say,
    history::ToolCall,
    meta_forms::{self as mf, Form, Kind, Submit, Values},
    state::HostItem,
};
use leptos::{prelude::*, task::spawn_local};

use crate::{
    app::shell,
    meta::{Meta, meta, one},
};

/// A form up in Meta's page (or done, kept to be drawn in its call's place).
#[derive(Clone, PartialEq)]
pub struct MetaForm {
    pub id: String,
    pub name: String,
    pub values: Values,
    /// Why it couldn't be done, said till something in it's changed.
    pub trouble: Option<String>,
    /// Submitted or cancelled: what came of it.
    pub over: Option<String>,
    pub busy: bool,
}

impl Meta {
    fn form_of(&self, name: &str, values: &Values) -> Option<Form> {
        self.shell().network.read(|app| mf::form(name, app, values))
    }

    pub fn form_open(&self, id: &str, name: &str, given: &Values) -> Result<(), String> {
        // (a browser reaches no host itself: one is paired with the server, from the host)
        if name == "add_host" {
            expect_context::<crate::mainmenu::AddHost>().ask();
            return Err("In the browser a host is added from it, not over ssh: the window has just shown the user the command to run on it, with its code. There's no form to fill.".into());
        }
        let values = self.shell().network.read(|app| mf::form(name, app, given).map(|_| mf::start_values(name, app, given)));
        let values = values.ok_or_else(|| format!("No form {name}"))?;
        self.forms.update(|forms| {
            forms.retain(|f| f.id != id);
            forms.push(MetaForm { id: id.to_owned(), name: name.to_owned(), values, trouble: None, over: None, busy: false });
        });
        Ok(())
    }

    /// Values put in a form that's up; its name and values now.
    pub fn form_fill(&self, id: &str, given: &Values) -> Result<(String, Values), String> {
        let found = self.forms.with_untracked(|f| f.iter().find(|f| f.id == id).cloned());
        let form = found.ok_or_else(|| format!("No form {id:?} of yours: open_form gives a form's id."))?;
        if let Some(over) = &form.over {
            return Err(format!("That form's done already ({over}): open_form brings up another."));
        }
        if form.busy {
            return Err("The user has submitted it: it's being done.".into());
        }
        let (name, mut values) = (form.name, form.values);
        let spec = self.form_of(&name, &values).ok_or_else(|| format!("No form {name}"))?;
        mf::give(&mut values, &spec, given);
        let values = self.shell().network.read(|app| mf::start_values(&name, app, &values));
        self.form_update(id, |f| (f.values, f.trouble) = (values.clone(), None));
        Ok((name, values))
    }

    fn form_update(&self, id: &str, change: impl FnOnce(&mut MetaForm)) {
        self.forms.try_update(|forms| forms.iter_mut().find(|f| f.id == id).map(change));
    }

    /// Submitted: what came of it said in its place; or why it couldn't be done, to be tried again.
    fn form_finish(&self, id: &str, done: Result<String, String>) {
        match done {
            Ok(done) => self.form_ended(id, done.clone(), Some(&done)),
            Err(why) => self.form_update(id, |f| (f.busy, f.trouble) = (false, Some(why))),
        }
    }

    fn form_ended(&self, id: &str, over: String, done: Option<&str>) {
        let Some(form) = self.forms.try_with_untracked(|f| f.iter().find(|f| f.id == id).cloned()).flatten() else { return };
        let heading = self.form_of(&form.name, &form.values).map(|f| f.heading).unwrap_or_default();
        self.journal.with_untracked(|j| j.tell(mf::over_said(id, &heading, done)));
        self.form_update(id, |f| (f.busy, f.trouble, f.over) = (false, None, Some(over)));
    }

    fn form_cancel(&self, id: &str) {
        self.form_ended(id, say("meta.form_cancelled", &[]), None);
    }

    fn form_submit(&self, id: &str) {
        let Some(form) = self.forms.with_untracked(|f| f.iter().find(|f| f.id == id && f.over.is_none() && !f.busy).cloned()) else { return };
        let (network, settings) = (self.shell().network, self.settings());
        let doing = match network.read(|app| mf::submit(&form.name, app, &settings, &form.values)) {
            Ok(doing) => doing,
            Err(why) => return self.form_finish(id, Err(why)),
        };
        match doing {
            Submit::AddHost { .. } => {}
            Submit::NewGroup(group) => {
                self.saved.change(|s| {
                    let made = s.group_names.get_or_insert_with(Vec::new);
                    if !made.contains(&group) {
                        made.push(group.clone());
                    }
                });
                self.form_finish(id, Ok(say("meta_chats.made_group", &[("name", group.into())])));
            }
            Submit::Spawn { host, model, folder, group, prompt } => {
                self.form_update(id, |f| (f.busy, f.trouble) = (true, None));
                let options = ChatOptions { model: Some(model), ..ChatOptions::new_chat() };
                let request = start_request(Some(&folder), &options, &prompt, Some(true), None);
                let (this, id, named) = (*self, id.to_owned(), self.bar().host_name(&host));
                let view = self.shell().view;
                // (the chat's opened if the window's still where it was: not taken from what's been gone to since)
                let place = move || view.try_with_untracked(|v| (v.page, v.inbox_open, v.selected_chat.clone()));
                let before = place();
                spawn_local(async move {
                    let started = network.start_session(&host, &named, request).await;
                    match started {
                        Ok(session) => {
                            if let Some(group) = group {
                                this.saved.change(|s| {
                                    s.chat_groups.get_or_insert_with(Default::default).insert(session.id.clone(), group);
                                });
                            }
                            this.form_finish(&id, Ok(say("meta.form_started", &[("host", named.into())])));
                            if place() == before {
                                view.try_update(|v| v.open_chat(HostItem { host, id: session.id }));
                            }
                        }
                        Err(why) => this.form_finish(&id, Err(why.to_string())),
                    }
                });
            }
        }
    }
}

/// The forms still open, over Meta's box.
#[component]
pub fn PinnedForms() -> impl IntoView {
    let meta = meta();
    let open = Memo::new(move |_| meta.forms.with(|f| f.iter().filter(|f| f.over.is_none()).map(|f| f.id.clone()).collect::<Vec<_>>()));
    view! {
        <For each=move || open.get() key=String::clone children=|id| view! { <Card id=id/> }/>
    }
}

/// A done form in the place of the call that brought it up; nothing while it's open (it's over the box then).
pub fn done(tool: &ToolCall) -> Option<impl IntoView + use<>> {
    let (id, meta) = (mf::opened_by(tool)?.to_owned(), meta());
    let over = {
        let id = id.clone();
        Memo::new(move |_| meta.forms.with(|f| f.iter().any(|f| f.id == id && f.over.is_some())))
    };
    Some(move || over.get().then(|| view! { <Card id=id.clone()/> }))
}

#[component]
fn Card(id: String) -> impl IntoView {
    let (meta, shell) = (meta(), shell());
    let id = StoredValue::new(id);
    let form = Memo::new(move |_| meta.forms.with(|f| id.with_value(|id| f.iter().find(|f| f.id == *id).cloned())));
    let spec = {
        let shell = shell.clone();
        Memo::new(move |_| form.with(|f| f.as_ref().and_then(|f| shell.read(|app| mf::form(&f.name, app, &f.values)))))
    };
    let wrong = Memo::new(move |_| {
        form.with(|f| {
            let f = f.as_ref().filter(|f| f.over.is_none())?;
            meta.saved.with(|settings| shell.read(|app| mf::check(&f.name, app, settings, &f.values)))
        })
    });
    let off = Signal::derive(move || form.with(|f| f.as_ref().is_none_or(|f| f.busy || f.over.is_some())));
    let busy = Signal::derive(move || form.with(|f| f.as_ref().is_some_and(|f| f.busy)));
    let over = Signal::derive(move || form.with(|f| f.as_ref().is_none_or(|f| f.over.is_some())));
    let said = move || form.with(|f| f.as_ref().and_then(|f| f.over.clone().or_else(|| f.trouble.clone()))).or_else(|| wrong.get());
    // (its fields drawn again only where which there are changes: what's typed keeps the keys)
    let fields = Memo::new(move |_| spec.with(|s| s.iter().flat_map(|s| s.fields.iter().map(|f| f.name)).collect::<Vec<_>>()));
    let put = move |name: &str, value: String| {
        let _ = id.with_value(|id| meta.form_fill(id, &one(name, value)));
    };
    let field = move |name: &'static str| {
        let now = Memo::new(move |_| spec.with(|s| s.as_ref()?.fields.iter().find(|f| f.name == name).cloned()));
        let value = Memo::new(move |_| form.with(|f| f.as_ref().and_then(|f| f.values.get(name).cloned()).unwrap_or_default()));
        let label = now.with_untracked(|f| f.as_ref().map(|f| f.label.clone())).unwrap_or_default();
        let control = match now.with_untracked(|f| f.as_ref().map(|f| f.kind.clone())) {
            Some(Kind::Long) => view! {
                <textarea class="dialog-field" rows="3" prop:value=value on:input=move |e| put(name, event_target_value(&e))></textarea>
            }.into_any(),
            Some(Kind::Choice(_)) => view! {
                <select class="dialog-field" on:change=move |e| put(name, event_target_value(&e))>
                    {move || {
                        let choices = now.with(|f| match f.as_ref().map(|f| &f.kind) { Some(Kind::Choice(c)) => c.clone(), _ => vec![] });
                        choices.into_iter().map(|(v, l)| {
                            let is = v.clone();
                            view! { <option value=v prop:selected=move || value.with(|now| *now == is)>{l}</option> }
                        }).collect_view()
                    }}
                </select>
            }.into_any(),
            _ => {
                let hint = move || now.with(|f| match f.as_ref().map(|f| &f.kind) { Some(Kind::Text { placeholder }) => placeholder.clone(), _ => String::new() });
                view! {
                    <input type="text" class="dialog-field" autocapitalize="off" autocomplete="off" spellcheck="false" placeholder=hint
                        prop:value=value on:input=move |e| put(name, event_target_value(&e))/>
                }.into_any()
            }
        };
        view! { <label class="meta-field"><span class="dim-label">{label}</span>{control}</label> }
    };
    let heading = move || spec.with(|s| s.as_ref().map(|s| s.heading.clone()));
    let body = move || spec.with(|s| s.as_ref().map(|s| s.body.clone()).filter(|b| !b.is_empty()));
    view! {
        <form class="meta-form" aria-label=heading on:submit=move |e| { e.prevent_default(); id.with_value(|id| meta.form_submit(id)) }>
            <strong>{heading}</strong>
            {move || body().map(|b| view! { <p class="dim-label">{b}</p> })}
            <fieldset class="meta-fields" disabled=off>
                <For each=move || fields.get() key=|f| *f children=field/>
            </fieldset>
            <p class="dim-label caption" role="status" hidden=move || said().is_none()>{said}</p>
            <div class="dialog-actions" hidden=over>
                <button type="button" disabled=busy on:click=move |_| id.with_value(|id| meta.form_cancel(id))>{say("common.cancel", &[])}</button>
                <button type="submit" class="suggested-action" disabled=move || busy.get() || wrong.with(Option::is_some)>
                    {move || spec.with(|s| s.as_ref().map(|s| s.verb.clone()))}
                </button>
            </div>
        </form>
    }
}
