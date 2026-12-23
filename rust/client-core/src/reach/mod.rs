//! Opening a line channel to a host: its socket or ssh natively (`wire.reach` in Python), or the server it dials
//! out to, over a WebSocket, in the browser. Whatever the way, the channel carries Baude's newline-delimited JSON
//! frames one line at a time, so the connection above it is the same everywhere.

use std::{
    any::Any,
    pin::Pin,
    sync::{Arc, Mutex},
};

use futures_util::{Sink, Stream};

use crate::{
    connection::{Endpoint, Error},
    rt::MaybeSend,
};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
pub use browser::socket_base as browser_socket_base;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{runtime_dir, socket_path};

/// Carries one wire frame per item, without its newline.
pub trait Lines:
    Stream<Item = Result<String, Error>> + Sink<String, Error = Error> + MaybeSend
{
}
impl<T: Stream<Item = Result<String, Error>> + Sink<String, Error = Error> + MaybeSend + ?Sized>
    Lines for T
{
}

pub type Channel = Pin<Box<dyn Lines>>;

/// The tail of what the way there said on its own (ssh's stderr), to explain a failure.
pub type Diagnostics = Arc<Mutex<Vec<u8>>>;

pub struct Opened {
    pub channel: Channel,
    pub diagnostics: Diagnostics,
    /// How many bytes have come, whole lines or not: a long line still coming over a slow way isn't silence. (None
    /// counted in the browser, whose messages come whole.)
    pub heard: Arc<std::sync::atomic::AtomicU64>,
    /// Kept as long as the channel is: the ssh process and its stderr reader.
    pub keep: Box<dyn Any + Send>,
}

pub async fn open(endpoint: &Endpoint) -> Result<Opened, Error> {
    #[cfg(not(target_arch = "wasm32"))]
    return native::open(endpoint).await;
    #[cfg(target_arch = "wasm32")]
    return browser::open(endpoint).await;
}

/// This machine's socket is there. Never in the browser, which has no host process of its own.
pub fn here_socket_exists() -> bool {
    #[cfg(unix)]
    return socket_path().is_ok_and(|path| path.exists());
    #[cfg(windows)]
    return socket_path().is_ok_and(|path| match std::fs::metadata(&path) {
        Ok(_) => true,
        // ERROR_PIPE_BUSY (231) or ERROR_SHARING_VIOLATION (32) means the named pipe exists.
        Err(e) => matches!(e.raw_os_error(), Some(231 | 32)),
    });
    #[cfg(not(any(unix, windows)))]
    return false;
}
