//! A package's own theme.css, read for the renderers that aren't GTK (the GPUI frontend): its rules matched against
//! a path of Baude's widgets (GTK's node names and style classes, as the Python app's are), the cascade by
//! specificity and order, and what they paint (backgrounds and gradients, borders, corners, text colour, shadows,
//! opacity) as values. GTK CSS is read as far as packages use it: type, class and pseudo-class selectors, `:not()`,
//! the descendant and child combinators; @-statements are skipped. (simplecss, the small crate for this, has no
//! `:not()` or GTK's states.)

use crate::Color;

/// One widget on the path to the one styled: its GTK node name (`window`, `box`, `row`, `button`…), its style
/// classes, and its states (`hover`, `selected`, `checked`, `active`, `focus-within`…).
#[derive(Clone, Copy, Debug)]
pub struct Node<'a> {
    pub name: &'a str,
    pub classes: &'a [&'a str],
    pub states: &'a [&'a str],
}

impl<'a> Node<'a> {
    pub const fn new(name: &'a str, classes: &'a [&'a str]) -> Self {
        Self {
            name,
            classes,
            states: &[],
        }
    }

    pub const fn with_states(self, states: &'a [&'a str]) -> Self {
        Self { states, ..self }
    }
}

/// What the matching rules paint, cascaded. A field's None: no rule said (the renderer's own look stands).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    /// Some(None): `background: none` (nothing painted); Some(Some(paint)): that.
    pub background: Option<Option<Paint>>,
    pub border_width: Option<f32>,
    pub border_color: Option<Color>,
    pub radius: Option<f32>,
    pub color: Option<Color>,
    /// Some(empty): `box-shadow: none`.
    pub shadows: Option<Vec<Shadow>>,
    pub opacity: Option<f32>,
}

impl Style {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Color),
    /// CSS's angle (180: top to bottom), its stops at 0..1.
    Linear {
        angle: f32,
        stops: Vec<(f32, Color)>,
    },
    /// A circle about `center` (0..1 of the box) reaching its farthest corner.
    Radial {
        center: (f32, f32),
        stops: Vec<(f32, Color)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    rules: Vec<Rule>,
}

#[derive(Clone, Debug)]
struct Rule {
    selector: Selector,
    specificity: (u16, u16, u16),
    declarations: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
struct Selector {
    /// The subject last; each with the combinator joining it to the one before.
    parts: Vec<(Combinator, Compound)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Combinator {
    Descendant,
    Child,
}

#[derive(Clone, Debug, Default)]
struct Compound {
    name: Option<String>,
    classes: Vec<String>,
    states: Vec<String>,
    not: Vec<Compound>,
}

impl Stylesheet {
    pub fn parse(css: &str) -> Self {
        let text = strip_comments(css);
        let mut rules = Vec::new();
        let mut rest = text.as_str();
        while let Some(start) = rest.find(|c: char| !c.is_whitespace()) {
            rest = &rest[start..];
            if rest.starts_with('@') {
                // (@define-color, @import: to their `;`, or a block's end)
                let end = top_level(rest, &[';', '{']).unwrap_or(rest.len());
                if rest[end..].starts_with('{') {
                    let close = matching_brace(rest, end).unwrap_or(rest.len());
                    rest = rest.get(close + 1..).unwrap_or("");
                } else {
                    rest = rest.get(end + 1..).unwrap_or("");
                }
                continue;
            }
            let Some(open) = top_level(rest, &['{']) else {
                break;
            };
            let close = matching_brace(rest, open).unwrap_or(rest.len());
            let selectors = &rest[..open];
            let body = rest.get(open + 1..close).unwrap_or("");
            let declarations = declarations(body);
            for text in split_top(selectors, ',') {
                if let Some(selector) = Selector::parse(text.trim()) {
                    let specificity = selector.specificity();
                    rules.push(Rule {
                        selector,
                        specificity,
                        declarations: declarations.clone(),
                    });
                }
            }
            rest = rest.get(close + 1..).unwrap_or("");
        }
        Self { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The style of the last node of `path` (the window first), as the cascade leaves it.
    pub fn style(&self, path: &[Node<'_>]) -> Style {
        let mut matched: Vec<(usize, &Rule)> = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.selector.matches(path))
            .collect();
        matched.sort_by_key(|(order, rule)| (rule.specificity, *order));
        let mut style = Style::default();
        for (_, rule) in matched {
            for (property, value) in &rule.declarations {
                apply(&mut style, property, value);
            }
        }
        style
    }
}

impl Selector {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = Vec::new();
        let mut combinator = Combinator::Descendant;
        let mut chars = text.char_indices().peekable();
        let mut start = None;
        let mut depth = 0;
        let mut flush = |end: usize, start: &mut Option<usize>, combinator: &mut Combinator| {
            if let Some(from) = start.take() {
                parts.push((*combinator, Compound::parse(&text[from..end])?));
                *combinator = Combinator::Descendant;
            }
            Some(())
        };
        while let Some((i, c)) = chars.next() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ if depth > 0 => {}
                c if c.is_whitespace() => flush(i, &mut start, &mut combinator)?,
                '>' => {
                    flush(i, &mut start, &mut combinator)?;
                    combinator = Combinator::Child;
                    continue;
                }
                '+' | '~' => return None,
                _ => {}
            }
            if depth > 0 || !c.is_whitespace() {
                start.get_or_insert(i);
            }
        }
        flush(text.len(), &mut start, &mut combinator)?;
        (!parts.is_empty()).then_some(Self { parts })
    }

    fn specificity(&self) -> (u16, u16, u16) {
        self.parts
            .iter()
            .fold((0, 0, 0), |(a, b, c), (_, compound)| {
                let (x, y, z) = compound.specificity();
                (a + x, b + y, c + z)
            })
    }

    fn matches(&self, path: &[Node<'_>]) -> bool {
        let Some((subject, ancestors)) = path.split_last() else {
            return false;
        };
        let Some(((_, last), rest)) = self.parts.split_last() else {
            return false;
        };
        last.matches(subject) && matches_up(rest, self.parts.last().unwrap().0, ancestors)
    }
}

/// Whether `parts` (the selector short of what's matched, its last joined by `joined` to that) match up the path.
fn matches_up(
    parts: &[(Combinator, Compound)],
    joined: Combinator,
    ancestors: &[Node<'_>],
) -> bool {
    let Some(((next_joined, compound), rest)) = parts.split_last() else {
        return true;
    };
    match joined {
        Combinator::Child => ancestors.split_last().is_some_and(|(parent, up)| {
            compound.matches(parent) && matches_up(rest, *next_joined, up)
        }),
        Combinator::Descendant => (0..ancestors.len()).rev().any(|i| {
            compound.matches(&ancestors[i]) && matches_up(rest, *next_joined, &ancestors[..i])
        }),
    }
}

impl Compound {
    fn parse(text: &str) -> Option<Self> {
        let mut compound = Self::default();
        let mut rest = text;
        let ident = |s: &str| -> usize {
            s.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(s.len())
        };
        if rest.starts_with('*') {
            rest = &rest[1..];
        } else {
            let n = ident(rest);
            if n > 0 {
                compound.name = Some(rest[..n].to_owned());
                rest = &rest[n..];
            }
        }
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix('.') {
                let n = ident(after);
                compound.classes.push(after[..n].to_owned());
                rest = &after[n..];
            } else if let Some(after) = rest.strip_prefix(":not(") {
                let close = after.find(')')?;
                for inner in after[..close].split(',') {
                    compound.not.push(Compound::parse(inner.trim())?);
                }
                rest = &after[close + 1..];
            } else if let Some(after) = rest.strip_prefix(':') {
                let n = ident(after);
                if n == 0 || after[n..].starts_with('(') {
                    return None; // (:nth-child() and the like: no widget here says)
                }
                compound.states.push(after[..n].to_owned());
                rest = &after[n..];
            } else {
                return None; // (#ids, [attributes])
            }
        }
        Some(compound)
    }

    fn specificity(&self) -> (u16, u16, u16) {
        let mut out = (
            0,
            (self.classes.len() + self.states.len()) as u16,
            u16::from(self.name.is_some()),
        );
        for not in &self.not {
            let (a, b, c) = not.specificity();
            out = (out.0 + a, out.1 + b, out.2 + c);
        }
        out
    }

    fn matches(&self, node: &Node<'_>) -> bool {
        self.name.as_deref().is_none_or(|name| name == node.name)
            && self
                .classes
                .iter()
                .all(|c| node.classes.contains(&c.as_str()))
            && self
                .states
                .iter()
                .all(|s| node.states.contains(&s.as_str()))
            && !self.not.iter().any(|not| not.matches(node))
    }
}

fn apply(style: &mut Style, property: &str, value: &str) {
    let value = value.trim().trim_end_matches("!important").trim();
    match property {
        "background" | "background-image" | "background-color" => {
            if value == "none" {
                if property != "background-color" {
                    style.background = Some(None);
                }
            } else if let Some(paint) = paint(value) {
                style.background = Some(Some(paint));
            }
        }
        "border" => {
            if value == "none" {
                style.border_width = Some(0.);
            } else {
                for word in split_top(value, ' ').into_iter().filter(|w| !w.is_empty()) {
                    if let Some(width) = length(word) {
                        style.border_width = Some(width);
                    } else if let Some(color) = color(word) {
                        style.border_color = Some(color);
                    }
                }
            }
        }
        "border-color" => style.border_color = color(value).or(style.border_color),
        "border-width" => style.border_width = length(value).or(style.border_width),
        "border-radius" => {
            style.radius = split_top(value, ' ')
                .first()
                .and_then(|r| length(r))
                .or(style.radius)
        }
        "color" => style.color = color(value).or(style.color),
        "opacity" => style.opacity = value.parse().ok().or(style.opacity),
        "box-shadow" => {
            style.shadows = Some(if value == "none" {
                Vec::new()
            } else {
                split_top(value, ',')
                    .into_iter()
                    .filter_map(shadow)
                    .collect()
            })
        }
        _ => {}
    }
}

/// The first layer a background names that's paintable: a gradient or a colour (url() pictures aren't).
fn paint(value: &str) -> Option<Paint> {
    for layer in split_top(value, ',') {
        let layer = layer.trim();
        if let Some(args) = function(layer, "linear-gradient") {
            let mut parts = split_top(args, ',');
            let mut angle = 180.;
            if let Some(first) = parts.first() {
                let first = first.trim();
                if let Some(deg) = first
                    .strip_suffix("deg")
                    .and_then(|d| d.trim().parse().ok())
                {
                    angle = deg;
                    parts.remove(0);
                } else if let Some(side) = first.strip_prefix("to ") {
                    angle = match side.trim() {
                        "top" => 0.,
                        "right" => 90.,
                        "left" => 270.,
                        _ => 180.,
                    };
                    parts.remove(0);
                }
            }
            return Some(Paint::Linear {
                angle,
                stops: stops(&parts)?,
            });
        }
        if let Some(args) = function(layer, "radial-gradient") {
            let mut parts = split_top(args, ',');
            let mut center = (0.5, 0.5);
            if let Some(first) = parts.first()
                && color(split_top(first.trim(), ' ')[0]).is_none()
            {
                if let Some((_, at)) = first.split_once("at ") {
                    let xy: Vec<f32> = at
                        .split_whitespace()
                        .filter_map(|p| p.strip_suffix('%')?.parse::<f32>().ok())
                        .map(|p| p / 100.)
                        .collect();
                    if xy.len() == 2 {
                        center = (xy[0], xy[1]);
                    }
                }
                parts.remove(0);
            }
            return Some(Paint::Radial {
                center,
                stops: stops(&parts)?,
            });
        }
        if let Some(color) = color(layer) {
            return Some(Paint::Solid(color));
        }
    }
    None
}

/// Gradient stops, those without a position spread evenly between those with one.
fn stops(parts: &[&str]) -> Option<Vec<(f32, Color)>> {
    let mut out: Vec<(Option<f32>, Color)> = Vec::new();
    for part in parts {
        let words = split_top(part.trim(), ' ');
        let color = color(words.first()?)?;
        let at = words
            .get(1)
            .and_then(|w| w.strip_suffix('%'))
            .and_then(|p| p.parse::<f32>().ok())
            .map(|p| p / 100.);
        out.push((at, color));
    }
    if out.len() < 2 {
        return None;
    }
    let last = out.len() - 1;
    out[0].0.get_or_insert(0.);
    out[last].0.get_or_insert(1.);
    let mut i = 0;
    while i < last {
        let from = i;
        i += 1;
        while out[i].0.is_none() {
            i += 1;
        }
        let (a, b) = (out[from].0.unwrap(), out[i].0.unwrap());
        for (k, j) in (from + 1..i).enumerate() {
            out[j].0 = Some(a + (b - a) * (k + 1) as f32 / (i - from) as f32);
        }
    }
    Some(out.into_iter().map(|(at, c)| (at.unwrap(), c)).collect())
}

fn shadow(text: &str) -> Option<Shadow> {
    let mut inset = false;
    let mut lengths = Vec::new();
    let mut color_seen = None;
    for word in split_top(text.trim(), ' ')
        .into_iter()
        .filter(|w| !w.is_empty())
    {
        if word == "inset" {
            inset = true;
        } else if let Some(n) = length(word) {
            lengths.push(n);
        } else {
            color_seen = color(word);
        }
    }
    if lengths.len() < 2 {
        return None;
    }
    Some(Shadow {
        inset,
        x: lengths[0],
        y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.),
        spread: lengths.get(3).copied().unwrap_or(0.),
        color: color_seen.unwrap_or(Color([0, 0, 0, 255])),
    })
}

fn length(word: &str) -> Option<f32> {
    let n = word.strip_suffix("px").unwrap_or(word);
    if n == word && word != "0" {
        return None;
    }
    n.parse().ok()
}

fn color(text: &str) -> Option<Color> {
    let parsed = csscolorparser::parse(text.trim()).ok()?;
    Some(Color(parsed.to_rgba8()))
}

/// The arguments of `name(…)` if `text` is that call.
fn function<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.strip_prefix(name)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')
}

fn declarations(body: &str) -> Vec<(String, String)> {
    split_top(body, ';')
        .into_iter()
        .filter_map(|d| {
            let (property, value) = d.split_once(':')?;
            Some((
                property.trim().to_ascii_lowercase(),
                value.trim().to_owned(),
            ))
        })
        .collect()
}

/// `text` split at `sep` outside quotes and brackets.
fn split_top(text: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None, 0);
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out.into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

/// The first of `stops` outside quotes and brackets.
fn top_level(text: &str, stops: &[char]) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, None);
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, c) if depth == 0 && stops.contains(&c) => return Some(i),
            _ => {}
        }
    }
    None
}

/// Where the `}` closing the `{` at `open` is.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, None);
    for (i, c) in text[open..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..]
            .find("*/")
            .map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = r#"
        /* a comment { with braces } */
        @define-color accent_bg_color #1a7fe0;
        window:not(.scene-on) .baude-frame { background-image: url("data:image/png;base64,AA;BB"); }
        .sidebar-top { padding: 6px; background-image: linear-gradient(180deg, rgba(255,255,255,0.90) 0%,
            rgba(255,255,255,0.74) 45%, #e8f7ff 100%); border: 1px solid rgba(255,255,255,0.95);
            border-radius: 20px; box-shadow: inset 0 1px rgba(255,255,255,1), 0 4px 16px rgba(6,61,112,0.16); }
        button:not(.flat):not(.circular) { background-image: linear-gradient(#ffffff, #d9eff9); color: #0b2a57; }
        button.suggested-action:not(.flat) { color: #ffffff; }
        headerbar { color: #0b2a57; }
        window.scene-on .baude-frame headerbar { background: none; color: white; }
        .baude-sidebar list.navigation-sidebar > row.chat-row:selected { border-color: rgba(255,255,255,0.95); }
        button.circular:not(.flat) { background-image: radial-gradient(circle at 50% 75%, #c4ecff 0%, #2f8fe0 100%); }
    "#;

    const WINDOW: Node = Node::new("window", &["background", "scene-on"]);
    const FRAME: Node = Node::new("box", &["baude-frame"]);

    #[test]
    fn rules_match_baudes_widgets_and_cascade_by_specificity() {
        let sheet = Stylesheet::parse(CSS);
        let top = sheet.style(&[
            WINDOW,
            FRAME,
            Node::new("box", &["baude-sidebar"]),
            Node::new("box", &["sidebar-top"]),
        ]);
        assert_eq!(top.radius, Some(20.));
        assert_eq!(top.border_width, Some(1.));
        assert_eq!(top.border_color, Some(Color([255, 255, 255, 242])));
        let Some(Some(Paint::Linear { angle, stops })) = &top.background else {
            panic!("{top:?}")
        };
        assert_eq!((*angle, stops.len(), stops[1].0), (180., 3, 0.45));
        let shadows = top.shadows.as_ref().unwrap();
        assert!(shadows[0].inset && !shadows[1].inset);
        assert_eq!((shadows[1].y, shadows[1].blur), (4., 16.));

        // (the frame's picture is only where the scene isn't drawn)
        assert!(sheet.style(&[WINDOW, FRAME]).is_empty());

        // (a header over the scene: the more specific rule wins whatever its order)
        let header = sheet.style(&[WINDOW, FRAME, Node::new("headerbar", &[])]);
        assert_eq!(header.background, Some(None));
        assert_eq!(header.color, Some(Color([255, 255, 255, 255])));

        let button = |classes: &'static [&'static str]| {
            sheet.style(&[
                WINDOW,
                FRAME,
                Node::new("headerbar", &[]),
                Node::new("button", classes),
            ])
        };
        assert_eq!(button(&[]).color, Some(Color([0x0b, 0x2a, 0x57, 255])));
        assert!(button(&["flat"]).background.is_none());
        assert_eq!(
            button(&["suggested-action"]).color,
            Some(Color([255, 255, 255, 255]))
        );
        let Some(Some(Paint::Radial { center, .. })) = button(&["circular"]).background else {
            panic!()
        };
        assert_eq!(center, (0.5, 0.75));

        let row = [
            WINDOW,
            Node::new("box", &["baude-sidebar"]),
            Node::new("list", &["navigation-sidebar"]),
            Node::new("row", &["chat-row"]),
        ];
        assert!(sheet.style(&row).border_color.is_none());
        let mut selected = row;
        selected[3] = selected[3].with_states(&["selected"]);
        assert!(sheet.style(&selected).border_color.is_some());
        // (`>`: the row's parent, not any ancestor)
        let mut nested = selected.to_vec();
        nested.insert(3, Node::new("box", &[]));
        assert!(sheet.style(&nested).border_color.is_none());
    }

    #[test]
    fn stops_without_positions_are_spread() {
        let Some(Paint::Linear { stops, .. }) = paint("linear-gradient(to top, red, lime, blue)")
        else {
            panic!()
        };
        assert_eq!(stops.iter().map(|s| s.0).collect::<Vec<_>>(), [0., 0.5, 1.]);
    }
}
