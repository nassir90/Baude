//! WebKitGTK has the authenticated response already. Divert that download
//! into a private file and let the bundled viewer read it in its own tab.
use client_core::copy::say;
use gtk3::{
    gio::{self, prelude::*},
    glib,
    prelude::WidgetExt,
};
use include_dir::{Dir, include_dir};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};
use webkit2gtk::{
    DownloadExt, PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecision,
    ResponsePolicyDecisionExt, SecurityManagerExt, URIRequestExt, URIResponseExt, URISchemeRequest,
    URISchemeRequestExt, WebContextExt, WebResourceExt, WebView, WebViewExt,
};

static ASSETS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../vendor/pdfjs");
const SCHEME: &str = "emission-pdf";
const ROOT: &str = "emission-pdf://viewer/";
const VIEWER: &str = "emission-pdf://viewer/web/viewer.html";

struct Document {
    url: String,
    name: String,
    route: String,
    folder: tempfile::TempDir,
    claimed: Cell<bool>,
    waiting: RefCell<Vec<URISchemeRequest>>,
    result: Cell<Option<bool>>,
}
impl Document {
    fn new(url: String, name: &str) -> std::io::Result<Self> {
        let folder = tempfile::Builder::new().prefix("emission-pdf-").tempdir()?;
        let original = name.to_owned();
        let name = client_core::emission::address::pdf_component(name);
        Ok(Self {
            name: original,
            route: format!("doc/{}/{name}", glib::uuid_string_random()),
            url,
            folder,
            claimed: Cell::new(false),
            waiting: Default::default(),
            result: Cell::new(None),
        })
    }
    fn path(&self) -> PathBuf {
        self.folder.path().join("document.pdf")
    }
    fn html(&self) -> String {
        let options = serde_json::json!({
            "defaultUrl":format!("{ROOT}{}",self.route),
            "disableHistory":true, "disablePreferences":true, "enableScripting":false,
            "disableRange":true, "disableStream":true, "localeProperties":{"lang":"en-US"}
        });
        let head = format!(
            r#"<head><script>document.addEventListener("webviewerloaded",()=>{{
            for(const [key,value] of Object.entries({options})) PDFViewerApplicationOptions.set(key,value);
        }});</script>"#
        );
        let viewer = include_str!("../../../../vendor/pdfjs/web/viewer.html");
        viewer.replacen("<head>", &head, 1)
    }
    fn finish(&self, ok: bool) {
        if self.result.get().is_some() {
            return;
        }
        self.result.set(Some(ok));
        let queued = self.waiting.take();
        for r in queued {
            self.answer(&r);
        }
    }
    fn answer(&self, r: &URISchemeRequest) {
        match self.result.get() {
            None => self.waiting.borrow_mut().push(r.clone()),
            Some(false) => missing(r),
            Some(true) => match gio::File::for_path(self.path()).read(None::<&gio::Cancellable>) {
                Ok(stream) => r.finish(&stream, -1, Some("application/pdf")),
                Err(mut e) => r.finish_error(&mut e),
            },
        }
    }
}
impl Drop for Document {
    fn drop(&mut self) {
        self.finish(false);
    }
}

type Completed = dyn Fn(String, Option<PathBuf>, bool);
struct Tab {
    view: glib::WeakRef<WebView>,
    document: RefCell<Option<Rc<Document>>>,
    interrupted: Cell<bool>,
    completed: Box<Completed>,
}

impl Tab {
    fn current(&self) -> Option<Rc<Document>> {
        self.document.borrow().clone()
    }
}

// WebKit routes download and scheme events through the shared profile.
// Only a live tab with the same WebView may answer either event.
thread_local! {
    static TABS: RefCell<Vec<Weak<Tab>>> = const {RefCell::new(Vec::new())};
}
fn tab_for(view: &WebView) -> Option<Rc<Tab>> {
    TABS.with_borrow(|tabs| {
        tabs.iter()
            .filter_map(Weak::upgrade)
            .find(|t| t.view.upgrade().as_ref() == Some(view))
    })
}
fn missing(r: &URISchemeRequest) {
    r.finish_error(&mut glib::Error::new(
        gio::IOErrorEnum::NotFound,
        &say("emission.pdf_unavailable", &[]),
    ))
}
fn serve(r: &URISchemeRequest) {
    let Some(uri) = r.uri() else {
        return missing(r);
    };
    let Some(path) = uri.strip_prefix(ROOT) else {
        return missing(r);
    };
    if path.starts_with("doc/") {
        let doc = r
            .web_view()
            .and_then(|v| tab_for(&v))
            .and_then(|t| t.current());
        return match doc.filter(|d| d.route == path) {
            Some(d) => d.answer(r),
            None => missing(r),
        };
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let Some(file) = ASSETS.get_file(path) else {
        return missing(r);
    };
    let mime = match path.rsplit('.').next().unwrap_or_default() {
        "js" | "mjs" => "text/javascript",
        "html" => "text/html",
        "css" => "text/css",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "gif" => "image/gif",
        "ftl" => "text/plain",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    };
    let bytes = glib::Bytes::from_static(file.contents());
    r.finish(
        &gio::MemoryInputStream::from_bytes(&bytes),
        bytes.len() as i64,
        Some(mime),
    );
}
fn download(_: &webkit2gtk::WebContext, d: &webkit2gtk::Download) {
    let Some(tab) = d.web_view().and_then(|v| tab_for(&v)) else {
        return;
    };
    let Some(url) = d.request().and_then(|r| r.uri()) else {
        return;
    };
    let doc = tab
        .document
        .borrow()
        .clone()
        .filter(|doc| doc.url == url.as_str() && !doc.claimed.replace(true));
    let target = doc.as_ref().map(|doc| doc.path());
    d.connect_decide_destination(move |d, name| {
        let path = target.clone().unwrap_or_else(|| super::download_path(name));
        // Use the native filename, as Wry does for WebKitGTK.
        d.set_destination(&path.to_string_lossy());
        true
    });
    let failed = Rc::new(Cell::new(false));
    let flag = failed.clone();
    d.connect_failed(move |_, _| flag.set(true));
    d.connect_finished(move |d| {
        let ok = !failed.get();
        if let Some(doc) = &doc {
            doc.finish(ok);
            return;
        }
        let path = d.destination().and_then(|name| {
            if name.starts_with("file:") {
                gio::File::for_uri(&name).path()
            } else {
                Some(PathBuf::from(name.as_str()))
            }
        });
        (tab.completed)(url.to_string(), path, ok);
    });
}
pub(super) fn install(view: &WebView, completed: impl Fn(String, Option<PathBuf>, bool) + 'static) {
    let Some(ctx) = view.context() else { return };
    let Some(security) = ctx.security_manager() else {
        return;
    };
    if !security.uri_scheme_is_secure(SCHEME) {
        ctx.register_uri_scheme(SCHEME, serve);
        security.register_uri_scheme_as_secure(SCHEME);
        security.register_uri_scheme_as_cors_enabled(SCHEME);
        ctx.connect_download_started(download);
    }
    let tab = Rc::new(Tab {
        view: view.downgrade(),
        document: Default::default(),
        interrupted: Cell::new(false),
        completed: Box::new(completed),
    });
    TABS.with_borrow_mut(|tabs| {
        tabs.retain(|t| t.strong_count() > 0);
        tabs.push(Rc::downgrade(&tab));
    });
    let state = tab.clone();
    view.connect_destroy(move |_| {
        if let Some(doc) = state.document.take() {
            doc.finish(false);
        }
    });
    let state = tab.clone();
    view.connect_load_changed(move |view, event| {
        if event == webkit2gtk::LoadEvent::Committed && !showing(view) {
            state.document.take();
            state.interrupted.set(false);
        }
    });
    let state = tab.clone();
    view.connect_decide_policy(move |view, decision, kind| {
        // WebKit reloading alternate HTML otherwise adds a history entry.
        if kind == PolicyDecisionType::NavigationAction && showing(view) {
            use webkit2gtk::{
                NavigationPolicyDecision, NavigationPolicyDecisionExt, NavigationType,
            };
            if let Some(action) = decision
                .downcast_ref::<NavigationPolicyDecision>()
                .and_then(|p| p.navigation_action())
                && action.navigation_type() == NavigationType::Reload
                && let Some(url) = action.request().and_then(|r| r.uri())
                && view.uri().as_deref() == Some(url.as_str())
                && let Some(previous) = state.current()
            {
                let Ok(next) = Document::new(url.to_string(), &previous.name) else {
                    return false;
                };
                let js = format!("PDFViewerApplication.open({{url:'{ROOT}{}'}})", next.route);
                decision.ignore();
                state.document.replace(Some(Rc::new(next)));
                if view.download_uri(&url).is_none() {
                    if let Some(doc) = state.document.borrow().clone() {
                        doc.finish(false);
                    }
                }
                view.evaluate_javascript(&js, None, None, None::<&gio::Cancellable>, |_| {});
                return true;
            }
        }
        if kind != PolicyDecisionType::Response {
            return false;
        }
        let Some(policy) = decision.downcast_ref::<ResponsePolicyDecision>() else {
            return false;
        };
        if !policy.is_main_frame_main_resource() {
            return false;
        }
        let Some(response) = policy.response() else {
            return false;
        };
        let Some(url) = response.uri() else {
            return false;
        };
        let name = response
            .suggested_filename()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                url.split(['?', '#'])
                    .next()
                    .unwrap_or("")
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .to_string()
            });
        if !client_core::emission::address::pdf_response(
            response.mime_type().as_deref().unwrap_or(""),
            &name,
        ) {
            return false;
        }
        let Ok(doc) = Document::new(url.to_string(), &name) else {
            decision.ignore();
            (state.completed)(url.to_string(), None, false);
            return true;
        };
        state.document.replace(Some(Rc::new(doc)));
        state.interrupted.set(true);
        decision.download();
        true
    });
    view.connect_load_failed(move |view, _, url, error| {
        if !error.matches(webkit2gtk::PolicyError::FrameLoadInterruptedByPolicyChange) {
            return false;
        }
        let Some(doc) = tab.document.borrow().clone().filter(|d| d.url == url) else {
            return false;
        };
        if !tab.interrupted.replace(false) {
            return false;
        }
        view.load_alternate_html(&doc.html(), url, Some(VIEWER));
        true
    });
}

pub(super) fn showing(view: &WebView) -> bool {
    view.main_resource()
        .and_then(|r| r.uri())
        .is_some_and(|s| s.starts_with(ROOT))
}

pub(super) fn text_script(cap: i64) -> String {
    r#"const app=window.PDFViewerApplication, limit=CAP;
    if (!app) return null;
    await app.initializedPromise;
    for(let i=0;i<100 && !app.pdfDocument;i++) await new Promise(r=>setTimeout(r,100));
    const doc=app.pdfDocument;
    if(!doc) return "The PDF hasn't loaded.";
    let out='';
    for(let p=1;p<=doc.numPages;p++){
        const items=(await (await doc.getPage(p)).getTextContent()).items;
        out+=(p>1?'\n\n':'')+'[Page '+p+' of '+doc.numPages+']\n'+items.map(i=>(i.str||'')+(i.hasEOL?'\n':'')).join('');
        if(out.length>limit)return out.slice(0,limit)+'\n(… cut short at page '+p+')';
    }
    return out;"#.replace("CAP",&cap.max(0).to_string())
}
