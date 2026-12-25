//! A page in GPUI's window (wry: WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux). On macOS the page
//! is WKWebView itself: the page script runs in Emission's own content world
//! (callAsyncJavaScript, awaited), its state is the view's own (title, address, progress, back and forward). Elsewhere a
//! script's answer comes back through wry's IPC.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
};

use client_core::emission::{
    control::{Fut, PageState, Picture, Web},
    page::failure_page,
};
use gpui_kit::wry;
use serde_json::Value;
use tokio::sync::oneshot;

type Pending = Rc<RefCell<HashMap<u64, oneshot::Sender<Result<String, String>>>>>;

pub struct WryWeb {
    pub view: RefCell<Option<Rc<wry::WebView>>>,
    pub title: Rc<RefCell<String>>,
    pub loading: Rc<Cell<bool>>,
    pub failure: RefCell<Option<String>>,
    activity: super::activity::Activity,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pending: Pending,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    next: Cell<u64>,
}

/// What an IPC message from a page says: a script's answer ({id, ok} or {id, err}).
pub fn answered(pending: &Pending, body: &str) {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return;
    };
    let Some(id) = v.get("id").and_then(Value::as_u64) else {
        return;
    };
    if let Some(tx) = pending.borrow_mut().remove(&id) {
        let _ = tx.send(match v.get("err").and_then(Value::as_str) {
            Some(why) => Err(why.to_string()),
            None => Ok(v
                .get("ok")
                .and_then(Value::as_str)
                .unwrap_or("null")
                .to_string()),
        });
    }
}

impl WryWeb {
    pub fn new() -> (Rc<Self>, Pending) {
        let pending: Pending = Rc::default();
        let me = Rc::new(Self {
            view: RefCell::new(None),
            title: Rc::default(),
            loading: Rc::default(),
            failure: RefCell::new(None),
            activity: Default::default(),
            pending: Rc::clone(&pending),
            next: Cell::new(0),
        });
        (me, pending)
    }

    pub fn view(&self) -> Option<Rc<wry::WebView>> {
        self.view.borrow().clone()
    }

    /// Its picture to stand in for it, as it's showing now: a snapshot otherwise waits for the page's next drawing,
    /// which one about to be out of sight may never get to.
    pub fn stand_in(&self) -> Fut<Result<Picture, String>> {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.view() {
            return snapshot_mac(&v, None, true);
        }
        self.snapshot()
    }

    pub fn close(&self) {
        let view = self.view.take();
        self.pending.borrow_mut().clear();
        if let Some(v) = view {
            #[cfg(target_os = "macos")]
            super::asks::hooks::unregister(&v);
            let _ = v.set_visible(false);
        }
    }

    pub fn stop(&self) {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.view() {
            use wry::WebViewExtMacOS;
            unsafe { v.webview().stopLoading() };
        }
    }

    pub fn failed(&self, url: &str, why: &str) {
        *self.failure.borrow_mut() = Some(url.to_string());
        if let Some(v) = self.view() {
            let html = serde_json::to_string(&failure_page(url, why)).unwrap_or_default();
            let _ = v.evaluate_script(&format!(
                "document.open(); document.write({html}); document.close();"
            ));
        }
    }

    /// A picture of the page for a watcher: no bigger than it asked for, where the engine can draw it so.
    pub fn frame(&self, within: (u32, u32)) -> Fut<Result<Picture, String>> {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.view() {
            return snapshot_mac(&v, Some(within), false);
        }
        #[cfg(target_os = "linux")]
        if let Some(v) = self.view() {
            return capture::picture(&v, Some(within));
        }
        let _ = within;
        self.snapshot()
    }

    pub fn progress(&self) -> f64 {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.view() {
            use wry::WebViewExtMacOS;
            return unsafe { v.webview().estimatedProgress() };
        }
        if self.loading.get() { 0.5 } else { 1.0 }
    }

    #[cfg(target_os = "macos")]
    fn run_native(
        &self,
        view: &wry::WebView,
        code: &str,
        page: bool,
    ) -> Fut<Result<String, String>> {
        use block2::RcBlock;
        use objc2::{rc::Retained, runtime::AnyObject};
        use objc2_foundation::{NSError, NSString};
        use objc2_web_kit::WKContentWorld;
        use wry::WebViewExtMacOS;
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let body = NSString::from_str(&format!(
            "return JSON.stringify(await (async () => {{ {code}\n}})() ?? null);"
        ));
        let Some(mtm) = objc2::MainThreadMarker::new() else {
            return Box::pin(async { Err("not on the main thread".to_string()) });
        };
        let world: Retained<WKContentWorld> = unsafe {
            if page {
                WKContentWorld::pageWorld(mtm)
            } else {
                // (kept: WebKit lets a named world go once nothing holds it, and with it what PAGE_JS keeps there
                // between calls (read_page's refs, which click then finds))
                thread_local!(static WORLD: RefCell<Option<Retained<WKContentWorld>>> = const { RefCell::new(None) });
                WORLD.with_borrow_mut(|w| {
                    w.get_or_insert_with(|| WKContentWorld::worldWithName(&NSString::from_str("emission"), mtm)).clone()
                })
            }
        };
        let done = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let answer = if !error.is_null() {
                let e = unsafe { &*error };
                // (the script's own exception, as WebKit tells it, over its "A JavaScript exception occurred")
                let said = e
                    .userInfo()
                    .objectForKey(&NSString::from_str("WKJavaScriptExceptionMessage"))
                    .and_then(|m| m.downcast::<NSString>().ok())
                    .map(|m| m.to_string());
                Err(said.unwrap_or_else(|| e.localizedDescription().to_string()))
            } else if result.is_null() {
                Ok("null".to_string())
            } else {
                let any = unsafe { &*result };
                Ok(any
                    .downcast_ref::<NSString>()
                    .map_or_else(|| "null".to_string(), |s| s.to_string()))
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(answer);
            }
        });
        unsafe {
            view.webview()
                .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &body,
                    None,
                    None,
                    &world,
                    Some(&done),
                );
        }
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
    }
}

impl WryWeb {
    /// The page's view, as AppKit has it (real input's).
    #[cfg(target_os = "macos")]
    fn ns_view(&self) -> Option<objc2::rc::Retained<objc2_app_kit::NSView>> {
        use wry::WebViewExtMacOS;
        self.view().map(|v| objc2::rc::Retained::into_super(objc2::rc::Retained::into_super(v.webview())))
    }

    /// A click made by script: the page's own events (isTrusted false), where there's no real input.
    fn script_click(&self, x: f64, y: f64, button: &str, count: u32, mods: &[String]) {
        // (the page's own events, made by script: no real input through wry)
        if let Some(v) = self.view() {
            let mods = serde_json::to_string(mods).unwrap_or_default();
            let b = if button == "middle" { 1 } else { 0 };
            let _ = v.evaluate_script(&format!(
                "(() => {{ const el = document.elementFromPoint({x}, {y}); if (!el) return; const m = {mods}; const o = \
                 {{bubbles: true, cancelable: true, clientX: {x}, clientY: {y}, button: {b}, shiftKey: m.includes('shift'), \
                 ctrlKey: m.includes('ctrl'), altKey: m.includes('alt'), metaKey: m.includes('cmd')}}; for (let i = 1; i \
                 <= {count}; i++) {{ el.dispatchEvent(new PointerEvent('pointerdown', o)); el.dispatchEvent(new \
                 MouseEvent('mousedown', {{...o, detail: i}})); if (el.focus) el.focus(); el.dispatchEvent(new \
                 PointerEvent('pointerup', o)); el.dispatchEvent(new MouseEvent('mouseup', {{...o, detail: i}})); \
                 el.dispatchEvent(new MouseEvent('click', {{...o, detail: i}})); }} }})()"
            ));
        }
    }

    /// A key made by script (the page's own events), where there's no real input.
    fn script_key(&self, name: &str, mods: &[String]) -> Result<(), String> {
        let v = self.view().ok_or("its tab's closed")?;
        let mods = serde_json::to_string(mods).unwrap_or_default();
        let key = serde_json::to_string(name).unwrap_or_default();
        v.evaluate_script(&format!(
            "(() => {{ const el = document.activeElement || document.body, m = {mods}, k = {key}; const o = {{key: k, \
             bubbles: true, cancelable: true, shiftKey: m.includes('shift'), ctrlKey: m.includes('ctrl'), altKey: \
             m.includes('alt'), metaKey: m.includes('cmd')}}; const go = el.dispatchEvent(new KeyboardEvent('keydown', o)); \
             if (go && k === 'Enter' && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit(); \
             el.dispatchEvent(new KeyboardEvent('keyup', o)); }})()"
        ))
        .map_err(|e| e.to_string())
    }
}

impl Web for WryWeb {
    fn show_activity(&self) {
        if let Some(view) = self.view() {
            self.activity.pulse(&view);
        }
    }

    fn run_js(&self, code: String, page: bool) -> Fut<Result<String, String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        #[cfg(target_os = "macos")]
        {
            let _ = page;
            return self.run_native(&view, &code, page);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = page; // (no content worlds through wry here: the page's own)
            let id = self.next.get() + 1;
            self.next.set(id);
            let (tx, rx) = oneshot::channel();
            self.pending.borrow_mut().insert(id, tx);
            let script = format!(
                "(async () => {{ {code}\n}})().then(v => window.ipc.postMessage(JSON.stringify({{id: {id}, ok: \
                 JSON.stringify(v ?? null)}})), e => window.ipc.postMessage(JSON.stringify({{id: {id}, err: String(e && \
                 e.message || e)}})));"
            );
            if let Err(e) = view.evaluate_script(&script) {
                self.pending.borrow_mut().remove(&id);
                return Box::pin(async move { Err(e.to_string()) });
            }
            Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
        }
    }

    fn alive(&self) -> bool {
        self.view.borrow().is_some()
    }

    fn state(&self) -> PageState {
        let Some(v) = self.view() else {
            return PageState::default();
        };
        #[cfg(target_os = "macos")]
        {
            use wry::WebViewExtMacOS;
            let wk = v.webview();
            return unsafe {
                PageState {
                    url: wk
                        .URL()
                        .and_then(|u| u.absoluteString())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    title: wk.title().map(|s| s.to_string()).unwrap_or_default(),
                    loading: wk.isLoading(),
                    can_back: wk.canGoBack(),
                    can_forward: wk.canGoForward(),
                }
            };
        }
        #[cfg(not(target_os = "macos"))]
        PageState {
            url: v.url().unwrap_or_default(),
            title: self.title.borrow().clone(),
            loading: self.loading.get(),
            can_back: true,
            can_forward: false,
        }
    }

    fn load(&self, url: &str) {
        if let Some(v) = self.view() {
            *self.failure.borrow_mut() = None;
            let _ = v.load_url(url);
        }
    }

    fn back(&self) {
        if let Some(v) = self.view() {
            let _ = v.evaluate_script("history.back()");
        }
    }

    fn forward(&self) {
        if let Some(v) = self.view() {
            let _ = v.evaluate_script("history.forward()");
        }
    }

    fn reload(&self) {
        if let Some(v) = self.view() {
            let _ = v.reload();
        }
    }

    fn snapshot(&self) -> Fut<Result<Picture, String>> {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.view() {
            return snapshot_mac(&v, None, false);
        }
        #[cfg(target_os = "linux")]
        if let Some(v) = self.view() {
            return capture::picture(&v, None);
        }
        Box::pin(async { Err("this browser can't take a picture of its page".to_string()) })
    }

    #[cfg(target_os = "linux")]
    fn pdf_text(&self, cap: i64) -> Option<String> {
        use wry::WebViewExtUnix;
        super::pdf::showing(&self.view()?.webview()).then(|| super::pdf::text_script(cap))
    }

    fn pdf(&self, path: PathBuf) -> Fut<Result<(), String>> {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.view() {
            return pdf_mac(&v, path);
        }
        let _ = path;
        Box::pin(async { Err("this browser can't write a PDF of its page".to_string()) })
    }

    // (macOS: real input, AppKit's own events given to the page's view as a person's are (client_core::mac_input,
    // GTK's Emission's too), so a site sees trusted events; elsewhere the page's own events, made by script)
    fn move_to(&self, x: f64, y: f64) {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view() {
            client_core::mac_input::move_to(&v, x, y);
        }
        let _ = (x, y);
    }

    fn click(&self, x: f64, y: f64, button: &str, count: u32, mods: &[String], press_ms: Option<u64>) {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view() {
            return client_core::mac_input::click(&v, x, y, button, count, mods, press_ms);
        }
        self.script_click(x, y, button, count, mods);
        let _ = press_ms;
    }

    fn drag(&self, path: &[(f64, f64)]) {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view() {
            client_core::mac_input::drag(&v, path);
        }
        let _ = path;
    }

    fn key(&self, name: &str, mods: &[String]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view() {
            return client_core::mac_input::key(&v, name, mods);
        }
        self.script_key(name, mods)
    }

    fn type_char(&self, ch: char) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view() {
            return client_core::mac_input::type_char(&v, ch);
        }
        let _ = ch;
        false // (typed by the page's own editing: insertText)
    }

    fn wheel(&self, x: f64, y: f64, dx: i64, dy: i64) -> Result<(), String> {
        // (a window on screen only: a wheel's event finds its window by where it is on the screen, and a Bot's is
        // never shown (in unseen while it's watched: unseen.rs); there the page's scrolled by script)
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view()
            && v.window().is_some_and(|w| w.isVisible() && w.alphaValue() > 0.0)
        {
            return client_core::mac_input::wheel(&v, x, y, dx, dy);
        }
        let _ = (x, y, dx, dy);
        Err("no real wheel here".into())
    }

    fn keyed(&self) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(v) = self.ns_view() {
            return client_core::mac_input::keyed(&v);
        }
        false
    }
}

#[cfg(target_os = "macos")]
/// Its picture, no larger than within; as_is: what it shows now, not what its next drawing will.
fn snapshot_mac(view: &wry::WebView, within: Option<(u32, u32)>, as_is: bool) -> Fut<Result<Picture, String>> {
    use block2::RcBlock;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSError;
    use wry::WebViewExtMacOS;
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let got = if image.is_null() {
            Err(if error.is_null() {
                "no picture".to_string()
            } else {
                unsafe { (*error).localizedDescription().to_string() }
            })
        } else {
            // (what it's read through let go of now: this thread's own pool isn't emptied till the app's next event,
            // which a window no one's at may not get for seconds, a picture's copies kept for each frame till then)
            objc2::rc::autoreleasepool(|_| {
                let image = unsafe { (*image).CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
                let rgba = crate::mac_picture::rgba(&image)?;
                Some(Picture { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
            })
                .ok_or_else(|| "the picture couldn't be read".to_string())
        };
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(got);
        }
    });
    let page = view.webview();
    // (never made bigger than it is; its width in points)
    let width = within.and_then(|(w, h)| {
        let size = page.bounds().size;
        let dots = page.window().map_or(1.0, |w| w.backingScaleFactor());
        let fit = (f64::from(w) / (size.width * dots)).min(f64::from(h) / (size.height * dots));
        (fit < 1.0).then(|| (size.width * fit).floor())
    });
    let conf = objc2::MainThreadMarker::new().filter(|_| as_is || width.is_some()).map(|mtm| unsafe {
        let conf = objc2_web_kit::WKSnapshotConfiguration::new(mtm);
        conf.setAfterScreenUpdates(!as_is);
        conf.setSnapshotWidth(width.map(objc2_foundation::NSNumber::new_f64).as_deref());
        conf
    });
    unsafe { page.takeSnapshotWithConfiguration_completionHandler(conf.as_deref(), &done) };
    Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
}

#[cfg(target_os = "macos")]
fn pdf_mac(view: &wry::WebView, path: PathBuf) -> Fut<Result<(), String>> {
    use block2::RcBlock;
    use objc2_foundation::{NSData, NSError};
    use wry::WebViewExtMacOS;
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
        let got = if data.is_null() {
            Err(if error.is_null() {
                "no PDF".to_string()
            } else {
                unsafe { (*error).localizedDescription().to_string() }
            })
        } else {
            std::fs::write(&path, unsafe { (*data).to_vec() }).map_err(|e| e.to_string())
        };
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(got);
        }
    });
    unsafe {
        view.webview()
            .createPDFWithConfiguration_completionHandler(None, &done)
    };
    Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
}

/// The page's store keeping cookies and storage under another site's page as a browser without tracking prevention
/// keeps them (off), or blocking them as Safari does (on): the profile's whole store, its other pages too.
#[cfg(target_os = "macos")]
pub fn block_tracking(view: &wry::WebView, on: bool) {
    use objc2::{msg_send, rc::Retained, runtime::{AnyObject, Bool}, sel};
    use wry::WebViewExtMacOS;
    let page = view.webview();
    unsafe {
        let config: Option<Retained<AnyObject>> = msg_send![&*page, configuration];
        let Some(config) = config else { return };
        let store: Option<Retained<AnyObject>> = msg_send![&*config, websiteDataStore];
        let Some(store) = store else { return };
        let set = sel!(_setResourceLoadStatisticsEnabled:);
        let responds: Bool = msg_send![&*store, respondsToSelector: set];
        if responds.as_bool() {
            let _: () = msg_send![&*store, _setResourceLoadStatisticsEnabled: Bool::new(on)];
        }
    }
}

/// A profile's store deleted (its cookies, logins' sessions, sites' data: macOS 14's dataStoreForIdentifier store,
/// none of its pages open); done told why not, if it wasn't.
#[cfg(target_os = "macos")]
pub fn forget_store(profile: &str, done: impl FnOnce(Option<String>) + 'static) {
    use block2::RcBlock;
    use objc2::{msg_send, rc::Retained, runtime::{AnyClass, AnyObject}, sel};
    use objc2_foundation::{NSError, NSString};
    let (Some(store), Some(uuid)) = (AnyClass::get(c"WKWebsiteDataStore"), AnyClass::get(c"NSUUID")) else {
        return done(None);
    };
    if !store.metaclass().responds_to(sel!(removeDataStoreForIdentifier:completionHandler:)) {
        return done(None);
    }
    let text = NSString::from_str(profile);
    let id: Option<Retained<AnyObject>> = unsafe {
        let made: objc2::rc::Allocated<AnyObject> = msg_send![uuid, alloc];
        msg_send![made, initWithUUIDString: &*text]
    };
    let Some(id) = id else { return done(None) };
    let done = RefCell::new(Some(done));
    let finished = RcBlock::new(move |error: *mut NSError| {
        let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
        if let Some(d) = done.borrow_mut().take() {
            d(why);
        }
    });
    let _: () = unsafe { msg_send![store, removeDataStoreForIdentifier: &*id, completionHandler: &*finished] };
}

#[cfg(target_os = "linux")]
mod capture;
