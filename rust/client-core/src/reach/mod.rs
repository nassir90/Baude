//! Opening a line channel to a host: its socket or ssh natively (`wire.reach` in Python), or the server it dials
//! out to, over a WebSocket, in the browser. Whatever the way, the channel carries Baude's newline-delimited JSON
//! frames one line at a time, so the connection above it is the same everywhere.

use std::{
    any::Any,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures_util::{Sink, Stream};

use crate::{
    connection::{Endpoint, Error},
    rt::{Instant, MaybeSend},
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

/// When the other end was last heard from.
pub struct Heard {
    born: Instant,
    /// Milliseconds from born.
    at: AtomicU64,
}

impl Default for Heard {
    fn default() -> Self {
        Self { born: Instant::now(), at: AtomicU64::new(0) }
    }
}

impl Heard {
    pub fn hear(&self) {
        self.at.store(self.born.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    /// How long since.
    pub fn quiet(&self) -> Duration {
        self.born.elapsed().saturating_sub(Duration::from_millis(self.at.load(Ordering::Relaxed)))
    }
}

pub struct Opened {
    pub channel: Channel,
    pub diagnostics: Diagnostics,
    /// Told of bytes as they come, whole lines or not: a long line still coming over a slow way isn't silence. (Not in
    /// the browser, whose messages come whole.)
    pub heard: Arc<Heard>,
    /// Kept as long as the channel is: the ssh process and its stderr reader.
    pub keep: Box<dyn Any + Send>,
}

pub async fn open(endpoint: &Endpoint) -> Result<Opened, Error> {
    #[cfg(not(target_arch = "wasm32"))]
    return native::open(endpoint).await;
    #[cfg(target_arch = "wasm32")]
    return browser::open(endpoint).await;
}

/// A way to a host that's gone silent isn't gone by again: ssh's shared connection to it takes no more, so the next is
/// one of its own, not one that waits on it. What still goes over it is left.
pub async fn retire(endpoint: &Endpoint) {
    #[cfg(not(target_arch = "wasm32"))]
    native::retire(endpoint).await;
    #[cfg(target_arch = "wasm32")]
    let _ = endpoint;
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
