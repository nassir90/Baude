//! A tool call as toolcards.ToolCard draws it: one line, its name in bold, the toggles that open what it was
//! given and what came back (Output once there's some, Error for a failed one), a line on what it's for, and a
//! spinner while it runs; what the toggles open goes under it. A failed one's border is red.

use client_core::{
    copy::say,
    history::{ToolCall, input_word, tool_label},
};
use leptos::prelude::*;

use crate::markdownview::code_block;

#[component]
pub fn ToolCard(tool: ToolCall) -> impl IntoView {
    let input_open = RwSignal::new(false);
    let output_open = RwSignal::new(false);
    let language = if tool.is_shell() { "bash" } else { "json" };
    let output = tool.output.clone().map(|text| {
        let word = say(
            if tool.failed {
                "meta.error"
            } else {
                "meta.output"
            },
            &[],
        );
        (word, text)
    });
    let output_toggle = output.as_ref().map(|(word, _)| {
        let word = word.clone();
        view! {
            <button
                type="button"
                class="tool-toggle"
                aria-expanded=move || output_open.get().to_string()
                on:click=move |_| output_open.update(|open| *open = !*open)
            >
                {word}
            </button>
        }
    });
    view! {
        <div class="tool-card" class:error=tool.failed>
            <div class="tool-line">
                <strong class="tool-name">{tool_label(&tool.name)}</strong>
                <span class="tool-toggles">
                    <button
                        type="button"
                        class="tool-toggle"
                        aria-expanded=move || input_open.get().to_string()
                        on:click=move |_| input_open.update(|open| *open = !*open)
                    >
                        {input_word(&tool.name)}
                    </button>
                    {output_toggle}
                </span>
                <span class="tool-header">{tool.description.clone()}</span>
                {tool.output.is_none().then(|| view! {
                    <span class="spinner" role="status" aria-label=say("common.working", &[])></span>
                })}
            </div>
            <Show when=move || input_open.get()>{code_block(language, tool.body.clone())}</Show>
            {output.map(|(_, text)| view! { <Show when=move || output_open.get()>{code_block("", text.clone())}</Show> })}
        </div>
    }
}
