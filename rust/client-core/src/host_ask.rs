//! One request to a host and its one answer, as Settings' pages and dialogs ask them: typed wire requests returning
//! typed replies or the host's error text (`say("host_status.no_answer")` / `connection_dropped`).

use std::time::Duration;

use baude_wire::{
    Message,
    types::{BrowserOpen, BrowserOpenOp, Error as WireError, Themes, ThemesOp},
};

use crate::{
    connection::{Client, Error as ConnError},
    copy::say,
    rt,
};

/// How long a page's request waits for its answer (wire.SILENT_S's role).
pub const ASK_TIMEOUT: Duration = Duration::from_secs(30);

/// Map a connection error to the host-status copy shown on pages.
pub fn conn_error(error: ConnError) -> String {
    match error {
        ConnError::Timeout => say("host_status.no_answer", &[]),
        ConnError::Closed => say("host_status.connection_dropped", &[]),
        ConnError::Protocol(why) => why,
        other => other.to_string(),
    }
}

/// Send a typed wire request and decode its expected reply type, returning user-facing error text on failure.
pub async fn call<Q: Message + Sync, R: Message>(
    client: Option<Client>,
    request: &Q,
) -> Result<R, String> {
    call_after(client, request, || std::future::ready(true)).await
}

pub(crate) async fn call_after<Q: Message + Sync, R: Message, F: std::future::Future<Output = bool>>(
    client: Option<Client>, request: &Q, ready: impl FnOnce() -> F,
) -> Result<R, String> {
    let Some(client) = client else {
        return Err(say("host_status.no_answer", &[]));
    };
    // (each op asked counted, its answer's wait its time: Settings → Telemetry's Slowest, P557-1)
    let asked = rt::now();
    let answer = match rt::timeout(ASK_TIMEOUT, client.call_after::<Q, R, _>(request, ready)).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(conn_error(error)),
        Err(_) => Err(say("host_status.no_answer", &[])),
    };
    // (not telemetry's own: the row that carries the counts would make one every minute, and sit in Slowest)
    if Q::OP != "telemetry" {
        crate::counters::add(baude_wire::types::TelemetryCountKind::Op, Q::OP, Some(rt::now() - asked));
    }
    answer
}

/// Send a typed wire request and return either its reply or its typed `WireError` (or transport error text).
pub async fn call_or_error<Q: Message + Sync, R: Message>(
    client: Option<Client>,
    request: &Q,
) -> Result<Result<R, Box<WireError>>, String> {
    let Some(client) = client else {
        return Err(say("host_status.no_answer", &[]));
    };
    match rt::timeout(ASK_TIMEOUT, client.call_or_error::<Q, R>(request)).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(conn_error(error)),
        Err(_) => Err(say("host_status.no_answer", &[])),
    }
}

/// Settings → Theme's ask: the themes the host has (themes.list).
pub fn themes_msg() -> Themes {
    Themes {
        op: ThemesOp::Value,
        req: None,
        trace: None,
    }
}

/// ☰ → Browser's ask on this machine: Emission's window brought to the front, else started (menufamily.open_browser).
pub fn browser_open_msg() -> BrowserOpen {
    BrowserOpen {
        op: BrowserOpenOp::Value,
        req: None,
        trace: None,
    }
}

/// Identifies one opening of Settings, even when the window stays alive.
#[derive(Clone, Default)]
pub struct SettingsVisit(std::sync::Arc<()>);

impl SettingsVisit {
    pub fn accepts(&self, request: &Self, open: bool) -> bool {
        open && std::sync::Arc::ptr_eq(&self.0, &request.0)
    }
}

#[test]
fn settings_replies_end_with_their_dialog() {
    let current = SettingsVisit::default();
    let request = current.clone();
    assert!(current.accepts(&request, true));
    assert!(!current.accepts(&request, false));
    let reopened = SettingsVisit::default();
    assert!(!reopened.accepts(&request, true));
    assert!(reopened.accepts(&reopened.clone(), true));
}
