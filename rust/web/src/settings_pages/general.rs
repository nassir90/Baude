//! Settings → General: what this account's pages look like, each change applied in all of them at once (look.rs draws
//! it). What a row shows and writes is client-core's prefs. The desktop's rows about its own machine (Show in
//! Applications, its updates and restarts) have nothing to do on a page the server sends.

use client_core::{
    copy::say,
    prefs::{self, Flag, GeneralSettings, Pick, Scale},
};
use leptos::prelude::*;

use super::rows::{Choice, Group, PickRow, SizeRow, SwitchRow};
use crate::{look, settings::Saved};

#[component]
pub fn General() -> impl IntoView {
    let saved = expect_context::<Saved>();
    let font = Signal::derive(move || Some(saved.with(|s| s.code_font())));
    let fonts = Signal::derive(move || {
        let picked = saved.with(|s| s.code_font());
        prefs::code_fonts(&picked, &picked)
            .into_iter()
            .map(|f| Choice { value: Some(f.clone()), label: f, dot: None })
            .collect::<Vec<_>>()
    });
    let accent = Signal::derive(move || saved.with(|s| s.accent().map(str::to_owned)));
    let accents: Vec<Choice> = std::iter::once(Choice { value: None, label: prefs::accent_label("system"), dot: Some("var(--accent-blue)".into()) })
        .chain(prefs::ACCENTS.map(|a| Choice { value: Some(a.into()), label: prefs::accent_label(a), dot: Some(format!("var(--accent-{a})")) }))
        .collect();
    let sizes = [("meta_settings.text_scale", Scale::Text), ("meta_settings.icon_scale", Scale::Icon), ("meta_settings.global_scale", Scale::Zoom)];
    view! {
        <Group>
            <SwitchRow title=say("meta_settings.full_width", &[]) on=Signal::derive(move || saved.with(look::full_width))
                set=move |on| saved.change(|s| Flag::FullWidth.set(s, on))/>
            <SwitchRow title=say("code_view.wrap", &[]) on=Signal::derive(move || saved.with(|s| s.flag(Flag::CodeWrap)))
                set=move |on| saved.change(|s| Flag::CodeWrap.set(s, on))/>
            <PickRow title=say("shared_settings.code_font", &[]) choices=fonts picked=font
                set=move |font| saved.change(|s| Pick::CodeFont.set(s, font))/>
            <PickRow title=say("shared_settings.accent_colour", &[]) choices=Signal::stored(accents) picked=accent
                set=move |accent| saved.change(|s| Pick::Accent.set(s, accent))/>
        </Group>
        <Group heading=Some(say("window.size", &[]))>
            {sizes.map(|(title, scale)| view! {
                <SizeRow title=say(title, &[]) value=Signal::derive(move || saved.with(|s| s.scale(scale))) range=prefs::scale_range(scale)
                    step=move |up| saved.change(|s| scale.step(s, up))/>
            }).collect_view()}
        </Group>
    }
}
