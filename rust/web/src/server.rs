//! The Baude server this page came from: who is signed in, signing in and out, pairing codes, and the account's
//! host list, kept in the network as the server sends it.

use std::time::Duration;

use crate::settings::Saved;
use client_core::{
    network::Network,
    reach, rt,
    wire::types::{ServerAccount, ServerHosts, ServerPairing, ServerSettings, ServerSignIn},
};
use futures_util::StreamExt;
use gloo_net::{
    http::{Request, Response},
    websocket::{Message, WebSocketError, futures::WebSocket},
};
use serde_json::{Map, Value};

/// What went wrong with a request, as the server or the browser said it.
async fn error(response: Response) -> String {
    response
        .json::<Value>()
        .await
        .ok()
        .and_then(|body| body["error"].as_str().map(str::to_owned))
        .unwrap_or_else(|| response.status_text())
}

/// The account signed in, None when nobody is.
pub async fn me() -> Result<Option<String>, String> {
    let response = Request::get("/api/me")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match response.status() {
        200 => Ok(Some(
            response
                .json::<ServerAccount>()
                .await
                .map_err(|e| e.to_string())?
                .name,
        )),
        204 => Ok(None),
        _ => Err(error(response).await),
    }
}

pub async fn sign_in(name: String, password: String) -> Result<(), String> {
    let response = Request::post("/api/login")
        .json(&ServerSignIn { name, password })
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.ok() {
        Ok(())
    } else {
        Err(error(response).await)
    }
}

pub async fn sign_out() {
    let _ = Request::post("/api/logout").send().await;
}

/// A code for pairing a host with this account.
pub async fn pairing() -> Result<String, String> {
    let response = Request::post("/api/pairings")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.ok() {
        return Err(error(response).await);
    }
    Ok(response
        .json::<ServerPairing>()
        .await
        .map_err(|e| e.to_string())?
        .code)
}

/// Changes these of the account's settings (null: takes one away).
pub async fn change_settings(changed: &Map<String, Value>) -> Result<(), String> {
    let response = Request::patch("/api/settings")
        .json(changed)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.ok() { Ok(()) } else { Err(error(response).await) }
}

/// Keeps the network's hosts and the account's settings as the server lists them, for as long as the page is open: again after a drop,
/// the wait growing to 30 seconds. Calls signed_out and stops when the server says the sign-in has gone.
pub async fn follow_hosts(network: Network, saved: Saved, signed_out: impl Fn()) {
    let mut wait = Duration::from_secs(1);
    loop {
        let address = reach::browser_socket_base("").map(|base| format!("{base}/api/hosts"));
        if let Ok(mut socket) = address.and_then(|address| {
            WebSocket::open(&address)
                .map_err(|e| client_core::connection::Error::Protocol(e.to_string()))
        }) {
            while let Some(message) = socket.next().await {
                match message {
                    Ok(Message::Text(text)) => {
                        if let Ok(listing) = serde_json::from_str::<ServerHosts>(&text) {
                            network.listed("", &listing.hosts);
                            wait = Duration::from_secs(1);
                        } else if let Ok(said) = serde_json::from_str::<ServerSettings>(&text) {
                            saved.came(said.settings);
                        }
                    }
                    Ok(Message::Bytes(_)) => {}
                    Err(WebSocketError::ConnectionClose(close)) if close.code == 4000 => {
                        signed_out();
                        return;
                    }
                    Err(_) => break,
                }
            }
        }
        rt::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}
