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
    let listing: Value = serde_json::from_str(&next(&mut hosts).await.unwrap()).unwrap();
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
    let listing: Value = serde_json::from_str(&next(&mut hosts).await.unwrap()).unwrap();
    assert_eq!(listing["hosts"][0]["online"], true);

    // Another account doesn't see or reach it.
    let mut theirs = socket(&url, "/api/hosts", &bob, &origin).await;
    let listing: Value = serde_json::from_str(&next(&mut theirs).await.unwrap()).unwrap();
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

    // Unpaired: the connection ends and the host's token stops working.
    let gone = delete(&url, &format!("/api/hosts/{}", paired.id), &cookie, &origin).await;
    assert_eq!(gone, 204);
    assert!(next(&mut a).await.is_err());
    let listing: Value = serde_json::from_str(&next(&mut hosts).await.unwrap()).unwrap();
    assert_eq!(listing["hosts"], json!([]));
    let mut request = format!("{}/api/dial", url.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {}", paired.token)).unwrap(),
    );
    assert!(connect_async(request).await.is_err());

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
