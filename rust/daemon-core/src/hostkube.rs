//! The clusters here, for a head anywhere (baudelib/hostkube.py, with kubedata.py and lookupkube.py): kube's
//! answers and kube_follow's logs and watches.

use serde_json::Value;

use crate::{
    hostops::{Answer, Failure},
    server::{Host, Sender},
};

pub(crate) fn answer(_host: &Host, _msg: &Value) -> Answer {
    Err(Failure::Typed("NotImplementedError", "kube".into()))
}

/// kube_follow: a pod's log followed, or a kind's list watched, on this connection till it closes. Blocking.
pub(crate) fn follow(_host: &Host, msg: &Value, tx: &Sender) {
    let _ = tx.send(crate::server::error(
        msg,
        "NotImplementedError: kube_follow",
    ));
}

/// How many contexts the kubeconfig names (deps' kube_contexts probe), None for none.
pub(crate) fn context_count() -> Option<i64> {
    None
}
