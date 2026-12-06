use std::{cell::RefCell, rc::Rc, fmt::Write as _, path::Path};

use baude_theme::{Color, Mode, Theme};
use client_core::wire::constants::VERSION;
use gtk::{gdk, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

pub struct Style {
    theme: RefCell<Theme>,
    provider: gtk::CssProvider,
    assets: RefCell<Option<tempfile::TempDir>>,
    display: gdk::Display,
    manager: adw::StyleManager,
    dark_watch: Option<gtk::glib::SignalHandlerId>,
    sheets: Rc<RefCell<Stylesheets>>,
}

impl Style {
    pub fn new(path: Option<&Path>, dark: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let display = gdk::Display::default().ok_or("No GTK display")?;
        let provider = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        let manager = adw::StyleManager::default();
        Self::scheme(if dark { adw::ColorScheme::ForceDark } else { adw::ColorScheme::Default });
        let sheets = Rc::new(RefCell::new(Stylesheets::default()));
        let dark_watch = manager.connect_dark_notify({
            let provider = provider.clone();
            let sheets = Rc::clone(&sheets);
            move |manager| sheets.borrow().apply(&provider, manager.is_dark())
        });
        let style = Self {
            theme: RefCell::new(Theme::from_files("Default", None, None)?),
            provider,
            assets: RefCell::default(),
            display,
            manager,
            dark_watch: Some(dark_watch),
            sheets,
        };
        style.load(path)?;
        Ok(style)
    }

    pub fn scheme(scheme: adw::ColorScheme) {
        adw::StyleManager::default().set_color_scheme(scheme);
    }

    pub fn load(&self, path: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
        let theme = match path {
            Some(path) if path.is_dir() => Theme::load_directory(path, VERSION)?,
            Some(path) => Theme::load(path, VERSION)?,
            None => Theme::from_files("Default", None, None)?,
        };
        let assets = if let Some(artwork) = theme.artwork() {
            let directory = tempfile::tempdir()?;
            for (file, bytes) in artwork.assets() {
                let target = directory.path().join(file);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(target, bytes)?;
            }
            Some(directory)
        } else {
            None
        };
        *self.theme.borrow_mut() = theme;
        *self.assets.borrow_mut() = assets;
        let sheets = self.stylesheets()?;
        sheets.apply(&self.provider, self.manager.is_dark());
        *self.sheets.borrow_mut() = sheets;
        Ok(())
    }

    fn stylesheets(&self) -> std::io::Result<Stylesheets> {
        let theme = self.theme.borrow();
        let assets = self.assets.borrow();
        let path = assets.as_ref().map(|directory| directory.path());
        let sheets = Stylesheets {
            light: stylesheet(&theme, Mode::Light, path),
            dark: stylesheet(&theme, Mode::Dark, path),
            directory: path.map(Path::to_owned),
        };
        if let Some(path) = path {
            std::fs::write(path.join("baude-gtk-light.css"), &sheets.light)?;
            std::fs::write(path.join("baude-gtk-dark.css"), &sheets.dark)?;
        }
        Ok(sheets)
    }
}

impl Drop for Style {
    fn drop(&mut self) {
        use gtk::glib::prelude::*;
        if let Some(signal) = self.dark_watch.take() {
            self.manager.disconnect(signal);
        }
        gtk::style_context_remove_provider_for_display(&self.display, &self.provider);
    }
}

#[derive(Default)]
struct Stylesheets {
    light: String,
    dark: String,
    directory: Option<std::path::PathBuf>,
}

impl Stylesheets {
    fn apply(&self, provider: &gtk::CssProvider, dark: bool) {
        if let Some(path) = &self.directory {
            provider.load_from_path(path.join(if dark { "baude-gtk-dark.css" } else { "baude-gtk-light.css" }));
        } else {
            provider.load_from_string(if dark { &self.dark } else { &self.light });
        }
    }
}

fn stylesheet(theme: &Theme, mode: Mode, assets: Option<&Path>) -> String {
    let mut css = String::new();
    for token in ["frame", "inside", "rule", "raised"] {
        let color = theme.palette(mode)[&format!("baude.{token}")].css();
        let _ = writeln!(css, "@define-color baude_{token} {color};");
    }
    css.push_str(include_str!("shell.css"));
    css.push_str(&theme.gtk_stylesheet(mode));
    if theme.gtk_css.is_none()
        && let Some(skin) = theme.artwork().and_then(|artwork| artwork.skin.as_ref())
        && !skin.is_plain() {
        let skin = &skin.properties;
        let color = |key: &str, role: &str, fallback: &str| {
            skin.get(key).and_then(|group| group[role].as_str()).and_then(Color::from_skin)
                .map(Color::css).unwrap_or_else(|| fallback.into())
        };
        let paper = color("postcard", "paper", "@card_bg_color");
        let ink = color("postcard", "ink", "@card_fg_color");
        let glass = color("glass", "fill", "@baude_inside");
        let edge = color("glass", "edge", "@baude_rule");
        let highlight = color("header", "ink", "@window_fg_color");
        let _ = writeln!(css, "
          .sidebar-top, .side-panel .boxed-list {{ background: {glass}; color: {highlight}; border-radius: 12px; }}
          .baude-inside {{ border-color: {edge}; }}
          .session-sidebar list.navigation-sidebar > row.chat-row {{
              background-color: {paper}; color: {ink}; margin: 0 8px; border-radius: 3px;
          }}
          .session-sidebar list.navigation-sidebar > row.chat-row:selected {{
              box-shadow: inset 0 0 0 2px @accent_color;
          }}
        ");
        if let (Some(assets), Some(texture)) = (assets, skin.get("postcard").and_then(|card| card["texture"].as_str()))
            && theme.artwork().is_some_and(|art| art.asset(texture).is_some()) {
            use gtk::gio::prelude::*;
            let uri = gtk::gio::File::for_path(assets.join(texture)).uri();
            let _ = writeln!(css, ".session-sidebar list.navigation-sidebar > row.chat-row {{ background-image: url(\"{uri}\"); }}");
        }
    }
    css
}
