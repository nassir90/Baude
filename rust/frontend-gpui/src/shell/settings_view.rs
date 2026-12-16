//! Settings (☰ → Settings…, Ctrl+, / ⌘,) in GPUI, as baudewindow.SettingsDialog draws it: 820 wide, the page
//! switcher across its header; General's Meta group, general rows, sizes and Send Feedback; the other pages in
//! host_pages. What each row shows and writes is client-core's; the accent and theme picked are applied here.

use client_core::{
    app_list,
    copy::say,
    meta_settings,
    prefs::{self, Flag, GeneralSettings, Pick, Scale},
};
use gpui::{
    AnyElement, ClickEvent, Context, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
    px,
};
use gpui_kit::ActiveTheme;

use frontend_gpui::settings_ui::{self, accent_hsla};

pub(super) use frontend_gpui::settings_ui::SUITE_SCENE;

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
            settings_ui::fade_accent(from, to, cx);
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
    fn general_page(
        &mut self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = self.area.settings.clone();
        let mut out = vec![self.meta_group(look, window, cx)];
        let mut rows = vec![
            settings_ui::switch_row(self, 
                "full",
                say("meta_settings.full_width", &[]),
                s.flag(Flag::FullWidth),
                true,
                None,
                Flag::FullWidth,
                look,
                cx,
            ),
        ];
        rows.extend(settings_ui::shared_rows(self, true, look, cx));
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
            settings_ui::spin_row(self, 
                "text",
                say("meta_settings.text_scale", &[]),
                s.scale(Scale::Text),
                Scale::Text,
                look,
                cx,
            ),
            settings_ui::spin_row(self, 
                "icon",
                say("meta_settings.icon_scale", &[]),
                s.scale(Scale::Icon),
                Scale::Icon,
                look,
                cx,
            ),
            settings_ui::spin_row(self, 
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
            let picker = settings_ui::drop_row(self, 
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
        rows.push(settings_ui::drop_row(self, 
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
        rows.push(settings_ui::switch_row(self, 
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

/// The groups made in settings (and those chats were moved into), as the Groups filter adds them.
fn desktop_made(settings: &client_core::state::Settings) -> (Vec<String>, Vec<String>) {
    (
        settings.group_names.clone().unwrap_or_default(),
        settings.chat_groups.clone().unwrap_or_default().into_values().collect(),
    )
}

/// Baude's window as its Settings rows' host (frontend_gpui::settings_ui, Record's too).
impl settings_ui::SettingsHost for Shell {
    fn settings_now(&self) -> client_core::state::Settings {
        self.area.settings.clone()
    }

    fn save_settings(&mut self, change: impl FnOnce(&mut client_core::state::Settings)) {
        self.save_setting(change);
    }

    fn settings_drop(&mut self) -> &mut Option<String> {
        &mut self.area.drop
    }

    fn theme_primary(&self) -> Option<Hsla> {
        self.theme_primary
    }

    fn settings_themes(&self) -> Option<&client_core::wire::types::ThemesReply> {
        self.area.themes.as_ref()
    }

    fn settings_toast(&mut self, said: String, cx: &mut Context<Self>) {
        self.toast(said, cx);
    }

    fn settings_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.area.overlays.clear();
        self.restart_app(window, cx);
    }

    fn app_name(&self) -> &'static str {
        "Baude"
    }
}
