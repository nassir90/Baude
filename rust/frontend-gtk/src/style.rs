//! The look: Baude's stylesheet (theming.py's CSS, its tokens put in) at the app's priority, and a theme package's
//! colours and CSS over it at the user's, light or dark as the style manager is (themelook.apply).

use std::{cell::RefCell, path::Path, rc::Rc};

use baude_theme::{Mode, Theme, css_template};
use client_core::wire::constants::VERSION;
use gtk::gdk;
use gtk4 as gtk;
use libadwaita as adw;

pub struct Style {
    theme: Rc<RefCell<Theme>>,
    provider: gtk::CssProvider,
    manager: adw::StyleManager,
}

impl Style {
    pub fn new(path: Option<&Path>, dark: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let display = gdk::Display::default().ok_or("no display to draw on")?;
        let app = gtk::CssProvider::new();
        app.load_from_string(&css_template(include_str!("baude.css"))?);
        gtk::style_context_add_provider_for_display(
            &display,
            &app,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let provider = gtk::CssProvider::new();
        provider.connect_parsing_error(|_, section, error| {
            eprintln!("baude: the theme's CSS, {}: {error}", section.to_str());
        });
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER,
        );
        let manager = adw::StyleManager::default();
        Self::scheme(if dark {
            adw::ColorScheme::ForceDark
        } else {
            adw::ColorScheme::Default
        });
        let style = Self {
            theme: Rc::new(RefCell::new(Theme::from_files("Default", None, None)?)),
            provider,
            manager,
        };
        let (theme, provider) = (Rc::clone(&style.theme), style.provider.clone());
        style.manager.connect_dark_notify(move |manager| {
            apply(&theme.borrow(), &provider, manager.is_dark())
        });
        style.load(path)?;
        Ok(style)
    }

    pub fn scheme(scheme: adw::ColorScheme) {
        adw::StyleManager::default().set_color_scheme(scheme);
    }

    /// A colour token of the theme drawn (kube.ok, schema.pk…), light or dark as the window is.
    pub fn color(&self, path: &str) -> Option<gdk::RGBA> {
        let mode = if self.manager.is_dark() { Mode::Dark } else { Mode::Light };
        let [r, g, b, a] = self.theme.borrow().color(mode, path)?.0;
        Some(gdk::RGBA::new(r as f32 / 255., g as f32 / 255., b as f32 / 255., a as f32 / 255.))
    }

    pub fn dark(&self) -> bool {
        self.manager.is_dark()
    }

    /// A theme package (or an installed theme's folder) drawn; None: Default.
    pub fn load(&self, path: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
        let theme = match path {
            Some(path) if path.is_dir() => Theme::load_directory(path, VERSION)?,
            Some(path) => Theme::load(path, VERSION)?,
            None => Theme::from_files("Default", None, None)?,
        };
        apply(&theme, &self.provider, self.manager.is_dark());
        *self.theme.borrow_mut() = theme;
        Ok(())
    }
}

fn apply(theme: &Theme, provider: &gtk::CssProvider, dark: bool) {
    provider.load_from_string(&theme.gtk_stylesheet(if dark { Mode::Dark } else { Mode::Light }));
}
