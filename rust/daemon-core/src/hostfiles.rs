//! A chat's folder read for a head anywhere (baudelib/hostfiles.py): list_dir, git (gitread.py, lookupgit.py,
//! worktree.py) and signal_names (signalnames.py).

use serde_json::Value;

use crate::{
    hostops::{Answer, Failure},
    server::Host,
};

pub(crate) fn list_dir(_host: &Host, _msg: &Value) -> Answer {
    Err(Failure::Typed("NotImplementedError", "list_dir".into()))
}

pub(crate) fn git(_host: &Host, _msg: &Value) -> Answer {
    Err(Failure::Typed("NotImplementedError", "git".into()))
}

pub(crate) fn signal_names(_host: &Host, _msg: &Value) -> Answer {
    Err(Failure::Typed("NotImplementedError", "signal_names".into()))
}
