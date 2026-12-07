//! A GTK theme's corners (theming.fit_corners). Baude's own corners are libadwaita's roundness; under a GTK theme
//! (GTK_THEME) they follow the theme's: the first window shown, one of its buttons is drawn as the theme draws it, its
//! corner's radius read off what's drawn (how far along the diagonal from the corner it's clear), and every
//! border-radius in the stylesheets held here (Meta's: its form cards, boxed rows, changes bar) is held to it, as are
//! the theme's own text fields' (many themes keep Adwaita's pill-shaped search entry when their buttons are square).
//! No theme is named: it's what the theme draws. Stock Adwaita (no GTK_THEME) runs none of this.

use std::cell::RefCell;

use gtk::{gdk, glib, graphene, prelude::*};
use gtk4 as gtk;

#[derive(Default)]
struct Corners {
    sheets: Vec<String>,
    radius: Option<f64>,
    providers: Vec<gtk::CssProvider>,
    fields: Option<String>,
    probing: bool,
}

thread_local! {
    static CORNERS: RefCell<Corners> = RefCell::default();
}

fn themed() -> bool {
    std::env::var("GTK_THEME").is_ok_and(|t| !t.is_empty())
}

/// A stylesheet (as installed) held to the theme's corners: at once if they're known, else when they are.
pub fn hold(sheet: &str) {
    if !themed() {
        return;
    }
    let known = CORNERS.with(|c| {
        let mut c = c.borrow_mut();
        if !c.sheets.iter().any(|s| s == sheet) {
            c.sheets.push(sheet.to_owned());
        }
        c.radius
    });
    if let Some(r) = known {
        fit(r);
    }
}

/// The window shown: its first solid button's corner radius read (retried a while: none laid out yet, or all flat).
pub fn probe(window: &gtk::Window) {
    if !themed() || CORNERS.with(|c| std::mem::replace(&mut c.borrow_mut().probing, true)) {
        return;
    }
    let window = window.clone();
    let mut tries = 0;
    glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
        tries += 1;
        let mut found = None;
        walk(window.upcast_ref(), &mut |w| {
            if found.is_none()
                && w.css_name() == "button"
                && !w.has_css_class("flat")
                && w.is_mapped()
                && w.width() >= 16
                && w.height() >= 12
            {
                found = radius(w);
            }
        });
        match found {
            Some(r) => {
                fit(r);
                glib::ControlFlow::Break
            }
            None if tries < 40 => glib::ControlFlow::Continue,
            None => glib::ControlFlow::Break,
        }
    });
}

fn walk(w: &gtk::Widget, f: &mut dyn FnMut(&gtk::Widget)) {
    f(w);
    let mut c = w.first_child();
    while let Some(x) = c {
        walk(&x, f);
        c = x.next_sibling();
    }
}

/// The radius, in pixels, of widget's top-left corner as the theme draws it: from the pixels along the diagonal that
/// are clear of the top edge's solidity (a circle of radius r leaves about r(1 - 1/√2) of them). None: no solid top edge.
fn radius(w: &gtk::Widget) -> Option<f64> {
    let (width, height) = (w.width(), w.height());
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(w)).snapshot(&snap, width as f64, height as f64);
    let node = snap.to_node()?;
    let renderer = w.native()?.renderer()?;
    let texture = renderer.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32)));
    let mut down = gdk::TextureDownloader::new(&texture);
    down.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (data, stride) = down.download_bytes();
    let (tw, th) = (texture.width() as usize, texture.height() as usize);
    let alpha = |x: usize, y: usize| data.get(y * stride + x * 4 + 3).copied().unwrap_or(0) as u32;
    let edge = alpha(tw / 2, 0);
    if edge < 128 {
        return None;
    }
    let mut clear = 0;
    while clear < tw.min(th) / 2 && alpha(clear, clear) * 10 < edge * 9 {
        clear += 1;
    }
    Some((clear as f64 / (1.0 - 0.5f64.sqrt())).round())
}

/// A stylesheet's rules: (selector, body), comments and @-lines out.
fn rules(sheet: &str) -> Vec<(String, String)> {
    let mut text = String::new();
    let mut rest = sheet;
    while let Some(i) = rest.find("/*") {
        text.push_str(&rest[..i]);
        rest = rest[i..].find("*/").map_or("", |j| &rest[i + j + 2..]);
    }
    text.push_str(rest);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(open) = text[at..].find('{') {
        let sel_start = text[..at + open].rfind(['}', ';']).map_or(0, |i| i + 1).max(at);
        let sel = text[sel_start..at + open].trim();
        let Some(close) = text[at + open..].find('}') else { break };
        let body = &text[at + open + 1..at + open + close];
        if !sel.starts_with('@') && !body.contains('{') {
            out.push((sel.split_whitespace().collect::<Vec<_>>().join(" "), body.to_owned()));
        }
        at += open + close + 1;
    }
    out
}

/// A body's border-radius declarations: (property, value).
fn radii(body: &str) -> Vec<(String, String)> {
    body.split(';')
        .filter_map(|d| {
            let (p, v) = d.split_once(':')?;
            let p = p.trim();
            (p.starts_with("border") && p.ends_with("radius")).then(|| (p.to_owned(), v.trim().to_owned()))
        })
        .collect()
}

/// A value's lengths in px held to radius.
fn held(value: &str, radius: f64) -> String {
    value
        .split(' ')
        .map(|part| match part.strip_suffix("px").and_then(|n| n.parse::<f64>().ok()) {
            Some(n) => format!("{}px", n.min(radius)),
            None => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A selector list's selectors: split at its own commas, not those inside a :not(…) or :is(…).
fn selector_parts(sel: &str) -> Vec<String> {
    let (mut parts, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, c) in sel.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(sel[start..i].trim().to_owned());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(sel[start..].trim().to_owned());
    parts.into_iter().filter(|p| !p.is_empty()).collect()
}

/// The theme's own rules for its text fields' corners (entry, search entry, spin button; or one a linked group can
/// reach), with their border-radius. Read once.
fn text_fields() -> String {
    if let Some(kept) = CORNERS.with(|c| c.borrow().fields.clone()) {
        return kept;
    }
    let theme = std::env::var("GTK_THEME").unwrap_or_default();
    let (name, variant) = theme.split_once(':').map_or((theme.as_str(), None), |(n, v)| (n, Some(v)));
    let mut out = Vec::new();
    if !name.is_empty() {
        let provider = gtk::CssProvider::new();
        provider.connect_parsing_error(|_, _, _| {});
        #[allow(deprecated)]
        provider.load_named(name, variant);
        for (sel, body) in rules(&provider.to_str()) {
            let fields: Vec<String> = selector_parts(&sel)
                .into_iter()
                .filter(|part| {
                    let mut bare = part.clone();
                    while let (Some(a), Some(b)) = (bare.rfind('('), bare.rfind(')')) {
                        if a > b {
                            break;
                        }
                        bare.replace_range(a..=b, "");
                    }
                    let last = bare.rsplit([' ', '>', '+', '~']).next().unwrap_or("");
                    last.starts_with("entry") || last.starts_with("spinbutton") || (part.contains(".linked") && last.starts_with(['*', '.', ':']))
                })
                .collect();
            let r = radii(&body);
            if !fields.is_empty() && !r.is_empty() {
                let decls: Vec<String> = r.iter().map(|(p, v)| format!("{p}: {v}")).collect();
                out.push(format!("{} {{ {}; }}", fields.join(", "), decls.join("; ")));
            }
        }
    }
    let joined = out.join("\n");
    CORNERS.with(|c| c.borrow_mut().fields = Some(joined.clone()));
    joined
}

/// Every border-radius in the sheets held here and in the theme's text fields held to radius, above them.
fn fit(radius: f64) {
    let Some(display) = gdk::Display::default() else { return };
    let fields = text_fields();
    let sheets = CORNERS.with(|c| c.borrow().sheets.clone());
    let mut theirs = Vec::new();
    let mut ours = Vec::new();
    for (sheet, mine) in std::iter::once((fields, false)).chain(sheets.into_iter().map(|s| (s, true))) {
        for (sel, body) in rules(&sheet) {
            for (p, v) in radii(&body) {
                let h = held(&v, radius);
                let rule = (format!("{sel} {{ {p}: {h}; }}"), h != v);
                if mine { ours.push(rule) } else { theirs.push(rule) }
            }
        }
    }
    let theirs: Vec<String> = if theirs.iter().any(|(_, c)| *c) { theirs.into_iter().map(|(r, _)| r).collect() } else { vec![] };
    let ours: Vec<String> = ours.into_iter().filter(|(_, c)| *c || !theirs.is_empty()).map(|(r, _)| r).collect();
    CORNERS.with(|c| {
        let mut c = c.borrow_mut();
        c.radius = Some(radius);
        for p in c.providers.drain(..) {
            gtk::style_context_remove_provider_for_display(&display, &p);
        }
        for (rules, above) in [(theirs, 1), (ours, 2)] {
            if rules.is_empty() {
                continue;
            }
            let p = gtk::CssProvider::new();
            p.load_from_string(&rules.join("\n"));
            gtk::style_context_add_provider_for_display(&display, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + above);
            c.providers.push(p);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn holds_radii() {
        let rules = super::rules("/* x */ .a, .b { border-radius: 12px; color: red; }\n.c{border-top-left-radius:4px 20px}");
        assert_eq!(rules.len(), 2);
        assert_eq!(super::radii(&rules[0].1), vec![("border-radius".to_owned(), "12px".to_owned())]);
        assert_eq!(super::held("4px 20px", 6.0), "4px 6px");
        assert_eq!(super::selector_parts("entry:not(.a, .b), spinbutton"), vec!["entry:not(.a, .b)", "spinbutton"]);
    }
}
