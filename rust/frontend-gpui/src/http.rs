//! GPUI's HTTP client: what its images from the web (a reply's Markdown image) are fetched with. Without one GPUI
//! logs every such image as "No HttpClient available" and draws nothing. GET only; at most a few at once (a reply
//! with many pictures doesn't start a thread for each); a minute at most each; only addresses on the web, never this
//! machine's or its network's, redirects too (client_core::links::web_image_ok).

use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use futures::future::BoxFuture;
use gpui::http_client::{self, AsyncBody, HttpClient, Response, Url, http::HeaderValue};

/// The most a fetched image may be (gpui's own cap for one).
const MOST_BYTES: u64 = 32 * 1024 * 1024;
/// Fetches at once.
const WORKERS: usize = 4;
/// Redirects followed, each checked.
const REDIRECTS: usize = 5;

type Job = (String, futures::channel::oneshot::Sender<anyhow::Result<Response<AsyncBody>>>);

pub struct Client {
    jobs: Mutex<mpsc::Sender<Job>>,
}

impl Client {
    pub fn new() -> Arc<Self> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..WORKERS {
            let (agent, rx) = (agent.clone(), Arc::clone(&rx));
            let _ = std::thread::Builder::new().name(format!("http-{n}")).spawn(move || {
                loop {
                    let job = rx.lock().map(|rx| rx.recv());
                    let Ok(Ok((uri, done))) = job else { return };
                    let _ = done.send(fetch(&agent, uri));
                }
            });
        }
        Arc::new(Self { jobs: Mutex::new(tx) })
    }
}

/// uri fetched, its redirects followed while each stays on the web.
fn fetch(agent: &ureq::Agent, mut uri: String) -> anyhow::Result<Response<AsyncBody>> {
    for _ in 0..=REDIRECTS {
        anyhow::ensure!(client_core::links::web_image_ok(&uri), "not fetched: {uri} isn't an address on the web");
        let mut got = agent.get(&uri).call()?;
        let status = got.status().as_u16();
        if (300..400).contains(&status)
            && let Some(next) = got.headers().get("location").and_then(|v| v.to_str().ok())
        {
            uri = Url::parse(&uri).and_then(|base| base.join(next)).map(|u| u.to_string())?;
            continue;
        }
        let bytes = got.body_mut().with_config().limit(MOST_BYTES).read_to_vec()?;
        return Ok(Response::builder().status(status).body(AsyncBody::from(bytes))?);
    }
    anyhow::bail!("too many redirects")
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
