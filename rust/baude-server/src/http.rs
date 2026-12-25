//! The server's HTTP face: signing in, the account's hosts, pairing, hosts dialling in, connections through to
//! them, and Baude for the Web's own files.
//!
//! Browsers are signed in with an HttpOnly, SameSite=Strict cookie; a request from a browser on another site
//! (its Origin not this server) is refused, so no other page can act with it. Hosts use the bearer token they
//! were given when they paired.

use std::{path::PathBuf, sync::Arc};

use axum::{
    Json, Router,
    extract::{Path, State, WebSocketUpgrade, ws::Message},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use baude_wire::types::{ServerAccount, ServerPair, ServerPaired, ServerPairing, ServerSettings, ServerSignIn};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tower_http::services::{ServeDir, ServeFile};

use crate::{
    copy,
    relay::Relay,
    store::{Refused, SIGN_IN_LASTS},
};

const COOKIE: &str = "baude_session";

pub struct Options {
    /// Baude for the Web's built files, served for every other path.
    pub web: Option<PathBuf>,
    /// The address browsers use (https://…), when it isn't the Host they send: behind a proxy that rewrites it.
    pub public_url: Option<String>,
}

#[derive(Clone)]
struct App {
    relay: Arc<Relay>,
    public_url: Option<String>,
}

pub fn router(relay: Arc<Relay>, options: Options) -> Router {
    let app = App {
        relay,
        public_url: options.public_url,
    };
    let api = Router::new()
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/settings", patch(change_settings))
        .route("/api/hosts", get(hosts))
        .route("/api/hosts/{id}", delete(unpair))
        .route("/api/hosts/{id}/connect", get(connect))
        .route("/api/pairings", post(pairing))
        .route("/api/pair", post(pair))
        .route("/api/dial", get(dial))
        .route("/api/dial/{stream}", get(dial_stream))
        .with_state(app);
    match options.web {
        Some(web) => {
            let index = web.join("index.html");
            api.fallback_service(ServeDir::new(web).fallback(ServeFile::new(index)))
        }
        None => api,
    }
}

fn refuse(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({"error": error}))).into_response()
}

/// A browser on another site's page isn't let act with this server's cookie.
fn same_site(app: &App, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) else {
        // Browsers always send Origin on these requests; an app that isn't a browser has no cookie to misuse.
        return true;
    };
    let origin_host = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    match &app.public_url {
        Some(public) => {
            public
                .trim_end_matches('/')
                .split_once("://")
                .map(|(_, rest)| rest)
                == Some(origin_host)
        }
        None => headers
            .get(header::HOST)
            .and_then(|host| host.to_str().ok())
            .is_some_and(|host| host == origin_host),
    }
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            (name == COOKIE).then(|| value.to_owned())
        })
}

/// The account a browser is signed in as, if the request may act for it.
fn account(app: &App, headers: &HeaderMap) -> Result<String, Response> {
    if !same_site(app, headers) {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "another site's page can't use this server",
        ));
    }
    cookie_token(headers)
        .and_then(|token| app.relay.store.signed_in(&token))
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, &copy::say("server.signed_out")))
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

fn secure(app: &App, headers: &HeaderMap) -> bool {
    app.public_url
        .as_deref()
        .is_some_and(|url| url.starts_with("https://"))
        || headers
            .get("x-forwarded-proto")
            .is_some_and(|proto| proto == "https")
}

fn session_cookie(app: &App, headers: &HeaderMap, token: &str, lasts: u64) -> HeaderValue {
    let secure = if secure(app, headers) { "; Secure" } else { "" };
    let value =
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={lasts}{secure}");
    HeaderValue::from_str(&value).expect("a cookie of URL-safe characters")
}

async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<ServerSignIn>,
) -> Response {
    if !same_site(&app, &headers) {
        return refuse(
            StatusCode::FORBIDDEN,
            "another site's page can't use this server",
        );
    }
    let store = Arc::clone(&app.relay.store);
    let token = tokio::task::spawn_blocking(move || store.sign_in(&body.name, &body.password))
        .await
        .ok()
        .flatten();
    match token {
        Some(token) => {
            let cookie = session_cookie(&app, &headers, &token, SIGN_IN_LASTS.as_secs());
            ([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response()
        }
        None => refuse(StatusCode::UNAUTHORIZED, &copy::say("server.wrong")),
    }
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Response {
    if !same_site(&app, &headers) {
        return refuse(
            StatusCode::FORBIDDEN,
            "another site's page can't use this server",
        );
    }
    if let Some(token) = cookie_token(&headers) {
        app.relay.store.sign_out(&token);
    }
    let cookie = session_cookie(&app, &headers, "", 0);
    ([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response()
}

/// Who is signed in; No Content when nobody is (not a refusal: the page asks before it shows the sign-in).
async fn me(State(app): State<App>, headers: HeaderMap) -> Response {
    if !same_site(&app, &headers) {
        return refuse(
            StatusCode::FORBIDDEN,
            "another site's page can't use this server",
        );
    }
    match cookie_token(&headers).and_then(|token| app.relay.store.signed_in(&token)) {
        Some(name) => Json(ServerAccount { name }).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

/// Some of the account's settings changed: every page it has open is told.
async fn change_settings(
    State(app): State<App>,
    headers: HeaderMap,
    Json(changed): Json<Map<String, Value>>,
) -> Response {
    let account = match account(&app, &headers) {
        Ok(account) => account,
        Err(refused) => return refused,
    };
    match app.relay.store.change_settings(&account, changed) {
        Ok(()) => {
            app.relay.changed();
            StatusCode::NO_CONTENT.into_response()
        }
        Err(refused @ Refused::LongSettings) => refuse(StatusCode::PAYLOAD_TOO_LARGE, &refused.to_string()),
        Err(refused) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &refused.to_string()),
    }
}

/// The account's settings and its hosts, sent at once and again on every change, until the sign-in ends.
async fn hosts(State(app): State<App>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let account = match account(&app, &headers) {
        Ok(account) => account,
        Err(refused) => return refused,
    };
    let token = cookie_token(&headers).unwrap_or_default();
    upgrade.on_upgrade(move |socket| async move {
        let (mut tx, mut rx) = socket.split();
        let mut changes = app.relay.changes();
        let mut send = true;
        let mut told = None;
        loop {
            if app.relay.store.signed_in(&token).is_none() {
                let _ = tx.send(crate::relay::close(&copy::say("server.signed_out"))).await;
                return;
            }
            if send {
                let settings = app.relay.store.settings(&account);
                if told.as_ref() != Some(&settings) {
                    let said = ServerSettings { op: Default::default(), settings: settings.clone().into_iter().collect() };
                    let said = serde_json::to_string(&said).unwrap_or_default();
                    if tx.send(Message::Text(said.into())).await.is_err() {
                        return;
                    }
                    told = Some(settings);
                }
                let listing = serde_json::to_string(&app.relay.listing(&account)).unwrap_or_default();
                if tx.send(Message::Text(listing.into())).await.is_err() {
                    return;
                }
            }
            // (sent again on a change; the sign-in looked at again every PING_S too, so one that's ended closes it)
            tokio::select! {
                changed = changes.changed() => { if changed.is_err() { return } send = true; }
                message = rx.next() => { if !matches!(message, Some(Ok(_))) { return } send = false; }
                _ = tokio::time::sleep(std::time::Duration::from_secs(baude_wire::constants::PING_S as u64)) => send = false,
            }
        }
    })
}

async fn connect(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    match account(&app, &headers) {
        Ok(account) => {
            let token = cookie_token(&headers).unwrap_or_default();
            upgrade.on_upgrade(move |socket| app.relay.connect(account, token, id, socket))
        }
        Err(refused) => refused,
    }
}

async fn pairing(State(app): State<App>, headers: HeaderMap) -> Response {
    match account(&app, &headers) {
        Ok(account) => Json(ServerPairing {
            code: app.relay.store.pairing_code(&account),
        })
        .into_response(),
        Err(refused) => refused,
    }
}

async fn unpair(State(app): State<App>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let account = match account(&app, &headers) {
        Ok(account) => account,
        Err(refused) => return refused,
    };
    match app.relay.store.unpair(&account, &id) {
        Ok(true) => {
            app.relay.drop_host(&id);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => refuse(StatusCode::NOT_FOUND, &copy::say("server.host_unknown")),
        Err(error) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

async fn pair(State(app): State<App>, Json(body): Json<ServerPair>) -> Response {
    match app.relay.store.pair(&body.code, &body.name) {
        Ok((host, token)) => {
            app.relay.changed();
            Json(ServerPaired { id: host.id, token }).into_response()
        }
        Err(refused) => refuse(StatusCode::FORBIDDEN, &refused.to_string()),
    }
}

async fn dial(State(app): State<App>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    match bearer(&headers).and_then(|token| app.relay.store.host_by_token(token)) {
        Some(host) => upgrade.on_upgrade(move |socket| app.relay.clone().control(host, socket)),
        None => refuse(
            StatusCode::UNAUTHORIZED,
            "this host isn't paired with the server",
        ),
    }
}

async fn dial_stream(
    State(app): State<App>,
    Path(stream): Path<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    match bearer(&headers).and_then(|token| app.relay.store.host_by_token(token)) {
        Some(host) => upgrade.on_upgrade(move |socket| async move {
            app.relay.arrived(&host, &stream, socket);
        }),
        None => refuse(
            StatusCode::UNAUTHORIZED,
            "this host isn't paired with the server",
        ),
    }
}
