//! The model palette (GTK's model_palette), one for every model picker: Baude's header's for a
//! chat, Baude's and Record's Settings → Meta's. A search over the models (typed into at once), grouped under their family, each with its
//! mark and a tick on the one picked; one that can't be picked here (another kind of model than a chat's own) greyed,
//! why said as its tooltip.

use std::rc::Rc;

use client_core::{copy::say, meta_settings};
use gpui::{
    Entity, div, prelude::FluentBuilder, px, AnyElement, Context, Hsla, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_kit::{input::{Input, InputState}, v_flex as column};

use crate::{pick_list::{self, PickList, PickRow}, prefs_kit as kit};

/// A name's letters at most, before it's cut.
const LONG: usize = 40;

/// A model as the palette lists it.
pub struct Entry {
    pub value: String,
    pub label: String,
    /// What it's called where it runs: its tooltip's.
    pub slug: String,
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
) -> PickList {
    // (each family once, in the order its first model comes)
    let mut families: Vec<(String, Vec<&Entry>)> = vec![];
    for e in entries {
        let fam = client_core::models::family_label(&e.value, &e.label);
        match families.iter_mut().find(|(f, _)| *f == fam) {
            Some((_, list)) => list.push(e),
            None => families.push((fam, vec![e])),
        }
    }
    let rows = families
        .into_iter()
        .flat_map(|(fam, members)| members.into_iter().map(move |e| (fam.clone(), e)))
        .map(|(fam, e)| {
            // (its slug; its name whole where that's cut and is its slug)
            let named = if e.slug != e.label {
                Some(e.slug.as_str())
            } else {
                (e.label.chars().count() > LONG).then_some(e.label.as_str())
            };
            let tip: Vec<&str> = named.into_iter().chain(e.not_here.as_deref()).collect();
            PickRow {
                words: format!("{} {} {fam}", e.label, e.value),
                mark: Some(icon(&e.value, &e.label, 16.).map_or_else(
                    || div().w(px(16.)).into_any_element(),
                    |i| i.text_color(ink.fg).into_any_element(),
                )),
                tip: (!tip.is_empty()).then(|| tip.join("\n").into()),
                ticked: picked == Some(e.value.as_str()),
                barred: e.not_here.is_some(),
                group: Some(fam),
                ..PickRow::new(e.value.clone(), meta_settings::ellipsize(&e.label, LONG))
            }
        })
        .collect();
    let host = cx.entity().downgrade();
    PickList::new(format!("{prefix}-model"), search, rows, ink, say("model_picker.none", &[]), move |key, window, cx| {
        let _ = host.update(cx, |this, cx| pick(this, key.to_owned(), window, cx));
    })
}

/// The icon beside a model wherever it's named: its family's, if that's known.
pub fn icon(value: &str, label: &str, size: f32) -> Option<gpui::Svg> {
    client_core::models::icon(value, label).map(|name| kit::icon(kit::icon_path(&name), size))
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
    palette_row(id, Some(mark), meta_settings::ellipsize(label, LONG), Some(on), fg)
}

/// The label can carry search highlighting while keeping the palette's tick and spacing. on: whether it's ticked; None:
/// no room kept for a tick.
pub fn palette_row(
    id: SharedString, mark: Option<AnyElement>, label: impl IntoElement, on: Option<bool>, fg: Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(pick_list::ROW))
        .px(px(8.))
        .rounded(px(6.))
        .text_color(fg)
        .children(mark)
        .child(div().flex_1().overflow_hidden().child(label))
        .children(on.map(|on| kit::icon("adwaita/object-select-symbolic.svg", 16.)
            .text_color(fg)
            .when(!on, |i| i.opacity(0.))))
}
