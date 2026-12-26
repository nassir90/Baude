//! Settings' rows as Baude draws them (the General page), for Baude's window and Record's:
//! a switch, a drop-down and a spin row over settings.json (client_core::prefs' Flag, Pick, Scale), and the rows both
//! apps' General pages share (Code wrap, Code Font, Accent Colour, Theme, Show in Applications, Auto restart,
//! Notifications). What each row shows and writes is client-core's; the window applies what's picked.

use client_core::{
    app_list,
    copy::say,
    meta_settings,
    prefs::{self, Flag, GeneralSettings, Pick, Scale},
    state::Settings,
};
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, deferred, div, prelude::FluentBuilder, px,
};
use gpui_kit::anchored;
use gpui_kit::press::OpensOnPress as _;

use crate::{model_palette, prefs_kit::{self as kit, Look}};

/// The window whose Settings these rows are in: settings.json (as it is now, and a change written), the drop-down
/// open, the themes this machine's host keeps, its toasts, its restart, its name.
pub trait SettingsHost: Sized + 'static {
    fn settings_now(&self) -> Settings;
    fn save_settings(&mut self, change: impl FnOnce(&mut Settings));
    fn settings_drop(&mut self) -> &mut Option<String>;
    /// The themes this machine's host keeps (Settings → Theme's list), once it's said.
    fn settings_themes(&self) -> Option<&client_core::wire::types::ThemesReply>;
    fn settings_toast(&mut self, said: String, cx: &mut Context<Self>);
    /// The app started again as it is (Code Font's Restart).
    fn settings_restart(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Its name, as Code Font's note says it (Baude, Record).
    fn app_name(&self) -> &'static str;
    /// Where the theme picked isn't the one it started with and it takes one only as it starts: what Theme's row says
    /// (and Restart beside it). None: it applies a theme at once (Baude's).
    /// The models Meta's Model lists (client_core::meta_settings::models over the app's network).
    fn meta_offered(&self) -> Vec<client_core::meta_settings::MetaModel>;
    /// The model palette's search (typed into as it opens).
    fn model_search(&self) -> &gpui::Entity<gpui_kit::input::InputState>;
    /// What had the keys as a list with a search in it opened: given them back as that closes.
    fn settings_had(&mut self) -> &mut Option<gpui::FocusHandle>;
    /// The theme package the window draws with: its options' rows under Theme (None: no rows).
    fn theme_package(&self) -> Option<&baude_theme::Theme> {
        None
    }
    fn theme_next_start(&self) -> Option<String> {
        None
    }
}

pub fn switch_row<H: SettingsHost>(
    _host: &mut H,
    id: &'static str,
    title: String,
    on: bool,
    enabled: bool,
    subtitle: Option<String>,
    key: Flag,
    look: Look,
    cx: &mut Context<H>,
) -> AnyElement {
    let sw = kit::switch(SharedString::from(format!("sw-{id}")), on, look).tab_stop(enabled).when(enabled, |s| {
        s.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
            this.save_settings(|s| key.set(s, !on));
            cx.notify();
        }))
    });
    kit::greyed(
        kit::action_row(
            title,
            subtitle.map(Into::into),
            vec![],
            vec![sw.into_any_element()],
            look,
        ),
        !enabled,
    )
    .into_any_element()
}


/// A drop-down row: its title, the value picked; open, its options under it.
#[allow(clippy::too_many_arguments)]
pub fn drop_row<H: SettingsHost>(
    host: &mut H,
    id: &'static str,
    title: String,
    subtitle: Option<String>,
    options: Vec<(String, Option<AnyElement>, bool, Option<String>)>,
    key: Pick,
    extra: Vec<AnyElement>,
    enabled: bool,
    look: Look,
    cx: &mut Context<H>,
) -> AnyElement {
    drop_row_by(host, SharedString::new_static(id), title, subtitle, options, std::rc::Rc::new(move |s: &mut Settings, v| key.set(s, v)), extra, enabled, look, cx)
}

/// drop_row, its pick written by save (a theme's option's, into theme_options), its id made as it's drawn.
#[allow(clippy::too_many_arguments)]
pub fn drop_row_by<H: SettingsHost>(
    host: &mut H,
    id: SharedString,
    title: String,
    subtitle: Option<String>,
    options: Vec<(String, Option<AnyElement>, bool, Option<String>)>,
    save: std::rc::Rc<dyn Fn(&mut Settings, Option<String>)>,
    extra: Vec<AnyElement>,
    enabled: bool,
    look: Look,
    cx: &mut Context<H>,
) -> AnyElement {
    let picked = options
        .iter()
        .find(|o| o.2)
        .map(|o| o.0.clone())
        .unwrap_or_default();
    // (the closed face shows the picked one's prefix too: an accent's dot)
    let face_prefix = (id.as_ref() == "accent").then(|| {
        let i = options.iter().position(|o| o.2).unwrap_or(0);
        let name = if i == 0 {
            None
        } else {
            prefs::ACCENTS.get(i - 1).copied()
        };
        dot(accent_hsla(name).unwrap_or_else(|| crate::accent::system_primary(cx)))
    });
    let choice = options.len() > 1 && enabled;
    let open = host.settings_drop().as_deref() == Some(id.as_ref()) && choice;
    let face = kit::drop_face_arrow(
        SharedString::from(format!("drop-{id}")),
        picked,
        face_prefix,
        choice,
        look,
    )
    .relative()
    .children(gpui_kit::scene::named(format!("drop-{id}")))
    .opens_on_press(open, cx.listener({
        let id = id.clone();
        move |this, _, window, cx| {
            drop_pressed(this, &id, window, cx);
        }
    }));
    // (↑ and ↓ pick the one before or after, its list open or not, as Windows' and KDE's do)
    let (at, values) = (options.iter().position(|o| o.2).unwrap_or(0), options.iter().map(|o| o.3.clone()).collect::<Vec<_>>());
    let (step, themed) = (save.clone(), id == "theme");
    let face = face.when(choice, |face| {
        face.on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
            let key = ev.keystroke.key.as_str();
            if let Some(to) = kit::arrows(key, at, values.len()) {
                let (step, value) = (step.clone(), values[to].clone());
                this.save_settings(move |s| step(s, value));
                if themed {
                    crate::theme::preview(None, None, cx);
                }
            } else if !matches!(key, "up" | "down") {
                return;
            }
            cx.stop_propagation();
            cx.notify();
        }))
    });
    let list = open.then(|| {
        let rows: Vec<AnyElement> = options
            .into_iter()
            .enumerate()
            .map(|(i, (label, prefix, on, value))| {
                let (save, themes) = (save.clone(), id == "theme");
                let name = format!("opt-{id}-{label}");
                kit::option_row(
                    SharedString::from(format!("opt-{id}-{i}")),
                    label,
                    prefix,
                    on,
                    look,
                )
                .relative()
                .children(gpui_kit::scene::named(name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    *this.settings_drop() = None;
                    let value = value.clone();
                    let save = save.clone();
                    this.save_settings(move |s| save(s, value));
                    if themes {
                        // (one Meta shows for a look gone, the same one as before picked too)
                        crate::theme::preview(None, None, cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                kit::drop_list(SharedString::from(format!("list-{id}")), rows, look, 240.),
            ),
        )
        .with_priority(2)
    });
    let mut suffix = extra;
    suffix.push(
        div()
            .relative()
            .child(face)
            .children(list)
            .into_any_element(),
    );
    kit::greyed(
        kit::action_row(title, subtitle.map(Into::into), vec![], suffix, look),
        !enabled,
    )
    .into_any_element()
}


/// Both apps use the same keys, bounds, and increments. Read the value
/// back at click time so another window's last change is preserved.
pub fn size_rows<H: SettingsHost>(host: &H, look: Look, cx: &mut Context<H>) -> Vec<AnyElement> {
    let settings = host.settings_now();
    [
        ("text", "meta_settings.text_scale", Scale::Text),
        ("icon", "meta_settings.icon_scale", Scale::Icon),
        ("global", "meta_settings.global_scale", Scale::Zoom),
    ].into_iter().map(|(id, title, key)| {
        spin_row(id, say(title, &[]), settings.scale(key), key, look, cx)
    }).collect()
}

fn spin_row<H: SettingsHost>(
    id: &'static str,
    title: String,
    value: f64,
    key: Scale,
    look: Look,
    cx: &mut Context<H>,
) -> AnyElement {
    let (face, down, up) = kit::spin(id, value, look);
    let minus = kit::icon_button(down, "adwaita/list-remove-symbolic.svg", say("phone_settings.smaller", &[])).on_click(cx.listener(move |this, _, _, cx| {
        this.save_settings(|s| key.step(s, false));
        cx.notify();
    }));
    let plus = kit::icon_button(up, "adwaita/list-add-symbolic.svg", say("phone_settings.larger", &[])).on_click(cx.listener(move |this, _, _, cx| {
        this.save_settings(|s| key.step(s, true));
        cx.notify();
    }));
    kit::action_row(
        title,
        None,
        vec![],
        vec![
            face.into_any_element(),
            minus.into_any_element(),
            plus.into_any_element(),
        ],
        look,
    )
    .into_any_element()
}

/// A drop-down's face pressed: its list put away if it's open (false), else opened, any other's put away first.
pub fn drop_pressed<H: SettingsHost>(host: &mut H, id: &str, window: &mut gpui::Window, cx: &mut Context<H>) -> bool {
    let open = host.settings_drop().as_deref() != Some(id);
    drop_closed(host, window, cx);
    if open {
        *host.settings_had() = None;
        *host.settings_drop() = Some(id.to_owned());
        cx.notify();
    }
    open
}

/// The list open in Settings put away, the keys back to what had them if its search took them (false: none's open).
pub fn drop_closed<H: SettingsHost>(host: &mut H, window: &mut gpui::Window, cx: &mut Context<H>) -> bool {
    if host.settings_drop().take().is_none() {
        return false;
    }
    if let Some(had) = host.settings_had().take() {
        window.focus(&had, cx);
    }
    cx.notify();
    true
}

/// Settings → Meta (Baude's and Record's): Model (the model palette), Provider, Effort, Run
/// commands.
pub fn meta_group<H: SettingsHost>(host: &mut H, look: Look, cx: &mut Context<H>) -> AnyElement {
    let s = host.settings_now();
    let offered = host.meta_offered();
    let listed = meta_settings::listed(&s, &offered);
    let picked = meta_settings::entry(&meta_settings::model(&s), &offered).cloned();
    let name = meta_settings::model_name(&s, &offered);
    let mut rows = vec![];
    let face_icon = picked
        .as_ref()
        .and_then(|m| model_palette::icon(&m.value, &m.label, 16.))
        .map(|i| i.text_color(look.fg).into_any_element());
    let open = host.settings_drop().as_deref() == Some("meta-model");
    let face = kit::drop_face(
        "drop-meta-model",
        meta_settings::ellipsize(&name, 30),
        face_icon,
        look,
    )
    .opens_on_press(open, cx.listener(|this, _, window, cx| {
        if !drop_pressed(this, "meta-model", window, cx) {
            return;
        }
        *this.settings_had() = window.focused(cx);
        // (the header's palette: its search emptied and typed into at once)
        this.model_search().clone().update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }))
    .on_key_down({
        // (↑ and ↓ as another drop-down's: drop_row_by)
        let (at, values) = (listed.iter().position(|m| Some(&m.value) == picked.as_ref().map(|p| &p.value)), listed.iter().map(|m| m.value.clone()).collect::<Vec<_>>());
        cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
            let Some(to) = at.and_then(|at| kit::arrows(&ev.keystroke.key, at, values.len())) else { return };
            let value = values[to].clone();
            this.save_settings(|s| s.meta_model = Some(value));
            cx.stop_propagation();
            cx.notify();
        })
    });
    let list = open.then(|| {
        let entries: Vec<model_palette::Entry> = listed
            .iter()
            .map(|m| model_palette::Entry {
                value: m.value.clone(),
                label: m.label.clone(),
                slug: client_core::models::slug(&m.value).to_owned(),
                not_here: None,
            })
            .collect();
        let ink = model_palette::Ink { fg: look.fg, dim: look.dim };
        let pick: model_palette::Pick<H> = std::rc::Rc::new(|this: &mut H, value, window, cx| {
            drop_closed(this, window, cx);
            this.save_settings(|s| s.meta_model = Some(value));
            cx.notify();
        });
        let body = model_palette::palette(host.model_search(), "meta", &entries, picked.as_ref().map(|p| p.value.as_str()), ink, pick, cx).on_close({
            let host = cx.entity().downgrade();
            move |window, cx| {
                let _ = host.update(cx, |this, cx| drop_closed(this, window, cx));
            }
        });
        deferred(anchored().snap_to_window_with_margin(px(8.)).child(kit::drop_panel(vec![body.into_any_element()], look, 300.)))
            .with_priority(2)
    });
    rows.push(
        kit::action_row(
            say("common.model", &[]),
            None,
            vec![],
            vec![
                div()
                    .relative()
                    .child(face)
                    .children(list)
                    .into_any_element(),
            ],
            look,
        )
        .into_any_element(),
    );
    if let Some((hosts, pid)) = meta_settings::providers(&s, &offered) {
        let count: usize = hosts.iter().map(|(_, l)| l.len()).sum();
        let options: Vec<(String, Option<AnyElement>, bool, Option<String>)> = hosts
            .iter()
            .flat_map(|(host, list)| {
                list.iter().map(move |(id, name)| {
                    (meta_settings::provider_face(host, name), id.clone())
                })
            })
            .map(|(label, id)| {
                let to = meta_settings::provider_model(&s, &offered, &id);
                (label, None, id == pid, to)
            })
            .collect();
        let picker = drop_row(host,
            "meta-provider",
            say("meta_settings.provider", &[]),
            None,
            options,
            Pick::MetaModel,
            vec![],
            count > 1,
            look,
            cx,
        );
        // (its tip, as GTK's: which subscription Meta's model runs on)
        rows.push(
            div()
                .id("meta-provider-tip")
                .w_full()
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("meta_settings.provider_picker", &[])).build(window, cx))
                .child(picker)
                .into_any_element(),
        );
    }
    let efforts = meta_settings::efforts(&s, &offered);
    let effort = meta_settings::effort(&s, &offered);
    let mut options = vec![(
        say("meta_settings.effort_default", &[]),
        None,
        effort.is_none(),
        None,
    )];
    options.extend(efforts.iter().map(|l| {
        (
            meta_settings::effort_label(l),
            None,
            effort.as_deref() == Some(l),
            Some((*l).to_owned()),
        )
    }));
    rows.push(drop_row(host,
        "meta-effort",
        say("meta_settings.effort", &[]),
        meta_settings::effort_note(&s, &offered),
        options,
        Pick::MetaEffort,
        vec![],
        !efforts.is_empty(),
        look,
        cx,
    ));
    let takes = meta_settings::takes_commands(&s);
    rows.push(switch_row(host,
        "meta-commands",
        say("meta_settings.run_commands", &[]),
        takes && meta_settings::commands_on(&s),
        takes,
        meta_settings::commands_note(&s, &offered),
        Flag::MetaCommands,
        look,
        cx,
    ));
    kit::group(
        Some(say("meta_settings.title", &[]).into()),
        None,
        rows,
        look,
    )
    .into_any_element()
}

/// The rows both apps' General pages share, in Baude's order: Code wrap, Code Font (its restart where it's changed),
/// Accent Colour, Theme, Show in Applications (whether every app opens, and Repair), Auto restart on update, Restart
/// on binary change (rebuild: where the app follows its build), Notifications.
pub fn shared_rows<H: SettingsHost>(host: &mut H, rebuild: bool, look: Look, cx: &mut Context<H>) -> Vec<AnyElement> {
    let s = host.settings_now();
    let mut rows = vec![switch_row(
        host,
        "wrap",
        say("code_view.wrap", &[]),
        s.flag(Flag::CodeWrap),
        true,
        None,
        Flag::CodeWrap,
        look,
        cx,
    )];
    // Code Font
    let running = running_code_font();
    let font = s.code_font();
    let fonts = prefs::code_fonts(&font, &running);
    let note = prefs::code_font_note(&font, &running, host.app_name());
    let restart = note.is_some().then(|| {
        kit::text_button("font-restart", say("shared_settings.restart", &[]))
            .on_click(cx.listener(|this, _, window, cx| this.settings_restart(window, cx)))
            .into_any_element()
    });
    rows.push(
        drop_row(host, 
            "font",
            say("shared_settings.code_font", &[]),
            note,
            fonts
                .iter()
                .map(|f| (f.clone(), None, *f == font, Some(f.clone())))
                .collect(),
            Pick::CodeFont,
            restart.into_iter().collect(),
            true,
            look,
            cx,
        ),
    );
    // Accent Colour
    let picked = s.accent().map(str::to_owned);
    let system = crate::accent::system_primary(cx);
    let mut accents = vec![(
        say("shared_settings.system", &[]),
        Some(dot(system)),
        picked.is_none(),
        None,
    )];
    for name in prefs::ACCENTS {
        let colour = accent_hsla(Some(name)).unwrap_or(system);
        accents.push((
            prefs::accent_label(name),
            Some(dot(colour)),
            picked.as_deref() == Some(name),
            Some(name.to_owned()),
        ));
    }
    rows.push(drop_row(host, 
        "accent",
        say("shared_settings.accent_colour", &[]),
        None,
        accents,
        Pick::Accent,
        vec![],
        true,
        look,
        cx,
    ));
    // Theme
    let names = prefs::theme_names(host.settings_themes(), s.theme());
    let theme = s.theme().unwrap_or_default().to_owned();
    // (a window that takes a theme only as it starts: said, with Restart, as Code Font's (Record's))
    let theme_note = host.theme_next_start();
    let theme_restart = theme_note.is_some().then(|| {
        kit::text_button("theme-restart", say("shared_settings.restart", &[]))
            .on_click(cx.listener(|this, _, window, cx| this.settings_restart(window, cx)))
            .into_any_element()
    });
    rows.push(
        drop_row(host, 
            "theme",
            say("shared_settings.theme", &[]),
            theme_note,
            names
                .iter()
                .map(|n| {
                    (
                        prefs::theme_label(n),
                        None,
                        *n == theme,
                        (!n.is_empty()).then(|| n.clone()),
                    )
                })
                .collect(),
            Pick::Theme,
            theme_restart.into_iter().collect(),
            true,
            look,
            cx,
        ),
    );
    // (the theme's options (its manifest's: XP's Sidebar), each a drop-down of its choices right under Theme; what's
    // picked kept per theme in settings.json's theme_options, drawn at once in every window)
    let offered: Vec<(String, String, Vec<(String, String)>, String)> = host
        .theme_package()
        .map(|theme| {
            theme
                .options()
                .into_iter()
                .map(|o| {
                    let choices = o.choices.iter().map(|c| (c.id.clone(), c.title.clone().unwrap_or_else(|| c.id.clone()))).collect();
                    (o.id.clone(), o.title.clone().unwrap_or_else(|| o.id.clone()), choices, o.choice(None).id.clone())
                })
                .collect()
        })
        .unwrap_or_default();
    let theme_name = host.theme_package().map(|t| t.name.clone()).unwrap_or_default();
    let picked = host.settings_now().theme_options.and_then(|mut all| all.remove(&theme_name)).unwrap_or_default();
    for (option, title, choices, default) in offered {
        let now = picked.get(&option).filter(|p| choices.iter().any(|(id, _)| id == *p)).cloned().unwrap_or(default);
        let options = choices.into_iter().map(|(id, label)| (label, None, id == now, Some(id))).collect();
        let (theme, key) = (theme_name.clone(), option.clone());
        let save: std::rc::Rc<dyn Fn(&mut Settings, Option<String>)> = std::rc::Rc::new(move |s: &mut Settings, value| {
            if let Some(value) = value {
                s.theme_options.get_or_insert_with(Default::default).entry(theme.clone()).or_default().insert(key.clone(), value);
            }
        });
        rows.push(drop_row_by(host, SharedString::from(format!("theme-option-{option}")), title, None, options, save, vec![], true, look, cx));
    }
    // Show in Applications: on, whether every app in it opens (read as it's drawn), and Repair when one won't (C-773)
    let health = suite_health();
    let installed = health.is_some();
    let launcher = kit::switch("sw-launcher", installed, look).cursor_pointer().on_click(cx.listener(
        move |this, _, _, cx| {
            let said = launcher_toggled(!installed, this.settings_now().accent());
            this.settings_toast(said, cx);
        },
    ));
    let mut suffix = vec![];
    if health.as_ref().is_some_and(|h| !h.all_ok()) {
        suffix.push(
            kit::text_button("launcher-repair", say("install.repair", &[]))
                .on_click(cx.listener(|this, _, _, cx| {
                    let said = match app_list::repair(this.settings_now().accent()) {
                        Ok(h) if h.all_ok() => say("install.repaired", &[]),
                        Ok(h) => h.summary(),
                        Err(e) => format!("{}: {e}", say("install.repair", &[])),
                    };
                    this.settings_toast(said, cx);
                    cx.notify();
                }))
                .into_any_element(),
        );
    }
    suffix.push(launcher.into_any_element());
    let subtitle = health.map(|h| {
        let color = if h.all_ok() { look.dim } else { look.warning };
        div().text_size(px(13.)).text_color(color).child(h.summary()).into_any_element()
    });
    rows.push(
        kit::action_row_el(say("window.show_in", &[("where", app_list::place().into())]), subtitle, vec![], suffix, look)
            .into_any_element(),
    );
    let (sub, can) = prefs::auto_restart_row();
    rows.push(switch_row(host, 
        "auto",
        say("updates.auto_restart", &[]),
        can && s.auto_update(),
        can,
        Some(sub),
        Flag::AutoUpdate,
        look,
        cx,
    ));
    if rebuild {
        // (as GTK's: the app opens again, as it was, when its program's rebuilt (a checkout's own build))
        rows.push(switch_row(host, 
            "rebuild",
            say("updates.restart_on_rebuild", &[]),
            s.restart_on_rebuild == Some(true),
            true,
            None,
            Flag::RestartOnRebuild,
            look,
            cx,
        ));
    }
    rows.push(switch_row(host, 
        "notify",
        say("shared_settings.notifications", &[]),
        s.notify(),
        true,
        None,
        Flag::Notify,
        look,
        cx,
    ));
    rows
}

/// The code font the app started with (Code Font's: a change is the next start's).
pub fn running_code_font() -> String {
    static RUNNING: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RUNNING
        .get_or_init(|| {
            Settings::load_default().map(|s| s.code_font()).unwrap_or_else(|_| prefs::DEFAULT_CODE_FONT.to_owned())
        })
        .clone()
}

/// Show in Applications toggled: all four in the list (in accent), or out of it; what the toast says.
pub fn launcher_toggled(on: bool, accent: Option<&str>) -> String {
    if on {
        match app_list::install_all(accent) {
            Ok(paths) => say("install.launcher_added", &[("place", app_list::place().to_string().into()), ("path", paths.first().map(|p| p.display().to_string()).unwrap_or_default().into())]),
            Err(e) => say("install.launcher_failed", &[("why", e.to_string().into())]),
        }
    } else {
        match app_list::uninstall_all() {
            Ok(gone) if !gone.is_empty() => say("install.launcher_removed", &[("place", app_list::place().to_string().into())]),
            Ok(_) => say("install.launcher_not_installed", &[]),
            Err(e) => say("install.launcher_failed", &[("why", e.to_string().into())]),
        }
    }
}

/// A 12 px round dot of a colour (an accent's entry).
pub fn dot(colour: Hsla) -> AnyElement {
    div()
        .size(px(12.))
        .rounded_full()
        .bg(colour)
        .into_any_element()
}

/// An accent's colour as GPUI draws it.
pub fn accent_hsla(name: Option<&str>) -> Option<Hsla> {
    let [r, g, b] = prefs::accent_rgb(name?)?;
    Some(gpui::Rgba { r, g, b, a: 1. }.into())
}

thread_local! {
    /// The suite scenes' health (suite:ok, suite:broken): Show in Applications shown on, as that says.
    pub static SUITE_SCENE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Show in Applications' apps as they stand, if it's on (a suite scene's, in one).
pub fn suite_health() -> Option<app_list::SuiteHealth> {
    let Some(ok) = SUITE_SCENE.get() else {
        return app_list::installed().then(app_list::health);
    };
    let apps = ["Baude", "Record", "Emission", "Multiplex"]
        .into_iter()
        .map(|name| {
            let fine = ok || name != "Record";
            app_list::AppHealth {
                name,
                launcher_present: true,
                command_present: true,
                target: None,
                target_exists: fine,
                ok: fine,
            }
        })
        .collect();
    Some(app_list::SuiteHealth { apps })
}
