//! A desktop app's panics kept, not lost (owner, 2026-12-14: GPUI "dying under the hood and left in an invalid
//! state" with no crash report): each one written to the app's panic log (<state>/baude/<app>-panics.log, its time,
//! thread, message, place and backtrace) and queued as a telemetry error, told to this machine's host with the app's
//! next telemetry (telemetry_events::Recorder takes them), so the Telemetry page's Errors shows it. A panic in a task
//! the app goes on without (a tokio task's, an update's caught) is one of these too.

use std::{io::Write, path::PathBuf, sync::Mutex};

use baude_wire::types::{TelemetryError, TelemetryErrorApp, TelemetryErrorKind};

static PANICS: Mutex<Vec<TelemetryError>> = Mutex::new(Vec::new());

/// Where an app's panics are written.
pub fn log_path(app: &str) -> Option<PathBuf> {
    use etcetera::BaseStrategy;
    let strategy = etcetera::choose_base_strategy().ok()?;
    Some(strategy.state_dir().unwrap_or_else(|| strategy.data_dir()).join("baude").join(format!("{app}-panics.log")))
}

/// The panic hook put in (once): every panic logged and queued, the hook there before still run.
pub fn install(app: &'static str) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            before(info);
            let payload = info.payload();
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".to_owned());
            let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
            let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            let now = crate::when::now();
            let at = serde_json::Number::from_f64(now).unwrap_or_else(|| 0.into());
            if let Some(path) = log_path(app) {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                    let _ = writeln!(f, "--- {now:.0} thread {thread} at {place}\n{message}\n{trace}");
                }
            }
            let kind = if thread == "main" { TelemetryErrorKind::Exception } else { TelemetryErrorKind::Thread };
            let first = message.lines().next().unwrap_or_default().to_owned();
            let error = TelemetryError {
                app: match app {
                    "record" => TelemetryErrorApp::Record,
                    "emission" => TelemetryErrorApp::Emission,
                    _ => TelemetryErrorApp::Baude,
                },
                kind,
                r#type: "panic".into(),
                message: format!("{first} (thread {thread})"),
                fingerprint: format!("panic@{place}"),
                stack: Some(trace.lines().filter(|l| l.contains(" at ")).take(20).map(|l| l.trim().to_owned()).collect()),
                count: 1.into(),
                first: at.clone(),
                last: at.clone(),
                ..Default::default()
            };
            if let Ok(mut queued) = PANICS.lock() {
                // (the same one again: counted, not queued twice)
                if let Some(e) = queued.iter_mut().find(|e| e.fingerprint == error.fingerprint) {
                    e.count = (e.count.as_i64().unwrap_or(1) + 1).into();
                    e.last = at.clone();
                } else if queued.len() < 50 {
                    queued.push(error);
                }
            }
        }));
    });
}

/// Panics taken that weren't told after all (the host wasn't there): queued again, first.
pub fn give_back(mut errors: Vec<TelemetryError>) {
    if let Ok(mut queued) = PANICS.lock() {
        errors.append(&mut queued);
        errors.truncate(50);
        *queued = errors;
    }
}

/// The panics queued since last asked, taken.
pub fn take() -> Vec<TelemetryError> {
    PANICS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}
