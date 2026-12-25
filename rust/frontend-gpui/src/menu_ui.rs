//! ☰'s rows, the one way every window draws them (Baude's ☰, Record's: C-780, C-781): an item (its tick in the gutter,
//! its key at its end), the line between sections, a view's split row (its name opens it on this machine's host, its
//! caret lists the hosts), and the chat's subscription's usage row; and the panel they're in. What a window does with
//! them is its own (MenuHost).

use std::{cell::Cell, time::Instant};

use client_core::{
    copy::say,
    main_menu::{self, Action, UsageRow, UsageTarget},
};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowId, div, prelude::FluentBuilder, px,
};
use gpui_kit::press::{OpensOnPress as _, PicksOnRelease as _};

use crate::{
    prefs_kit::{self as kit, Look},
    resources::{ResCore, ResourcesHost},
};

/// A window with a ☰: where its rows keep what they show, and what its views and usage row open.
pub trait MenuHost: ResourcesHost {
    /// Which of its drop-downs is open (a split row's host list is "family-<view>").
    fn menu_drop(&mut self) -> &mut Option<String>;
    fn menu_drop_open(&self) -> Option<&str>;
    /// The usage row's subscription, what was read of it, and when.
    fn menu_usage(&mut self) -> &mut Option<(UsageTarget, UsageRow, Instant)>;
    fn menu_usage_now(&self) -> Option<&(UsageTarget, UsageRow, Instant)>;
    /// Whose usage the row shows (chat_usage_target, for the window's chat).
    fn usage_target(&self) -> Option<UsageTarget>;
    /// ☰ closed (a row was picked).
    fn menu_close(&mut self, cx: &mut Context<Self>);
    /// A view over the window opened from its split row, on host (None: this machine's).
    fn menu_open_view(&mut self, action: Action, host: Option<String>, window: &mut Window, cx: &mut Context<Self>);
    /// The usage row clicked: Settings → Subscriptions.
    fn menu_open_usage(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

thread_local! {
    /// Where the list a split row's caret opened was last drawn, in which window.
    static LIST: Cell<Option<(WindowId, Bounds<Pixels>)>> = const { Cell::new(None) };
}

/// Whether the pointer's over the host list open from one of ☰'s rows: it can reach past ☰'s own end, and a press there
/// isn't one outside ☰.
pub fn over_list<H: MenuHost>(this: &H, window: &Window) -> bool {
    this.menu_drop_open().is_some_and(|d| d.starts_with("family-"))
        && LIST.get().is_some_and(|(id, at)| id == window.window_handle().window_id() && at.contains(&window.mouse_position()))
}

/// The width ☰ opens at.
pub fn width() -> f32 {
    (main_menu::min_width() as f32 + 16.).max(260.)
}

/// A menu's panel (☰'s, at width(), and the window's other drop-down menus), for its rows: the theme's popover, as
/// wide as width (the window shuts it when it's clicked out of).
pub fn panel(id: &'static str, width: f32, cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
    use gpui_kit::ActiveTheme;
    let theme = cx.theme();
    kit::column()
        .id(id)
        .w(px(width))
        .p_1()
        .rounded_lg()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_md()
        .picks_on_release()
}

/// A key as ☰ shows it beside its item.
pub fn accel_said(accel: &str) -> String {
    let mac = cfg!(target_os = "macos");
    accel
        .replace("<Primary>", if mac { "⌘" } else { "Ctrl+" })
        .replace("<Control>", if mac { "⌃" } else { "Ctrl+" })
        .replace("<Shift>", if mac { "⇧" } else { "Shift+" })
        .replace("comma", ",")
        .replace("period", ".")
        .replace("Return", if mac { "↩" } else { "Enter" })
}

/// The line between two sections.
pub fn separator(look: Look) -> AnyElement {
    div().h(px(1.)).my(px(4.)).bg(look.border).into_any_element()
}

/// An item: its label, a tick in the gutter where it's a check item (checked: Some), its key at its end; a click
/// closes ☰ and does on_click. Dimmed and inert unless enabled.
#[allow(clippy::too_many_arguments)]
pub fn item_row<H: MenuHost>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    checked: Option<bool>,
    accel: Option<String>,
    enabled: bool,
    look: Look,
    cx: &mut Context<H>,
    on_click: impl Fn(&mut H, &mut Window, &mut Context<H>) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let counted = format!("MainMenu.menu/{label}");
    kit::row()
        .id(id.into())
        .w_full()
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .when(enabled, |r| r.cursor_pointer().hover(|s| s.bg(look.fg.opacity(0.08))))
        .when(!enabled, |r| r.opacity(0.5))
        // (a check item's tick in the gutter at its start, as GTK's menus had it)
        .child(div().w(px(16.)).when_some(checked, |d, on| {
            d.child(kit::icon("adwaita/object-select-symbolic.svg", 16.).text_color(look.fg).when(!on, |i| i.opacity(0.)))
        }))
        .child(div().flex_1().child(label))
        .children(accel.map(|a| kit::dim(a, look)))
        .when(enabled, |r| {
            r.on_click(cx.listener(move |this, _, window, cx| {
                // (☰'s items used counted: Settings → Telemetry's Most Used, P557-1)
                client_core::counters::add(client_core::wire::types::TelemetryCountKind::Menu, &counted, None);
                this.menu_close(cx);
                on_click(this, window, cx);
                cx.notify();
            }))
        })
        .into_any_element()
}

/// A view's split row: its name (opens it on this machine's host, or the window's), and a caret listing the hosts
/// (the one host list, as New session's and the Hosts filter's): a pick opens it there.
pub fn family_row<H: MenuHost>(this: &mut H, action: Action, look: Look, cx: &mut Context<H>) -> AnyElement {
    let id = format!("family-{}", action.name());
    let open = this.menu_drop_open() == Some(id.as_str());
    let open_id = id.clone();
    let name = div()
        .id(SharedString::from(format!("{id}-name")))
        .flex_1()
        .pl(px(32.))
        .pr(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(look.fg.opacity(0.08)))
        .child(action.label())
        .on_click(cx.listener(move |this, _, window, cx| {
            client_core::counters::add(
                client_core::wire::types::TelemetryCountKind::Menu,
                &format!("MainMenu.menu/{}", action.label()),
                None,
            );
            this.menu_close(cx);
            this.menu_open_view(action, None, window, cx);
            cx.notify();
        }));
    let caret = div()
        .id(SharedString::from(format!("{id}-caret")))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(look.fg.opacity(0.08)))
        .child(kit::icon("adwaita/pan-down-symbolic.svg", 14.).text_color(look.fg))
        .opens_on_press(open, cx.listener(move |this, _, window, cx| {
            let opening = this.menu_drop_open() != Some(open_id.as_str());
            *this.menu_drop() = opening.then(|| open_id.clone());
            if opening {
                this.res_list_opened(&say("subscriptions.search_hosts", &[]), window, cx);
            } else {
                this.res_list_closed(window, cx);
            }
            cx.notify();
        }));
    let list = open.then(|| {
        let items = this
            .res_network()
            .read(client_core::host_filter::hosts_here)
            .into_iter()
            .map(|h| crate::host_list::Item { faint: None, key: h.remote.clone(), name: h.name.clone(), icon: Some(kit::icon_path(h.icon())) })
            .collect();
        let on_pick: crate::resources::OnPick<H> = std::rc::Rc::new(move |this: &mut H, key: String, _, window: &mut Window, cx: &mut Context<H>| {
            this.menu_close(cx);
            *this.menu_drop() = None;
            this.menu_open_view(action, Some(key), window, cx);
        });
        let list = this.res_host_list(&id, items, &[], false, on_pick, cx);
        let at = gpui::canvas(|bounds, window, _| LIST.set(Some((window.window_handle().window_id(), bounds))), |_, _, _, _| {});
        let list = div().relative().child(crate::host_list::dropdown(&id, list, look, 236.)).child(at.absolute().inset_0());
        gpui::deferred(gpui_kit::anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(3)
    });
    kit::row().w_full().child(name).child(div().relative().child(caret).children(list)).into_any_element()
}

/// Whose usage ☰'s row shows: chat's subscription (its model's provider, the account it runs under, on its host),
/// else Claude's on this machine's host.
pub fn chat_usage_target(network: &client_core::network::Network, chat: Option<&client_core::state::HostItem>) -> Option<UsageTarget> {
    if let Some(item) = chat
        && let Some(found) = network.read(|app| {
            let s = app.hosts.remotes.get(&item.host)?.chats.iter().find(|c| c.id == item.id)?;
            let model = s.model.as_ref().and_then(Option::as_deref).unwrap_or_default();
            Some(UsageTarget {
                host: item.host.clone(),
                provider: match client_core::models::program(model) {
                    "codex" => "codex",
                    "antigravity" => "antigravity",
                    _ => "claude",
                }
                .into(),
                account: s.account.as_ref().and_then(Option::as_ref).map(|a| a.id.clone()),
            })
        })
    {
        return Some(found);
    }
    let host = network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))?;
    Some(UsageTarget { host, provider: "claude".into(), account: None })
}

/// ☰'s usage row: the subscription's name and its limits (read again once it's USAGE_S old); a click
/// opens Settings → Subscriptions. None where there's nothing to show.
pub fn usage_row<H: MenuHost>(this: &mut H, look: Look, cx: &mut Context<H>) -> Option<AnyElement> {
    let target = this.usage_target()?;
    let stale = this
        .menu_usage_now()
        .is_none_or(|(t, _, at)| *t != target || at.elapsed().as_secs() >= client_core::subscriptions::USAGE_S);
    if stale {
        let keep = this
            .menu_usage_now()
            .filter(|(t, ..)| *t == target)
            .map(|(_, r, _)| r.clone())
            .unwrap_or(UsageRow::Placeholder);
        let started = Instant::now();
        *this.menu_usage() = Some((target.clone(), keep, started));
        let t = target.clone();
        this.res_call_host::<_, client_core::wire::types::AccountsReply>(
            &target.host,
            client_core::subscriptions::list_msg(),
            cx,
            move |this, reply, cx| {
                // A different chat or a newer refresh may already own the row.
                if !matches!(this.menu_usage_now(), Some((current, _, at)) if *current == t && *at == started) {
                    return;
                }
                let row = main_menu::listed(&t, reply.as_ref().map_err(String::as_str));
                let read = if let UsageRow::Shown { read: Some(r), .. } = &row { Some(r.clone()) } else { None };
                *this.menu_usage() = Some((t.clone(), row, started));
                if let Some(read) = read {
                    let t2 = t.clone();
                    this.res_call_host::<_, client_core::wire::types::AccountsReply>(&t.host, read, cx, move |this, reply, _| {
                        if let Some((tt, UsageRow::Shown { lines, stale, .. }, at)) = this.menu_usage().as_mut()
                            && *tt == t2 && *at == started
                        {
                            *lines = main_menu::read(reply.as_ref().map_err(String::as_str));
                            *stale = false;
                        }
                    });
                }
            },
        );
    }
    let (name, lines, stale) = match this.menu_usage_now().map(|(_, r, _)| r.clone()) {
        Some(UsageRow::None) => return None,
        Some(UsageRow::Shown { name, lines, stale, .. }) => (name, lines, stale),
        _ => (
            say("subscriptions.checking", &[]),
            client_core::subscriptions::Lines::Bars { columns: 1, groups: vec![], notes: vec![] },
            true,
        ),
    };
    let row = kit::column()
        .id("main-usage")
        .w(px(main_menu::min_width() as f32))
        .gap(px(6.))
        .pl(px(32.))
        .pr(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(look.fg.opacity(0.08)))
        .when(!name.is_empty(), |c| c.child(kit::heading(name)))
        .child(
            div()
                .when(stale, |d| d.opacity(client_core::subscriptions::stale_opacity() as f32))
                // (four windows or more (Antigravity's): two by two, as Settings → Subscriptions has them, not four
                // rows (BaudeInternal#703); fewer, one under another)
                .child(crate::host_pages::limit_grid(&lines, true, look)),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.menu_close(cx);
            this.menu_open_usage(window, cx);
            cx.notify();
        }));
    Some(row.into_any_element())
}
