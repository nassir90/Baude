//! infer: an HTTP request from a member (or a head here) to one of this machine's providers, its answer sent back as
//! it comes (infer_head, infer_data, infer_end), as baudelib/mesh.py's _infer and _forward do it. On a blocking
//! thread of its own.

use std::{collections::BTreeMap, time::Duration};

use base64::Engine;
use baude_wire::{Outgoing, types as wire};
use serde_json::Value;

use crate::{
    mlxserver, providers,
    server::{Req, Sender, failed, send_on},
};

const INFER_S: u64 = 600;
const CHUNK: usize = 64 << 10;

/// infer, answered on tx as it comes.
pub(crate) fn infer(tx: Sender, host_name: String, asked: wire::Infer) {
    tokio::task::spawn_blocking(move || run(&tx, &host_name, &asked));
}

fn run(tx: &Sender, me: &str, asked: &wire::Infer) {
    let req = asked.req.clone();
    let send = |m: Outgoing| {
        send_on(tx, m);
    };
    let error = |said: String| -> Outgoing { failed(req.clone(), said).into() };
    let local = providers::local_providers();
    let p = local.iter().find(|p| {
        asked.provider.as_deref() == Some(p.id.as_str())
            && p.base_url
                .as_ref()
                .and_then(|u| u.as_deref())
                .is_some_and(|s| !s.is_empty())
    });
    let path = asked.path.as_deref().filter(|p| !p.is_empty()).unwrap_or("/");
    let method = asked.method.as_deref().filter(|m| !m.is_empty()).unwrap_or("POST").to_uppercase();
    let Some(p) = p else {
        let said = asked.provider.as_ref().map_or("None".to_owned(), |p| serde_json::to_string(p).unwrap_or_default());
        return send(error(format!("no provider {said} on {me}")));
    };
    let ok_path = path.starts_with('/') && !path.contains("..") && !path.contains('\\') && !path.contains("://");
    if !ok_path || !matches!(method.as_str(), "GET" | "POST") {
        return send(error("not a request for a provider".into()));
    }
    let mut headers: Vec<(String, String)> = asked
        .headers
        .iter()
        .flatten()
        .filter(|(k, _)| matches!(k.to_lowercase().as_str(), "content-type" | "accept"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let pid = p.id.as_str();
    if let Some(key) = providers::endpoint_key(pid) {
        headers.push(("Authorization".into(), format!("Bearer {key}")));
    }
    let body = if method == "POST" {
        match crate::text::b64_decode(asked.body.as_deref().unwrap_or("")) {
            Ok(b) => Some(b),
            Err(_) => return send(error("its body isn't base64".into())),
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
            return send(error(format!("{name} on {me} has no model {}", crate::text::json_str(&want))));
        }
        let mark = format!("mesh{}", hex::encode(rand_bytes()));
        if let Err(e) = mlxserver::join(Some(&mark), |_| {}, || tx.is_closed()) {
            mlxserver::leave(Some(&mark));
            return send(error(format!("{name} on {me}: {e}")));
        }
        user = Some(mark);
    }
    forward(tx, req, p, me, &name, &method, path, body, &headers);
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
    asked: Req,
    p: &wire::Provider,
    me: &str,
    name: &str,
    method: &str,
    path: &str,
    body: Option<Vec<u8>>,
    headers: &[(String, String)],
) {
    let send = |m: Outgoing| {
        send_on(tx, m);
    };
    let error = |said: String| -> Outgoing { failed(asked.clone(), said).into() };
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
        Err(e) => return send(error(format!("{name} on {me}: {e}"))),
    };
    let resp = match got {
        Ok(r) => r,
        Err(e) => {
            return send(error(format!("{name} on {me}: <urlopen error {}>", providers::reason(&e))));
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
    send(Outgoing::from(wire::InferHead {
        req: asked.clone(),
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
                send(Outgoing::from(wire::InferData {
                    req: asked.clone(),
                    data: Some(base64::engine::general_purpose::STANDARD.encode(chunk)),
                    ..Default::default()
                }));
            }
            Err(e) => {
                return send(error(format!("{name} on {me}: {}", crate::state::os_text(&e, None))));
            }
        }
    }
    send(wire::InferEnd { req: asked, ..Default::default() }.into());
}
