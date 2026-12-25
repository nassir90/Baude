//! Meta's forms in its page: a form Meta brought up (open_form), pinned over its box till it's submitted or
//! cancelled, for the user to finish: its heading, what it says, its fields (filled as Meta fills them: fill_form),
//! what's still wrong, Cancel and its own button (Add, Create, Start); then what came of it, in its place in the
//! conversation. Which forms there are, what's wrong with one and what submitting it does are the window's
//! (MetaFormsHost: Baude's, Record's); how they're drawn and filled is here (MetaFormsOps).

use client_core::{
    copy::say,
    meta_forms::{self as mf, Form, Kind, Values},
    restart::MetaFormKept,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, IntoElement, ParentElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};

/// A form up in Meta's page (or done, kept to be drawn in its place).
pub struct MetaForm {
    pub id: String,
    pub name: String,
    pub values: Values,
    /// Its text fields' boxes, by field.
    inputs: Vec<(&'static str, Entity<InputState>)>,
    pub problem: Option<String>,
    /// Submitted or cancelled: what came of it.
    pub over: Option<String>,
    pub busy: bool,
    /// Back after a restart, its hosts maybe not up yet: what's wrong with it looked at again as they come.
    restored: bool,
}

/// The window Meta's forms are in: its forms, and what each has, wants and does.
pub trait MetaFormsHost: Sized + 'static {
    fn forms(&self) -> &Vec<MetaForm>;
    fn forms_mut(&mut self) -> &mut Vec<MetaForm>;
    fn form_of(&self, name: &str, values: &Values) -> Option<Form>;
    /// Its values as it opens, or why it can't be had now.
    fn form_opened(&self, name: &str, given: &Values) -> Result<Values, String>;
    /// Its values once some have changed: a choice each still has, what follows from another.
    fn form_settled(&self, name: &str, values: &Values) -> Values;
    /// What's still wrong with it.
    fn form_wrong(&self, name: &str, values: &Values) -> Option<String>;
    /// Do what it's for: what came of it, or None while it's being done (meta_form_finish, once it is).
    fn form_submit(&mut self, id: &str, name: &str, values: &Values, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<String>, String>;
    /// One's over: Meta to be told so with the next message, the conversation drawn again (it's in its place there).
    fn form_over(&mut self, told: String, cx: &mut Context<Self>);
}

pub trait MetaFormsOps: MetaFormsHost {
    /// The forms still open let go of (a new conversation: they were the last one's); those done stay in their calls'
    /// places.
    fn meta_forms_drop_open(&mut self) {
        self.forms_mut().retain(|f| f.over.is_some());
    }

    fn meta_form_at(&self, id: &str) -> Option<usize> {
        self.forms().iter().position(|f| f.id == id)
    }

    /// open_form: the form made and pinned over Meta's box; its values as it opened.
    fn meta_form_open(&mut self, id: &str, name: &str, given: &Values, window: &mut Window, cx: &mut Context<Self>) -> Result<Values, String> {
        let values = self.form_opened(name, given)?;
        self.forms_mut().retain(|f| f.id != id);
        self.forms_mut().push(MetaForm { id: id.to_owned(), name: name.to_owned(), values: values.clone(), inputs: Vec::new(), problem: None, over: None, busy: false, restored: false });
        self.meta_form_rebuild(id, window, cx);
        cx.notify();
        Ok(values)
    }

    /// The forms still open, for a restart (one being done isn't: it's been submitted).
    fn meta_forms_kept(&self) -> Vec<MetaFormKept> {
        self.forms().iter().filter(|f| f.over.is_none() && !f.busy)
            .map(|f| MetaFormKept { id: f.id.clone(), name: f.name.clone(), values: f.values.clone() })
            .collect()
    }

    /// A restart's forms up again, as they were (no choice changed for a host that isn't up yet).
    fn meta_forms_put(&mut self, kept: Vec<MetaFormKept>, window: &mut Window, cx: &mut Context<Self>) {
        for MetaFormKept { id, name, values } in kept {
            self.forms_mut().push(MetaForm { id: id.clone(), name, values, inputs: Vec::new(), problem: None, over: None, busy: false, restored: true });
            self.meta_form_rebuild(&id, window, cx);
        }
    }

    /// What's wrong with a restart's forms looked at again: a host may have come up since.
    fn meta_forms_recheck(&mut self) {
        let ids: Vec<String> = self.forms().iter().filter(|f| f.restored && !f.busy).map(|f| f.id.clone()).collect();
        for id in ids {
            self.meta_form_check(&id);
        }
    }

    /// fill_form: values put in a form that's up; its name and values now.
    fn meta_form_fill(&mut self, id: &str, given: &Values, window: &mut Window, cx: &mut Context<Self>) -> Result<(String, Values), String> {
        let at = self.meta_form_at(id).ok_or_else(|| format!("No form {id:?} of yours: open_form gives a form's id."))?;
        if let Some(over) = &self.forms()[at].over {
            return Err(format!("That form's done already ({over}): open_form brings up another."));
        }
        if self.forms()[at].busy {
            return Err("The user has submitted it: it's being done.".into());
        }
        let (name, mut values) = (self.forms()[at].name.clone(), self.forms()[at].values.clone());
        let form = self.form_of(&name, &values).ok_or_else(|| format!("No form {name}"))?;
        mf::give(&mut values, &form, given);
        let values = self.form_settled(&name, &values);
        self.forms_mut()[at].values = values.clone();
        self.meta_form_rebuild(id, window, cx);
        cx.notify();
        Ok((name, values))
    }

    /// Its text fields' boxes made (or given its values again), what's wrong said.
    fn meta_form_rebuild(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id) else { return };
        let (name, values) = (self.forms()[at].name.clone(), self.forms()[at].values.clone());
        let Some(form) = self.form_of(&name, &values) else { return };
        let mut inputs = std::mem::take(&mut self.forms_mut()[at].inputs);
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
                                this.forms_mut()[at].values.insert(fname.to_owned(), typed);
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
        self.forms_mut()[at].inputs = inputs;
        self.meta_form_check(id);
    }

    /// What's still wrong said, its button off till nothing is.
    fn meta_form_check(&mut self, id: &str) {
        let Some(at) = self.meta_form_at(id).filter(|at| self.forms()[*at].over.is_none()) else { return };
        let form = &self.forms()[at];
        let problem = self.form_wrong(&form.name, &form.values);
        self.forms_mut()[at].problem = problem;
    }

    /// A choice picked (another host: what it offers, and its home for the folder).
    fn meta_form_pick(&mut self, id: &str, field: &str, value: String, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.meta_form_fill(id, &[(field.to_owned(), value)].into(), window, cx);
    }

    fn meta_form_submit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id).filter(|at| self.forms()[*at].over.is_none() && !self.forms()[*at].busy) else { return };
        // (why it can't be done stays said, once it's been tried)
        self.forms_mut()[at].restored = false;
        let (name, values) = (self.forms()[at].name.clone(), self.forms()[at].values.clone());
        match self.form_submit(id, &name, &values, window, cx) {
            Ok(Some(done)) => self.meta_form_finish(id, Ok(done), cx),
            Ok(None) => self.forms_mut()[at].busy = true,
            Err(why) => self.meta_form_finish(id, Err(why), cx),
        }
        cx.notify();
    }

    /// Submitted: what came of it said in its place, its fields off; or why it couldn't be done, to be tried again.
    fn meta_form_finish(&mut self, id: &str, done: Result<String, String>, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id) else { return };
        self.forms_mut()[at].busy = false;
        match done {
            Ok(done) => {
                let told = Some(done.clone());
                self.meta_form_ended(at, done, told.as_deref(), cx);
            }
            Err(why) => self.forms_mut()[at].problem = Some(why),
        }
    }

    fn meta_form_cancel(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self.meta_form_at(id) else { return };
        self.meta_form_ended(at, say("meta.form_cancelled", &[]), None, cx);
        cx.notify();
    }

    fn meta_form_ended(&mut self, at: usize, over: String, done: Option<&str>, cx: &mut Context<Self>) {
        let heading = self.form_of(&self.forms()[at].name, &self.forms()[at].values).map(|f| f.heading).unwrap_or_default();
        let form = &mut self.forms_mut()[at];
        (form.over, form.problem) = (Some(over), None);
        let told = mf::over_said(&form.id, &heading, done);
        self.form_over(told, cx);
    }

    /// The forms still open, pinned over Meta's box.
    fn meta_forms_pinned(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ids: Vec<String> = self.forms().iter().filter(|f| f.over.is_none()).map(|f| f.id.clone()).collect();
        ids.iter().filter_map(|id| self.meta_form_card(id, cx)).collect()
    }

    /// A done form's card, for its open_form call's place (none while it's open: it's pinned over the box then).
    fn meta_form_done_card(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.forms().iter().find(|f| f.id == id && f.over.is_some())?;
        self.meta_form_card(id, cx)
    }

    /// A form's card: open, to be worked on; done, as it was sent, what came of it under it (in its open_form call's
    /// place).
    fn meta_form_card(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.meta_form_at(id)?;
        let f = &self.forms()[at];
        let form = self.form_of(&f.name, &f.values)?;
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
                    // (a model with its icon, on the button and in the list)
                    let models = field.name == "model";
                    let mark = move |value: &str, label: &str| {
                        let name = models.then(|| client_core::models::icon(value, label)).flatten()?;
                        Some(gpui_kit::Icon::empty().path(crate::prefs_kit::icon_path(&name)))
                    };
                    let own = mark(&value, &label);
                    // (a drop-down: what's picked, its caret)
                    let button = Button::new(gpui::SharedString::from(format!("form-{id}-{}", field.name)))
                        .outline()
                        .label(label)
                        .map(|b| match own {
                            Some(own) => b.icon(own).dropdown_caret(true),
                            None => b.icon(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg")),
                        })
                        .map(|b| gpui_kit::Disableable::disabled(b, over));
                    let button = div().flex().child(if over {
                        button.into_any_element()
                    } else {
                        button
                            .dropdown_menu(move |mut menu, _, _| {
                                for (v, l) in choices.iter() {
                                    let (fid, value, entity) = (fid.clone(), v.clone(), entity.clone());
                                    let item = PopupMenuItem::new(l.clone());
                                    let item = match mark(&value, l) {
                                        Some(mark) => item.icon(mark),
                                        None => item,
                                    };
                                    menu = menu.item(item.on_click(move |_, window, cx| {
                                        let _ = entity.update(cx, |this, cx| this.meta_form_pick(&fid, fname, value.clone(), window, cx));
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
        let wrong = !over && self.form_wrong(&f.name, &f.values).is_some();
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
                            this.meta_form_cancel(&cid, cx);
                        })),
                )
                .child(
                    Button::new(gpui::SharedString::from(format!("form-{id}-submit")))
                        .primary()
                        .small()
                        .label(form.verb.clone())
                        .loading(f.busy)
                        .map(|b| gpui_kit::Disableable::disabled(b, wrong || busy))
                        .on_click(cx.listener(move |this, _, window, cx| this.meta_form_submit(&sid, window, cx))),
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
                .rounded(px(crate::theme::number_or("radius.composer", 12., cx)))
                .border_1()
                .border_color(crate::theme::token_or("baude.rule", theme.border, cx))
                .bg(crate::theme::token_or("baude.meta-composer", theme.muted, cx))
                .child(div().font_weight(FontWeight::BOLD).child(form.heading.clone()))
                .when(!form.body.is_empty(), |el| el.child(div().text_color(theme.muted_foreground).child(form.body.clone())))
                .child(fields)
                .children(said.map(|s| div().text_size(px(12.)).text_color(theme.muted_foreground).child(s)))
                .children(buttons)
                .into_any_element(),
        )
    }
}

impl<T: MetaFormsHost> MetaFormsOps for T {}
