//! A request to a host from the window's thread: sent on the network's runtime, its first reply handed back on the
//! window's (Err: the host not reached, or gone before it answered: the transport's words).

use std::{future::Future, time::Duration};

use client_core::{connection::Client, network::Network};
use gtk4::glib;

/// How long a reply's waited for.
const WAIT: Duration = Duration::from_secs(60);

pub fn send<R, F, Fut>(
    network: &Network,
    host: &str,
    run: F,
    done: impl FnOnce(Result<R, String>) + 'static,
) where
    R: Send + 'static,
    F: FnOnce(Client) -> Fut + Send + 'static,
    Fut: Future<Output = R> + Send + 'static,
{
    let Some(client) = network.client(host) else {
        glib::idle_add_local_once(move || done(Err("the server isn't there".into())));
        return;
    };
    let task = tokio::spawn(async move {
        tokio::time::timeout(WAIT, run(client))
            .await
            .map_err(|_| "the server didn't answer".to_owned())
    });
    glib::spawn_future_local(async move {
        done(task.await.unwrap_or_else(|e| Err(e.to_string())));
    });
}
