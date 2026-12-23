//! The browser's one way to a host: a WebSocket to the Baude server the page came from (or another one), which
//! splices it to the host's own outbound connection. Each text message is one wire frame.

use futures_util::{SinkExt, TryStreamExt, future};
use gloo_net::websocket::{Message, WebSocketError, futures::WebSocket};

use super::{Diagnostics, Opened};
use crate::connection::{Endpoint, Error};

pub(super) async fn open(endpoint: &Endpoint) -> Result<Opened, Error> {
    let Endpoint::Server { url, host } = endpoint else {
        return Err(Error::Protocol(
            "the browser reaches hosts only through a Baude server".into(),
        ));
    };
    let address = format!("{}/api/hosts/{host}/connect", socket_base(url)?);
    let socket = WebSocket::open(&address).map_err(|error| Error::Protocol(error.to_string()))?;
    let channel = socket
        .sink_map_err(closed)
        .with(|line: String| future::ready(Ok::<_, Error>(Message::Text(line))))
        .map_err(closed)
        .try_filter_map(|message| {
            future::ready(match message {
                Message::Text(text) => Ok(Some(text)),
                Message::Bytes(bytes) => String::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| Error::Frame("a frame was not UTF-8".into())),
            })
        });
    Ok(Opened {
        channel: Box::pin(channel),
        diagnostics: Diagnostics::default(),
        heard: Default::default(),
        keep: Box::new(()),
    })
}

/// ws(s)://server for an http(s) address, or for the page's own server when `url` is empty.
pub fn socket_base(url: &str) -> Result<String, Error> {
    let url = if url.is_empty() {
        web_sys::window()
            .and_then(|window| window.location().origin().ok())
            .ok_or_else(|| Error::Protocol("the page has no address".into()))?
    } else {
        url.trim_end_matches('/').to_owned()
    };
    if let Some(rest) = url.strip_prefix("https://") {
        Ok(format!("wss://{rest}"))
    } else if let Some(rest) = url.strip_prefix("http://") {
        Ok(format!("ws://{rest}"))
    } else {
        Err(Error::Protocol(format!("{url} is not a web address")))
    }
}

/// The server's reason for closing, which says what happened (the host isn't dialled in, the sign-in ran out).
fn closed(error: WebSocketError) -> Error {
    match error {
        WebSocketError::ConnectionClose(close) if !close.reason.is_empty() => {
            Error::Protocol(close.reason)
        }
        WebSocketError::ConnectionClose(_) => Error::Closed,
        other => Error::Protocol(other.to_string()),
    }
}
