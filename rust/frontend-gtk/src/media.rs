//! Pictures and clips drawn in a widget (inboxview.show_media, still_texture): a still decoded once, its longest side
//! STILL_EDGE logical pixels at most, for every widget that shows it; a GIF's frames advanced; an MP4 played without
//! sound, looping. A picture shown is clickable: it opens large (lightbox::open), stepping through the others in what
//! it's in (an ask's, the gallery's: the nearest widget with the css class image-group).

use std::{
    cell::RefCell,
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gtk::{gdk, gdk_pixbuf, gio, glib, prelude::*};
use gtk4 as gtk;

/// A still's longest side, in logical pixels, as it's decoded (the large view decodes its own, whole).
const STILL_EDGE: i32 = 1100;
/// Decoded stills kept, at most this many bytes of them (the least lately used let go of).
const STILLS_BYTES: usize = 192 << 20;

thread_local! {
    static STILLS: RefCell<VecDeque<((u64, i32), gdk::Texture)>> = RefCell::default();
}

/// What a picture widget shows, for the large view: its bytes, its type, what it's called, and the key it's known by in
/// what it's in (one picture shown twice, in an ask's body and its previews, is stepped through once).
#[derive(Clone)]
pub struct Media {
    pub bytes: Arc<Vec<u8>>,
    pub mime: String,
    pub alt: String,
    pub key: String,
}

const MEDIA: &str = "baude-media";

/// The Media a widget shows, if it shows one.
pub fn media_of(widget: &impl IsA<gtk::Widget>) -> Option<Media> {
    // SAFETY: only set by `show`, always as a Media.
    unsafe {
        widget
            .as_ref()
            .data::<Media>(MEDIA)
            .map(|m| m.as_ref().clone())
    }
}

fn digest(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// A picture's (width, height) as its bytes say, without decoding it.
pub fn size_of(bytes: &[u8]) -> Option<(i32, i32)> {
    let loader = gdk_pixbuf::PixbufLoader::new();
    let got: Rc<RefCell<Option<(i32, i32)>>> = Rc::default();
    let put = Rc::clone(&got);
    loader.connect_size_prepared(move |_, w, h| {
        put.replace(Some((w, h)));
    });
    for chunk in bytes.chunks(4096) {
        if loader.write(chunk).is_err() || got.borrow().is_some() {
            break;
        }
    }
    let _ = loader.close();
    got.take()
}

/// A still's texture, its longest side STILL_EDGE logical pixels at most at this scale, decoded once for all that show
/// it.
pub fn still_texture(bytes: &[u8], scale: i32) -> Option<gdk::Texture> {
    let edge = STILL_EDGE * scale.max(1);
    let key = (digest(bytes), edge);
    if let Some(tex) = STILLS.with(|s| {
        let mut s = s.borrow_mut();
        let at = s.iter().position(|(k, _)| *k == key)?;
        let item = s.remove(at)?;
        let tex = item.1.clone();
        s.push_back(item);
        Some(tex)
    }) {
        return Some(tex);
    }
    let tex = match size_of(bytes) {
        Some((w, h)) if w.max(h) <= edge => {
            gdk::Texture::from_bytes(&glib::Bytes::from(bytes)).ok()?
        }
        _ => {
            let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(bytes));
            let pixbuf =
                gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, edge, edge, true, gio::Cancellable::NONE).ok()?;
            #[allow(deprecated)]
            gdk::Texture::for_pixbuf(&pixbuf)
        }
    };
    STILLS.with(|s| {
        let mut s = s.borrow_mut();
        s.push_back((key, tex.clone()));
        let mut held: usize = s.iter().map(|(_, t)| (t.width() * t.height() * 4) as usize).sum();
        while held > STILLS_BYTES && s.len() > 1 {
            if let Some((_, gone)) = s.pop_front() {
                held -= (gone.width() * gone.height() * 4) as usize;
            }
        }
    });
    Some(tex)
}

pub fn is_video(mime: &str) -> bool {
    mime == "video/mp4"
}

/// The media drawn in picture: an MP4 played without sound, looping; a GIF's frames advanced; a still. Then it's
/// clickable, to open large.
pub fn show(picture: &gtk::Picture, media: Media) {
    if is_video(&media.mime) {
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(media.bytes.as_slice()));
        let file = gtk::MediaFile::for_input_stream(&stream);
        file.set_muted(true);
        file.set_loop(true);
        file.play();
        picture.set_paintable(Some(&file));
    } else if media.mime == "image/gif" {
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(media.bytes.as_slice()));
        if let Ok(animation) = gdk_pixbuf::PixbufAnimation::from_stream(&stream, gio::Cancellable::NONE) {
            let frames = animation.iter(None);
            #[allow(deprecated)]
            picture.set_paintable(Some(&gdk::Texture::for_pixbuf(&frames.pixbuf())));
            if !animation.is_static_image() {
                advance(picture.downgrade(), frames);
            }
        }
    } else {
        let scale = picture.scale_factor();
        picture.set_paintable(still_texture(&media.bytes, scale).as_ref());
    }
    let first = media_of(picture).is_none();
    // SAFETY: read back only as a Media (media_of).
    unsafe { picture.set_data(MEDIA, media.clone()) };
    if first {
        picture.set_cursor_from_name(Some("zoom-in"));
        picture.set_tooltip_text(Some(&client_core::copy::say(
            "images.click_tip",
            &[("name", media.alt.as_str().into())],
        )));
        let click = gtk::GestureClick::new();
        click.connect_released(|gesture, _, _, _| {
            if let Some(widget) = gesture.widget() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                crate::lightbox::open(&widget);
            }
        });
        picture.add_controller(click);
    }
}

fn advance(picture: glib::WeakRef<gtk::Picture>, frames: gdk_pixbuf::PixbufAnimationIter) {
    let delay = frames.delay_time().map_or(100, |d| d.as_millis() as u64).max(20);
    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
        let Some(pic) = picture.upgrade() else { return };
        frames.advance(std::time::SystemTime::now());
        #[allow(deprecated)]
        pic.set_paintable(Some(&gdk::Texture::for_pixbuf(&frames.pixbuf())));
        advance(picture, frames);
    });
}
