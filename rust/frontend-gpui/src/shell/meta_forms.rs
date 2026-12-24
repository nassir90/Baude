//! Baude's forms in Meta's page (frontend_gpui::meta_forms draws them): what submitting each does, and the place in
//! the conversation each is shown at once it's done. client_core::meta_forms says what each form has.

use client_core::{
    copy::say,
    meta_forms::{self as mf, Form, Submit, Values},
    state::HostItem,
};
use frontend_gpui::meta_forms::{MetaForm, MetaFormsHost, MetaFormsOps as _};
use frontend_gpui::resources::docker::DockerOps as _;
use gpui::{AppContext, Context, Entity, IntoElement, Window, div};

use super::Shell;

impl MetaFormsHost for Shell {
    fn forms(&self) -> &Vec<MetaForm> {
        &self.meta_forms
    }

    fn forms_mut(&mut self) -> &mut Vec<MetaForm> {
        &mut self.meta_forms
    }

    fn form_of(&self, name: &str, values: &Values) -> Option<Form> {
        self.network.read(|app| mf::form(name, app, values))
    }

    fn form_opened(&self, name: &str, given: &Values) -> Result<Values, String> {
        self.form_of(name, given).ok_or_else(|| format!("No form {name}"))?;
        Ok(self.form_settled(name, given))
    }

    fn form_settled(&self, name: &str, values: &Values) -> Values {
        self.network.read(|app| mf::start_values(name, app, values))
    }

    fn form_wrong(&self, name: &str, values: &Values) -> Option<String> {
        self.network.read(|app| mf::check(name, app, &self.area.settings, values))
    }

    fn form_over(&mut self, told: String, _cx: &mut Context<Self>) {
        self.meta.journal.tell(told);
        // (its call's card holds it now: Meta's conversation measured again)
        self.meta.list().remeasure();
    }

    fn form_submit(&mut self, id: &str, name: &str, values: &Values, _window: &mut Window, cx: &mut Context<Self>) -> Result<Option<String>, String> {
        let doing = self.network.read(|app| mf::submit(name, app, &self.area.settings, values))?;
        Ok(match doing {
            Submit::AddHost { address, dest } => {
                // (its connection started as it's kept: inside the runtime)
                {
                    let _inside = self.runtime.enter();
                    self.network.add(address, true);
                }
                self.refresh(cx);
                Some(say("hosts.looking_for_baude", &[("dest", dest.as_str().into())]))
            }
            Submit::NewGroup(group) => {
                let file = self.area.file.as_ref().ok_or("settings.json isn't open here")?;
                let g = group.clone();
                file.update(|s| {
                    let made = s.group_names.get_or_insert_with(Vec::new);
                    if !made.contains(&g) {
                        made.push(g.clone());
                    }
                })
                .map_err(|e| e.to_string())?;
                self.area.settings = file.current();
                self.refresh(cx);
                Some(say("meta_chats.made_group", &[("name", group.as_str().into())]))
            }
            Submit::Spawn { host, model, folder, group, prompt } => {
                let options = client_core::chat::ChatOptions { model: Some(model), ..client_core::chat::ChatOptions::new_chat() };
                let request = client_core::chat::start_request(Some(&folder), &options, &prompt, Some(true), None);
                let (network, to, named) = (self.network.clone(), host.clone(), self.res_host_name(&host));
                let task = self.runtime.spawn(async move { network.start_session(&to, &named, request).await });
                let (fid, name, window) = (id.to_owned(), self.res_host_name(&host), self.window);
                cx.spawn(async move |weak, cx| {
                    let started = match task.await {
                        Ok(started) => started.map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    };
                    let opened = weak
                        .update(cx, |this, cx| {
                            let item = started.as_ref().ok().map(|session| HostItem { host: host.clone(), id: session.id.clone() });
                            if let (Some(item), Some(group), Some(file)) = (&item, group, this.area.file.as_ref()) {
                                let sid = item.id.clone();
                                let _ = file.update(|s| {
                                    s.chat_groups.get_or_insert_with(Default::default).insert(sid.clone(), group.clone());
                                });
                                this.area.settings = file.current();
                            }
                            this.meta_form_finish(&fid, started.map(|_| say("meta.form_started", &[("host", name.as_str().into())])), cx);
                            cx.notify();
                            item
                        })
                        .ok()
                        .flatten();
                    // (the chat it started opened, once the window's let go of: not from inside that update)
                    if let Some(item) = opened {
                        let _ = window.update(cx, |_, window, cx| weak.update(cx, |this, cx| this.open_chat(item, window, cx)));
                    }
                })
                .detach();
                None
            }
        })
    }
}

/// A form in its open_form call's card: a view of its own, drawn as the window lays out.
pub(super) struct FormSlot {
    shell: gpui::WeakEntity<Shell>,
    id: String,
}

impl gpui::Render for FormSlot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id.clone();
        self.shell
            .update(cx, |shell, cx| shell.meta_form_done_card(&id, cx))
            .ok()
            .flatten()
            .unwrap_or_else(|| div().into_any_element())
    }
}

thread_local! {
    /// By window (its Shell's) and form.
    static SLOTS: std::cell::RefCell<std::collections::HashMap<(gpui::EntityId, String), Entity<FormSlot>>> = std::cell::RefCell::default();
}

/// The open_form call's form (its output: "Form <id> …"), for its card: its place once it's done.
pub(super) fn slot(tool: &client_core::history::ToolCall, shell: &gpui::WeakEntity<Shell>, cx: &mut gpui::App) -> Option<Entity<FormSlot>> {
    let id = mf::opened_by(tool)?.to_owned();
    Some(SLOTS.with_borrow_mut(|s| {
        s.entry((shell.entity_id(), id.clone())).or_insert_with(|| cx.new(|_| FormSlot { shell: shell.clone(), id })).clone()
    }))
}
