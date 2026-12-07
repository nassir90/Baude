//! An Inbox ask drawn as a card (inboxview.AskCard and AskView), from client-core's ask_card, as GTK's ask_card.rs
//! draws it: in a chat, an ask_user call's ask in the call's place and an AskUserQuestion's in its form's
//! (inboxview.AskInChat); who it's from not said there. Its boxes are gpui-component inputs, made before the rows are
//! drawn (Shell::prepare_asks); what's put in the rest is kept in FORMS; its menus (a drop-down's, Dismiss's, Forward…)
//! open in place, kept in the transcript's open state.

use std::{cell::RefCell, collections::HashMap};

use client_core::{
    ask_card::{self, Act as AskAct, CUT, Comment, Field, FieldKind, Forms, Look as ButtonLook, Proposal, Replying, Shown, Summary, Typed},
    copy::say,
};
use gpui::{
    AnyElement, App, AppContext, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, canvas, deferred, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    input::{Input, InputEvent, InputState},
};

use super::{Act, Ctx, button, column, icon, markdown, row_box, spinner};

/// px a cut ask's body fades out over (inboxview.FADE).
const FADE: f32 = 48.;

thread_local! {
    /// What's been put in asks' forms, and which are opened, kept as the transcript's drawn again.
    static FORMS: RefCell<Forms> = RefCell::new(Forms::default());
    /// Each ask's boxes ("<ask>/<field>", and "<ask>/:search", "<ask>/:note" for Forward…'s).
    static INPUTS: RefCell<HashMap<String, Entity<InputState>>> = RefCell::new(HashMap::new());
    /// How tall each ask's body is, whole, as last laid out (cut, or not).
    static TALL: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
    /// Forward…'s Bot picked, by ask.
    static PICKED: RefCell<HashMap<String, usize>> = RefCell::new(HashMap::new());
    /// The Bots an ask can be forwarded to, and Forward…'s searches by ask, as the rows are drawn (prepare_all).
    static BOTS: RefCell<Vec<ask_card::Bot>> = const { RefCell::new(Vec::new()) };
    static SEARCHES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// The ask what's written in the chat's box answers (its card's Reply, BaudeInternal#499).
    static REPLYING: RefCell<Option<Replying>> = const { RefCell::new(None) };
}

/// The ask what's written answers, if one is being replied to.
pub fn replying() -> Option<Replying> {
    REPLYING.with_borrow(Clone::clone)
}

/// One of the chat's asks replied to, or none (×, sent, or another chat opened).
pub fn set_replying(to: Option<Replying>) {
    REPLYING.replace(to);
}

fn input(key: &str) -> Option<Entity<InputState>> {
    INPUTS.with_borrow(|i| i.get(key).cloned())
}

/// The boxes an ask's card needs, made once (its fields', Forward…'s search and message): what's typed kept in FORMS.
pub fn prepare(shown: &Shown, window: &mut Window, cx: &mut gpui::Context<super::super::Shell>) {
    let id = shown.ask.id.clone();
    let mut wanted: Vec<(String, Option<Field>, String)> = shown
        .fields()
        .into_iter()
        .filter(|f| matches!(f.kind, FieldKind::Text { .. } | FieldKind::Number { .. }))
        .map(|f| (format!("{id}/{}", f.name), Some(f), String::new()))
        .collect();
    wanted.push((format!("{id}/:search"), None, say("inbox.search_bots", &[])));
    wanted.push((format!("{id}/:note"), None, say("inbox.forward_note_hint", &[])));
    for (key, field, hint) in wanted {
        if input(&key).is_some() {
            continue;
        }
        let text = field
            .as_ref()
            .and_then(|f| match FORMS.with_borrow(|forms| forms.typed(&id, f)) {
                Typed::Text(t) => Some(t),
                _ => None,
            })
            .unwrap_or_default();
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        state.update(cx, |s, cx| s.set_value(text, window, cx));
        let (ask, name) = (id.clone(), field.map(|f| f.name));
        cx.subscribe_in(&state, window, move |_, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(name) = &name {
                    let text = state.read(cx).value().to_string();
                    FORMS.with_borrow_mut(|f| f.put(&ask, name, Typed::Text(text)));
                }
                cx.notify();
            }
        })
        .detach();
        INPUTS.with_borrow_mut(|i| i.insert(key, state));
    }
}

/// A model's answer put in the form, once: into its boxes too.
pub fn fill(shown: &Shown, window: &mut Window, cx: &mut App) {
    if !FORMS.with_borrow_mut(|f| f.fill(shown)) {
        return;
    }
    for f in shown.fields() {
        if let (Some(state), Typed::Text(text)) =
            (input(&format!("{}/{}", shown.ask.id, f.name)), FORMS.with_borrow(|forms| forms.typed(&shown.ask.id, &f)))
        {
            state.update(cx, |s, cx| s.set_value(text, window, cx));
        }
    }
}

/// The form's values, as a press sends them.
pub fn values(shown: &Shown) -> std::collections::BTreeMap<String, serde_json::Value> {
    FORMS.with_borrow(|f| f.values(shown))
}

/// Forward…'s choice: the Bot picked and the message, its boxes emptied.
pub fn forward_choice(shown: &Shown, bots: &[ask_card::Bot], window: &mut Window, cx: &mut App) -> Option<(ask_card::Bot, String)> {
    let i = PICKED.with_borrow_mut(|p| p.remove(&shown.ask.id))?;
    let bot = bots.get(i)?.clone();
    let note = input(&format!("{}/:note", shown.ask.id))
        .map(|s| {
            let text = s.read(cx).value().to_string();
            s.update(cx, |s, cx| s.set_value("", window, cx));
            text
        })
        .unwrap_or_default();
    Some((bot, note))
}

/// An ask in its chat (AskInChat's card): drawn as a tool call is, no fill, the rule's border.
pub fn in_chat(shown: &Shown, ctx: &Ctx) -> AnyElement {
    card(shown, ctx, true)
        .border_1()
        .border_color(ctx.look.rule)
        .rounded(px(ctx.look.card_radius))
        .into_any_element()
}

/// "Answered in the Inbox", under an ask_user call's own card once its ask is out of the Inbox.
pub fn answered(ctx: &Ctx) -> AnyElement {
    div().text_color(ctx.look.dim).child(say("inbox.answered_in_chat", &[])).into_any_element()
}

/// AskCard: its title, when, Reply (in a chat), then the ask (AskView), or what was said once it's answered.
pub fn card(shown: &Shown, ctx: &Ctx, in_chat: bool) -> gpui::Div {
    let look = &ctx.look;
    let id = shown.ask.id.clone();
    let gone = shown.gone();
    let (host, ask) = (shown.host.clone(), id.clone());
    let mut head = row_box().gap(px(8.)).child(
        div()
            .id(SharedString::from(format!("ask/{id}/title")))
            .flex_1()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::BOLD)
            .cursor_pointer()
            .when(gone, |el| el.line_through().opacity(0.55))
            .child(shown.title())
            .on_click(ctx.on(move || Act::OpenAsk(host.clone(), ask.clone()))),
    );
    if !gone {
        head = head.child(div().flex_none().text_size(px(look.body * 0.82)).text_color(look.dim).child(shown.at()));
    }
    if in_chat {
        let to = Replying::to(shown);
        head = head.child(
            row_box()
                .id(SharedString::from(format!("ask/{id}/reply")))
                .flex_none()
                .gap(px(5.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(6.))
                .opacity(0.78)
                .cursor_pointer()
                .hover(|el| el.bg(look.fg.opacity(0.08)))
                .child(icon("adwaita/mail-reply-sender-symbolic.svg").text_color(look.fg))
                .child(div().font_weight(FontWeight::BOLD).child(say("inbox.reply", &[])))
                .on_click(ctx.on(move || Act::Reply(to.clone()))),
        );
    }
    let body: AnyElement = match shown.summary() {
        Some(summary) => said(shown, &summary, ctx),
        None => view(shown, ctx, in_chat),
    };
    column().gap(px(10.)).pt(px(14.)).px(px(16.)).pb(px(16.)).child(head).child(body)
}

fn bubble(key: &str, text: &str, ctx: &Ctx) -> gpui::Div {
    column()
        .gap(px(4.))
        .px(px(14.))
        .py(px(10.))
        .rounded(px(14.))
        .bg(ctx.look.accent_bg.opacity(0.14))
        .child(markdown(key, text, ctx))
}

/// An answered ask's last word: what was said as a bubble (Queued with Send now while it waits), or Dismissed, dim.
fn said(shown: &Shown, summary: &Summary, ctx: &Ctx) -> AnyElement {
    match summary {
        Summary::Line(line) => div().mt(px(4.)).text_color(ctx.look.dim).child(line.clone()).into_any_element(),
        Summary::Said { text, pending } => {
            let mut b = bubble(&format!("ask/{}/said", shown.ask.id), text, ctx);
            if let Some(c) = pending {
                b = b.child(pending_row(shown, c, ctx));
            }
            div().mt(px(4.)).child(b).into_any_element()
        }
    }
}

/// Queued, and Send to model now.
fn pending_row(shown: &Shown, comment: &str, ctx: &Ctx) -> AnyElement {
    let (host, ask, c) = (shown.host.clone(), shown.ask.id.clone(), comment.to_owned());
    row_box()
        .gap(px(8.))
        .child(div().text_size(px(ctx.look.body * 0.82)).text_color(ctx.look.dim).child(say("inbox.comment_pending", &[])))
        .child(
            flat(format!("ask/{ask}/send/{c}"), say("inbox.send_comment_now", &[]), ctx)
                .disabled(!shown.alive)
                .on_click(ctx.on(move || Act::Ask(host.clone(), ask.clone(), AskAct::SendNow { comment: c.clone() }))),
        )
        .into_any_element()
}

fn flat(id: String, word: String, _ctx: &Ctx) -> gpui_component::button::Button {
    use gpui_component::button::ButtonVariants;
    button(id, word, None).ghost()
}

/// AskView, cut: its state, its body cut with Show more, the person's words, its form, a model's answer, its buttons,
/// Dismiss and Forward….
fn view(shown: &Shown, ctx: &Ctx, in_chat: bool) -> AnyElement {
    let look = &ctx.look;
    let live = shown.live();
    let mut view = column().gap(px(12.));
    let state = shown.state_line();
    if !in_chat || state.is_some() {
        view = view.child(
            row_box()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().truncate().when(in_chat, |el| el.invisible()).child(shown.from_line()))
                .when_some(state, |el, s| {
                    el.child(div().text_size(px(look.body * 0.82)).text_color(look.dim).child(s))
                }),
        );
    }
    view = view.child(body(shown, ctx));
    let comments = shown.comments();
    if !comments.is_empty() {
        let mut col = column().gap(px(8.));
        for (n, c) in comments.iter().enumerate() {
            col = col.child(comment(shown, n, c, ctx));
        }
        view = view.child(col);
    }
    let fields = shown.fields();
    if !fields.is_empty() {
        let mut group = column()
            .rounded(px(12.))
            .border_1()
            .border_color(look.rule)
            .bg(look.raised)
            .when(!live, |el| el.opacity(0.5));
        for (n, f) in fields.iter().enumerate() {
            group = group.child(
                div()
                    .when(n > 0, |el| el.border_t_1().border_color(look.rule))
                    .child(field_row(shown, f, ctx, live)),
            );
        }
        view = view.child(group);
    }
    let proposal = shown.proposal();
    if let Some(p) = &proposal {
        view = view.child(proposal_row(shown, p, ctx));
    }
    let suggested = match &proposal {
        Some(Proposal::Ready { button, .. }) => *button,
        _ => None,
    };
    let (pictures, buttons) = buttons_row(shown, ctx, suggested, live);
    view.children(pictures).child(buttons).into_any_element()
}

/// Its body, cut CUT px down with Show more under it (Show less once opened), faded out as it's cut.
fn body(shown: &Shown, ctx: &Ctx) -> AnyElement {
    let id = shown.ask.id.clone();
    let opened = FORMS.with_borrow(|f| f.opened(&id));
    let tall = TALL.with_borrow(|t| t.get(&id).copied()).unwrap_or(0.);
    let cut = tall > CUT + 1.;
    let fade = ctx.look.bg;
    let measured = id.clone();
    // (with pictures, cut it's its text and a taste of them; opened, the whole of it, its pictures where they are)
    let previewed = !shown.previews().is_empty();
    let tasting = previewed && !opened;
    let mut content = column().gap(px(6.));
    for (n, part) in shown.body_parts(!tasting).into_iter().enumerate() {
        content = match part {
            ask_card::Part::Text(text) => {
                let key = if n == 0 { format!("ask/{id}/body") } else { format!("ask/{id}/body/{n}") };
                content.child(markdown(&key, &text, ctx))
            }
            ask_card::Part::Picture(m) => content.child(super::ask_media::wide(shown, &m, ctx)),
        };
    }
    let inner = div()
        .relative()
        .when(shown.gone(), |el| el.opacity(0.55))
        .child(content)
        .child(
            canvas(
                move |bounds, window, _| {
                    let h = f32::from(bounds.size.height);
                    let was = TALL.with_borrow_mut(|t| t.insert(measured.clone(), h));
                    if was.is_none_or(|w| (w - h).abs() > 0.5) {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    let clip = div()
        .relative()
        .overflow_hidden()
        .when(!opened, |el| el.max_h(px(CUT)))
        .child(inner)
        .when(cut && !opened, |el| {
            el.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(FADE))
                    .bg(linear_gradient(180., linear_color_stop(fade.opacity(0.), 0.), linear_color_stop(fade, 1.))),
            )
        });
    let row = ctx.row;
    let key = id.clone();
    let more = div().flex_none().child(
        flat(format!("ask/{id}/more"), say(if opened { "inbox.show_less" } else { "git.show_more" }, &[]), ctx).on_click(
            ctx.on(move || {
                FORMS.with_borrow_mut(|f| {
                    let on = !f.opened(&key);
                    f.set_opened(&key, on);
                });
                Act::Toggle(String::new(), row)
            }),
        ),
    );
    let col = column().gap(px(6.)).child(clip);
    if tasting {
        return col.child(super::ask_media::previews(shown, more.into_any_element(), ctx)).into_any_element();
    }
    col.when(cut || opened || previewed, |el| el.child(more)).into_any_element()
}

fn comment(shown: &Shown, n: usize, c: &Comment, ctx: &Ctx) -> AnyElement {
    let key = format!("ask/{}/comment/{n}", shown.ask.id);
    match &c.by {
        None => {
            let mut b = bubble(&key, &c.text, ctx);
            if let Some(id) = &c.pending {
                b = b.child(pending_row(shown, id, ctx));
            }
            b.into_any_element()
        }
        Some(by) => column()
            .gap(px(4.))
            .child(div().font_weight(FontWeight::BOLD).child(by.clone()))
            .child(markdown(&key, &c.text, ctx))
            .into_any_element(),
    }
}

/// A field as a setting row: a check box before its title, a drop-down (its choice at the row's end, its list under it
/// once clicked), a box the row's width, or a number's box at its end.
fn field_row(shown: &Shown, f: &Field, ctx: &Ctx, live: bool) -> AnyElement {
    let look = &ctx.look;
    let id = shown.ask.id.clone();
    let typed = FORMS.with_borrow(|forms| forms.typed(&id, f));
    let row_id = SharedString::from(format!("ask/{id}/field/{}", f.name));
    let line = || row_box().gap(px(12.)).px(px(14.)).min_h(px(52.));
    let redraw = ctx.row;
    match &f.kind {
        FieldKind::Bool { .. } => {
            let on = typed == Typed::Bool(true);
            let (ask, name) = (id.clone(), f.name.clone());
            line()
                .id(row_id)
                .cursor_pointer()
                .child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(look.fg.opacity(0.5))
                        .when(on, |el| el.bg(look.accent_bg).border_color(look.accent_bg)),
                )
                .child(div().flex_1().child(f.title.clone()))
                .when(live, |el| {
                    el.on_click(ctx.on(move || {
                        FORMS.with_borrow_mut(|forms| forms.put(&ask, &name, Typed::Bool(!on)));
                        Act::Toggle(String::new(), redraw)
                    }))
                })
                .into_any_element()
        }
        FieldKind::Choice { choices, .. } => {
            let picked = match typed {
                Typed::Choice(i) => i,
                _ => 0,
            };
            let menu_key = format!("askmenu:{id}:{}", f.name);
            let open = ctx.is_open(&menu_key);
            let mut list = column()
                .min_w(px(220.))
                .p(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(look.rule)
                .bg(look.raised)
                .shadow_md();
            for (i, c) in choices.iter().enumerate() {
                let (ask, name, key) = (id.clone(), f.name.clone(), menu_key.clone());
                list = list.child(
                    div()
                        .id(SharedString::from(format!("ask/{id}/field/{}/{i}", f.name)))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(|el| el.bg(look.fg.opacity(0.08)))
                        .when(i == picked, |el| el.font_weight(FontWeight::BOLD))
                        .child(c.clone())
                        .on_click(ctx.on(move || {
                            FORMS.with_borrow_mut(|forms| forms.put(&ask, &name, Typed::Choice(i)));
                            Act::Toggle(key.clone(), redraw)
                        })),
                );
            }
            let key = menu_key.clone();
            line()
                .id(row_id)
                .cursor_pointer()
                .child(div().flex_none().child(f.title.clone()))
                .child(
                    row_box()
                        .flex_1()
                        .min_w_0()
                        .justify_end()
                        .gap(px(6.))
                        .child(div().min_w_0().truncate().child(choices.get(picked).cloned().unwrap_or_default()))
                        .child(icon("adwaita/pan-down-symbolic.svg").text_color(look.fg)),
                )
                .when(live, |el| el.on_click(ctx.on(move || Act::Toggle(key.clone(), redraw))))
                .when(open, |el| el.child(deferred(anchored().child(div().mt(px(48.)).child(list))).with_priority(2)))
                .into_any_element()
        }
        FieldKind::Text { .. } => {
            let Some(state) = input(&format!("{id}/{}", f.name)) else {
                return line().child(f.title.clone()).into_any_element();
            };
            column()
                .px(px(14.))
                .py(px(6.))
                .gap(px(2.))
                .child(div().text_size(px(look.body * 0.82)).text_color(look.dim).child(f.title.clone()))
                .child(Input::new(&state).appearance(false).disabled(!live))
                .into_any_element()
        }
        FieldKind::Number { .. } => {
            let valid = f.valid(&typed);
            let Some(state) = input(&format!("{id}/{}", f.name)) else {
                return line().child(f.title.clone()).into_any_element();
            };
            line()
                .child(div().flex_1().child(f.title.clone()))
                .child(
                    div()
                        .w(px(150.))
                        .when(!valid, |el| el.border_1().border_color(look.error).rounded(px(6.)))
                        .child(Input::new(&state).disabled(!live)),
                )
                .into_any_element()
        }
    }
}

/// A model's answer: answering, failed, or what it'd press, and Dismiss.
fn proposal_row(shown: &Shown, p: &Proposal, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let el = row_box().items_start().gap(px(10.)).px(px(12.)).py(px(8.)).rounded(px(10.)).bg(look.accent_bg.opacity(0.1));
    if let Proposal::Answering(line) = p {
        return el.items_center().child(spinner(look)).child(div().flex_1().child(line.clone())).into_any_element();
    }
    let text = match p {
        Proposal::Failed(line) => column().flex_1().child(line.clone()),
        Proposal::Ready { head, text, .. } => column()
            .flex_1()
            .gap(px(2.))
            .child(div().font_weight(FontWeight::BOLD).child(head.clone()))
            .when_some(text.clone(), |el, t| el.child(t)),
        Proposal::Answering(_) => column(),
    };
    let (host, ask) = (shown.host.clone(), shown.ask.id.clone());
    el.child(text)
        .child(
            flat(format!("ask/{ask}/unroute"), say("code_apart.dismiss", &[]), ctx)
                .on_click(ctx.on(move || Act::Ask(host.clone(), ask.clone(), AskAct::Unroute))),
        )
        .into_any_element()
}

/// An ask button's colour (schema/tokens accent.<colour>), and its text's.
fn colour(look: &super::Look, c: &str) -> (Hsla, Hsla) {
    let bg = look.palette.iter().find(|(n, _)| *n == c).map(|(_, h)| *h).unwrap_or(look.accent_bg);
    let fg = if c == "yellow" { gpui::black().opacity(0.8) } else { gpui::white() };
    (bg, fg)
}

/// Its buttons, then Dismiss (with Dismiss Without Telling under its arrow) and Forward….
/// (its picture buttons' grid, if it has any, over the rest: tasting, a plain twin with its number in each one's place)
fn buttons_row(shown: &Shown, ctx: &Ctx, suggested: Option<usize>, live: bool) -> (Option<AnyElement>, AnyElement) {
    let look = &ctx.look;
    let id = shown.ask.id.clone();
    let tasting = !shown.previews().is_empty() && !FORMS.with_borrow(|f| f.opened(&id));
    let numbers = shown.numbers();
    let mut wrap = row_box().flex_1().flex_wrap().gap(px(8.));
    let mut units = Vec::new();
    for (i, b) in shown.buttons().iter().enumerate() {
        let media = shown.button_media(b);
        // (one of its buttons, in its look: `wide`, a picture button's, as wide as its picture, its label bold)
        let make = |name: &str, badge: Option<usize>, wide: bool| -> AnyElement {
            let (host, ask) = (shown.host.clone(), id.clone());
            let press = ctx.on(move || Act::AskPress(host.clone(), ask.clone(), i));
            let label = || {
                row_box()
                    .gap(px(8.))
                    .when(wide, |el| el.w_full().justify_center().text_center().font_weight(FontWeight::BOLD))
                    .when_some(badge, |el, n| el.child(super::ask_media::number_badge(n, ctx)))
                    .child(div().when(!wide, |el| el.flex_none()).child(b.label.clone()))
            };
            let btn: AnyElement = if let ButtonLook::Colour(c) = b.look {
                // (in the accent palette's colour, as inboxview.css has them)
                let (bg, fg) = colour(look, c);
                div()
                    .id(SharedString::from(format!("ask/{id}/{name}/{i}")))
                    .px(px(12.))
                    .py(px(if wide { 8. } else { 5. }))
                    .rounded(px(6.))
                    .bg(bg)
                    .text_color(fg)
                    .font_weight(FontWeight::BOLD)
                    .when(live, |el| el.cursor_pointer().hover(|el| el.opacity(0.9)).on_click(press))
                    .when(!live, |el| el.opacity(0.5))
                    .child(label())
                    .into_any_element()
            } else if badge.is_some() || wide {
                use gpui_component::{Sizable, button::{Button, ButtonVariants}};
                let mut btn = Button::new(SharedString::from(format!("ask/{id}/{name}/{i}"))).small().child(label());
                if matches!(b.look, ButtonLook::Primary) {
                    btn = btn.primary();
                }
                btn.when(wide, |el| el.w_full().py(px(8.))).disabled(!live).on_click(press).into_any_element()
            } else {
                button(
                    format!("ask/{id}/{name}/{i}"),
                    b.label.clone(),
                    matches!(b.look, ButtonLook::Primary).then_some("suggested"),
                )
                .disabled(!live)
                .on_click(press)
                .into_any_element()
            };
            div()
                .when(suggested == Some(i), |el| el.rounded(px(8.)).border_2().border_color(look.link.opacity(0.8)))
                .child(btn)
                .into_any_element()
        };
        match media {
            Some(m) => {
                units.push(super::ask_media::picture_button(shown, &m, make("button", None, true), ctx));
                if tasting {
                    wrap = wrap.child(make("twin", numbers.get(&m.name).copied(), false));
                }
            }
            None => wrap = wrap.child(make("button", None, false)),
        }
    }
    let row = ctx.row;
    let dismiss_key = format!("askmenu:{id}:dismiss");
    let forward_key = format!("askmenu:{id}:forward");
    let (host, ask) = (shown.host.clone(), id.clone());
    let (host2, ask2) = (shown.host.clone(), id.clone());
    let (dk, dk2, fk) = (dismiss_key.clone(), dismiss_key.clone(), forward_key.clone());
    let dismiss = row_box()
        .flex_none()
        .child(
            flat(format!("ask/{id}/dismiss"), say("code_apart.dismiss", &[]), ctx)
                .tooltip(say("inbox.dismiss_tip", &[]))
                .disabled(!live)
                .on_click(ctx.on(move || Act::Ask(host.clone(), ask.clone(), AskAct::Dismiss { quiet: false }))),
        )
        .child(
            div()
                .id(SharedString::from(format!("ask/{id}/dismiss-more")))
                .px(px(4.))
                .py(px(6.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|el| el.bg(look.fg.opacity(0.08)))
                .child(icon("adwaita/pan-down-symbolic.svg").text_color(look.fg))
                .when(live, |el| el.on_click(ctx.on(move || Act::Toggle(dk.clone(), row)))),
        )
        .when(ctx.is_open(&dismiss_key), |el| {
            el.child(
                deferred(
                    anchored().child(
                        div()
                            .mt(px(34.))
                            .p(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(look.rule)
                            .bg(look.raised)
                            .shadow_md()
                            .child(
                                div()
                                    .id(SharedString::from(format!("ask/{id}/hush")))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(5.))
                                    .cursor_pointer()
                                    .hover(|el| el.bg(look.fg.opacity(0.08)))
                                    .child(say("inbox.dismiss_quietly", &[]))
                                    .on_click(ctx.on(move || {
                                        Act::AskThen(
                                            host2.clone(),
                                            ask2.clone(),
                                            AskAct::Dismiss { quiet: true },
                                            dk2.clone(),
                                        )
                                    })),
                            ),
                    ),
                )
                .with_priority(2),
            )
        });
    let forward = row_box()
        .id(SharedString::from(format!("ask/{id}/forward")))
        .flex_none()
        .gap(px(4.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .font_weight(FontWeight::BOLD)
        .hover(|el| el.bg(look.fg.opacity(0.08)))
        .when(!live, |el| el.opacity(0.5))
        .child(say("inbox.forward_menu", &[]))
        .child(icon("adwaita/pan-down-symbolic.svg").text_color(look.fg))
        .when(live, |el| el.on_click(ctx.on(move || Act::Toggle(fk.clone(), row))))
        .when(ctx.is_open(&forward_key), |el| {
            el.child(deferred(anchored().child(div().mt(px(34.)).child(forward_popover(shown, ctx, &forward_key)))).with_priority(2))
        });
    let pictures = (!units.is_empty() && !tasting).then(|| super::ask_media::grid(shown, units));
    let rest = row_box().items_start().gap(px(12.)).child(wrap).child(dismiss).child(forward).into_any_element();
    (pictures, rest)
}

/// Forward…'s popover: every Bot in the mesh, its host after it, narrowed as it's searched; a message; Forward.
fn forward_popover(shown: &Shown, ctx: &Ctx, key: &str) -> AnyElement {
    let look = &ctx.look;
    let id = shown.ask.id.clone();
    let search = input(&format!("{id}/:search"));
    let note = input(&format!("{id}/:note"));
    let query = SEARCHES.with_borrow(|s| s.get(&id).cloned()).unwrap_or_default();
    let bots = BOTS.with_borrow(Clone::clone);
    let picked = PICKED.with_borrow(|p| p.get(&id).copied());
    let row = ctx.row;
    let mut list = column().max_h(px(320.)).overflow_hidden();
    for (i, bot) in bots.iter().enumerate() {
        if !bot.matches(&query) {
            continue;
        }
        let ask = id.clone();
        list = list.child(
            row_box()
                .id(SharedString::from(format!("ask/{id}/bot/{i}")))
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(picked == Some(i), |el| el.bg(look.accent_bg.opacity(0.2)))
                .hover(|el| el.bg(look.fg.opacity(0.08)))
                .child(div().flex_1().child(bot.name.clone()))
                .child(div().text_size(px(look.body * 0.82)).text_color(look.dim).child(bot.host_name.clone()))
                .on_click(ctx.on(move || {
                    PICKED.with_borrow_mut(|p| p.insert(ask.clone(), i));
                    Act::Toggle(String::new(), row)
                })),
        );
    }
    let (host, ask, key) = (shown.host.clone(), id.clone(), key.to_owned());
    column()
        .w(px(320.))
        .gap(px(6.))
        .p(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(look.rule)
        .bg(look.raised)
        .shadow_lg()
        .when_some(search, |el, s| el.child(Input::new(&s)))
        .child(list)
        .when_some(note, |el, n| el.child(Input::new(&n)))
        .child(
            row_box().justify_end().child(
                button(format!("ask/{id}/forward/go"), say("browser.forward", &[]), Some("suggested"))
                    .disabled(picked.is_none())
                    .on_click(ctx.on(move || Act::Forward(host.clone(), ask.clone(), key.clone()))),
            ),
        )
        .into_any_element()
}

/// Before the rows are drawn: the Bots there are, and Forward…'s searches as typed (to narrow its list).
pub fn prepare_all(bots: Vec<ask_card::Bot>, cx: &App) {
    BOTS.replace(bots);
    let searches = INPUTS.with_borrow(|i| {
        i.iter()
            .filter_map(|(k, s)| Some((k.strip_suffix("/:search")?.to_owned(), s.read(cx).value().to_string())))
            .filter(|(_, q)| !q.is_empty())
            .collect()
    });
    SEARCHES.replace(searches);
}

/// The Bots as they were when the rows were drawn (what Forward…'s pick is an index into).
pub fn bots() -> Vec<ask_card::Bot> {
    BOTS.with_borrow(Clone::clone)
}

/// The reply bar, over the chat's box while what's written answers one of its asks (inboxview.ReplyBar): the reply
/// sign and the ask's subject, quiet; × and what's sent goes to the chat again. None while none is being replied to.
pub fn reply_bar(look: &super::Look, off: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> Option<AnyElement> {
    let to = replying()?;
    Some(
        row_box()
            .gap(px(6.))
            .pl(px(8.))
            .pr(px(4.))
            .child(icon("adwaita/mail-reply-sender-symbolic.svg").text_color(look.fg).opacity(0.55))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(look.body * 0.82))
                    .font_weight(FontWeight::MEDIUM)
                    .opacity(0.82)
                    .child(to.subject),
            )
            .child(
                div()
                    .id("reply-off")
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .opacity(0.55)
                    .cursor_pointer()
                    .hover(|el| el.bg(look.fg.opacity(0.1)))
                    .child(icon("adwaita/window-close-symbolic.svg").text_color(look.fg))
                    .on_click(off),
            )
            .into_any_element(),
    )
}
