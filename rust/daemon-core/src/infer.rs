//! infer: an HTTP request from a member (or a head here) to one of this machine's providers, its answer sent back as
//! it comes (infer_head, infer_data, infer_end), as baudelib/mesh.py's _infer and _forward do it. On a blocking
//! thread of its own.

use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

use crate::{
    mlxserver, providers,
    server::{Sender, error, reply},
};

const INFER_S: u64 = 600;
const CHUNK: usize = 64 << 10;

/// infer, answered on tx as it comes.
pub(crate) fn infer(tx: Sender, host_name: String, msg: Value) {
    std::thread::Builder::new()
        .name("infer".into())
        .spawn(move || run(&tx, &host_name, &msg))
        .ok();
}

fn run(tx: &Sender, me: &str, msg: &Value) {
    let send = |v: Value| {
        let _ = tx.send(v);
    };
    let local = providers::local_providers();
    let p = local
        .iter()
        .find(|p| p["id"] == msg["provider"] && crate::models::truthy(&p["base_url"]));
    let path = match &msg["path"] {
        v if crate::models::truthy(v) => v.clone(),
        _ => json!("/"),
    };
    let method = if crate::models::truthy(&msg["method"]) {
        baude_wire::py::py_str(&msg["method"])
    } else {
        "POST".into()
    }
    .to_uppercase();
    let Some(p) = p else {
        let said = msg
            .get("provider")
            .map_or("None".to_owned(), baude_wire::py::repr);
        return send(error(msg, format!("no provider {said} on {me}")));
    };
    let ok_path = path.as_str().is_some_and(|s| {
        s.starts_with('/') && !s.contains("..") && !s.contains('\\') && !s.contains("://")
    });
    if !ok_path || !matches!(method.as_str(), "GET" | "POST") {
        return send(error(msg, "not a request for a provider"));
    }
    let path = path.as_str().unwrap();
    let mut headers: Vec<(String, String)> = msg["headers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| matches!(k.to_lowercase().as_str(), "content-type" | "accept"))
        .map(|(k, v)| (k.clone(), baude_wire::py::py_str(v)))
        .collect();
    let pid = p["id"].as_str().unwrap_or("");
    if let Some(key) = p["api_key"]
        .as_str()
        .filter(|k| !k.is_empty())
        .map(str::to_owned)
        .or_else(|| providers::endpoint_key(pid))
    {
        headers.push(("Authorization".into(), format!("Bearer {key}")));
    }
    let body = if method == "POST" {
        // (as Python's b64decode reads it: what isn't of base64's alphabet left out, its padding still needed)
        let raw: String = msg["body"]
            .as_str()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
            .collect();
        match base64::engine::general_purpose::STANDARD.decode(raw) {
            Ok(b) => Some(b),
            Err(_) => return send(error(msg, "its body isn't base64")),
        }
    } else {
        None
    };
    let name = baude_wire::py::py_str(&p["name"]);
    let mut user = None;
    if p["kind"] == "mlx" && method == "POST" {
        // (its one server, started for a request to it if no chat here has; a look, GET, doesn't start it)
        let want = serde_json::from_slice::<Value>(
            body.as_deref().filter(|b| !b.is_empty()).unwrap_or(b"{}"),
        )
        .ok()
        .map_or(Value::Null, |v| {
            if v.is_object() {
                v["model"].clone()
            } else {
                Value::Null
            }
        });
        let has = p["models"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|m| m.get("id").unwrap_or(&Value::Null) == &want);
        if !has {
            return send(error(
                msg,
                format!(
                    "{name} on {me} has no model {}",
                    baude_wire::py::repr(&want)
                ),
            ));
        }
        let mark = format!("mesh{}", hex::encode(rand_bytes()));
        if let Err(e) = mlxserver::join(&mark, || tx.is_closed()) {
            mlxserver::leave(&mark);
            return send(error(msg, format!("{name} on {me}: {e}")));
        }
        user = Some(mark);
    }
    forward(tx, msg, p, me, &name, &method, path, body, &headers);
    if let Some(mark) = user {
        mlxserver::leave(&mark);
    }
}

fn rand_bytes() -> [u8; 6] {
    let mut b = [0; 6];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b);
    b
}

#[allow(clippy::too_many_arguments)]
fn forward(
    tx: &Sender,
    msg: &Value,
    p: &Value,
    me: &str,
    name: &str,
    method: &str,
    path: &str,
    body: Option<Vec<u8>>,
    headers: &[(String, String)],
) {
    let send = |v: Value| {
        let _ = tx.send(v);
    };
    let url = format!(
        "{}{path}",
        p["base_url"].as_str().unwrap_or("").trim_end_matches('/')
    );
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(INFER_S)))
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .new_agent();
    let mut req = ureq::http::Request::builder().method(method).uri(&url);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let got = match req.body(body.unwrap_or_default()) {
        Ok(r) => agent.run(r),
        Err(e) => return send(error(msg, format!("{name} on {me}: {e}"))),
    };
    let resp = match got {
        Ok(r) => r,
        Err(e) => {
            return send(error(
                msg,
                format!("{name} on {me}: <urlopen error {}>", providers::reason(&e)),
            ));
        }
    };
    let mut head = serde_json::Map::new();
    if let Some(v) = resp
        .headers()
        .get("Content-Type")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
    {
        head.insert("Content-Type".into(), json!(v));
    }
    send(reply(
        msg,
        "infer_head",
        json!({"status": resp.status().as_u16(), "headers": head}),
    ));
    let mut reader = resp.into_body().into_reader();
    loop {
        match providers::read_chunk(&mut reader, CHUNK) {
            Ok(chunk) if chunk.is_empty() => break,
            Ok(chunk) => {
                if tx.is_closed() {
                    return; // (whoever asked has gone: the provider's let go of)
                }
                send(reply(
                    msg,
                    "infer_data",
                    json!({"data": base64::engine::general_purpose::STANDARD.encode(chunk)}),
                ));
            }
            Err(e) => {
                return send(error(
                    msg,
                    format!("{name} on {me}: {}", crate::state::os_text(&e, None)),
                ));
            }
        }
    }
    send(reply(msg, "infer_end", json!({})));
}
