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
    control::{Fut, PageState, Picture, Web},
    page::{CONSOLE_JS, failure_page},
    profiles::{blocks_tracking, data_home},
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;
use webkit6::{
    NetworkSession, UserContentInjectedFrames, UserScript, UserScriptInjectionTime, WebView,
    prelude::*,
};

use super::xtest::XTest;

thread_local! {
    static SESSIONS: RefCell<HashMap<String, NetworkSession>> = RefCell::new(HashMap::new());
}

/// Where a profile's data is.
pub fn folder(profile: &str) -> PathBuf {
    data_home().join("profiles").join(profile)
}

/// profile's network session (its cookies, logins and cache), made once in this process.
pub fn session(profile: &str, downloads: impl Fn(&NetworkSession) + 'static) -> NetworkSession {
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
                downloads(&net);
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

pub fn forget_session(profile: &str) -> Option<NetworkSession> {
    SESSIONS.with(|s| s.borrow_mut().remove(profile))
}

pub struct GtkWeb {
    pub view: RefCell<Option<WebView>>,
    /// The address a load failed at (not where its tab's been: history leaves it out).
    pub failure: RefCell<Option<String>>,
}

impl GtkWeb {
    /// A page in place, on profile's session (opener: the view that opened it in a window of its own, whose session
    /// and window.opener it has).
    pub fn new(
        place: &gtk::Box,
        session: &NetworkSession,
        opener: Option<&WebView>,
        for_bots: bool,
    ) -> Rc<Self> {
        let view = match opener {
            Some(opener) => glib::Object::builder::<WebView>()
                .property("related-view", opener)
                .build(),
            None => WebView::builder().network_session(session).build(),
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
        me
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

impl Web for GtkWeb {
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
