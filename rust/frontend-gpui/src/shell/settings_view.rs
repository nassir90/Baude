//! Settings (☰ → Settings…, Ctrl+, / ⌘,) in GPUI, as baudewindow.SettingsDialog draws it: 820 wide, the page
//! switcher across its header; General's Meta group, general rows, sizes and Send Feedback; the other pages in
//! host_pages. What each row shows and writes is client-core's; the accent and theme picked are applied here.

use std::time::Duration;

use client_core::{
    app_list,
    copy::say,
    meta_settings,
    prefs::{self, Flag, GeneralSettings, Pick, Scale},
};
use gpui::{
    AnyElement, ClickEvent, Context, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
    prelude::FluentBuilder, px,
};
use gpui_kit::ActiveTheme;

use super::{
    Shell,
    area::{Overlay, Page},
    prefs_kit::{self as kit, Look},
};

impl Shell {
    pub(super) fn open_settings(
        &mut self,
        page: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.area.overlays.first(), Some(Overlay::Settings)) {
            self.area.overlays.clear();
            cx.notify();
            return;
        }
        self.area.overlays.clear();
        self.area.overlays.push(Overlay::Settings);
        self.area.page = Page::of(page.unwrap_or_default());
        self.page_shown(window, cx);
        self.tick_area(cx);
        // (Settings → Theme's list: the themes this machine's host keeps)
        if let Some(here) = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        }) {
            self.call_host::<_, client_core::wire::types::ThemesReply>(
                &here,
                client_core::host_ask::themes_msg(),
                cx,
                |this, reply, _| this.area.themes = reply.ok(),
            );
        }
        cx.notify();
    }

    /// A page shown: what it asks of its hosts, asked (again).
    pub(super) fn page_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.area.page {
            Page::General => {}
            Page::Subscriptions => self.subs_shown(cx),
            Page::Dependencies => self.deps_shown(window, cx),
            Page::Telemetry => self.telemetry_shown(cx),
            Page::Access => self.access_shown(window, cx),
        }
    }

    /// settings.json changed (here or in another app): the accent (cross-faded over 200 ms) and theme taken.
    pub(super) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        // (the chat's zoom changed, here, in another window or by the Global Scale: its items measured again)
        {
            use client_core::prefs::GeneralSettings;
            let zoom = self.area.settings.zoom();
            if self.applied_zoom != Some(zoom) {
                self.applied_zoom = Some(zoom);
                self.list.remeasure();
            }
        }
        let grouping = client_core::state::SidebarGrouping::from_setting(&self.area.settings);
        // (a group made, or a chat moved into one: the Groups filter lists it now, not at the next refresh)
        let made = desktop_made(&self.area.settings);
        if self.applied_made_groups.as_ref() != Some(&made) {
            self.applied_made_groups = Some(made);
            self.refresh(cx);
        }
        if self.view.sidebar_grouping != grouping {
            self.view.sidebar_grouping = grouping;
            self.refresh(cx);
        }
        let accent = self.area.settings.accent().map(str::to_owned);
        if accent != self.applied_accent {
            let from = cx.theme().primary;
            let to = accent_hsla(accent.as_deref()).unwrap_or(self.theme_primary.unwrap_or(from));
            self.theme_primary.get_or_insert(from);
            self.applied_accent = accent.clone();
            self.fade_accent(from, to, cx);
            let svg = app_list::baude_logo(accent.as_deref());
            client_core::dock::set_icon(&svg);
            std::thread::spawn(move || app_list::redraw_logos(accent.as_deref()));
        }
        let theme = self.area.settings.theme().map(str::to_owned);
        if theme != self.applied_theme {
            self.applied_theme = theme;
            // (an installed theme is a folder holding its package, or the folder unpacked: BaudeInternal#1043)
            let path = client_core::themes::picked_in(&self.area.settings);
            match super::load_theme(path.as_deref()) {
                Ok(package) => {
                    self.pending_theme = Some(package);
                    self.pending_scene = Some(path);
                }
                Err(error) => self.failure = Some(error.to_string()),
            }
            cx.notify();
        }
    }

    /// The accent drawn from what it was to what it is over 200 ms (AccentFade).
    fn fade_accent(&mut self, from: Hsla, to: Hsla, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            for i in 1..=12 {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let t = i as f32 / 12.;
                let mix = Hsla {
                    h: from.h + (to.h - from.h) * t,
                    s: from.s + (to.s - from.s) * t,
                    l: from.l + (to.l - from.l) * t,
                    a: from.a + (to.a - from.a) * t,
                };
                if weak
                    .update(cx, |_, cx| {
                        gpui_kit::Theme::global_mut(cx).primary = mix;
                        gpui_kit::Theme::global_mut(cx).ring = mix;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn settings_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = Look::of(cx);
        let mut tabs = kit::row().gap(px(2.));
        for page in Page::ALL {
            tabs = tabs.child(
                kit::switcher_button(
                    SharedString::from(format!("page-{page:?}")),
                    kit::icon_path(page.icon()),
                    page.title(),
                    page == self.area.page,
                    look,
                )
                .cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.area.page = page;
                    this.area.drop = None;
                    this.page_shown(window, cx);
                    cx.notify();
                })),
            );
        }
        let close =
            kit::round_button("settings-close", "✕").on_click(cx.listener(|this, _, _, cx| {
                this.area.overlays.clear();
                cx.notify();
            }));
        let header = kit::header(
            vec![],
            tabs.into_any_element(),
            vec![close.into_any_element()],
        );
        let body = match self.area.page {
            Page::General => self.general_page(look, window, cx),
            Page::Subscriptions => self.subs_page(look, window, cx),
            Page::Dependencies => self.deps_page(look, window, cx),
            Page::Telemetry => self.telemetry_page(look, cx),
            Page::Access => self.access_page(look, window, cx),
        };
        let page = kit::column()
            .id("settings-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.area.settings_scroll)
            .px(px(32.))
            .py(px(24.))
            .gap(px(24.))
            .children(body);
        // (as tall as the window lets it, as libadwaita's dialog is over a window this size)
        let height = f32::from(window.viewport_size().height) - 48.;
        kit::dialog(
            "settings",
            820.,
            Some(height.max(300.)),
            header,
            page.into_any_element(),
            look,
        )
        .into_any_element()
    }

    /// A switch row for a settings.json flag.
    fn switch_row(
        &mut self,
        id: &'static str,
        title: String,
        on: bool,
        enabled: bool,
        subtitle: Option<String>,
        key: Flag,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sw = kit::switch(SharedString::from(format!("sw-{id}")), on, look).when(enabled, |s| {
            s.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                this.save_setting(|s| key.set(s, !on));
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
    fn drop_row(
        &mut self,
        id: &'static str,
        title: String,
        subtitle: Option<String>,
        options: Vec<(String, Option<AnyElement>, bool, Option<String>)>,
        key: Pick,
        extra: Vec<AnyElement>,
        enabled: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picked = options
            .iter()
            .find(|o| o.2)
            .map(|o| o.0.clone())
            .unwrap_or_default();
        // (the closed face shows the picked one's prefix too: an accent's dot)
        let face_prefix = (id == "accent").then(|| {
            let i = options.iter().position(|o| o.2).unwrap_or(0);
            let name = if i == 0 {
                None
            } else {
                prefs::ACCENTS.get(i - 1).copied()
            };
            dot(accent_hsla(name).unwrap_or(self.theme_primary.unwrap_or(look.accent)))
        });
        let choice = options.len() > 1 && enabled;
        let open = self.area.drop.as_deref() == Some(id) && choice;
        let face = kit::drop_face_arrow(
            SharedString::from(format!("drop-{id}")),
            picked,
            face_prefix,
            choice,
            look,
        )
        .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
            this.area.drop = if this.area.drop.as_deref() == Some(id) {
                None
            } else {
                Some(id.to_owned())
            };
            cx.notify();
        }));
        let list = open.then(|| {
            let rows: Vec<AnyElement> = options
                .into_iter()
                .enumerate()
                .map(|(i, (label, prefix, on, value))| {
                    kit::option_row(
                        SharedString::from(format!("opt-{id}-{i}")),
                        label,
                        prefix,
                        on,
                        look,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.area.drop = None;
                        let value = value.clone();
                        this.save_setting(|s| key.set(s, value));
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect();
            deferred(
                anchored().snap_to_window_with_margin(px(8.)).child(
                    div()
                        .id(SharedString::from(format!("list-{id}")))
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .child(kit::drop_list(rows, look, 240.)),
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

    fn spin_row(
        &mut self,
        id: &'static str,
        title: String,
        value: f64,
        key: Scale,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (face, down, up) = kit::spin(id, value, look);
        let minus = kit::round_button(down, "−").on_click(cx.listener(move |this, _, _, cx| {
            this.save_setting(|s| key.set(s, prefs::step_scale(key, value, false)));
            cx.notify();
        }));
        let plus = kit::round_button(up, "+").on_click(cx.listener(move |this, _, _, cx| {
            this.save_setting(|s| key.set(s, prefs::step_scale(key, value, true)));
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

    fn general_page(
        &mut self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = self.area.settings.clone();
        let mut out = vec![self.meta_group(look, window, cx)];
        let mut rows = vec![
            self.switch_row(
                "full",
                say("meta_settings.full_width", &[]),
                s.flag(Flag::FullWidth),
                true,
                None,
                Flag::FullWidth,
                look,
                cx,
            ),
            self.switch_row(
                "wrap",
                say("code_view.wrap", &[]),
                s.flag(Flag::CodeWrap),
                true,
                None,
                Flag::CodeWrap,
                look,
                cx,
            ),
        ];
        // Code Font
        let running = super::dialogs_running_font();
        let font = s.code_font();
        let fonts = prefs::code_fonts(&font, &running);
        let note = prefs::code_font_note(&font, &running, "Baude");
        let restart = note.is_some().then(|| {
            kit::text_button("font-restart", say("shared_settings.restart", &[]))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.area.overlays.clear();
                    this.restart_app(window, cx);
                }))
                .into_any_element()
        });
        rows.push(
            self.drop_row(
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
        let system = self.theme_primary.unwrap_or(look.accent);
        let mut accents = vec![(
            "System".to_owned(),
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
        rows.push(self.drop_row(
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
        let names = prefs::theme_names(self.area.themes.as_ref(), s.theme());
        let theme = s.theme().unwrap_or_default().to_owned();
        rows.push(
            self.drop_row(
                "theme",
                say("shared_settings.theme", &[]),
                None,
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
                vec![],
                true,
                look,
                cx,
            ),
        );
        // Show in Applications: on, whether every app in it opens (read as it's drawn), and Repair when one won't (C-773)
        let health = suite_health();
        let installed = health.is_some();
        let launcher = kit::switch("sw-launcher", installed, look).cursor_pointer().on_click(cx.listener(
            move |this, _, _, cx| {
                let said = this.launcher_toggled(!installed);
                this.toast(said, cx);
            },
        ));
        let mut suffix = vec![];
        if health.as_ref().is_some_and(|h| !h.all_ok()) {
            suffix.push(
                kit::text_button("launcher-repair", say("install.repair", &[]))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let said = match app_list::repair(this.area.settings.accent()) {
                            Ok(h) if h.all_ok() => say("install.repaired", &[]),
                            Ok(h) => h.summary(),
                            Err(e) => format!("{}: {e}", say("install.repair", &[])),
                        };
                        this.toast(said, cx);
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
        rows.push(self.switch_row(
            "auto",
            say("updates.auto_restart", &[]),
            can && s.auto_update(),
            can,
            Some(sub),
            Flag::AutoUpdate,
            look,
            cx,
        ));
        // (as GTK's: the app opens again, as it was, when its program's rebuilt (a checkout's own build))
        rows.push(self.switch_row(
            "rebuild",
            say("updates.restart_on_rebuild", &[]),
            s.restart_on_rebuild == Some(true),
            true,
            None,
            Flag::RestartOnRebuild,
            look,
            cx,
        ));
        rows.push(self.switch_row(
            "notify",
            say("shared_settings.notifications", &[]),
            s.notify(),
            true,
            None,
            Flag::Notify,
            look,
            cx,
        ));
        // (the build that runs, where it's from; then how updates stand and Check for Updates, an update found opening
        // its confirmation (BaudeInternal#701))
        let (title, subtitle) = prefs::version_row_for(client_core::app_update::App::Gpui);
        rows.push(
            kit::action_row(title, Some(subtitle.into()), vec![], vec![], look).into_any_element(),
        );
        let found = super::app_update::found();
        let status = if super::app_update::checking() {
            say("update_bar.checking", &[])
        } else {
            client_core::app_update::status_summary(client_core::app_update::App::Gpui, &found)
        };
        let action = match found.ready().cloned() {
            Some(ready) if !super::app_update::checking() => kit::suggested("settings-update", say("update_bar.update_to", &[("version", ready.name.as_str().into())]))
                .on_click(cx.listener(move |this, _, _, cx| this.ask_update(ready.clone(), cx)))
                .into_any_element(),
            _ => gpui_kit::Disableable::disabled(kit::text_button("settings-check-updates", say("update_bar.check", &[])), super::app_update::checking())
                .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx)))
                .into_any_element(),
        };
        // (ready: said once, the version under it, its button Update to <version>; else how things stand)
        let (status, detail) = match found.ready().filter(|_| !super::app_update::checking()) {
            Some(ready) => (say("update_bar.ready", &[]), Some(ready.label().into())),
            None => (status, None),
        };
        rows.push(kit::action_row(status, detail, vec![], vec![action], look).into_any_element());
        out.push(kit::group(None, None, rows, look).into_any_element());
        let sizes = vec![
            self.spin_row(
                "text",
                say("meta_settings.text_scale", &[]),
                s.scale(Scale::Text),
                Scale::Text,
                look,
                cx,
            ),
            self.spin_row(
                "icon",
                say("meta_settings.icon_scale", &[]),
                s.scale(Scale::Icon),
                Scale::Icon,
                look,
                cx,
            ),
            self.spin_row(
                "global",
                say("meta_settings.global_scale", &[]),
                s.zoom_default(),
                Scale::Zoom,
                look,
                cx,
            ),
        ];
        out.push(
            kit::group(Some(say("window.size", &[]).into()), None, sizes, look).into_any_element(),
        );
        let feedback = kit::row()
            .id("send-feedback")
            .w_full()
            .min_h(px(kit::ROW_MIN_H))
            .justify_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(say("fixes.send_feedback", &[]))
            .child(kit::icon("adwaita/go-next-symbolic.svg", 16.).text_color(look.fg))
            .on_click(cx.listener(|this, _, window, cx| {
                this.area.overlays.clear();
                this.open_feedback(window, cx);
            }));
        out.push(
            kit::group(None, None, vec![feedback.into_any_element()], look).into_any_element(),
        );
        out
    }

    /// Show in Applications toggled: all four in the list, or out of it; what the toast says.
    fn launcher_toggled(&mut self, on: bool) -> String {
        if on {
            match app_list::install_all(self.area.settings.accent()) {
                Ok(paths) => format!(
                    "added to {}: {}",
                    app_list::place(),
                    paths
                        .first()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
                Err(e) => format!("launcher: {e}"),
            }
        } else {
            match app_list::uninstall_all() {
                Ok(gone) if !gone.is_empty() => format!("removed from {}", app_list::place()),
                Ok(_) => "launcher was not installed".into(),
                Err(e) => format!("launcher: {e}"),
            }
        }
    }

    /// Settings → Meta: Model, Provider, Effort, Run commands, Code mode.
    fn meta_group(
        &mut self,
        look: Look,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.area.settings.clone();
        let offered = self.network.read(|app| meta_settings::models(&s, app));
        let listed = meta_settings::listed(&s, &offered);
        let value = meta_settings::model(&s);
        let picked = meta_settings::entry(&value, &offered).cloned();
        let name = picked.as_ref().map_or(value.clone(), |m| m.label.clone());
        let mut rows = vec![];
        let face_icon = picked
            .as_ref()
            .and_then(|m| client_core::models::icon(&m.value, &m.label))
            .map(|i| {
                kit::icon(kit::icon_path(&i), 16.)
                    .text_color(look.fg)
                    .into_any_element()
            });
        let open = self.area.drop.as_deref() == Some("meta-model");
        let face = kit::drop_face(
            "drop-meta-model",
            meta_settings::ellipsize(&name, 30),
            face_icon,
            look,
        )
        .cursor_pointer().on_click(cx.listener(|this, _, window, cx| {
            this.area.drop = if this.area.drop.as_deref() == Some("meta-model") {
                None
            } else {
                // (the header's palette: its search emptied and typed into at once)
                this.model_search.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
                Some("meta-model".to_owned())
            };
            cx.notify();
        }));
        let list = open.then(|| {
            let entries: Vec<super::model_palette::Entry> = listed
                .iter()
                .map(|m| super::model_palette::Entry { value: m.value.clone(), label: m.label.clone(), not_here: None })
                .collect();
            let ink = super::model_palette::Ink { fg: look.fg, dim: look.dim };
            let pick: super::model_palette::Pick = std::rc::Rc::new(|this, value, _, cx| {
                this.area.drop = None;
                this.save_setting(|s| s.meta_model = Some(value));
                cx.notify();
            });
            let body = self.model_palette("meta", &entries, picked.as_ref().map(|p| p.value.as_str()), ink, pick, cx);
            deferred(anchored().snap_to_window_with_margin(px(8.)).child(kit::drop_list(vec![body], look, 300.)))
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
            let picker = self.drop_row(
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
        rows.push(self.drop_row(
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
        let takes = meta_settings::takes_commands(&s, &offered);
        rows.push(self.switch_row(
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
}

/// A 12 px round dot of a colour (an accent's entry).
fn dot(colour: Hsla) -> AnyElement {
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

/// The groups made in settings (and those chats were moved into), as the Groups filter adds them.
fn desktop_made(settings: &client_core::state::Settings) -> (Vec<String>, Vec<String>) {
    (
        settings.group_names.clone().unwrap_or_default(),
        settings.chat_groups.clone().unwrap_or_default().into_values().collect(),
    )
}

thread_local! {
    /// The suite scenes' health (suite:ok, suite:broken): Show in Applications shown on, as that says.
    pub(super) static SUITE_SCENE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Show in Applications' apps as they stand, if it's on (a suite scene's, in one).
fn suite_health() -> Option<app_list::SuiteHealth> {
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
