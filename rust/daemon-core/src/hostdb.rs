//! The databases here, for a head anywhere (baudelib/hostdb.py, with schemadata.py).

use serde_json::Value;

use crate::{
    hostops::{Answer, Failure},
    server::Host,
};

pub(crate) fn answer(_host: &Host, _msg: &Value) -> Answer {
    Err(Failure::Typed("NotImplementedError", "databases".into()))
}
