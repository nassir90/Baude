//! Baude's copy (schema/copy), said as baudelib/wording.py says it: `say("group.key", &[("name", json!(v))])`.
//! A message is MessageFormat 2's subset the copy uses: text with `{$name}` (or `{$n :number}`, its thousands
//! grouped), `\{ \} \\ \|` escapes, or `.input {$n :number}` declarations then `.match $n` and its variants (an exact
//! value, English's `one`/`other`, or `*`).

use std::{collections::HashMap, sync::OnceLock};

use serde_json::Value;

include!(concat!(env!("OUT_DIR"), "/schema_files.rs"));

#[derive(Debug, Clone)]
enum Part {
    Text(String),
    Var(String, Option<String>),
}

#[derive(Debug)]
struct Message {
    declared: Vec<(String, String)>,
    selectors: Vec<String>,
    variants: Vec<(Vec<String>, Vec<Part>)>,
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self, word: &str) -> bool {
        let w: Vec<char> = word.chars().collect();
        self.s.len() >= self.i + w.len() && self.s[self.i..self.i + w.len()] == w[..]
    }
    fn take(&mut self, word: &str) -> Option<()> {
        self.peek(word).then(|| self.i += word.chars().count())
    }
    fn space(&mut self) -> usize {
        let start = self.i;
        while self.i < self.s.len() && " \t\n\r\u{3000}".contains(self.s[self.i]) {
            self.i += 1;
        }
        self.i - start
    }
    fn name(&mut self) -> Option<String> {
        let start = self.i;
        if self.i < self.s.len() && self.s[self.i].is_ascii_lowercase() {
            self.i += 1;
            while self.i < self.s.len()
                && (self.s[self.i].is_ascii_lowercase()
                    || self.s[self.i].is_ascii_digit()
                    || self.s[self.i] == '_')
            {
                self.i += 1;
            }
        }
        (self.i > start).then(|| self.s[start..self.i].iter().collect())
    }
    fn literal(&mut self) -> Option<String> {
        if self.peek("|") {
            let end = (self.i + 1..self.s.len()).find(|&j| self.s[j] == '|')?;
            let out = self.s[self.i + 1..end].iter().collect();
            self.i = end + 1;
            return Some(out);
        }
        let start = self.i;
        while self.i < self.s.len() && !self.s[self.i].is_whitespace() && !self.peek("{{") {
            self.i += 1;
        }
        (self.i > start).then(|| self.s[start..self.i].iter().collect())
    }
    fn expression(&mut self) -> Option<Part> {
        self.take("{")?;
        self.space();
        self.take("$")?;
        let var = self.name()?;
        self.space();
        let mut function = None;
        if self.take(":").is_some() {
            function = Some(self.name()?);
            self.space();
        }
        self.take("}")?;
        Some(Part::Var(var, function))
    }
    fn pattern(&mut self, quoted: bool) -> Option<Vec<Part>> {
        let (mut parts, mut text) = (Vec::new(), String::new());
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c == '\\' {
                text.push(*self.s.get(self.i + 1)?);
                self.i += 2;
            } else if quoted && self.peek("}}") {
                break;
            } else if c == '{' {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(self.expression()?);
            } else {
                text.push(c);
                self.i += 1;
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Some(parts)
    }
    fn message(&mut self) -> Option<Message> {
        self.space();
        if !self.peek(".") {
            self.i = 0;
            let pattern = self.pattern(false)?;
            return Some(Message {
                declared: vec![],
                selectors: vec![],
                variants: vec![(vec![], pattern)],
            });
        }
        let mut declared = Vec::new();
        while self.take(".input").is_some() {
            self.space();
            let Part::Var(var, Some(function)) = self.expression()? else {
                return None;
            };
            declared.push((var, function));
            self.space();
        }
        if self.take("{{").is_some() {
            let out = self.pattern(true)?;
            self.take("}}")?;
            return Some(Message {
                declared,
                selectors: vec![],
                variants: vec![(vec![], out)],
            });
        }
        self.take(".match")?;
        let mut selectors = Vec::new();
        loop {
            self.space();
            if self.take("$").is_none() {
                break;
            }
            selectors.push(self.name()?);
        }
        let mut variants = Vec::new();
        while self.i < self.s.len() {
            let mut keys = Vec::new();
            while !self.peek("{{") {
                if self.take("*").is_some() {
                    keys.push("*".to_owned());
                } else {
                    keys.push(self.literal()?);
                }
                self.space();
            }
            self.i += 2;
            let out = self.pattern(true)?;
            self.take("}}")?;
            variants.push((keys, out));
            self.space();
        }
        Some(Message {
            declared,
            selectors,
            variants,
        })
    }
}

fn messages() -> &'static HashMap<String, Message> {
    static MESSAGES: OnceLock<HashMap<String, Message>> = OnceLock::new();
    MESSAGES.get_or_init(|| {
        let mut out = HashMap::new();
        for (group, text) in COPY {
            let doc: Value = serde_json::from_str(text).expect("schema/copy JSON");
            for (key, message) in doc["messages"].as_object().into_iter().flatten() {
                let chars: Vec<char> = message.as_str().unwrap_or_default().chars().collect();
                if let Some(parsed) = (Parser { s: &chars, i: 0 }).message() {
                    out.insert(format!("{group}.{key}"), parsed);
                }
            }
        }
        out
    })
}

/// Python's `f"{v:,}"` for an int, `f"{v:,.3f}"` (zeros after the point dropped) for a float.
pub(crate) fn number(value: &Value) -> String {
    fn group(digits: &str) -> String {
        let (sign, digits) = digits.strip_prefix('-').map_or(("", digits), |d| ("-", d));
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        format!("{sign}{out}")
    }
    if let Some(n) = value.as_i64() {
        return group(&n.to_string());
    }
    if let Some(n) = value.as_u64() {
        return group(&n.to_string());
    }
    let f = value.as_f64().unwrap_or(0.0);
    let fixed = format!("{f:.3}");
    let (whole, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let mut out = format!("{}.{fraction}", group(whole));
    while out.ends_with('0') {
        out.pop();
    }
    if out.ends_with('.') {
        out.pop();
    }
    out
}

/// Python's `str(v)`: a string as it is, a number as Python prints it.
pub(crate) fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() < 1e16 {
                format!("{f:.1}")
            } else {
                f.to_string()
            }
        }
        other => other.to_string(),
    }
}

fn rank(function: Option<&str>, key: &str, value: &Value) -> Option<u8> {
    if key == "*" {
        return Some(2);
    }
    if function == Some("number") {
        let n = value.as_f64().unwrap_or(f64::NAN);
        if key.parse::<f64>().is_ok_and(|k| k == n) {
            return Some(0);
        }
        return (key == if n == 1.0 { "one" } else { "other" }).then_some(1);
    }
    (key == plain(value)).then_some(0)
}

/// The message key ("group.key") says, args put in it. A key that isn't there is said as itself.
pub(crate) fn say(key: &str, args: &[(&str, Value)]) -> String {
    let Some(message) = messages().get(key) else {
        return key.to_owned();
    };
    let arg = |name: &str| {
        args.iter()
            .find(|(n, _)| *n == name)
            .map_or(Value::Null, |(_, v)| v.clone())
    };
    let declared = |name: &str| {
        message
            .declared
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, f)| f.as_str())
    };
    let mut best: Option<(Vec<u8>, &Vec<Part>)> = None;
    for (keys, pattern) in &message.variants {
        let ranks: Option<Vec<u8>> = message
            .selectors
            .iter()
            .zip(keys)
            .map(|(s, k)| rank(declared(s), k, &arg(s)))
            .collect();
        if let Some(ranks) = ranks
            && best.as_ref().is_none_or(|(b, _)| ranks < *b)
        {
            best = Some((ranks, pattern));
        }
    }
    let Some((_, pattern)) = best else {
        return key.to_owned();
    };
    pattern
        .iter()
        .map(|part| match part {
            Part::Text(text) => text.clone(),
            Part::Var(name, function) => {
                let value = arg(name);
                if function.as_deref().or(declared(name)) == Some("number") {
                    number(&value)
                } else {
                    plain(&value)
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn says_copy() {
        assert_eq!(number(&json!(1234567)), "1,234,567");
        assert_eq!(number(&json!(1.5)), "1.5");
        assert!(!say("kube.no_kubeconfig", &[]).is_empty());
        assert_ne!(say("kube.no_kubeconfig", &[]), "kube.no_kubeconfig");
    }
}
