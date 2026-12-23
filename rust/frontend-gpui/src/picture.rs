//! Pictures from their files' bytes: what the bytes are, for gpui to read them as (Baude's large view, Ongoing Feedback's
//! rounds, Record's), and drawn decoded, their pixels held only while they're of use (source).

use std::{
    cell::RefCell,
    hash::{Hash, Hasher},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use gpui::{App, Asset, ImageCacheError, ImageSource, RenderImage, Window, WindowId};

/// Whether the bytes are an SVG's (text, an <svg> in its first kilobyte).
pub fn is_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    std::str::from_utf8(head).is_ok_and(|t| t.trim_start().starts_with('<') && t.contains("<svg"))
}

/// What gpui's to read the bytes as (Files' pictures can be any of the kinds it reads, not only what tools send).
pub fn format_of(data: &[u8]) -> gpui::ImageFormat {
    if is_svg(data) {
        return gpui::ImageFormat::Svg;
    }
    match image::guess_format(data) {
        Ok(image::ImageFormat::Jpeg) => gpui::ImageFormat::Jpeg,
        Ok(image::ImageFormat::Gif) => gpui::ImageFormat::Gif,
        Ok(image::ImageFormat::WebP) => gpui::ImageFormat::Webp,
        Ok(image::ImageFormat::Bmp) => gpui::ImageFormat::Bmp,
        Ok(image::ImageFormat::Tiff) => gpui::ImageFormat::Tiff,
        Ok(image::ImageFormat::Ico) => gpui::ImageFormat::Ico,
        Ok(image::ImageFormat::Pnm) => gpui::ImageFormat::Pnm,
        _ => gpui::ImageFormat::Png,
    }
}

/// The decoded pixels held at most, what's in view aside, so a picture just scrolled past is there at once (each held on
/// the GPU too). gpui keeps every gpui::Image it has drawn decoded till the app quits: a screenshot's 6 to 10 MB.
const HELD: usize = 32 * 1024 * 1024;
/// Two pictures drawn this close together in a window are in the same view of it.
const SAME_VIEW: Duration = Duration::from_millis(250);

/// A picture's file, told from another by what's in it: a chat read again has its pictures' bytes afresh.
#[derive(Clone)]
struct File {
    data: Arc<[u8]>,
    digest: u64,
}

impl Hash for File {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.digest.hash(state);
    }
}

enum Decode {}

impl Asset for Decode {
    type Source = File;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(file: File, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            let image = gpui::Image::from_bytes(format_of(&file.data), file.data.to_vec());
            image.to_image_data(svg).map_err(Into::into)
        }
    }
}

struct Entry {
    file: File,
    /// Its decoded pixels' size, once it's decoded.
    bytes: usize,
    /// Each window it's been drawn in, and when last.
    drawn: Vec<(WindowId, Instant)>,
}

/// The pictures decoded, the one drawn longest ago first.
#[derive(Default)]
struct Held(Vec<Entry>);

impl Held {
    /// data's picture drawn in window now: its file, and its place the newest.
    fn drawn(&mut self, data: &Arc<[u8]>, window: WindowId, now: Instant) -> File {
        let at = self.0.iter().rposition(|e| Arc::ptr_eq(&e.file.data, data)).or_else(|| {
            let digest = digest(data);
            self.0.iter().rposition(|e| e.file.digest == digest)
        });
        let mut entry = match at {
            Some(at) => self.0.remove(at),
            None => Entry { file: File { data: Arc::clone(data), digest: digest(data) }, bytes: 0, drawn: Vec::new() },
        };
        entry.file.data = Arc::clone(data);
        entry.drawn.retain(|(w, _)| *w != window);
        entry.drawn.push((window, now));
        let file = entry.file.clone();
        self.0.push(entry);
        file
    }

    fn decoded(&mut self, file: &File, bytes: usize) {
        if let Some(entry) = self.0.iter_mut().rev().find(|e| e.file.digest == file.digest) {
            entry.bytes = bytes;
        }
    }

    /// Those to let go of for the rest to fit in most: the longest out of sight first, never one that's in an open
    /// window's view (what it last drew), however large: it'd be blank a moment each time the window's drawn.
    fn over(&mut self, most: usize, open: impl Fn(WindowId) -> bool) -> Vec<File> {
        let mut total: usize = self.0.iter().map(|e| e.bytes).sum();
        if total <= most {
            return Vec::new();
        }
        let mut latest = std::collections::HashMap::<WindowId, Instant>::new();
        for (window, drawn) in self.0.iter().flat_map(|e| &e.drawn).filter(|(w, _)| open(*w)) {
            latest.entry(*window).and_modify(|at| *at = (*at).max(*drawn)).or_insert(*drawn);
        }
        let mut gone = Vec::new();
        let mut at = 0;
        while total > most && at < self.0.len() {
            let entry = &self.0[at];
            let in_view = entry.drawn.iter().any(|(w, drawn)| latest.get(w).is_some_and(|at| at.duration_since(*drawn) < SAME_VIEW));
            // (one still being decoded frees nothing yet)
            if in_view || entry.bytes == 0 {
                at += 1;
                continue;
            }
            let entry = self.0.remove(at);
            total -= entry.bytes;
            gone.push(entry.file);
        }
        gone
    }
}

thread_local!(static PICTURES: RefCell<Held> = RefCell::default());

fn digest(data: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

/// The picture whose file's bytes these are, for img: decoded off the window's thread as it's first drawn, and again if
/// it's been let go of since.
pub fn source(data: &Arc<[u8]>) -> ImageSource {
    let data = Arc::clone(data);
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        let window_id = window.window_handle().window_id();
        let file = PICTURES.with_borrow_mut(|p| p.drawn(&data, window_id, Instant::now()));
        let decoded = window.use_asset::<Decode>(&file, cx);
        if let Some(Ok(image)) = &decoded {
            let bytes = (0..image.frame_count()).filter_map(|n| image.as_bytes(n)).map(<[u8]>::len).sum();
            let open: Vec<WindowId> = cx.windows().iter().map(gpui::AnyWindowHandle::window_id).collect();
            let gone = PICTURES.with_borrow_mut(|p| {
                p.decoded(&file, bytes);
                p.over(HELD, |w| w == window_id || open.contains(&w))
            });
            for file in gone {
                // (its place on the GPU goes with it: the window drops what no one holds)
                cx.remove_asset::<Decode>(&file);
            }
        }
        decoded
    }))
}

/// A picture's size in px, from its file's header: read once, not each frame, for the last few asked.
pub fn size(data: &Arc<[u8]>) -> Option<(u32, u32)> {
    const KEPT: usize = 64;
    type Sizes = Vec<(Weak<[u8]>, (u32, u32))>;
    thread_local!(static SIZES: RefCell<Sizes> = RefCell::default());
    SIZES.with_borrow_mut(|sizes| {
        if let Some((_, size)) = sizes.iter().find(|(d, _)| std::ptr::addr_eq(d.as_ptr(), Arc::as_ptr(data))) {
            return Some(*size);
        }
        let size = image::ImageReader::new(std::io::Cursor::new(&data[..])).with_guessed_format().ok()?.into_dimensions().ok()?;
        sizes.retain(|(d, _)| d.strong_count() > 0);
        if sizes.len() >= KEPT {
            sizes.remove(0);
        }
        sizes.push((Arc::downgrade(data), size));
        Some(size)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: usize = 1024 * 1024;

    fn data(n: u8) -> Arc<[u8]> {
        Arc::from(vec![n; 8])
    }

    /// n pictures of 10 MB drawn a second apart in window; the last one's time.
    fn scrolled(held: &mut Held, window: WindowId, n: u8, start: Instant) -> Instant {
        let mut now = start;
        for i in 0..n {
            now += Duration::from_secs(1);
            let file = held.drawn(&data(i), window, now);
            held.decoded(&file, 10 * MB);
        }
        now
    }

    #[test]
    fn the_longest_out_of_sight_goes_first() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        let now = scrolled(&mut held, w, 5, Instant::now());
        // (the first scrolled back to: the second is now the oldest)
        held.drawn(&data(0), w, now + Duration::from_secs(1));
        let gone: Vec<u8> = held.over(30 * MB, |_| true).iter().map(|f| f.data[0]).collect();
        assert_eq!(gone, [1, 2]);
        assert!(held.over(30 * MB, |_| true).is_empty());
    }

    #[test]
    fn what_a_window_shows_stays_however_large() {
        let (mut held, a, b) = (Held::default(), WindowId::from(1), WindowId::from(2));
        let now = Instant::now();
        for i in 0..4 {
            let file = held.drawn(&data(i), a, now);
            held.decoded(&file, 40 * MB);
        }
        // (b scrolls past the same four, then five more)
        scrolled(&mut held, b, 9, now);
        // (a's four stay: it's still showing them, though b's gone past; and b's last)
        assert_eq!(held.over(MB, |_| true).len(), 4);
        assert_eq!(held.0.len(), 5);
        // (a closed: nothing shows them)
        assert_eq!(held.over(MB, |w| w == b).len(), 4);
    }

    #[test]
    fn the_same_picture_read_again_is_the_same_one() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        let now = Instant::now();
        let first = held.drawn(&data(7), w, now);
        held.decoded(&first, MB);
        let again = held.drawn(&data(7), w, now);
        assert_eq!(first.digest, again.digest);
        assert_eq!((held.0.len(), held.0[0].bytes), (1, MB));
    }

    #[test]
    fn a_size_is_read_from_the_header() {
        let mut png = Vec::new();
        image::RgbaImage::new(3, 2).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let png: Arc<[u8]> = Arc::from(png);
        assert_eq!((size(&png), size(&png)), (Some((3, 2)), Some((3, 2))));
        assert_eq!(size(&data(0)), None);
    }
}
