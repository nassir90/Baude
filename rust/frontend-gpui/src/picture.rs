//! Pictures from their files' bytes: what the bytes are, for gpui to read them as (Baude's large view, Ongoing Feedback's
//! rounds, Record's), and drawn decoded, their pixels held only while they're of use: those whose bytes the app has
//! (source), and those img reads itself from a path or the web (init).

use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
    path::Path,
    sync::{Arc, Weak},
};

use crate::looping_video;
use client_core::encoded::Encoded;
use gpui::{
    AnyImageCache, App, AppContext as _, Asset, Entity, ImageCache, ImageCacheError, ImageCacheProvider, ImageSource,
    ImgResourceLoader, Pixels, RenderImage, Resource, Size, Window, WindowId,
};

/// Whether the bytes are an SVG's (text, an <svg> in its first kilobyte).
pub fn is_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    std::str::from_utf8(head).is_ok_and(|t| t.trim_start().starts_with('<') && t.contains("<svg"))
}

/// Whether the bytes are a picture's, of a kind drawn here.
pub fn is_picture(data: &[u8]) -> bool {
    !data.is_empty() && (is_svg(data) || image::guess_format(data).is_ok())
}

/// A picture's bytes put on the clipboard, as a picture.
pub fn copy(data: Vec<u8>, cx: &mut App) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(format_of(&data), data)));
}

/// A picture with no file of its own (or whose file is on another host) kept in the temporary folder, to be opened or
/// shown in its folder: where. One file a picture, by what's in it.
pub fn kept(data: &[u8]) -> Option<std::path::PathBuf> {
    let ext = match format_of(data) {
        gpui::ImageFormat::Jpeg => "jpg",
        gpui::ImageFormat::Gif => "gif",
        gpui::ImageFormat::Webp => "webp",
        gpui::ImageFormat::Svg => "svg",
        gpui::ImageFormat::Bmp => "bmp",
        gpui::ImageFormat::Tiff => "tiff",
        _ => "png",
    };
    let dir = std::env::temp_dir().join("baude-images");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{:016x}.{ext}", crate::ui::hash(data)));
    if !path.is_file() {
        std::fs::write(&path, data).ok()?;
    }
    Some(path)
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
/// the GPU too). gpui keeps every gpui::Image it has drawn decoded till the app quits: a screenshot's 6 to 10 MB, or 3 as
/// a chat shows it (source_in).
const HELD: usize = 16 * 1024 * 1024;

/// A picture's file, told from another by what's in it: a chat read again has its pictures' bytes afresh.
#[derive(Clone)]
struct File {
    marks: Option<(Arc<client_core::feedback::Capture>, [f32; 3])>,
    data: Arc<Encoded>,
    digest: u64,
    /// Decoded to be at most this many pixels tall (None: its own size).
    tall: Option<u32>,
}

impl Hash for File {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.digest, self.tall).hash(state);
    }
}

enum Decode {}

impl Asset for Decode {
    type Source = File;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(file: File, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            let bytes = match file.marks {
                Some((cap, color)) => cap.marked_png(color),
                None => file.data.to_vec(),
            };
            let image = gpui::Image::from_bytes(format_of(&bytes), bytes);
            let decoded = image.to_image_data(svg)?;
            Ok(file.tall.and_then(|tall| shrunk(&decoded, tall)).unwrap_or(decoded))
        }
    }
}

/// A picture in a file on this machine, decoded to cover this many pixels, wide and tall.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Cover {
    path: Arc<Path>,
    wide: u32,
    tall: u32,
}

impl Asset for Cover {
    type Source = Self;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(from: Self, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            let bytes = std::fs::read(&from.path).map_err(|e| ImageCacheError::Io(Arc::new(e)))?;
            // (what's no picture known by its first bytes is an SVG, as gpui takes a file to be)
            let format = if image::guess_format(&bytes).is_ok() { format_of(&bytes) } else { gpui::ImageFormat::Svg };
            let decoded = gpui::Image::from_bytes(format, bytes).to_image_data(svg)?;
            let own = decoded.size(0);
            let tall = covering((own.width.0 as f64, own.height.0 as f64), (from.wide.into(), from.tall.into()));
            Ok(shrunk(&decoded, tall).unwrap_or(decoded))
        }
    }
}

/// How tall a picture of own size is made to cover a tile, its shape kept (what's over is cropped off).
fn covering(own: (f64, f64), tile: (f64, f64)) -> u32 {
    (own.1 * (tile.0 / own.0.max(1.)).max(tile.1 / own.1.max(1.))).ceil() as u32
}

/// A still picture taller than tall made that tall, its shape kept. None: it's as it should be (one that moves too).
fn shrunk(image: &RenderImage, tall: u32) -> Option<Arc<RenderImage>> {
    let (w, h) = (u32::try_from(image.size(0).width.0).ok()?, u32::try_from(image.size(0).height.0).ok()?);
    if image.frame_count() != 1 || h <= tall || tall == 0 {
        return None;
    }
    let wide = (f64::from(w) * f64::from(tall) / f64::from(h)).round().max(1.) as u32;
    let pixels = image::RgbaImage::from_raw(w, h, image.as_bytes(0)?.to_vec())?;
    Some(Arc::new(RenderImage::new([image::Frame::new(resized(&pixels, wide, tall))])))
}

/// A picture at another size, as sharp as it's drawn from its own. A strip at a time, its height and then its width: whole,
/// the resizer's working copy is four times the picture, and the system keeps that much set aside after.
fn resized(from: &image::RgbaImage, wide: u32, tall: u32) -> image::RgbaImage {
    use image::imageops::{FilterType::CatmullRom, crop_imm, replace, resize};
    const STRIP: u32 = 64;
    let (w, h) = from.dimensions();
    let mut short = image::RgbaImage::new(w, tall);
    for x in (0..w).step_by(STRIP as usize) {
        let strip = STRIP.min(w - x);
        replace(&mut short, &resize(&*crop_imm(from, x, 0, strip, h), strip, tall, CatmullRom), x.into(), 0);
    }
    let mut out = image::RgbaImage::new(wide, tall);
    for y in (0..tall).step_by(STRIP as usize) {
        let strip = STRIP.min(tall - y);
        replace(&mut out, &resize(&*crop_imm(&short, 0, y, w, strip), wide, strip, CatmullRom), 0, y.into());
    }
    out
}

/// What a decoded picture's of.
#[derive(Clone)]
enum Of {
    File(File),
    /// A path or a web address, read by gpui.
    Resource(Resource),
    /// A file's, no larger than its tile takes (cover).
    Cover(Cover),
    /// A video's looping GIF, played a frame at a time (looping_video).
    Video(Arc<Path>),
}

impl Of {
    fn same(&self, other: &Of) -> bool {
        match (self, other) {
            (Of::File(a), Of::File(b)) => (a.digest, a.tall) == (b.digest, b.tall),
            (Of::Resource(a), Of::Resource(b)) => a == b,
            (Of::Cover(a), Of::Cover(b)) => a == b,
            (Of::Video(a), Of::Video(b)) => a == b,
            _ => false,
        }
    }

    /// Its decoded pixels' size, once it's decoded (0: it couldn't be). (Asked only of one drawn before, not let go of
    /// since: another would start being read.)
    fn bytes(&self, cx: &mut App) -> Option<usize> {
        let decoded = match self {
            Of::File(file) => cx.fetch_asset::<Decode>(file),
            Of::Resource(resource) => cx.fetch_asset::<ImgResourceLoader>(resource),
            Of::Cover(cover) => cx.fetch_asset::<Cover>(cover),
            Of::Video(_) => return Some(0),
        };
        decoded.map(|image| image.map_or(0, |image| pixels(&image)))
    }

    fn let_go(self, cx: &mut App) {
        // (its place on the GPU goes with it: the window drops what no one holds)
        match self {
            Of::File(file) => cx.remove_asset::<Decode>(&file),
            Of::Resource(resource) => cx.remove_asset::<ImgResourceLoader>(&resource),
            Of::Cover(cover) => cx.remove_asset::<Cover>(&cover),
            Of::Video(gif) => looping_video::stop(&gif),
        }
    }
}

fn pixels(image: &RenderImage) -> usize {
    (0..image.frame_count()).filter_map(|n| image.as_bytes(n)).map(<[u8]>::len).sum()
}

struct Entry {
    of: Of,
    /// Its decoded pixels' size, once it's known to be decoded (0: it couldn't be).
    bytes: Option<usize>,
    /// Each window it's been drawn in, and in which of its frames last.
    drawn: Vec<(WindowId, u64)>,
}

/// The pictures decoded, the one drawn longest ago first, and the frame each window's on.
#[derive(Default)]
struct Held {
    all: Vec<Entry>,
    frames: HashMap<WindowId, u64>,
}

impl Held {
    /// The file these bytes are, as it was told before (its digest not worked out each frame).
    fn file(&self, data: &Arc<Encoded>, tall: Option<u32>) -> File {
        let told = self.all.iter().rev().find_map(|e| match &e.of {
            Of::File(file) if Arc::ptr_eq(&file.data, data) => Some(file.digest),
            _ => None,
        });
        File {
            marks: None,
            data: Arc::clone(data),
            digest: told.unwrap_or_else(|| crate::ui::hash(data)),
            tall,
        }
    }

    /// file's picture as it was decoded at another size (a chat's card, the large view before it was zoomed), if that's
    /// held.
    fn stand_in(&self, file: &File) -> Option<File> {
        self.all.iter().rev().find_map(|e| match &e.of {
            Of::File(f) if f.digest == file.digest && f.tall != file.tall && e.bytes.is_some_and(|b| b > 0) => Some(f.clone()),
            _ => None,
        })
    }

    /// cover's picture as it was decoded for a tile of another size (the window resized since), if that's held.
    fn other_cover(&self, cover: &Cover) -> Option<Cover> {
        self.all.iter().rev().find_map(|e| match &e.of {
            Of::Cover(c) if c.path == cover.path && c != cover && e.bytes.is_some_and(|b| b > 0) => Some(c.clone()),
            _ => None,
        })
    }

    /// of's picture drawn in window now: its place the newest.
    fn drawn(&mut self, of: &Of, window: WindowId) {
        let frame = self.frames.get(&window).copied().unwrap_or(0);
        let mut entry = match self.all.iter().rposition(|e| e.of.same(of)) {
            Some(at) => self.all.remove(at),
            None => Entry { of: of.clone(), bytes: None, drawn: Vec::new() },
        };
        // (the same picture's bytes read afresh: the newer ones known by)
        entry.of = of.clone();
        entry.drawn.retain(|(w, _)| *w != window);
        entry.drawn.push((window, frame));
        self.all.push(entry);
    }

    fn decoded(&mut self, of: &Of, bytes: usize) {
        if let Some(entry) = self.all.iter_mut().rev().find(|e| e.of.same(of)) {
            entry.bytes = Some(bytes);
        }
    }

    /// window starts another frame; the windows still open.
    fn next_frame(&mut self, window: WindowId, open: &[WindowId]) {
        *self.frames.entry(window).or_default() += 1;
        self.frames.retain(|w, _| *w == window || open.contains(w));
    }

    fn in_view(&self, entry: &Entry) -> bool {
        entry.drawn.iter().any(|(w, frame)| self.frames.get(w).is_some_and(|now| frame + 1 >= *now))
    }

    /// Those that went out of sight still being decoded: nothing draws them to say they're done.
    fn left_undecoded(&self) -> Vec<Of> {
        self.all.iter().filter(|e| e.bytes.is_none() && !self.in_view(e)).map(|e| e.of.clone()).collect()
    }

    /// Those to let go of for the rest to fit in most: the longest out of sight first, never one that's in an open
    /// window's last frame or the one it's drawing, however large: it'd be blank a moment each time it's drawn.
    fn over(&mut self, most: usize) -> Vec<Of> {
        let mut total: usize = self.all.iter().filter_map(|e| e.bytes).sum();
        let mut gone = Vec::new();
        let mut at = 0;
        while at < self.all.len() {
            let entry = &self.all[at];
            match entry.bytes {
                // (one that couldn't be decoded is read again when it's next drawn; a video's stopped once it's out of
                // sight)
                Some(bytes) if (total > most || bytes == 0) && !self.in_view(entry) => {
                    total -= bytes;
                    gone.push(self.all.remove(at).of);
                }
                _ => at += 1,
            }
        }
        gone
    }
}

thread_local!(static PICTURES: RefCell<Held> = RefCell::default());

/// of's picture as asset A loads it from source, noted as drawn in window now.
fn drawn<A: Asset<Output = Result<Arc<RenderImage>, ImageCacheError>>>(
    of: &Of,
    source: &A::Source,
    window: &mut Window,
    cx: &mut App,
) -> Option<A::Output> {
    let window_id = window.window_handle().window_id();
    PICTURES.with_borrow_mut(|p| p.drawn(of, window_id));
    let decoded = window.use_asset::<A>(source, cx);
    if let Some(result) = &decoded {
        PICTURES.with_borrow_mut(|p| p.decoded(of, result.as_ref().map_or(0, |image| pixels(image))));
    }
    decoded
}

/// The picture whose file's bytes these are, for img, at its own size: decoded off the window's thread as it's first
/// drawn, and again if it's been let go of since. Till it's decoded, it's drawn from the one a chat shows, if that's here.
pub fn source(data: &Arc<Encoded>) -> ImageSource {
    let data = Arc::clone(data);
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        let file = PICTURES.with_borrow(|p| p.file(&data, None));
        whole_or_held(&file, window, cx)
    }))
}

/// file's picture; till it's decoded, the same one at another size, if that's here.
fn whole_or_held(file: &File, window: &mut Window, cx: &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    drawn::<Decode>(&Of::File(file.clone()), file, window, cx).or_else(|| {
        let held = PICTURES.with_borrow(|p| p.stand_in(file))?;
        drawn::<Decode>(&Of::File(held.clone()), &held, window, cx)
    })
}

/// How tall to decode a picture own px in size for it to be drawn need px tall: its own height, halved as often as
/// that's still enough (drawn at a fraction of its size, only a few of its pixels would be looked at, and its lines
/// break up), and as often as its longer side takes to fit on the GPU. None: its own.
fn step(own: (u32, u32), need: u32) -> Option<u32> {
    const MOST: u32 = 8192;
    let mut halved = 1;
    while own.1 / (halved * 2) >= need.max(1) || own.0.max(own.1) / halved > MOST {
        halved *= 2;
    }
    (halved > 1).then(|| (own.1 / halved).max(1))
}

/// source, drawn shown tall (the large view, as far as it's zoomed): decoded no larger than that needs, a step at a
/// time. Till that's done, the size held before it; or meanwhile's (a smaller copy of the same picture).
pub fn source_at(data: &Arc<Encoded>, shown: Pixels, meanwhile: Option<Arc<Encoded>>) -> ImageSource {
    let data = Arc::clone(data);
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        let need = (f32::from(shown) * window.scale_factor()).ceil() as u32;
        let file = PICTURES.with_borrow(|p| p.file(&data, size(&data).and_then(|own| step(own, need))));
        whole_or_held(&file, window, cx).or_else(|| {
            let small = meanwhile.as_ref()?;
            let small = PICTURES.with_borrow(|p| p.file(small, size(small).and_then(|own| step(own, need))));
            whole_or_held(&small, window, cx)
        })
    }))
}

/// source, for where it's never drawn taller than most (a chat's cards): decoded no larger than that takes on the
/// window's screen.
pub fn source_in(data: &Arc<Encoded>, most: Pixels) -> ImageSource {
    let data = Arc::clone(data);
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        let tall = (f32::from(most) * window.scale_factor()).ceil() as u32;
        let file = PICTURES.with_borrow(|p| p.file(&data, Some(tall)));
        drawn::<Decode>(&Of::File(file.clone()), &file, window, cx)
    }))
}

/// The picture in path (an ask's kept one), for a tile it covers, cropped: decoded no larger than the next size up that
/// does on the window's screen (powers of two, so a window resized doesn't have it read again each step). A looping
/// video as it plays.
pub fn cover(path: Arc<Path>, tile: Size<Pixels>) -> ImageSource {
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        if looping_video::is_looping(&path) {
            return Pictures.load(&Resource::Path(Arc::clone(&path)), window, cx);
        }
        let px = |side: Pixels| ((f32::from(side) * window.scale_factor()).ceil() as u32).next_power_of_two();
        let cover = Cover { path: Arc::clone(&path), wide: px(tile.width), tall: px(tile.height) };
        drawn::<Cover>(&Of::Cover(cover.clone()), &cover, window, cx).or_else(|| {
            let held = PICTURES.with_borrow(|p| p.other_cover(&cover))?;
            drawn::<Cover>(&Of::Cover(held.clone()), &held, window, cx)
        })
    }))
}

/// What img asks for the pictures it reads itself (an ask's body's, a video's looping GIF, Markdown's), and each window's
/// root as it starts a frame.
struct Pictures;

impl ImageCache for Pictures {
    fn load(&mut self, resource: &Resource, window: &mut Window, cx: &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        if let Resource::Path(gif) = resource
            && looping_video::is_looping(gif)
        {
            let of = Of::Video(Arc::clone(gif));
            let window_id = window.window_handle().window_id();
            PICTURES.with_borrow_mut(|p| p.drawn(&of, window_id));
            return looping_video::frame(gif, window, cx).map(Ok);
        }
        drawn::<ImgResourceLoader>(&Of::Resource(resource.clone()), resource, window, cx)
    }
}

/// Made each time a window's root is rendered, once a frame; asked by gpui as the root's laid out, prepainted and
/// painted: the frame starts with the first.
struct EachFrame {
    pictures: Entity<Pictures>,
    begun: bool,
}

impl ImageCacheProvider for EachFrame {
    fn provide(&mut self, window: &mut Window, cx: &mut App) -> AnyImageCache {
        if std::mem::replace(&mut self.begun, true) {
            return self.pictures.clone().into();
        }
        let window_id = window.window_handle().window_id();
        let open: Vec<WindowId> = cx.windows().iter().map(gpui::AnyWindowHandle::window_id).collect();
        gpui_kit::thumbnail::frame(window_id, &open, cx);
        let left = PICTURES.with_borrow_mut(|p| {
            p.next_frame(window_id, &open);
            p.left_undecoded()
        });
        for of in left {
            if let Some(bytes) = of.bytes(cx) {
                PICTURES.with_borrow_mut(|p| p.decoded(&of, bytes));
            }
        }
        let gone = PICTURES.with_borrow_mut(|p| p.over(HELD));
        for of in gone {
            of.let_go(cx);
        }
        self.pictures.clone().into()
    }
}

/// Every window's pictures held as source's are: called once, as an app starts.
pub fn init(cx: &mut App) {
    gpui_kit::thumbnail::set_loader(|r, window, cx| Pictures.load(r, window, cx));
    let pictures = cx.new(|_| Pictures);
    gpui_kit::set_root_images(cx, move || Box::new(EachFrame { pictures: pictures.clone(), begun: false }));
}

/// A picture's size in px, from its file's header: read once, not each frame, for the last few asked.
pub fn size(data: &Arc<Encoded>) -> Option<(u32, u32)> {
    type Sizes = HashMap<usize, (Weak<Encoded>, Option<(u32,u32)>)>;
    thread_local!(static SIZES: RefCell<Sizes> = RefCell::default());
    SIZES.with_borrow_mut(|sizes| {
        let key = Arc::as_ptr(data) as usize;
        if let Some((_, size)) = sizes.get(&key) { return *size; }
        // (a Weak keeps its bytes' room: let go of as soon as one's not in use)
        sizes.retain(|_,(d,_)| d.strong_count() > 0);
        let size = client_core::pictures::size(data);
        sizes.insert(key, (Arc::downgrade(data), size));
        size
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: usize = 1024 * 1024;

    fn data(n: u8) -> Arc<Encoded> {
        Arc::new(vec![n; 8].into())
    }

    fn draw(held: &mut Held, window: WindowId, n: u8, mb: usize) {
        let of = Of::File(held.file(&data(n), None));
        held.drawn(&of, window);
        held.decoded(&of, mb * MB);
    }

    fn ns(gone: &[Of]) -> Vec<u8> {
        gone.iter().map(|of| match of { Of::File(f) => f.data[0], _ => u8::MAX }).collect()
    }

    #[test]
    fn the_longest_out_of_sight_goes_first() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        // (five scrolled past, a frame each, then the first scrolled back to: the second is now the oldest)
        for n in [0, 1, 2, 3, 4, 0] {
            held.next_frame(w, &[w]);
            draw(&mut held, w, n, 10);
        }
        assert_eq!(ns(&held.over(30 * MB)), [1, 2]);
        assert!(held.over(30 * MB).is_empty());
    }

    #[test]
    fn what_a_window_shows_stays_however_large() {
        let (mut held, a, b) = (Held::default(), WindowId::from(1), WindowId::from(2));
        held.next_frame(a, &[a]);
        for n in 0..4 {
            draw(&mut held, a, n, 40);
        }
        // (b scrolls past the same four, then five more, a not drawn again meanwhile)
        for n in 0..9 {
            held.next_frame(b, &[a, b]);
            draw(&mut held, b, n, 10);
        }
        // (a's four stay, and b's last two frames')
        assert_eq!(ns(&held.over(MB)), [4, 5, 6]);
        // (a closed: nothing shows its four)
        held.next_frame(b, &[b]);
        assert_eq!(ns(&held.over(MB)), [0, 1, 2, 3, 7]);
    }

    #[test]
    fn a_page_left_lets_its_pictures_go() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        held.next_frame(w, &[w]);
        let video = Of::Resource(Resource::Path(Arc::from(std::path::Path::new("/a.gif"))));
        held.drawn(&video, w);
        held.decoded(&video, 120 * MB);
        // (still in the last frame drawn as the next starts; then a frame without it)
        held.next_frame(w, &[w]);
        assert!(held.over(HELD).is_empty());
        held.next_frame(w, &[w]);
        assert_eq!(held.over(HELD).len(), 1);
    }

    #[test]
    fn one_left_before_its_decoded_is_still_counted() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        held.next_frame(w, &[w]);
        let (slow, broken) = (Of::File(held.file(&data(1), None)), Of::File(held.file(&data(2), None)));
        held.drawn(&slow, w);
        held.drawn(&broken, w);
        held.next_frame(w, &[w]);
        assert!(held.left_undecoded().is_empty());
        held.next_frame(w, &[w]);
        assert_eq!(ns(&held.left_undecoded()), [1, 2]);
        assert!(held.over(0).is_empty());
        held.decoded(&slow, 120 * MB);
        held.decoded(&broken, 0);
        // (the broken one isn't kept, whatever there's room for)
        assert_eq!(ns(&held.over(200 * MB)), [2]);
        assert_eq!(ns(&held.over(HELD)), [1]);
    }

    #[test]
    fn the_same_picture_read_again_is_the_same_one() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        draw(&mut held, w, 7, 1);
        let again = Of::File(held.file(&data(7), None));
        held.drawn(&again, w);
        assert_eq!((held.all.len(), held.all[0].bytes), (1, Some(MB)));
    }

    #[test]
    fn a_picture_shown_smaller_stands_in_for_its_own_size() {
        let (mut held, w) = (Held::default(), WindowId::from(1));
        let (small, whole) = (held.file(&data(3), Some(720)), held.file(&data(3), None));
        held.drawn(&Of::File(small.clone()), w);
        // (not while it's being decoded itself)
        assert!(held.stand_in(&whole).is_none());
        held.decoded(&Of::File(small.clone()), 3 * MB);
        assert_eq!(held.stand_in(&whole).and_then(|f| f.tall), Some(720));
        assert!(held.stand_in(&small).is_none());
        // (two pictures as far as what's held goes)
        held.drawn(&Of::File(whole.clone()), w);
        held.decoded(&Of::File(whole), 6 * MB);
        assert_eq!(held.all.iter().map(|e| e.bytes).collect::<Vec<_>>(), [Some(3 * MB), Some(6 * MB)]);
        assert!(held.stand_in(&held.file(&data(4), None)).is_none());
    }

    #[test]
    fn decoded_as_large_as_its_drawn_a_halving_at_a_time() {
        assert_eq!(step((3200, 2000), 2000), None);
        assert_eq!(step((3200, 2000), 1001), None);
        assert_eq!(step((3200, 2000), 1000), Some(1000));
        assert_eq!(step((3200, 2000), 300), Some(500));
        assert_eq!(step((640, 400), 3000), None);
        // (too large for the GPU, however far it's zoomed)
        assert_eq!(step((20000, 1000), 4000), Some(250));
        assert_eq!(step((1, 1), 0), None);
    }

    #[test]
    fn a_tall_picture_is_shrunk_and_a_short_one_left() {
        let image = RenderImage::new([image::Frame::new(image::RgbaImage::from_pixel(1568, 980, image::Rgba([1, 2, 3, 255])))]);
        let small = shrunk(&image, 720).unwrap();
        assert_eq!((small.size(0).width.0, small.size(0).height.0), (1152, 720));
        assert_eq!(small.as_bytes(0).unwrap()[..4], [1, 2, 3, 255]);
        assert!(shrunk(&image, 980).is_none());
        let moving = RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(4, 40)), image::Frame::new(image::RgbaImage::new(4, 40))]);
        assert!(shrunk(&moving, 20).is_none());
    }

    #[test]
    fn a_tile_is_covered_whatever_the_pictures_shape() {
        assert_eq!(covering((2000., 1000.), (512., 256.)), 256, "its own shape");
        assert_eq!(covering((1000., 2000.), (512., 256.)), 1024, "a tall one, as wide as the tile");
        assert_eq!(covering((4000., 1000.), (512., 256.)), 256, "a wide one, as tall as it");
        assert!(covering((100., 50.), (512., 256.)) > 50, "a small one, left as it is (shrunk)");
    }

    #[test]
    fn a_strip_at_a_time_is_the_same_picture() {
        // (slopes and hard lines, strips that don't come out even; its greys away from black and white, where what the
        // filter makes past them is cut off once more than it is whole)
        let from = image::RgbaImage::from_fn(331, 207, |x, y| {
            let line = if (x / 3 + y / 2) % 2 == 0 { 90 } else { 160 };
            image::Rgba([70 + (x * 100 / 331) as u8, 70 + (y * 100 / 207) as u8, line, 255])
        });
        let whole = image::imageops::resize(&from, 230, 144, image::imageops::FilterType::CatmullRom);
        let strips = resized(&from, 230, 144);
        assert_eq!(strips.dimensions(), (230, 144));
        // (rounded once more, between the two)
        let far = whole.as_raw().iter().zip(strips.as_raw()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(far <= Some(2), "{far:?}");
    }

    #[test]
    fn a_size_is_read_from_the_header() {
        let mut png = Vec::new();
        image::RgbaImage::new(3, 2).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let png: Arc<Encoded> = Arc::new(png.into());
        assert_eq!((size(&png), size(&png)), (Some((3, 2)), Some((3, 2))));
        assert_eq!(size(&data(0)), None);
    }

    /// A page with a video on it, or left.
    #[cfg(feature = "snapshot")]
    struct Page {
        video: Option<std::path::PathBuf>,
        pictures: Entity<Pictures>,
    }

    #[cfg(feature = "snapshot")]
    impl gpui::Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement as _, Styled as _};
            gpui::div()
                .size_full()
                .image_cache(EachFrame { pictures: self.pictures.clone(), begun: false })
                .children(self.video.clone().map(|gif| gpui::img(gif).size_full()))
        }
    }

    #[cfg(feature = "snapshot")]
    #[gpui::test]
    fn clipped_rows_do_not_start_asset_loads(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement as _, ParentElement as _, Styled as _, div, px, prelude::FluentBuilder as _};
        use std::{cell::RefCell, rc::Rc};
        struct Rows(Rc<RefCell<std::collections::BTreeSet<u64>>>);
        impl gpui::Render for Rows {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
                div().size_full().overflow_hidden().children((0..300).map(|row| {
                    let calls = self.0.clone();
                    div().absolute().top(px(row as f32 * 100.)).size(px(80.))
                    .when(row % 2 == 1, |d| d.overflow_hidden())
                    .child(gpui_kit::thumbnail::visible(row, move |_, _, _| {
                        calls.borrow_mut().insert(row);
                        div().into_any_element()
                    }).size_full())
                }))
            }
        }
        let calls = Rc::new(RefCell::new(std::collections::BTreeSet::new()));
        let (_, cx) = cx.add_window_view(|_, _| Rows(calls.clone()));
        cx.run_until_parked();
        let bottom = cx.update(|window,_| f32::from(window.viewport_size().height) * 1.5);
        let expected = (0..300).filter(|i| (*i as f32) * 100. < if i % 2 == 0 { bottom } else { bottom / 1.5 }).collect::<std::collections::BTreeSet<_>>();
        assert!(!expected.is_empty() && expected.len() < 300);
        assert_eq!(*calls.borrow(), expected);
    }

    /// (gpui's own test windows, in the snapshot build: --features runtime-shaders,snapshot)
    #[cfg(feature = "snapshot")]
    #[gpui::test]
    fn a_video_plays_in_the_window_in_front_and_stops_once_its_page_is_left(cx: &mut gpui::TestAppContext) {
        use crate::looping_video::tests::{gif, on, playing};
        // (its thread's a real one, its frames' times real; the timers waited on are the test's)
        fn watch(gif: &Path, cx: &mut gpui::VisualTestContext) -> std::collections::BTreeSet<u8> {
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..60 {
                cx.executor().advance_clock(std::time::Duration::from_millis(25));
                cx.run_until_parked();
                seen.extend(on(gif));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            seen
        }
        let path = gif("page", &[0, 100, 200]);
        let (page, cx) = cx.add_window_view(|_, cx| Page { video: Some(path.clone()), pictures: cx.new(|_| Pictures) });
        // (behind another window: its first frame, not moving)
        cx.deactivate_window();
        assert_eq!(watch(&path, cx).len(), 1);
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert_eq!(watch(&path, cx).into_iter().collect::<Vec<_>>(), [0, 100, 200]);
        // (the system set to reduce motion: it stops on the frame it's on, a next one already waited for shown first)
        cx.update(|_, cx| cx.set_reduce_motion(true));
        watch(&path, cx);
        assert_eq!(watch(&path, cx).len(), 1);
        cx.update(|_, cx| cx.set_reduce_motion(false));
        assert_eq!(watch(&path, cx).into_iter().collect::<Vec<_>>(), [0, 100, 200]);
        page.update(cx, |page, cx| {
            page.video = None;
            cx.notify();
        });
        cx.run_until_parked();
        // (the frame it was left in, then the next)
        page.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert!(!playing(&path));
        let _ = std::fs::remove_file(&path);
    }
}

/// Fixed-size slot for a thumbnail whose encoded bytes are already in the transcript.
pub fn thumbnail(data: &Arc<Encoded>, tall: Pixels) -> impl gpui::IntoElement + gpui::Styled + use<> {
    fitted_thumbnail(data, tall, gpui::ObjectFit::Contain)
}

pub fn fitted_thumbnail(data: &Arc<Encoded>, tall: Pixels, fit: gpui::ObjectFit) -> impl gpui::IntoElement + gpui::Styled + use<> {
    rounded_thumbnail(data, tall, fit, gpui::px(0.))
}

pub fn rounded_thumbnail(data: &Arc<Encoded>, tall: Pixels, fit: gpui::ObjectFit, radius: Pixels) -> impl gpui::IntoElement + gpui::Styled + use<> {
    let data = data.clone();
    gpui_kit::thumbnail::visible(Arc::as_ptr(&data) as u64, move |_, window, cx| {
        gpui_kit::thumbnail::image(source_in(&data, tall), "", fit, radius, window, cx)
    })
}

pub use gpui_kit::thumbnail::loading;

/// Outlining feedback captures involves rendering SVG and encoding a new PNG.
/// Keep it in the same background asset as the thumbnail decode.
pub fn capture(key: u64, cap: Arc<client_core::feedback::Capture>, color: [f32; 3]) -> impl gpui::IntoElement + gpui::Styled {
    gpui_kit::thumbnail::visible(key, move |_, window, cx| {
        let digest = crate::ui::hash(("feedback", key, color.map(f32::to_bits)));
        gpui_kit::thumbnail::image(ImageSource::Custom(Arc::new(move |window, cx| {
            let file = File {
                marks: Some((cap.clone(), color)),
                data: Arc::default(),
                digest,
                tall: Some((160. * window.scale_factor()) as u32),
            };
            drawn::<Decode>(&Of::File(file.clone()), &file, window, cx)
        })), "", gpui::ObjectFit::Contain, gpui::px(0.), window, cx)
    })
}
