//! The floating voice card and its session picker. The main window keeps
//! ownership of capture and routing even when the picker has keyboard focus.
use super::{HostItem, Shell, SidebarGroup, fade_text, prefs_kit, view};
use client_core::{copy::say, desktop};
use frontend_gpui::{faces::bot_face, model_palette, sidebar_tree as tree};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{ActiveTheme, Root, input::{InputEvent, InputState}};
use std::{rc::Rc, sync::Arc};

pub(super) const WIDTH: f32 = 248.;
// Initial bounds allow room for captions when placing the panel near a screen edge.
pub(super) const HEIGHT: f32 = 116.;

/// The card and its picker stay above whatever application is in front. A panel on macOS and a topmost tool window on
/// Windows, neither activating Baude; on Linux a window of the window manager's (a pop-up there can't be moved or
/// typed in), asked to stay above by keep_on_top.
pub(super) const KIND: gpui::WindowKind =
    if cfg!(target_os = "linux") { gpui::WindowKind::Floating } else { gpui::WindowKind::PopUp };

/// What GPUI leaves out of a window meant to outlast its application's turn in front. `card`: the voice card itself,
/// which stays when Baude is hidden and leaves the keyboard with the application being used.
pub(super) fn keep_on_top(window: &Window, card: bool) {
    #[cfg(target_os = "macos")]
    {
        use objc2::{msg_send, runtime::{AnyObject, Bool}};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else { return };
        // SAFETY: GPUI's own view of this live window, an NSPanel (KIND), on the main thread.
        unsafe {
            let view = raw.ns_view.as_ptr().cast::<AnyObject>();
            let panel: *mut AnyObject = msg_send![view, window];
            if panel.is_null() { return; }
            // (a panel's default is to vanish as soon as another application is in front)
            let _: () = msg_send![panel, setHidesOnDeactivate: Bool::NO];
            if card {
                let _: () = msg_send![panel, setCanHide: Bool::NO];
                let _: () = msg_send![panel, setBecomesKeyOnlyIfNeeded: Bool::YES];
            }
            let _: () = msg_send![panel, orderFrontRegardless];
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = card;
        let _ = above_x11(window);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = (window, card);
}

/// Above other windows and on every workspace, on its own rather than Baude's (which would take it along when it's
/// minimized). Wayland lets no application ask for this.
#[cfg(target_os = "linux")]
fn above_x11(window: &Window) -> Option<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{connection::Connection, protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, PropMode}, wrapper::ConnectionExt as _};
    let id = match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(h) => h.window.get(),
        RawWindowHandle::Xlib(h) => h.window as u32,
        _ => return None,
    };
    let (conn, screen) = x11rb::connect(None).ok()?;
    let atom = |name: &str| Some(conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
    let state = atom("_NET_WM_STATE")?;
    let wanted = [atom("_NET_WM_STATE_ABOVE")?, atom("_NET_WM_STATE_STICKY")?, atom("_NET_WM_STATE_SKIP_TASKBAR")?];
    conn.delete_property(id, u32::from(AtomEnum::WM_TRANSIENT_FOR)).ok()?;
    // (the property is read as a window is mapped, the message heard once it is)
    conn.change_property32(PropMode::REPLACE, id, state, AtomEnum::ATOM, &wanted).ok()?;
    for want in wanted {
        let ask = ClientMessageEvent::new(32, id, state, [1, want, 0, 1, 0]);
        conn.send_event(false, conn.setup().roots[screen].root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ask).ok()?;
    }
    conn.flush().ok()
}

/// A message sent with the card's ↵ whose last words never came, said with the main window covered.
#[derive(Clone, Copy)]
pub(super) enum Status {
    /// It went with what was heard.
    Short,
    /// Nothing was heard, so there was nothing to send.
    NotSent,
}

#[derive(Clone)]
pub(super) struct Look {
    pub status: Option<Status>,
    pub name: String,
    pub face: String,
    pub picture: Option<Arc<gpui::RenderImage>>,
    pub paused: bool,
    pub can_send: bool,
    pub caption: String,
    pub radius: f32,
}

pub(super) trait Act: 'static {
    fn floating(&self) -> bool;
    fn pause(&self, cx: &mut App);
    fn choose(&self, window: &mut Window, cx: &mut App);
    fn end(&self, cx: &mut App);
    fn send(&self, cx: &mut App);
}

pub(super) fn card(look: Look, theme: &gpui_kit::Theme, acts: Option<Rc<dyn Act>>) -> gpui::Div {
    let ink = theme.popover_foreground;
    let button = |id: &'static str, tip: String, color: gpui::Hsla, hover: gpui::Hsla| {
        view::row().id(id).role(gpui::Role::Button).aria_label(tip.clone())
            .size(px(28.)).justify_center().rounded(px(7.))
            .cursor_pointer().bg(color).children(gpui_kit::scene::named(id))
            .hover(move |el| el.bg(hover))
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
    };
    let pause = button("voice-pause", if look.paused { say("voice.resume", &[]) } else { say("voice.pause", &[]) },
        theme.primary.opacity(0.1), theme.primary.opacity(0.2))
        .map(|el| if look.paused {
            el.child(prefs_kit::icon("adwaita/media-playback-start-symbolic.svg", 16.).text_color(theme.primary))
        } else {
            el.child(view::row().gap(px(4.)).children((0..2).map(|_| {
                div().w(px(3.)).h(px(13.)).rounded(px(1.)).bg(theme.primary)
            })))
        })
        .when_some(acts.clone(), |el, a| el.on_click(move |_, _, cx| a.pause(cx)));
    let tip = if look.status.is_some() { say("code_apart.dismiss", &[]) } else { say("voice.cancel", &[]) };
    let end = button("voice-cancel", tip, theme.danger.opacity(0.1), theme.danger.opacity(0.2))
        .child(prefs_kit::icon("adwaita/window-close-symbolic.svg", 16.).text_color(theme.danger))
        .when_some(acts.clone(), |el, a| el.on_click(move |_, _, cx| a.end(cx)));
    let controls = view::row().w_full().gap(px(6.))
        .map(|row| match look.status {
            Some(status) => row.child(end).child(div().flex_1().child(match status {
                Status::Short => say("voice.sent_short", &[]),
                Status::NotSent => say("voice.not_sent", &[]),
            })),
            None => row.child(pause).child(end),
        })
        .when(look.can_send && look.status.is_none(), |row| {
            let send = button("voice-send", say("voice.send_and_go_on", &[]), theme.primary, theme.primary_hover)
                .child(prefs_kit::icon("baude/baude-return-symbolic.svg", 16.).text_color(theme.primary_foreground))
                .when_some(acts.clone(), |el, a| el.on_click(move |ev, _, cx| {
                    // In the viewer, ↵ appears where the mic was. Ignore the second click of a double-click.
                    if ev.click_count() <= 1 { a.send(cx); }
                }));
            row.child(div().flex_1()).child(send)
        });
    let switch = |id: &'static str| {
        view::row().id(id).w_full().children(gpui_kit::scene::named(id)).when(look.status.is_none(), |row| {
            row.cursor_pointer().hover(|el| el.text_color(theme.primary))
                .when_some(acts.clone(), |el, a| el.on_click(move |_, window, cx| a.choose(window, cx)))
        })
    };
    let title = switch("voice-title")
        .gap(px(4.)).font_weight(gpui::FontWeight::SEMIBOLD)
        .child(div().min_w_0().flex_1().truncate().child(look.name.clone()))
        .when(look.status.is_none(), |row| row.child(
            prefs_kit::icon("adwaita/go-down-symbolic.svg", 12.).text_color(theme.muted_foreground)));
    let line = theme.font_size * 1.25;
    view::column().flex_none().font_family(theme.font_family.clone()).text_base().line_height(line)
        .w(px(WIDTH)).p(px(10.)).gap(px(7.))
        .rounded(px(look.radius)).bg(theme.popover).text_color(ink)
        .border_1().border_color(theme.border).shadow_md()
        .child(view::row().gap(px(10.))
            .child(div().flex_none().when(acts.as_ref().is_some_and(|a| a.floating()), |face| {
                face.cursor_move().on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.start_window_move())
            })
                .child(bot_face(&look.face, look.picture, 44.)))
            .child(view::column().flex_1().gap(px(4.)).child(title)
                .child(controls)))
        .when(!look.caption.is_empty(), |el| {
            el.child(switch("voice-caption")
                .child(caption_tail(look.caption, line * 2.)))
        })
}

/// Keep live captions separate from editable text and always show the newest lines.
pub(super) fn caption_tail(text: String, limit: gpui::Pixels) -> gpui::Div {
    div().w_full().max_h(limit).overflow_hidden().flex().flex_col().justify_end()
        .child(div().w_full().flex_none().child(text))
}

pub(super) fn picture(shell: &Shell, item: &HostItem, chat: &super::Session) -> Option<Arc<gpui::RenderImage>> {
    let stamp = chat.bot.as_ref()?.as_ref()?.picture.as_ref()?.as_ref()?;
    shell.bot_pictures.get(&(item.host.clone(), item.id.clone(), stamp.to_string())).cloned()
}

type Pick = Rc<dyn Fn(HostItem, &mut Window, &mut App)>;

struct Sessions {
    owner: gpui::WeakEntity<Shell>,
    epoch: u64,
    search: Entity<InputState>,
    pick: Pick,
}

pub(super) fn fit(mut panel: gpui::Bounds<gpui::Pixels>, screen: gpui::Bounds<gpui::Pixels>) -> gpui::Bounds<gpui::Pixels> {
    panel.origin.x = panel.left().min(screen.right() - panel.size.width).max(screen.left());
    panel.origin.y = panel.top().min(screen.bottom() - panel.size.height).max(screen.top());
    panel
}

#[test]
fn growing_near_the_bottom_stays_on_the_dragged_display() {
    use gpui::{Bounds, point, size};
    let screen = Bounds::new(point(px(-1440.), px(24.)), size(px(1440.), px(850.)));
    let mut panel = Bounds::new(point(px(-300.), px(805.)), size(px(WIDTH), px(69.)));
    assert_eq!(fit(panel, screen), panel);
    panel.size.height = px(106.);
    let grown = fit(panel, screen);
    assert_eq!(grown.bottom(), screen.bottom());
    assert_eq!(grown.left(), panel.left());
    assert_eq!(fit(grown, screen), grown);
}

pub(super) fn open_sessions(
    owner: gpui::WeakEntity<Shell>, epoch: u64, pick: Pick, window: &mut Window, cx: &mut App,
) {
    let mut bounds = window.bounds();
    bounds.size = gpui::size(px(324.), px(470.));
    let display = window.display(cx);
    if let Some(display) = &display {
        bounds = fit(bounds, display.visible_bounds());
    }
    cx.open_window(gpui::WindowOptions {
        kind: KIND,
        // (bounds are the display's own on macOS: without it they'd be the primary display's)
        display_id: display.map(|d| d.id()),
        titlebar: None,
        is_resizable: false,
        focus: !client_core::dock::kept_off(),
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        ..Default::default()
    }, move |window, cx| {
        keep_on_top(window, false);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("sidebar.search", &[])));
        let sessions = cx.new(|cx: &mut Context<Sessions>| {
            cx.subscribe(&search, |_, _, ev, cx| {
                if matches!(ev, InputEvent::Change) { cx.notify(); }
            }).detach();
            cx.observe_window_activation(window, |_, window, _| {
                if !window.is_window_active() { window.remove_window(); }
            }).detach();
            if let Some(shell) = owner.upgrade() {
                cx.observe(&shell, |_, _, cx| cx.notify()).detach();
                cx.observe_release(&shell, |_, _, cx| cx.notify()).detach();
            }
            Sessions { owner, epoch, search: search.clone(), pick }
        });
        window.on_next_frame(move |w, cx| search.update(cx, |input, cx| input.focus(w, cx)));
        cx.new(|cx| Root::new(sessions, window, cx))
    }).detach();
}

impl gpui::Render for Sessions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            window.remove_window();
            return div().into_any_element();
        };
        let shell = owner.read(cx);
        if !shell.voice.floating || !shell.voice.widget_active(self.epoch) {
            window.remove_window();
            return div().into_any_element();
        }
        view::column().size_full().bg(cx.theme().popover).p(px(6.))
            .capture_action(|_: &gpui_kit::input::Escape, window, cx| {
                cx.stop_propagation();
                window.remove_window();
            })
            .child(sessions(shell, &self.search, self.pick.clone(), cx))
            .into_any_element()
    }
}

pub(super) fn sessions(shell: &Shell, search: &Entity<InputState>, pick: Pick, cx: &App) -> AnyElement {
    let mut state = shell.view.clone();
    state.sidebar_query = search.read(cx).value().to_string();
    let mut groups = shell.network.read(|app| desktop::sidebar_groups(app, &state, None, &[]));
    desktop::hide_meta_chats(&mut groups, shell.meta.chat().as_ref(), shell.area.settings.meta_chats.as_deref().unwrap_or_default());
    let target = shell.voice.widget_target();
    session_list(shell, search, &groups, target, pick, cx)
}

fn session_list(
    shell: &Shell, search: &Entity<InputState>, groups: &[SidebarGroup],
    target: Option<&HostItem>, pick: Pick, cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let found = view::session_highlight(&search.read(cx).value(), cx);
    let mut list = view::column();
    let mut any = false;
    for group in groups.iter().filter(|g| g.key != "archived" && !g.rows.is_empty()) {
        if !group.bots {
            list = list.child(div().px(px(8.)).pt(px(8.)).pb(px(2.)).text_xs()
                .font_weight(gpui::FontWeight::BOLD).text_color(theme.muted_foreground).truncate()
                .child(group.title.clone()));
        }
        for (i, row) in group.rows.iter().enumerate() {
            any = true;
            let item = row.item();
            let title = desktop::chat_title(&row.chat);
            let bot = row.bot_row() || (group.bots && row.depth == 0);
            let height = if bot { tree::BOT_ROW } else { tree::ROW };
            let mut mark = view::row().flex_none().pl(px(if bot { tree::BOT_START } else { tree::start(row.depth) }));
            if bot || row.chat.bot.as_ref().is_some_and(Option::is_some) {
                mark = mark.child(bot_face(&title, picture(shell, &item, &row.chat), if bot { tree::AVATAR } else { tree::SUB_AVATAR }));
            }
            let label = view::row().w_full().when(bot, |el| el.font_weight(gpui::FontWeight::SEMIBOLD))
                .child(fade_text::fade_text_found(title, found.clone()));
            let entry = model_palette::palette_row(
                SharedString::from(format!("voice-session-{}-{}", item.host, item.id)),
                Some(mark.into_any_element()), label, Some(target == Some(&item)), theme.popover_foreground,
            ).h(px(height)).flex_none();
            let allowed = !row.dead && !row.asleep && !row.unsaved && shell.voice_destination(&item, &row.chat);
            let entry = if allowed {
                let pick = pick.clone();
                entry.cursor_pointer().hover(|el| el.bg(theme.foreground.opacity(0.08)))
                    .on_click(move |_, window, cx| pick(item.clone(), window, cx))
            } else { entry.opacity(0.5) };
            let tree = tree::Geometry::of(&group.rows, i, group.bots);
            list = list.child(tree::wrap(entry.into_any_element(), tree.segments(height, theme.foreground.opacity(0.35))));
        }
    }
    model_palette::search_list(search, "voice-session", list, (!any).then(|| say("find.no_matches", &[])), theme.muted_foreground, cx)
}

pub(super) fn scene_card(which: &str, shell: &Shell, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let radius = view::Metrics::of(&shell.package).composer;
    let anchor = div().absolute().top(px(56.)).right(px(18.));
    if which == "sessions" {
        let rows = [("Backstudy Optimisation", 0), ("Review session notes", 1), ("Audio transcription", 1), ("Transcription tests", 2)]
            .into_iter().map(|(name, depth)| desktop::SidebarRow {
                host: "studio".into(), chat: super::Session { id: name.into(), title: Some(Some(name.into())), ..Default::default() },
                depth, dot: desktop::Dot::Inactive, dead: false, asleep: false, unsaved: false,
            }).collect::<Vec<_>>();
        let target = rows[0].item();
        let group = SidebarGroup { key: "bots".into(), title: String::new(), tooltip: String::new(), rows, bots: true, current: false, start_in: None };
        return anchor.w(px(324.)).rounded_lg().bg(theme.popover).shadow_md().p(px(6.))
            .child(session_list(shell, &shell.model_search, &[group], Some(&target), Rc::new(|_, _, _| {}), cx)).into_any_element();
    }
    let look = Look {
        name: "Backstudy Optimisation".into(), face: "Backstudy Optimisation".into(), picture: None, radius,
        status: match which {
            "short" => Some(Status::Short),
            "failed" => Some(Status::NotSent),
            _ => None,
        },
        paused: which == "muted",
        can_send: which != "call",
        caption: match which {
            "dictating" => "Please mark the pause and keep the last sentence.".into(),
            "short" => "Keep the last sentence.".into(),
            _ => String::new(),
        },
    };
    anchor.child(card(look, theme, None)).into_any_element()
}
