//! A page in WebKitGTK 6.0 (emissiongtk.GtkWeb): its WebView with its profile's own network session (cookies, logins
//! and cache on disk under data_home()/profiles/<id>, apart from the others'), read and driven for Control (the page
//! script in Emission's own world), with real input on Emission's own X display (XTest), as a mouse and keyboard
//! would give it.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use client_core::emission::{
    address::download_path,
    control::{Fut, PageState, Picture, Web},
    page::{CONSOLE_JS, failure_page},
    profiles::{blocks_tracking, data_home},
    protocol::Cookie,
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;
use webkit6::{
    NetworkSession, UserContentInjectedFrames, UserScript, UserScriptInjectionTime, WebView,
    prelude::*,
};

use super::{
    engine::{DialogAnswer, DialogKind, Files, PageEvents, SignIn},
    xtest::XTest,
};

/// What WebKit gives a page that another opened: the view that opened it (whose session and window.opener it has).
pub type Opener = WebView;

thread_local! {
    static SESSIONS: RefCell<HashMap<String, NetworkSession>> = RefCell::new(HashMap::new());
}

/// Where a profile's data is.
pub fn folder(profile: &str) -> PathBuf {
    data_home().join("profiles").join(profile)
}

/// profile's network session (its cookies, logins and cache), made once in this process; its downloads told to
/// events.
pub fn session(profile: &str, events: &Rc<dyn PageEvents>) -> NetworkSession {
    let events = Rc::downgrade(events);
    SESSIONS.with(|s| {
        s.borrow_mut()
            .entry(profile.to_string())
            .or_insert_with(|| {
                let root = folder(profile);
                let net = NetworkSession::new(
                    Some(&root.join("data").to_string_lossy()),
                    Some(&root.join("cache").to_string_lossy()),
                );
                if let Some(cookies) = net.cookie_manager() {
                    cookies.set_persistent_storage(
                        &root.join("cookies.sqlite").to_string_lossy(),
                        webkit6::CookiePersistentStorage::Sqlite,
                    );
                }
                track(&net, blocks_tracking(profile));
                net.connect_download_started(move |_, download| {
                    let path: Rc<RefCell<Option<PathBuf>>> = Rc::default();
                    let why: Rc<RefCell<Option<String>>> = Rc::default();
                    {
                        let path = Rc::clone(&path);
                        download.connect_decide_destination(move |d, name| {
                            let p = download_path(name);
                            d.set_destination(&p.to_string_lossy());
                            *path.borrow_mut() = Some(p);
                            true
                        });
                    }
                    {
                        let why = Rc::clone(&why);
                        download.connect_failed(move |_, e| {
                            *why.borrow_mut() = Some(e.message().to_string())
                        });
                    }
                    let events = events.clone();
                    download.connect_finished(move |_| {
                        if let (Some(events), Some(p)) = (events.upgrade(), path.borrow().clone()) {
                            events.saved(&p, why.borrow_mut().take());
                        }
                    });
                });
                net
            })
            .clone()
    })
}

/// net's cookies under another site's page kept, as a browser without tracking prevention keeps them, or (on)
/// refused, WebKit's tracking prevention on.
pub fn track(net: &NetworkSession, on: bool) {
    net.set_itp_enabled(on);
    if let Some(cookies) = net.cookie_manager() {
        cookies.set_accept_policy(if on {
            webkit6::CookieAcceptPolicy::NoThirdParty
        } else {
            webkit6::CookieAcceptPolicy::Always
        });
    }
}

pub fn block_tracking(profile: &str, on: bool) {
    SESSIONS.with(|s| {
        if let Some(net) = s.borrow().get(profile) {
            track(net, on);
        }
    });
}

fn forget_session(profile: &str) -> Option<NetworkSession> {
    SESSIONS.with(|s| s.borrow_mut().remove(profile))
}

/// profile's data deleted (its cookies, logins, cache and sites' data): done(None), or why not.
pub fn forget_profile_data(profile: &str, done: impl FnOnce(Option<String>) + 'static) {
    let root = folder(profile);
    let wipe = move |why: Option<String>| {
        done(why.or_else(|| {
            root.exists()
                .then(|| std::fs::remove_dir_all(&root).err().map(|e| format!("{}: {e}", root.display())))
                .flatten()
        }))
    };
    match forget_session(profile).and_then(|net| net.website_data_manager()) {
        Some(data) => {
            let wipe = glib::thread_guard::ThreadGuard::new(wipe); // (called back on this thread: GLib's main loop)
            data.clear(
                webkit6::WebsiteDataTypes::ALL,
                glib::TimeSpan(0),
                None::<&gtk::gio::Cancellable>,
                move |r| (wipe.into_inner())(r.err().map(|e| e.message().to_string())),
            )
        }
        None => wipe(None),
    }
}

/// cookies put in profile's store (its session made if this process has none yet), one after another: how many.
pub fn add_cookies(profile: &str, cookies: Vec<Cookie>, events: &Rc<dyn PageEvents>) -> Fut<Result<usize, String>> {
    use webkit6::soup;
    let Some(manager) = session(profile, events).cookie_manager() else {
        return Box::pin(async { Err("no cookies here".to_string()) });
    };
    Box::pin(async move {
        let n = cookies.len();
        for c in cookies {
            let path = if c.path.is_empty() { "/" } else { c.path.as_str() };
            let mut made = soup::Cookie::new(&c.name, &c.value, &c.domain, path, -1);
            if let Some(e) = c.expires.and_then(|e| glib::DateTime::from_unix_utc(e).ok()) {
                made.set_expires(&e);
            }
            made.set_secure(c.secure);
            made.set_http_only(c.http_only);
            made.set_same_site_policy(match c.same_site.as_deref().map(str::to_lowercase).as_deref() {
                Some("lax") => soup::SameSitePolicy::Lax,
                Some("strict") => soup::SameSitePolicy::Strict,
                _ => soup::SameSitePolicy::None,
            });
            let (tx, rx) = tokio::sync::oneshot::channel();
            manager.add_cookie(&made, None::<&gtk::gio::Cancellable>, move |r| {
                let _ = tx.send(r.map_err(|e| e.message().to_string()));
            });
            rx.await.unwrap_or_else(|_| Err("no answer".into()))?;
        }
        Ok(n)
    })
}

/// profile's cookies.
pub fn cookies(profile: &str) -> Fut<Result<Vec<Cookie>, String>> {
    let Some(manager) = SESSIONS.with(|s| s.borrow().get(profile).and_then(|n| n.cookie_manager())) else {
        return Box::pin(async { Err("no cookies here".to_string()) });
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    manager.all_cookies(None::<&gtk::gio::Cancellable>, move |got| {
        let _ = tx.send(got.map_err(|e| e.message().to_string()).map(|cookies| {
            cookies
                .iter()
                .map(|c| {
                    let mut c = c.clone();
                    let text = |s: Option<glib::GString>| s.map(|s| s.to_string()).unwrap_or_default();
                    Cookie {
                        name: text(c.name()),
                        value: text(c.value()),
                        domain: text(c.domain()),
                        path: text(c.path()),
                        expires: c.expires().map(|d| d.to_unix()),
                        secure: c.is_secure(),
                        http_only: c.is_http_only(),
                        same_site: match c.same_site_policy() {
                            webkit6::soup::SameSitePolicy::Lax => Some("lax".into()),
                            webkit6::soup::SameSitePolicy::Strict => Some("strict".into()),
                            _ => None,
                        },
                    }
                })
                .collect()
        }));
    });
    Box::pin(async move { rx.await.unwrap_or_else(|_| Err("no answer".into())) })
}

pub struct Page {
    pub view: RefCell<Option<WebView>>,
    /// The address a load failed at (not where its tab's been: history leaves it out).
    pub failure: RefCell<Option<String>>,
}

impl Page {
    /// A page in place, on profile's session (opener: the view that opened it in a window of its own, whose session
    /// and window.opener it has); what it asks told to events.
    pub fn new(
        place: &gtk::Box,
        profile: &str,
        opener: Option<Opener>,
        for_bots: bool,
        events: Rc<dyn PageEvents>,
    ) -> Rc<Self> {
        let session = session(profile, &events);
        let opener = opener.as_ref();
        let view = match opener {
            Some(opener) => glib::Object::builder::<WebView>()
                .property("related-view", opener)
                .build(),
            None => WebView::builder().network_session(&session).build(),
        };
        view.set_hexpand(true);
        view.set_vexpand(true);
        if let Some(content) = view.user_content_manager() {
            if opener.is_none() && for_bots {
                content.add_script(&UserScript::new(
                    CONSOLE_JS,
                    UserContentInjectedFrames::TopFrame,
                    UserScriptInjectionTime::Start,
                    &[],
                    &[],
                ));
            }
            // (Emission's own world registered: WebKitGTK keeps it, and what's set in it, from one call to the next)
            content.add_script(&UserScript::for_world(
                "",
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                "emission",
                &[],
                &[],
            ));
        }
        if let (Ok(agent), Some(settings)) = (
            std::env::var("EMISSION_USER_AGENT"),
            WebViewExt::settings(&view),
        ) {
            settings.set_user_agent(Some(&agent));
        }
        place.append(&view);
        let me = Rc::new(Self {
            view: RefCell::new(Some(view.clone())),
            failure: RefCell::new(None),
        });
        let weak = Rc::downgrade(&me);
        view.connect_load_failed(move |view, _event, url, error| {
            let Some(me) = weak.upgrade() else {
                return false;
            };
            if error.matches(webkit6::NetworkError::Cancelled)
                || error.matches(webkit6::PolicyError::FrameLoadInterruptedByPolicyChange)
            {
                return false; // (a load stopped, or handed to a download: no failure)
            }
            *me.failure.borrow_mut() = Some(url.to_string());
            view.load_alternate_html(&failure_page(url, error.message()), url, None);
            true
        });
        me.listen(&view, events);
        me
    }

    /// What the page asks (a page of its own, to close, a dialog, a sign-in, files) told to events.
    fn listen(self: &Rc<Self>, view: &WebView, events: Rc<dyn PageEvents>) {
        let ev = Rc::clone(&events);
        view.connect_create(move |v, _| ev.opened(v.clone()).and_then(|p| p.view()).map(|v| v.upcast()));
        let (ev, weak) = (Rc::clone(&events), Rc::downgrade(self));
        view.connect_close(move |_| {
            if let Some(me) = weak.upgrade() {
                let ev = Rc::clone(&ev);
                glib::idle_add_local_once(move || ev.closed(&me));
            }
        });
        let (ev, weak) = (Rc::clone(&events), Rc::downgrade(self));
        view.connect_script_dialog(move |_, dialog| {
            use webkit6::ScriptDialogType as T;
            let Some(me) = weak.upgrade() else { return false };
            let kind = match dialog.dialog_type() {
                T::Confirm | T::BeforeUnloadConfirm => DialogKind::Confirm,
                T::Prompt => DialogKind::Prompt,
                _ => DialogKind::Alert,
            };
            let message = dialog.message().map(|m| m.to_string()).unwrap_or_default();
            let default = if kind == DialogKind::Prompt {
                dialog.prompt_get_default_text().map(|m| m.to_string()).unwrap_or_default()
            } else {
                String::new()
            };
            let held = dialog.clone();
            ev.dialog(
                &me,
                kind,
                message,
                default,
                Box::new(move |answer| {
                    match answer {
                        DialogAnswer::Confirm(ok) => held.confirm_set_confirmed(ok),
                        DialogAnswer::Prompt(Some(text)) => held.prompt_set_text(&text),
                        DialogAnswer::Alert | DialogAnswer::Prompt(None) => {}
                    }
                    held.close();
                }),
            );
            true
        });
        let (ev, weak) = (Rc::clone(&events), Rc::downgrade(self));
        view.connect_load_changed(move |_, event| {
            // (committed: another document in its place, a sign-in for it already answered)
            if event == webkit6::LoadEvent::Committed
                && let Some(me) = weak.upgrade()
            {
                ev.moved_on(&me);
            }
        });
        let (ev, weak) = (Rc::clone(&events), Rc::downgrade(self));
        view.connect_authenticate(move |_, request| {
            use webkit6::AuthenticationScheme as S;
            let Some(me) = weak.upgrade() else { return false };
            if request.is_for_proxy() || !matches!(request.scheme(), S::HttpBasic | S::HttpDigest | S::Default) {
                return false;
            }
            let asked = SignIn {
                host: request.host().map(|h| h.to_string()).unwrap_or_default(),
                realm: request.realm().map(|r| r.to_string()).unwrap_or_default(),
                failed_before: request.is_retry(),
            };
            let held = request.clone();
            ev.sign_in(
                &me,
                asked,
                Box::new(move |got| match got {
                    Some((user, password)) => held.authenticate(Some(&webkit6::Credential::new(
                        &user,
                        &password,
                        webkit6::CredentialPersistence::ForSession,
                    ))),
                    None => held.cancel(),
                }),
            );
            true
        });
        let weak = Rc::downgrade(self);
        view.connect_run_file_chooser(move |_, request| {
            let Some(me) = weak.upgrade() else { return false };
            let asked = Files {
                multiple: request.selects_multiple(),
                folders: false,
            };
            let held = request.clone();
            events.files(
                &me,
                asked,
                Box::new(move |paths| match paths.filter(|p| !p.is_empty()) {
                    Some(paths) => {
                        let names: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                        let names: Vec<&str> = names.iter().map(String::as_str).collect();
                        held.select_files(if held.selects_multiple() { &names } else { &names[..1] });
                    }
                    None => held.cancel(),
                }),
            );
            true
        });
    }

    pub fn view(&self) -> Option<WebView> {
        self.view.borrow().clone()
    }

    pub fn stop(&self) {
        if let Some(v) = self.view() {
            v.stop_loading();
        }
    }

    pub fn focus(&self) {
        if let Some(v) = self.view() {
            v.grab_focus();
        }
    }

    pub fn progress(&self) -> f64 {
        self.view().map_or(0.0, |v| v.estimated_load_progress())
    }

    /// Its tab's closed: its view out of its place, once the main loop's idle (what closes it may be its own
    /// signal's handler); WebKit ends its web process once no other page shares it.
    pub fn close(&self) {
        let Some(view) = self.view.borrow_mut().take() else {
            return;
        };
        glib::idle_add_local_once(move || {
            if let Some(parent) = view.parent().and_downcast::<gtk::Box>() {
                parent.remove(&view);
            }
        });
    }

    /// (x, y) on the page as a point of the X screen, or None where there's no X display of Emission's own.
    fn screen(&self, x: f64, y: f64) -> Option<(i32, i32)> {
        let view = self.view()?;
        let xt = XTest::get()?;
        let root = view.root()?;
        let p = view.compute_point(&root, &gtk::graphene::Point::new(x as f32, y as f32))?;
        let (tx, ty) = root.surface_transform();
        let xid = root.surface().and_downcast::<gdk4_x11::X11Surface>()?.xid();
        let (ox, oy) = xt.origin(xid);
        Some((
            (f64::from(ox) + tx + f64::from(p.x())) as i32,
            (f64::from(oy) + ty + f64::from(p.y())) as i32,
        ))
    }

    fn no_display(what: &str) -> String {
        format!(
            "{what} need Emission's own display: a Bot's Emission has one, a window on someone's desktop doesn't"
        )
    }
}

impl Web for Page {
    fn run_js(&self, code: String, page: bool) -> Fut<Result<String, String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        let body = format!("return JSON.stringify(await (async () => {{ {code}\n}})() ?? null);");
        let (tx, rx) = futures_channel_once();
        view.call_async_javascript_function(
            &body,
            None,
            if page { None } else { Some("emission") },
            None,
            None::<&gtk::gio::Cancellable>,
            move |got| {
                let _ = tx.send(match got {
                    Ok(v) if !v.is_undefined() => Ok(v.to_str().to_string()),
                    Ok(_) => Ok("null".into()),
                    Err(e) => Err(e.message().to_string()),
                });
            },
        );
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
    }

    fn alive(&self) -> bool {
        self.view.borrow().is_some()
    }

    fn state(&self) -> PageState {
        let Some(v) = self.view() else {
            return PageState::default();
        };
        PageState {
            url: v.uri().map(|s| s.to_string()).unwrap_or_default(),
            title: v.title().map(|s| s.to_string()).unwrap_or_default(),
            loading: v.is_loading(),
            can_back: v.can_go_back(),
            can_forward: v.can_go_forward(),
        }
    }

    fn load(&self, url: &str) {
        if let Some(v) = self.view() {
            *self.failure.borrow_mut() = None;
            v.load_uri(url);
        }
    }

    fn back(&self) {
        if let Some(v) = self.view() {
            v.go_back();
        }
    }

    fn forward(&self) {
        if let Some(v) = self.view() {
            v.go_forward();
        }
    }

    fn reload(&self) {
        if let Some(v) = self.view() {
            v.reload();
        }
    }

    fn snapshot(&self) -> Fut<Result<Picture, String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        let (tx, rx) = futures_channel_once();
        view.snapshot(
            webkit6::SnapshotRegion::Visible,
            webkit6::SnapshotOptions::NONE,
            None::<&gtk::gio::Cancellable>,
            move |got| {
                let _ = tx.send(got.map_err(|e| e.message().to_string()).map(|texture| {
                    let mut loader = gdk::TextureDownloader::new(&texture);
                    loader.set_format(gdk::MemoryFormat::R8g8b8a8);
                    let (bytes, stride) = loader.download_bytes();
                    let (w, h) = (texture.width() as u32, texture.height() as u32);
                    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                    for row in bytes.chunks(stride).take(h as usize) {
                        rgba.extend_from_slice(&row[..(w * 4) as usize]);
                    }
                    Picture {
                        width: w,
                        height: h,
                        rgba,
                    }
                }));
            },
        );
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("its tab's closed".into())) })
    }

    fn pdf(&self, path: PathBuf) -> Fut<Result<(), String>> {
        let Some(view) = self.view() else {
            return Box::pin(async { Err("its tab's closed".to_string()) });
        };
        let op = webkit6::PrintOperation::new(&view);
        let settings = gtk::PrintSettings::new();
        // (the file printer's name, as GTK has it here)
        settings.set_printer(&glib::dgettext(Some("gtk40"), "Print to File"));
        settings.set(gtk::PRINT_SETTINGS_OUTPUT_FILE_FORMAT, Some("pdf"));
        settings.set(
            gtk::PRINT_SETTINGS_OUTPUT_URI,
            glib::filename_to_uri(&path, None).ok().as_deref(),
        );
        op.set_print_settings(&settings);
        let (tx, rx) = futures_channel_once();
        let why: Rc<RefCell<Option<String>>> = Rc::default();
        {
            let why = Rc::clone(&why);
            op.connect_failed(move |_, error| {
                *why.borrow_mut() = Some(error.message().to_string())
            });
        }
        let tx = RefCell::new(Some(tx));
        op.connect_finished(move |_| {
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(why.borrow_mut().take().map_or(Ok(()), Err));
            }
        });
        op.print();
        Box::pin(async move {
            let _keep = op;
            rx.await
                .unwrap_or_else(|_| Err("the page went before its PDF was written".into()))
        })
    }

    fn move_to(&self, x: f64, y: f64) {
        if let (Some(at), Some(xt)) = (self.screen(x, y), XTest::get()) {
            xt.motion(at.0, at.1);
        }
    }

    fn click(
        &self,
        x: f64,
        y: f64,
        button: &str,
        count: u32,
        mods: &[String],
        press_ms: Option<u64>,
    ) {
        let (Some(at), Some(xt)) = (self.screen(x, y), XTest::get()) else {
            return;
        };
        xt.motion(at.0, at.1);
        let _held = xt.hold(mods);
        let n = if button == "middle" { 2 } else { 1 };
        match press_ms {
            Some(ms) => {
                xt.button_state(n, true);
                std::thread::sleep(std::time::Duration::from_millis(ms.min(5000)));
                xt.button_state(n, false);
            }
            None => (0..count.max(1)).for_each(|_| xt.button(n)),
        }
    }

    fn drag(&self, path: &[(f64, f64)]) {
        let Some(xt) = XTest::get() else { return };
        let Some(at) = path
            .iter()
            .map(|(x, y)| self.screen(*x, *y))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        xt.motion(at[0].0, at[0].1);
        xt.button_state(1, true);
        for p in &at[1..] {
            xt.motion(p.0, p.1);
        }
        xt.button_state(1, false);
    }

    fn key(&self, name: &str, mods: &[String]) -> Result<(), String> {
        let xt = XTest::get()
            .filter(|_| self.screen(0.0, 0.0).is_some())
            .ok_or_else(|| Self::no_display("real keys"))?;
        self.focus();
        let _held = xt.hold(mods);
        let x_name = match name {
            "Enter" => "Return",
            "Backspace" => "BackSpace",
            "PageUp" => "Prior",
            "PageDown" => "Next",
            "Space" => "space",
            other => other,
        };
        xt.key(x_name)
    }

    fn type_char(&self, ch: char) -> bool {
        let Some(xt) = XTest::get().filter(|_| self.screen(0.0, 0.0).is_some()) else {
            return false;
        };
        if ch == '\n' {
            return self.key("Enter", &[]).is_ok();
        }
        let Some(shift) = xt.shifted(ch) else {
            return false;
        };
        self.focus();
        let shifted = ["shift".to_string()];
        let _held = xt.hold(if shift { &shifted[..] } else { &[] });
        xt.key(&ch.to_string()).is_ok()
    }

    fn wheel(&self, x: f64, y: f64, dx: i64, dy: i64) -> Result<(), String> {
        let at = self
            .screen(x, y)
            .ok_or_else(|| Self::no_display("a real wheel"))?;
        let xt = XTest::get().ok_or_else(|| Self::no_display("a real wheel"))?;
        xt.motion(at.0, at.1);
        for (amount, back, on) in [(dy, 4, 5), (dx, 6, 7)] {
            // (X's wheel: buttons 4 up, 5 down, 6 left, 7 right; a turn's about 80 pixels)
            let turns = ((amount.abs() as f64 / 80.0).round() as i64)
                .max(i64::from(amount != 0))
                .min(40);
            for _ in 0..turns {
                xt.button(if amount > 0 { on } else { back });
            }
        }
        Ok(())
    }
}

/// A one-shot channel whose receiver is a future (futures' oneshot, through tokio's).
fn futures_channel_once<T>() -> (
    tokio::sync::oneshot::Sender<T>,
    tokio::sync::oneshot::Receiver<T>,
) {
    tokio::sync::oneshot::channel()
}

pub fn is_pdf_path(path: &Path) -> bool {
    client_core::emission::address::is_pdf(path)
}

pub fn set_proxy(profile: &str, port: Option<u16>) -> Result<(), String> {
    use webkit6::{NetworkProxyMode, NetworkProxySettings};
    SESSIONS.with(|s| {
        let sessions = s.borrow();
        let net = sessions.get(profile).ok_or("No active browser session")?;
        if let Some(port) = port {
            let settings = NetworkProxySettings::new(Some(&format!("socks5://127.0.0.1:{port}")), &[]);
            net.set_proxy_settings(NetworkProxyMode::Custom, Some(&settings));
        } else {
            net.set_proxy_settings(NetworkProxyMode::Default, None)
        }
        Ok(())
    })
}
