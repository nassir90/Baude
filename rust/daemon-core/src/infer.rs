//! infer: an HTTP request from a member (or a head here) to one of this machine's providers, its answer sent back as
//! it comes (infer_head, infer_data, infer_end), as baudelib/mesh.py's _infer and _forward do it. On a blocking
//! thread of its own.

use std::{collections::BTreeMap, time::Duration};

use base64::Engine;
use baude_wire::types as wire;
use serde_json::{Value, json};

use crate::{
    mlxserver, providers,
    server::{Sender, error, req_of},
    state::encode,
};

const INFER_S: u64 = 600;
const CHUNK: usize = 64 << 10;

/// infer, answered on tx as it comes.
pub(crate) fn infer(tx: Sender, host_name: String, msg: Value) {
    tokio::task::spawn_blocking(move || run(&tx, &host_name, &msg));
}

fn run(tx: &Sender, me: &str, msg: &Value) {
    let send = |v: Value| {
        let _ = tx.send(v);
    };
    let local = providers::local_providers();
    let p = local.iter().find(|p| {
        msg["provider"].as_str() == Some(p.id.as_str())
            && p.base_url
                .as_ref()
                .and_then(|u| u.as_deref())
                .is_some_and(|s| !s.is_empty())
    });
    let path = match &msg["path"] {
        v if crate::models::truthy(v) => v.clone(),
        _ => json!("/"),
    };
    let method = if crate::models::truthy(&msg["method"]) {
        crate::text::str_of(&msg["method"])
    } else {
        "POST".into()
    }
    .to_uppercase();
    let Some(p) = p else {
        let said = msg
            .get("provider")
            .map_or("None".to_owned(), crate::text::json_str);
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
        .map(|(k, v)| (k.clone(), crate::text::str_of(v)))
        .collect();
    let pid = p.id.as_str();
    if let Some(key) = providers::endpoint_key(pid) {
        headers.push(("Authorization".into(), format!("Bearer {key}")));
    }
    let body = if method == "POST" {
        match crate::text::b64_decode(msg["body"].as_str().unwrap_or("")) {
            Ok(b) => Some(b),
            Err(_) => return send(error(msg, "its body isn't base64")),
        }
    } else {
        None
    };
    let name = p.name.clone().unwrap_or_default();
    let mut user = None;
    if p.kind.as_deref() == Some("mlx") && method == "POST" {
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
        let has = p
            .models
            .iter()
            .flatten()
            .any(|m| want.as_str().is_some() && m.id.as_deref() == want.as_str());
        if !has {
            return send(error(
                msg,
                format!(
                    "{name} on {me} has no model {}",
                    crate::text::json_str(&want)
                ),
            ));
        }
        let mark = format!("mesh{}", hex::encode(rand_bytes()));
        if let Err(e) = mlxserver::join(Some(&mark), |_| {}, || tx.is_closed()) {
            mlxserver::leave(Some(&mark));
            return send(error(msg, format!("{name} on {me}: {e}")));
        }
        user = Some(mark);
    }
    forward(tx, msg, p, me, &name, &method, path, body, &headers);
    if let Some(mark) = user {
        mlxserver::leave(Some(&mark));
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
    p: &wire::Provider,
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
        p.base_url
            .as_ref()
            .and_then(|u| u.as_deref())
            .unwrap_or("")
            .trim_end_matches('/')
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
    let mut head = BTreeMap::new();
    if let Some(v) = resp
        .headers()
        .get("Content-Type")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
    {
        head.insert("Content-Type".into(), Value::String(v.to_owned()));
    }
    send(encode(wire::InferHead {
        req: req_of(msg),
        status: Some(i64::from(resp.status().as_u16()).into()),
        headers: Some(head),
        ..Default::default()
    }));
    let mut reader = resp.into_body().into_reader();
    loop {
        match providers::read_chunk(&mut reader, CHUNK) {
            Ok(chunk) if chunk.is_empty() => break,
            Ok(chunk) => {
                if tx.is_closed() {
                    return; // (whoever asked has gone: the provider's let go of)
                }
                send(encode(wire::InferData {
                    req: req_of(msg),
                    data: Some(base64::engine::general_purpose::STANDARD.encode(chunk)),
                    ..Default::default()
                }));
            }
            Err(e) => {
                return send(error(
                    msg,
                    format!("{name} on {me}: {}", crate::state::os_text(&e, None)),
                ));
            }
        }
    }
    send(encode(wire::InferEnd {
        req: req_of(msg),
        ..Default::default()
    }));
}
