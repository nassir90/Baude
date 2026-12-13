//! The model palette (pickers.ModelPicker, GTK's model_palette), one for every model picker: the header's for a chat
//! and Settings → Meta's. A search over the models (typed into at once), grouped under their family, each with its
//! mark and a tick on the one picked; one that can't be picked here (another kind of model than a chat's own) greyed,
//! why said as its tooltip.

use std::rc::Rc;

use client_core::{copy::say, meta_settings, prefs};
use gpui::{
    div, prelude::FluentBuilder, px, AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_kit::{input::Input, v_flex as column};

use super::{prefs_kit as kit, Shell};

/// A model as the palette lists it.
pub(super) struct Entry {
    pub value: String,
    pub label: String,
    /// Why it can't be picked here; None: it can.
    pub not_here: Option<String>,
}

/// What a pick does (the palette's closed by it).
pub(super) type Pick = Rc<dyn Fn(&mut Shell, String, &mut Window, &mut Context<Shell>)>;

/// The palette's colours: its words, its quiet ones (family headings), a row under the pointer.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub fg: Hsla,
    pub dim: Hsla,
}

impl Shell {
    /// The palette's body over entries, picked's ticked, filtered by the shared model search; prefix keeps its
    /// rows' ids apart from another palette's.
    pub(super) fn model_palette(
        &self,
        prefix: &str,
        entries: &[Entry],
        picked: Option<&str>,
        ink: Ink,
        pick: Pick,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // (each family once, in the order its first model comes)
        let mut families: Vec<(String, Vec<&Entry>)> = vec![];
        for e in entries {
            let fam = client_core::models::family(&e.value, &e.label)
                .map(prefs::accent_label)
                .unwrap_or_else(|| say("common.other", &[]));
            match families.iter_mut().find(|(f, _)| *f == fam) {
                Some((_, list)) => list.push(e),
                None => families.push((fam, vec![e])),
            }
        }
        let words: Vec<String> =
            self.model_search.read(cx).value().to_lowercase().split_whitespace().map(str::to_owned).collect();
        let mut list = column().gap(px(2.));
        let mut any = false;
        for (fam, members) in &families {
            let shown: Vec<&&Entry> = members
                .iter()
                .filter(|e| {
                    let text = format!("{} {} {}", e.label, e.value, fam).to_lowercase();
                    words.iter().all(|w| text.contains(w.as_str()))
                })
                .collect();
            if shown.is_empty() {
                continue;
            }
            any = true;
            // (headings only over the whole list: a search shows just what it found)
            if words.is_empty() {
                list = list.child(
                    div()
                        .px(px(8.))
                        .pt(px(8.))
                        .pb(px(2.))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(ink.dim)
                        .child(fam.clone()),
                );
            }
            for e in shown {
                let i = entries.iter().position(|x| std::ptr::eq(x, *e)).unwrap_or(0);
                let mark = client_core::models::icon(&e.value, &e.label)
                    .map(|i| kit::icon(kit::icon_path(&i), 16.).text_color(ink.fg).into_any_element())
                    .unwrap_or_else(|| div().w(px(16.)).into_any_element());
                let long = e.label.chars().count() > 40;
                let tip = match (&e.not_here, long) {
                    (Some(why), true) => Some(format!("{}\n{why}", e.label)),
                    (Some(why), false) => Some(why.clone()),
                    (None, true) => Some(e.label.clone()),
                    (None, false) => None,
                };
                let on = picked == Some(e.value.as_str());
                let row = model_row(SharedString::from(format!("{prefix}-model-{i}")), mark, &e.label, on, ink.fg)
                    .when_some(tip, |d, tip| {
                        let tip = SharedString::from(tip);
                        d.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    });
                list = list.child(if e.not_here.is_some() {
                    // (greyed but still there to hover: its tooltip says why)
                    row.opacity(0.5).into_any_element()
                } else {
                    let (value, pick) = (e.value.clone(), Rc::clone(&pick));
                    row.cursor_pointer()
                        .hover(|s| s.bg(ink.fg.opacity(0.08)))
                        .on_click(cx.listener(move |this, _, window, cx| pick(this, value.clone(), window, cx)))
                        .into_any_element()
                });
            }
        }
        // (as GTK's model palette: its contents popup.pad in from the popover's edges; the search a tint of the text
        // on the popover, as an entry in a popover is, not the window's darker inside)
        let pad = frontend_gpui::theme::number_or("popup.pad", 6., cx);
        column()
            .gap(px(4.))
            .p(px(pad))
            .child(
                div()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(ink.fg.opacity(0.08))
                    .child(Input::new(&self.model_search).appearance(false)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{prefix}-model-list")))
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .child(list),
            )
            .when(!any, |d| {
                d.child(div().px(px(8.)).py(px(8.)).text_color(ink.dim).child(say("model_picker.none", &[])))
            })
            .into_any_element()
    }

    /// The header's entries: every model the hosts offer, the chat's own first (frame.models: offered, its host
    /// first); in a chat already going, one that runs on another program than its own greyed (its host won't carry
    /// the conversation on with it).
    pub(super) fn header_model_entries(&self) -> Vec<Entry> {
        let going = self.chat_going();
        // (a going chat's own model, or the default it runs: never one picked earlier for a new session)
        let own = if going {
            self.current().and_then(|c| c.model.clone().flatten()).or_else(|| self.frame.models.default.clone())
        } else {
            self.model_value()
        };
        let own = client_core::models::runs_on(&own.unwrap_or_default());
        self.frame
            .models
            .models
            .iter()
            .map(|m| Entry {
                value: m.value.clone(),
                label: m.label.clone(),
                not_here: (going && client_core::models::runs_on(&m.value) != own)
                    .then(|| say("host_errors.other_model", &[])),
            })
            .collect()
    }

    /// The open chat's going (sent to at least once: not a new session's draft; one not listed yet counts as going).
    fn chat_going(&self) -> bool {
        self.view.selected_chat.is_some() && self.current().is_none_or(|c| c.draft != Some(true))
    }

    /// A model picked in the header: the chat's (a new session's on a host that offers it, this one if it does).
    pub(super) fn pick_header_model(&mut self, value: String, cx: &mut Context<Self>) {
        if !self.chat_going() {
            // (where it'd start: the open draft's host, else the one beside New session)
            let draft = self.view.selected_chat.clone();
            let here = draft.as_ref().map(|d| d.host.clone()).or_else(|| self.host_for_new());
            let hosts = self
                .network
                .read(|app| client_core::models::ModelChoices::hosts_with(app, &value, here.as_deref()));
            if let Some(there) = hosts.first().filter(|h| Some(h.as_str()) != here.as_deref()) {
                self.new_host = Some(there.clone());
                if draft.is_some() {
                    // (a draft already on a host that doesn't offer it: begun again on one that does, with it,
                    // what's typed carried over)
                    self.menu = None;
                    self.draft_options.model = Some(value);
                    let typed = self.composer.read(cx).value().to_string();
                    self.start(self.cwd.clone(), None, cx);
                    self.draft_put = Some(typed);
                    cx.notify();
                    return;
                }
            }
        }
        self.setting(client_core::chat::ChatSetting::Model(value), cx);
    }
}

pub(super) fn model_row(id:SharedString,mark:AnyElement,label:&str,on:bool,fg:Hsla)->gpui::Stateful<gpui::Div>{
    div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // (a menu's row height, GTK's .model-row's 30)
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_color(fg)
                    .child(mark)
                    .child(div().flex_1().overflow_hidden().child(meta_settings::ellipsize(label, 40)))
                    .child(
                        kit::icon("adwaita/object-select-symbolic.svg", 16.)
                            .text_color(fg)
                            .when(!on, |i| i.opacity(0.)),
                    )
}
