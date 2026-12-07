//! The little of an async runtime client-core needs, on Tokio natively and on the browser's event loop in
//! WebAssembly: spawning a task that stops when its handle is dropped, sleeping, timeouts and the clock.

use std::{future::Future, time::Duration};

use futures_util::future::{AbortHandle, Abortable};
pub use web_time::{Instant, SystemTime, UNIX_EPOCH};

/// `Send` where tasks may move between threads (natively), nothing in the browser, whose futures hold
/// JavaScript values and stay on its one thread.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

/// A running task, stopped when this is dropped.
pub struct Task(AbortHandle);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs a future in the background until it ends or its `Task` is dropped. Natively it needs a Tokio runtime.
pub fn spawn(future: impl Future<Output = ()> + MaybeSend + 'static) -> Task {
    let (handle, registration) = AbortHandle::new_pair();
    let future = async move {
        let _ = Abortable::new(future, registration).await;
    };
    #[cfg(not(target_arch = "wasm32"))]
    tokio::spawn(future);
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(future);
    Task(handle)
}

/// Runs a future to its end in the background, with no handle to stop it.
pub fn detach(future: impl Future<Output = ()> + MaybeSend + 'static) {
    std::mem::forget(spawn(future));
}

pub async fn sleep(duration: Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(duration).await;
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::sleep(duration).await;
}

pub struct Elapsed;

/// The future's output, or Elapsed once the duration has passed first.
pub async fn timeout<T>(duration: Duration, future: impl Future<Output = T>) -> Result<T, Elapsed> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        tokio::time::timeout(duration, future)
            .await
            .map_err(|_| Elapsed)
    }
    #[cfg(target_arch = "wasm32")]
    {
        use futures_util::future::{Either, select};
        let future = std::pin::pin!(future);
        let sleep = std::pin::pin!(sleep(duration));
        match select(future, sleep).await {
            Either::Left((value, _)) => Ok(value),
            Either::Right(_) => Err(Elapsed),
        }
    }
}

/// Ticks every period, the first a period from now. A tick missed while busy is taken late, not doubled up.
pub struct Interval {
    period: Duration,
    next: Instant,
}

impl Interval {
    pub fn new(period: Duration) -> Self {
        Self {
            period,
            next: Instant::now() + period,
        }
    }

    pub async fn tick(&mut self) {
        let now = Instant::now();
        if self.next > now {
            sleep(self.next - now).await;
        }
        self.next = Instant::now().max(self.next) + self.period;
    }
}

/// Seconds since the Unix epoch.
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}
