use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use serde_json::{Map, Value};

use crate::{Error, Mode, invalid, tokens};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn css(self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    /// Skin colors use Android order (#AARRGGBB). Resolved design colors use CSS order.
    pub fn from_skin(text: &str) -> Option<Self> {
        let Self([r, g, b, a]) = Self::from_css(text)?;
        Some(if text.len() == 9 {
            Self([g, b, a, r])
        } else {
            Self([r, g, b, a])
        })
    }

    fn from_css(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let mut color = [255; 4];
        for (index, channel) in hex.as_bytes().chunks_exact(2).enumerate() {
            color[index] = u8::from_str_radix(std::str::from_utf8(channel).ok()?, 16).ok()?;
        }
        Some(Self(color))
    }
}

pub struct Palette {
    /// Merged DTCG token tree, including types, dimensions, and renderer extensions.
    pub tokens: Value,
    pub colors: BTreeMap<String, Color>,
    /// Differences from the default desktop colors, including derived colors.
    pub overrides: BTreeMap<String, Color>,
}

pub(crate) fn resolve(
    mode: Mode,
    custom: Option<&Value>,
    precomputed: Option<&Value>,
) -> Result<Palette, Error> {
    let builtin = document("baude.resolver.json")?;
    let mut tree = Value::Object(Map::new());
    for source in sources(&builtin, mode)? {
        if let Some(path) = source.get("$ref").and_then(Value::as_str) {
            merge(&mut tree, &document(path)?);
        } else {
            merge(&mut tree, source);
        }
    }

    let base_flat = flatten(&tree);
    let base_colors = colors(&base_flat, &BTreeSet::new())?;
    let mut overridden = BTreeSet::new();
    if let Some(custom) = custom {
        for source in sources(custom, mode)? {
            if source.get("$ref").is_some() {
                return Err(invalid("theme token sources must be inline"));
            }
            for path in flatten(source).keys() {
                if !base_colors.contains_key(path) {
                    return Err(invalid(format!("theme cannot set color {path}")));
                }
                overridden.insert(path.clone());
            }
            merge(&mut tree, source);
        }
    } else if let Some(precomputed) = precomputed.and_then(|doc| doc.get(mode.name())) {
        let entry = |path: &str| invalid(format!("invalid precomputed color {path}"));
        for (path, value) in precomputed
            .as_object()
            .ok_or_else(|| invalid("invalid colors context"))?
        {
            let (group, name) = path.split_once('.').ok_or_else(|| entry(path))?;
            if !base_colors.contains_key(path) {
                continue;
            }
            let color = value
                .as_str()
                .and_then(Color::from_css)
                .ok_or_else(|| entry(path))?;
            let [r, g, b, a] = color.0.map(|channel| f64::from(channel) / 255.0);
            let mut node = &mut tree[group];
            for part in name.split('.') {
                node = &mut node[part];
            }
            node["$value"] =
                serde_json::json!({"colorSpace":"srgb", "components":[r,g,b], "alpha":a});
            overridden.insert(path.clone());
        }
    }

    let colors = colors(&flatten(&tree), &overridden)?;
    if colors.keys().ne(base_colors.keys()) {
        return Err(invalid("theme overrides must preserve color token types"));
    }
    let overrides = colors
        .iter()
        .filter(|(path, color)| base_colors.get(*path) != Some(*color))
        .map(|(path, &color)| (path.clone(), color))
        .collect();
    Ok(Palette {
        tokens: tree,
        colors,
        overrides,
    })
}

fn document(name: &str) -> Result<Value, Error> {
    let (_, text) = tokens::DOCUMENTS
        .iter()
        .find(|(path, _)| *path == name)
        .ok_or_else(|| invalid(format!("unknown builtin token document {name}")))?;
    Ok(serde_json::from_str(text)?)
}

fn sources(doc: &Value, mode: Mode) -> Result<Vec<&Value>, Error> {
    if !doc.is_object() {
        return Err(invalid("tokens.json must contain a resolver object"));
    }
    let mut refs = Vec::new();
    if let Some(order) = doc.get("resolutionOrder").filter(|order| !order.is_null()) {
        for step in order
            .as_array()
            .ok_or_else(|| invalid("resolutionOrder must be an array"))?
        {
            let reference = step["$ref"]
                .as_str()
                .ok_or_else(|| invalid("invalid token resolver step"))?;
            let (group, name) = reference
                .strip_prefix("#/")
                .and_then(|path| path.split_once('/'))
                .filter(|(group, name)| {
                    matches!(*group, "sets" | "modifiers") && !name.contains('/')
                })
                .ok_or_else(|| invalid(format!("invalid token resolver reference {reference}")))?;
            refs.push((group, name));
        }
    }
    if refs.is_empty() {
        for group in ["sets", "modifiers"] {
            if let Some(entries) = doc[group].as_object() {
                refs.extend(entries.keys().map(|name| (group, name.as_str())));
            }
        }
    }
    let mut output = Vec::new();
    for (group, name) in refs {
        let item = doc
            .get(group)
            .and_then(|items| items.get(name))
            .filter(|item| item.is_object())
            .ok_or_else(|| invalid(format!("unknown token resolver reference #/{group}/{name}")))?;
        let entries = if group == "sets" {
            &item["sources"]
        } else {
            if item["contexts"].as_object().is_some_and(|contexts| {
                contexts
                    .keys()
                    .any(|name| !matches!(name.as_str(), "light" | "dark"))
            }) {
                return Err(invalid("token contexts must be light or dark"));
            }
            &item["contexts"][mode.name()]
        };
        if !entries.is_null() {
            let entries = entries
                .as_array()
                .ok_or_else(|| invalid("token sources must be an array"))?;
            for source in entries {
                if !source.is_object() {
                    return Err(invalid("a token source must be an object"));
                }
                output.push(source);
            }
        }
    }
    Ok(output)
}

fn merge(into: &mut Value, source: &Value) {
    match (into.as_object_mut(), source.as_object()) {
        (Some(into), Some(source))
            if !into.contains_key("$value") && !source.contains_key("$value") =>
        {
            for (key, value) in source {
                merge(into.entry(key).or_insert(Value::Null), value);
            }
        }
        _ => *into = source.clone(),
    }
}

#[derive(Clone)]
struct Token<'a> {
    value: &'a Value,
    kind: Option<&'a str>,
    gtk: Option<&'a str>,
}

fn flatten(tree: &Value) -> BTreeMap<String, Token<'_>> {
    fn visit<'a>(
        node: &'a Value,
        path: String,
        kind: Option<&'a str>,
        gtk: Option<&'a str>,
        out: &mut BTreeMap<String, Token<'a>>,
    ) {
        let kind = node["$type"].as_str().or(kind);
        let gtk = node["$extensions"]
            .get("dev.baude.gtk")
            .map(Value::as_str)
            .unwrap_or(gtk);
        if let Some(value) = node.get("$value") {
            out.insert(path, Token { value, kind, gtk });
        } else if let Some(node) = node.as_object() {
            for (key, value) in node {
                if !key.starts_with('$') && value.is_object() {
                    let child = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    visit(value, child, kind, gtk, out);
                }
            }
        }
    }
    let mut result = BTreeMap::new();
    visit(tree, String::new(), None, None, &mut result);
    result
}

fn colors(
    flat: &BTreeMap<String, Token<'_>>,
    overrides: &BTreeSet<String>,
) -> Result<BTreeMap<String, Color>, Error> {
    flat.iter()
        .filter(|(path, token)| {
            token.kind == Some("color")
                // (and the tints drawn in code, light and dark: find's, an edit's lines)
                && ["libadwaita.", "baude.", "found.", "diff.", "kube.", "schema."].iter().any(|group| path.starts_with(group))
        })
        .map(|(path, token)| {
            let made = token
                .gtk
                .filter(|_| !overrides.contains(path))
                .and_then(|css| {
                    css.strip_prefix("alpha({")?
                        .strip_suffix(')')?
                        .split_once("}, ")
                })
                .and_then(|(source, opacity)| Some((source, opacity.parse::<f64>().ok()?)))
                .filter(|(source, _)| flat.contains_key(*source));
            let (target, alpha) = made.unwrap_or((path, 1.0));
            let mut rgba = resolve_alias(flat, target)?;
            rgba[3] *= alpha;
            Ok((
                path.clone(),
                Color(rgba.map(|channel| (channel * 255.0).round_ties_even() as u8)),
            ))
        })
        .collect()
}

fn resolve_alias<'a>(
    flat: &BTreeMap<String, Token<'a>>,
    mut path: &'a str,
) -> Result<[f64; 4], Error> {
    let mut seen = BTreeSet::new();
    let value = loop {
        if !seen.insert(path) {
            return Err(invalid(format!("color alias cycle at {path}")));
        }
        let token = flat
            .get(path)
            .filter(|token| token.kind == Some("color"))
            .ok_or_else(|| invalid(format!("unknown color token {path}")))?;
        match token
            .value
            .as_str()
            .and_then(|v| v.strip_prefix('{')?.strip_suffix('}'))
        {
            Some(target) => path = target,
            None => break token.value,
        }
    };
    let invalid_color = || invalid(format!("invalid sRGB value for {path}"));
    let mut rgba = if let Some(components) = value.get("components") {
        if value.get("colorSpace").is_some_and(|space| space != "srgb") {
            return Err(invalid_color());
        }
        let components = components
            .as_array()
            .filter(|c| c.len() == 3)
            .ok_or_else(invalid_color)?;
        let mut rgba = [1.0; 4];
        for (index, channel) in components.iter().enumerate() {
            rgba[index] = channel
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n))
                .ok_or_else(invalid_color)?;
        }
        rgba
    } else {
        value["hex"]
            .as_str()
            .filter(|hex| hex.len() == 7)
            .and_then(Color::from_css)
            .ok_or_else(invalid_color)?
            .0
            .map(|channel| f64::from(channel) / 255.0)
    };
    if let Some(alpha) = value.get("alpha") {
        rgba[3] = alpha
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))
            .ok_or_else(invalid_color)?;
    }
    Ok(rgba)
}

/// A CSS template with each `{group.token}` in it the token's CSS value, as `baudelib.tokens.css` makes it:
/// libadwaita's colours by name (`@view_bg_color`), other colours as their GTK extension writes them, dimensions and
/// durations with their unit, numbers and weights as they are. Read from the resolver's default context.
pub fn css_template(template: &str) -> Result<String, Error> {
    let flat = default_tokens()?;
    substitute(template, &|path| css_value(flat, path, 0))
}

/// The builtin tokens in the resolver's default context, merged and flattened once: they're compiled in, and read
/// for each dimension a widget's drawn with (widgets' px), they were parsed again from their JSON each time.
fn default_tokens() -> Result<&'static BTreeMap<String, Token<'static>>, Error> {
    static TREE: OnceLock<Value> = OnceLock::new();
    static FLAT: OnceLock<BTreeMap<String, Token<'static>>> = OnceLock::new();
    if let Some(flat) = FLAT.get() {
        return Ok(flat);
    }
    let tree = match TREE.get() {
        Some(tree) => tree,
        None => {
            let builtin = document("baude.resolver.json")?;
            let mut tree = Value::Object(Map::new());
            for source in sources(&builtin, Mode::Light)? {
                if let Some(path) = source.get("$ref").and_then(Value::as_str) {
                    merge(&mut tree, &document(path)?);
                } else {
                    merge(&mut tree, source);
                }
            }
            TREE.get_or_init(|| tree)
        }
    };
    Ok(FLAT.get_or_init(|| flatten(tree)))
}

/// `{a.b}` references in text replaced by what value gives for each path. A brace that isn't a dotted path is left.
fn substitute(text: &str, value: &dyn Fn(&str) -> Result<String, Error>) -> Result<String, Error> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let path = after.find('}').map(|end| &after[..end]).filter(|path| {
            path.contains('.')
                && path.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                })
        });
        match path {
            Some(path) => {
                out.push_str(&value(path)?);
                rest = &after[path.len() + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// The groups whose colours are the same in light and dark (base.tokens.json's), named by their hex in CSS.
const FIXED: [&str; 4] = ["accent.", "git.", "signal.", "color."];

fn css_value(
    flat: &BTreeMap<String, Token<'_>>,
    path: &str,
    depth: usize,
) -> Result<String, Error> {
    if depth > 16 {
        return Err(invalid(format!("token alias cycle at {path}")));
    }
    let token = flat
        .get(path)
        .ok_or_else(|| invalid(format!("no token {path}")))?;
    let alias = token
        .value
        .as_str()
        .and_then(|v| v.strip_prefix('{')?.strip_suffix('}'));
    match token.kind {
        Some("color") => {
            if let Some(name) = path.strip_prefix("libadwaita.") {
                Ok(format!("@{name}"))
            } else if let Some(target) = alias {
                css_value(flat, target, depth + 1)
            } else if let Some(made) = token.gtk {
                substitute(made, &|inner| css_value(flat, inner, depth + 1))
            } else if let Some(hex) = token.value["hex"].as_str().filter(|_| token.value.get("alpha").is_none() && FIXED.iter().any(|g| path.starts_with(g))) {
                // (a fixed colour, the same in light and dark: a PR's state, the accent palette's; never a light or
                // dark one, whose light value would be baked into dark)
                Ok(hex.to_owned())
            } else {
                Err(invalid(format!("{path}: no colour GTK's CSS can name")))
            }
        }
        _ if alias.is_some() => css_value(flat, alias.unwrap(), depth + 1),
        Some("dimension" | "duration") => Ok(format!(
            "{}{}",
            token.value["value"],
            token.value["unit"].as_str().unwrap_or_default()
        )),
        Some("number" | "fontWeight") => Ok(token
            .value
            .as_str()
            .map_or_else(|| token.value.to_string(), str::to_owned)),
        kind => Err(invalid(format!(
            "{path}: a {} isn't put in CSS",
            kind.unwrap_or("token without a type")
        ))),
    }
}

#[cfg(test)]
mod css_template_tests {
    #[test]
    fn resolves_colours_dimensions_and_leaves_other_braces() {
        let css =
            super::css_template(".a { color: {baude.frame}; border-radius: {radius.card}; } .b {}")
                .unwrap();
        assert!(
            !css.contains("{baude.frame}") && !css.contains("{radius.card}"),
            "{css}"
        );
        assert!(css.ends_with(".b {}"), "{css}");
    }
}
