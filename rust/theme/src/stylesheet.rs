//! A package's own theme.css, read for the renderers that aren't GTK (the GPUI frontend): its rules matched against
//! a path of Baude's widgets (GTK's node names, style classes and states), the cascade by
//! specificity and order, and what they paint (background colour under gradient layers, borders, corners, text
//! colour, shadows, opacity) as values. servo's cssparser tokenises and splits rules and declarations; its selectors
//! crate parses, matches and weighs the selectors. GTK's own colour syntax (`@define-color`, `@name`, `shade()`,
//! `alpha()`, `mix()`, `lighter()`, `darker()`) is resolved here, against the theme's palette.

use std::collections::BTreeMap;
use std::fmt;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, ToCss, Token,
};
use selectors::{
    OpaqueElement, SelectorList,
    attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint},
    bloom::BloomFilter,
    context::{
        MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, QuirksMode,
        SelectorCaches,
    },
    matching::{ElementSelectorFlags, matches_selector},
    parser::{ParseRelative, Selector, SelectorParseErrorKind},
};

use crate::{Color, Mode, Theme};

/// One widget on the path to the one styled: its GTK node name (`window`, `box`, `row`, `button`…), its style
/// classes, its states (`hover`, `selected`, `checked`, `active`, `backdrop`…), and whether it's its parent's first
/// and last child (`:first-child`, `:last-child`; an only child by default).
#[derive(Clone, Copy, Debug)]
pub struct Node<'a> {
    pub name: &'a str,
    pub classes: &'a [&'a str],
    pub states: &'a [&'a str],
    pub first: bool,
    pub last: bool,
}

impl<'a> Node<'a> {
    pub const fn new(name: &'a str, classes: &'a [&'a str]) -> Self {
        Self {
            name,
            classes,
            states: &[],
            first: true,
            last: true,
        }
    }

    pub const fn with_states(self, states: &'a [&'a str]) -> Self {
        Self { states, ..self }
    }

    /// Its place among its siblings.
    pub const fn at(self, first: bool, last: bool) -> Self {
        Self {
            first,
            last,
            ..self
        }
    }
}

/// What the matching rules paint, cascaded. A field's None: no rule said (the renderer's own look stands).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    /// Painted under the image layers.
    pub background_color: Option<Color>,
    /// The gradient and picture layers, the top one first; Some(empty): `background-image: none`.
    pub background_image: Option<Vec<Paint>>,
    /// Each layer's size and place (repeated over the layers, as CSS repeats them); Some(empty): the defaults.
    pub background_size: Option<Vec<(Span, Span)>>,
    pub background_position: Option<Vec<(Place, Place)>>,
    pub border_width: Option<f32>,
    /// Top, right, bottom, left.
    pub border_color: Option<[Color; 4]>,
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radius: Option<[f32; 4]>,
    pub color: Option<Color>,
    /// Some(empty): `box-shadow: none`.
    pub shadows: Option<Vec<Shadow>>,
    pub opacity: Option<f32>,
}

impl Style {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it paints a background of its own (a colour or a gradient), or clears one.
    pub fn has_background(&self) -> bool {
        self.background_color.is_some() || self.background_image.is_some()
    }

    /// What `over` changes on this one: the fields `over` sets that differ.
    pub fn changed_by(&self, over: &Style) -> Style {
        fn pick<T: Clone + PartialEq>(base: &Option<T>, over: &Option<T>) -> Option<T> {
            over.clone().filter(|value| base.as_ref() != Some(value))
        }
        Style {
            background_color: pick(&self.background_color, &over.background_color),
            background_image: pick(&self.background_image, &over.background_image),
            background_size: pick(&self.background_size, &over.background_size),
            background_position: pick(&self.background_position, &over.background_position),
            border_width: pick(&self.border_width, &over.border_width),
            border_color: pick(&self.border_color, &over.border_color),
            radius: pick(&self.radius, &over.radius),
            color: pick(&self.color, &over.color),
            shadows: pick(&self.shadows, &over.shadows),
            opacity: pick(&self.opacity, &over.opacity),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// CSS's angle in degrees (180: top to bottom; a corner keyword's as on a square box), its stops at 0..1.
    Linear {
        angle: f32,
        stops: Vec<(f32, Color)>,
    },
    Picture(Picture),
    /// About `center` (0..1 of the box), out to `extent`.
    Radial {
        center: (f32, f32),
        extent: Extent,
        stops: Vec<(f32, Color)>,
    },
}

/// A picture a layer paints: a `data:` URL's bytes (GTK's `-gtk-scaled()`'s first, its 1× one).
#[derive(Clone)]
pub struct Picture {
    pub bytes: std::sync::Arc<[u8]>,
    /// The bytes' CRC (what tells pictures apart).
    pub key: u32,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({:08x}, {} bytes)", self.key, self.bytes.len())
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.bytes.len() == other.bytes.len()
    }
}

/// A layer's size along one side: its picture's own, px, or a part of the box less px (`calc(100% - 40px)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Span {
    Auto,
    Px(f32),
    Part { of: f32, less: f32 },
}

/// Where a layer sits along one side: px from the start or the end, centred, or at a part of the room left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Start(f32),
    End(f32),
    Center,
    Part(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Extent {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    FarthestCorner,
    /// A length in px.
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    /// None: the text colour (`currentColor`).
    pub color: Option<Color>,
}

#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    rules: Vec<Rule>,
    names: Names,
}

#[derive(Clone, Debug)]
struct Rule {
    selector: Selector<Gtk>,
    declarations: std::rc::Rc<Vec<Declaration>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Declaration {
    BackgroundColor(Color),
    BackgroundImage(Vec<Paint>),
    BackgroundSize(Vec<(Span, Span)>),
    BackgroundPosition(Vec<(Place, Place)>),
    BorderWidth(f32),
    BorderColor([Color; 4]),
    Radius([Option<f32>; 4]),
    Color(Color),
    Shadows(Vec<Shadow>),
    Opacity(f32),
}

/// GTK's named colours, as @define-color and the palette name them.
pub type Names = BTreeMap<String, Color>;

impl Stylesheet {
    /// The theme's stylesheet in `mode`: its palette's colours named as GTK names them (`window_bg_color`,
    /// `baude_raised`…), then its `gtk_stylesheet` (the palette's overrides and the package's theme.css).
    pub fn of_theme(theme: &Theme, mode: Mode) -> Self {
        Self::of_theme_picked(theme, mode, &std::collections::BTreeMap::new())
    }

    /// The theme's stylesheet with its options' picked choices' CSS after its theme.css (picked: settings.json's
    /// theme_options for this theme, {option id: choice id}; an option not in it, its default).
    pub fn of_theme_picked(theme: &Theme, mode: Mode, picked: &std::collections::BTreeMap<String, String>) -> Self {
        let mut names = Names::new();
        for (path, color) in &theme.palette(mode).colors {
            match path.split_once('.') {
                Some(("libadwaita", name)) => names.insert(name.to_owned(), *color),
                Some((group, name)) => names.insert(format!("{group}_{name}"), *color),
                None => names.insert(path.clone(), *color),
            };
        }
        let mut css = theme.gtk_stylesheet(mode);
        css.push_str(&theme.option_css(picked));
        Self::parse_with(&css, names)
    }

    /// `css` with no colours named but its own.
    pub fn parse(css: &str) -> Self {
        Self::parse_with(css, Names::new())
    }

    pub fn parse_with(css: &str, names: Names) -> Self {
        let mut parser = Parser::new(css);
        let mut top = Top {
            names,
            rules: Vec::new(),
        };
        for _ in StyleSheetParser::new(&mut parser, &mut top) {}
        Self { rules: top.rules, names: top.names }
    }

    /// A colour by the name its CSS or its palette gives it (`terminal_bg_color`).
    pub fn color(&self, name: &str) -> Option<Color> {
        self.names.get(name).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The style of the last node of `path` (the window first), as the cascade leaves it.
    pub fn style(&self, path: &[Node<'_>]) -> Style {
        let Some(index) = path.len().checked_sub(1) else {
            return Style::default();
        };
        let element = At {
            path,
            index,
            sibling: None,
        };
        let mut caches = SelectorCaches::default();
        let mut context = MatchingContext::new(
            MatchingMode::Normal,
            None,
            &mut caches,
            QuirksMode::NoQuirks,
            NeedsSelectorFlags::No,
            MatchingForInvalidation::No,
        );
        let mut matched: Vec<(u32, usize, &Rule)> = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| matches_selector(&rule.selector, 0, None, element, &mut context))
            .map(|(order, rule)| (rule.selector.specificity(), order, rule))
            .collect();
        matched.sort_by_key(|(specificity, order, _)| (*specificity, *order));
        let mut style = Style::default();
        for (_, _, rule) in matched {
            for declaration in rule.declarations.iter() {
                declaration.apply(&mut style);
            }
        }
        style
    }
}

impl Declaration {
    fn apply(&self, style: &mut Style) {
        match self {
            Self::BackgroundColor(color) => style.background_color = Some(*color),
            Self::BackgroundImage(layers) => style.background_image = Some(layers.clone()),
            Self::BackgroundSize(sizes) => style.background_size = Some(sizes.clone()),
            Self::BackgroundPosition(places) => style.background_position = Some(places.clone()),
            Self::BorderWidth(width) => style.border_width = Some(*width),
            Self::BorderColor(color) => style.border_color = Some(*color),
            Self::Radius(corners) => {
                let mut radius = style.radius.unwrap_or_default();
                for (to, from) in radius.iter_mut().zip(corners) {
                    if let Some(from) = from {
                        *to = *from;
                    }
                }
                style.radius = Some(radius);
            }
            Self::Color(color) => style.color = Some(*color),
            Self::Shadows(shadows) => style.shadows = Some(shadows.clone()),
            Self::Opacity(opacity) => style.opacity = Some(*opacity),
        }
    }
}

// ----- rules and declarations (cssparser) -----

type Error = ParseError<SelectorParseErrorKind>;

struct Top {
    names: Names,
    rules: Vec<Rule>,
}

impl<'i> AtRuleParser<'i> for Top {
    type Prelude = ();
    type AtRule = ();
    type Error = SelectorParseErrorKind;

    /// `@define-color name <colour>;` (its colour resolved now, as GTK does, so later ones may use it); every
    /// other @-rule is passed over.
    fn parse_prelude(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i>) -> Result<(), Error> {
        if !name.eq_ignore_ascii_case("define-color") {
            return Err(ParseError::from_basic_kind(
                cssparser::BasicParseErrorKind::AtRuleInvalid,
            ));
        }
        let key = input.expect_ident()?.to_string();
        let color = color(input, &self.names)?;
        input.expect_exhausted()?;
        self.names.insert(key, color);
        Ok(())
    }

    fn rule_without_block(&mut self, _: (), _: &ParserState) -> Result<(), ()> {
        Ok(())
    }
}

impl<'i> QualifiedRuleParser<'i> for Top {
    type Prelude = SelectorList<Gtk>;
    type QualifiedRule = ();
    type Error = SelectorParseErrorKind;

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, Error> {
        SelectorList::parse(&GtkSelectors, input, ParseRelative::No)
    }

    fn parse_block(
        &mut self,
        selectors: Self::Prelude,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), Error> {
        let mut body = Body { names: &self.names };
        let mut declarations = Vec::new();
        for parsed in RuleBodyParser::new(input, &mut body).flatten() {
            declarations.extend(parsed);
        }
        let declarations = std::rc::Rc::new(declarations);
        for selector in selectors.slice() {
            self.rules.push(Rule {
                selector: selector.clone(),
                declarations: declarations.clone(),
            });
        }
        Ok(())
    }
}

struct Body<'n> {
    names: &'n Names,
}

impl<'i> DeclarationParser<'i> for Body<'_> {
    type Declaration = Vec<Declaration>;
    type Error = SelectorParseErrorKind;

    /// One declaration; one that can't be read (a colour that isn't named, a value not understood) is dropped alone.
    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _: &ParserState,
    ) -> Result<Vec<Declaration>, Error> {
        let names = self.names;
        let out = match &*name.to_ascii_lowercase() {
            "background" => background(input, names)?,
            "background-color" => vec![Declaration::BackgroundColor(color(input, names)?)],
            "background-image" => vec![Declaration::BackgroundImage(layers(input, names)?)],
            "background-size" => vec![Declaration::BackgroundSize(
                input.parse_comma_separated(background_size)?,
            )],
            "background-position" => vec![Declaration::BackgroundPosition(
                input.parse_comma_separated(background_position)?,
            )],
            "border" => border(input, names)?,
            "border-width" => vec![Declaration::BorderWidth(sides(input, length)?)],
            "border-color" => vec![Declaration::BorderColor(four(input, |i| color(i, names))?)],
            "border-style" => {
                match sides(input, |i| Ok(i.expect_ident()?.to_ascii_lowercase()))?.as_str() {
                    "none" | "hidden" => vec![Declaration::BorderWidth(0.)],
                    _ => Vec::new(),
                }
            }
            "border-radius" => vec![Declaration::Radius(radius(input)?.map(Some))],
            corner @ ("border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius") => {
                let at = [
                    "border-top-left-radius",
                    "border-top-right-radius",
                    "border-bottom-right-radius",
                    "border-bottom-left-radius",
                ]
                .iter()
                .position(|c| *c == corner)
                .unwrap_or(0);
                let value = corner_length(input)?;
                let _ = input.try_parse(corner_length);
                let mut corners = [None; 4];
                corners[at] = Some(value);
                vec![Declaration::Radius(corners)]
            }
            "color" => vec![Declaration::Color(color(input, names)?)],
            "opacity" => vec![Declaration::Opacity(match input.next()? {
                Token::Number { value, .. } => value.clamp(0., 1.),
                Token::Percentage { unit_value, .. } => unit_value.clamp(0., 1.),
                _ => return Err(ParseError::unexpected_token()),
            })],
            "box-shadow" => vec![Declaration::Shadows(shadows(input, names)?)],
            _ => Vec::new(),
        };
        let _ = input.try_parse(cssparser::parse_important);
        if out.is_empty() {
            // (a property not drawn here: its value isn't read)
            while input.next().is_ok() {}
        }
        input.expect_exhausted()?;
        Ok(out)
    }
}

impl<'i> AtRuleParser<'i> for Body<'_> {
    type Prelude = ();
    type AtRule = Vec<Declaration>;
    type Error = SelectorParseErrorKind;
}

impl<'i> QualifiedRuleParser<'i> for Body<'_> {
    type Prelude = ();
    type QualifiedRule = Vec<Declaration>;
    type Error = SelectorParseErrorKind;
}

impl<'i> RuleBodyItemParser<'i, Vec<Declaration>, SelectorParseErrorKind> for Body<'_> {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

// ----- values -----

/// A GTK colour: a named one (`@name`), GTK's `shade()`, `alpha()`, `mix()`, `lighter()`, `darker()`, or a CSS
/// colour (csscolorparser reads it: names, hex, `rgb()`/`rgba()`, `hsl()`…).
fn color<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Color, Error> {
    let start = input.state();
    let token = input.next()?.clone();
    match &token {
        Token::AtKeyword(name) => {
            return names
                .get(&**name)
                .copied()
                .ok_or_else(|| ParseError::unexpected_token());
        }
        Token::Function(name) => {
            let gtk = match &*name.to_ascii_lowercase() {
                "shade" => Some(GtkFn::Shade),
                "alpha" => Some(GtkFn::Alpha),
                "mix" => Some(GtkFn::Mix),
                "lighter" => Some(GtkFn::Lighter),
                "darker" => Some(GtkFn::Darker),
                _ => None,
            };
            if let Some(gtk) = gtk {
                return input.parse_nested_block(|args| gtk_color(gtk, args, names));
            }
            input.parse_nested_block(|args| {
                while args.next().is_ok() {}
                Ok::<_, Error>(())
            })?;
        }
        _ => {}
    }
    let text = input.slice_from(start.position());
    csscolorparser::parse(text.trim())
        .map(|parsed| Color(parsed.to_rgba8()))
        .map_err(|_| ParseError::unexpected_token())
}

enum GtkFn {
    Shade,
    Alpha,
    Mix,
    Lighter,
    Darker,
}

fn gtk_color<'i>(gtk: GtkFn, args: &mut Parser<'i>, names: &Names) -> Result<Color, Error> {
    let first = color(args, names)?;
    let out = match gtk {
        GtkFn::Lighter => shade(first, 1.3),
        GtkFn::Darker => shade(first, 0.7),
        GtkFn::Shade => {
            args.expect_comma()?;
            shade(first, args.expect_number()?)
        }
        GtkFn::Alpha => {
            args.expect_comma()?;
            let factor = args.expect_number()?;
            let Color([r, g, b, a]) = first;
            Color([
                r,
                g,
                b,
                (f32::from(a) * factor).round().clamp(0., 255.) as u8,
            ])
        }
        GtkFn::Mix => {
            args.expect_comma()?;
            let second = color(args, names)?;
            args.expect_comma()?;
            let factor = args.expect_number()?.clamp(0., 1.);
            let (Color(a), Color(b)) = (first, second);
            Color(std::array::from_fn(|i| {
                (f32::from(a[i]) * (1. - factor) + f32::from(b[i]) * factor).round() as u8
            }))
        }
    };
    args.expect_exhausted()?;
    Ok(out)
}

/// GTK's shade(): lightness and saturation (HLS) scaled by `factor`, each kept in 0..1.
fn shade(Color([r, g, b, a]): Color, factor: f32) -> Color {
    let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let mut l = (max + min) / 2.;
    let mut s = if max == min {
        0.
    } else if l <= 0.5 {
        (max - min) / (max + min)
    } else {
        (max - min) / (2. - max - min)
    };
    let h = if max == min {
        0.
    } else if max == r {
        60. * (((g - b) / (max - min)).rem_euclid(6.))
    } else if max == g {
        60. * ((b - r) / (max - min) + 2.)
    } else {
        60. * ((r - g) / (max - min) + 4.)
    };
    l = (l * factor).clamp(0., 1.);
    s = (s * factor).clamp(0., 1.);
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - ((h / 60.).rem_euclid(2.) - 1.).abs());
    let m = l - c / 2.;
    let (r, g, b) = match (h / 60.) as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let byte = |v: f32| ((v + m) * 255.).round().clamp(0., 255.) as u8;
    Color([byte(r), byte(g), byte(b), a])
}

/// A length in px (`0` bare); GTK's sizes `thin`, `medium`, `thick` too.
fn length<'i>(input: &mut Parser<'i>) -> Result<f32, Error> {
    let token = input.next()?.clone();
    match &token {
        Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => Ok(*value),
        Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("pt") => {
            Ok(*value * 4. / 3.)
        }
        Token::Number { value, .. } if *value == 0. => Ok(0.),
        Token::Ident(word) => match &*word.to_ascii_lowercase() {
            "thin" => Ok(1.),
            "medium" => Ok(3.),
            "thick" => Ok(5.),
            _ => Err(ParseError::unexpected_token()),
        },
        _ => Err(ParseError::unexpected_token()),
    }
}

/// A corner's radius: a length, or a percentage of the box (50% and over: a pill, as far as it'll round).
fn corner_length<'i>(input: &mut Parser<'i>) -> Result<f32, Error> {
    if let Ok(percent) = input.try_parse(|i| -> Result<f32, Error> {
        match i.next()? {
            Token::Percentage { unit_value, .. } => Ok(*unit_value),
            _ => Err(ParseError::unexpected_token()),
        }
    }) {
        return Ok(if percent >= 0.5 { 9999. } else { percent * 64. });
    }
    length(input)
}

/// `border-radius`: one to four corners (CSS's order and repetition); an elliptical `/ …` part is passed over.
fn radius<'i>(input: &mut Parser<'i>) -> Result<[f32; 4], Error> {
    let mut values = Vec::new();
    while let Ok(value) = input.try_parse(corner_length) {
        values.push(value);
    }
    if input.try_parse(|i| i.expect_delim('/')).is_ok() {
        while input.try_parse(corner_length).is_ok() {}
    }
    Ok(match values[..] {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return Err(ParseError::unexpected_token()),
    })
}

/// A 1–4 side value (`border-width`): the top's, as one width is drawn all round.
fn sides<'i, T>(
    input: &mut Parser<'i>,
    mut one: impl FnMut(&mut Parser<'i>) -> Result<T, Error>,
) -> Result<T, Error> {
    let first = one(input)?;
    for _ in 0..3 {
        if input.try_parse(&mut one).is_err() {
            break;
        }
    }
    Ok(first)
}

/// A 1–4 side value per side (top, right, bottom, left), repeated as CSS repeats it.
fn four<'i, T: Copy>(
    input: &mut Parser<'i>,
    mut one: impl FnMut(&mut Parser<'i>) -> Result<T, Error>,
) -> Result<[T; 4], Error> {
    let mut values = vec![one(input)?];
    while values.len() < 4 {
        match input.try_parse(&mut one) {
            Ok(value) => values.push(value),
            Err(_) => break,
        }
    }
    Ok(match values[..] {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => unreachable!(),
    })
}

fn border<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Vec<Declaration>, Error> {
    let mut out = Vec::new();
    let mut width = None;
    let mut none = false;
    while !input.is_exhausted() {
        if input.try_parse(cssparser::parse_important).is_ok() {
            break;
        }
        if let Ok(w) = input.try_parse(length) {
            width = Some(w);
        } else if let Ok(c) = input.try_parse(|i| color(i, names)) {
            out.push(Declaration::BorderColor([c; 4]));
        } else {
            let style = input.expect_ident()?.to_ascii_lowercase();
            none |= style == "none" || style == "hidden";
        }
    }
    // (GTK's initial width is medium, its style none: a border names its style to show)
    out.push(Declaration::BorderWidth(if none {
        0.
    } else {
        width.unwrap_or(3.)
    }));
    Ok(out)
}

/// `background`: its colour (the last layer's) and its gradient layers; positions, sizes, repeats and pictures
/// are passed over. Unset parts reset, as the shorthand does.
fn background<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Vec<Declaration>, Error> {
    let mut color_seen = None;
    let mut paints = Vec::new();
    input.parse_comma_separated(|layer| {
        while !layer.is_exhausted() {
            if layer.try_parse(cssparser::parse_important).is_ok() {
                break;
            }
            if let Ok(paint) = layer.try_parse(|i| gradient(i, names)) {
                paints.push(paint);
            } else if let Ok(found) = layer.try_parse(picture) {
                paints.extend(found);
            } else if let Ok(c) = layer.try_parse(|i| color(i, names)) {
                color_seen = Some(c);
            } else {
                layer.next()?;
            }
        }
        Ok::<_, Error>(())
    })?;
    Ok(vec![
        Declaration::BackgroundColor(color_seen.unwrap_or(Color([0, 0, 0, 0]))),
        Declaration::BackgroundImage(paints),
        Declaration::BackgroundSize(Vec::new()),
        Declaration::BackgroundPosition(Vec::new()),
    ])
}

/// `background-image`: its layers, the top first: gradients, and pictures (`data:` URLs, GTK's `-gtk-scaled()`);
/// `none`, and other pictures (files, icons), paint nothing here.
fn layers<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Vec<Paint>, Error> {
    let layers = input.parse_comma_separated(|layer| {
        if let Ok(paint) = layer.try_parse(|i| gradient(i, names)) {
            return Ok(Some(paint));
        }
        if let Ok(found) = layer.try_parse(picture) {
            return Ok(found);
        }
        let token = layer.next()?.clone();
        match &token {
            Token::Ident(word) if word.eq_ignore_ascii_case("none") => Ok(None),
            Token::Function(name)
                if matches!(
                    &*name.to_ascii_lowercase(),
                    "-gtk-icontheme" | "image" | "cross-fade"
                ) =>
            {
                layer.parse_nested_block(|args| {
                    while args.next().is_ok() {}
                    Ok::<_, Error>(())
                })?;
                Ok(None)
            }
            _ => Err(ParseError::unexpected_token()),
        }
    })?;
    Ok(layers.into_iter().flatten().collect())
}

/// A picture: `url(…)` or GTK's `-gtk-scaled(url(1×), url(2×)…)` (its first); Some where it's a `data:` URL.
fn picture<'i>(input: &mut Parser<'i>) -> Result<Option<Paint>, Error> {
    let token = input.next()?.clone();
    match &token {
        Token::UnquotedUrl(url) => Ok(data_url(url)),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => {
            input.parse_nested_block(|args| {
                let url = args.expect_string()?.clone();
                Ok::<_, Error>(data_url(&url))
            })
        }
        Token::Function(name) if name.eq_ignore_ascii_case("-gtk-scaled") => input
            .parse_nested_block(|args| {
                let first = picture(args)?;
                while args.next().is_ok() {}
                Ok::<_, Error>(first)
            }),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// A `data:…;base64,…` URL's bytes as a picture.
fn data_url(url: &str) -> Option<Paint> {
    use base64::Engine as _;
    let (head, payload) = url.strip_prefix("data:")?.split_once(',')?;
    if !head.ends_with(";base64") {
        return None;
    }
    let payload: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()?;
    Some(Paint::Picture(Picture {
        key: crc32fast::hash(&bytes),
        bytes: bytes.into(),
    }))
}

/// One layer's `background-size`: one or two spans (`cover`/`contain`: the box).
fn background_size<'i>(input: &mut Parser<'i>) -> Result<(Span, Span), Error> {
    if let Ok(word) = input.try_parse(|i| i.expect_ident_cloned()) {
        match &*word.to_ascii_lowercase() {
            "cover" | "contain" => {
                let all = Span::Part { of: 1., less: 0. };
                return Ok((all, all));
            }
            "auto" => {
                let y = input.try_parse(span).unwrap_or(Span::Auto);
                return Ok((Span::Auto, y));
            }
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    let x = span(input)?;
    let y = input.try_parse(span).unwrap_or(Span::Auto);
    Ok((x, y))
}

fn span<'i>(input: &mut Parser<'i>) -> Result<Span, Error> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Ok(Span::Auto);
    }
    if let Ok(px) = input.try_parse(length) {
        return Ok(Span::Px(px));
    }
    let token = input.next()?.clone();
    match &token {
        Token::Percentage { unit_value, .. } => Ok(Span::Part {
            of: *unit_value,
            less: 0.,
        }),
        Token::Function(name) if name.eq_ignore_ascii_case("calc") => {
            input.parse_nested_block(|args| {
                let of = match args.next()? {
                    Token::Percentage { unit_value, .. } => *unit_value,
                    _ => return Err(ParseError::unexpected_token()),
                };
                let sign = if args.try_parse(|i| i.expect_delim('-')).is_ok() {
                    1.
                } else if args.try_parse(|i| i.expect_delim('+')).is_ok() {
                    -1.
                } else {
                    // (`100% -40px`: the sign on the number)
                    -1.
                };
                let less = sign * length(args)?;
                args.expect_exhausted()?;
                Ok(Span::Part { of, less })
            })
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

/// One layer's `background-position`: keywords, px or percentages (one value centres the other side).
fn background_position<'i>(input: &mut Parser<'i>) -> Result<(Place, Place), Error> {
    let (mut x, mut y) = (None, None);
    let mut loose = Vec::new();
    while let Ok(token) = input.try_parse(|i| i.next().cloned()) {
        match &token {
            Token::Ident(word) => match &*word.to_ascii_lowercase() {
                "left" => x = Some(Place::Start(0.)),
                "right" => x = Some(Place::End(0.)),
                "top" => y = Some(Place::Start(0.)),
                "bottom" => y = Some(Place::End(0.)),
                "center" => loose.push(Place::Center),
                _ => return Err(ParseError::unexpected_token()),
            },
            Token::Percentage { unit_value, .. } => loose.push(Place::Part(*unit_value)),
            Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => {
                loose.push(Place::Start(*value))
            }
            Token::Number { value, .. } if *value == 0. => loose.push(Place::Start(0.)),
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    let mut loose = loose.into_iter();
    let x = x.or_else(|| loose.next()).unwrap_or(Place::Center);
    let y = y.or_else(|| loose.next()).unwrap_or(Place::Center);
    Ok((x, y))
}

fn gradient<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Paint, Error> {
    let name = input.expect_function()?.to_ascii_lowercase();
    match name.as_str() {
        "linear-gradient" => input.parse_nested_block(|args| {
            let angle = args
                .try_parse(|i| {
                    let a = angle(i)?;
                    i.expect_comma()?;
                    Ok::<_, Error>(a)
                })
                .or_else(|_| {
                    args.try_parse(|i| {
                        i.expect_ident_matching("to")?;
                        let mut x = 0.;
                        let mut y = 0.;
                        while let Ok(word) = i.try_parse(|i| i.expect_ident_cloned()) {
                            match &*word.to_ascii_lowercase() {
                                "top" => y = -1.,
                                "bottom" => y = 1.,
                                "left" => x = -1.,
                                "right" => x = 1.,
                                _ => return Err(ParseError::unexpected_token()),
                            }
                        }
                        i.expect_comma()?;
                        // (towards that side or corner, 0 up, clockwise)
                        Ok::<_, Error>((f32::atan2(x, -y).to_degrees() + 360.) % 360.)
                    })
                })
                .unwrap_or(180.);
            Ok(Paint::Linear {
                angle,
                stops: stops(args, names)?,
            })
        }),
        "radial-gradient" => input.parse_nested_block(|args| {
            let (center, extent) = args
                .try_parse(|i| {
                    let mut center = (0.5, 0.5);
                    let mut extent = Extent::FarthestCorner;
                    let mut any = false;
                    loop {
                        if let Ok(word) = i.try_parse(|i| i.expect_ident_cloned()) {
                            any = true;
                            match &*word.to_ascii_lowercase() {
                                "circle" | "ellipse" => {}
                                "closest-side" => extent = Extent::ClosestSide,
                                "closest-corner" => extent = Extent::ClosestCorner,
                                "farthest-side" => extent = Extent::FarthestSide,
                                "farthest-corner" => extent = Extent::FarthestCorner,
                                "at" => center = position(i)?,
                                _ => return Err(ParseError::unexpected_token()),
                            }
                        } else if let Ok(px) = i.try_parse(length) {
                            any = true;
                            extent = Extent::Px(px);
                        } else {
                            break;
                        }
                    }
                    if !any {
                        return Err(ParseError::unexpected_token());
                    }
                    i.expect_comma()?;
                    Ok::<_, Error>((center, extent))
                })
                .unwrap_or(((0.5, 0.5), Extent::FarthestCorner));
            Ok(Paint::Radial {
                center,
                extent,
                stops: stops(args, names)?,
            })
        }),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn angle<'i>(input: &mut Parser<'i>) -> Result<f32, Error> {
    let token = input.next()?.clone();
    if let Token::Dimension { value, unit, .. } = &token {
        let degrees = match &*unit.to_ascii_lowercase() {
            "deg" => Some(*value),
            "grad" => Some(*value * 0.9),
            "rad" => Some(value.to_degrees()),
            "turn" => Some(*value * 360.),
            _ => None,
        };
        if let Some(degrees) = degrees {
            return Ok(degrees);
        }
    }
    Err(ParseError::unexpected_token())
}

/// `at <x> <y>`: keywords or percentages (0..1 of the box); one value centres the other.
fn position<'i>(input: &mut Parser<'i>) -> Result<(f32, f32), Error> {
    let mut x = None;
    let mut y = None;
    let mut loose = Vec::new();
    for _ in 0..2 {
        let Ok(token) = input.try_parse(|i| -> Result<Token<'i>, Error> {
            match i.next()? {
                Token::Comma => Err(ParseError::unexpected_token()),
                token => Ok(token.clone()),
            }
        }) else {
            break;
        };
        match &token {
            Token::Ident(word) => match &*word.to_ascii_lowercase() {
                "left" => x = Some(0.),
                "right" => x = Some(1.),
                "top" => y = Some(0.),
                "bottom" => y = Some(1.),
                "center" => loose.push(0.5),
                _ => return Err(ParseError::unexpected_token()),
            },
            Token::Percentage { unit_value, .. } => loose.push(*unit_value),
            _ => loose.push(0.5),
        }
    }
    let mut loose = loose.into_iter();
    let x = x.or_else(|| loose.next()).unwrap_or(0.5);
    let y = y.or_else(|| loose.next()).unwrap_or(0.5);
    Ok((x, y))
}

/// Gradient stops (a stop with two positions is two), those without a position spread evenly between those with
/// one, and none before the one before it.
fn stops<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Vec<(f32, Color)>, Error> {
    let mut out: Vec<(Option<f32>, Color)> = Vec::new();
    for stop in input.parse_comma_separated(|stop| {
        let color = color(stop, names)?;
        let mut at = Vec::new();
        while let Ok(token) = stop.try_parse(|i| i.next().cloned()) {
            match token {
                Token::Percentage { unit_value, .. } => at.push(Some(unit_value)),
                // (a length along a line whose length isn't known here: spread)
                Token::Dimension { .. } | Token::Number { .. } => at.push(None),
                _ => return Err(ParseError::unexpected_token()),
            }
        }
        Ok::<_, Error>((color, at))
    })? {
        let (color, at) = stop;
        if at.is_empty() {
            out.push((None, color));
        }
        for at in at.into_iter().take(2) {
            out.push((at, color));
        }
    }
    if out.len() < 2 {
        return Err(ParseError::unexpected_token());
    }
    let last = out.len() - 1;
    out[0].0.get_or_insert(0.);
    out[last].0.get_or_insert(1.);
    let mut floor = 0f32;
    for stop in &mut out {
        if let Some(at) = &mut stop.0 {
            *at = at.max(floor);
            floor = *at;
        }
    }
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
    Ok(out.into_iter().map(|(at, c)| (at.unwrap(), c)).collect())
}

fn shadows<'i>(input: &mut Parser<'i>, names: &Names) -> Result<Vec<Shadow>, Error> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    input.parse_comma_separated(|one| {
        let mut inset = false;
        let mut lengths = Vec::new();
        let mut color_seen = None;
        while !one.is_exhausted() {
            if one.try_parse(|i| i.expect_ident_matching("inset")).is_ok() {
                inset = true;
            } else if let Ok(n) = one.try_parse(length) {
                lengths.push(n);
            } else if one
                .try_parse(|i| i.expect_ident_matching("currentcolor"))
                .is_ok()
            {
                color_seen = None;
            } else {
                color_seen = Some(color(one, names)?);
            }
        }
        if !(2..=4).contains(&lengths.len()) {
            return Err(ParseError::unexpected_token());
        }
        Ok(Shadow {
            inset,
            x: lengths[0],
            y: lengths[1],
            blur: lengths.get(2).copied().unwrap_or(0.),
            spread: lengths.get(3).copied().unwrap_or(0.),
            color: color_seen,
        })
    })
}

// ----- selectors -----

/// GTK's selectors as servo's selectors crate reads them: node names, classes, states as pseudo-classes.
#[derive(Clone, Debug)]
pub struct Gtk;

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Ident(String);

impl From<&str> for Ident {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl ToCss for Ident {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        cssparser::serialize_identifier(&self.0, dest)
    }
}

impl precomputed_hash::PrecomputedHash for Ident {
    fn precomputed_hash(&self) -> u32 {
        // (FNV-1a: only a filter's hint, never relied on to tell names apart)
        self.0.bytes().fold(0x811c9dc5u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x01000193)
        })
    }
}

/// A state (`:hover`, `:selected`, `:checked`, `:backdrop`…), matched against the node's states.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct State(String);

impl ToCss for State {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        dest.write_char(':')?;
        cssparser::serialize_identifier(&self.0, dest)
    }
}

impl selectors::parser::NonTSPseudoClass for State {
    fn is_active_or_hover(&self) -> bool {
        matches!(self.0.as_str(), "active" | "hover")
    }

    fn is_user_action_state(&self) -> bool {
        matches!(self.0.as_str(), "active" | "hover" | "focus")
    }
}

/// GTK has pseudo-elements of its own but none Baude's widgets are styled through.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NoPseudo {}

impl ToCss for NoPseudo {
    fn to_css<W: fmt::Write>(&self, _: &mut W) -> fmt::Result {
        match *self {}
    }
}

impl selectors::parser::PseudoElement for NoPseudo {}

impl selectors::SelectorImpl for Gtk {
    type ExtraMatchingData<'a> = ();
    type AttrValue = Ident;
    type Identifier = Ident;
    type LocalName = Ident;
    type NamespaceUrl = Ident;
    type NamespacePrefix = Ident;
    type BorrowedNamespaceUrl = Ident;
    type BorrowedLocalName = Ident;
    type NonTSPseudoClass = State;
    type PseudoElement = NoPseudo;
}

struct GtkSelectors;

impl<'i> selectors::Parser<'i> for GtkSelectors {
    type Impl = Gtk;
    type Error = SelectorParseErrorKind;

    fn parse_non_ts_pseudo_class(&self, name: &str) -> Result<State, ParseError<Self::Error>> {
        Ok(State(name.to_ascii_lowercase()))
    }
}

/// A node of a path, as the selectors crate walks it; `sibling`: a stand-in for a sibling before (Some(true)) or
/// after (Some(false)) it, which nothing but `*` matches.
#[derive(Clone, Copy, Debug)]
struct At<'p, 'a> {
    path: &'p [Node<'a>],
    index: usize,
    sibling: Option<bool>,
}

impl At<'_, '_> {
    fn node(&self) -> Option<&Node<'_>> {
        self.sibling.is_none().then(|| &self.path[self.index])
    }
}

impl selectors::Element for At<'_, '_> {
    type Impl = Gtk;

    fn opaque(&self) -> OpaqueElement {
        OpaqueElement::new(&self.path[self.index])
    }

    fn parent_element(&self) -> Option<Self> {
        (self.index > 0).then(|| At {
            index: self.index - 1,
            sibling: None,
            ..*self
        })
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        false
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        None
    }

    fn is_pseudo_element(&self) -> bool {
        false
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let node = self.node()?;
        (!node.first && self.index > 0).then_some(At {
            sibling: Some(true),
            ..*self
        })
    }

    fn next_sibling_element(&self) -> Option<Self> {
        let node = self.node()?;
        (!node.last && self.index > 0).then_some(At {
            sibling: Some(false),
            ..*self
        })
    }

    fn first_element_child(&self) -> Option<Self> {
        (self.sibling.is_none() && self.index + 1 < self.path.len()).then(|| At {
            index: self.index + 1,
            ..*self
        })
    }

    fn is_html_element_in_html_document(&self) -> bool {
        false
    }

    fn has_local_name(&self, name: &Ident) -> bool {
        self.node().is_some_and(|node| node.name == name.0)
    }

    fn has_namespace(&self, _: &Ident) -> bool {
        true
    }

    fn is_same_type(&self, other: &Self) -> bool {
        match (self.node(), other.node()) {
            (Some(a), Some(b)) => a.name == b.name,
            _ => false,
        }
    }

    fn attr_matches(
        &self,
        _: &NamespaceConstraint<&Ident>,
        _: &Ident,
        _: &AttrSelectorOperation<&Ident>,
    ) -> bool {
        false
    }

    fn match_non_ts_pseudo_class(&self, state: &State, _: &mut MatchingContext<Gtk>) -> bool {
        self.node()
            .is_some_and(|node| node.states.contains(&state.0.as_str()))
    }

    fn match_pseudo_element(&self, pseudo: &NoPseudo, _: &mut MatchingContext<Gtk>) -> bool {
        match *pseudo {}
    }

    fn apply_selector_flags(&self, _: ElementSelectorFlags) {}

    fn is_link(&self) -> bool {
        false
    }

    fn is_html_slot_element(&self) -> bool {
        false
    }

    fn has_id(&self, _: &Ident, _: CaseSensitivity) -> bool {
        false
    }

    fn has_class(&self, name: &Ident, _: CaseSensitivity) -> bool {
        self.node()
            .is_some_and(|node| node.classes.contains(&name.0.as_str()))
    }

    fn has_custom_state(&self, _: &Ident) -> bool {
        false
    }

    fn imported_part(&self, _: &Ident) -> Option<Ident> {
        None
    }

    fn is_part(&self, _: &Ident) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        self.first_element_child().is_none()
    }

    fn is_root(&self) -> bool {
        self.index == 0 && self.sibling.is_none()
    }

    fn add_element_unique_hashes(&self, _: &mut BloomFilter) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = r#"
        /* a comment { with braces } */
        @define-color face #c0c0c0;
        @define-color hi shade(@face, 1.5);
        @define-color glass alpha(#ffffff, 0.5);
        window:not(.scene-on) .baude-frame { background-image: url("data:image/png;base64,AA;BB"); }
        .sidebar-top { padding: 6px; background-image: linear-gradient(180deg, rgba(255,255,255,0.90) 0%,
            rgba(255,255,255,0.74) 45%, #e8f7ff 100%); border: 1px solid rgba(255,255,255,0.95);
            border-radius: 20px; box-shadow: inset 0 1px rgba(255,255,255,1),
            0	4px 16px rgba(6,61,112,0.16); }
        button:not(.flat):not(.circular) { background-image: linear-gradient(#ffffff, #d9eff9); color: #0b2a57; }
        button:not(.flat):not(.circular):hover { background-color: @face; }
        button.suggested-action:not(.flat) { color: #ffffff; }
        headerbar { color: #0b2a57; }
        window.scene-on .baude-frame headerbar { background: none; color: white; }
        .baude-sidebar list.navigation-sidebar > row.chat-row:selected { border-color: @glass; }
        button.circular:not(.flat) { background-image: radial-gradient(circle at 50% 75%, #c4ecff 0%, #2f8fe0 100%); }
        button.raised { background-color: @face; background-image: none; border: 1px solid @nowhere; color: @hi; }
        box.linked > button:not(:first-child) { border-radius: 0 4px 4px 0; }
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
        assert_eq!(top.radius, Some([20.; 4]));
        assert_eq!(top.border_width, Some(1.));
        assert_eq!(top.border_color, Some([Color([255, 255, 255, 242]); 4]));
        let Some([Paint::Linear { angle, stops }]) = top.background_image.as_deref() else {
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
        assert_eq!(header.background_image, Some(Vec::new()));
        assert_eq!(header.color, Some(Color([255, 255, 255, 255])));

        let button =
            |node: Node<'static>| sheet.style(&[WINDOW, FRAME, Node::new("headerbar", &[]), node]);
        let plain = button(Node::new("button", &[]));
        assert_eq!(plain.color, Some(Color([0x0b, 0x2a, 0x57, 255])));
        assert!(plain.background_color.is_none());
        // (a colour on hover goes under the gradient, which stays)
        let hover = button(Node::new("button", &[]).with_states(&["hover"]));
        assert_eq!(hover.background_color, Some(Color([0xc0, 0xc0, 0xc0, 255])));
        assert_eq!(hover.background_image, plain.background_image);
        assert!(!button(Node::new("button", &["flat"])).has_background());
        assert_eq!(
            button(Node::new("button", &["suggested-action"])).color,
            Some(Color([255, 255, 255, 255]))
        );
        let circular = button(Node::new("button", &["circular"])).background_image;
        let Some([Paint::Radial { center, .. }]) = circular.as_deref() else {
            panic!()
        };
        assert_eq!(*center, (0.5, 0.75));

        // (named colours resolve; a declaration naming an unknown one is dropped alone)
        let raised = button(Node::new("button", &["raised", "flat"]));
        assert_eq!(
            raised.background_color,
            Some(Color([0xc0, 0xc0, 0xc0, 255]))
        );
        assert_eq!(raised.background_image, Some(Vec::new()));
        assert_eq!(raised.color, Some(Color([255, 255, 255, 255])));
        assert!(raised.border_width.is_none());

        let row = [
            WINDOW,
            Node::new("box", &["baude-sidebar"]),
            Node::new("list", &["navigation-sidebar"]),
            Node::new("row", &["chat-row"]),
        ];
        assert!(sheet.style(&row).border_color.is_none());
        let mut selected = row;
        selected[3] = selected[3].with_states(&["selected"]);
        assert_eq!(
            sheet.style(&selected).border_color,
            Some([Color([255, 255, 255, 128]); 4])
        );
        // (`>`: the row's parent, not any ancestor)
        let mut nested = selected.to_vec();
        nested.insert(3, Node::new("box", &[]));
        assert!(sheet.style(&nested).border_color.is_none());

        let linked = |first| {
            sheet
                .style(&[
                    WINDOW,
                    Node::new("box", &["linked"]),
                    Node::new("button", &["flat"]).at(first, true),
                ])
                .radius
        };
        assert_eq!(linked(true), None);
        assert_eq!(linked(false), Some([0., 4., 4., 0.]));
    }

    #[test]
    fn gradients_read_as_css_draws_them() {
        let names = Names::new();
        let parse = |css: &str| gradient(&mut Parser::new(css), &names).expect(css);
        let Paint::Linear { stops, angle } = parse("linear-gradient(to top, red, lime, blue)")
        else {
            panic!()
        };
        assert_eq!(angle, 0.);
        assert_eq!(stops.iter().map(|s| s.0).collect::<Vec<_>>(), [0., 0.5, 1.]);
        let Paint::Linear { angle, .. } = parse("linear-gradient(to bottom left, red, blue)")
        else {
            panic!()
        };
        assert_eq!(angle, 225.);
        let Paint::Linear { angle, .. } = parse("linear-gradient(0.25turn, red, blue)") else {
            panic!()
        };
        assert_eq!(angle, 90.);
        let Paint::Radial { center, extent, .. } =
            parse("radial-gradient(ellipse closest-side at top, red, blue)")
        else {
            panic!()
        };
        assert_eq!((center, extent), ((0.5, 0.), Extent::ClosestSide));
    }

    #[test]
    fn three_slice_pictures_keep_their_sizes_and_places() {
        // (XP's buttons: a left cap, a stretched middle, a right cap; a 1×1 PNG each)
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let css = format!(
            "button {{ background-image: -gtk-scaled(url(\"data:image/png;base64,{png}\"), url(\"data:image/png;base64,{png}\")), \
             url(data:image/png;base64,{png}), url('data:image/png;base64,{png}'); background-repeat: no-repeat; \
             background-size: 11px 100%, calc(100% - 22px) 100%, 11px 100%; background-position: left center, 11px center, right center; }}"
        );
        let style = Stylesheet::parse(&css).style(&[Node::new("button", &[])]);
        assert_eq!(style.background_image.as_ref().map(Vec::len), Some(3));
        assert!(matches!(
            style.background_image.as_deref(),
            Some([Paint::Picture(_), ..])
        ));
        assert_eq!(
            style.background_size.as_deref(),
            Some(
                &[
                    (Span::Px(11.), Span::Part { of: 1., less: 0. }),
                    (
                        Span::Part { of: 1., less: 22. },
                        Span::Part { of: 1., less: 0. }
                    ),
                    (Span::Px(11.), Span::Part { of: 1., less: 0. }),
                ][..]
            )
        );
        assert_eq!(
            style.background_position.as_deref(),
            Some(
                &[
                    (Place::Start(0.), Place::Center),
                    (Place::Start(11.), Place::Center),
                    (Place::End(0.), Place::Center),
                ][..]
            )
        );
    }
}
