//! What AVPlayer reads of a video that's on another host, given to it as it comes (AVAssetResourceLoader: its address is
//! one of a scheme the system doesn't know, so it asks here): each stretch of the file it asks for read from the stream
//! (client_core::host_stream) on a thread of its own, till it's had it or says it's no longer wanted.

use std::{
    io::{Read as _, Seek as _, SeekFrom},
    path::Path,
    sync::{Mutex, PoisonError},
};

use client_core::host_stream::{Reader, Stop, Stream};
use dispatch2::DispatchQueue;
use objc2::{AllocAnyThread as _, DefinedClass as _, Message as _, define_class, msg_send, rc::Retained, runtime::ProtocolObject};
use objc2_av_foundation::{AVAssetResourceLoader, AVAssetResourceLoaderDelegate, AVAssetResourceLoadingRequest, AVURLAsset};
use objc2_foundation::{NSData, NSDictionary, NSError, NSLocalizedDescriptionKey, NSObject, NSObjectProtocol, NSString, NSURL};

/// Given to the player at a time.
const EACH: usize = 256 * 1024;

pub struct Given {
    stream: Stream,
    /// The requests being answered, by their address, each stopped by its Stop.
    asked: Mutex<Vec<(usize, Stop)>>,
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and Loader has no Drop. Its methods are called on a queue of its
    // own: what it holds is Send and Sync.
    #[unsafe(super = NSObject)]
    #[name = "BaudeStreamLoader"]
    #[ivars = Given]
    pub struct Loader;

    // SAFETY: nothing's asked of it.
    unsafe impl NSObjectProtocol for Loader {}

    // SAFETY: the signatures are AVAssetResourceLoaderDelegate's.
    unsafe impl AVAssetResourceLoaderDelegate for Loader {
        #[unsafe(method(resourceLoader:shouldWaitForLoadingOfRequestedResource:))]
        fn asked(&self, _: &AVAssetResourceLoader, request: &AVAssetResourceLoadingRequest) -> bool {
            self.answer(request);
            true
        }

        #[unsafe(method(resourceLoader:didCancelLoadingRequest:))]
        fn cancelled(&self, _: &AVAssetResourceLoader, request: &AVAssetResourceLoadingRequest) {
            let key = std::ptr::from_ref(request) as usize;
            self.held().retain(|(k, stop)| {
                if *k == key {
                    stop.stop();
                }
                *k != key
            });
        }
    }
);

/// A request handed to the thread that answers it.
struct Asked(Retained<AVAssetResourceLoadingRequest>);

// SAFETY: a request may be answered from any thread; only the one it's handed to does.
unsafe impl Send for Asked {}

impl Loader {
    pub fn new(stream: Stream) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Given { stream, asked: Mutex::default() });
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }

    pub fn stream(&self) -> &Stream {
        &self.ivars().stream
    }

    /// The asset that asks this for its bytes: this is to be held for as long as it's used (it holds it weakly).
    pub fn asset(&self) -> Result<Retained<AVURLAsset>, String> {
        // (only its ending matters)
        let ending = self.stream().path().extension().unwrap_or_default().to_string_lossy();
        let url = NSURL::URLWithString(&NSString::from_str(&format!("baude-stream://host/video.{ending}"))).ok_or("not a video's name")?;
        let queue = DispatchQueue::new("ie.mpts.baude.stream", None);
        // SAFETY: Loader takes being called on any queue.
        unsafe {
            let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
            asset.resourceLoader().setDelegate_queue(Some(ProtocolObject::from_ref(self)), Some(&queue));
            Ok(asset)
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Vec<(usize, Stop)>> {
        self.ivars().asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, request: &AVAssetResourceLoadingRequest) {
        let stream = self.stream();
        // SAFETY: a request that's just come, as its documentation has it answered.
        let (from, to) = unsafe {
            if let Some(about) = request.contentInformationRequest() {
                about.setContentType(kind(stream.path()).map(NSString::from_str).as_deref());
                about.setContentLength(stream.size() as i64);
                about.setByteRangeAccessSupported(true);
            }
            let Some(data) = request.dataRequest() else { return request.finishLoading() };
            let from = data.requestedOffset().max(0) as u64;
            let to = if data.requestsAllDataToEndOfResource() { stream.size() } else { from.saturating_add(data.requestedLength().max(0) as u64) };
            (from, to.min(stream.size()))
        };
        let reader = stream.reader();
        self.held().push((std::ptr::from_ref(request) as usize, reader.stopper()));
        let request = Asked(request.retain());
        std::thread::spawn(move || give(request, reader, from, to));
    }
}

/// The file's bytes from there to there given to who asked.
fn give(request: Asked, mut reader: Reader, from: u64, to: u64) {
    let request = &request.0;
    let mut buf = vec![0u8; EACH];
    let mut at = from;
    let read = reader.seek(SeekFrom::Start(from)).and_then(|_| {
        while at < to && !unsafe { request.isCancelled() } {
            let most = usize::try_from(to - at).unwrap_or(EACH).min(EACH);
            let n = reader.read(&mut buf[..most])?;
            if n == 0 {
                break;
            }
            at += n as u64;
            // SAFETY: the next of what it asked for, in order.
            objc2::rc::autoreleasepool(|_| unsafe {
                if let Some(data) = request.dataRequest() {
                    data.respondWithData(&NSData::with_bytes(&buf[..n]));
                }
            });
        }
        Ok(())
    });
    // SAFETY: finished once, by the one thread that answers it.
    unsafe {
        if request.isCancelled() {
            return;
        }
        match read {
            Ok(()) => request.finishLoading(),
            Err(why) => {
                let said = NSDictionary::from_slices(&[NSLocalizedDescriptionKey], &[&**NSString::from_str(&why.to_string()) as &objc2::runtime::AnyObject]);
                request.finishLoadingWithError(Some(&NSError::errorWithDomain_code_userInfo(&NSString::from_str("ie.mpts.baude.stream"), 1, Some(&said))));
            }
        }
    }
}

/// A video's type as the system names it, by its ending: None, it's to find out.
fn kind(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" => "public.mpeg-4",
        "m4v" => "com.apple.m4v-video",
        "mov" => "com.apple.quicktime-movie",
        "webm" => "org.webmproject.webm",
        "mkv" => "org.matroska.mkv",
        _ => return None,
    })
}
