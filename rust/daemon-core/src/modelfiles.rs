//! A model's files here, served to another host's runtime (mesh.files with baudelib/modelfiles.py): an HTTP-like
//! request on the wire answered as infer_head, infer_data and infer_end.

use serde_json::Value;

use crate::server::{Host, Sender, error};

pub(crate) fn serve(_host: &Host, msg: &Value, tx: Sender) {
    let _ = tx.send(error(msg, "NotImplementedError: files"));
}
