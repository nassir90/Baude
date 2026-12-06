//! Docker here, for a head anywhere (baudelib/hostdocker.py): docker's answers and docker_follow's logs.

use serde_json::Value;

use crate::{
    hostops::{Answer, Failure},
    server::{Host, Sender},
};

pub(crate) fn answer(_host: &Host, _msg: &Value) -> Answer {
    Err(Failure::Typed("NotImplementedError", "docker".into()))
}

/// docker_follow: a container's or a Compose project's log followed on this connection till it closes. Blocking.
pub(crate) fn follow(_host: &Host, msg: &Value, tx: &Sender) {
    let _ = tx.send(crate::server::error(
        msg,
        "NotImplementedError: docker_follow",
    ));
}
