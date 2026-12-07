//! An ask drawn (inboxview.AskView): in the Inbox's list as a card, cut a few lines down (AskCard), or whole in a tab
//! of its own with its thread and a box that writes back (AskPage). What it says, how it's cut, its pictures, its
//! buttons and what pressing them asks of its host are client_core::inbox's, as gtk-rs draws them.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

use client_core::{
    copy::say,
    inbox::{
        self, AskItem, CUT, FADE, LineChange, PICTURE_BUTTON, PICTURE_ROW, PREVIEW_SHAPES,
        PREVIEW_TALL, Proposal, Request, flat,
    },
    pictures::PictureKey,
    state::HostItem,
    wire::types::{InboxAskStatus, InboxPicture, TaskField},
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, Hsla, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, RenderImage, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, canvas, div, img, linear_color_stop, linear_gradient,
    prelude::FluentBuilder, px, relative,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
};
use serde_json::{Map, Value};

use super::{
    Shell,
    view::{Metrics, column, flat as flat_button, icon, markdown_view, row, tinted},
};

/// What's open or typed in an ask as it's drawn again: Show more pressed, the version shown, its form's values, how
/// tall its text is (to know if it's cut).
pub(super) struct AskUi {
    pub opened: bool,
    pub shown: usize,
    pub fields: BTreeMap<String, Field>,
    pub tall: Rc<Cell<f32>>,
    pub filled_from: Option<String>,
    /// Shown in the chat that asked: who it's from not said.
    pub no_sender: bool,
}

pub(super) enum Field {
    Text(Entity<InputState>),
    Number(Entity<InputState>),
    Bool(bool),
    Choice(String),
}

/// Which of an ask's menus is open.
#[derive(Clone, PartialEq)]
pub(super) enum AskMenu {
    More(HostItem),
    Dismiss(HostItem),
    Forward(HostItem),
    Choice(HostItem, String),
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl AskUi {
    pub fn new(item: &AskItem, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let mut ui = Self {
            opened: false,
            shown: item.ask.versions.len(),
            fields: BTreeMap::new(),
            tall: Rc::new(Cell::new(0.)),
            filled_from: None,
            no_sender: false,
        };
        ui.make_fields(item, window, cx);
        ui
    }

    fn make_fields(&mut self, item: &AskItem, window: &mut Window, cx: &mut Context<Shell>) {
        let form = &item.version(self.shown).form;
        let mut fields = BTreeMap::new();
        for f in form {
            let default = inbox::field_default(f);
            use client_core::wire::types::TaskFieldType;
            let field = match f.r#type {
                TaskFieldType::Bool => Field::Bool(default.as_bool().unwrap_or(false)),
                TaskFieldType::Choice => Field::Choice(value_text(&default)),
                kind => {
                    let text = value_text(&default);
                    let state = cx.new(|cx| {
                        let mut s = InputState::new(window, cx);
                        s.set_value(text, window, cx);
                        s
                    });
                    if kind == TaskFieldType::Number {
                        Field::Number(state)
                    } else {
                        Field::Text(state)
                    }
                }
            };
            fields.insert(f.name.clone(), field);
        }
        self.fields = fields;
    }

    /// The form's values, as a press sends them.
    pub fn values(&self, cx: &App) -> Map<String, Value> {
        self.fields
            .iter()
            .map(|(name, f)| {
                let v = match f {
                    Field::Text(s) => Value::String(s.read(cx).value().to_string()),
                    Field::Number(s) => {
                        let t = s.read(cx).value().trim().to_owned();
                        t.parse::<i64>()
                            .map(Value::from)
                            .or_else(|_| t.parse::<f64>().map(Value::from))
                            .unwrap_or(if t.is_empty() { Value::Null } else { Value::String(t) })
                    }
                    Field::Bool(b) => Value::Bool(*b),
                    Field::Choice(c) => Value::String(c.clone()),
                };
                (name.clone(), v)
            })
            .collect()
    }

    /// A model's answer written into the form.
    fn fill(&mut self, values: &BTreeMap<String, Value>, window: &mut Window, cx: &mut Context<Shell>) {
        for (name, f) in self.fields.iter_mut() {
            let Some(v) = values.get(name) else { continue };
            match f {
                Field::Text(s) | Field::Number(s) => {
                    let text = value_text(v);
                    s.update(cx, |s, cx| s.set_value(text, window, cx));
                }
                Field::Bool(b) => *b = v.as_bool().unwrap_or(*b),
                Field::Choice(c) => *c = value_text(v),
            }
        }
    }
}

/// A picture's meta, or a stand-in for one an ask names but doesn't list.
fn meta_of(item: &AskItem, n: usize, name: &str) -> InboxPicture {
    item.version(n)
        .pictures
        .iter()
        .find(|p| p.name == name)
        .cloned()
        .unwrap_or(InboxPicture {
            height: None,
            mime: "image/png".into(),
            name: name.to_owned(),
            size: 0,
            width: None,
        })
}

/// Its width over its height (a video with none said: 16:9; else 4:3).
pub(super) fn shape(meta: &InboxPicture) -> f32 {
    let w = flat(&meta.width).copied().unwrap_or(0) as f32;
    let h = flat(&meta.height).copied().unwrap_or(0) as f32;
    if w > 0. && h > 0. {
        w / h
    } else if inbox::is_video(&meta.mime) {
        16. / 9.
    } else {
        4. / 3.
    }
}

/// An accent colour of the ask buttons' palette (schema/tokens accent.*).
pub(super) fn accent(name: &str) -> Option<Hsla> {
    let hex = baude_theme::css_template(&format!("{{accent.{name}}}")).ok()?;
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()?;
    Some(gpui::rgb(n).into())
}

impl Shell {
    /// A picture's image, decoded once, if its bytes are here (else asked for: drawn again as they come).
    pub(super) fn picture_image(&mut self, key: &PictureKey) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.inbox.images.get(key) {
            return Some(image.clone());
        }
        let bytes = self.picture(key)?;
        let image = super::skin::decode(&bytes)?;
        self.inbox.images.insert(key.clone(), image.clone());
        Some(image)
    }

    /// A picture in a frame of the size given, cropped to it (cover) or fitted; a click opens it large, ← → stepping
    /// through the others of its group.
    pub(super) fn picture_box(
        &mut self,
        id: SharedString,
        key: PictureKey,
        meta: &InboxPicture,
        alt: &str,
        (w, h): (Option<f32>, f32),
        radius: f32,
        cover: bool,
        group: Vec<(PictureKey, InboxPicture, String)>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = cx.theme().clone();
        let image = self.picture_image(&key);
        let at = group.iter().position(|(k, _, _)| *k == key).unwrap_or(0);
        let tip = say("images.click_tip", &[("name", alt.into())]);
        let _ = meta;
        div()
            .id(id)
            .when_some(w, |el, w| el.w(px(w)))
            .when(w.is_none(), |el| el.w_full())
            .h(px(h))
            .flex_shrink_0()
            .rounded(px(radius))
            .overflow_hidden()
            .border_1()
            .border_color(theme.foreground.opacity(0.12))
            .cursor_pointer()
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .children(image.map(|image| {
                img(image)
                    .size_full()
                    .object_fit(if cover { ObjectFit::Cover } else { ObjectFit::Contain })
            }))
            .child(div().hidden().child(alt.to_owned()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.inbox.viewer = Some(super::inbox::Viewer {
                    items: group.clone(),
                    at,
                });
                cx.notify();
            }))
    }

    /// An ask's text as Markdown, its pictures drawn where they're named (an image naming one of its pictures:
    /// as wide as the column, its shape kept, up to a tallest).
    pub(super) fn ask_markdown(
        &mut self,
        id: &str,
        item: &AskItem,
        n: usize,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = cx.theme().mode.is_dark();
        let listed: BTreeSet<&str> = item.version(n).pictures.iter().map(|p| p.name.as_str()).collect();
        let picture_line = regex_lite_image();
        let mut parts: Vec<AnyElement> = vec![];
        let mut buffer = String::new();
        let group: Vec<(PictureKey, InboxPicture, String)> = item
            .version(n)
            .pictures
            .iter()
            .map(|p| {
                (
                    PictureKey::Ask {
                        ask: item.key(),
                        version: n,
                        name: p.name.clone(),
                    },
                    p.clone(),
                    p.name.clone(),
                )
            })
            .collect();
        let flush = |buffer: &mut String, parts: &mut Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>| {
            if !buffer.trim().is_empty() {
                let i = parts.len();
                // (as wide as the column: a list item's words otherwise get no width, and aren't drawn)
                parts.push(
                    div()
                        .w_full()
                        .child(markdown_view(SharedString::from(format!("{id}-md-{i}")), buffer, dark, window, cx))
                        .into_any_element(),
                );
            }
            buffer.clear();
        };
        for line in text.lines() {
            let found = picture_line(line.trim()).filter(|(_, src)| listed.contains(src.as_str()));
            match found {
                Some((alt, src)) => {
                    flush(&mut buffer, &mut parts, window, cx);
                    let meta = meta_of(item, n, &src);
                    let key = PictureKey::Ask {
                        ask: item.key(),
                        version: n,
                        name: src.clone(),
                    };
                    let shape = shape(&meta);
                    // (as wide as the text, its shape kept, TALLEST of the window's height at most: inboxview's
                    // WidePicture)
                    let view = window.viewport_size();
                    let tallest = (f32::from(view.height) * 0.55).max(280.);
                    let text = super::view::Metrics::of(&self.package).chat_max.min(f32::from(view.width) - 300.).max(200.);
                    let h = (text / shape).min(tallest);
                    let i = parts.len();
                    parts.push(
                        self.picture_box(
                            SharedString::from(format!("{id}-pic-{i}")),
                            key,
                            &meta,
                            if alt.is_empty() { &src } else { &alt },
                            (Some(h * shape), h),
                            12.,
                            false,
                            group.clone(),
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                None => {
                    buffer.push_str(line);
                    buffer.push('\n');
                }
            }
        }
        flush(&mut buffer, &mut parts, window, cx);
        column().w_full().gap(px(6.)).children(parts).into_any_element()
    }

    /// The ask drawn: who asked (its Bot's face, a link to its chat) and its state, ⋮; its text (cut, in a card: a
    /// fade and Show more, or a row of previews); its form; a model's answer; its pictures and buttons, Dismiss and
    /// Forward.
    pub(super) fn ask_view(
        &mut self,
        item: &AskItem,
        cutting: bool,
        threaded: bool,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = item.key();
        if !self.inbox.asks.contains_key(&key) {
            let ui = AskUi::new(item, window, cx);
            self.inbox.asks.insert(key.clone(), ui);
        }
        let (opened, mut n, no_sender) = {
            let ui = &self.inbox.asks[&key];
            (ui.opened, ui.shown, ui.no_sender)
        };
        // (a new version: shown, if the latest was)
        n = n.clamp(1, item.ask.versions.len().max(1));
        let live = item.live(n);
        let id = format!("ask-{}-{}", key.host, key.id);

        // who asked, and its state
        let from = item.from_line();
        let state = item.state_line().unwrap_or_default();
        let face = (item.from_bot() && !no_sender)
            .then(|| self.avatar(face_key(item), &flat(&item.ask.bot).cloned().unwrap_or_default(), 20., cx));
        let asker = (!item.ask.session.is_empty() && item.chat.is_some()).then(|| HostItem {
            host: item.host.clone(),
            id: item.ask.session.clone(),
        });
        let history = item.history(super::inbox::now(), &super::inbox::tz());
        let has_menu = (!threaded && !history.is_empty()) || item.stopped();
        let menu_open = self.inbox.ask_menu == Some(AskMenu::More(key.clone()));
        let more_menu = menu_open.then(|| {
            let mut entries = column().p(px(4.)).min_w(px(200.));
            if !threaded {
                entries = entries.child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(px(metrics.caption))
                        .text_color(theme.muted_foreground)
                        .child(say("inbox.history", &[])),
                );
                for (v, label) in &history {
                    let (v, k) = (*v, key.clone());
                    entries = entries.child(menu_entry(
                        SharedString::from(format!("{id}-v{v}")),
                        label.clone(),
                        v == n,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(ui) = this.inbox.asks.get_mut(&k) {
                                ui.shown = v;
                            }
                            this.inbox.ask_menu = None;
                            cx.notify();
                        }),
                        &theme,
                    ));
                }
            }
            if item.stopped() {
                let ask = item.ask.id.clone();
                let host = item.host.clone();
                entries = entries.child(menu_entry(
                    SharedString::from(format!("{id}-remove")),
                    say("common.remove", &[]),
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.inbox.ask_menu = None;
                        this.ask_request(&host, Request::Remove { ask: ask.clone() }, |_, _, _| {}, cx);
                    }),
                    &theme,
                ));
            }
            popover_card(entries, &theme).into_any_element()
        });
        let more_key = key.clone();
        let top = row()
            .gap(px(8.))
            .children(face)
            .child(
                div()
                    .id(SharedString::from(format!("{id}-from")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(metrics.caption))
                    .text_color(theme.muted_foreground)
                    .when(asker.is_some(), |el| el.cursor_pointer().hover(|s| s.text_color(theme.link)))
                    .when(!no_sender, |el| el.child(from))
                    .when_some(asker, |el, chat| {
                        el.on_click(cx.listener(move |this, _, window, cx| {
                            this.open_chat(chat.clone(), window, cx);
                            this.show_main(client_core::state::MainPage::Chat, cx);
                        }))
                    }),
            )
            .when(!state.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(px(metrics.caption))
                        .text_color(theme.muted_foreground)
                        .child(state.clone()),
                )
            })
            .when(has_menu, |el| {
                el.child(super::view::hang(
                    flat_button(SharedString::from(format!("{id}-more")))
                        .tooltip(say("inbox.more", &[]))
                        .child(tinted("adwaita/view-more-symbolic.svg", theme.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let m = AskMenu::More(more_key.clone());
                            this.inbox.ask_menu = if this.inbox.ask_menu.as_ref() == Some(&m) { None } else { Some(m) };
                            cx.notify();
                        })),
                    more_menu,
                    true,
                ))
            });

        // its text
        let v = item.version(n).clone();
        let mut text = if cutting { inbox::under_title(&v) } else { v.body.clone() };
        if item.stopped() && text == v.body {
            text = inbox::struck_first_heading(&text);
        }
        let previews: Vec<(String, String, InboxPicture)> = if cutting { inbox::previewed(&v) } else { vec![] }
            .into_iter()
            .filter_map(|(name, alt)| {
                let meta = v.pictures.iter().find(|p| p.name == name)?.clone();
                Some((name, alt, meta))
            })
            .collect();
        let tasting = !previews.is_empty() && !opened;
        if tasting {
            let listed: BTreeSet<&str> = v.pictures.iter().map(|p| p.name.as_str()).collect();
            text = inbox::without_pictures(&text, &listed);
        }
        let md = self.ask_markdown(&format!("{id}-{n}"), item, n, &text, window, cx);
        let md = div().when(item.stopped(), |el| el.opacity(0.55)).child(md);
        let body = if cutting {
            let tall = self.inbox.asks[&key].tall.clone();
            let cut = tall.get() > CUT + 1.;
            let measured = tall.clone();
            let show_label = say(if opened { "inbox.show_less" } else { "git.show_more" }, &[]);
            let toggle_key = key.clone();
            let show = (cut || opened || !previews.is_empty()).then(|| {
                flat_button(SharedString::from(format!("{id}-show")))
                    .label(show_label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(ui) = this.inbox.asks.get_mut(&toggle_key) {
                            ui.opened = !ui.opened;
                        }
                        cx.notify();
                    }))
            });
            let card_bg = theme.background;
            let clip = div()
                .relative()
                .when(!opened, |el| el.max_h(px(CUT)).overflow_hidden())
                .child(
                    div().relative().child(md).child(
                        canvas(
                            move |bounds, _, _| {
                                let h = f32::from(bounds.size.height);
                                if (measured.get() - h).abs() > 0.5 {
                                    measured.set(h);
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                )
                .when(cut && !opened, |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(FADE))
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(card_bg.opacity(0.), 0.),
                                linear_color_stop(card_bg, 1.),
                            )),
                    )
                });
            let mut body = column().gap(px(6.)).child(clip);
            if tasting {
                let numbers = inbox::numbered(&v);
                let strip = self.previews_row(item, n, &previews, &numbers, &id, cx);
                body = body.child(row().gap(px(10.)).child(strip).children(show));
            } else {
                body = body.children(show.map(|s| div().child(s)));
            }
            body.into_any_element()
        } else {
            md.into_any_element()
        };

        // its form
        let form = (!v.form.is_empty()).then(|| self.form_view(item, n, &v.form, live, metrics, &id, cx));

        // a model's answer
        let proposal = item.proposal().filter(|_| live);
        let suggested = match &proposal {
            Some(Proposal::Would { button, values, .. }) => {
                let fill_key = format!("{button:?}{}", serde_json::to_string(values).unwrap_or_default());
                let ui = self.inbox.asks.get_mut(&key).expect("its ui");
                if ui.filled_from.as_deref() != Some(&fill_key) {
                    ui.filled_from = Some(fill_key);
                    ui.fill(values, window, cx);
                }
                *button
            }
            _ => None,
        };
        let proposal_view = proposal.map(|p| self.proposal_view(item, p, metrics, &id, cx));

        // its pictures and buttons
        let numbers = inbox::numbered(&v);
        let mut picture_units: Vec<AnyElement> = vec![];
        let mut buttons: Vec<AnyElement> = vec![];
        let group: Vec<(PictureKey, InboxPicture, String)> = v
            .buttons
            .iter()
            .filter_map(|b| flat(&b.picture))
            .map(|name| {
                (
                    PictureKey::Ask {
                        ask: key.clone(),
                        version: n,
                        name: name.clone(),
                    },
                    meta_of(item, n, name),
                    name.clone(),
                )
            })
            .collect();
        for (i, b) in v.buttons.iter().enumerate() {
            let style = inbox::style_name(b.style);
            let press_key = key.clone();
            let picked = suggested == Some(i);
            let colour = (style != "primary" && style != "secondary").then(|| accent(style)).flatten();
            let make = |id: SharedString, label: AnyElement, cx: &mut Context<Self>| {
                let k = press_key.clone();
                let mut button = Button::new(id).small().disabled(!live).child(label);
                button = match (style, colour) {
                    ("primary", _) => button.primary(),
                    _ => button,
                };
                let words = if style == "yellow" { gpui::black().opacity(0.8) } else { gpui::white() };
                div()
                    .rounded(px(6.))
                    .when_some(colour, |el, c| el.bg(c).text_color(words))
                    .when(picked, |el| el.border_2().border_color(theme.ring))
                    .child(button.when(colour.is_some(), |b| b.ghost()).on_click(cx.listener(
                        move |this, _, _, cx| this.ask_press(&k, i, cx),
                    )))
                    .into_any_element()
            };
            match flat(&b.picture) {
                Some(name) if !tasting || !cutting => {
                    let meta = meta_of(item, n, name);
                    let shape = shape(&meta).max(1. / inbox::PICTURE_TALL);
                    let w = PICTURE_BUTTON;
                    let pic = self.picture_box(
                        SharedString::from(format!("{id}-pb-{i}")),
                        PictureKey::Ask {
                            ask: key.clone(),
                            version: n,
                            name: name.clone(),
                        },
                        &meta,
                        &b.label,
                        (None, w / shape),
                        12.,
                        true,
                        group.clone(),
                        cx,
                    );
                    let label = div()
                        .w_full()
                        .text_center()
                        .whitespace_normal()
                        .child(b.label.clone())
                        .into_any_element();
                    let press = make(SharedString::from(format!("{id}-b-{i}")), label, cx);
                    picture_units.push(
                        column()
                            .gap(px(6.))
                            .w(px(w))
                            .child(pic)
                            .child(div().w_full().child(press))
                            .into_any_element(),
                    );
                }
                Some(name) => {
                    // (a twin: its number and label, its picture in the previews over it)
                    let number = numbers.get(name).copied().unwrap_or(0);
                    let label = row()
                        .gap(px(8.))
                        .child(number_badge(number, &theme))
                        .child(b.label.clone())
                        .into_any_element();
                    buttons.push(make(SharedString::from(format!("{id}-t-{i}")), label, cx));
                }
                None => {
                    buttons.push(make(
                        SharedString::from(format!("{id}-b-{i}")),
                        div().child(b.label.clone()).into_any_element(),
                        cx,
                    ));
                }
            }
        }
        let pictures = (!picture_units.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(12.))
                .max_w(px(PICTURE_BUTTON * PICTURE_ROW as f32 + 24.))
                .children(picture_units)
        });
        let dismiss_key = key.clone();
        let dismiss_menu_open = self.inbox.ask_menu == Some(AskMenu::Dismiss(key.clone()));
        let quietly_key = key.clone();
        let dismiss_menu = dismiss_menu_open.then(|| {
            popover_card(
                column().p(px(4.)).child(menu_entry(
                    SharedString::from(format!("{id}-quietly")),
                    say("inbox.dismiss_quietly", &[]),
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.inbox.ask_menu = None;
                        this.ask_dismiss(&quietly_key, true, cx);
                    }),
                    &theme,
                )),
                &theme,
            )
            .into_any_element()
        });
        let menu_key = key.clone();
        let dismiss = super::view::hang(
            row()
                .child(
                    flat_button(SharedString::from(format!("{id}-dismiss")))
                        .label(say("code_apart.dismiss", &[]))
                        .tooltip(say("inbox.dismiss_tip", &[]))
                        .disabled(!live)
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_dismiss(&dismiss_key, false, cx))),
                )
                .child(
                    flat_button(SharedString::from(format!("{id}-dismiss-more")))
                        .disabled(!live)
                        .child(tinted("adwaita/pan-down-symbolic.svg", theme.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let m = AskMenu::Dismiss(menu_key.clone());
                            this.inbox.ask_menu = if this.inbox.ask_menu.as_ref() == Some(&m) { None } else { Some(m) };
                            cx.notify();
                        })),
                ),
            dismiss_menu,
            true,
        );
        let forward_open = self.inbox.ask_menu == Some(AskMenu::Forward(key.clone()));
        let forward_menu = forward_open.then(|| self.forward_popover(item, metrics, cx));
        let fkey = key.clone();
        let forward = super::view::hang(
            flat_button(SharedString::from(format!("{id}-forward")))
                .tooltip(say("inbox.forward_tip", &[]))
                .disabled(!live)
                .child(
                    row()
                        .gap(px(6.))
                        .child(say("inbox.forward_menu", &[]))
                        .child(tinted("adwaita/pan-down-symbolic.svg", theme.foreground)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let m = AskMenu::Forward(fkey.clone());
                    this.inbox.ask_menu = if this.inbox.ask_menu.as_ref() == Some(&m) { None } else { Some(m) };
                    cx.notify();
                })),
            forward_menu,
            true,
        );
        let buttons_row = row()
            .items_start()
            .gap(px(12.))
            .child(div().flex_1().flex().flex_wrap().gap(px(8.)).children(buttons))
            .child(dismiss)
            .child(forward);

        // what's been written to it since its latest version
        let comments: Vec<AnyElement> = item
            .comments_since_latest()
            .into_iter()
            .map(|c| {
                let by = c.by.as_deref().filter(|b| !b.is_empty());
                let pending = (c.pending && by.is_none())
                    .then(|| self.pending_row(item, &c.id, metrics, cx).into_any_element());
                comment_bubble(&c.text, by, metrics, &theme)
                    .children(pending)
                    .into_any_element()
            })
            .collect();

        column()
            .gap(px(12.))
            .child(top)
            .child(body)
            .children(comments)
            .children(form)
            .children(proposal_view)
            .children(pictures)
            .child(buttons_row)
            .into_any_element()
    }

    /// A row of previews of a cut ask's pictures, each numbered as its buttons are.
    fn previews_row(
        &mut self,
        item: &AskItem,
        n: usize,
        previews: &[(String, String, InboxPicture)],
        numbers: &BTreeMap<String, usize>,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let most = if previews.iter().all(|(_, _, m)| shape(m) < 1.) {
            inbox::PREVIEWS_PORTRAIT
        } else {
            inbox::PREVIEWS
        };
        let group: Vec<(PictureKey, InboxPicture, String)> = previews
            .iter()
            .map(|(name, alt, meta)| {
                (
                    PictureKey::Ask {
                        ask: item.key(),
                        version: n,
                        name: name.clone(),
                    },
                    meta.clone(),
                    alt.clone(),
                )
            })
            .collect();
        let mut tiles = vec![];
        for (i, (name, alt, meta)) in previews.iter().take(most).enumerate() {
            let s = shape(meta).clamp(PREVIEW_SHAPES.0, PREVIEW_SHAPES.1);
            let pic = self.picture_box(
                SharedString::from(format!("{id}-pv-{i}")),
                PictureKey::Ask {
                    ask: item.key(),
                    version: n,
                    name: name.clone(),
                },
                meta,
                alt,
                (Some(PREVIEW_TALL * s), PREVIEW_TALL),
                10.,
                true,
                group.clone(),
                cx,
            );
            let number = numbers.get(name).copied();
            tiles.push(
                div()
                    .relative()
                    .child(pic)
                    .children(number.map(|n| {
                        div()
                            .absolute()
                            .top(px(4.))
                            .left(px(4.))
                            .child(number_badge(n, &theme))
                    }))
                    .into_any_element(),
            );
        }
        row().gap(px(6.)).children(tiles).into_any_element()
    }

    fn form_view(
        &mut self,
        item: &AskItem,
        _n: usize,
        form: &[TaskField],
        live: bool,
        metrics: Metrics,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = item.key();
        let mut rows = column()
            .rounded(px(metrics.card))
            .border_1()
            .border_color(theme.border)
            .bg(theme.list);
        for (i, f) in form.iter().enumerate() {
            let label = inbox::field_label(f);
            let field = self.inbox.asks.get(&key).and_then(|ui| ui.fields.get(&f.name));
            let control: AnyElement = match field {
                Some(Field::Text(s)) => Input::new(s).disabled(!live).into_any_element(),
                Some(Field::Number(s)) => {
                    let ok = inbox::number_ok(&s.read(cx).value(), flat(&f.required).copied().unwrap_or(false));
                    div()
                        .when(!ok, |el| el.text_color(theme.danger))
                        .child(Input::new(s).disabled(!live))
                        .into_any_element()
                }
                Some(Field::Bool(on)) => {
                    let (k, name) = (key.clone(), f.name.clone());
                    Checkbox::new(SharedString::from(format!("{id}-f{i}")))
                        .checked(*on)
                        .disabled(!live)
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            if let Some(Field::Bool(b)) =
                                this.inbox.asks.get_mut(&k).and_then(|ui| ui.fields.get_mut(&name))
                            {
                                *b = *checked;
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                }
                Some(Field::Choice(picked)) => {
                    let choices: Vec<String> = f
                        .choices
                        .as_ref()
                        .and_then(|c| c.as_ref())
                        .map(|c| c.to_vec())
                        .unwrap_or_default();
                    let open = self.inbox.ask_menu == Some(AskMenu::Choice(key.clone(), f.name.clone()));
                    let menu = open.then(|| {
                        let mut entries = column().p(px(4.)).min_w(px(160.));
                        for c in &choices {
                            let (k, name, value) = (key.clone(), f.name.clone(), c.clone());
                            entries = entries.child(menu_entry(
                                SharedString::from(format!("{id}-f{i}-{c}")),
                                c.clone(),
                                c == picked,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(Field::Choice(p)) =
                                        this.inbox.asks.get_mut(&k).and_then(|ui| ui.fields.get_mut(&name))
                                    {
                                        *p = value.clone();
                                    }
                                    this.inbox.ask_menu = None;
                                    cx.notify();
                                }),
                                &theme,
                            ));
                        }
                        popover_card(entries, &theme).into_any_element()
                    });
                    let (k, name) = (key.clone(), f.name.clone());
                    super::view::hang(
                        flat_button(SharedString::from(format!("{id}-f{i}")))
                            .disabled(!live)
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(picked.clone())
                                    .child(tinted("adwaita/pan-down-symbolic.svg", theme.foreground)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let m = AskMenu::Choice(k.clone(), name.clone());
                                this.inbox.ask_menu =
                                    if this.inbox.ask_menu.as_ref() == Some(&m) { None } else { Some(m) };
                                cx.notify();
                            })),
                        menu,
                        true,
                    )
                    .into_any_element()
                }
                None => div().into_any_element(),
            };
            rows = rows.child(
                row()
                    .gap(px(12.))
                    .px(px(12.))
                    .min_h(px(48.))
                    .when(i > 0, |el| el.border_t_1().border_color(theme.border))
                    .child(div().flex_1().min_w_0().child(label))
                    .child(div().w(px(240.)).flex().justify_end().child(control)),
            );
        }
        rows.into_any_element()
    }

    fn proposal_view(
        &mut self,
        item: &AskItem,
        p: Proposal,
        metrics: Metrics,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let base = row()
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(metrics.card))
            .bg(theme.foreground.opacity(0.05));
        let text = match p {
            Proposal::Answering(words) => {
                return base
                    .items_center()
                    .child(gpui_component::spinner::Spinner::new().small())
                    .child(div().flex_1().child(words))
                    .into_any_element();
            }
            Proposal::Failed(words) => column().flex_1().child(div().whitespace_normal().child(words)),
            Proposal::Would { head, why, .. } => column()
                .flex_1()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::BOLD).child(head))
                .children(why.filter(|w| !w.is_empty()).map(|w| div().whitespace_normal().child(w))),
        };
        let (ask, host) = (item.ask.id.clone(), item.host.clone());
        base.child(text)
            .child(
                flat_button(SharedString::from(format!("{id}-drop")))
                    .label(say("code_apart.dismiss", &[]))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_request(&host, Request::DropProposal { ask: ask.clone() }, |_, _, _| {}, cx)
                    })),
            )
            .into_any_element()
    }

    /// Queued for its model: said so, with Send now.
    fn pending_row(&mut self, item: &AskItem, comment: &str, metrics: Metrics, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ask, host, comment) = (item.ask.id.clone(), item.host.clone(), comment.to_owned());
        row()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(metrics.caption))
                    .text_color(theme.muted_foreground)
                    .child(say("inbox.comment_pending", &[])),
            )
            .child(
                flat_button(SharedString::from(format!("send-now-{comment}")))
                    .label(say("inbox.send_comment_now", &[]))
                    .disabled(!item.alive)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let request = Request::SendNow {
                            ask: ask.clone(),
                            comment: comment.clone(),
                        };
                        this.ask_request(&host, request, |_, _, _| {}, cx)
                    })),
            )
    }

    /// Forward…: the Bots to send it to (searched), a note, and Forward.
    fn forward_popover(&mut self, item: &AskItem, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let query = self.inbox.forward_search.read(cx).value().to_string();
        let bots = self.network.read(|app| inbox::forward_bots(app, &query));
        let picked = self.inbox.forward_to.clone();
        let mut list = column().id("forward-bots").max_h(px(260.)).overflow_y_scroll();
        for b in &bots {
            let chat = b.chat.clone();
            let lit = picked.as_ref() == Some(&chat);
            let face = self.network.read(|app| {
                app.hosts.remotes.get(&chat.host).and_then(|r| {
                    let listed = r.chats.iter().find(|c| c.id == chat.id)?;
                    client_core::pictures::bot_key(&chat, listed)
                })
            });
            list = list.child(
                row()
                    .id(SharedString::from(format!("fwd-{}-{}", chat.host, chat.id)))
                    .gap(px(8.))
                    .px(px(8.))
                    .h(px(34.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(lit, |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(self.avatar(face, &b.name, 20., cx))
                    .child(div().flex_1().truncate().child(b.name.clone()))
                    .child(
                        div()
                            .text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground)
                            .child(b.host_label.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inbox.forward_to = Some(chat.clone());
                        cx.notify();
                    })),
            );
        }
        let ask = item.clone();
        let bots2 = bots.clone();
        popover_card(
            column()
                .w(px(320.))
                .p(px(8.))
                .gap(px(8.))
                .child(Input::new(&self.inbox.forward_search).cleanable(true))
                .child(list)
                .child(Input::new(&self.inbox.forward_note))
                .child(
                    row().justify_end().child(
                        Button::new("forward-go")
                            .primary()
                            .small()
                            .label(say("browser.forward", &[]))
                            .disabled(picked.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(to) = this.inbox.forward_to.clone() else { return };
                                let Some(bot) = bots2.iter().find(|b| b.chat == to) else { return };
                                let note = this.inbox.forward_note.read(cx).value().to_string();
                                let request = bot.request(&ask, &note);
                                this.inbox.ask_menu = None;
                                let host = ask.host.clone();
                                let bot = bot.clone();
                                this.ask_request(
                                    &host,
                                    request,
                                    move |this, reply, cx| {
                                        // (told there: delivered by this head, to a Bot on another host)
                                        let Some(text) = reply["deliver"].as_str() else { return };
                                        let input = Request::Input {
                                            session: bot.chat.id.clone(),
                                            text: text.to_owned(),
                                        };
                                        let (name, label) = (bot.name.clone(), bot.host_label.clone());
                                        this.request(&bot.chat.host, input.to_value(), move |this, reply, cx| {
                                            if let Some(why) = inbox::reply_error(&reply) {
                                                let said = say(
                                                    "inbox.forward_failed",
                                                    &[("bot", name.into()), ("host", label.into()), ("why", why.into())],
                                                );
                                                this.toast(&said, cx);
                                            }
                                        }, cx);
                                    },
                                    cx,
                                );
                            })),
                    ),
                ),
            &theme,
        )
        .into_any_element()
    }

    /// A Bot's face: its picture once it's here, its initial till then.
    pub(super) fn avatar(&mut self, key: Option<PictureKey>, name: &str, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let image = key.as_ref().and_then(|k| self.picture_image(k));
        let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        let (top, bottom) = avatar_colours(name);
        div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(gpui::rgb(top), 0.),
                gpui::linear_color_stop(gpui::rgb(bottom), 1.),
            ))
            .text_color(gpui::white())
            .text_size(px(size * 0.5))
            .font_weight(FontWeight::BOLD)
            .map(|el| match image {
                Some(image) => el.child(img(image).size_full().object_fit(ObjectFit::Cover)),
                None => el.child(initial),
            })
            .when(false, |el| el.bg(theme.background))
            .into_any_element()
    }

    /// A request of an ask's host: an error said in a toast; else done.
    pub(super) fn ask_request(
        &mut self,
        host: &str,
        request: Request,
        done: impl FnOnce(&mut Shell, &Value, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.request(
            host,
            request.to_value(),
            move |this, reply, cx| match inbox::reply_error(&reply) {
                Some(why) => this.toast(&why, cx),
                None => done(this, &reply, cx),
            },
            cx,
        );
    }

    fn ask_dismiss(&mut self, key: &HostItem, quiet: bool, cx: &mut Context<Self>) {
        let k = key.clone();
        self.ask_request(
            &key.host,
            Request::Dismiss { ask: key.id.clone(), quiet },
            move |this, _, _| this.inbox_concluded(&k),
            cx,
        );
    }

    fn ask_press(&mut self, key: &HostItem, i: usize, cx: &mut Context<Self>) {
        let Some(item) = self.network.read(|app| inbox::find(app, key)) else { return };
        let Some(ui) = self.inbox.asks.get(key) else { return };
        if !item.live(ui.shown) {
            return;
        }
        let version = item.version(ui.shown).n;
        let values = ui.values(cx);
        let k = key.clone();
        self.ask_request(
            &key.host,
            Request::Press {
                ask: key.id.clone(),
                button: i,
                values,
                version,
            },
            move |this, _, _| this.inbox_concluded(&k),
            cx,
        );
    }

    /// The card in the list: its title (a stopped one struck through and faint) and when, then the ask cut; answered,
    /// its last word in its place.
    pub(super) fn ask_card(
        &mut self,
        item: &AskItem,
        query: &str,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let gone = item.stopped();
        let done = matches!(item.status(), InboxAskStatus::Answered | InboxAskStatus::Withdrawn);
        let title = {
            let t = inbox::title_of(item.latest());
            if t.is_empty() { item.asker() } else { t }
        };
        let key = item.key();
        let id = format!("card-{}-{}", key.host, key.id);
        let head = row()
            .gap(px(8.))
            .child(
                div()
                    .id(SharedString::from(format!("{id}-title")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .when(gone, |el| el.line_through().opacity(0.55))
                    .child(shaded(&title, query, &theme))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_ask(key.clone(), cx))),
            )
            .when(!gone, |el| {
                el.child(
                    div()
                        .text_size(px(metrics.caption))
                        .text_color(theme.muted_foreground)
                        .child(super::inbox::clock(item.ask.at.as_f64().unwrap_or(0.))),
                )
            });
        let inside = if done {
            self.done_summary(item, metrics, cx)
        } else {
            self.ask_view(item, true, false, metrics, window, cx)
        };
        column()
            .gap(px(10.))
            .pt(px(14.))
            .px(px(16.))
            .pb(px(16.))
            .rounded(px(metrics.card + 4.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_xs()
            .when(gone, |el| el.opacity(0.85))
            .child(head)
            .child(inside)
            .into_any_element()
    }

    /// An ask a chat's agent made, shown in that chat as the Inbox shows it (inboxview.AskInChat): its card, who it's
    /// from not said, a quiet ↩ Reply in its head that answers it from the chat's own box; None once it's answered or
    /// dismissed (the call's own card then, with Answered under it).
    pub(super) fn ask_in_chat(
        &mut self,
        key: &HostItem,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.network.read(|app| inbox::in_chat(app, key))?;
        self.asks_seen.insert(key.clone());
        if !self.inbox.asks.contains_key(key) {
            let ui = AskUi::new(&item, window, cx);
            self.inbox.asks.insert(key.clone(), ui);
        }
        if let Some(ui) = self.inbox.asks.get_mut(key) {
            ui.no_sender = true;
        }
        let theme = cx.theme().clone();
        let card = self.ask_card(&item, "", metrics, window, cx);
        let k = key.clone();
        let reply = div()
            .id(SharedString::from(format!("reply-{}-{}", key.host, key.id)))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .py(px(2.))
            .rounded(px(6.))
            .opacity(0.78)
            .cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
            .child(icon("adwaita/mail-reply-sender-symbolic.svg"))
            .child(say("inbox.reply", &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.reply_to_ask(k.clone(), window, cx)));
        Some(
            div()
                .relative()
                .child(card)
                .child(div().absolute().top(px(10.)).right(px(16.)).child(reply))
                .into_any_element(),
        )
    }

    /// An ask of this chat's answered in words from its box (its card's Reply): the box says so over it, and what's
    /// sent next goes to the ask (inbox_say), not the chat.
    pub(super) fn reply_to_ask(&mut self, key: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        self.reply_ask = Some(key);
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// What's written sent to the ask being replied to; put back, and said, if its host won't take it.
    pub(super) fn send_reply(&mut self, key: HostItem, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reply_ask = None;
        self.composer.update(cx, |input, cx| input.set_value("", window, cx));
        let request = Request::Say { ask: key.id.clone(), text: typed.clone(), attachments: vec![] };
        self.request(&key.host, request.to_value(), move |this, reply, cx| {
            if let Some(why) = inbox::reply_error(&reply) {
                this.toast(&why, cx);
                let handle = this.window;
                cx.spawn(async move |weak, cx| {
                    let _ = cx.update_window(handle, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this.composer.read(cx).value().is_empty() {
                                this.composer.update(cx, |input, cx| input.set_value(typed, window, cx));
                            }
                        });
                    });
                })
                .detach();
            }
        }, cx);
    }

    /// An answered ask's last word: what was said (written, or the button pressed) as a bubble, Queued with Send now;
    /// else Dismissed (quietly), or Withdrawn; a taste of its pictures over it.
    fn done_summary(&mut self, item: &AskItem, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let v = item.latest().clone();
        let shown: Vec<(String, String, InboxPicture)> = inbox::previewed(&v)
            .into_iter()
            .filter_map(|(name, alt)| {
                let meta = v.pictures.iter().find(|p| p.name == name)?.clone();
                Some((name, alt, meta))
            })
            .collect();
        let id = format!("done-{}-{}", item.host, item.ask.id);
        let previews = (!shown.is_empty())
            .then(|| self.previews_row(item, item.ask.versions.len(), &shown, &inbox::numbered(&v), &id, cx));
        let answer = flat(&item.ask.answer);
        let comments = item.ask.comments.as_deref().unwrap_or_default();
        let queued = comments.iter().rev().find(|c| c.pending);
        let said = queued
            .map(|c| c.text.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| answer.and_then(|a| flat(&a.text).cloned()).filter(|t| !t.is_empty()))
            .or_else(|| answer.filter(|a| a.button >= 0).map(|a| a.label.clone()))
            .filter(|t| !t.is_empty());
        let withdrawn = item.status() == InboxAskStatus::Withdrawn;
        let last = match said.filter(|_| !withdrawn) {
            None => {
                let quiet = answer.and_then(|a| flat(&a.quiet).copied()).unwrap_or(false);
                div()
                    .text_color(theme.muted_foreground)
                    .child(say(
                        if withdrawn {
                            "inbox.withdrawn"
                        } else if quiet {
                            "inbox.dismissed_quietly"
                        } else {
                            "inbox.dismissed"
                        },
                        &[],
                    ))
                    .into_any_element()
            }
            Some(said) => {
                let pending = queued.map(|q| self.pending_row(item, &q.id, metrics, cx).into_any_element());
                comment_bubble(&said, None, metrics, &theme).children(pending).into_any_element()
            }
        };
        column().gap(px(10.)).mt(px(4.)).children(previews).child(last).into_any_element()
    }

    /// An ask in a tab of its own: all of it, a banner once it's answered elsewhere, its earlier versions and what
    /// was written between them folded at its foot, and a box that writes to whoever asked.
    pub(super) fn ask_page(
        &mut self,
        key: &HostItem,
        metrics: Metrics,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let found = self.network.read(|app| inbox::find(app, key));
        let gone = found.is_none();
        let item = match found.or_else(|| self.inbox.last_seen.get(key).cloned()) {
            Some(mut item) => {
                self.inbox.last_seen.insert(key.clone(), item.clone());
                if gone {
                    item.ask.status = InboxAskStatus::Answered;
                }
                item
            }
            None => return div().into_any_element(),
        };
        let banner = gone.then(|| {
            div()
                .w_full()
                .py(px(10.))
                .text_center()
                .bg(theme.accent)
                .text_color(theme.accent_foreground)
                .child(say("inbox.gone", &[]))
        });
        let view = self.ask_view(&item, false, true, metrics, window, cx);
        let thread = self.thread_view(&item, metrics, window, cx);
        let column_w = super::view::clamp_width(width, metrics.chat_max, metrics.chat_tighten);
        let full = self.setting_value("full_width").as_bool().unwrap_or(false);
        let inner = column()
            .when(!full, |el| el.w(px(column_w)))
            .when(full, |el| el.w_full())
            .child(div().pt(px(18.)).px(px(28.)).pb(px(18.)).child(view))
            .children(thread);
        let writes = item.writes_to();
        let typed = !self.inbox.composer.read(cx).value().trim().is_empty();
        let bot = if item.is_task() {
            flat(&item.ask.bot).cloned().unwrap_or_else(|| "Bot".into())
        } else {
            item.asker()
        };
        let composer = (writes || typed).then(|| self.ask_composer(key, &bot, writes, metrics, cx));
        column()
            .flex_1()
            .min_h_0()
            .children(banner)
            .child(
                div()
                    .id(SharedString::from(format!("ask-page-{}", key.id)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(row().justify_center().child(inner)),
            )
            .children(composer.map(|c| div().px(px(20.)).pb(px(10.)).child(c)))
            .into_any_element()
    }

    fn ask_composer(&mut self, key: &HostItem, bot: &str, writes: bool, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let chips: Vec<AnyElement> = self
            .inbox
            .attached
            .iter()
            .enumerate()
            .map(|(i, a)| {
                row()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .bg(theme.foreground.opacity(0.06))
                    .child(div().max_w(px(160.)).truncate().child(a.name.clone()))
                    .child(
                        flat_button(SharedString::from(format!("unattach-{i}")))
                            .xsmall()
                            .child(tinted("adwaita/window-close-symbolic.svg", theme.foreground))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if i < this.inbox.attached.len() {
                                    this.inbox.attached.remove(i);
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        let k = key.clone();
        let k2 = key.clone();
        column()
            .gap(px(6.))
            .when(!chips.is_empty(), |el| el.child(row().gap(px(6.)).flex_wrap().children(chips)))
            .child(
                row()
                    .items_end()
                    .gap(px(6.))
                    .pl(px(6.))
                    .pr(px(6.))
                    .py(px(3.))
                    .rounded(px(metrics.composer))
                    .border_1()
                    .border_color(theme.input)
                    .bg(theme.list)
                    .child(
                        flat_button("ask-attach")
                            .tooltip(say("attachments.attach_tip", &[]))
                            .child(tinted("adwaita/list-add-symbolic.svg", theme.foreground))
                            .on_click(cx.listener(move |this, _, window, cx| this.ask_attach_pick(&k, window, cx))),
                    )
                    .child(div().flex_1().min_w_0().pb(px(2.)).child(Input::new(&self.inbox.composer).appearance(false)))
                    .child(
                        Button::new("ask-send")
                            .small()
                            .outline()
                            .disabled(!writes)
                            .tooltip(say("inbox.send_to", &[("bot", bot.into())]))
                            .child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                            .on_click(cx.listener(move |this, _, window, cx| this.ask_send(&k2, window, cx))),
                    ),
            )
            .into_any_element()
    }

    fn ask_attach_pick(&mut self, _key: &HostItem, _window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(say("attachments.attach_tip", &[]).into()),
        });
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let _ = weak.update(cx, |this, cx| {
                for p in paths {
                    match client_core::attachments::Attachment::from_path(&p) {
                        Ok(a) => this.inbox.attached.push(a),
                        Err(why) => this.toast(&why, cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn ask_send(&mut self, key: &HostItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.network.read(|app| inbox::find(app, key)) else { return };
        let text = self.inbox.composer.read(cx).value().trim().to_owned();
        if (text.is_empty() && self.inbox.attached.is_empty()) || !item.writes_to() {
            return;
        }
        let attachments = client_core::attachments::blocks(&self.inbox.attached);
        let k = key.clone();
        let composer = self.inbox.composer.clone();
        let handle = self.window;
        self.ask_request(
            &key.host,
            Request::Say {
                ask: key.id.clone(),
                text,
                attachments,
            },
            move |this, _, _| {
                this.inbox.attached.clear();
                this.inbox.clear_composer = true;
                this.inbox_concluded(&k);
            },
            cx,
        );
        let _ = (window, composer, handle);
    }

    /// Its thread, oldest first, folded: each earlier version (what it changed, or all of it) and what was written
    /// back between them.
    fn thread_view(&mut self, item: &AskItem, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let versions = &item.ask.versions;
        let comments = item.ask.comments.as_deref().unwrap_or_default();
        if versions.len() <= 1 && comments.is_empty() {
            return None;
        }
        let open = self.inbox.history_open;
        let head = row()
            .id("ask-history")
            .gap(px(6.))
            .cursor_pointer()
            .child(tinted(
                if open { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" },
                theme.foreground,
            ))
            .child(say("inbox.thread_history", &[]))
            .on_click(cx.listener(|this, _, _, cx| {
                this.inbox.history_open = !this.inbox.history_open;
                cx.notify();
            }));
        let mut col = column().px(px(28.)).pb(px(18.)).gap(px(10.)).child(head);
        if !open {
            return Some(col.into_any_element());
        }
        let whole = self.inbox.thread_whole;
        if versions.len() > 2 {
            col = col.child(
                row()
                    .child(
                        Button::new("thread-changes")
                            .small()
                            .label(say("meta.tool_changes", &[]))
                            .selected(!whole)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inbox.thread_whole = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("thread-whole")
                            .small()
                            .label(say("inbox.whole", &[]))
                            .selected(whole)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inbox.thread_whole = true;
                                cx.notify();
                            })),
                    ),
            );
        }
        enum It<'a> {
            Version(usize),
            Comment(&'a client_core::wire::types::InboxAskCommentsItem),
        }
        let mut items: Vec<(f64, It)> = versions[..versions.len().saturating_sub(1)]
            .iter()
            .enumerate()
            .map(|(i, v)| (v.at.as_f64().unwrap_or(0.), It::Version(i + 1)))
            .collect();
        for c in comments {
            items.push((c.at.as_f64().unwrap_or(0.), It::Comment(c)));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (at, it) in items {
            match it {
                It::Comment(c) => {
                    let by = c.by.as_deref().filter(|b| !b.is_empty());
                    col = col.child(comment_bubble(&c.text, by, metrics, &theme).child(
                        div()
                            .w_full()
                            .when(by.is_none(), |el| el.text_right())
                            .text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground)
                            .child(super::inbox::clock(at)),
                    ));
                }
                It::Version(n) => {
                    let v = item.version(n);
                    let inside = if !whole && n > 1 {
                        changes_view(&item.version(n - 1).body, &v.body, &theme).into_any_element()
                    } else {
                        self.ask_markdown(&format!("thread-{}-{n}", item.ask.id), item, n, &v.body, window, cx)
                    };
                    col = col.child(
                        column()
                            .gap(px(8.))
                            .p(px(12.))
                            .rounded(px(metrics.card))
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::BOLD)
                                            .child(say("inbox.version_n", &[("n", n.to_string().into())])),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(metrics.caption))
                                            .text_color(theme.muted_foreground)
                                            .child(super::inbox::clock(v.at.as_f64().unwrap_or(0.))),
                                    ),
                            )
                            .child(inside),
                    );
                }
            }
        }
        Some(col.into_any_element())
    }
}

/// Adw.Avatar's colours for a name, as it picks them: its 14 gradients (_avatar.scss), by g_str_hash's.
fn avatar_colours(name: &str) -> (u32, u32) {
    const COLOURS: [(u32, u32); 14] = [
        (0x83b6ec, 0x337fdc),
        (0x7ad9f1, 0x0f9ac8),
        (0x8de6b1, 0x29ae74),
        (0xb5e98a, 0x6ab85b),
        (0xf8e359, 0xd29d09),
        (0xffcb62, 0xd68400),
        (0xffa95a, 0xed5b00),
        (0xf78773, 0xe62d42),
        (0xe973ab, 0xe33b6a),
        (0xcb78d4, 0x9945b5),
        (0x9e91e8, 0x7a59ca),
        (0xe3cf9c, 0xb08952),
        (0xbe916d, 0x785336),
        (0xc0bfbc, 0x6e6d71),
    ];
    let hash = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33).wrapping_add(b as i8 as u32));
    COLOURS[(hash % 14) as usize]
}

fn face_key(item: &AskItem) -> Option<PictureKey> {
    let chat = item.bot_chat()?;
    item.chat
        .as_ref()
        .and_then(|c| client_core::pictures::bot_key(&chat, c))
}

/// `![alt](src)` alone on a line: its alt and src.
fn regex_lite_image() -> impl Fn(&str) -> Option<(String, String)> {
    |line: &str| {
        let rest = line.strip_prefix("![")?;
        let (alt, rest) = rest.split_once("](")?;
        let src = rest.strip_suffix(')')?;
        (!src.contains(' ')).then(|| (alt.to_owned(), src.to_owned()))
    }
}

/// What someone wrote, as a bubble: the person's on the right, others' (by) on the left under their name.
pub(super) fn comment_bubble(text: &str, by: Option<&str>, metrics: Metrics, theme: &gpui_component::Theme) -> gpui::Div {
    let mine = by.is_none();
    column()
        .gap(px(4.))
        .when(mine, |el| el.items_end())
        .when(!mine, |el| el.items_start())
        .children(by.map(|b| {
            div()
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(b.to_owned())
        }))
        .child(
            div()
                .max_w(relative(0.86))
                .rounded(px(metrics.bubble))
                .px(px(12.))
                .py(px(8.))
                .bg(if mine { theme.primary.opacity(0.15) } else { theme.foreground.opacity(0.06) })
                .whitespace_normal()
                .child(text.to_owned()),
        )
}

/// A small round number, as a picture's buttons and previews carry it.
pub(super) fn number_badge(n: usize, theme: &gpui_component::Theme) -> impl IntoElement {
    div()
        .size(px(18.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.foreground.opacity(0.75))
        .text_color(theme.background)
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .child(n.to_string())
}

/// A menu's card, as the window's other menus are drawn.
pub(super) fn popover_card(inside: impl IntoElement, theme: &gpui_component::Theme) -> gpui::Div {
    div()
        .occlude()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_lg()
        .child(inside)
}

pub(super) fn menu_entry(
    id: SharedString,
    label: String,
    checked: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    theme: &gpui_component::Theme,
) -> impl IntoElement {
    row()
        .id(id)
        .gap(px(8.))
        .px(px(10.))
        .h(px(30.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|s| s.bg(theme.accent))
        .child(div().w(px(16.)).children(checked.then(|| icon("adwaita/object-select-symbolic.svg"))))
        .child(div().flex_1().truncate().child(label))
        .on_click(on_click)
}

/// text with what's searched for shaded in it (found.match).
pub(super) fn shaded(text: &str, query: &str, theme: &gpui_component::Theme) -> gpui::StyledText {
    let mut runs = vec![];
    if !query.is_empty() {
        let lower = text.to_lowercase();
        let q = query.to_lowercase();
        let mut from = 0;
        while let Some(at) = lower[from..].find(&q) {
            let start = from + at;
            runs.push((start..start + q.len(), gpui::HighlightStyle {
                background_color: Some(theme.warning.opacity(0.35)),
                ..Default::default()
            }));
            from = start + q.len();
        }
    }
    gpui::StyledText::new(text.to_owned()).with_highlights(runs)
}

/// What one version changed from the one before: taken out struck and red, put in green.
fn changes_view(before: &str, after: &str, theme: &gpui_component::Theme) -> impl IntoElement {
    column().gap(px(2.)).children(inbox::line_changes(before, after).into_iter().map(|(how, text)| {
        div()
            .whitespace_normal()
            .map(|el| match how {
                LineChange::Same => el,
                LineChange::Added => el.text_color(theme.success),
                LineChange::Removed => el.text_color(theme.danger).line_through(),
            })
            .child(if text.is_empty() { " ".to_owned() } else { text })
    }))
}
