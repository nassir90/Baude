//! GPUI's HTTP client: what its images from the web (a reply's Markdown image) are fetched with. Without one GPUI
//! logs every such image as "No HttpClient available" and draws nothing. GET only; at most a few at once (a reply
//! with many pictures doesn't start a thread for each); fetched as client-core fetches them (links::fetch_web_image: a
//! minute at most, only addresses on the web, never this machine's or its network's, redirects and what names resolve
//! to too).

use std::sync::{Arc, Mutex, mpsc};

use futures::future::BoxFuture;
use gpui::http_client::{self, AsyncBody, HttpClient, Response, Url, http::HeaderValue};

/// Fetches at once.
const WORKERS: usize = 4;

type Job = (String, futures::channel::oneshot::Sender<anyhow::Result<Response<AsyncBody>>>);

pub struct Client {
    jobs: Mutex<mpsc::Sender<Job>>,
}

impl Client {
    pub fn new() -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..WORKERS {
            let rx = Arc::clone(&rx);
            let _ = std::thread::Builder::new().name(format!("http-{n}")).spawn(move || {
                loop {
                    let job = rx.lock().map(|rx| rx.recv());
                    let Ok(Ok((uri, done))) = job else { return };
                    let _ = done.send(fetch(uri));
                }
            });
        }
        Arc::new(Self { jobs: Mutex::new(tx) })
    }
}

/// uri fetched as client-core fetches a web picture (links::fetch_web_image: every redirect checked, the name resolved
/// and refused if any address it resolves to is this machine's or its network's), as GTK's is.
fn fetch(uri: String) -> anyhow::Result<Response<AsyncBody>> {
    let bytes = client_core::links::fetch_web_image(&uri).map_err(|e| anyhow::anyhow!(e))?;
    Ok(Response::builder().status(200).body(AsyncBody::from(bytes))?)
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, req: http_client::Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let (done, rx) = futures::channel::oneshot::channel();
        if req.method() != http_client::Method::GET {
            let _ = done.send(Err(anyhow::anyhow!("only GET is fetched here, not {}", req.method())));
        } else if let Ok(jobs) = self.jobs.lock() {
            let _ = jobs.send((req.uri().to_string(), done));
        }
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err(anyhow::anyhow!("the fetch went"))) })
    }
}
