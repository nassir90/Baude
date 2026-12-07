//! The composer drawn (composerview.Composer, chatparts.QueuedTurn, chatinput's lists, chatview's status bar and
//! header pickers), from what composer.rs keeps and client-core reads.

use client_core::{
    composer::boxed::{ListKind, QueueAct},
    copy::say,
    header::Pick,
    model_menus::{self as mm, Dots},
};
use gpui::{
    AnyElement, Context, Corner, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, anchored, deferred, div, img, prelude::FluentBuilder,
    px, relative, svg,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::Input,
};

use super::{
    Menu, Shell, composer,
    view::{Metrics, column, flat, row, tinted},
};

/// The box's buttons' side and their inset (composer.button, composer.inset).
const BUTTON: f32 = 28.;
const INSET: f32 = 4.;

/// A themed icon's asset path by its GTK name (baude-… are Baude's own, the rest Adwaita's).
fn icon_path(name: &str) -> SharedString {
    if !name.ends_with("-symbolic") {
        // (a link's logo: schema/icons/links)
        format!("links/{name}.svg").into()
    } else if name.starts_with("baude-") {
        format!("baude/{name}.svg").into()
    } else {
        format!("adwaita/{name}.svg").into()
    }
}

impl Shell {
    /// The box: what's attached over its text, its + and send buttons at its end, the Context Exhausted line over it.
    pub(super) fn composer_box(
        &self,
        metrics: Metrics,
        border: Hsla,
        fill: Hsla,
        look: &super::transcript::Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let state = &self.composer.state;
        let busy = self.composer.status.dots != Dots::None && state.busy;
        let can_press = state.can_press();
        // the strip of what's attached (AttachTray), over the card: each a chip on a faint fill, its ✕ beside it, a
        // picture's a 48px thumbnail (attachment_widget)
        let strip = (!state.atts.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(state.atts.iter().enumerate().map(|(i, att)| {
                    let close = Button::new(("attach-remove", i))
                        .ghost()
                        .xsmall()
                        .tooltip(say("common.remove", &[]))
                        .child(tinted("adwaita/window-close-symbolic.svg", theme.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| this.drop_attachment(i, cx)));
                    let chip = row()
                        .id(("attach", i))
                        .items_center()
                        .gap(px(4.))
                        .p(px(3.))
                        .rounded(px(metrics.card))
                        .bg(theme.foreground.opacity(0.05))
                        .tooltip_text_(att.tip().to_owned());
                    match composer::thumbnail(att) {
                        Some(thumb) => chip.child(img(thumb).size(px(48.)).rounded(px(6.))),
                        None => chip
                            .pl(px(6.))
                            .child(tinted(composer::chip_icon(att), theme.foreground))
                            .child(att.short_name()),
                    }
                    .child(close)
                    .into_any_element()
                }))
        });
        let attach = Button::new("attach")
            .ghost()
            .size(px(BUTTON))
            .tooltip(say("attachments.attach_tip", &[]))
            .child(tinted("adwaita/list-add-symbolic.svg", theme.foreground))
            .on_click(cx.listener(|this, _, window, cx| this.attach_dialog(window, cx)));
        let send = if busy {
            Button::new("send")
                .danger()
                .size(px(BUTTON))
                .tooltip(say("composer.stop", &[]))
                .child(tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger_foreground))
                .on_click(cx.listener(|this, _, _, cx| this.setting(client_core::chat::ChatSetting::Interrupt, cx)))
        } else {
            Button::new("send")
                .size(px(BUTTON))
                .disabled(!can_press)
                .tooltip(client_core::composer::send_tip())
                .child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(|this, _, window, cx| this.send_now(window, cx)))
        };
        // (the box's text in the theme's font and colours, as the chat's is: kept with the theme)
        let box_look = super::editor::Look {
            text: theme.foreground,
            dim: theme.muted_foreground,
            accent: theme.primary,
            selection: theme.selection,
            font: theme.font_family.clone(),
            mono: theme.mono_font_family.clone(),
            ..self.composer.editor.read(cx).look.clone()
        };
        if self.composer.editor.read(cx).look != box_look {
            self.composer.editor.update(cx, |e, cx| {
                e.look = box_look;
                cx.notify();
            });
        }
        // (the buttons on the text's last line, as composerview places them; at the foot past the box's most)
        let editor = self.composer.editor.read(cx);
        let middle = editor.last_line_middle() + editor.pad;
        let top = (middle - px(BUTTON / 2.))
            .min(editor.height() - px(BUTTON + INSET))
            .max(px(INSET));
        let actions = row()
            .absolute()
            .right(px(INSET))
            .top(top)
            .gap(px(4.))
            .child(attach)
            .child(send);
        let card = div()
            .id("composer-box")
            .relative()
            .w_full()
            .rounded(px(metrics.composer))
            .border_1()
            .border_color(border)
            .bg(fill)
            .overflow_hidden()
            .when(!state.gates.is_empty() && !state.busy && state.gates.contains("host"), |el| el.opacity(0.55))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| this.dropped(paths, cx)))
            .child(
                div()
                    .w_full()
                    .capture_key_down(cx.listener(|this, event, window, cx| this.box_key(event, window, cx)))
                    .child(self.composer.editor.clone()),
            )
            .child(actions);
        let exhausted = (state.gates.contains("context")).then(|| {
            div()
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(say("context_usage.exhausted", &[]))
        });
        // (replying to an ask in the chat: its bar over the box, ✕ letting go of it)
        let entity = cx.entity().downgrade();
        let reply = super::transcript::reply_bar(look, move |_, _, cx| {
            super::transcript::set_replying(None);
            let _ = entity.update(cx, |_, cx| cx.notify());
        });
        column()
            .w_full()
            .gap(px(6.))
            .relative()
            .children(exhausted)
            .children(reply)
            .children(self.list_popup(metrics, cx))
            .children(strip)
            .child(card)
    }

    /// The open / or @ list, over the box (chatinput's completers, PickList).
    fn list_popup(&self, metrics: Metrics, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (completion, picked) = self.composer.list.as_ref()?;
        let theme = cx.theme().clone();
        let mut rows = column().w_full();
        for (i, item) in completion.rows.iter().enumerate() {
            let on = *picked == Some(i);
            // (one line, as widgets.RefRow: its logo, its name (a command's in bold, as typed), a dim line about it, cut
            // at its end for a command, in the middle for a name)
            let slash = completion.kind == ListKind::Slash;
            let about = (!item.about.is_empty()).then(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.muted_foreground)
                    .text_size(px(metrics.caption))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(slash, |el| el.text_ellipsis())
                    .child(if slash { item.about.clone() } else { client_core::model_menus::cut_middle(&item.about, 60) })
            });
            let icon: Option<AnyElement> = item
                .bot
                .then(|| item.chat.as_ref())
                .flatten()
                .and_then(|(host, id)| self.bot_avatar(host, id))
                .map(|pic| {
                    gpui::img(gpui::ImageSource::Render(pic))
                        .size(px(16.))
                        .rounded_full()
                        .flex_shrink_0()
                        .into_any_element()
                })
                .or_else(|| {
                    item.icon.as_deref().map(|name| {
                        svg()
                            .path(icon_path(name))
                            .size(px(16.))
                            .flex_shrink_0()
                            .text_color(theme.foreground)
                            .into_any_element()
                    })
                });
            rows = rows.child(
                row()
                    .id(("pick", i))
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .when(on, |el| el.bg(theme.accent))
                    .when(item.faint, |el| el.opacity(0.6))
                    .hover(|el| el.bg(theme.accent.opacity(0.6)))
                    .when_some(item.tip.clone(), |el, tip| el.tooltip_text_(tip))
                    .children(icon)
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .when(slash, |el| el.font_weight(FontWeight::BOLD))
                            .child(client_core::model_menus::cut_middle(&item.name, 36)),
                    )
                    .children(about)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_from_list(i, cx))),
            );
        }
        let note = (!completion.note.is_empty() || completion.busy).then(|| {
            row()
                .gap(px(6.))
                .px(px(8.))
                .pt(px(4.))
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .when(completion.busy, |el| {
                    el.child(gpui_component::spinner::Spinner::new().xsmall())
                })
                .child(completion.note.clone())
        });
        // (PickList.WIDTH)
        let width = 520.;
        Some(
            div()
                .absolute()
                .left(px(12.))
                .top_0()
                .child(
                    deferred(
                        anchored().anchor(Corner::BottomLeft).snap_to_window_with_margin(px(8.)).child(
                            div()
                                .id("pick-list")
                                .w(px(width))
                                .max_h(px(360.))
                                .overflow_y_scroll()
                                .p(px(4.))
                                .mb(px(10.))
                                .rounded_lg()
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.popover)
                                .text_color(theme.popover_foreground)
                                .shadow_md()
                                .occlude()
                                .child(rows)
                                .children(note),
                        ),
                    )
                    .with_priority(2),
                )
                .into_any_element(),
        )
    }

    /// One queued message bubble inside the scrolled conversation (QueuedTurn, P288): grey bubble at the right,
    /// ✕ ↑ ↺ beside it on hover.
    pub(super) fn queue_row(
        i: usize,
        turn: &client_core::composer::queue::Queued,
        ctx: &super::transcript::Ctx,
        metrics: Metrics,
        theme: &gpui_component::Theme,
        shell: gpui::WeakEntity<Shell>,
    ) -> Div {
        let group: SharedString = format!("queued-{i}").into();
        let mut buttons = row().gap(px(2.)).invisible().group_hover(group.clone(), |el| el.visible());
        for (key, tip, act) in [
            ("x", "chat_turns.queued_delete", QueueAct::Drop),
            ("up", "chat_turns.queued_send_now", QueueAct::SendNow),
            ("edit", "chat_turns.queued_edit", QueueAct::Edit),
        ] {
            let id = turn.id.clone();
            let shell = shell.clone();
            let face: AnyElement = match key {
                "x" => tinted("adwaita/window-close-symbolic.svg", theme.muted_foreground).into_any_element(),
                "up" => div().font_weight(FontWeight::BOLD).text_size(px(13.)).child("↑").into_any_element(),
                _ => tinted("adwaita/view-refresh-symbolic.svg", theme.muted_foreground).into_any_element(),
            };
            buttons = buttons.child(
                Button::new(SharedString::from(format!("q-{key}-{i}")))
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .text_color(theme.muted_foreground)
                    .tooltip(say(tip, &[]))
                    .child(face)
                    .on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |this, cx| this.queue_act(&id, act, cx));
                    }),
            );
        }
        let names = (!turn.atts.is_empty()).then(|| {
            div()
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(turn.atts.iter().map(|a| a.short_name()).collect::<Vec<_>>().join(", "))
        });
        let bubble = div()
            .max_w(relative(0.85))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(ctx.look.bubble_radius))
            .bg(theme.foreground.opacity(0.07))
            .text_color(theme.foreground.opacity(0.55))
            .children(names)
            .child(super::transcript::markdown(&format!("queued-{}", turn.id), &turn.text, ctx));
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(metrics.chat_h))
            .py(px(metrics.message / 2.))
            .text_size(px(ctx.look.body))
            .child(
                row()
                    .id(SharedString::from(format!("queued-row-{i}")))
                    .group(group)
                    .w_full()
                    .max_w(px(metrics.chat_max))
                    .justify_end()
                    .items_end()
                    .gap(px(6.))
                    .child(buttons)
                    .child(bubble),
            )
    }

    /// The status bar under the box (update_status): the working dots, the host, the folder and what the last turn
    /// did, the background tasks, the cost, the context meter.
    pub(super) fn status_bar(&self, metrics: Metrics, step: u8, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let status = &self.composer.status;
        let dim = theme.foreground.opacity(0.75);
        let dots = (status.dots != Dots::None).then(|| {
            let (lit, colour, faint) = match status.dots {
                Dots::Asking => ("●".to_owned(), theme.warning, String::new()),
                Dots::Quiet(_) => ("•••".to_owned(), dim.opacity(0.45), String::new()),
                _ => {
                    let n = status.dots.lit(step) as usize;
                    ("•".repeat(n), dim, "•".repeat(3 - n))
                }
            };
            row()
                .id("dots")
                .tooltip_text_(status.dots.tip())
                .child(div().text_color(colour).child(lit))
                .child(div().text_color(gpui::transparent_black()).child(faint))
        });
        let host = div()
            .id("status-host")
            .px(px(5.))
            .rounded(px(4.))
            .bg(dim.opacity(0.1))
            .font_family(theme.mono_font_family.clone())
            .when(!status.host_tip.is_empty(), |el| el.tooltip_text_(status.host_tip.clone()))
            .child(status.host.clone());
        let tasks = status.tasks.clone().map(|(label, tip)| {
            Button::new("tasks")
                .ghost()
                .xsmall()
                .tooltip(tip)
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.view.side_panel_open = true;
                    this.panel = super::Panel::Subagents;
                    cx.notify();
                }))
        });
        let meter = &status.meter;
        let context: AnyElement = if meter.no_limit {
            div()
                .id("meter")
                .text_color(theme.muted_foreground)
                .tooltip_text_(meter.tooltip.clone())
                .child(meter.text.clone())
                .into_any_element()
        } else {
            meter_bar(meter, &theme, metrics).into_any_element()
        };
        row()
            .w_full()
            .h(px(26.))
            .gap(px(12.))
            .px(px(10.))
            .text_size(px(metrics.body * 0.85))
            .text_color(dim)
            .children(dots)
            .child(host)
            .child(div().flex_1().min_w_0().truncate().child(status.line()))
            .when_some(self.failure.clone(), |el, failure| {
                el.child(div().text_color(theme.danger).truncate().child(failure))
            })
            .children(tasks)
            .child(div().id("cost").tooltip_text_(say("status_bar.cost_tip", &[])).child(status.cost.clone()))
            .child(context)
    }

    /// The header's model, provider, effort and mode pickers' faces, and Fast (chatview's header).
    pub(super) fn header_pickers(&self, ink: Hsla, menu_for: &mut dyn FnMut(Menu) -> Option<AnyElement>, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let header = &self.composer.header;
        let picked = header.menu.picked().cloned();
        let dropdown = |id: &'static str, label: String, enabled: bool| {
            flat(id).child(
                row()
                    .gap(px(6.))
                    .text_color(if enabled { ink } else { ink.opacity(0.45) })
                    .child(label)
                    .child(tinted("adwaita/pan-down-symbolic.svg", if enabled { ink } else { ink.opacity(0.45) })),
            )
        };
        let mut out = row().gap(px(4.));
        if let Some(fast) = header.fast {
            out = out.child(
                flat("fast")
                    .tooltip(say("chat_header.fast_tip", &[]))
                    .child(tinted("baude/baude-fast-symbolic.svg", if fast { theme.warning } else { ink }))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(Pick::Fast(!fast), cx))),
            );
        }
        let providers = header.menu.provider_rows();
        if !providers.is_empty() {
            let name = header
                .menu
                .provider_pick
                .as_ref()
                .and_then(|p| providers.iter().find(|(k, _)| k == p))
                .map_or_else(String::new, |(_, n)| n.clone());
            let only = header.menu.provider_only();
            out = out.child(super::view::hang(
                dropdown("provider", name, !only)
                    .tooltip(header.menu.provider_tip())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !only {
                            this.toggle_menu(Menu::Provider, cx)
                        }
                    })),
                menu_for(Menu::Provider),
                true,
            ));
        }
        let name = picked.as_ref().map_or_else(String::new, |r| r.name.clone());
        let tip = picked.as_ref().map_or_else(|| say("common.model", &[]), |r| r.slug.clone());
        let icon = picked.as_ref().and_then(|r| r.icon.clone());
        out = out.child(super::view::hang(
            flat("model")
                .tooltip(tip)
                .child(
                    row()
                        .gap(px(6.))
                        .text_color(ink)
                        .when_some(icon, |el, icon| {
                            el.child(svg().path(icon_path(&icon)).size(px(16.)).text_color(ink))
                        })
                        .child(name)
                        .child(tinted("adwaita/pan-down-symbolic.svg", ink)),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_menu(Menu::Model, cx);
                    if this.menu == Some(Menu::Model) {
                        this.model_search.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                    }
                })),
            menu_for(Menu::Model),
            true,
        ));
        let efforts = &header.efforts;
        if efforts.visible {
            let face = efforts
                .selected
                .as_ref()
                .and_then(|s| efforts.levels.iter().find(|(v, _)| v == s))
                .map_or_else(|| efforts.face.clone(), |(_, w)| w.clone());
            let on = efforts.sensitive && !efforts.levels.is_empty();
            out = out.child(super::view::hang(
                dropdown("effort", face, on)
                    .tooltip(efforts.tooltip.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if on {
                            this.toggle_menu(Menu::Effort, cx)
                        }
                    })),
                menu_for(Menu::Effort),
                true,
            ));
        }
        let modes = &header.modes;
        if modes.visible {
            let face = modes
                .selected
                .as_ref()
                .and_then(|s| modes.modes.iter().find(|(v, _)| v == s))
                .map_or_else(|| say("report.mode", &[]), |(_, l)| l.clone());
            out = out.child(super::view::hang(
                dropdown("mode", face, true)
                    .tooltip(say("chat_header.mode_tip", &[]))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Mode, cx))),
                menu_for(Menu::Mode),
                true,
            ));
        }
        out
    }

    /// The pickers' menus' entries: the model palette (a search over the models, by family), the providers, the
    /// effort levels, the modes.
    pub(super) fn picker_entries(
        &self,
        menu: Menu,
        mut entries: gpui::Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let theme = cx.theme().clone();
        let header = &self.composer.header;
        let entry = |id: SharedString, label: String, picked: bool, pick: Pick, cx: &mut Context<Self>| {
            super::view::menu_button(id, label, picked)
                .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx)))
        };
        match menu {
            Menu::Model => {
                entries = entries.child(div().pb(px(4.)).child(Input::new(&self.model_search).small()));
                let query = self.model_search.read(cx).value().to_string();
                let rows = &header.menu.rows;
                let shown = mm::search(rows, &query);
                let mut list = column().id("model-rows").max_h(px(420. - 48.)).overflow_y_scroll();
                if shown.is_empty() {
                    list = list.child(
                        div()
                            .p(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(say("model_picker.none", &[])),
                    );
                }
                for (at, &i) in shown.iter().enumerate() {
                    let model = &rows[i];
                    if mm::heading_at(rows, &shown, at) {
                        list = list.child(
                            div()
                                .px(px(8.))
                                .pt(px(if at == 0 { 2. } else { 8. }))
                                .pb(px(2.))
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.muted_foreground)
                                .child(model.family.clone()),
                        );
                    }
                    let picked = header.menu.pick.as_deref() == Some(model.value.as_str());
                    let value = model.value.clone();
                    let name: String = if model.name.chars().count() > 40 {
                        format!("{}…", model.name.chars().take(39).collect::<String>())
                    } else {
                        model.name.clone()
                    };
                    list = list.child(
                        Button::new(SharedString::from(format!("model-{i}")))
                            .ghost()
                            .small()
                            .w_full()
                            .justify_start()
                            .tooltip(model.slug.clone())
                            .child(
                                row()
                                    .w_full()
                                    .gap(px(8.))
                                    .child(match &model.icon {
                                        Some(icon) => svg()
                                            .path(icon_path(icon))
                                            .size(px(16.))
                                            .text_color(theme.foreground)
                                            .into_any_element(),
                                        None => div().w(px(16.)).into_any_element(),
                                    })
                                    .child(div().flex_1().truncate().child(name))
                                    .child(
                                        div()
                                            .when(!picked, |d| d.invisible())
                                            .child(tinted("adwaita/object-select-symbolic.svg", theme.foreground)),
                                    ),
                            )
                            .when(picked, |b| b.selected(true))
                            .on_click(cx.listener(move |this, _, _, cx| this.pick(Pick::Model(value.clone()), cx))),
                    );
                }
                entries = entries.child(list);
            }
            Menu::Provider => {
                for (key, name) in header.menu.provider_rows() {
                    let picked = header.menu.provider_pick.as_deref() == Some(key.as_str());
                    let value = header.menu.alike.get(&key).cloned().unwrap_or_default();
                    entries = entries.child(entry(key.clone().into(), name, picked, Pick::Provider(value), cx));
                }
            }
            Menu::Effort => {
                for (level, words) in &header.efforts.levels {
                    let picked = header.efforts.selected.as_deref() == Some(level.as_str());
                    entries = entries.child(entry(
                        level.clone().into(),
                        words.clone(),
                        picked,
                        Pick::Effort(level.clone()),
                        cx,
                    ));
                }
            }
            Menu::Mode => {
                for (mode, label) in &header.modes.modes {
                    let picked = header.modes.selected.as_deref() == Some(*mode);
                    entries = entries.child(entry(
                        (*mode).into(),
                        label.clone(),
                        picked,
                        Pick::Mode((*mode).to_owned()),
                        cx,
                    ));
                }
            }
            _ => {}
        }
        entries
    }
}

/// The context meter (chatparts.ContextMeter): a rounded bar filled in the accent to what's used, its count over it,
/// in the window's background over the fill and the text's colour past it.
fn meter_bar(meter: &mm::Meter, theme: &gpui_component::Theme, metrics: Metrics) -> impl IntoElement {
    let fill = meter.fill.clamp(0., 1.) as f32;
    let width = 110.;
    let text = |colour: Hsla| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(width))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(metrics.body * 0.85 * 0.8))
            .text_color(colour)
            .child(meter.text.clone())
    };
    div()
        .id("meter")
        .relative()
        .w(px(width))
        .h(px(16.))
        .rounded(px(6.))
        .bg(theme.foreground.opacity(0.1))
        .overflow_hidden()
        .tooltip_text_(meter.tooltip.clone())
        .child(div().absolute().left_0().top_0().bottom_0().w(relative(fill)).bg(theme.primary))
        .child(text(theme.foreground))
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(relative(fill))
                .overflow_hidden()
                .child(text(theme.background)),
        )
}

/// A tooltip on a stateful element (gpui_component's Tooltip).
trait TipText: StatefulInteractiveElement + Sized {
    fn tooltip_text_(self, tip: impl Into<SharedString>) -> Self {
        let tip: SharedString = tip.into();
        self.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
    }
}

impl<T: StatefulInteractiveElement> TipText for T {}
