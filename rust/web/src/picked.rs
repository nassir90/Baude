//! The files picked on this page that go to their chat's host as files (client-core's filesend), by their ids: read a
//! piece at a time from where the browser has them. The page loaded again, they're gone from it, and are to be picked
//! again.

use std::{cell::RefCell, collections::HashMap};

use client_core::{copy::say, filesend::GivenFile, inboxask::Attachment, resend::Attached};

thread_local! {
    static PICKED: RefCell<HashMap<String, web_sys::File>> = RefCell::default();
}

/// An image's bytes in the message itself, at most (5 MB once base64-encoded, all the API takes).
const IMAGE_BYTES_MAX: usize = 3_750_000;

/// A file picked: in the message itself if it's a picture or a PDF the model reads, else, of any kind and size, for its
/// chat's host.
pub async fn picked(file: web_sys::File) -> Result<Attached, String> {
    let (name, kind, size) = (file.name(), file.type_(), file.size());
    let most = if kind == "application/pdf" { Attachment::BYTES } else { IMAGE_BYTES_MAX };
    if Attachment::taken(&kind) && size as usize <= most {
        let data = bytes(&file, &name).await?;
        return Ok(Attached::Inline(Attachment { name, media_type: kind, data }));
    }
    let given = GivenFile::new(name, size as u64, Default::default());
    PICKED.with_borrow_mut(|p| p.insert(given.id.clone(), file));
    Ok(Attached::File(given))
}

async fn bytes(blob: &web_sys::Blob, name: &str) -> Result<Vec<u8>, String> {
    let buffer = wasm_bindgen_futures::JsFuture::from(blob.array_buffer()).await.map_err(|e| {
        let why = js_sys::Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string()).unwrap_or_default();
        say("attachments.unread", &[("name", name.into()), ("why", why.into())])
    })?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// A piece of one.
pub async fn read(file: GivenFile, at: u64, most: usize) -> Result<Vec<u8>, String> {
    let picked = PICKED.with_borrow(|p| p.get(&file.id).cloned());
    let part = picked.and_then(|p| p.slice_with_f64_and_f64(at as f64, (at + most as u64) as f64).ok());
    match part {
        Some(part) => bytes(&part, &file.name).await,
        None => Err(say("attachments.pick_again", &[("name", file.name.as_str().into())])),
    }
}

/// Whether what's attached can still be sent from this page.
pub fn here(attached: &Attached) -> bool {
    match attached {
        Attached::Inline(_) => true,
        Attached::File(f) => PICKED.with_borrow(|p| p.contains_key(&f.id)),
    }
}

/// Taken off its box, or its host has it.
pub fn let_go(attached: &Attached) {
    if let Attached::File(f) = attached { PICKED.with_borrow_mut(|p| p.remove(&f.id)); }
}
