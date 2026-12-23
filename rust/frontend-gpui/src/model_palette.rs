//! The model palette (pickers.ModelPicker, GTK's model_palette), one for every model picker: Baude's header's for a
//! chat, Baude's and Record's Settings → Meta's. A search over the models (typed into at once), grouped under their family, each with its
//! mark and a tick on the one picked; one that can't be picked here (another kind of model than a chat's own) greyed,
//! why said as its tooltip.

use std::rc::Rc;

use client_core::{copy::say, meta_settings, prefs};
use gpui::{
    Entity, div, prelude::FluentBuilder, px, AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_kit::{input::{Input, InputState}, v_flex as column};

use crate::prefs_kit as kit;

/// A model as the palette lists it.
pub struct Entry {
    pub value: String,
    pub label: String,
    /// Why it can't be picked here; None: it can.
    pub not_here: Option<String>,
}

/// What a pick does (the palette's closed by it).
pub type Pick<T> = Rc<dyn Fn(&mut T, String, &mut Window, &mut Context<T>)>;

/// The palette's colours: its words, its quiet ones (family headings), a row under the pointer.
#[derive(Clone, Copy)]
pub struct Ink {
    pub fg: Hsla,
    pub dim: Hsla,
}

/// The palette's body over entries, picked's ticked, filtered by the shared model search; prefix keeps its
/// rows' ids apart from another palette's.
pub fn palette<T: 'static>(
    search: &Entity<InputState>,
    prefix: &str,
    entries: &[Entry],
    picked: Option<&str>,
    ink: Ink,
    pick: Pick<T>,
    cx: &mut Context<T>,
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
        search.read(cx).value().to_lowercase().split_whitespace().map(str::to_owned).collect();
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
    search_list(search, prefix, list, (!any).then(|| say("model_picker.none", &[])), ink.dim, cx)
}

/// A model-style palette with a caller-provided list (e.g. a session tree).
pub fn search_list(
    search: &Entity<InputState>,
    prefix: &str,
    list: impl IntoElement,
    empty: Option<String>,
    dim: Hsla,
    cx: &gpui::App,
) -> AnyElement {
    column()
        .gap(px(4.))
        .child(crate::fields::search_field(Input::new(search), cx))
        .child(
            div()
                .id(SharedString::from(format!("{prefix}-model-list")))
                .max_h(px(420.))
                .overflow_y_scroll()
                .child(list),
        )
        .when_some(empty, |d, message| {
            d.child(div().px(px(8.)).py(px(8.)).text_color(dim).child(message))
        })
        .into_any_element()
}

pub fn model_row(id:SharedString,mark:AnyElement,label:&str,on:bool,fg:Hsla)->gpui::Stateful<gpui::Div>{
    palette_row(id, mark, meta_settings::ellipsize(label, 40), on, fg)
}

/// The label can carry search highlighting while keeping the palette's tick and spacing.
pub fn palette_row(
    id: SharedString, mark: AnyElement, label: impl IntoElement, on: bool, fg: Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(30.))
        .px(px(8.))
        .rounded(px(6.))
        .text_color(fg)
        .child(mark)
        .child(div().flex_1().overflow_hidden().child(label))
        .child(kit::icon("adwaita/object-select-symbolic.svg", 16.)
            .text_color(fg)
            .when(!on, |i| i.opacity(0.)))
}
