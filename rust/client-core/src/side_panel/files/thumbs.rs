//! Files' thumbnails from the system's thumbnailer, as the file manager shows them: QuickLook's on macOS,
//! and on Linux the freedesktop thumbnail cache (~/.cache/thumbnails), filled by the thumbnailers installed for it
//! (*.thumbnailer, as Nautilus runs them) when it hasn't one yet. Made off the main loop by two workers, what was
//! asked for last first; kept (the latest, up to KEPT_BYTES) until the file changes.

use std::{
    collections::{HashMap, VecDeque},
    io::Cursor,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, UNIX_EPOCH},
};

/// A thumbnail: RGBA pixels, straight alpha.
#[derive(Debug)]
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The same as a PNG (what a frontend's image decoder takes).
    pub png: Vec<u8>,
}

/// The kinds a picture of the file says what's in it for (DOCUMENT_TYPES).
const DOCUMENT_TYPES: &[&str] = &[
    "application/pdf",
    "application/postscript",
    "application/epub+zip",
    "application/rtf",
    "application/vnd.",
    "application/x-iwork",
    "application/msword",
    "application/x-krita",
    "application/x-blender",
    "font/",
    "model/",
];

pub fn mime_of(path: &str) -> String {
    mime_guess::from_path(path)
        .first_raw()
        .unwrap_or("")
        .to_owned()
}

/// Whether a file's kind has a thumbnail worth showing (pictures, video, audio's cover, documents).
pub fn wanted(path: &str) -> bool {
    let mime = mime_of(path);
    if mime == "video/mp2t" || path.ends_with(".ts") {
        return false; // (.ts: TypeScript, far likelier)
    }
    matches!(mime.split('/').next(), Some("image" | "video" | "audio"))
        || DOCUMENT_TYPES.iter().any(|t| mime.starts_with(t))
}

const KEPT_BYTES: usize = 48 << 20;
const WORKERS: usize = 2;

type Key = (String, u128, u64, u32);
type Done = Box<dyn FnOnce(Option<Arc<Thumb>>) + Send>;

#[derive(Default)]
struct Pool {
    kept: VecDeque<(Key, Arc<Thumb>)>,
    kept_bytes: usize,
    waiting: HashMap<Key, Vec<(Done, Option<Box<dyn Fn() -> bool + Send>>)>>,
    jobs: Vec<(Key, String)>,
    workers: usize,
}

fn pool() -> &'static (Mutex<Pool>, Condvar) {
    static POOL: OnceLock<(Mutex<Pool>, Condvar)> = OnceLock::new();
    POOL.get_or_init(Default::default)
}

/// done(thumbnail or None) for path's thumbnail at most px pixels on its longest side, called on a worker thread (or
/// at once, if it's kept): the frontend takes it to its main loop. alive(): whether it's still wanted (a row scrolled
/// past isn't); not made if nothing that asked for it still wants it.
pub fn thumbnail(
    path: &str,
    px: u32,
    done: impl FnOnce(Option<Arc<Thumb>>) + Send + 'static,
    alive: Option<Box<dyn Fn() -> bool + Send>>,
) {
    let Ok(meta) = std::fs::metadata(path) else {
        return done(None);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key: Key = (path.to_owned(), mtime, meta.len(), px);
    let (lock, ready) = pool();
    let mut p = lock.lock().unwrap();
    if let Some(i) = p.kept.iter().position(|(k, _)| *k == key) {
        let hit = p.kept.remove(i).unwrap();
        let thumb = hit.1.clone();
        p.kept.push_back(hit);
        drop(p);
        return done(Some(thumb));
    }
    if let Some(list) = p.waiting.get_mut(&key) {
        list.push((Box::new(done), alive));
        return;
    }
    p.waiting.insert(key.clone(), vec![(Box::new(done), alive)]);
    p.jobs.push((key, path.to_owned()));
    if p.workers < WORKERS {
        p.workers += 1;
        std::thread::Builder::new()
            .name("thumbs".into())
            .spawn(work)
            .ok();
    }
    ready.notify_one();
}

fn work() {
    let (lock, ready) = pool();
    loop {
        let (key, path) = {
            let mut p = lock.lock().unwrap();
            while p.jobs.is_empty() {
                p = ready.wait(p).unwrap();
            }
            p.jobs.pop().unwrap()
        };
        {
            let mut p = lock.lock().unwrap();
            let still = p
                .waiting
                .get(&key)
                .is_some_and(|w| w.iter().any(|(_, a)| a.as_ref().is_none_or(|a| a())));
            if !still {
                p.waiting.remove(&key);
                continue;
            }
        }
        let thumb = make(&path, key.3).map(Arc::new);
        let waiting = {
            let mut p = lock.lock().unwrap();
            if let Some(t) = &thumb {
                p.kept_bytes += t.rgba.len();
                p.kept.push_back((key.clone(), t.clone()));
                while p.kept_bytes > KEPT_BYTES && p.kept.len() > 1 {
                    if let Some((_, old)) = p.kept.pop_front() {
                        p.kept_bytes -= old.rgba.len();
                    }
                }
            }
            p.waiting.remove(&key).unwrap_or_default()
        };
        for (done, _) in waiting {
            done(thumb.clone());
        }
    }
}

/// path's thumbnail now, made here (on the caller's thread).
pub fn make(path: &str, px: u32) -> Option<Thumb> {
    let image = if cfg!(target_os = "macos") {
        quicklook(path, px)
    } else {
        freedesktop(path, px)
    }?;
    Some(finish(fitted(image, px)))
}

fn fitted(image: image::DynamicImage, px: u32) -> image::DynamicImage {
    if image.width() <= px && image.height() <= px {
        image
    } else {
        image.resize(px, px, image::imageops::FilterType::Lanczos3)
    }
}

fn finish(image: image::DynamicImage) -> Thumb {
    let rgba = image.to_rgba8();
    let mut png = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(rgba.clone())
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png);
    Thumb {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        png,
    }
}

// ---------------------------------------------------------------------------------------------------- macOS --

#[cfg(target_os = "macos")]
#[link(name = "QuickLookThumbnailing", kind = "framework")]
#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

/// QuickLook's thumbnail (the system's, as Finder's). Asked for in this process, never by qlmanage: that sandboxes
/// itself, so it can't run in an app that's in a sandbox already (--snapshot's).
#[cfg(target_os = "macos")]
fn quicklook(path: &str, px: u32) -> Option<image::DynamicImage> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSError, NSSize, NSString, NSURL};
    /// QLThumbnailGenerationRequestRepresentationTypeThumbnail: never the file's icon.
    const THUMBNAIL: usize = 1 << 2;
    let dir = tempfile::Builder::new().prefix("baude-thumb-").tempdir().ok()?;
    let out = dir.path().join("thumb.png");
    let (done, saved) = std::sync::mpsc::channel();
    objc2::rc::autoreleasepool(|_| {
        let file = NSURL::fileURLWithPath(&NSString::from_str(path));
        let to = NSURL::fileURLWithPath(&NSString::from_str(out.to_str()?));
        let size = NSSize::new(px.into(), px.into());
        let done = block2::RcBlock::new(move |error: *mut NSError| {
            let _ = done.send(error.is_null());
        });
        // SAFETY: QuickLookThumbnailing's own signatures; the generator copies the block, and holds the request.
        unsafe {
            let request: *mut AnyObject = msg_send![class!(QLThumbnailGenerationRequest), alloc];
            let request: *mut AnyObject = msg_send![request, initWithFileAtURL: &*file, size: size, scale: 1f64, representationTypes: THUMBNAIL];
            let request = Retained::from_raw(request)?;
            let generator: Option<Retained<AnyObject>> = msg_send![class!(QLThumbnailGenerator), sharedGenerator];
            let generator = generator?;
            let png: Option<Retained<AnyObject>> = msg_send![class!(UTType), typeWithIdentifier: &*NSString::from_str("public.png")];
            let png = png?;
            let _: () = msg_send![&*generator, saveBestRepresentationForRequest: &*request, toFileAtURL: &*to, asContentType: &*png, completionHandler: &*done];
            // (a corrupt file must not keep one of the two workers)
            let ok = saved.recv_timeout(Duration::from_secs(10));
            if ok.is_err() {
                let _: () = msg_send![&*generator, cancelRequest: &*request];
            }
            ok.ok()?.then_some(())
        }
    })?;
    in_srgb(out.to_str()?)
}

/// A picture file read in sRGB: QuickLook saves some (a video's) in the screen's own colours, which image::open
/// doesn't look at.
#[cfg(target_os = "macos")]
fn in_srgb(path: &str) -> Option<image::DynamicImage> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSData, NSDictionary, NSString};
    /// NSBitmapImageFileTypePNG.
    const PNG: usize = 4;
    let png = objc2::rc::autoreleasepool(|_| {
        // SAFETY: AppKit's own signatures; bitmaps are read and converted off the main thread.
        unsafe {
            let read: Option<Retained<AnyObject>> = msg_send![class!(NSBitmapImageRep), imageRepWithContentsOfFile: &*NSString::from_str(path)];
            let srgb: Option<Retained<AnyObject>> = msg_send![class!(NSColorSpace), sRGBColorSpace];
            let read = read?;
            let converted: Option<Retained<AnyObject>> = msg_send![&*read, bitmapImageRepByConvertingToColorSpace: &*srgb?, renderingIntent: 0isize];
            let none = NSDictionary::<AnyObject, AnyObject>::new();
            let png: Option<Retained<NSData>> = msg_send![&*converted?, representationUsingType: PNG, properties: &*none];
            png.map(|d| d.to_vec())
        }
    })?;
    image::load_from_memory(&png).ok()
}

#[cfg(not(target_os = "macos"))]
fn quicklook(_path: &str, _px: u32) -> Option<image::DynamicImage> {
    None
}

// ---------------------------------------------------------------------------------------------- freedesktop --
// https://specifications.freedesktop.org/thumbnail-spec/: a file's thumbnail is <cache>/thumbnails/<size>/<md5 of its
// URI>.png, a PNG whose Thumb::URI and Thumb::MTime say what it's of. A file no thumbnailer could do is marked under
// fail/<app>, so it isn't tried again until it changes.

const SIZES: &[(&str, u32)] = &[
    ("normal", 128),
    ("large", 256),
    ("x-large", 512),
    ("xx-large", 1024),
];
const FAIL_DIR: &str = "baude-1";
/// A file written this lately may be written still.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(2);

fn cache_root() -> PathBuf {
    crate::folders::cache().join("thumbnails")
}

/// A path's URI as GLib writes it (the cache's names are this hashed).
pub fn file_uri(path: &str) -> String {
    let abs = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = String::from("file://");
    for b in abs.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn md5_name(uri: &str) -> String {
    use md5::{Digest, Md5};
    let digest = Md5::digest(uri.as_bytes());
    let mut s: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    s.push_str(".png");
    s
}

/// A PNG's tEXt chunks.
fn png_texts(path: &Path) -> Option<HashMap<String, String>> {
    let file = std::fs::File::open(path).ok()?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let reader = decoder.read_info().ok()?;
    Some(
        reader
            .info()
            .uncompressed_latin1_text
            .iter()
            .map(|t| (t.keyword.clone(), t.text.clone()))
            .collect(),
    )
}

enum Cached {
    Hit(image::DynamicImage),
    Failed,
    Miss,
}

fn cached(uri: &str, mtime: u64, sizes: &[&str]) -> Cached {
    let name = md5_name(uri);
    let root = cache_root();
    for size in sizes {
        let path = root.join(size).join(&name);
        if let Some(texts) = png_texts(&path)
            && texts.get("Thumb::URI").is_none_or(|u| u == uri)
            && texts.get("Thumb::MTime").map(String::as_str) == Some(&mtime.to_string())
            && let Ok(image) = image::open(&path)
        {
            return Cached::Hit(image);
        }
    }
    let fail = root.join("fail").join(FAIL_DIR).join(&name);
    if png_texts(&fail)
        .is_some_and(|t| t.get("Thumb::MTime").map(String::as_str) == Some(&mtime.to_string()))
    {
        return Cached::Failed;
    }
    Cached::Miss
}

/// MIME type → the Exec line of the thumbnailer installed for it (the first found in XDG_DATA_DIRS, the user's first).
fn thumbnailers() -> &'static HashMap<String, String> {
    static FOUND: OnceLock<HashMap<String, String>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let mut dirs = vec![crate::folders::data()];
        let system = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        dirs.extend(system.split(':').map(PathBuf::from));
        let mut found = HashMap::new();
        for dir in dirs {
            let Ok(read) = std::fs::read_dir(dir.join("thumbnailers")) else {
                continue;
            };
            let mut names: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
            names.sort();
            for path in names
                .into_iter()
                .filter(|p| p.extension().is_some_and(|e| e == "thumbnailer"))
            {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let (mut exec, mut mimes, mut in_entry) = (None, Vec::new(), false);
                for line in text.lines() {
                    let line = line.trim();
                    if line.starts_with('[') {
                        in_entry = line == "[Thumbnailer Entry]";
                    } else if in_entry && let Some((k, v)) = line.split_once('=') {
                        match k.trim() {
                            "Exec" => exec = Some(v.trim().to_owned()),
                            "MimeType" => {
                                mimes = v
                                    .split(';')
                                    .filter(|m| !m.is_empty())
                                    .map(str::to_owned)
                                    .collect()
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(exec) = exec {
                    for mime in mimes {
                        found.entry(mime).or_insert_with(|| exec.clone());
                    }
                }
            }
        }
        found
    })
}

fn run_thumbnailer(exec: &str, path: &str, uri: &str, px: u32) -> Option<image::DynamicImage> {
    let dir = tempfile::Builder::new()
        .prefix("baude-thumb-")
        .tempdir()
        .ok()?;
    let out = dir.path().join("out.png");
    let words = shell_words::split(exec).ok()?;
    let args: Vec<String> = words
        .iter()
        .map(|w| {
            let mut s = String::new();
            let mut chars = w.chars();
            while let Some(c) = chars.next() {
                if c != '%' {
                    s.push(c);
                    continue;
                }
                match chars.next() {
                    Some('i') => s.push_str(path),
                    Some('u') => s.push_str(uri),
                    Some('o') => s.push_str(&out.to_string_lossy()),
                    Some('s') => s.push_str(&px.to_string()),
                    Some('%') => s.push('%'),
                    Some(other) => {
                        s.push('%');
                        s.push(other)
                    }
                    None => s.push('%'),
                }
            }
            s
        })
        .collect();
    let (program, rest) = args.split_first()?;
    let mut child = Command::new(program)
        .args(rest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    image::open(out).ok()
}

/// Into the cache as the spec has it: written aside, the owner's alone, then moved into place.
fn save(image: &image::DynamicImage, folder: &Path, name: &str, uri: &str, mtime: u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder);
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::create_dir_all(folder);
    }
    let rgba = image.to_rgba8();
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, rgba.width(), rgba.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        for (k, v) in [
            ("Thumb::URI", uri),
            ("Thumb::MTime", &mtime.to_string()),
            ("Software", "Baude"),
        ] {
            let _ = encoder.add_text_chunk(k.into(), v.into());
        }
        let Ok(mut writer) = encoder.write_header() else {
            return;
        };
        if writer.write_image_data(&rgba).is_err() {
            return;
        }
    }
    if let Ok(mut tmp) = tempfile::Builder::new()
        .prefix(".baude-")
        .tempfile_in(folder)
    {
        use std::io::Write;
        if tmp.write_all(&bytes).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = tmp
                    .as_file()
                    .set_permissions(std::fs::Permissions::from_mode(0o600));
            }
            let _ = tmp.persist(folder.join(name));
        }
    }
}

fn freedesktop(path: &str, px: u32) -> Option<image::DynamicImage> {
    let mtime = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    let uri = file_uri(path);
    let fits: Vec<&str> = SIZES
        .iter()
        .filter(|(_, n)| *n >= px)
        .map(|(s, _)| *s)
        .collect();
    let fits = if fits.is_empty() {
        vec!["xx-large"]
    } else {
        fits
    };
    match cached(&uri, mtime, &fits) {
        Cached::Failed => return None,
        Cached::Hit(image) => return Some(image),
        Cached::Miss => {}
    }
    // (one written just now may be only part there, and the next write leave it the same second: made, not kept)
    let settled = || {
        let at = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        at.is_some_and(|at| at.elapsed().map_or(true, |since| since > SETTLED) && at.duration_since(UNIX_EPOCH).is_ok_and(|d| d.as_secs() == mtime))
    };
    let was_settled = settled();
    let (size, n) = SIZES
        .iter()
        .copied()
        .find(|(_, n)| *n >= px)
        .unwrap_or(SIZES[SIZES.len() - 1]);
    let mime = mime_of(path);
    let exec = thumbnailers().get(&mime);
    let mut made = exec.and_then(|e| run_thumbnailer(e, path, &uri, n));
    if made.is_none() && mime.starts_with("image/") {
        // (no thumbnailer for it: decoded here, as file managers do too)
        made = image::open(path).ok().map(|i| fitted(i, n));
    }
    let name = md5_name(&uri);
    let root = cache_root();
    let Some(image) = made else {
        if was_settled && settled() && (exec.is_some() || mime.starts_with("image/")) {
            let mark = image::DynamicImage::new_rgba8(1, 1);
            save(&mark, &root.join("fail").join(FAIL_DIR), &name, &uri, mtime);
        }
        return None;
    };
    let image = fitted(image, n);
    if was_settled && settled() && !path.starts_with(&format!("{}/", root.to_string_lossy())) {
        save(&image, &root.join(size), &name, &uri, mtime);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert!(wanted("a.png") && wanted("b.pdf") && wanted("c.mp4"));
        assert!(!wanted("main.ts") && !wanted("x.py") && !wanted("README"));
    }

    #[test]
    fn uri_as_glib_writes_it() {
        assert_eq!(file_uri("/a b/c#d.png"), "file:///a%20b/c%23d.png");
        assert_eq!(md5_name("file:///x").len(), 36);
    }
}
