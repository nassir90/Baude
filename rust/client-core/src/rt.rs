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

/// The runtime what makes it runs in, for work started later from threads outside it (a window's).
pub struct Home(#[cfg(not(target_arch = "wasm32"))] tokio::runtime::Handle);

impl Home {
    pub fn here() -> Self {
        Self(#[cfg(not(target_arch = "wasm32"))] tokio::runtime::Handle::current())
    }

    /// What's spawned runs in it till what this returns is dropped.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn enter(&self) -> tokio::runtime::EnterGuard<'_> {
        self.0.enter()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn enter(&self) {}

    /// [`spawn`] in it, from any thread.
    pub fn spawn(&self, future: impl Future<Output = ()> + MaybeSend + 'static) -> Task {
        #[cfg(not(target_arch = "wasm32"))]
        let _here = self.enter();
        spawn(future)
    }

    /// [`detach`] in it, from any thread.
    pub fn detach(&self, future: impl Future<Output = ()> + MaybeSend + 'static) {
        std::mem::forget(self.spawn(future));
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<tokio::runtime::Handle> for Home {
    fn from(handle: tokio::runtime::Handle) -> Self {
        Self(handle)
    }
}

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

/// A moment in local time, as far as the apps say it: its day (counted from 1970-01-01 there), date and clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    pub day: i64,
    pub year: i32,
    pub month: u8,
    pub date: u8,
    pub hour: u8,
    pub minute: u8,
    /// Monday is 0.
    pub weekday: u8,
}

/// A moment in local time: the system's time zone natively, the browser's in the page (which so needs no time
/// zone database of its own).
pub fn local(at: f64) -> Option<Local> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let at = jiff::Timestamp::from_second(at as i64).ok()?;
        let offset = jiff::tz::TimeZone::system().to_offset(at);
        let time = offset.to_datetime(at);
        let day = (at.as_second() + i64::from(offset.seconds())).div_euclid(86_400);
        Some(Local {
            day,
            year: i32::from(time.year()),
            month: time.month() as u8,
            date: time.day() as u8,
            hour: time.hour() as u8,
            minute: time.minute() as u8,
            weekday: time.weekday().to_monday_zero_offset() as u8,
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let date = js_sys::Date::new(&(at * 1000.0).into());
        if date.get_time().is_nan() {
            return None;
        }
        // (getTimezoneOffset is minutes behind UTC)
        let offset = -(date.get_timezone_offset() * 60.0) as i64;
        Some(Local {
            day: (at as i64 + offset).div_euclid(86_400),
            year: date.get_full_year() as i32,
            month: date.get_month() as u8 + 1,
            date: date.get_date() as u8,
            hour: date.get_hours() as u8,
            minute: date.get_minutes() as u8,
            weekday: ((date.get_day() + 6) % 7) as u8,
        })
    }
}
