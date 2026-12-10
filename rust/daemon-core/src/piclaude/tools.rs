//! pi's tools as Claude's, and back: a tool call shown to Baude as Claude's tool of that kind (bash as Bash, read as
//! Read, ...), and Baude's answer's input (Claude's shape) put back as pi's. Tool inputs are any JSON.

use serde_json::{Map, Value};

/// Claude's tools as pi's (--tools).
pub(crate) const PI_TOOLS: [(&str, &str); 8] = [
    ("Read", "read"),
    ("Bash", "bash"),
    ("Edit", "edit"),
    ("MultiEdit", "edit"),
    ("Write", "write"),
    ("Grep", "grep"),
    ("Glob", "find"),
    ("LS", "ls"),
];

pub(crate) fn pi_tool(claude: &str) -> Option<&'static str> {
    PI_TOOLS.iter().find(|(c, _)| *c == claude).map(|(_, p)| *p)
}

/// Claude's name of one of its tools pi has (the &'static one), for init's list.
pub(crate) fn claude_tool(claude: &str) -> Option<&'static str> {
    PI_TOOLS.iter().find(|(c, _)| *c == claude).map(|(c, _)| *c)
}

/// An object of the fields given, those that aren't null or missing.
/// (a tool call's arguments: any JSON, each tool's own shape)
fn some(pairs: &[(&str, Option<&Value>)]) -> Value {
    Value::Object(
        pairs
            .iter()
            .filter_map(|(k, v)| {
                v.filter(|v| !v.is_null())
                    .map(|v| ((*k).to_owned(), v.clone()))
            })
            .collect(),
    )
}

/// (a tool call's arguments: any JSON, each tool's own shape)
fn without_nulls(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        _ => Value::Object(Map::new()),
    }
}

/// A pi tool call (name, arguments) as Claude's.
/// (a tool call's arguments: any JSON, each tool's own shape)
pub(crate) fn to_claude(name: &str, args: &Value) -> (String, Value) {
    let a = |k: &str| args.get(k);
    match name {
        "bash" => ("Bash".into(), some(&[("command", a("command"))])),
        "grep" => ("Grep".into(), without_nulls(args)),
        "find" => ("Glob".into(), without_nulls(args)),
        "ls" => ("LS".into(), without_nulls(args)),
        "read" => (
            "Read".into(),
            some(&[
                ("file_path", a("path")),
                ("offset", a("offset")),
                ("limit", a("limit")),
            ]),
        ),
        "write" => (
            "Write".into(),
            some(&[("file_path", a("path")), ("content", a("content"))]),
        ),
        "edit" => {
            let edits = a("edits")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let [one] = edits.as_slice() {
                (
                    "Edit".into(),
                    some(&[
                        ("file_path", a("path")),
                        ("old_string", one.get("oldText")),
                        ("new_string", one.get("newText")),
                    ]),
                )
            } else {
                let edits: Vec<Value> = edits
                    .iter()
                    .map(|e| {
                        serde_json::json!({"old_string": e.get("oldText"), "new_string": e.get("newText")})
                    })
                    .collect();
                (
                    "MultiEdit".into(),
                    serde_json::json!({"file_path": a("path"), "edits": edits}),
                )
            }
        }
        _ => (
            name.to_owned(),
            if args.is_null() {
                Value::Object(Map::new())
            } else {
                args.clone()
            },
        ),
    }
}

/// was, with what's in over: each of over's fields in place of was's.
/// (a tool call's arguments: any JSON, each tool's own shape)
fn merged(was: &Value, over: Value) -> Value {
    let mut out = was.as_object().cloned().unwrap_or_default();
    if let Value::Object(o) = over {
        out.extend(o);
    }
    Value::Object(out)
}

/// Baude's answer's input (Claude's shape, for Claude's tool name) as pi's, over what pi asked with (was).
/// (a tool call's arguments: any JSON, each tool's own shape)
pub(crate) fn from_claude(name: &str, input: Option<&Value>, was: &Value) -> Value {
    let empty = Value::Object(Map::new());
    let i = input.filter(|v| v.is_object()).unwrap_or(&empty);
    let f = |k: &str| i.get(k);
    let path = || {
        f("file_path")
            .or_else(|| was.get("path"))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let pair = |e: &Value| serde_json::json!({"oldText": e.get("old_string"), "newText": e.get("new_string")});
    match name {
        "Bash" => merged(was, some(&[("command", f("command"))])),
        "Read" | "Write" => merged(
            was,
            some(&[
                ("path", f("file_path")),
                ("offset", f("offset")),
                ("limit", f("limit")),
                ("content", f("content")),
            ]),
        ),
        "Edit" => merged(was, serde_json::json!({"path": path(), "edits": [pair(i)]})),
        "MultiEdit" => {
            let edits: Vec<Value> = f("edits")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(pair)
                .collect();
            merged(was, serde_json::json!({"path": path(), "edits": edits}))
        }
        _ => merged(was, i.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pi_calls_read_as_claudes() {
        assert_eq!(
            to_claude("bash", &json!({"command": "ls", "timeout": 5})),
            ("Bash".into(), json!({"command": "ls"}))
        );
        assert_eq!(
            to_claude("read", &json!({"path": "/a", "offset": null, "limit": 3})),
            ("Read".into(), json!({"file_path": "/a", "limit": 3}))
        );
        assert_eq!(
            to_claude(
                "edit",
                &json!({"path": "/a", "edits": [{"oldText": "x", "newText": "y"}]})
            ),
            (
                "Edit".into(),
                json!({"file_path": "/a", "old_string": "x", "new_string": "y"})
            )
        );
        assert_eq!(
            to_claude(
                "edit",
                &json!({"path": "/a", "edits": [{"oldText": "x", "newText": "y"}, {"oldText": "p", "newText": "q"}]})
            ),
            (
                "MultiEdit".into(),
                json!({"file_path": "/a", "edits": [{"old_string": "x", "new_string": "y"},
                                                    {"old_string": "p", "new_string": "q"}]})
            )
        );
        assert_eq!(
            to_claude("find", &json!({"pattern": "*.rs", "path": null})),
            ("Glob".into(), json!({"pattern": "*.rs"}))
        );
        assert_eq!(
            to_claude("mcp__host__x", &json!({"a": 1})),
            ("mcp__host__x".into(), json!({"a": 1}))
        );
    }

    #[test]
    fn answers_go_back_as_pis() {
        let was = json!({"path": "/a", "edits": [{"oldText": "x", "newText": "y"}]});
        assert_eq!(
            from_claude(
                "Edit",
                Some(&json!({"old_string": "x", "new_string": "z"})),
                &was
            ),
            json!({"path": "/a", "edits": [{"oldText": "x", "newText": "z"}]})
        );
        assert_eq!(
            from_claude(
                "Bash",
                Some(&json!({"command": "pwd"})),
                &json!({"command": "ls", "timeout": 5})
            ),
            json!({"command": "pwd", "timeout": 5})
        );
        assert_eq!(
            from_claude("Read", None, &json!({"path": "/a"})),
            json!({"path": "/a"})
        );
        assert_eq!(
            from_claude(
                "Write",
                Some(&json!({"file_path": "/b", "content": "hi"})),
                &json!({"path": "/a", "content": "x"})
            ),
            json!({"path": "/b", "content": "hi"})
        );
        // a round trip: what pi asked, shown as Claude's, allowed as it was
        let pi = json!({"path": "/a", "edits": [{"oldText": "1", "newText": "2"}, {"oldText": "3", "newText": "4"}]});
        let (name, shown) = to_claude("edit", &pi);
        assert_eq!(from_claude(&name, Some(&shown), &pi), pi);
    }
}
