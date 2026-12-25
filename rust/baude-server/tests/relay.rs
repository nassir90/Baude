#![cfg(unix)]
//! Reaches every state of a server with one host: signed out, signed in, a host paired and dialled in, a
//! connection through to it carrying lines both ways, refusals from another site, for another account's host or
//! a host that isn't dialled in, and unpairing cutting the connection and the host's token.

use std::{os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

use baude_server::{
    dial,
    http::{self, Options},
    relay::Relay,
    store::Store,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

async fn serve(store: Arc<Store>) -> String {
    let relay = Arc::new(Relay::new(store));
    let router = http::router(
        relay,
        Options {
            web: None,
            public_url: None,
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

/// A POST as a browser on the server's own page makes it, with its cookie if it has one: status, cookie set,
/// and body.
async fn post(
    url: &str,
    path: &str,
    cookie: Option<&str>,
    origin: &str,
    body: Value,
) -> (u16, Option<String>, Value) {
    let (url, path, cookie, origin) = (
        url.to_owned(),
        path.to_owned(),
        cookie.map(str::to_owned),
        origin.to_owned(),
    );
    tokio::task::spawn_blocking(move || {
        let mut request = ureq::post(format!("{url}{path}"))
            .config()
            .http_status_as_error(false)
            .build()
            .header("Origin", origin);
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        let mut response = request.send_json(body).unwrap();
        let set = response
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::to_owned);
        let body = response.body_mut().read_json().unwrap_or(Value::Null);
        (response.status().as_u16(), set, body)
    })
    .await
    .unwrap()
}

async fn socket(
    url: &str,
    path: &str,
    cookie: &str,
    origin: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut request = format!("{}{path}", url.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("cookie", HeaderValue::from_str(cookie).unwrap());
    request
        .headers_mut()
        .insert("origin", HeaderValue::from_str(origin).unwrap());
    connect_async(request).await.unwrap().0
}

/// The next text message, or the close's reason as Err.
async fn next(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Result<String, String> {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(20), socket.next())
            .await
            .expect("an answer in time");
        match message {
            Some(Ok(Message::Text(text))) => return Ok(text.to_string()),
            Some(Ok(Message::Close(frame))) => {
                return Err(frame.map(|f| f.reason.to_string()).unwrap_or_default());
            }
            Some(Ok(_)) => continue,
            Some(Err(error)) => return Err(error.to_string()),
            None => return Err(String::new()),
        }
    }
}

/// The next word of the account's hosts, its settings passed over.
async fn listed(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Result<String, String> {
    loop {
        let said = next(socket).await?;
        if !said.contains("\"server_settings\"") {
            return Ok(said);
        }
    }
}

/// The next word of the account's settings.
async fn settings(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    loop {
        let said: Value = serde_json::from_str(&next(socket).await.unwrap()).unwrap();
        if said["op"] == "server_settings" {
            return said["settings"].clone();
        }
    }
}

async fn change_settings(url: &str, cookie: Option<&str>, origin: &str, body: Value) -> u16 {
    let (url, cookie, origin) = (url.to_owned(), cookie.map(str::to_owned), origin.to_owned());
    tokio::task::spawn_blocking(move || {
        let mut request = ureq::patch(format!("{url}/api/settings"))
            .config()
            .http_status_as_error(false)
            .build()
            .header("Origin", origin);
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        request.send_json(body).unwrap().status().as_u16()
    })
    .await
    .unwrap()
}

/// Given an account's page open in two browsers, when a setting's changed in one, then the other's told, the settings
/// changed elsewhere meanwhile are kept, and no other account or site sees or changes them.
#[tokio::test(flavor = "multi_thread")]
async fn an_accounts_settings_are_the_same_in_every_browser() {
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(folder.path()).unwrap());
    store.add_account("ada", "correct horse").unwrap();
    store.add_account("bob", "battery staple").unwrap();
    let url = serve(Arc::clone(&store)).await;
    let origin = url.clone();
    let mut cookies = Vec::new();
    for (name, password) in [("ada", "correct horse"), ("ada", "correct horse"), ("bob", "battery staple")] {
        let (_, cookie, _) = post(&url, "/api/login", None, &origin, json!({"name": name, "password": password})).await;
        cookies.push(cookie.unwrap());
    }
    let mut one = socket(&url, "/api/hosts", &cookies[0], &origin).await;
    let mut other = socket(&url, "/api/hosts", &cookies[1], &origin).await;
    let mut bobs = socket(&url, "/api/hosts", &cookies[2], &origin).await;
    for page in [&mut one, &mut other, &mut bobs] {
        assert_eq!(settings(page).await, json!({}));
    }
    assert_eq!(change_settings(&url, Some(&cookies[0]), &origin, json!({"group_names": ["Work"]})).await, 204);
    assert_eq!(settings(&mut other).await, json!({"group_names": ["Work"]}));
    assert_eq!(change_settings(&url, Some(&cookies[1]), &origin, json!({"sidebar_group": "created"})).await, 204);
    assert_eq!(settings(&mut one).await, json!({"group_names": ["Work"]}));
    assert_eq!(settings(&mut one).await, json!({"group_names": ["Work"], "sidebar_group": "created"}));
    assert_eq!(change_settings(&url, Some(&cookies[1]), &origin, json!({"group_names": null})).await, 204);
    assert_eq!(settings(&mut one).await, json!({"sidebar_group": "created"}));

    assert_eq!(change_settings(&url, None, &origin, json!({"a": 1})).await, 401);
    assert_eq!(change_settings(&url, Some(&cookies[0]), "https://elsewhere.example", json!({"a": 1})).await, 403);
    assert_eq!(change_settings(&url, Some(&cookies[0]), &origin, json!({"a": "x".repeat(1 << 20)})).await, 413);
    assert!(store.settings("bob").is_empty());
    // (kept over a restart)
    let kept = Store::open(folder.path()).unwrap().settings("ada");
    assert_eq!(Value::Object(kept), json!({"sidebar_group": "created"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_dialled_in_is_reached_through_the_server() {
    let store = Arc::new(Store::in_memory());
    store.add_account("ada", "correct horse").unwrap();
    store.add_account("bob", "battery staple").unwrap();
    let url = serve(Arc::clone(&store)).await;
    let origin = url.clone();

    // Signed out, and signing in wrong or from another site.
    let (status, _, _) = post(&url, "/api/pairings", None, &origin, json!({})).await;
    assert_eq!(status, 401);
    let (status, _, _) = post(
        &url,
        "/api/login",
        None,
        &origin,
        json!({"name": "ada", "password": "wrong"}),
    )
    .await;
    assert_eq!(status, 401);
    let (status, _, _) = post(
        &url,
        "/api/login",
        None,
        "https://elsewhere.example",
        json!({"name": "ada", "password": "correct horse"}),
    )
    .await;
    assert_eq!(status, 403);

    let (status, cookie, _) = post(
        &url,
        "/api/login",
        None,
        &origin,
        json!({"name": "ada", "password": "correct horse"}),
    )
    .await;
    assert_eq!(status, 204);
    let cookie = cookie.expect("a sign-in cookie");
    let (_, bob, _) = post(
        &url,
        "/api/login",
        None,
        &origin,
        json!({"name": "bob", "password": "battery staple"}),
    )
    .await;
    let bob = bob.unwrap();

    // Another site's page can't make a pairing code with the cookie.
    let (status, _, _) = post(
        &url,
        "/api/pairings",
        Some(&cookie),
        "https://elsewhere.example",
        json!({}),
    )
    .await;
    assert_eq!(status, 403);
    let (status, _, pairing) = post(&url, "/api/pairings", Some(&cookie), &origin, json!({})).await;
    assert_eq!(status, 200);
    let code = pairing["code"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .replace('-', " ");

    // The host pairs (the code typed loosely), and can't use the code twice.
    let paired = dial::pair(&url, &code, "Fixture Host").await.unwrap();
    assert!(dial::pair(&url, &code, "Again").await.is_err());

    // Its host command: lines back as they came, as a stand-in for the host process.
    let folder = std::env::temp_dir().join(format!("baude-server-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let command = folder.join("host");
    std::fs::write(
        &command,
        "#!/bin/sh\nwhile IFS= read -r line; do printf '%s\\n' \"$line\"; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut hosts = socket(&url, "/api/hosts", &cookie, &origin).await;
    let listing: Value = serde_json::from_str(&listed(&mut hosts).await.unwrap()).unwrap();
    assert_eq!(listing["op"], "server_hosts");
    assert_eq!(listing["hosts"][0]["name"], "Fixture Host");
    assert_eq!(listing["hosts"][0]["online"], false);

    // Not dialled in yet: the connection is refused, saying why.
    let mut early = socket(
        &url,
        &format!("/api/hosts/{}/connect", paired.id),
        &cookie,
        &origin,
    )
    .await;
    assert!(next(&mut early).await.is_err());

    let dialling = tokio::spawn(dial::run(paired.clone(), command.clone()));
    let listing: Value = serde_json::from_str(&listed(&mut hosts).await.unwrap()).unwrap();
    assert_eq!(listing["hosts"][0]["online"], true);

    // Another account doesn't see or reach it.
    let mut theirs = socket(&url, "/api/hosts", &bob, &origin).await;
    let listing: Value = serde_json::from_str(&listed(&mut theirs).await.unwrap()).unwrap();
    assert_eq!(listing["hosts"], json!([]));
    let mut stolen = socket(
        &url,
        &format!("/api/hosts/{}/connect", paired.id),
        &bob,
        &origin,
    )
    .await;
    assert!(next(&mut stolen).await.is_err());

    // Through to the host and back, several connections at once.
    let mut a = socket(
        &url,
        &format!("/api/hosts/{}/connect", paired.id),
        &cookie,
        &origin,
    )
    .await;
    let mut b = socket(
        &url,
        &format!("/api/hosts/{}/connect", paired.id),
        &cookie,
        &origin,
    )
    .await;
    for n in 0..20 {
        let line = json!({"op": "hello", "req": n}).to_string();
        a.send(Message::Text(line.clone().into())).await.unwrap();
        b.send(Message::Text(format!("{{\"b\":{n}}}").into()))
            .await
            .unwrap();
        assert_eq!(next(&mut a).await.unwrap(), line);
        assert_eq!(next(&mut b).await.unwrap(), format!("{{\"b\":{n}}}"));
    }

    // The host dials in again (its control socket replaced): connections it carried before still work, and
    // unpairing still ends them.
    dialling.abort();
    let dialling = tokio::spawn(dial::run(paired.clone(), command.clone()));
    loop {
        let listing: Value = serde_json::from_str(&listed(&mut hosts).await.unwrap()).unwrap();
        if listing["hosts"][0]["online"] == true {
            break;
        }
    }
    a.send(Message::Text("{\"again\":1}".into())).await.unwrap();
    assert_eq!(next(&mut a).await.unwrap(), "{\"again\":1}");

    // Unpaired: the connection ends and the host's token stops working.
    let gone = delete(&url, &format!("/api/hosts/{}", paired.id), &cookie, &origin).await;
    assert_eq!(gone, 204);
    assert!(next(&mut a).await.is_err());
    loop {
        let listing: Value = serde_json::from_str(&listed(&mut hosts).await.unwrap()).unwrap();
        if listing["hosts"] == json!([]) {
            break;
        }
    }
    let mut request = format!("{}/api/dial", url.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {}", paired.token)).unwrap(),
    );
    assert!(connect_async(request).await.is_err());
    dialling.abort();

    // Signing out ends the connections opened under that sign-in.
    let (_, _, pairing) = post(&url, "/api/pairings", Some(&cookie), &origin, json!({})).await;
    let second = dial::pair(&url, pairing["code"].as_str().unwrap(), "Second")
        .await
        .unwrap();
    let dialling = tokio::spawn(dial::run(second.clone(), command.clone()));
    loop {
        let listing: Value = serde_json::from_str(&listed(&mut hosts).await.unwrap()).unwrap();
        if listing["hosts"][0]["online"] == true {
            break;
        }
    }
    let mut c = socket(
        &url,
        &format!("/api/hosts/{}/connect", second.id),
        &cookie,
        &origin,
    )
    .await;
    c.send(Message::Text("{\"c\":1}".into())).await.unwrap();
    assert_eq!(next(&mut c).await.unwrap(), "{\"c\":1}");
    let (status, _, _) = post(&url, "/api/logout", Some(&cookie), &origin, json!({})).await;
    assert_eq!(status, 204);
    assert!(next(&mut c).await.is_err());
    assert!(listed(&mut hosts).await.is_err());

    dialling.abort();
    let _ = std::fs::remove_dir_all(folder);
}

async fn delete(url: &str, path: &str, cookie: &str, origin: &str) -> u16 {
    let (address, cookie, origin) = (format!("{url}{path}"), cookie.to_owned(), origin.to_owned());
    tokio::task::spawn_blocking(move || {
        ureq::delete(address)
            .config()
            .http_status_as_error(false)
            .build()
            .header("Cookie", cookie)
            .header("Origin", origin)
            .call()
            .unwrap()
            .status()
            .as_u16()
    })
    .await
    .unwrap()
}

/// `baude-server account` changes the file while the server runs: the server takes the change up, and doesn't
/// write over it.
#[test]
fn the_account_command_reaches_a_running_server() {
    let folder = tempfile::tempdir().unwrap();
    let server = Store::open(folder.path()).unwrap();
    server.add_account("ada", "correct horse").unwrap();
    let token = server.sign_in("ada", "correct horse").unwrap();
    let command = Store::open(folder.path()).unwrap();
    command.add_account("bob", "battery staple").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    command.set_password("ada", "new password!").unwrap();
    assert!(server.signed_in(&token).is_none());
    assert!(server.sign_in("bob", "battery staple").is_some());
    command.remove_account("bob").unwrap();
    assert!(server.sign_in("bob", "battery staple").is_none());
    assert!(
        !Store::open(folder.path())
            .unwrap()
            .accounts()
            .contains(&"bob".to_owned())
    );
}
