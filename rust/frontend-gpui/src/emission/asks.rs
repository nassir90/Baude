//! A page's own asks (emission_gtk's Window::waits, page_dialog, sign_in, choose_files): its alert, confirm or
//! prompt, a site's sign-in (HTTP authentication), files for a file input. Each is kept for the tools (prompts,
//! answer_prompt); a person's window asks them too: a dialog over the page (a picture of it behind, the page itself
//! out of sight: a native page is over all the window draws), the system's file chooser. A Bot's never shows them:
//! its tools answer.
//!
//! On macOS what WebKit asks comes through wry's own delegates, given the methods wry's lack (install).

use std::sync::Arc;

use client_core::emission::protocol::{PromptAnswer, PromptInfo};
use gpui::{PathPromptOptions, RenderImage};
use gpui_kit::WindowExt;

use super::*;

/// A prompt waiting: what it is (the tools' PromptInfo), and its answer, given once.
pub(super) struct Waiting {
    about: PromptInfo,
    answer: Option<Box<dyn FnOnce(&PromptAnswer)>>,
    /// Shown to a person (its dialog, or the system's file chooser).
    shown: bool,
}

/// What a page asks.
pub(super) enum Ask {
    Alert(String),
    Confirm(String),
    Prompt(String, String),
    SignIn { host: String, realm: String, failed_before: bool },
    Files { multiple: bool, folders: bool },
}

impl Ask {
    fn about(&self) -> PromptInfo {
        let mut about = PromptInfo::default();
        match self {
            Ask::Alert(m) => (about.kind, about.message) = ("alert".into(), Some(m.clone())),
            Ask::Confirm(m) => (about.kind, about.message) = ("confirm".into(), Some(m.clone())),
            Ask::Prompt(m, d) => {
                (about.kind, about.message, about.default) = ("prompt".into(), Some(m.clone()), Some(d.clone()))
            }
            Ask::SignIn { host, realm, failed_before } => {
                about.kind = "sign_in".into();
                (about.host, about.realm, about.failed_before) = (Some(host.clone()), Some(realm.clone()), Some(*failed_before));
            }
            Ask::Files { multiple, folders } => {
                about.kind = "files".into();
                (about.multiple, about.folders) = (Some(*multiple), Some(*folders));
            }
        }
        about
    }
}

impl Model {
    /// A page's ask (tab's): kept for the tools; a person's window shows it once no other is showing. answer is
    /// given what's chosen, whoever chooses.
    pub(super) fn ask(self: &Rc<Self>, tab: &str, ask: Ask, answer: Box<dyn FnOnce(&PromptAnswer)>) {
        let mut about = ask.about();
        let n = self.asked.get() + 1;
        self.asked.set(n);
        about.id = format!("prompt{n}");
        about.tab = Some(tab.to_owned());
        self.waiting.borrow_mut().push(Waiting { about, answer: Some(answer), shown: false });
        // (shown once WebKit's call is done: it may come while the app's being updated)
        self.later(|me, _, _| me.show_next());
    }

    /// f done in the window once what's running now is done (never inside the app's update that's running).
    fn later(self: &Rc<Self>, f: impl FnOnce(&Rc<Model>, &mut Window, &mut App) + 'static) {
        let Some(cx) = self.cx.borrow().clone() else { return };
        let me = Rc::clone(self);
        cx.spawn(async move |_| {
            let m = Rc::clone(&me);
            me.with_window(move |window, cx| f(&m, window, cx));
        })
        .detach();
    }

    /// The dialog showing prompt id closed, if one is (once what's running now is done).
    fn close_dialog_of(self: &Rc<Self>, id: &str) {
        if self.dialog.borrow().as_deref() == Some(id) {
            self.later(|_, window, cx| window.close_dialog(cx));
        }
    }

    /// The prompts waiting, the oldest first: tab's, or every tab's.
    pub(super) fn waiting_prompts(&self, tab: Option<&str>) -> Vec<PromptInfo> {
        self.waiting
            .borrow()
            .iter()
            .filter(|w| tab.is_none_or(|t| w.about.tab.as_deref() == Some(t)))
            .map(|w| w.about.clone())
            .collect()
    }

    /// A prompt answered (by its id, or the only one waiting): its page told, its dialog (if one's showing) closed.
    pub(super) fn answer_waiting(self: &Rc<Self>, ans: &PromptAnswer) -> Result<(), String> {
        let w = {
            let mut waiting = self.waiting.borrow_mut();
            let at = match ans.id.as_deref().filter(|i| !i.is_empty()) {
                Some(id) => waiting.iter().position(|w| w.about.id == id),
                None if waiting.len() == 1 => Some(0),
                None => None,
            };
            at.map(|i| waiting.remove(i)).ok_or("no such prompt waiting: prompts lists them")?
        };
        // (its dialog closed, if it has one: on_close goes on to the next)
        self.close_dialog_of(&w.about.id);
        if let Some(answer) = w.answer {
            answer(ans);
        }
        Ok(())
    }

    /// Every prompt let go of (its tab, or the window, closed): cancelled, as a person closing it would.
    pub(super) fn cancel_waiting(&self, tab: Option<&str>) {
        let gone: Vec<Waiting> = {
            let mut waiting = self.waiting.borrow_mut();
            let (gone, kept) = waiting.drain(..).partition(|w| tab.is_none_or(|t| w.about.tab.as_deref() == Some(t)));
            *waiting = kept;
            gone
        };
        let no = PromptAnswer { accept: false, ..Default::default() };
        let me = self.weak.upgrade();
        for w in gone {
            if let Some(me) = &me {
                me.close_dialog_of(&w.about.id);
            }
            if let Some(answer) = w.answer {
                answer(&no);
            }
        }
    }

    /// tab's page gone to url: a site's sign-in it was asked for elsewhere let go of (answered no: the page that asked
    /// is gone, and an answer for it would sign the new one in nowhere).
    pub(super) fn left_page(self: &Rc<Self>, tab: &str, url: &str) {
        let host = url_host(url);
        let stale: Vec<String> = self
            .waiting
            .borrow()
            .iter()
            .filter(|w| w.about.tab.as_deref() == Some(tab) && w.about.kind == "sign_in" && w.about.host.as_deref() != Some(host.as_str()))
            .map(|w| w.about.id.clone())
            .collect();
        for id in stale {
            let _ = self.answer_waiting(&PromptAnswer { id: Some(id), accept: false, ..Default::default() });
        }
    }

    /// The oldest prompt not shown yet, shown to a person (a Bot's never are), unless one's showing.
    fn show_next(self: &Rc<Self>) {
        if self.agent || self.dialog.borrow().is_some() || self.waiting.borrow().iter().any(|w| w.shown) {
            return;
        }
        let Some(about) = self.waiting.borrow_mut().iter_mut().find(|w| !w.shown).map(|w| {
            w.shown = true;
            w.about.clone()
        }) else {
            return;
        };
        let me = Rc::clone(self);
        if about.kind == "files" {
            let asked = PathPromptOptions {
                files: !about.folders.unwrap_or(false),
                directories: about.folders.unwrap_or(false),
                multiple: about.multiple.unwrap_or(false),
                prompt: None,
            };
            self.with_window(move |_, cx| {
                let chosen = cx.prompt_for_paths(asked);
                cx.spawn(async move |_| {
                    let files: Vec<String> = match chosen.await {
                        Ok(Ok(Some(paths))) => paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                        _ => vec![],
                    };
                    let accept = !files.is_empty();
                    let _ = me.answer_waiting(&PromptAnswer { id: Some(about.id), accept, files, ..Default::default() });
                    me.show_next();
                })
                .detach();
            });
            return;
        }
        // (a picture of the page behind the dialog: the page itself is put out of sight)
        let shot = self.current().map(|t| t.web.snapshot());
        *self.dialog.borrow_mut() = Some(about.id.clone());
        let model = Rc::downgrade(self);
        self.with_window(move |window, cx| {
            window
                .spawn(cx, async move |cx| {
                    let picture = match shot {
                        Some(shot) => shot.await.ok(),
                        None => None,
                    };
                    let Some(me) = model.upgrade() else { return };
                    if !me.waiting.borrow().iter().any(|w| w.about.id == about.id) {
                        me.dialog.borrow_mut().take();
                        return me.show_next(); // (answered meanwhile)
                    }
                    *me.frozen.borrow_mut() = picture.and_then(|p| {
                        image::RgbaImage::from_raw(p.width, p.height, p.rgba).map(|mut rgba| {
                            for pixel in rgba.pixels_mut() {
                                pixel.0.swap(0, 2);
                            }
                            Arc::new(RenderImage::new([image::Frame::new(rgba)]))
                        })
                    });
                    let _ = cx.update(|window, cx| me.ask_dialog(about, window, cx));
                })
                .detach();
        });
    }

    /// A person asked in a dialog over the page (about's kind's): what they choose answers it.
    fn ask_dialog(self: &Rc<Self>, about: PromptInfo, window: &mut Window, cx: &mut App) {
        let was_hidden = self.hidden.replace(true);
        if let Some(view) = self.current().and_then(|t| t.web.view()) {
            let _ = view.set_visible(false);
        }
        let kind = about.kind.clone();
        let text = (kind == "prompt")
            .then(|| cx.new(|cx| InputState::new(window, cx).default_value(about.default.clone().unwrap_or_default())));
        let user = (kind == "sign_in").then(|| cx.new(|cx| InputState::new(window, cx).placeholder(say("browser.user_name", &[]))));
        let password = (kind == "sign_in")
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder(say("browser.password", &[])).masked(true)));
        let first = text.clone().or_else(|| user.clone());
        let host = about.host.clone().unwrap_or_default();
        let (title, body) = match kind.as_str() {
            "sign_in" => {
                let realm = about.realm.clone().unwrap_or_default();
                let mut body = if realm.is_empty() {
                    say("browser.sign_in", &[("host", host.as_str().into())])
                } else {
                    say("browser.sign_in_realm", &[("host", host.as_str().into()), ("realm", realm.as_str().into())])
                };
                if about.failed_before == Some(true) {
                    body = format!("That didn't work. {body}");
                }
                ("Sign In".to_owned(), body)
            }
            _ => {
                // (the page that asks: its tab's, which needn't be the one in front)
                let asking = about.tab.as_deref().and_then(|t| self.tabs.borrow().iter().find(|x| x.id == t).cloned());
                let page = asking.or_else(|| self.current()).map(|t| t.web.state().url).unwrap_or_default();
                let site = url_host(&page);
                (format!("{} says", if site.is_empty() { "This page" } else { site.as_str() }), about.message.clone().unwrap_or_default())
            }
        };
        let (me, ok_me, id, ok_id) = (Rc::downgrade(self), Rc::downgrade(self), about.id.clone(), about.id.clone());
        let fields = (text.clone(), user.clone(), password.clone());
        window.open_dialog(cx, move |dialog, _, cx| {
            let (me, ok_me, id, ok_id) = (me.clone(), ok_me.clone(), id.clone(), ok_id.clone());
            let (text, user, password) = fields.clone();
            let (t, u, p) = fields.clone();
            let mut body_column = gpui_kit::v_flex().gap(px(10.)).child(body.clone());
            for field in [t, u, p].into_iter().flatten() {
                body_column = body_column.child(crate::fields::search_field(Input::new(&field), cx));
            }
            let ok_word = if kind == "sign_in" { "Sign In".to_owned() } else { say("common.ok", &[]) };
            let dialog = if kind == "alert" { dialog.alert() } else { dialog.confirm() };
            dialog
                .title(title.clone())
                .width(px(420.))
                .button_props(gpui_kit::dialog::DialogButtonProps::default().ok_text(ok_word).cancel_text(say("common.cancel", &[])))
                .on_ok(move |_, _, cx| {
                    let value = |f: &Option<Entity<InputState>>| f.as_ref().map(|f| f.read(cx).value().to_string());
                    let ans = PromptAnswer {
                        id: Some(ok_id.clone()),
                        accept: true,
                        text: value(&text),
                        user: value(&user),
                        password: value(&password),
                        ..Default::default()
                    };
                    if let Some(me) = ok_me.upgrade() {
                        me.answer_by_person(&ans);
                    }
                    true
                })
                .on_close(move |_, _, cx| {
                    let Some(me) = me.upgrade() else { return };
                    // (closed without OK, or answered: whichever, its page told no if it's still waiting)
                    me.answer_by_person(&PromptAnswer { id: Some(id.clone()), accept: false, ..Default::default() });
                    me.dialog.borrow_mut().take();
                    me.frozen.borrow_mut().take();
                    me.hidden.set(was_hidden);
                    if let Some(view) = me.current().and_then(|t| t.web.view()) {
                        let _ = view.set_visible(!was_hidden);
                    }
                    let _ = cx;
                    // (the next one shown once this dialog's update is done)
                    me.later(|me, _, _| me.show_next());
                })
                .child(body_column)
        });
        if let Some(first) = first {
            first.update(cx, |i, cx| i.focus(window, cx));
        }
    }

    /// A person's answer: given if it's still waiting (the tools may have answered it), nothing closed (its dialog's
    /// closing already).
    fn answer_by_person(&self, ans: &PromptAnswer) {
        let w = {
            let mut waiting = self.waiting.borrow_mut();
            let at = waiting.iter().position(|w| Some(&w.about.id) == ans.id.as_ref());
            at.map(|i| waiting.remove(i))
        };
        if let Some(answer) = w.and_then(|w| w.answer) {
            answer(ans);
        }
    }
}

/// An address's host (example.com), or "".
fn url_host(url: &str) -> String {
    url.split_once("://").map_or("", |(_, rest)| rest).split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("").to_owned()
}

/// A picture of the page while a dialog's over it, in the page's place (the page itself out of sight).
pub(super) fn frozen(model: &Model) -> Option<impl IntoElement + use<>> {
    model.frozen.borrow().clone().map(|picture| {
        gpui::img(gpui::ImageSource::Render(picture)).absolute().inset_0().size_full().object_fit(gpui::ObjectFit::Fill)
    })
}

/// What WebKit asks of a page, through wry's own delegates: the methods they lack added to their classes (a script's
/// alert, confirm and prompt; a site's sign-in), and their file panel replaced (a Bot's is the tools' to answer, never
/// a panel the window waits on). Each finds its page's window by its WKWebView.
#[cfg(target_os = "macos")]
pub(super) mod hooks {
    use std::{collections::HashMap, ffi::CStr, rc::Weak};

    use block2::{Block, RcBlock};
    use objc2::{
        ffi, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
        sel,
    };
    use objc2_foundation::{NSArray, NSString, NSURL};

    use super::*;

    thread_local! {
        /// Each page's window and tab, by its WKWebView.
        static PAGES: RefCell<HashMap<usize, (Weak<Model>, String)>> = RefCell::default();
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
        /// wry's own file panel, for a page that isn't Emission's (gpui-kit's other web views).
        static WRY_FILES: Cell<Option<Imp>> = const { Cell::new(None) };
    }

    fn key(view: &wry::WebView) -> usize {
        use wry::WebViewExtMacOS;
        Retained::as_ptr(&view.webview()) as usize
    }

    /// view's asks go to model's tab.
    pub fn register(view: &wry::WebView, model: &Rc<Model>, tab: &str) {
        use wry::WebViewExtMacOS;
        install();
        // (its delegates set again: WebKit reads what a delegate answers as it's set, before these were added)
        let page = view.webview();
        unsafe {
            let ui: Option<Retained<AnyObject>> = msg_send![&*page, UIDelegate];
            let nav: Option<Retained<AnyObject>> = msg_send![&*page, navigationDelegate];
            let none: *const AnyObject = std::ptr::null();
            let _: () = msg_send![&*page, setUIDelegate: none];
            let _: () = msg_send![&*page, setUIDelegate: ui.as_deref()];
            let _: () = msg_send![&*page, setNavigationDelegate: none];
            let _: () = msg_send![&*page, setNavigationDelegate: nav.as_deref()];
        }
        PAGES.with_borrow_mut(|p| p.insert(key(view), (Rc::downgrade(model), tab.to_owned())));
    }

    pub fn unregister(view: &wry::WebView) {
        PAGES.with_borrow_mut(|p| p.remove(&key(view)));
    }

    fn page(view: *mut AnyObject) -> Option<(Rc<Model>, String)> {
        PAGES.with_borrow(|p| p.get(&(view as usize)).and_then(|(m, t)| Some((m.upgrade()?, t.clone()))))
    }

    fn text(s: *mut NSString) -> String {
        unsafe { s.as_ref() }.map(|s| s.to_string()).unwrap_or_default()
    }

    /// The method name of class made imp: what it was, if it had one.
    unsafe fn put(class: &CStr, name: Sel, imp: Imp, types: &CStr) -> Option<Imp> {
        let class = AnyClass::get(class)?;
        unsafe { ffi::class_replaceMethod(class as *const AnyClass as *mut AnyClass, name, imp, types.as_ptr()) }
    }

    /// Once wry's delegate classes are there (registered as its first page is made).
    fn install() {
        if INSTALLED.replace(true) {
            return;
        }
        unsafe {
            let ui = c"WryWebViewUIDelegate";
            put(
                ui,
                sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:),
                std::mem::transmute::<_, Imp>(alert as unsafe extern "C-unwind" fn(_, _, _, _, _, _)),
                c"v@:@@@@?",
            );
            put(
                ui,
                sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:),
                std::mem::transmute::<_, Imp>(confirm as unsafe extern "C-unwind" fn(_, _, _, _, _, _)),
                c"v@:@@@@?",
            );
            put(
                ui,
                sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:),
                std::mem::transmute::<_, Imp>(prompt as unsafe extern "C-unwind" fn(_, _, _, _, _, _, _)),
                c"v@:@@@@@?",
            );
            let wry_files = put(
                ui,
                sel!(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:),
                std::mem::transmute::<_, Imp>(files as unsafe extern "C-unwind" fn(_, _, _, _, _, _)),
                c"v@:@@@@?",
            );
            WRY_FILES.set(wry_files);
            put(
                c"WryNavigationDelegate",
                sel!(webView:didReceiveAuthenticationChallenge:completionHandler:),
                std::mem::transmute::<_, Imp>(challenged as unsafe extern "C-unwind" fn(_, _, _, _, _)),
                c"v@:@@@?",
            );
        }
    }

    unsafe extern "C-unwind" fn alert(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        message: *mut NSString,
        _: *mut AnyObject,
        done: *mut Block<dyn Fn()>,
    ) {
        let held: RcBlock<dyn Fn()> = unsafe { (*done).copy() };
        let Some((model, tab)) = page(view) else { return held.call(()) };
        model.ask(&tab, Ask::Alert(text(message)), Box::new(move |_| held.call(())));
    }

    unsafe extern "C-unwind" fn confirm(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        message: *mut NSString,
        _: *mut AnyObject,
        done: *mut Block<dyn Fn(Bool)>,
    ) {
        let held: RcBlock<dyn Fn(Bool)> = unsafe { (*done).copy() };
        let Some((model, tab)) = page(view) else { return held.call((Bool::NO,)) };
        model.ask(&tab, Ask::Confirm(text(message)), Box::new(move |a| held.call((Bool::new(a.accept),))));
    }

    unsafe extern "C-unwind" fn prompt(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        message: *mut NSString,
        default: *mut NSString,
        _: *mut AnyObject,
        done: *mut Block<dyn Fn(*mut NSString)>,
    ) {
        let held: RcBlock<dyn Fn(*mut NSString)> = unsafe { (*done).copy() };
        let Some((model, tab)) = page(view) else { return held.call((std::ptr::null_mut(),)) };
        model.ask(
            &tab,
            Ask::Prompt(text(message), text(default)),
            Box::new(move |a| match a.accept {
                true => {
                    let said = NSString::from_str(a.text.as_deref().unwrap_or_default());
                    held.call((Retained::as_ptr(&said) as *mut NSString,));
                }
                false => held.call((std::ptr::null_mut(),)),
            }),
        );
    }

    unsafe extern "C-unwind" fn files(
        this: *mut AnyObject,
        cmd: Sel,
        view: *mut AnyObject,
        params: *mut AnyObject,
        frame: *mut AnyObject,
        done: *mut Block<dyn Fn(*mut NSArray<NSURL>)>,
    ) {
        let Some((model, tab)) = page(view) else {
            // (not an Emission page: wry's own panel, as before)
            match WRY_FILES.get() {
                Some(wry) => unsafe {
                    let wry: unsafe extern "C-unwind" fn(
                        *mut AnyObject,
                        Sel,
                        *mut AnyObject,
                        *mut AnyObject,
                        *mut AnyObject,
                        *mut Block<dyn Fn(*mut NSArray<NSURL>)>,
                    ) = std::mem::transmute(wry);
                    wry(this, cmd, view, params, frame, done)
                },
                None => unsafe { (*done).call((std::ptr::null_mut(),)) },
            }
            return;
        };
        let held: RcBlock<dyn Fn(*mut NSArray<NSURL>)> = unsafe { (*done).copy() };
        let (multiple, folders) = unsafe {
            let multiple: Bool = msg_send![params, allowsMultipleSelection];
            let folders: Bool = msg_send![params, allowsDirectories];
            (multiple.as_bool(), folders.as_bool())
        };
        model.ask(
            &tab,
            Ask::Files { multiple, folders },
            Box::new(move |a| {
                let urls: Vec<Retained<NSURL>> = a
                    .files
                    .iter()
                    .filter(|f| std::path::Path::new(f).exists())
                    .map(|f| NSURL::fileURLWithPath(&NSString::from_str(f)))
                    .collect();
                if a.accept && !urls.is_empty() {
                    let array = NSArray::from_retained_slice(&urls);
                    held.call((Retained::as_ptr(&array) as *mut _,));
                } else {
                    held.call((std::ptr::null_mut(),));
                }
            }),
        );
    }

    /// NSURLSessionAuthChallengeDisposition's.
    const USE_CREDENTIAL: isize = 0;
    const DEFAULT_HANDLING: isize = 1;
    const CANCEL: isize = 2;

    unsafe extern "C-unwind" fn challenged(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        challenge: *mut AnyObject,
        done: *mut Block<dyn Fn(isize, *mut AnyObject)>,
    ) {
        let held: RcBlock<dyn Fn(isize, *mut AnyObject)> = unsafe { (*done).copy() };
        let default = || held.call((DEFAULT_HANDLING, std::ptr::null_mut()));
        if challenge.is_null() {
            return default();
        }
        // (WebKit hands a proxy (WKNSURLAuthenticationChallenge) that forwards what's asked of it to the real one:
        // its class has none of these methods, so they're sent plainly, not through objc2's checked sends)
        let object = |obj: *mut AnyObject, sel: Sel| -> *mut AnyObject {
            let send: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject =
                unsafe { std::mem::transmute(ffi::objc_msgSend as unsafe extern "C-unwind" fn()) };
            unsafe { send(obj, sel) }
        };
        let number = |obj: *mut AnyObject, sel: Sel| -> isize {
            let send: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> isize =
                unsafe { std::mem::transmute(ffi::objc_msgSend as unsafe extern "C-unwind" fn()) };
            unsafe { send(obj, sel) }
        };
        let answers = |obj: *mut AnyObject, asked: Sel| -> bool {
            let send: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, Sel) -> Bool =
                unsafe { std::mem::transmute(ffi::objc_msgSend as unsafe extern "C-unwind" fn()) };
            unsafe { send(obj, sel!(respondsToSelector:), asked) }.as_bool()
        };
        if !answers(challenge, sel!(protectionSpace)) || !answers(challenge, sel!(previousFailureCount)) {
            return default();
        }
        let space = object(challenge, sel!(protectionSpace));
        if space.is_null() {
            return default();
        }
        let said = |sel: Sel| text(object(space, sel) as *mut NSString);
        let (method, host, realm) = (said(sel!(authenticationMethod)), said(sel!(host)), said(sel!(realm)));
        let failed_before = number(challenge, sel!(previousFailureCount)) > 0;
        let asks = matches!(
            method.as_str(),
            "NSURLAuthenticationMethodHTTPBasic" | "NSURLAuthenticationMethodHTTPDigest" | "NSURLAuthenticationMethodDefault"
        );
        let Some((model, tab)) = page(view).filter(|_| asks) else { return default() };
        model.ask(
            &tab,
            Ask::SignIn { host, realm, failed_before },
            Box::new(move |a| {
                if !a.accept {
                    return held.call((CANCEL, std::ptr::null_mut()));
                }
                let Some(class) = AnyClass::get(c"NSURLCredential") else { return held.call((CANCEL, std::ptr::null_mut())) };
                let (user, password) =
                    (NSString::from_str(a.user.as_deref().unwrap_or_default()), NSString::from_str(a.password.as_deref().unwrap_or_default()));
                // (kept for the session only: NSURLCredentialPersistenceForSession)
                let credential: Option<Retained<AnyObject>> =
                    unsafe { msg_send![class, credentialWithUser: &*user, password: &*password, persistence: 1usize] };
                match credential {
                    Some(c) => held.call((USE_CREDENTIAL, Retained::as_ptr(&c) as *mut AnyObject)),
                    None => held.call((CANCEL, std::ptr::null_mut())),
                }
            }),
        );
    }
}
