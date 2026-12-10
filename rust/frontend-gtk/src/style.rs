//! The look: Baude's stylesheet (theming.py's CSS, its tokens put in) at the app's priority, and a theme package's
//! colours and CSS over it at the user's, light or dark as the style manager is (themelook.apply), the picked theme
//! options' CSS after its theme.css, and its skin over that (skin.rs, themeskin.apply).

use std::{cell::RefCell, path::Path, rc::Rc};

use baude_theme::{Mode, Theme, css_template};
use client_core::wire::constants::VERSION;
use gtk::gdk;
use gtk4 as gtk;
use libadwaita as adw;

/// settings.json's theme_options: {theme name: {option id: choice id}}.
pub type Options = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>;

pub struct Style {
    theme: Rc<RefCell<Theme>>,
    provider: gtk::CssProvider,
    manager: adw::StyleManager,
    /// Where the theme drawn came from (its package, or its installed folder).
    path: RefCell<Option<std::path::PathBuf>>,
    /// settings.json's theme_options: {theme name: {option id: choice id}}.
    options: Rc<RefCell<Options>>,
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
            options: Rc::default(),
            path: RefCell::default(),
        };
        let (theme, provider, options) = (
            Rc::clone(&style.theme),
            style.provider.clone(),
            Rc::clone(&style.options),
        );
        style.manager.connect_dark_notify(move |manager| {
            apply(&theme.borrow(), &provider, manager.is_dark(), &options.borrow())
        });
        style.load(path)?;
        Ok(style)
    }

    /// The theme drawn now.
    pub fn theme(&self) -> std::cell::Ref<'_, Theme> {
        self.theme.borrow()
    }

    pub fn scheme(scheme: adw::ColorScheme) {
        adw::StyleManager::default().set_color_scheme(scheme);
    }

    /// A theme package (or an installed theme's folder) drawn; None: Default.
    pub fn load(&self, path: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
        let theme = match path {
            Some(path) if path.is_dir() => Theme::load_directory(path, VERSION)?,
            Some(path) => Theme::load(path, VERSION)?,
            None => Theme::from_files("Default", None, None)?,
        };
        apply(
            &theme,
            &self.provider,
            self.manager.is_dark(),
            &self.options.borrow(),
        );
        *self.path.borrow_mut() = path.map(Path::to_owned);
        crate::skin::apply(&theme);
        *self.theme.borrow_mut() = theme;
        crate::scene::apply(path);
        Ok(())
    }

    /// settings.json's theme_options as it's read: the theme's picked choices drawn if they changed.
    pub fn set_options(&self, options: Options) {
        if *self.options.borrow() == options {
            return;
        }
        *self.options.borrow_mut() = options;
        apply(
            &self.theme.borrow(),
            &self.provider,
            self.manager.is_dark(),
            &self.options.borrow(),
        );
    }

    /// Where the theme drawn came from: None for Default.
    pub fn path(&self) -> Option<std::path::PathBuf> {
        self.path.borrow().clone()
    }

}

fn apply(theme: &Theme, provider: &gtk::CssProvider, dark: bool, options: &Options) {
    let mut css = theme.gtk_stylesheet(if dark { Mode::Dark } else { Mode::Light });
    css.push_str(&theme.option_css(options.get(&theme.name).unwrap_or(&Default::default())));
    // (a window of one inside's skin: skin::css; Baude's own window's is skin::apply's, on its own provider)
    css.push('\n');
    css.push_str(&crate::skin::css(theme));
    provider.load_from_string(&css);
}
