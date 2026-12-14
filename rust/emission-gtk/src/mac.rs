//! A page on macOS (emissionmac.MacWeb): Apple's WKWebView, laid over its place in the GTK window (a subview of the
//! window's content view, its frame kept on its place's), on its profile's own store (dataStoreForIdentifier:, kept
//! on disk apart from the others'). Read and driven for Control: the page script in Emission's own content world,
//! real input as AppKit events given to the view (a mouse's, a key's, a wheel's), frames from other sites reached
//! through the frames it's seen load. GTK keeps wheels, gestures and keys for its own surface, so those are taken off
//! AppKit's queue first and given to the page under them, or the page that has the keys (route_events).

#![allow(unused_unsafe)] // (which of objc2's generated methods are unsafe changes from one version to the next)

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    path::PathBuf,
    ptr::NonNull,
    rc::{Rc, Weak},
};

use block2::{Block, RcBlock};
use client_core::emission::{
    address::download_path,
    control::{Fut, PageState, Picture, Web},
    page::{CONSOLE_JS, failure_page},
    profiles::blocks_tracking,
    protocol::Cookie,
};
use gtk::{glib, prelude::*};
use gtk4 as gtk;
use objc2::{
    MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, NSObject, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSEventType, NSImage,
    NSView, NSWindow,
};
use objc2_foundation::{
    NSArray, NSData, NSDictionary, NSError, NSHTTPCookie, NSNumber, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString, NSURL, NSURLAuthenticationChallenge, NSURLCredential,
    NSURLCredentialPersistence, NSURLRequest, NSURLResponse, NSURLSessionAuthChallengeDisposition,
    NSUUID,
};
use objc2_web_kit::{
    WKContentWorld, WKDownload, WKDownloadDelegate, WKFrameInfo, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKOpenPanelParameters, WKScriptMessage, WKScriptMessageHandler,
    WKSnapshotConfiguration, WKUIDelegate, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
    WKWindowFeatures,
};
use tokio::sync::oneshot;

use super::engine::{DialogAnswer, DialogKind, Files, PageEvents, SignIn};

/// What WebKit gives a page that another opened (its configuration, the opener's store and window.opener in it).
pub type Opener = Retained<WKWebViewConfiguration>;

/// A frame's path (its window.frames index in each frame it's in, from the top), asked of any site's.
const FRAME_PATH_JS: &str = "const p = [];
for (let w = window; w !== w.top; w = w.parent) {
  let i = 0;
  while (i < w.parent.frames.length && w.parent.frames[i] !== w) i++;
  p.unshift(i);
}
return p;";
/// A frame asked to run what's meant for another: its answer.
const FRAME_ELSEWHERE: &str = "\u{2063}elsewhere";
/// A page's frames kept at most, the newest: ads and widgets come and go.
const FRAMES_KEPT: usize = 64;
/// Its layer over the tiles GTK draws the window in (they're added at the top as they're laid out again).
const ON_TOP: f64 = 1000.0;
/// An Adw dialog's sheet's corners, cut out of the page.
const DIALOG_RADIUS: f64 = 12.0;

const SHIFT: usize = 1 << 17;
const CTRL: usize = 1 << 18;
const ALT: usize = 1 << 19;
const CMD: usize = 1 << 20;

thread_local! {
    /// Each view's page, by its pointer: what the delegate's told about.
    static VIEWS: RefCell<HashMap<usize, Weak<Page>>> = RefCell::new(HashMap::new());
    /// Each download's path, by its pointer.
    static DOWNLOADS: RefCell<HashMap<usize, PathBuf>> = RefCell::new(HashMap::new());
    static DELEGATE: RefCell<Option<Retained<EmissionDelegate>>> = const { RefCell::new(None) };
    /// The page a wheel's or trackpad's gesture went to at its start (its momentum goes there too); None: GTK's.
    static GESTURE_TO: Cell<Option<usize>> = const { Cell::new(None) };
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("Emission's pages live on the main thread")
}

fn page_of(view: &WKWebView) -> Option<Rc<Page>> {
    VIEWS.with(|v| {
        v.borrow()
            .get(&(view as *const WKWebView as usize))
            .and_then(Weak::upgrade)
    })
}

fn pages() -> Vec<Rc<Page>> {
    VIEWS.with(|v| v.borrow().values().filter_map(Weak::upgrade).collect())
}

fn responds(obj: &AnyObject, sel: Sel) -> bool {
    let yes: Bool = unsafe { msg_send![obj, respondsToSelector: sel] };
    yes.as_bool()
}

/// The keys window's GTK widgets' (its content view first responder), not a page's.
pub fn keys_to_gtk(window: &impl IsA<gtk::Window>) {
    if let Some(root) = window.as_ref().root()
        && let Some(win) = native_window(&root)
        && win.firstResponder().is_some_and(|r| is_page_view(&r).is_some())
    {
        win.makeFirstResponder(win.contentView().as_deref().map(|v| v.as_ref()));
    }
}

fn data_store(profile: &str) -> Option<Retained<WKWebsiteDataStore>> {
    // (a store per profile is macOS 14's: before, every profile shares WebKit's default one)
    let class = AnyClass::get(c"WKWebsiteDataStore")?;
    if !class.metaclass().responds_to(sel!(dataStoreForIdentifier:)) {
        return None;
    }
    let uuid = NSUUID::from_string(&ns(profile))?;
    Some(unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm()) })
}

/// store's cookies and storage under another site's page kept as a browser without tracking prevention keeps them
/// (allowed), or blocked as Safari blocks them.
fn cross_site(store: &WKWebsiteDataStore, allowed: bool) {
    let sel = sel!(_setResourceLoadStatisticsEnabled:);
    if responds(store, sel) {
        let _: () = unsafe { msg_send![store, _setResourceLoadStatisticsEnabled: Bool::new(!allowed)] };
    }
}

pub fn block_tracking(profile: &str, on: bool) {
    if let Some(store) = data_store(profile) {
        cross_site(&store, !on);
    }
}

/// Plain http opens as in any browser (a dev server on app.localhost, a box on the LAN): App Transport Security,
/// which WebKit's network process takes from this process's bundle, told in memory before WebKit's first asked that
/// a web view's loads are anyone's (NSAllowsArbitraryLoadsInWebContent, what's meant for a browser).
fn allow_http() {
    unsafe {
        let bundle: Retained<AnyObject> = msg_send![AnyClass::get(c"NSBundle").unwrap(), mainBundle];
        let info: Option<Retained<AnyObject>> = msg_send![&bundle, infoDictionary];
        let Some(info) = info else { return };
        let yes = NSNumber::new_bool(true);
        let ats = NSDictionary::<NSString, AnyObject>::from_slices(
            &[&*ns("NSAllowsArbitraryLoadsInWebContent")],
            &[yes.as_ref()],
        );
        if responds(&info, sel!(setObject:forKey:)) {
            let _: () = msg_send![&info, setObject: &*ats, forKey: &*ns("NSAppTransportSecurity")];
        }
    }
}

/// Safari's own name (this WebKit is Safari's): WKWebView's names no browser, which some sites take badly.
fn user_agent() -> String {
    let version = std::fs::read("/Applications/Safari.app/Contents/Info.plist")
        .ok()
        .and_then(|b| {
            let text = String::from_utf8_lossy(&b).into_owned();
            let at = text.find("CFBundleShortVersionString")?;
            let rest = &text[at..];
            let s = rest.find("<string>")? + 8;
            let e = rest[s..].find("</string>")?;
            Some(rest[s..s + e].split('.').next()?.to_string())
        })
        .unwrap_or_else(|| "18".into());
    format!("Version/{version}.0 Safari/605.1.15")
}

/// The NSWindow GTK draws root in.
fn native_window(root: &gtk::Root) -> Option<Retained<NSWindow>> {
    unsafe extern "C" {
        fn gdk_macos_surface_get_native_window(surface: *mut c_void) -> *mut c_void;
    }
    let surface = root.surface()?;
    if !surface.type_().name().starts_with("GdkMacos") {
        return None;
    }
    let ptr = unsafe {
        gdk_macos_surface_get_native_window(
            glib::translate::ToGlibPtr::<*mut gtk::gdk::ffi::GdkSurface>::to_glib_none(&surface).0
                as *mut c_void,
        )
    };
    unsafe { Retained::retain(ptr as *mut NSWindow) }
}

/// A frame's key: WebKit's own id for it where it says one, else where it is and whose.
fn frame_key(info: &WKFrameInfo, said: &str) -> String {
    unsafe {
        if responds(info, sel!(_handle)) {
            let handle: Option<Retained<AnyObject>> = msg_send![info, _handle];
            if let Some(h) = handle
                && responds(&h, sel!(frameID))
            {
                let id: u64 = msg_send![&h, frameID];
                return format!("id:{id}");
            }
        }
    }
    format!("at:{said}")
}

struct Blocker {
    view: Retained<NSView>,
}

pub struct Page {
    pub view: RefCell<Option<Retained<WKWebView>>>,
    /// The address a load failed at (not where its tab's been: history leaves it out).
    pub failure: RefCell<Option<String>>,
    place: gtk::Box,
    events: Rc<dyn PageEvents>,
    asked: RefCell<String>,
    /// The content view it's in, and the window GTK draws there.
    attached: RefCell<Option<(Retained<NSView>, gtk::Root)>>,
    frames: RefCell<Vec<(String, Retained<WKFrameInfo>)>>,
    frame_at: RefCell<HashMap<String, Retained<WKFrameInfo>>>,
    blocker: RefCell<Option<Blocker>>,
    /// GTK's drawing over it (a toast, a dialog's sheet), in the content view's terms; and in the page's.
    holes: RefCell<(Vec<[f64; 5]>, Vec<NSRect>, Vec<Retained<NSView>>, Option<NSRect>)>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

impl Page {
    /// A page in place, on profile's store (opener: what WebKit made for a page another opened).
    pub fn new(
        place: &gtk::Box,
        profile: &str,
        opener: Option<Opener>,
        for_bots: bool,
        events: Rc<dyn PageEvents>,
    ) -> Rc<Self> {
        static READY: std::sync::Once = std::sync::Once::new();
        READY.call_once(|| {
            allow_http();
            route_events();
        });
        let mtm = mtm();
        let from_opener = opener.is_some();
        let config = match opener {
            Some(c) => c,
            None => {
                let config = unsafe { WKWebViewConfiguration::new(mtm) };
                if let Some(store) = data_store(profile) {
                    cross_site(&store, !blocks_tracking(profile));
                    unsafe { config.setWebsiteDataStore(&store) };
                }
                unsafe { config.setApplicationNameForUserAgent(Some(&ns(&user_agent()))) };
                let controller = unsafe { config.userContentController() };
                let world = emission_world();
                let seen = format!(
                    "if (window !== window.top) try {{ webkit.messageHandlers.emissionFrame.postMessage(JSON.stringify([(() => {{ {FRAME_PATH_JS} }})(), location.origin])); }} catch (e) {{}}"
                );
                unsafe {
                    let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                        WKUserScript::alloc(mtm),
                        &ns(&seen),
                        WKUserScriptInjectionTime::AtDocumentEnd,
                        false,
                        &world,
                    );
                    controller.addUserScript(&script);
                    controller.addScriptMessageHandler_contentWorld_name(
                        ProtocolObject::from_ref(&*delegate()),
                        &world,
                        &ns("emissionFrame"),
                    );
                    if for_bots {
                        let console = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                            WKUserScript::alloc(mtm),
                            &ns(CONSOLE_JS),
                            WKUserScriptInjectionTime::AtDocumentStart,
                            true,
                        );
                        controller.addUserScript(&console);
                    }
                }
                if for_bots {
                    // (a page out of sight runs as one in sight: a Bot's browser is never in front of anyone)
                    let prefs = unsafe { config.preferences() };
                    for sel in [
                        sel!(_setHiddenPageDOMTimerThrottlingEnabled:),
                        sel!(_setPageVisibilityBasedProcessSuppressionEnabled:),
                    ] {
                        if responds(&prefs, sel) {
                            let _: *mut AnyObject = unsafe {
                                msg_send![&prefs, performSelector: sel, withObject: std::ptr::null::<AnyObject>()]
                            };
                        }
                    }
                }
                config
            }
        };
        let view = unsafe {
            WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)),
                &config,
            )
        };
        unsafe {
            if for_bots && responds(&view, sel!(_setWindowOcclusionDetectionEnabled:)) {
                let _: () = msg_send![&view, _setWindowOcclusionDetectionEnabled: Bool::NO];
            }
            if let Ok(agent) = std::env::var("EMISSION_USER_AGENT") {
                view.setCustomUserAgent(Some(&ns(&agent)));
            }
            view.setAllowsBackForwardNavigationGestures(true);
            view.setAllowsMagnification(true);
            let d = delegate();
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*d)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*d)));
        }
        let _ = from_opener;
        let me = Rc::new(Self {
            view: RefCell::new(Some(view.clone())),
            failure: RefCell::new(None),
            place: place.clone(),
            events,
            asked: RefCell::new(String::new()),
            attached: RefCell::new(None),
            frames: RefCell::new(Vec::new()),
            frame_at: RefCell::new(HashMap::new()),
            blocker: RefCell::new(None),
            holes: RefCell::new((Vec::new(), Vec::new(), Vec::new(), None)),
            tick: RefCell::new(None),
        });
        VIEWS.with(|v| {
            v.borrow_mut()
                .insert(Retained::as_ptr(&view) as usize, Rc::downgrade(&me))
        });
        // (its frame kept on its place's every frame GTK draws while it's shown; hidden while it isn't)
        let weak = Rc::downgrade(&me);
        let id = place.add_tick_callback(move |_, _| match weak.upgrade() {
            Some(me) if me.alive() => {
                me.follow();
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
        *me.tick.borrow_mut() = Some(id);
        let weak = Rc::downgrade(&me);
        place.connect_unmap(move |_| {
            if let Some(me) = weak.upgrade() {
                me.follow();
            }
        });
        let weak = Rc::downgrade(&me);
        place.connect_map(move |_| {
            if let Some(me) = weak.upgrade() {
                me.follow();
            }
        });
        me
    }

    pub fn view(&self) -> Option<Retained<WKWebView>> {
        self.view.borrow().clone()
    }

    pub fn stop(&self) {
        if let Some(v) = self.view() {
            unsafe { v.stopLoading() };
        }
    }

    /// The keys the page's (its window's first responder).
    pub fn focus(&self) {
        if let (Some(v), Some(w)) = (self.view(), self.window()) {
            w.makeFirstResponder(Some(&v));
        }
    }

    pub fn progress(&self) -> f64 {
        self.view().map_or(0.0, |v| unsafe { v.estimatedProgress() })
    }

    fn window(&self) -> Option<Retained<NSWindow>> {
        self.view().and_then(|v| v.window())
    }

    /// Its tab's closed: out of its window, forgotten; WebKit ends its web process once no other page shares it.
    pub fn close(&self) {
        let Some(view) = self.view.borrow_mut().take() else {
            return;
        };
        if let Some(id) = self.tick.borrow_mut().take() {
            id.remove();
        }
        self.detach_from(&view);
        unsafe {
            view.stopLoading();
            view.setNavigationDelegate(None);
            view.setUIDelegate(None);
        }
        // (try_with: a page dropped as the process ends, its thread's map gone already)
        let _ = VIEWS.try_with(|v| v.borrow_mut().remove(&(Retained::as_ptr(&view) as usize)));
        self.frames.borrow_mut().clear();
        self.frame_at.borrow_mut().clear();
    }

    fn detach_from(&self, view: &WKWebView) {
        if self.attached.borrow_mut().take().is_none() {
            return;
        }
        if let Some(w) = view.window()
            && w.firstResponder().is_some_and(|r| std::ptr::eq(&*r, view.as_ref() as &AnyObject as *const _ as *const _))
        {
            w.makeFirstResponder(w.contentView().as_deref().map(|v| v.as_ref()));
        }
        self.block(false, None);
        self.cut_holes(&[]);
        unsafe { view.removeFromSuperview() };
    }

    /// Its frame kept over its place (the window resized, a bar's height changed), what GTK draws over it cut out,
    /// hidden while its place isn't shown.
    fn follow(&self) {
        let Some(view) = self.view() else { return };
        let root = self.place.root();
        let Some(root) = root.filter(|_| self.place.is_mapped()) else {
            if self.attached.borrow().is_some() {
                view.setHidden(true);
                self.block(false, None);
                self.cut_holes(&[]);
            }
            return;
        };
        let moved = self
            .attached
            .borrow()
            .as_ref()
            .is_some_and(|(_, r)| r != &root);
        if moved {
            self.detach_from(&view);
        }
        if self.attached.borrow().is_none() {
            let Some(content) = native_window(&root).and_then(|w| w.contentView()) else {
                return;
            };
            unsafe { content.addSubview(&view) };
            *self.attached.borrow_mut() = Some((content, root.clone()));
        }
        let Some(content) = self.attached.borrow().as_ref().map(|(c, _)| c.clone()) else {
            return;
        };
        if let Some(layer) = view.layer() {
            let z: f64 = unsafe { msg_send![&layer, zPosition] };
            if z != ON_TOP {
                let _: () = unsafe { msg_send![&layer, setZPosition: ON_TOP] };
            }
        }
        let Some(b) = self.place.compute_bounds(&root) else {
            return;
        };
        let (tx, ty) = root.surface_transform();
        let (x, y, w, h) = (
            f64::from(b.x()) + tx,
            f64::from(b.y()) + ty,
            f64::from(b.width()),
            f64::from(b.height()),
        );
        let cbox = content.bounds();
        let flipped = content.isFlipped();
        let to_content = |x: f64, y: f64, w: f64, h: f64| {
            NSRect::new(
                NSPoint::new(x, if flipped { y } else { cbox.size.height - y - h }),
                NSSize::new(w, h),
            )
        };
        let frame = to_content(x, y, w, h);
        let now = view.frame();
        if now != frame {
            view.setFrame(frame);
        }
        view.setHidden(false);
        let sheet = dialog_sheet(&root, (x - tx, y - ty, w, h));
        if sheet.is_some() && self.blocker.borrow().is_none() {
            // (the keys the dialog's, not the page's: one opened without a click too)
            if let Some(win) = view.window() {
                win.makeFirstResponder(win.contentView().as_deref().map(|v| v.as_ref()));
            }
        }
        self.block(sheet.is_some(), Some(frame));
        let holes: Vec<[f64; 5]> = over(&self.place, &root, (x - tx, y - ty, w, h))
            .into_iter()
            .chain(sheet)
            .map(|[hx, hy, hw, hh, r]| {
                let rect = to_content(hx + tx, hy + ty, hw, hh);
                [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height, r]
            })
            .collect();
        self.cut_holes(&holes);
    }

    /// Clicks, scrolls and keys kept from the page (on), by a view over it that takes them, or given it again.
    fn block(&self, on: bool, frame: Option<NSRect>) {
        let attached = self.attached.borrow();
        let mut blocker = self.blocker.borrow_mut();
        match (on, blocker.as_ref(), attached.as_ref(), self.view()) {
            (true, None, Some((content, _)), Some(view)) => {
                let v = NSView::initWithFrame(NSView::alloc(mtm()), frame.unwrap_or(view.frame()));
                unsafe {
                    let _: () = msg_send![content, addSubview: &*v, positioned: 1isize, relativeTo: &*view];
                }
                if let Some(layer) = v.layer() {
                    let _: () = unsafe { msg_send![&layer, setZPosition: ON_TOP + 1.0] };
                }
                *blocker = Some(Blocker { view: v });
            }
            (true, Some(b), _, _) => {
                if let Some(f) = frame {
                    b.view.setFrame(f);
                }
            }
            (false, Some(b), _, _) => {
                unsafe { b.view.removeFromSuperview() };
                *blocker = None;
            }
            _ => {}
        }
    }

    /// GTK's drawing over the page (holes: x, y, w, h, corner radius in the content view) shown through it: cut out
    /// of its layer (a mask), with a view over each that takes their clicks and gives them to GTK's, under it.
    fn cut_holes(&self, holes: &[[f64; 5]]) {
        let Some(view) = self.view() else { return };
        let frame = view.frame();
        let mut kept = self.holes.borrow_mut();
        if kept.0 == holes && kept.3 == Some(frame) {
            return;
        }
        for v in kept.2.drain(..) {
            unsafe { v.removeFromSuperview() };
        }
        kept.0 = holes.to_vec();
        kept.1.clear();
        kept.3 = Some(frame);
        unsafe {
            let ca = AnyClass::get(c"CATransaction").expect("QuartzCore");
            let _: () = msg_send![ca, begin];
            let _: () = msg_send![ca, setDisableActions: Bool::YES];
            let layer = view.layer();
            let attached = self.attached.borrow();
            match (holes.is_empty(), attached.as_ref(), layer) {
                (false, Some((content, _)), Some(layer)) => {
                    let path = CGPathCreateMutable();
                    CGPathAddRect(path, std::ptr::null(), view.bounds());
                    for [x, y, w, h, r] in holes {
                        let rect = NSRect::new(NSPoint::new(*x, *y), NSSize::new(*w, *h));
                        let v = NSView::initWithFrame(NSView::alloc(mtm()), rect);
                        let _: () = msg_send![content, addSubview: &*v, positioned: 1isize, relativeTo: &*view];
                        if let Some(l) = v.layer() {
                            let _: () = msg_send![&l, setZPosition: ON_TOP + 1.0];
                        }
                        kept.2.push(v);
                        let inside = view.convertRect_fromView(rect, Some(content));
                        kept.1.push(inside);
                        let r = r.min(inside.size.width / 2.0).min(inside.size.height / 2.0);
                        CGPathAddRoundedRect(path, std::ptr::null(), inside, r, r);
                    }
                    let shape: Retained<AnyObject> =
                        msg_send![AnyClass::get(c"CAShapeLayer").expect("QuartzCore"), new];
                    let bounds: NSRect = msg_send![&layer, bounds];
                    let _: () = msg_send![&shape, setFrame: bounds];
                    let _: () = msg_send![&shape, setFillRule: &*ns("even-odd")];
                    let _: () = msg_send![&shape, setPath: path];
                    let _: () = msg_send![&layer, setMask: &*shape];
                    CGPathRelease(path);
                }
                (_, _, Some(layer)) => {
                    let _: () = msg_send![&layer, setMask: std::ptr::null::<AnyObject>()];
                }
                _ => {}
            }
            let _: () = msg_send![ca, commit];
        }
    }

    pub fn failed(&self, url: &str, why: &str) {
        let Some(view) = self.view() else { return };
        let page = ns(&failure_page(url, why));
        let alt = sel!(_loadAlternateHTMLString:baseURL:forUnreachableURL:);
        match NSURL::URLWithString(&ns(url)) {
            Some(u) if responds(&view, alt) => {
                *self.failure.borrow_mut() = Some(url.to_string());
                let _: () = unsafe {
                    msg_send![&view, _loadAlternateHTMLString: &*page, baseURL: std::ptr::null::<NSURL>(), forUnreachableURL: &*u]
                };
            }
            _ => {
                *self.failure.borrow_mut() = Some(url.to_string());
                unsafe { view.loadHTMLString_baseURL(&page, None) };
            }
        }
    }

    // ---- frames

    fn frame_seen(&self, info: Retained<WKFrameInfo>, said: &str) {
        let key = frame_key(&info, said);
        let mut frames = self.frames.borrow_mut();
        frames.retain(|(k, _)| *k != key);
        frames.push((key, info));
        let n = frames.len();
        if n > FRAMES_KEPT {
            frames.drain(..n - FRAMES_KEPT);
        }
    }

    fn forget_frame(&self, info: &WKFrameInfo) {
        self.frames
            .borrow_mut()
            .retain(|(_, f)| !std::ptr::eq(&**f, info));
    }

    /// body run (as an async function's) in the page or a frame (a WKFrameInfo), in its own world or Emission's.
    fn run(
        &self,
        code: &str,
        page: bool,
        frame: Option<&WKFrameInfo>,
    ) -> Fut<Result<String, String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        let body = ns(&format!(
            "return JSON.stringify(await (async () => {{ {code}\n}})() ?? null);"
        ));
        let world = if page {
            unsafe { WKContentWorld::pageWorld(mtm()) }
        } else {
            emission_world()
        };
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let done = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let answer = if let Some(e) = unsafe { error.as_ref() } {
                let said = e
                    .userInfo()
                    .objectForKey(&ns("WKJavaScriptExceptionMessage"))
                    .and_then(|m| m.downcast::<NSString>().ok())
                    .map(|m| m.to_string());
                Err(said.unwrap_or_else(|| e.localizedDescription().to_string()))
            } else {
                Ok(unsafe { result.as_ref() }
                    .and_then(|r| r.downcast_ref::<NSString>())
                    .map_or_else(|| "null".to_string(), |s| s.to_string()))
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(answer);
            }
        });
        unsafe {
            view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &body,
                None,
                frame,
                &world,
                Some(&done),
            );
        }
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
    }

    /// As run_js, in the frame at path (window.frames' indexes from the top), whichever site's it is: the frames
    /// it's seen load asked where each is now (a frame's index changes as others come and go), the newest there
    /// running body.
    async fn in_frame(self: Rc<Self>, path: Vec<u32>, code: String, page: bool) -> Result<String, String> {
        if path.is_empty() {
            return self.run(&code, page, None).await;
        }
        let want = serde_json::to_string(&path).unwrap_or_default();
        let last = self.frame_at.borrow().get(&want).cloned();
        if let Some(last) = last
            && self.frames.borrow().iter().any(|(_, f)| std::ptr::eq(&**f, &*last))
        {
            // (the frame found there last, asked where it is first, in Emission's own world: a page's can fake its
            // parents)
            let guard = format!(
                "if (JSON.stringify((() => {{ {FRAME_PATH_JS} }})()) !== {}) return {};\n",
                serde_json::to_string(&want).unwrap_or_default(),
                serde_json::to_string(FRAME_ELSEWHERE).unwrap_or_default()
            );
            let here = if page {
                self.run(FRAME_PATH_JS, false, Some(&last))
                    .await
                    .is_ok_and(|t| t.replace(' ', "") == want)
            } else {
                true
            };
            if here {
                let got = if page {
                    self.run(&code, true, Some(&last)).await
                } else {
                    self.run(&format!("{guard}{code}"), false, Some(&last)).await
                };
                let elsewhere = got.as_ref().is_ok_and(|t| {
                    serde_json::from_str::<String>(t).is_ok_and(|s| s == FRAME_ELSEWHERE)
                });
                if !elsewhere {
                    return got;
                }
            }
            self.frame_at.borrow_mut().remove(&want);
        }
        let infos: Vec<Retained<WKFrameInfo>> =
            self.frames.borrow().iter().map(|(_, f)| f.clone()).collect();
        if infos.is_empty() {
            return Err("that frame hasn't been seen loading: reload the page (navigate: reload)".into());
        }
        let mut found = None;
        for info in &infos {
            match self.run(FRAME_PATH_JS, false, Some(info)).await {
                Err(_) => self.forget_frame(info),
                Ok(t) if serde_json::from_str::<Vec<u32>>(&t).is_ok_and(|p| p == path) => {
                    found = Some(info.clone()); // (the newest there)
                }
                Ok(_) => {}
            }
        }
        let info = found.ok_or("that frame isn't there now: read_page, and try again")?;
        self.frame_at.borrow_mut().insert(want, info.clone());
        self.run(&code, page, Some(&info)).await
    }

    // ---- real input

    fn uptime() -> f64 {
        unsafe {
            let info: Retained<AnyObject> =
                msg_send![AnyClass::get(c"NSProcessInfo").unwrap(), processInfo];
            msg_send![&info, systemUptime]
        }
    }

    /// (x, y) on the page (CSS pixels from its top left) in its window's terms.
    fn in_window(&self, view: &WKWebView, x: f64, y: f64) -> NSPoint {
        let p = NSPoint::new(x, if view.isFlipped() { y } else { view.bounds().size.height - y });
        view.convertPoint_toView(p, None)
    }

    fn mouse(&self, kind: NSEventType, x: f64, y: f64, count: isize, flags: usize) -> Option<Retained<NSEvent>> {
        let view = self.view()?;
        let number = view.window().map_or(0, |w| w.windowNumber());
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            self.in_window(&view, x, y),
            NSEventModifierFlags(flags),
            Self::uptime(),
            number,
            None,
            0,
            count,
            if matches!(kind, NSEventType::MouseMoved | NSEventType::LeftMouseDragged) { 0.0 } else { 1.0 },
        )
    }

    fn send(&self, sel: Sel, event: Option<Retained<NSEvent>>) {
        if let (Some(view), Some(event)) = (self.view(), event) {
            let _: *mut AnyObject = unsafe { msg_send![&view, performSelector: sel, withObject: &*event] };
        }
    }

    /// keys sent with the page its window's first responder (given back to whatever had them after).
    fn keys_here<T>(&self, f: impl FnOnce() -> T) -> T {
        let (Some(view), Some(win)) = (self.view(), self.window()) else {
            return f();
        };
        let before = win.firstResponder();
        let mine = before.as_ref().is_some_and(|r| {
            std::ptr::eq(Retained::as_ptr(r) as *const c_void, Retained::as_ptr(&view) as *const c_void)
        });
        if mine {
            return f();
        }
        win.makeFirstResponder(Some(&view));
        let got = f();
        if let Some(b) = before {
            win.makeFirstResponder(Some(&b));
        }
        got
    }

    fn key_event(&self, kind: NSEventType, chars: &str, plain: &str, code: u16, flags: usize) -> Option<Retained<NSEvent>> {
        let view = self.view()?;
        let number = view.window().map_or(0, |w| w.windowNumber());
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags(flags),
            Self::uptime(),
            number,
            None,
            &ns(chars),
            &ns(plain),
            false,
            code,
        )
    }

    fn real_key(&self, name: &str, mods: &[String]) -> Result<(), String> {
        let view = self.view().ok_or("its tab's closed")?;
        let (code, chars) = match mac_key(name) {
            Some(k) => k,
            None if name.chars().count() == 1 => {
                let c = name.chars().next().unwrap_or(' ');
                (char_code(c.to_ascii_lowercase()), name.to_string())
            }
            None => return Err(format!("no key {name}")),
        };
        let flags = mod_flags(mods);
        let shown = if mods.iter().any(|m| m == "shift") && chars.chars().count() == 1 {
            chars.to_uppercase()
        } else {
            chars.clone()
        };
        let mut sorted: Vec<&str> = mods.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        let command = mac_command(name, &sorted);
        let keyed = self.keyed();
        if mods.iter().any(|m| m == "cmd") {
            if keyed {
                let took: Bool = match self.key_event(NSEventType::KeyDown, &shown, &chars, code, flags) {
                    Some(e) => unsafe { msg_send![&view, performKeyEquivalent: &*e] },
                    None => Bool::NO,
                };
                if took.as_bool() {
                    return Ok(());
                }
            }
            if let Some(c) = command {
                let _: () = unsafe { msg_send![&view, doCommandBySelector: c] };
            }
            return Ok(());
        }
        self.send(sel!(keyDown:), self.key_event(NSEventType::KeyDown, &shown, &chars, code, flags));
        self.send(sel!(keyUp:), self.key_event(NSEventType::KeyUp, &shown, &chars, code, flags));
        if let Some(c) = command
            && !keyed
        {
            let _: () = unsafe { msg_send![&view, doCommandBySelector: c] };
        }
        Ok(())
    }
}

impl Drop for Page {
    /// (closed with its tab as a rule: never left over its window, nor told about, once it's gone)
    fn drop(&mut self) {
        self.close();
    }
}

impl Web for Page {
    fn run_js(&self, code: String, page: bool) -> Fut<Result<String, String>> {
        self.run(&code, page, None)
    }

    fn run_js_in_frame(&self, path: Vec<u32>, code: String, page: bool) -> Option<Fut<Result<String, String>>> {
        let me = self.view().and_then(|v| page_of(&v))?;
        Some(Box::pin(me.in_frame(path, code, page)))
    }

    fn alive(&self) -> bool {
        self.view.borrow().is_some()
    }

    fn state(&self) -> PageState {
        let Some(v) = self.view() else {
            return PageState::default();
        };
        unsafe {
            PageState {
                url: v
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                title: v.title().map(|s| s.to_string()).unwrap_or_default(),
                loading: v.isLoading(),
                can_back: v.canGoBack(),
                can_forward: v.canGoForward(),
            }
        }
    }

    fn load(&self, url: &str) {
        let Some(v) = self.view() else { return };
        *self.failure.borrow_mut() = None;
        *self.asked.borrow_mut() = url.to_string();
        match NSURL::URLWithString(&ns(url)) {
            Some(u) => unsafe {
                v.loadRequest(&NSURLRequest::requestWithURL(&u));
            },
            None => self.failed(url, "That isn't an address a browser can open."),
        }
    }

    fn back(&self) {
        if let Some(v) = self.view() {
            unsafe { v.goBack() };
        }
    }

    fn forward(&self) {
        if let Some(v) = self.view() {
            unsafe { v.goForward() };
        }
    }

    fn reload(&self) {
        if let Some(v) = self.view() {
            unsafe { v.reload() };
        }
    }

    fn snapshot(&self) -> Fut<Result<Picture, String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let got = match unsafe { image.as_ref() } {
                None => Err(unsafe { error.as_ref() }
                    .map_or_else(|| "no picture".to_string(), |e| e.localizedDescription().to_string())),
                Some(image) => picture_of(image).ok_or_else(|| "the picture couldn't be read".to_string()),
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(got);
            }
        });
        unsafe {
            let conf = WKSnapshotConfiguration::new(mtm());
            view.takeSnapshotWithConfiguration_completionHandler(Some(&conf), &done);
        }
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
    }

    fn pdf(&self, path: PathBuf) -> Fut<Result<(), String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let done = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
            let got = match unsafe { data.as_ref() } {
                None => Err(unsafe { error.as_ref() }
                    .map_or_else(|| "no PDF".to_string(), |e| e.localizedDescription().to_string())),
                Some(d) => std::fs::write(&path, d.to_vec()).map_err(|e| e.to_string()),
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(got);
            }
        });
        unsafe { view.createPDFWithConfiguration_completionHandler(None, &done) };
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err("the page went before its PDF was written".into()))
        })
    }

    fn move_to(&self, x: f64, y: f64) {
        self.send(sel!(mouseMoved:), self.mouse(NSEventType::MouseMoved, x, y, 0, 0));
    }

    fn click(&self, x: f64, y: f64, button: &str, count: u32, mods: &[String], press_ms: Option<u64>) {
        let flags = mod_flags(mods);
        let (down, up, dsel, usel) = match button {
            "middle" => (NSEventType::OtherMouseDown, NSEventType::OtherMouseUp, sel!(otherMouseDown:), sel!(otherMouseUp:)),
            "right" => (NSEventType::RightMouseDown, NSEventType::RightMouseUp, sel!(rightMouseDown:), sel!(rightMouseUp:)),
            _ => (NSEventType::LeftMouseDown, NSEventType::LeftMouseUp, sel!(mouseDown:), sel!(mouseUp:)),
        };
        self.move_to(x, y);
        match press_ms {
            Some(ms) => {
                self.send(dsel, self.mouse(down, x, y, 1, flags));
                std::thread::sleep(std::time::Duration::from_millis(ms.min(5000)));
                self.send(usel, self.mouse(up, x, y, 1, flags));
            }
            None => {
                for n in 1..=count.max(1) as isize {
                    self.send(dsel, self.mouse(down, x, y, n, flags));
                    self.send(usel, self.mouse(up, x, y, n, flags));
                }
            }
        }
    }

    fn drag(&self, path: &[(f64, f64)]) {
        let Some(&(x, y)) = path.first() else { return };
        self.move_to(x, y);
        self.send(sel!(mouseDown:), self.mouse(NSEventType::LeftMouseDown, x, y, 1, 0));
        let mut last = (x, y);
        for &(x, y) in &path[1..] {
            self.send(sel!(mouseDragged:), self.mouse(NSEventType::LeftMouseDragged, x, y, 1, 0));
            last = (x, y);
        }
        self.send(sel!(mouseUp:), self.mouse(NSEventType::LeftMouseUp, last.0, last.1, 1, 0));
    }

    fn key(&self, name: &str, mods: &[String]) -> Result<(), String> {
        self.keys_here(|| self.real_key(name, mods))
    }

    fn type_char(&self, ch: char) -> bool {
        if ch == '\n' {
            return self.key("Enter", &[]).is_ok();
        }
        let base = unshifted(ch).unwrap_or(ch.to_ascii_lowercase());
        let code = if ch == ' ' { 49 } else { char_code(base) };
        let flags = if ch.is_uppercase() || unshifted(ch).is_some() { SHIFT } else { 0 };
        let text = ch.to_string();
        let plain = base.to_string();
        self.keys_here(|| {
            self.send(sel!(keyDown:), self.key_event(NSEventType::KeyDown, &text, &plain, code, flags));
            self.send(sel!(keyUp:), self.key_event(NSEventType::KeyUp, &text, &plain, code, flags));
        });
        true
    }

    fn wheel(&self, x: f64, y: f64, dx: i64, dy: i64) -> Result<(), String> {
        let view = self.view().ok_or("its tab's closed")?;
        let win = view.window().ok_or("its page isn't in a window")?;
        let here = self.in_window(&view, x, y);
        let screen = win.convertPointToScreen(here);
        let top = unsafe {
            let screens: Retained<NSArray<AnyObject>> = msg_send![AnyClass::get(c"NSScreen").unwrap(), screens];
            match screens.firstObject() {
                Some(s) => {
                    let f: NSRect = msg_send![&s, frame];
                    f.size.height
                }
                None => 0.0,
            }
        };
        self.move_to(x, y);
        let steps = ((dx.abs().max(dy.abs()) as f64 / 100.0).round() as i64).clamp(1, 12);
        let (sx, sy) = ((dx as f64 / steps as f64).round() as i32, (dy as f64 / steps as f64).round() as i32);
        let number = win.windowNumber();
        for i in 0..steps {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let mut made = None;
            for (wx, wy) in [(screen.x, top - screen.y), (here.x, top - here.y)] {
                unsafe {
                    let ev = CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 2, -sy, -sx, 0);
                    if ev.is_null() {
                        continue;
                    }
                    CGEventSetLocation(ev, NSPoint::new(wx, wy));
                    for field in [91u32, 92] {
                        CGEventSetIntegerValueField(ev, field, number as i64);
                    }
                    let e: Option<Retained<NSEvent>> =
                        msg_send![AnyClass::get(c"NSEvent").unwrap(), eventWithCGEvent: ev];
                    CFRelease(ev);
                    let ours = e.as_ref().and_then(|e| e.window(mtm())).is_some_and(|w| w == win);
                    made = e;
                    if ours {
                        break;
                    }
                }
            }
            self.send(sel!(scrollWheel:), made);
        }
        Ok(())
    }

    fn keyed(&self) -> bool {
        self.window().is_some_and(|w| w.isKeyWindow())
    }
}

/// image's pixels, RGBA: drawn straight from its CGImage into a bitmap that size (no image file made between).
fn picture_of(image: &NSImage) -> Option<Picture> {
    let cg: *mut c_void = unsafe {
        msg_send![image, CGImageForProposedRect: std::ptr::null_mut::<NSRect>(), context: std::ptr::null::<AnyObject>(), hints: std::ptr::null::<AnyObject>()]
    };
    if cg.is_null() {
        return None;
    }
    let (w, h) = unsafe { (CGImageGetWidth(cg), CGImageGetHeight(cg)) };
    if w == 0 || h == 0 {
        return None;
    }
    let mut rgba = vec![255u8; w * h * 4];
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        // (kCGImageAlphaPremultipliedLast, drawn over opaque white: a see-through page comes out as over a blank
        // page, every pixel opaque, its colours as they are)
        let ctx = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), w, h, 8, w * 4, space, 1);
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            return None;
        }
        CGContextDrawImage(ctx, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w as f64, h as f64)), cg);
        CGContextRelease(ctx);
    }
    Some(Picture {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

fn mod_flags(mods: &[String]) -> usize {
    mods.iter()
        .map(|m| match m.as_str() {
            "shift" => SHIFT,
            "ctrl" => CTRL,
            "alt" => ALT,
            "cmd" | "meta" => CMD,
            _ => 0,
        })
        .fold(0, |a, b| a | b)
}

/// A named key's code and what it types.
fn mac_key(name: &str) -> Option<(u16, String)> {
    let (code, chars) = match name {
        "Enter" | "Return" => (36, "\r"),
        "Tab" => (48, "\t"),
        "Space" => (49, " "),
        "Backspace" => (51, "\u{7f}"),
        "Escape" => (53, "\u{1b}"),
        "Delete" => (117, "\u{f728}"),
        "Left" | "ArrowLeft" => (123, "\u{f702}"),
        "Right" | "ArrowRight" => (124, "\u{f703}"),
        "Down" | "ArrowDown" => (125, "\u{f701}"),
        "Up" | "ArrowUp" => (126, "\u{f700}"),
        "Home" => (115, "\u{f729}"),
        "End" => (119, "\u{f72b}"),
        "PageUp" => (116, "\u{f72c}"),
        "PageDown" => (121, "\u{f72d}"),
        _ => return None,
    };
    Some((code, chars.to_string()))
}

/// A US keyboard's key code for a character.
fn char_code(c: char) -> u16 {
    const KEYS: &str = "asdfhgzxcv bqweryt123465=97-80]ou[ip lj'k;\\,/nm.";
    if c == '`' {
        return 50;
    }
    KEYS.chars()
        .position(|k| k == c && k != ' ')
        .map_or(0, |i| i as u16)
}

/// The key a shifted character's typed with, on a US keyboard.
fn unshifted(c: char) -> Option<char> {
    const SHIFTED: &str = "!@#$%^&*()_+{}|:\"<>?~";
    const BASE: &str = "1234567890-=[]\\;',./`";
    SHIFTED.chars().position(|s| s == c).and_then(|i| BASE.chars().nth(i))
}

/// The editing a key runs in a window that isn't key (only Return's comes with its events there).
fn mac_command(name: &str, mods: &[&str]) -> Option<Sel> {
    Some(match (name, mods) {
        ("Enter", []) => sel!(insertNewline:),
        ("a", ["cmd"]) => sel!(selectAll:),
        ("c", ["cmd"]) => sel!(copy:),
        ("x", ["cmd"]) => sel!(cut:),
        ("v", ["cmd"]) => sel!(paste:),
        ("z", ["cmd"]) => sel!(undo:),
        ("z", ["cmd", "shift"]) => sel!(redo:),
        ("Left", ["cmd"]) => sel!(moveToBeginningOfLine:),
        ("Right", ["cmd"]) => sel!(moveToEndOfLine:),
        ("Up", ["cmd"]) => sel!(moveToBeginningOfDocument:),
        ("Down", ["cmd"]) => sel!(moveToEndOfDocument:),
        _ => return None,
    })
}

fn emission_world() -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&ns("emission"), mtm()) }
}

/// The Adw dialog open in root, where it overlaps page (x, y, w, h in root): its sheet's x, y, w, h and corners, cut
/// out of the page so the dialog's seen through it, the page blocked while it's open.
fn dialog_sheet(root: &gtk::Root, page: (f64, f64, f64, f64)) -> Option<[f64; 5]> {
    use libadwaita as adw;
    use adw::prelude::*;
    let dialog = root
        .downcast_ref::<adw::ApplicationWindow>()
        .and_then(|w| w.visible_dialog())
        .or_else(|| root.downcast_ref::<adw::Window>().and_then(|w| w.visible_dialog()))?;
    if !dialog.is_mapped() {
        return None;
    }
    let mut todo: std::collections::VecDeque<gtk::Widget> = [dialog.clone().upcast()].into();
    let mut sheet = None;
    while let Some(w) = todo.pop_front() {
        if w.css_name() == "sheet" {
            sheet = Some(w);
            break;
        }
        let mut c = w.first_child();
        while let Some(ch) = c {
            c = ch.next_sibling();
            todo.push_back(ch);
        }
    }
    let target: gtk::Widget = sheet.unwrap_or_else(|| dialog.upcast());
    let b = target.compute_bounds(root)?;
    let (x, y, w, h) = (f64::from(b.x()), f64::from(b.y()), f64::from(b.width()), f64::from(b.height()));
    let (px, py, pw, ph) = page;
    if (x + w).min(px + pw) <= x.max(px) || (y + h).min(py + ph) <= y.max(py) {
        return None;
    }
    Some([x, y, w, h, DIALOG_RADIUS])
}

/// What GTK draws over the page whose place is at page in root: a later child of anything its place is in (a toast
/// overlay's toasts, an overlay's overlays) that's shown, takes clicks and overlaps it. A toast's a pill.
fn over(place: &gtk::Box, root: &gtk::Root, page: (f64, f64, f64, f64)) -> Vec<[f64; 5]> {
    let (px, py, pw, ph) = page;
    let mut out = Vec::new();
    let mut child: gtk::Widget = place.clone().upcast();
    while let Some(parent) = child.parent() {
        let mut above = child.next_sibling();
        while let Some(a) = above {
            // (a dialog's its sheet's: dialog_sheet)
            if a.is_mapped() && a.can_target() && a.opacity() > 0.0 && !a.is::<libadwaita::Dialog>()
                && let Some(b) = a.compute_bounds(root)
            {
                let (x, y, w, h) = (f64::from(b.x()), f64::from(b.y()), f64::from(b.width()), f64::from(b.height()));
                if (x + w).min(px + pw) > x.max(px) && (y + h).min(py + ph) > y.max(py) {
                    out.push([x, y, w, h, if a.css_name() == "toast" { h / 2.0 } else { 0.0 }]);
                }
            }
            above = a.next_sibling();
        }
        if parent.is::<gtk::Root>() {
            break;
        }
        child = parent;
    }
    out
}

// ---- the profile's store

pub fn cookies(profile: &str) -> Fut<Result<Vec<Cookie>, String>> {
    let Some(store) = data_store(profile) else {
        return Box::pin(async { Err("no store for this profile".to_string()) });
    };
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |all: NonNull<NSArray<NSHTTPCookie>>| {
        let all = unsafe { all.as_ref() };
        let got: Vec<Cookie> = all
            .iter()
            .map(|c| unsafe {
                Cookie {
                    name: c.name().to_string(),
                    value: c.value().to_string(),
                    domain: c.domain().to_string(),
                    path: c.path().to_string(),
                    expires: c.expiresDate().map(|d| d.timeIntervalSince1970() as i64),
                    secure: c.isSecure(),
                    http_only: c.isHTTPOnly(),
                    same_site: c.sameSitePolicy().map(|s| s.to_string()),
                }
            })
            .collect();
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(Ok(got));
        }
    });
    unsafe { store.httpCookieStore().getAllCookies(&done) };
    Box::pin(async move { rx.await.unwrap_or_else(|_| Err("no answer".into())) })
}

/// cookies put in profile's store, one after another: how many.
pub fn add_cookies(profile: &str, cookies: Vec<Cookie>) -> Fut<Result<usize, String>> {
    let Some(store) = data_store(profile) else {
        return Box::pin(async { Err("no store for this profile".to_string()) });
    };
    let jar = unsafe { store.httpCookieStore() };
    Box::pin(async move {
        let mut n = 0;
        let asked = cookies.len();
        for c in cookies {
            let mut keys: Vec<Retained<NSString>> = Vec::new();
            let mut values: Vec<Retained<AnyObject>> = Vec::new();
            let mut put = |k: &str, v: Retained<AnyObject>| {
                keys.push(ns(k));
                values.push(v);
            };
            let text = |t: &str| -> Retained<AnyObject> { ns(t).into() };
            put("Name", text(&c.name));
            put("Value", text(&c.value));
            put("Domain", text(&c.domain));
            put("Path", text(if c.path.is_empty() { "/" } else { &c.path }));
            if let Some(e) = c.expires {
                let date: Retained<AnyObject> = unsafe {
                    msg_send![AnyClass::get(c"NSDate").unwrap(), dateWithTimeIntervalSince1970: e as f64]
                };
                put("Expires", date);
            }
            if c.secure {
                put("Secure", text("TRUE"));
            }
            if c.http_only {
                put("HttpOnly", text("TRUE"));
            }
            if let Some(same) = c.same_site.as_deref().map(str::to_lowercase).filter(|s| s == "lax" || s == "strict") {
                put("SameSite", text(&same));
            }
            let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
            let value_refs: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
            let props = NSDictionary::<NSString, AnyObject>::from_slices(&key_refs, &value_refs);
            let made: Option<Retained<NSHTTPCookie>> =
                unsafe { msg_send![AnyClass::get(c"NSHTTPCookie").unwrap(), cookieWithProperties: &*props] };
            let Some(made) = made else { continue };
            let (tx, rx) = oneshot::channel::<()>();
            let tx = RefCell::new(Some(tx));
            let done = RcBlock::new(move || {
                if let Some(tx) = tx.borrow_mut().take() {
                    let _ = tx.send(());
                }
            });
            unsafe { jar.setCookie_completionHandler(&made, Some(&done)) };
            let timeout = glib::timeout_future(std::time::Duration::from_secs(10));
            match futures_util::future::select(rx, timeout).await {
                futures_util::future::Either::Left((Ok(()), _)) => n += 1,
                _ => return Err("the browser's cookie store didn't answer".into()),
            }
        }
        if n == 0 && asked > 0 {
            return Err("none of those cookies could be made".into());
        }
        Ok(n)
    })
}

/// profile's store deleted (its cookies, logins and sites' data): done(None), or why not. WebKit refuses while a page
/// it's just let go of still holds the store: asked again, half a second apart, for a few seconds before it's said.
pub fn forget_profile_data(profile: &str, done: impl FnOnce(Option<String>) + 'static) {
    let Some(uuid) = NSUUID::from_string(&ns(profile)) else {
        return done(None);
    };
    remove_store(uuid, 0, Box::new(done));
}

/// How many times WebKit's asked to delete a store before its refusal's said.
const REMOVE_TRIES: u32 = 10;

fn remove_store(uuid: Retained<NSUUID>, tried: u32, done: Box<dyn FnOnce(Option<String>)>) {
    let done = RefCell::new(Some(done));
    let again = uuid.clone();
    let finished = RcBlock::new(move |error: *mut NSError| {
        let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
        let Some(d) = done.borrow_mut().take() else { return };
        match why {
            Some(_) if tried + 1 < REMOVE_TRIES => {
                let uuid = again.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || remove_store(uuid, tried + 1, d));
            }
            why => d(why),
        }
    });
    unsafe { WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&uuid, &finished, mtm()) };
}

// ---- what WebKit tells

fn delegate() -> Retained<EmissionDelegate> {
    DELEGATE.with(|d| {
        d.borrow_mut()
            .get_or_insert_with(|| {
                let me = mtm().alloc::<EmissionDelegate>().set_ivars(());
                unsafe { msg_send![super(me), init] }
            })
            .clone()
    })
}

fn said(error: &NSError) -> (String, isize) {
    (error.domain().to_string(), error.code())
}

fn load_failed(view: &WKWebView, error: &NSError) {
    let Some(page) = page_of(view) else { return };
    let (domain, code) = said(error);
    if (domain == "NSURLErrorDomain" && code == -999) || (domain == "WebKitErrorDomain" && matches!(code, 102 | 204)) {
        return; // (a load stopped, or handed to a download or a plug-in: no failure)
    }
    let url = error
        .userInfo()
        .objectForKey(&ns("NSErrorFailingURLStringKey"))
        .and_then(|u| u.downcast::<NSString>().ok())
        .map(|u| u.to_string())
        .unwrap_or_else(|| page.asked.borrow().clone());
    page.failed(&url, &error.localizedDescription().to_string());
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EmissionPageDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct EmissionDelegate;

    unsafe impl NSObjectProtocol for EmissionDelegate {}

    unsafe impl WKNavigationDelegate for EmissionDelegate {
        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_early(&self, view: &WKWebView, _nav: Option<&WKNavigation>, error: &NSError) {
            load_failed(view, error);
        }

        // (another document in its place (committed: not a fragment's or pushState's move, not a download or a 204, and
        // a sign-in for it answered before it got here): what the page left waiting let go of)
        #[unsafe(method(webView:didCommitNavigation:))]
        fn committed(&self, view: &WKWebView, _nav: Option<&WKNavigation>) {
            if let Some(page) = page_of(view) {
                let events = Rc::clone(&page.events);
                events.moved_on(&page);
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed_late(&self, view: &WKWebView, _nav: Option<&WKNavigation>, error: &NSError) {
            load_failed(view, error);
        }

        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            if let Some(page) = page_of(_view)
                && let Some(url) = unsafe { action.request().URL().and_then(|u| u.absoluteString()) }
                && !page.events.allow_navigation(&url.to_string())
            {
                decide.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            let download = unsafe { action.shouldPerformDownload() };
            decide.call((if download {
                WKNavigationActionPolicy::Download
            } else {
                WKNavigationActionPolicy::Allow
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decide: &Block<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let mut show = unsafe { response.canShowMIMEType() };
            if show {
                let r: Retained<NSURLResponse> = unsafe { response.response() };
                if responds(&r, sel!(valueForHTTPHeaderField:)) {
                    let how: Option<Retained<NSString>> =
                        unsafe { msg_send![&r, valueForHTTPHeaderField: &*ns("Content-Disposition")] };
                    show = !how.is_some_and(|h| h.to_string().trim().to_lowercase().starts_with("attachment"));
                }
            }
            decide.call((if show {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Download
            },));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_download(&self, _view: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_download(&self, _view: &WKWebView, _r: &WKNavigationResponse, download: &WKDownload) {
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn challenged(
            &self,
            view: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            done: &Block<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>,
        ) {
            // Some WebKit releases forward these selectors through a proxy.
            // objc2 debug sends require concrete methods, so defer to WebKit there.
            let object: &AnyObject = challenge;
            if cfg!(debug_assertions) && (!object.class().responds_to(sel!(protectionSpace))
                || !object.class().responds_to(sel!(previousFailureCount))) {
                done.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
                return;
            }
            let space = unsafe { challenge.protectionSpace() };
            let method = unsafe { space.authenticationMethod() }.to_string();
            let page = page_of(view);
            let asks = matches!(
                method.as_str(),
                "NSURLAuthenticationMethodHTTPBasic" | "NSURLAuthenticationMethodHTTPDigest" | "NSURLAuthenticationMethodDefault"
            );
            let Some(page) = page.filter(|_| asks) else {
                done.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
                return;
            };
            let held = done.copy();
            let asked = SignIn {
                host: unsafe { space.host() }.to_string(),
                realm: unsafe { space.realm() }.map(|r| r.to_string()).unwrap_or_default(),
                failed_before: unsafe { challenge.previousFailureCount() } > 0,
            };
            let events = Rc::clone(&page.events);
            events.sign_in(
                &page,
                asked,
                Box::new(move |got| match got {
                    Some((user, password)) => {
                        let cred = unsafe {
                            NSURLCredential::credentialWithUser_password_persistence(
                                &ns(&user),
                                &ns(&password),
                                NSURLCredentialPersistence::ForSession,
                            )
                        };
                        held.call((NSURLSessionAuthChallengeDisposition::UseCredential, Retained::as_ptr(&cred) as *mut _));
                    }
                    None => held.call((
                        NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge,
                        std::ptr::null_mut(),
                    )),
                }),
            );
        }
    }

    unsafe impl WKUIDelegate for EmissionDelegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create(
            &self,
            view: &WKWebView,
            config: &WKWebViewConfiguration,
            _action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            let page = page_of(view);
            let new = page.and_then(|p| {
                let events = Rc::clone(&p.events);
                events.opened(config.retain())
            });
            new.and_then(|n| n.view())
        }

        #[unsafe(method(webViewDidClose:))]
        fn did_close(&self, view: &WKWebView) {
            if let Some(page) = page_of(view) {
                glib::idle_add_local_once(move || {
                    let events = Rc::clone(&page.events);
                    events.closed(&page);
                });
            }
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(&self, view: &WKWebView, message: &NSString, _frame: &WKFrameInfo, done: &Block<dyn Fn()>) {
            let held = done.copy();
            dialog(view, DialogKind::Alert, message.to_string(), String::new(), Box::new(move |_| held.call(())));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(&self, view: &WKWebView, message: &NSString, _frame: &WKFrameInfo, done: &Block<dyn Fn(Bool)>) {
            let held = done.copy();
            dialog(
                view,
                DialogKind::Confirm,
                message.to_string(),
                String::new(),
                Box::new(move |a| held.call((Bool::new(matches!(a, DialogAnswer::Confirm(true))),))),
            );
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            view: &WKWebView,
            message: &NSString,
            default: Option<&NSString>,
            _frame: &WKFrameInfo,
            done: &Block<dyn Fn(*mut NSString)>,
        ) {
            let held = done.copy();
            dialog(
                view,
                DialogKind::Prompt,
                message.to_string(),
                default.map(|d| d.to_string()).unwrap_or_default(),
                Box::new(move |a| match a {
                    DialogAnswer::Prompt(Some(text)) => {
                        let text = ns(&text);
                        held.call((Retained::as_ptr(&text) as *mut NSString,));
                    }
                    _ => held.call((std::ptr::null_mut(),)),
                }),
            );
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(
            &self,
            view: &WKWebView,
            params: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            done: &Block<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            let held = done.copy();
            let Some(page) = page_of(view) else {
                done.call((std::ptr::null_mut(),));
                return;
            };
            let asked = Files {
                multiple: unsafe { params.allowsMultipleSelection() },
                folders: unsafe { params.allowsDirectories() },
            };
            let events = Rc::clone(&page.events);
            events.files(
                &page,
                asked,
                Box::new(move |paths| match paths.filter(|p| !p.is_empty()) {
                    Some(paths) => {
                        let urls: Vec<Retained<NSURL>> = paths
                            .iter()
                            .map(|p| NSURL::fileURLWithPath(&ns(&p.to_string_lossy())))
                            .collect();
                        let array = NSArray::from_retained_slice(&urls);
                        held.call((Retained::as_ptr(&array) as *mut _,));
                    }
                    None => held.call((std::ptr::null_mut(),)),
                }),
            );
        }
    }

    unsafe impl WKDownloadDelegate for EmissionDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn destination(
            &self,
            download: &WKDownload,
            _response: &NSURLResponse,
            name: &NSString,
            done: &Block<dyn Fn(*mut NSURL)>,
        ) {
            let path = download_path(&name.to_string());
            let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
            DOWNLOADS.with(|d| d.borrow_mut().insert(download as *const WKDownload as usize, path));
            done.call((Retained::as_ptr(&url) as *mut NSURL,));
        }

        #[unsafe(method(downloadDidFinish:))]
        fn finished(&self, download: &WKDownload) {
            download_done(download, None);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_failed(&self, download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            download_done(download, Some(error.localizedDescription().to_string()));
        }
    }

    unsafe impl WKScriptMessageHandler for EmissionDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let Some(view) = (unsafe { message.webView() }) else { return };
            let Some(page) = page_of(&view) else { return };
            let body = unsafe { message.body() };
            let said = body.downcast_ref::<NSString>().map(|s| s.to_string()).unwrap_or_default();
            page.frame_seen(unsafe { message.frameInfo() }, &said);
        }
    }
);

fn dialog(view: &WKWebView, kind: DialogKind, message: String, default: String, finish: Box<dyn FnOnce(DialogAnswer)>) {
    match page_of(view) {
        Some(page) => {
            let events = Rc::clone(&page.events);
            events.dialog(&page, kind, message, default, finish);
        }
        None => finish(match kind {
            DialogKind::Alert => DialogAnswer::Alert,
            DialogKind::Confirm => DialogAnswer::Confirm(false),
            DialogKind::Prompt => DialogAnswer::Prompt(None),
        }),
    }
}

fn download_done(download: &WKDownload, why: Option<String>) {
    let Some(path) = DOWNLOADS.with(|d| d.borrow_mut().remove(&(download as *const WKDownload as usize))) else {
        return;
    };
    let view = unsafe { download.webView() };
    if let Some(page) = view.and_then(|v| page_of(&v)) {
        page.events.saved(&path, why);
    } else if let Some(page) = pages().into_iter().next() {
        page.events.saved(&path, why);
    }
}

// ---- AppKit's events, taken before GTK's

/// Each event taken off AppKit's queue shown to take first: a wheel's turn or a trackpad's gesture over a page
/// given to its view (GTK keeps them for its own surface), phases and momentum and all; a key, to the page that has
/// the keys; a click outside every page gives the keys back to GTK's widgets. Once for the process.
fn route_events() {
    type Next = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u64, *mut AnyObject, *mut AnyObject, Bool) -> *mut AnyObject;
    static WAS: std::sync::OnceLock<Next> = std::sync::OnceLock::new();
    unsafe extern "C-unwind" fn next_event(
        app: *mut AnyObject,
        cmd: Sel,
        mask: u64,
        mut until: *mut AnyObject,
        mode: *mut AnyObject,
        dequeue: Bool,
    ) -> *mut AnyObject {
        let was = WAS.get().expect("set before it's swapped in");
        loop {
            let event = unsafe { was(app, cmd, mask, until, mode, dequeue) };
            if event.is_null() || !dequeue.as_bool() {
                return event;
            }
            let taken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| take(unsafe { &*(event as *const NSEvent) }))).unwrap_or(false);
            if !taken {
                return event;
            }
            until = std::ptr::null_mut(); // (taken: the next, if one's there now, else none, at once)
        }
    }
    let Some(class) = AnyClass::get(c"NSApplication") else { return };
    let Some(method) = class.instance_method(sel!(nextEventMatchingMask:untilDate:inMode:dequeue:)) else {
        return;
    };
    unsafe {
        let imp: Next = next_event;
        let old = method.set_implementation(std::mem::transmute::<Next, objc2::runtime::Imp>(imp));
        let _ = WAS.set(std::mem::transmute::<objc2::runtime::Imp, Next>(old));
    }
}

fn is_page_view(r: &AnyObject) -> Option<Rc<Page>> {
    pages().into_iter().find(|p| {
        p.view()
            .is_some_and(|v| std::ptr::eq(Retained::as_ptr(&v) as *const c_void, r as *const AnyObject as *const c_void))
    })
}

/// The page under a point in a window (its view shown there, not under GTK's drawing or a dialog).
fn page_at(win: &NSWindow, at: NSPoint) -> Option<Rc<Page>> {
    pages().into_iter().find(|p| {
        let Some(view) = p.view() else { return false };
        if view.window().is_none_or(|w| &*w != win) || view.isHidden() || p.blocker.borrow().is_some() {
            return false;
        }
        let pt = view.convertPoint_fromView(at, None);
        let b = view.bounds();
        let inside = pt.x >= b.origin.x && pt.y >= b.origin.y && pt.x <= b.origin.x + b.size.width && pt.y <= b.origin.y + b.size.height;
        inside
            && !p.holes.borrow().1.iter().any(|h| {
                pt.x >= h.origin.x && pt.y >= h.origin.y && pt.x <= h.origin.x + h.size.width && pt.y <= h.origin.y + h.size.height
            })
    })
}

fn take(event: &NSEvent) -> bool {
    let kind = event.r#type();
    match kind {
        NSEventType::KeyDown | NSEventType::KeyUp | NSEventType::FlagsChanged => take_key(event, kind),
        NSEventType::LeftMouseDown => {
            // Native WebKit clicks bypass GTK event controllers. Notify only the
            // containing frame, without consuming the click or stealing focus.
            if let Some(win) = event.window(mtm())
                && let Some(page) = page_at(&win, event.locationInWindow())
            {
                let _ = gtk::prelude::WidgetExt::activate_action(&page.place, "pane.select", None);
                return false;
            }
            // (a click outside every page: the keys GTK's again)
            if let Some(win) = event.window(mtm())
                && page_at(&win, event.locationInWindow()).is_none()
                && let Some(r) = win.firstResponder()
                && is_page_view(&r).is_some()
            {
                win.makeFirstResponder(win.contentView().as_deref().map(|v| v.as_ref()));
            }
            false
        }
        NSEventType::ScrollWheel | NSEventType::Magnify | NSEventType::Swipe | NSEventType::Rotate | NSEventType::SmartMagnify => {
            let sel = match kind {
                NSEventType::ScrollWheel => sel!(scrollWheel:),
                NSEventType::Magnify => sel!(magnifyWithEvent:),
                NSEventType::Swipe => sel!(swipeWithEvent:),
                NSEventType::Rotate => sel!(rotateWithEvent:),
                _ => sel!(smartMagnifyWithEvent:),
            };
            let phase = event.phase().0;
            let momentum = event.momentumPhase().0;
            let began = phase & (1 | 32) != 0; // (Began, MayBegin: a gesture's start says where all of it goes)
            if !began && (phase != 0 || momentum != 0) {
                let to = GESTURE_TO.with(Cell::get);
                let Some(page) = to.and_then(|v| VIEWS.with(|m| m.borrow().get(&v).and_then(Weak::upgrade))) else {
                    return false;
                };
                page.send(sel, Some(event.retain()));
                return true;
            }
            let Some(win) = event.window(mtm()) else { return false };
            match page_at(&win, event.locationInWindow()) {
                Some(page) => {
                    if began {
                        GESTURE_TO.with(|g| g.set(page.view().map(|v| Retained::as_ptr(&v) as usize)));
                    }
                    page.send(sel, Some(event.retain()));
                    true
                }
                None => {
                    if began {
                        GESTURE_TO.with(|g| g.set(None));
                    }
                    false
                }
            }
        }
        _ => false,
    }
}

/// A key over a window whose page has the keys, given to the page. ⌘C, ⌘X, ⌘V, ⌘A, ⌘Z and ⇧⌘Z go to the page as a
/// key, then run as its editing unless the page took the key itself (GTK's menu bar has no Edit menu). ⌥ and ⌃ keys,
/// and ⌘ with a movement or deletion key, go to the page as they are. Other ⌘ keys are GTK's: the window's shortcuts
/// first, as Safari's menu's come before its page.
fn take_key(event: &NSEvent, kind: NSEventType) -> bool {
    let Some(win) = event.window(mtm()) else { return false };
    let Some(page) = win.firstResponder().and_then(|r| is_page_view(&r)) else {
        return false;
    };
    if page.blocker.borrow().is_some() {
        return false;
    }
    let flags = event.modifierFlags().0;
    if kind != NSEventType::FlagsChanged && flags & (CTRL | ALT | CMD) != 0 {
        let chars = event
            .charactersIgnoringModifiers()
            .map(|c| c.to_string().to_lowercase())
            .unwrap_or_default();
        let name = match chars.as_str() {
            "\u{f702}" => "Left",
            "\u{f703}" => "Right",
            "\u{f700}" => "Up",
            "\u{f701}" => "Down",
            "\u{f729}" => "Home",
            "\u{f72b}" => "End",
            "\u{f72c}" => "PageUp",
            "\u{f72d}" => "PageDown",
            "\u{7f}" => "Backspace",
            "\u{f728}" => "Delete",
            "\t" => "Tab",
            other => other,
        }
        .to_string();
        let mut mods: Vec<&str> = [(SHIFT, "shift"), (CTRL, "ctrl"), (ALT, "alt"), (CMD, "cmd")]
            .into_iter()
            .filter(|(b, _)| flags & b != 0)
            .map(|(_, m)| m)
            .collect();
        mods.sort_unstable();
        let cmd = flags & CMD != 0;
        let editing = cmd
            .then(|| mac_command(&name, &mods))
            .flatten()
            .filter(|s| [sel!(selectAll:), sel!(copy:), sel!(cut:), sel!(paste:), sel!(undo:), sel!(redo:)].contains(s));
        if let Some(command) = editing {
            if kind == NSEventType::KeyDown {
                edit_after_key(&page, event, command);
            }
            return true;
        }
        let moving = ["Left", "Right", "Up", "Down", "Home", "End", "PageUp", "PageDown", "Backspace", "Delete"]
            .contains(&name.as_str());
        if cmd && (!moving || flags & (ALT | CTRL) != 0) {
            return false; // (the window's own shortcut: GTK's)
        }
        if flags & CTRL != 0 && (name == "Tab" || (flags & (CMD | ALT | SHIFT) == 0 && name == "l")) {
            return false;
        }
    }
    win.sendEvent(event);
    true
}

/// event (a key with ⌘) given the page as AppKit gives a key equivalent, then command (copy:, paste:…) run in it,
/// unless the page's own handler for the key prevented its default.
fn edit_after_key(page: &Rc<Page>, event: &NSEvent, command: Sel) {
    const HOLD_JS: &str = "window.__emission_held = null; addEventListener('keydown', e => setTimeout(() => { \
                           window.__emission_held = e.defaultPrevented; }), {capture: true, once: true}); return true";
    const HELD_JS: &str = "for (let i = 0; i < 20 && window.__emission_held === null; i++) await new Promise(r => \
                           setTimeout(r, 5)); return window.__emission_held === true";
    let Some(view) = page.view() else { return };
    let hold = page.run(HOLD_JS, true, None);
    let _: Bool = unsafe { msg_send![&view, performKeyEquivalent: event] };
    let held = page.run(HELD_JS, true, None);
    let page = Rc::clone(page);
    glib::MainContext::default().spawn_local(async move {
        let _ = hold.await;
        if held.await.as_deref() == Ok("true") {
            return;
        }
        let Some(view) = page.view() else { return };
        if command == sel!(undo:) || command == sel!(redo:) {
            // (WebKit's editing undone in the window's undo manager, as Edit's Undo does)
            let undo: Option<Retained<AnyObject>> = unsafe { msg_send![&view, undoManager] };
            if let Some(u) = undo {
                unsafe {
                    if command == sel!(undo:) {
                        let able: Bool = msg_send![&u, canUndo];
                        if able.as_bool() {
                            let _: () = msg_send![&u, undo];
                        }
                    } else {
                        let able: Bool = msg_send![&u, canRedo];
                        if able.as_bool() {
                            let _: () = msg_send![&u, redo];
                        }
                    }
                }
            }
        } else if responds(&view, command) {
            let _: *mut AnyObject = unsafe { msg_send![&view, performSelector: command, withObject: std::ptr::null::<AnyObject>()] };
        }
    });
}

// ---- CoreGraphics

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPathCreateMutable() -> *mut c_void;
    fn CGPathAddRect(path: *mut c_void, m: *const c_void, rect: NSRect);
    fn CGPathAddRoundedRect(path: *mut c_void, m: *const c_void, rect: NSRect, w: f64, h: f64);
    fn CGPathRelease(path: *mut c_void);
    fn CGEventCreateScrollWheelEvent2(source: *const c_void, units: u32, count: u32, w1: i32, w2: i32, w3: i32) -> *mut c_void;
    fn CGEventSetLocation(event: *mut c_void, at: NSPoint);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGImageGetWidth(image: *mut c_void) -> usize;
    fn CGImageGetHeight(image: *mut c_void) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, space: *mut c_void, info: u32) -> *mut c_void;
    fn CGContextDrawImage(ctx: *mut c_void, rect: NSRect, image: *mut c_void);
    fn CGContextRelease(ctx: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *mut c_void);
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

// ---- a Bot's Emission: out of sight

thread_local! {
    /// orderWindow:relativeTo: as AppKit had it, before stay_offscreen made it do nothing (in_unseen's).
    static ORDER: Cell<Option<objc2::runtime::Imp>> = const { Cell::new(None) };
}

/// This process's windows never reach the screen where anyone sees them, though GTK lays them out and maps them as
/// it would: no Dock icon or menu bar, nothing raised over anyone's work, the app you're in still in front. Before
/// GTK starts (GTK brings an app to the front as its display opens, and orders a window in after its first frame:
/// here those do nothing). A window's put in only by in_unseen, where no one sees it. And kept running at full speed
/// though no window of it's on screen (no App Nap), the Mac still free to sleep.
pub fn stay_offscreen() {
    let mtm = mtm();
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Prohibited);
    unsafe {
        // (no windows brought back: killed while it had some, AppKit would ask whether to reopen them, on no screen)
        let defaults: Retained<AnyObject> = msg_send![AnyClass::get(c"NSUserDefaults").unwrap(), standardUserDefaults];
        let yes = NSNumber::new_bool(true);
        let d = NSDictionary::<NSString, AnyObject>::from_slices(&[&*ns("ApplePersistenceIgnoreState")], &[yes.as_ref()]);
        let _: () = msg_send![&defaults, registerDefaults: &*d];
    }
    extern "C-unwind" fn nothing0(_: *mut AnyObject, _: Sel) {}
    extern "C-unwind" fn nothing1(_: *mut AnyObject, _: Sel, _: *mut AnyObject) {}
    extern "C-unwind" fn nothing_bool(_: *mut AnyObject, _: Sel, _: Bool) {}
    extern "C-unwind" fn nothing_policy(_: *mut AnyObject, _: Sel, _: isize) -> Bool {
        Bool::NO
    }
    extern "C-unwind" fn nothing_order(_: *mut AnyObject, _: Sel, _: isize, _: isize) {}
    type I = objc2::runtime::Imp;
    let swaps: [(&std::ffi::CStr, Sel, I); 9] = unsafe {
        [
            (c"NSApplication", sel!(activateIgnoringOtherApps:), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, Bool), I>(nothing_bool)),
            (c"NSApplication", sel!(activate), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel), I>(nothing0)),
            (c"NSApplication", sel!(setActivationPolicy:), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, isize) -> Bool, I>(nothing_policy)),
            (c"NSWindow", sel!(makeKeyAndOrderFront:), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject), I>(nothing1)),
            (c"NSWindow", sel!(orderFront:), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject), I>(nothing1)),
            (c"NSWindow", sel!(orderFrontRegardless), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel), I>(nothing0)),
            (c"NSWindow", sel!(orderWindow:relativeTo:), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, isize, isize), I>(nothing_order)),
            (c"NSWindow", sel!(makeKeyWindow), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel), I>(nothing0)),
            (c"NSWindow", sel!(makeMainWindow), std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel), I>(nothing0)),
        ]
    };
    for (class, sel, imp) in swaps {
        let Some(method) = AnyClass::get(class).and_then(|c| c.instance_method(sel)) else {
            continue;
        };
        let was = unsafe { method.set_implementation(imp) };
        if sel == sel!(orderWindow:relativeTo:) {
            ORDER.with(|o| o.set(Some(was)));
        }
    }
    unsafe {
        let info: Retained<AnyObject> = msg_send![AnyClass::get(c"NSProcessInfo").unwrap(), processInfo];
        // (NSActivityUserInitiatedAllowingIdleSystemSleep: kept for the process's life)
        let activity: Retained<AnyObject> =
            msg_send![&info, beginActivityWithOptions: 0x00EF_FFFFu64, reason: &*ns("A Bot's browser, at work")];
        std::mem::forget(activity);
    }
}
/// A window of a process that stays off the screen put in after all, where no one sees it (see-through, clicked
/// through, under everything at the desktop's level, out of Mission Control and window cycling): WebKit draws a page
/// in a window that's in (its animations run, its picture changes), not one that never was.
pub fn in_unseen(root: &gtk::Root) -> bool {
    let (Some(win), Some(order)) = (native_window(root), ORDER.with(Cell::get)) else {
        return false;
    };
    unsafe {
        let _: () = msg_send![&win, setAlphaValue: 0.0f64];
        win.setIgnoresMouseEvents(true);
        win.setHasShadow(false);
        let _: () = msg_send![&win, setLevel: CGWindowLevelForKey(2) as isize];
        let _: () = msg_send![&win, setCollectionBehavior: (1usize << 3) | (1 << 4) | (1 << 6)];
        let f: extern "C-unwind" fn(*mut AnyObject, Sel, isize, isize) = std::mem::transmute(order);
        f(Retained::as_ptr(&win) as *mut AnyObject, sel!(orderWindow:relativeTo:), -1, 0);
    }
    true
}

/// A window in_unseen put in, taken out again (its pages drawn only as the tools ask).
pub fn out_unseen(root: &gtk::Root) {
    if let Some(win) = native_window(root) {
        win.orderOut(None);
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
}

/// GTK paintables omit the native WebKit subview. Capture only this application's window.
pub fn snapshot_window(root: &gtk::Root, path: &std::path::Path) -> Option<()> {
    client_core::frame::snapshot_window(&*native_window(root)?,path)
}

/// Floating controls should remain reachable when their owner is minimized.
pub fn float_above(root:&gtk::Root) {
    if let Some(win)=native_window(root) {
        unsafe { let _:()=msg_send![&*win,setLevel:3isize]; }
    }
}

pub use client_core::emission::route::set_proxy;
