//! Inbox and Run use one row per TaskField. The owner retains each text
//! editor and receives only discrete changes from the checkbox or menu.
use super::{Shell, view::row};
use client_core::side_panel::tasks::{Field, FormValue, number_valid};
use gpui::{
    AnyElement, AppContext, Context, Entity, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use std::rc::Rc;

pub(super) fn field_row(
    id: String,
    field: &Field,
    value: &FormValue,
    input: Option<&Entity<InputState>>,
    cx: &mut Context<Shell>,
    changed: impl Fn(&mut Shell, FormValue) + 'static,
) -> AnyElement {
    let owner = cx.entity().downgrade();
    let id = SharedString::from(id);
    let line = row().min_h(px(50.)).px(px(12.)).gap(px(10.)).w_full();
    let title = field.title().to_owned();
    if field.kind == "bool" {
        return line
            .child(
                Checkbox::new(id)
                    .label(title)
                    .checked(matches!(value, FormValue::Bool(true)))
                    .on_click(move |on, _, cx| {
                        let _ = owner.update(cx, |shell, cx| {
                            changed(shell, FormValue::Bool(*on));
                            cx.notify();
                        });
                    }),
            )
            .into_any_element();
    }
    let line = line.child(div().flex_1().min_w_0().child(title));
    if field.kind == "choice" {
        let options = field.choices.clone().unwrap_or_default();
        let label = match value {
            FormValue::Choice(v) => v.clone(),
            _ => String::new(),
        };
        let changed = Rc::new(changed);
        return line
            .child(
                Button::new(id)
                    .outline()
                    .label(label)
                    .icon(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg"))
                    .dropdown_menu(move |mut menu, _, _| {
                        for option in &options {
                            let (owner, option, changed) =
                                (owner.clone(), option.clone(), changed.clone());
                            menu = menu.item(PopupMenuItem::new(option.clone()).on_click(
                                move |_, _, cx| {
                                    let _ = owner.update(cx, |shell, cx| {
                                        changed(shell, FormValue::Choice(option.clone()));
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu
                    }),
            )
            .into_any_element();
    }
    let bad =
        field.kind == "number" && !matches!(value, FormValue::Text(t) if number_valid(field, t));
    line.when_some(input, |line, input| {
        line.child(
            div()
                .w(px(150.))
                .when(bad, |el| el.text_color(cx.theme().danger))
                .child(Input::new(input)),
        )
    })
    .into_any_element()
}
