//! The JSONPaths a custom resource's printer columns are made of: the subset kubectl's own definitions use, read into
//! steps once and followed through an object. The object stays JSON here, as a path can name anything in it.

use std::{cmp::Ordering, sync::LazyLock};

use regex::Regex;
use serde_json::Value;

/// A path, read into its steps.
#[derive(Clone, Debug, Default)]
pub(super) struct Path(Vec<Step>);

#[derive(Clone, Debug)]
enum Step {
    Key(String),
    All,
    Index(i64),
    Slice { from: Option<i64>, to: Option<i64>, by: i64 },
    Filter(Path, Option<(Compare, Literal)>),
    Descend(String),
}

#[derive(Clone, Copy, Debug)]
enum Compare {
    Is,
    Not,
    Under,
    Over,
    AtMost,
    AtLeast,
}

/// What a filter compares with.
#[derive(Clone, Debug, PartialEq)]
enum Literal {
    Text(String),
    Number(f64),
    Flag(bool),
}

impl Path {
    /// None if it isn't of the subset read here.
    pub(super) fn parse(path: &str) -> Option<Path> {
        let mut s = path.trim();
        if let Some(inner) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            s = inner.trim();
        }
        s = s.strip_prefix('$').unwrap_or(s);
        let dotted = if s.is_empty() || s.starts_with(['.', '[']) { s.to_owned() } else { format!(".{s}") };
        let c: Vec<char> = dotted.chars().collect();
        let mut steps = Vec::new();
        let mut i = 0;
        while i < c.len() {
            if c[i] == '.' && c.get(i + 1) == Some(&'.') {
                let (name, next) = name_at(&c, i + 2)?;
                steps.push(Step::Descend(name));
                i = next;
            } else if c[i] == '.' {
                let (name, next) = name_at(&c, i + 1)?;
                steps.push(if name == "*" { Step::All } else { Step::Key(name) });
                i = next;
            } else if c[i] == '[' {
                let end = closing(&c, i)?;
                let inner: String = c[i + 1..end].iter().collect();
                steps.push(bracket(inner.trim())?);
                i = end + 1;
            } else {
                return None;
            }
        }
        Some(Path(steps))
    }

    /// The values it leads to in an object, nulls left out (an empty path leads nowhere).
    pub(super) fn find<'a>(&self, o: &'a Value) -> Vec<&'a Value> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut found = vec![o];
        for step in &self.0 {
            found = found.into_iter().flat_map(|v| step.from(v)).collect();
        }
        found.retain(|v| !v.is_null());
        found
    }
}

impl Step {
    fn from<'a>(&self, v: &'a Value) -> Vec<&'a Value> {
        let list = v.as_array().map_or(&[][..], Vec::as_slice);
        match self {
            Step::Key(k) => v.as_object().and_then(|m| m.get(k)).into_iter().collect(),
            Step::All => match v {
                Value::Object(m) => m.values().collect(),
                _ => list.iter().collect(),
            },
            Step::Index(i) => {
                let at = if *i < 0 { i + list.len() as i64 } else { *i };
                usize::try_from(at).ok().and_then(|at| list.get(at)).into_iter().collect()
            }
            Step::Slice { from, to, by } => slice(list, *from, *to, *by),
            Step::Filter(sub, test) => list.iter().filter(|x| passes(x, sub, test)).collect(),
            Step::Descend(name) => {
                let mut out = Vec::new();
                descend(v, name, &mut out);
                out
            }
        }
    }
}

/// Whether a list's item passes a filter: what sub leads to in it (the item itself, for an empty one) is there, and
/// compares so.
fn passes(x: &Value, sub: &Path, test: &Option<(Compare, Literal)>) -> bool {
    let got = if sub.0.is_empty() { Some(x) } else { sub.find(x).first().copied() };
    match (got, test) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(v), Some((compare, with))) => compare.holds(v, with),
    }
}

impl Compare {
    fn holds(self, v: &Value, with: &Literal) -> bool {
        let order = match (v, with) {
            (Value::String(a), Literal::Text(b)) => Some(a.as_str().cmp(b)),
            (Value::Number(a), Literal::Number(b)) => a.as_f64().and_then(|a| a.partial_cmp(b)),
            (Value::Bool(a), Literal::Flag(b)) => Some(a.cmp(b)),
            _ => None,
        };
        match self {
            Compare::Is => order == Some(Ordering::Equal),
            Compare::Not => order != Some(Ordering::Equal),
            Compare::Under => order == Some(Ordering::Less),
            Compare::Over => order == Some(Ordering::Greater),
            Compare::AtMost => order.is_some_and(Ordering::is_le),
            Compare::AtLeast => order.is_some_and(Ordering::is_ge),
        }
    }
}

fn descend<'a>(v: &'a Value, name: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            out.extend(m.get(name));
            m.values().for_each(|v| descend(v, name, out));
        }
        Value::Array(a) => a.iter().for_each(|v| descend(v, name, out)),
        _ => {}
    }
}

/// The items [from:to:by] takes, negative places counted from the end.
fn slice(list: &[Value], from: Option<i64>, to: Option<i64>, by: i64) -> Vec<&Value> {
    let len = list.len() as i64;
    let place = |x: i64, low: i64, high: i64| (if x < 0 { x + len } else { x }).clamp(low, high);
    let mut out = Vec::new();
    if by > 0 {
        let (mut at, end) = (from.map_or(0, |x| place(x, 0, len)), to.map_or(len, |x| place(x, 0, len)));
        while at < end {
            out.push(&list[at as usize]);
            at += by;
        }
    } else {
        let (mut at, end) =
            (from.map_or(len - 1, |x| place(x, -1, len - 1)), to.map_or(-1, |x| place(x, -1, len - 1)));
        while at > end {
            out.push(&list[at as usize]);
            at += by;
        }
    }
    out
}

fn name_at(c: &[char], mut i: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    while i < c.len() && c[i] != '.' && c[i] != '[' {
        if c[i] == '\\' && i + 1 < c.len() {
            i += 1;
        }
        out.push(c[i]);
        i += 1;
    }
    (!out.is_empty()).then_some((out, i))
}

/// Where the bracket opened at i closes, quoted ones passed over.
fn closing(c: &[char], i: usize) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, None::<char>);
    for (j, &ch) in c.iter().enumerate().skip(i) {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                return Some(j);
            }
        }
    }
    None
}

/// A quoted text's inside.
fn unquoted(text: &str) -> Option<&str> {
    ['\'', '"'].iter().find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q))
}

impl Literal {
    fn parse(text: &str) -> Option<Literal> {
        let text = text.trim();
        if let Some(inside) = unquoted(text).filter(|t| !t.contains(&text[..1])) {
            return Some(Literal::Text(inside.to_owned()));
        }
        match text {
            "true" => Some(Literal::Flag(true)),
            "false" => Some(Literal::Flag(false)),
            _ => text.parse().ok().filter(|n: &f64| n.is_finite()).map(Literal::Number),
        }
    }
}

/// What's between a step's brackets.
fn bracket(inner: &str) -> Option<Step> {
    static FILTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)^\?\(\s*@([^=!<>]*?)\s*(?:(==|!=|<=|>=|<|>)(.+))?\)$").unwrap());
    static SLICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(-?\d+)?:(-?\d+)?(?::(-?\d+))?$").unwrap());
    if inner == "*" {
        return Some(Step::All);
    }
    if let Some(m) = FILTER.captures(inner) {
        let sub = Path::parse(m.get(1).map_or("", |x| x.as_str()))?;
        let test = match (m.get(2).map(|x| x.as_str()), m.get(3)) {
            (Some(op), Some(with)) => {
                let compare = match op {
                    "==" => Compare::Is,
                    "!=" => Compare::Not,
                    "<" => Compare::Under,
                    ">" => Compare::Over,
                    "<=" => Compare::AtMost,
                    _ => Compare::AtLeast,
                };
                Some((compare, Literal::parse(with.as_str())?))
            }
            _ => None,
        };
        return Some(Step::Filter(sub, test));
    }
    if let Some(key) = unquoted(inner) {
        return Some(Step::Key(key.to_owned()));
    }
    if let Ok(i) = inner.parse() {
        return Some(Step::Index(i));
    }
    let m = SLICE.captures(inner)?;
    let n = |i: usize| m.get(i).map(|x| x.as_str().parse()).transpose().ok();
    let by = n(3)?.unwrap_or(1);
    (by != 0).then_some(Step::Slice { from: n(1)?, to: n(2)?, by })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(path: &str, o: &Value) -> Vec<Value> {
        Path::parse(path).unwrap_or_else(|| panic!("{path}")).find(o).into_iter().cloned().collect()
    }

    #[test]
    fn paths_lead_where_kubectls_do() {
        let o = json!({
            "a": {"b": 1, "x.y": "dotted", "none": null},
            "list": [{"n": 1, "s": "one", "on": true}, {"n": 2, "s": "two", "on": false}, {"n": 3}],
        });
        for (path, want) in [
            (".a.b", json!([1])),
            ("{.a.b}", json!([1])),
            ("$.a.b", json!([1])),
            ("a.b", json!([1])),
            (r".a.x\.y", json!(["dotted"])),
            (".a['x.y']", json!(["dotted"])),
            (".a.none", json!([])),
            (".a.missing.more", json!([])),
            (".list[*].n", json!([1, 2, 3])),
            (".list[0].s", json!(["one"])),
            (".list[-1].n", json!([3])),
            (".list[9].n", json!([])),
            (".list[1:].n", json!([2, 3])),
            (".list[:-1].n", json!([1, 2])),
            (".list[::-1].n", json!([3, 2, 1])),
            (".list[::2].n", json!([1, 3])),
            ("..s", json!(["one", "two"])),
            (r#".list[?(@.s=="two")].n"#, json!([2])),
            (".list[?(@.s!='two')].n", json!([1])),
            (".list[?(@.s)].n", json!([1, 2])),
            (".list[?(@.n>=2)].n", json!([2, 3])),
            (".list[?(@.n<2.5)].n", json!([1, 2])),
            (".list[?(@.on==true)].n", json!([1])),
            ("", json!([])),
        ] {
            assert_eq!(json!(found(path, &o)), want, "{path}");
        }
    }

    #[test]
    fn a_path_outside_the_subset_is_none() {
        for path in [".a[", ".a[b]", ".a[1:2:0]", ".a[?(@.b==c)]", "."] {
            assert!(Path::parse(path).is_none(), "{path}");
        }
    }
}
