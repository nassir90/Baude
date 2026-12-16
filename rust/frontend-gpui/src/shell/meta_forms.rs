//! Meta's forms in its pane (metachat.form_card, metalook.Form; as GTK's meta_forms.rs): a form Meta brought up
//! (open_form), pinned over its box till it's submitted or cancelled, for the user to finish: its heading, what it
//! says, its fields (filled as Meta fills them: fill_form), what's still wrong, Cancel and its own button (Add,
//! Create, Start); then what came of it, in its place in the conversation under the call that brought it up.
//! client_core::meta_forms says what each form has and does; this draws it and does it.

#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use client_core::{
    copy::say,
    meta_forms::{self as mf, Kind, Submit, Values},
    state::HostItem,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};

use super::Shell;

/// A form up in Meta's pane (or done, kept to be drawn in its place).
pub(super) struct MetaForm {
    id: String,
    name: String,
    values: Values,
    /// Its text fields' boxes, by field.
    inputs: Vec<(&'static str, Entity<InputState>)>,
    problem: Option<String>,
    /// Submitted or cancelled: what came of it.
    over: Option<String>,
    busy: bool,
}

impl Shell {
    /// The forms still open let go of (Meta rotated: they were the last conversation's); those done stay in their
    /// calls' places.
    pub(super) fn meta_forms_drop_open(&mut self) {
        self.meta_forms.retain(|f| f.over.is_some());
    }

    fn meta_form_at(&self, id: &str) -> Option<usize> {
        self.meta_forms.iter().position(|f| f.id == id)
    }

    /// open_form: the form made and pinned over Meta's box.
    pub(super) fn meta_form_open(&mut self, id: &str, name: &str, values: &Values, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let values = self.network.read(|app| mf::start_values(name, app, values));
        if self.network.read(|app| mf::form(name, app, &values)).is_none() {
            return Err(format!("No form {name}"));
        }
        self.meta_forms.retain(|f| f.id != id);
        self.meta_forms.push(MetaForm { id: id.to_owned(), name: name.to_owned(), values, inputs: Vec::new(), problem: None, over: None, busy: false });
        self.meta_form_rebuild(id, window, cx);
        cx.notify();
        Ok(())
    }

    /// fill_form: values put in a form that's up; its name and values now.
    pub(super) fn meta_form_fill(&mut self, id: &str, given: &Values, window: &mut Window, cx: &mut Context<Self>) -> Result<(String, Values), String> {
        let at = self.meta_form_at(id).ok_or_else(|| format!("No form {id:?} of yours: open_form gives a form's id."))?;
        if let Some(over) = &self.meta_forms[at].over {
            return Err(format!("That form's done already ({over}): open_form brings up another."));
        }
        let form = &mut self.meta_forms[at];
        // (another host: what it offers and its home follow it, as picking one does, unless they're given too)
        if given.get("host").is_some_and(|h| form.values.get("host") != Some(h)) {
            for k in ["agent", "folder"] {
                if !given.contains_key(k) {
                    form.values.remove(k);
                }
            }
        }
        form.values.extend(given.clone());
        let (name, values) = (form.name.clone(), form.values.clone());
        let started = self.network.read(|app| mf::start_values(&name, app, &values));
        self.meta_forms[at].values = started.clone();
        self.meta_form_rebuild(id, window, cx);
        cx.notify();
        Ok((name, started))
    }

    /// Its text fields' boxes made (or given its values again), what's wrong said.
    fn meta_form_rebuild(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id) else { return };
        let (name, values) = (self.meta_forms[at].name.clone(), self.meta_forms[at].values.clone());
        let Some(form) = self.network.read(|app| mf::form(&name, app, &values)) else { return };
        let mut inputs = std::mem::take(&mut self.meta_forms[at].inputs);
        for field in &form.fields {
            let long = match &field.kind {
                Kind::Text { .. } => false,
                Kind::Long => true,
                Kind::Choice(_) => continue,
            };
            let value = values.get(field.name).cloned().unwrap_or_default();
            match inputs.iter().find(|(n, _)| *n == field.name) {
                Some((_, input)) => {
                    let input = input.clone();
                    input.update(cx, |s, cx| {
                        if s.value() != value.as_str() {
                            s.set_value(value.clone(), window, cx);
                        }
                    });
                }
                None => {
                    let placeholder = match &field.kind {
                        Kind::Text { placeholder } => placeholder.clone(),
                        _ => String::new(),
                    };
                    let input = cx.new(|cx| {
                        let state = InputState::new(window, cx).placeholder(placeholder);
                        let mut state = if long { state.multi_line(true).soft_wrap(true) } else { state };
                        state.set_value(value.clone(), window, cx);
                        state
                    });
                    let (fid, fname) = (id.to_owned(), field.name);
                    cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let typed = input.read(cx).value().to_string();
                            if let Some(at) = this.meta_form_at(&fid) {
                                this.meta_forms[at].values.insert(fname.to_owned(), typed);
                                this.meta_form_check(&fid);
                                cx.notify();
                            }
                        }
                    })
                    .detach();
                    inputs.push((field.name, input));
                }
            }
        }
        self.meta_forms[at].inputs = inputs;
        self.meta_form_check(id);
    }

    /// What's still wrong said, its button off till nothing is.
    fn meta_form_check(&mut self, id: &str) {
        let Some(at) = self.meta_form_at(id) else { return };
        if self.meta_forms[at].over.is_some() {
            return;
        }
        let settings = self.area.settings.clone();
        let (name, values) = (self.meta_forms[at].name.clone(), self.meta_forms[at].values.clone());
        self.meta_forms[at].problem = self.network.read(|app| mf::check(&name, app, &settings, &values));
    }

    /// A choice picked (another host: what it offers, and its home for the folder).
    fn meta_form_pick(&mut self, id: &str, field: &str, value: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id) else { return };
        let form = &mut self.meta_forms[at];
        form.values.insert(field.to_owned(), value);
        if field == "host" {
            form.values.remove("agent");
            form.values.remove("folder");
            let (name, values) = (form.name.clone(), form.values.clone());
            let started = self.network.read(|app| mf::start_values(&name, app, &values));
            self.meta_forms[at].values = started;
        }
        self.meta_form_rebuild(id, window, cx);
        cx.notify();
    }

    fn meta_form_submit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id) else { return };
        let settings = self.area.settings.clone();
        let (name, values) = (self.meta_forms[at].name.clone(), self.meta_forms[at].values.clone());
        let done = self.network.read(|app| mf::submit(&name, app, &settings, &values));
        match done {
            Err(problem) => self.meta_forms[at].problem = Some(problem),
            Ok(Submit::AddHost { address, dest }) => {
                // (its connection started as it's kept: inside the runtime)
                {
                    let _inside = self.runtime.enter();
                    self.network.add(address, true);
                }
                self.refresh(cx);
                self.meta_form_finish(id, say("hosts.looking_for_baude", &[("dest", dest.as_str().into())]));
            }
            Ok(Submit::NewGroup(group)) => {
                if self.area.file.is_none() {
                    self.meta_forms[at].problem = Some("settings.json isn't open here".to_owned());
                    return cx.notify();
                }
                if let Some(file) = self.area.file.as_ref() {
                    let g = group.clone();
                    let _ = file.update(|s| {
                        let made = s.group_names.get_or_insert_with(Vec::new);
                        if !made.contains(&g) {
                            made.push(g.clone());
                        }
                    });
                    self.area.settings = file.current();
                }
                self.refresh(cx);
                self.meta_form_finish(id, say("meta_chats.made_group", &[("name", group.as_str().into())]));
            }
            Ok(Submit::Spawn { host, model, folder, group, prompt }) => {
                let Some(client) = self.network.client(&host) else {
                    self.meta_forms[at].problem = Some(say("host_status.connection_dropped", &[]));
                    return cx.notify();
                };
                self.meta_forms[at].busy = true;
                let options = client_core::chat::ChatOptions { model: Some(model), ..client_core::chat::ChatOptions::new_chat() };
                let task = self.runtime.spawn(async move { client.start_chat_of(Some(&folder), &options, &prompt, Some(true), None).await });
                let (fid, name, window) = (id.to_owned(), self.res_host_name(&host), self.window);
                cx.spawn(async move |weak, cx| {
                    let started = task.await;
                    let opened = weak
                        .update(cx, |this, cx| {
                            let at = this.meta_form_at(&fid)?;
                            this.meta_forms[at].busy = false;
                            let got = match started {
                                Ok(Ok(session)) => {
                                    if let (Some(group), Some(file)) = (group, this.area.file.as_ref()) {
                                        let sid = session.id.clone();
                                        let _ = file.update(|s| {
                                            s.chat_groups.get_or_insert_with(Default::default).insert(sid.clone(), group.clone());
                                        });
                                        this.area.settings = file.current();
                                    }
                                    this.meta_form_finish(&fid, say("meta.form_started", &[("host", name.as_str().into())]));
                                    Some(HostItem { host: host.clone(), id: session.id })
                                }
                                Ok(Err(why)) => {
                                    this.meta_forms[at].problem = Some(why.to_string());
                                    None
                                }
                                Err(why) => {
                                    this.meta_forms[at].problem = Some(why.to_string());
                                    None
                                }
                            };
                            cx.notify();
                            got
                        })
                        .ok()
                        .flatten();
                    // (the chat it started opened, once the window's let go of: not from inside that update)
                    if let Some(item) = opened {
                        let _ = window.update(cx, |_, window, cx| weak.update(cx, |this, cx| this.open_chat(item, window, cx)));
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Submitted or cancelled: what came of it said in its place, its fields off; back in its place in the
    /// conversation, under the reply that brought it up.
    fn meta_form_finish(&mut self, id: &str, said: String) {
        if let Some(at) = self.meta_form_at(id) {
            self.meta_forms[at].over = Some(said);
            self.meta_forms[at].problem = None;
        }
        // (its call's card holds it now: Meta's conversation measured again)
        self.meta.list().remeasure();
    }

    /// The forms still open, pinned over Meta's box.
    pub(super) fn meta_forms_pinned(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ids: Vec<String> = self.meta_forms.iter().filter(|f| f.over.is_none()).map(|f| f.id.clone()).collect();
        ids.iter().filter_map(|id| self.meta_form_card(id, cx)).collect()
    }

    /// A form's card: open, to be worked on; done, as it was sent, what came of it under it (in its open_form call's
    /// place).
    pub(super) fn meta_form_card(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.meta_form_at(id)?;
        let f = &self.meta_forms[at];
        let form = self.network.read(|app| mf::form(&f.name, app, &f.values))?;
        let theme = cx.theme().clone();
        let over = f.over.is_some();
        let mut fields = div().flex().flex_col().gap(px(8.));
        for field in &form.fields {
            let value = f.values.get(field.name).cloned().unwrap_or_default();
            let control: AnyElement = match &field.kind {
                Kind::Choice(choices) => {
                    let label = choices.iter().find(|(v, _)| *v == value).map(|(_, l)| l.clone()).unwrap_or_else(|| value.clone());
                    let (fid, fname, choices) = (id.to_owned(), field.name, choices.clone());
                    let entity = cx.entity().downgrade();
                    // (a drop-down: what's picked, its caret)
                    let button = Button::new(gpui::SharedString::from(format!("form-{id}-{}", field.name)))
                        .outline()
                        .label(label)
                        .icon(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg"))
                        .map(|b| gpui_kit::Disableable::disabled(b, over));
                    let button = div().flex().child(if over {
                        button.into_any_element()
                    } else {
                        button
                            .dropdown_menu(move |mut menu, _, _| {
                                for (v, l) in choices.iter() {
                                    let (fid, v, entity) = (fid.clone(), v.clone(), entity.clone());
                                    menu = menu.item(PopupMenuItem::new(l.clone()).on_click(move |_, window, cx| {
                                        let _ = entity.update(cx, |this, cx| this.meta_form_pick(&fid, fname, v.clone(), window, cx));
                                    }));
                                }
                                menu
                            })
                            .into_any_element()
                    });
                    button.into_any_element()
                }
                _ => match f.inputs.iter().find(|(n, _)| *n == field.name) {
                    Some((_, input)) => div()
                        .flex_1()
                        .child(Input::new(input).disabled(over).when(matches!(field.kind, Kind::Long), |el| el.h(px(72.))))
                        .into_any_element(),
                    None => div().child(value).into_any_element(),
                },
            };
            let long = matches!(field.kind, Kind::Long);
            fields = fields.child(
                div()
                    .flex()
                    .gap(px(12.))
                    // (a prompt's label at its top, the others' beside their middle)
                    .map(|el| if long { el.items_start().pt(px(0.)) } else { el.items_center() })
                    .child(div().w(px(90.)).flex_shrink_0().text_color(theme.muted_foreground).child(field.label.clone()))
                    .child(div().flex_1().min_w_0().child(control)),
            );
        }
        // (its button off only for what's still wrong: a refused submit's said, and it may be tried again)
        let wrong = !over && {
            let settings = &self.area.settings;
            self.network.read(|app| mf::check(&f.name, app, settings, &f.values)).is_some()
        };
        let busy = f.busy;
        let (sid, cid) = (id.to_owned(), id.to_owned());
        let buttons = (!over).then(|| {
            div()
                .flex()
                .gap(px(6.))
                .justify_end()
                .child(
                    Button::new(gpui::SharedString::from(format!("form-{id}-cancel")))
                        .small()
                        .label(say("common.cancel", &[]))
                        .map(|b| gpui_kit::Disableable::disabled(b, busy))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.meta_form_finish(&cid, say("meta.form_cancelled", &[]));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(gpui::SharedString::from(format!("form-{id}-submit")))
                        .primary()
                        .small()
                        .label(form.verb.clone())
                        .loading(f.busy)
                        .map(|b| gpui_kit::Disableable::disabled(b, wrong || busy))
                        .on_click(cx.listener(move |this, _, _, cx| this.meta_form_submit(&sid, cx))),
                )
        });
        let said = f.over.clone().or_else(|| f.problem.clone());
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .mb(px(6.))
                // (as Meta's own box, not a card (owner): its edge and its colour)
                .rounded(px(frontend_gpui::theme::number_or("radius.composer", 12., cx)))
                .border_1()
                .border_color(frontend_gpui::theme::token_or("baude.rule", theme.border, cx))
                .bg(frontend_gpui::theme::token_or("baude.meta-composer", theme.muted, cx))
                .child(div().font_weight(FontWeight::BOLD).child(form.heading.clone()))
                .when(!form.body.is_empty(), |el| el.child(div().text_color(theme.muted_foreground).child(form.body.clone())))
                .child(fields)
                .children(said.map(|s| div().text_size(px(12.)).text_color(theme.muted_foreground).child(s)))
                .children(buttons)
                .into_any_element(),
        )
    }
}

impl Shell {
    /// A done form's card, for its open_form call's place (none while it's open: it's pinned over the box then).
    fn meta_form_done_card(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.meta_forms.iter().find(|f| f.id == id && f.over.is_some())?;
        self.meta_form_card(id, cx)
    }
}

/// A form in its open_form call's card (metachat.form_slot): a view of its own, drawn as the window lays out.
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
    if tool.name.rsplit("__").next() != Some("open_form") {
        return None;
    }
    let id = tool.output.as_deref()?.strip_prefix("Form ")?.split_whitespace().next()?.to_owned();
    Some(SLOTS.with_borrow_mut(|s| {
        s.entry((shell.entity_id(), id.clone())).or_insert_with(|| cx.new(|_| FormSlot { shell: shell.clone(), id })).clone()
    }))
}
