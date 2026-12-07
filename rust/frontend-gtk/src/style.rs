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
        // (the Inbox's own, over the app's: inboxview.css)
        let inbox = gtk::CssProvider::new();
        inbox.load_from_string(&format!(
            "{}\n{}",
            css_template(include_str!("inbox.css"))?,
            ask_colours()?
        ));
        gtk::style_context_add_provider_for_display(
            &display,
            &inbox,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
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

/// An ask's buttons in the accent palette's colours (schema/tokens accent.*, inboxview.css): yellow's words dark, the
/// rest's white.
fn ask_colours() -> Result<String, Box<dyn std::error::Error>> {
    let theme = Theme::from_files("Default", None, None)?;
    let mut rules = String::new();
    for c in client_core::inbox::COLOURS {
        let Some(colour) = theme.color(Mode::Light, &format!("accent.{c}")) else {
            continue;
        };
        let words = if c == "yellow" { "rgba(0, 0, 0, 0.8)" } else { "white" };
        rules.push_str(&format!(
            "button.ask-{c} {{ background-color: {}; color: {words}; }}\n\
             button.ask-{c}:hover {{ background-image: image(alpha(currentColor, 0.1)); }}\n\
             button.ask-{c}:active {{ background-image: image(alpha(black, 0.12)); }}\n",
            colour.css()
        ));
    }
    Ok(rules)
}
