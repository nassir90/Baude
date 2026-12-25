//! Settings (☰ → Settings…, Ctrl+, / ⌘,) in GPUI: 820 wide, the page
//! switcher across its header; General's Meta group, general rows, sizes and Send Feedback; the other pages in
//! host_pages. What each row shows and writes is client-core's; the accent and theme picked are applied here.

use client_core::{
    copy::say,
    prefs::{self, Flag, GeneralSettings, Scale},
};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, px,
};
use gpui_kit::input::InputState;

use frontend_gpui::settings_ui;

pub(super) use frontend_gpui::settings_ui::SUITE_SCENE;

use frontend_gpui::host_pages::HostPagesOps as _;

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
        // (a screen opened, counted: Settings → Telemetry's Most Used, P557-1)
        let screen = match page {
            Some("telemetry") => "Telemetry.dialog",
            Some("subscriptions") => "Subscriptions.dialog",
            Some("meta") => "MetaSettings.dialog",
            _ => "Settings.dialog",
        };
        if matches!(self.area.overlays.first(), Some(Overlay::Settings)) {
            self.area.overlays.clear();
            cx.notify();
            return;
        }
        client_core::counters::add(client_core::wire::types::TelemetryCountKind::Screen, screen, None);
        self.area.overlays.clear();
        self.area.overlays.push(Overlay::Settings);
        self.begin_settings();
        self.area.pages.page = Page::of(page.unwrap_or_default());
        self.area.pages.show_voice = false;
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
            self.settings_call::<_, client_core::wire::types::ThemesReply>(
                &here,
                client_core::host_ask::themes_msg(),
                cx,
                |this, reply, _| this.area.themes = reply.ok(),
            );
        }
        cx.notify();
    }

    /// Settings at Dependencies, scrolled to Voice.
    pub(super) fn open_voice_dependencies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (open already, it's gone to, never closed)
        self.area.overlays.clear();
        self.open_settings(Some("dependencies"), window, cx);
        self.area.pages.show_voice = true;
    }

    pub(super) fn save_group_filter(&mut self) {
        let picked = &self.view.sidebar_groups;
        let saved = (!picked.is_empty()).then(|| picked.clone());
        if saved != self.area.settings.sidebar_groups {
            self.save_setting(|settings| settings.sidebar_groups = saved);
        }
    }

    /// settings.json changed (here or in another app): the accent (cross-faded over 200 ms) and theme taken.
    pub(super) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let settings = &self.area.settings;
        let scales = (settings.scale(Scale::Text), settings.scale(Scale::Icon), settings.zoom());
        gpui_kit::set_display_scale(scales.0 as f32, scales.1 as f32);
        let wraps = settings.flag(client_core::prefs::Flag::CodeWrap);
        gpui_kit::inner_scroll::set_code_wraps(wraps);
        if self.applied_sizes != Some((scales, wraps)) {
            self.applied_sizes = Some((scales, wraps));
            self.remeasure_wells();
            self.meta.list().remeasure();
        }
        let grouping = client_core::state::SidebarGrouping::from_setting(&self.area.settings);
        // (a group made, or a chat moved into one: the Groups filter lists it now, not at the next refresh)
        let made = desktop_made(&self.area.settings);
        let picked = self.area.settings.sidebar_groups.clone().unwrap_or_default();
        if self.applied_made_groups.as_ref() != Some(&made)
            || self.view.sidebar_grouping != grouping
            || self.view.sidebar_groups != picked
        {
            self.applied_made_groups = Some(made);
            self.view.sidebar_groups = picked;
            self.view.sidebar_grouping = grouping;
            self.refresh(cx);
        }
        frontend_gpui::accent::apply_with_logo("baude", self.area.settings.accent(), cx);
        // (another of the theme's options' choices picked, here or in another app: its skin made again, the choice's
        // CSS after the theme's)
        let picked = self.area.settings.theme_options.as_ref().and_then(|all| all.get(&self.package.name)).cloned().unwrap_or_default();
        if !self.package.options().is_empty() && picked != self.skin.options_picked {
            self.skin = std::rc::Rc::new(frontend_gpui::skin::Skin::new_picked(&self.package, &super::side_panel::icons(&self.skin_pages), picked));
            cx.notify();
        }
        let theme = self.area.settings.theme().map(str::to_owned);
        if theme != self.applied_theme {
            self.applied_theme = theme;
            // (an installed theme is a folder holding its package, or the folder unpacked: BaudeInternal#1043)
            let path = client_core::themes::picked_in(&self.area.settings);
            match frontend_gpui::theme::load(path.as_deref()) {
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
        let tabs = self.page_tabs(look, cx);
        let close =
            kit::round_button("settings-close", "✕").on_click(cx.listener(|this, _, _, cx| {
                this.area.overlays.clear();
                cx.notify();
            }));
        let header = kit::header(
            vec![],
            tabs,
            vec![close.into_any_element()],
        );
        let body = match self.page_body(look, window, cx) {
            Some(body) => body,
            None => self.general_page(look, window, cx),
        };
        // (settings-end, a scene's: the page scrolled to its end, its last groups in the shot)
        // (card-menu:NAME, a scene's: that subscription's ⋮ open once its card's listed)
        if let Some(name) = self.scene_card_menu.clone().filter(|_| self.area.pages.page == Page::Subscriptions) {
            let id = self
                .area
                .pages
                .subs
                .iter()
                .flat_map(|s| s.cards())
                .find(|c| c.name == name)
                .map(|c| format!("card-{}-{}", c.host_key, c.key));
            match id {
                Some(id) => {
                    self.area.drop = Some(id);
                    self.scene_card_menu = None;
                    // (this frame's card was drawn shut: drawn again, open)
                    window.request_animation_frame();
                }
                None => window.request_animation_frame(),
            }
        }
        if self.scene_settings_end {
            let end = self.area.settings_scroll.max_offset().y;
            if end > gpui::px(0.) {
                self.area.settings_scroll.set_offset(gpui::point(gpui::px(0.), -end));
            }
            window.request_animation_frame();
        }
        if let Some(at) = self.area.pages.voice_at.take() {
            self.area.settings_scroll.scroll_to_top_of_item(at);
        }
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
        let mut out = vec![settings_ui::meta_group(self, look, cx)];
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
        let sizes = settings_ui::size_rows(self, look, cx);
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
    fn theme_package(&self) -> Option<&baude_theme::Theme> {
        Some(&self.package)
    }

    fn settings_now(&self) -> client_core::state::Settings {
        self.area.settings.clone()
    }

    fn save_settings(&mut self, change: impl FnOnce(&mut client_core::state::Settings)) {
        self.save_setting(change);
    }

    fn settings_drop(&mut self) -> &mut Option<String> {
        &mut self.area.drop
    }

    fn meta_offered(&self) -> Vec<client_core::meta_settings::MetaModel> {
        let s = &self.area.settings;
        self.network.read(|app| client_core::meta_settings::models(s, app))
    }

    fn model_search(&self) -> &Entity<InputState> {
        &self.model_search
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
