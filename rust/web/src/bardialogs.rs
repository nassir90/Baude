//! The left bar's own dialogs: Open folder (a path on a host, its folders listed as it's typed), Promote and Bot
//! Settings (a name and a picture), and a chat's Access (who may manage it). What they say and send is client-core's
//! folder_browser, bot_settings and access_rules.

use client_core::{
    access_rules as ar, bot_settings,
    copy::say,
    desktop,
    folder_browser::{self as fb, Chooser, Did, Key},
    state::HostItem,
    wire::types::{AccessReply, AccessSetReply, BotSetReply, Dir, ListDir},
};
use leptos::{ev::KeyboardEvent, html, prelude::*, task::spawn_local};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::{
    bar::{Opened, bar},
    overlay::Dialog,
    widgets::{Avatar, Icon, IconButton},
};

/// The one open, if one is.
#[component]
pub fn BarDialogs() -> impl IntoView {
    let bar = bar();
    move || {
        bar.opened.get().map(|opened| match opened {
            Opened::Folder(host, name) => view! { <OpenFolder host=host name=name/> }.into_any(),
            Opened::Bot(item) => view! { <BotSettings item=item/> }.into_any(),
            Opened::Access(item, title) => view! { <ChatAccess item=item title=title/> }.into_any(),
        })
    }
}

/// The folder dialog's key for a key pressed (client-core's Key says which do what).
fn folder_key(e: &KeyboardEvent) -> Option<Key> {
    let held = (e.alt_key(), e.ctrl_key(), e.meta_key(), e.shift_key());
    const PLAIN: (bool, bool, bool, bool) = (false, false, false, false);
    const ALT: (bool, bool, bool, bool) = (true, false, false, false);
    const CMD: (bool, bool, bool, bool) = (false, false, true, false);
    const CMD_SHIFT: (bool, bool, bool, bool) = (false, false, true, true);
    Some(match (e.code().as_str(), held) {
        ("Tab", PLAIN) => Key::Complete,
        ("ArrowUp", PLAIN) => Key::Up,
        ("ArrowDown", PLAIN) => Key::Down,
        ("Enter" | "NumpadEnter", PLAIN) => Key::Enter,
        ("ArrowUp", ALT | CMD) => Key::Above,
        ("ArrowDown", ALT | CMD) => Key::Into,
        ("Home", ALT) | ("KeyH", CMD_SHIFT) => Key::Home,
        ("KeyH", (false, true, false, false)) | ("Period", ALT | CMD_SHIFT) => Key::Hidden,
        _ => return None,
    })
}

#[component]
fn OpenFolder(host: String, name: String) -> impl IntoView {
    let bar = bar();
    let opened = bar.opened;
    let close = move || opened.set(None);
    let home = bar
        .shell
        .network
        .read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone())
        .unwrap_or_else(|| "/".into());
    let path = RwSignal::new(Chooser::first(&bar.folder_on(&host).unwrap_or_else(|| home.clone())));
    let chooser = RwSignal::new(Chooser::new(home));
    let field = NodeRef::<html::Input>::new();
    let asked = StoredValue::new(0u32);
    let list = {
        let (network, host) = (bar.shell.network.clone(), host.clone());
        move || {
            let (dir, part) = chooser.with_untracked(|c| fb::listing_for(&path.get_untracked(), &c.home));
            asked.update_value(|n| *n += 1);
            let (mine, client) = (asked.get_value(), network.client(&host));
            spawn_local(async move {
                let ask = ListDir { path: Some(dir.clone()), ..Default::default() };
                let got = match client {
                    Some(client) => client.call::<_, Dir>(&ask).await.ok(),
                    None => None,
                };
                // (an answer to an older listing dropped)
                if asked.try_get_value() != Some(mine) {
                    return;
                }
                let entries = got.map(|listed| -> Vec<(String, bool)> {
                    listed.entries.iter().flatten().filter_map(|e| Some((e.name.clone()?, e.dir.unwrap_or(false)))).collect()
                });
                chooser.update(|c| c.listed(dir, part, entries.as_deref()));
            });
        }
    };
    list();
    // (typing goes on in the path's field, at its end)
    let go = {
        let list = list.clone();
        move |to: String| {
            path.set(to.clone());
            if let Some(f) = field.get_untracked() {
                f.set_value(&to);
                let _ = f.focus();
                let end = to.encode_utf16().count() as u32;
                let _ = f.set_selection_range(end, end);
                f.set_scroll_left(f.scroll_width());
            }
            list();
        }
    };
    let open = {
        let (bar, host) = (bar.clone(), host.clone());
        move || {
            let folder = chooser.with_untracked(|c| fb::opened(&path.get_untracked(), &c.home));
            close();
            bar.open_folder(host.clone(), folder);
        }
    };
    let on_key = {
        let (go, list, open) = (go.clone(), list.clone(), open.clone());
        move |e: KeyboardEvent| {
            let Some(key) = folder_key(&e).filter(|_| !e.is_composing()) else { return };
            e.prevent_default();
            match chooser.try_update(|c| c.key(&path.get_untracked(), key)).unwrap_or(Did::Stay) {
                Did::Stay => {}
                Did::Go(to) => go(to),
                Did::List => list(),
                Did::Open => open(),
            }
        }
    };
    let rows = NodeRef::<html::Ul>::new();
    Effect::new(move |_| {
        let Some(at) = chooser.with(|c| c.picked) else { return };
        if let Some(row) = rows.get().and_then(|r| r.children().item(at as u32)) {
            let to = web_sys::ScrollIntoViewOptions::new();
            to.set_block(web_sys::ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&to);
        }
    });
    Effect::new(move |_| if let Some(f) = field.get() {
        let end = f.value().encode_utf16().count() as u32;
        let _ = f.set_selection_range(end, end);
    });
    let heading = say("sidebar.open_folder_on", &[("host", name.into())]);
    view! {
        <Dialog heading=heading.clone() on_close=close class="open-folder">
            <form on:submit=move |e| { e.prevent_default(); open() }>
                <input type="text" class="dialog-field" autofocus autocapitalize="off" autocomplete="off" spellcheck="false"
                    role="combobox" aria-expanded="true" aria-controls="folder-rows" aria-label=heading
                    aria-activedescendant=move || chooser.with(|c| c.picked.map(|p| format!("folder-row-{p}")))
                    node_ref=field value=path.get_untracked()
                    on:input={let list = list.clone(); move |e| { path.set(event_target_value(&e)); list() }}
                    on:keydown=on_key/>
                <ul class="folder-rows" id="folder-rows" role="listbox" aria-label=say("feedback.open_folder", &[]) node_ref=rows>
                    {move || {
                        let (dir, names, picked) = chooser.with(|c| (c.dir.clone(), c.rows.clone(), c.picked));
                        names.into_iter().enumerate().map(|(n, name)| {
                            let (to, go) = (fb::into(&dir, &name), go.clone());
                            view! {
                                <li role="option" id=format!("folder-row-{n}") class:picked=picked == Some(n)
                                    aria-selected=(picked == Some(n)).to_string() on:click=move |_| go(to.clone())>{name}</li>
                            }
                        }).collect_view()
                    }}
                </ul>
                <div class="dialog-actions">
                    <button type="button" class="pill" on:click=move |_| close()>{say("common.cancel", &[])}</button>
                    <button type="submit" class="pill suggested-action">{say("common.open", &[])}</button>
                </div>
            </form>
        </Dialog>
    }
}

/// What the browser says went wrong.
fn why(e: JsValue) -> String {
    js_sys::Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string()).unwrap_or_default()
}

/// A picture file chosen, as the PNG a Bot keeps (fitted in bot_settings::PICTURE), drawn by the browser: its bytes
/// in base64.
async fn fitted(file: web_sys::File) -> Result<String, JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let image: web_sys::ImageBitmap = JsFuture::from(window.create_image_bitmap_with_blob(&file)?).await?.dyn_into()?;
    let (wide, tall, most) = (image.width() as f64, image.height() as f64, bot_settings::PICTURE as f64);
    let scale = (most / wide).min(most / tall).min(1.0);
    let (w, h) = ((wide * scale).round().max(1.0), (tall * scale).round().max(1.0));
    let canvas: web_sys::HtmlCanvasElement = window.document().ok_or(JsValue::NULL)?.create_element("canvas")?.dyn_into()?;
    canvas.set_width(w as u32);
    canvas.set_height(h as u32);
    let on: web_sys::CanvasRenderingContext2d = canvas.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
    on.set_image_smoothing_enabled(true);
    on.draw_image_with_image_bitmap_and_dw_and_dh(&image, 0.0, 0.0, w, h)?;
    let url = canvas.to_data_url_with_type("image/png")?;
    Ok(url.split_once(',').map(|(_, png)| png.to_owned()).unwrap_or_default())
}

#[component]
fn BotSettings(item: HostItem) -> impl IntoView {
    let bar = bar();
    let opened = bar.opened;
    let close = move || opened.set(None);
    let listed = bar.shell.network.read(|app| app.session(&item).cloned());
    let bot = listed.as_ref().and_then(|s| s.bot.clone().flatten());
    let title = listed.as_ref().map(desktop::chat_title).unwrap_or_default();
    let name = RwSignal::new(bot_settings::first_name(bot.as_ref(), &title));
    // (its picture's stamp, when it has one)
    let kept = bot.as_ref().and_then(|b| b.picture.clone().flatten()).map(|stamp| (item.host.clone(), item.id.clone(), stamp.to_string()));
    let has = kept.is_some();
    // (bot_msg's: None as it is, empty taken off, else a new one)
    let picked = RwSignal::new(None::<Vec<u8>>);
    let shown = Signal::derive(move || picked.with(|p| p.as_ref().map_or(has, |p| !p.is_empty())));
    let picker = NodeRef::<html::Input>::new();
    let over = bar.over;
    let choose = move |_| {
        let Some(input) = picker.get_untracked() else { return };
        let file = input.files().and_then(|f| f.get(0));
        input.set_value("");
        let Some(file) = file else { return };
        spawn_local(async move {
            use base64::Engine;
            match fitted(file).await {
                Ok(png) => drop(picked.try_set(base64::engine::general_purpose::STANDARD.decode(png).ok())),
                Err(e) => over.say(say("bot_settings.unreadable", &[("why", why(e).into())])),
            }
        });
    };
    let (heading, body, save_label) = bot_settings::words(bot.is_some());
    let save = {
        let bar = bar.clone();
        move |e: web_sys::SubmitEvent| {
            e.prevent_default();
            let typed = bot_settings::name_of(&name.get_untracked());
            if typed.is_empty() {
                return;
            }
            let ask = picked.with_untracked(|p| bot_settings::bot_msg(&item.id, &typed, p.as_deref()));
            close();
            let client = bar.shell.network.client(&item.host);
            spawn_local(async move {
                let Some(client) = client else {
                    return over.say(bot_settings::failed(&say("host_status.no_answer", &[])));
                };
                if let Err(why) = client.call::<_, BotSetReply>(&ask).await {
                    over.say(bot_settings::failed(&why.to_string()));
                }
            });
        }
    };
    let face = move || {
        use base64::Engine;
        let new = picked.with(|p| p.as_ref().map(|p| base64::engine::general_purpose::STANDARD.encode(p)));
        let called = move || {
            let typed = bot_settings::name_of(&name.get());
            if typed.is_empty() { say("sidebar.bot", &[]) } else { typed }
        };
        match (new, kept.clone()) {
            (Some(png), _) if !png.is_empty() => {
                view! { <span class="avatar bot-face"><img src=format!("data:image/png;base64,{png}") alt=""/></span> }.into_any()
            }
            (None, Some(kept)) => view! { <Avatar name=called() size=64 bot=kept/> }.into_any(),
            _ => view! { <Avatar name=called() size=64/> }.into_any(),
        }
    };
    view! {
        <Dialog heading=heading on_close=close class="bot-settings">
            {body.map(|b| view! { <p>{b}</p> })}
            <form on:submit=save>
                {face}
                <div class="picture-actions">
                    <input type="file" accept="image/*" hidden node_ref=picker on:change=choose/>
                    <button type="button" class="pill" on:click=move |_| if let Some(p) = picker.get_untracked() { p.click() }>
                        {say("bot_settings.choose_picture", &[])}
                    </button>
                    <Show when=move || shown.get()>
                        <button type="button" class="pill" on:click=move |_| picked.set(has.then(Vec::new))>{say("bot_settings.remove_picture", &[])}</button>
                    </Show>
                </div>
                <input type="text" class="dialog-field" autofocus aria-label=say("common.name", &[]) placeholder=say("common.name", &[])
                    prop:value=name on:input=move |e| name.set(event_target_value(&e))/>
                <div class="dialog-actions">
                    <button type="button" class="pill" on:click=move |_| close()>{say("common.cancel", &[])}</button>
                    <button type="submit" class="pill suggested-action" disabled=move || bot_settings::name_of(&name.get()).is_empty()>{save_label}</button>
                </div>
            </form>
        </Dialog>
    }
}

#[component]
fn ChatAccess(item: HostItem, title: String) -> impl IntoView {
    let bar = bar();
    let (opened, over) = (bar.opened, bar.over);
    let close = move || opened.set(None);
    let state = RwSignal::new(None::<ar::State>);
    // (a reading or a change answered after a newer one was sent isn't what's so now)
    let turn = StoredValue::new(0u32);
    let took = move |mine: u32, answer: Result<ar::State, String>| {
        if turn.try_get_value() != Some(mine) {
            return;
        }
        match answer {
            Ok(now) => state.set(Some(now)),
            Err(why) => over.say(ar::failed(&why)),
        }
    };
    let client = {
        let (network, host) = (bar.shell.network.clone(), item.host.clone());
        move || network.client(&host)
    };
    let next = move || turn.try_update_value(|t| { *t += 1; *t }).unwrap_or_default();
    {
        let (client, id, mine) = (client(), item.id.clone(), next());
        spawn_local(async move {
            let answer = match client {
                Some(c) => c.call::<_, AccessReply>(&ar::chat_msg(&id)).await.map(|r| ar::state_from_access(&r)).map_err(|e| e.to_string()),
                None => Err(say("host_status.no_answer", &[])),
            };
            took(mine, answer);
        });
    }
    let id = item.id.clone();
    let change = Callback::new(move |(rule, keys): (String, Vec<String>)| {
        let (client, mine) = (client(), next());
        let ask = ar::chat_set_msg(&id, &rule, ar::rule_of(&keys));
        spawn_local(async move {
            let answer = match client {
                Some(c) => c.call::<_, AccessSetReply>(&ask).await.map(|r| ar::state_from_set(&r)).map_err(|e| e.to_string()),
                None => Err(say("host_status.no_answer", &[])),
            };
            took(mine, answer);
        });
    });
    view! {
        <Dialog heading=say("access.chat_access", &[]) on_close=close class="chat-access">
            <p>{title}</p>
            <h3>{ar::named("manage")}</h3>
            {ar::rules_of("manage").into_iter().map(|rule| {
                let (of, called) = (rule.clone(), ar::side(&rule));
                let keys = Signal::derive(move || state.with(|s| s.as_ref().map(|s| s.keys(&of, true)).unwrap_or_default()));
                view! { <AccessField rule=rule called=called place=String::from("chat") keys=keys chat=true state=state change=change/> }
            }).collect_view()}
            <div class="dialog-actions">
                <button type="button" class="pill" on:click=move |_| close()>{say("common.close", &[])}</button>
            </div>
        </Dialog>
    }
}

fn who_icon(key: &str) -> Option<&'static str> {
    match key {
        ar::EVERYBODY => Some("system-users-symbolic"),
        ar::SAME => Some("network-server-symbolic"),
        _ => None,
    }
}

/// A rule's field, as an email's To: who's let in as pills, each with its ×, and typing lists who may be added (↑ ↓
/// through them, Return or Tab adds the one lit, Escape closes the list, Backspace in an empty box takes the last pill
/// off). Not typed in, it's one line: the pills that fit, then "<n> more".
#[component]
pub(crate) fn AccessField(
    rule: String,
    /// What the field is, for a screen reader.
    called: String,
    /// Which of several places with this rule it's in (a host's key).
    place: String,
    /// Its pills now.
    #[prop(into)]
    keys: Signal<Vec<String>>,
    /// A chat's own rule: Same as Host is offered.
    chat: bool,
    state: RwSignal<Option<ar::State>>,
    change: Callback<(String, Vec<String>)>,
) -> impl IntoView {
    let side = ar::side(&rule);
    let list_id = format!("offered-{place}-{rule}").replace(char::is_whitespace, "-");
    let typed = RwSignal::new(String::new());
    let (open, moved) = (RwSignal::new(false), RwSignal::new(None::<usize>));
    let input = NodeRef::<html::Input>::new();
    let keys = Memo::new(move |_| keys.get());
    let field = NodeRef::<html::Div>::new();
    let (typing, fits) = (RwSignal::new(false), folding(field, keys));
    let hidden = move || if typing.get() { 0 } else { fits.get().map_or(0, |n| keys.with(Vec::len).saturating_sub(n)) };
    let editable = move || state.with(|s| s.as_ref().is_some_and(|s| s.editable));
    let members = move || state.with(|s| s.as_ref().map(|s| s.members.clone()).unwrap_or_default());
    let offered = Memo::new(move |_| keys.with(|k| ar::offered(k, &members(), chat, &typed.get())));
    // (the first lit once something's typed, none before)
    let lit = Memo::new(move |_| moved.get().filter(|i| *i < offered.with(Vec::len)).or((!typed.with(String::is_empty)).then_some(0)));
    let set = StoredValue::new(move |keys: Vec<String>| change.run((rule.clone(), keys)));
    let send = move |keys: Vec<String>| set.with_value(|set| set(keys));
    let shut = move || {
        typed.set(String::new());
        moved.set(None);
        open.set(false);
    };
    let take = move |key: &str| {
        send(keys.with_untracked(|k| ar::add(k, key)));
        shut();
    };
    let on_key = move |e: KeyboardEvent| {
        let n = offered.with_untracked(Vec::len);
        match e.key().as_str() {
            "ArrowDown" if n > 0 => {
                open.set(true);
                moved.set(Some(lit.get_untracked().map_or(0, |i| (i + 1).min(n - 1))));
            }
            "ArrowUp" => moved.update(|m| *m = m.and_then(|i| i.checked_sub(1))),
            "Enter" | "Tab" if !e.shift_key() => {
                let key = lit.get_untracked().filter(|_| open.get_untracked()).and_then(|i| offered.with_untracked(|o| o.get(i).map(|o| o.0.clone())));
                match key {
                    Some(key) => take(&key),
                    // (none lit: Tab moves on, as it does)
                    None if e.key() == "Tab" => return,
                    None => {}
                }
            }
            // (the list's own Escape: the dialog stays)
            "Escape" if open.get_untracked() => {
                shut();
                e.stop_propagation();
            }
            "Backspace" if typed.with_untracked(String::is_empty) => {
                if let Some(last) = keys.with_untracked(|k| k.last().cloned()) {
                    send(keys.with_untracked(|k| ar::remove(k, &last)));
                }
            }
            _ => return,
        }
        e.prevent_default();
    };
    let pills = move || {
        let members = members();
        let shown = keys.with(Vec::len) - hidden();
        keys.get().into_iter().enumerate().map(|(n, key)| {
            let name = ar::pill_name(&key, &members);
            let icon = who_icon(&key);
            let remove = {
                let key = key.clone();
                move || send(keys.with_untracked(|k| ar::remove(k, &key)))
            };
            view! {
                <span class="access-pill" class:access-all=icon.is_some() class:folded={n >= shown}>
                    {match icon {
                        Some(icon) => view! { <Icon name=icon/> }.into_any(),
                        None => view! { <Avatar name=name.clone() size=18/> }.into_any(),
                    }}
                    <span class="row-title">{name.clone()}</span>
                    {editable().then(|| view! { <IconButton icon="window-close-symbolic" tip=format!("{} {name}", say("common.remove", &[])) on_click=remove/> })}
                </span>
            }
        }).collect_view()
    };
    let controls = list_id.clone();
    view! {
        <div class="access-line">
            {(!side.is_empty()).then(|| view! { <span class="dim-label access-side">{side}</span> })}
            <div class="access-field" node_ref=field class:folding=move || !typing.get() class:locked=move || state.with(Option::is_some) && !editable()
                on:click=move |_| if let Some(i) = input.get_untracked() { let _ = i.focus(); open.set(true) }>
                {pills}
                {move || Some(hidden()).filter(|n| *n > 0).map(|n| view! { <span class="access-pill access-more">{ar::n_more(n)}</span> })}
                <input type="text" role="combobox" autocomplete="off" aria-label=called.clone() node_ref=input aria-controls=controls
                    aria-expanded=move || open.get().to_string() disabled=move || !editable()
                    placeholder=move || (state.with(Option::is_some) && keys.with(Vec::is_empty)).then(|| say("access.nobody", &[])).unwrap_or_default()
                    prop:value=typed
                    on:input=move |e| { typed.set(event_target_value(&e)); moved.set(None); open.set(true) }
                    on:focus=move |_| typing.set(true)
                    on:blur=move |_| { shut(); typing.set(false) }
                    on:keydown=on_key/>
            </div>
        </div>
        // (pressed without the field losing the keys)
        <ul class="access-offers" id=list_id role="listbox" aria-label=called hidden=move || !open.get() on:mousedown=|e| e.prevent_default()>
            {move || offered.get().into_iter().enumerate().map(|(n, (key, name))| {
                let icon = who_icon(&key);
                view! {
                    <li role="option" class:picked=move || lit.get() == Some(n) aria-selected=move || (lit.get() == Some(n)).to_string()
                        on:click=move |_| take(&key)>
                        {match icon {
                            Some(icon) => view! { <Icon name=icon/> }.into_any(),
                            None => view! { <Avatar name=name.clone() size=24/> }.into_any(),
                        }}
                        <span class="row-title">{name}</span>
                    </li>
                }
            }).collect_view()}
            {move || (offered.with(Vec::is_empty) && members().is_empty()).then(|| view! { <li class="dim-label" role="presentation">{say("access.no_members", &[])}</li> })}
        </ul>
    }
}

/// How many of an Access field's pills fit its line with "<n> more" after them, None all: measured with all of them
/// drawn, before the page is next painted, as they change and as the window's width does.
fn folding(field: NodeRef<html::Div>, keys: Memo<Vec<String>>) -> RwSignal<Option<usize>> {
    /// The room "<n> more" and the gaps round it take.
    const MORE: f64 = 84.0;
    let fits = RwSignal::new(None);
    let measure = move || {
        if fits.try_set(None).is_some() {
            return;
        }
        request_animation_frame(move || {
            let Some(field) = field.try_get_untracked().flatten() else { return };
            let Ok(found) = field.query_selector_all(".access-pill:not(.access-more)") else { return };
            let pills: Vec<web_sys::DomRect> =
                (0..found.length()).filter_map(|i| Some(found.item(i)?.dyn_into::<web_sys::Element>().ok()?.get_bounding_client_rect())).collect();
            let Some(first) = pills.first() else { return };
            let line: Vec<_> = pills.iter().take_while(|p| (p.top() - first.top()).abs() < 2.0).collect();
            if line.len() < pills.len() {
                let end = field.get_bounding_client_rect().right() - MORE;
                fits.try_set(Some(line.iter().take_while(|p| p.right() <= end).count().max(1)));
            }
        });
    };
    Effect::new(move |_| {
        keys.track();
        field.track();
        measure();
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| measure());
    on_cleanup(move || resized.remove());
    fits
}
