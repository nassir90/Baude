//! GPUI's HTTP client: what its images from the web (a reply's Markdown image, a link's picture) are fetched with.
//! Without one GPUI logs every such image as "No HttpClient available" and draws nothing. GET only, on a thread of
//! its own per request (ureq, as client-core's other web reads).

use std::sync::Arc;

use futures::future::BoxFuture;
use gpui::http_client::{self, AsyncBody, HttpClient, Response, Url, http::HeaderValue};

/// The most a fetched image may be: anything larger isn't read.
const MOST_BYTES: u64 = 32 * 1024 * 1024;

pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { agent: ureq::Agent::new_with_defaults() })
    }
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, req: http_client::Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let (agent, method, uri) = (self.agent.clone(), req.method().clone(), req.uri().to_string());
        std::thread::spawn(move || {
            let fetched = (|| -> anyhow::Result<Response<AsyncBody>> {
                anyhow::ensure!(method == http_client::Method::GET, "only GET is fetched here, not {method}");
                let mut got = agent.get(&uri).call()?;
                let status = got.status().as_u16();
                let bytes = got.body_mut().with_config().limit(MOST_BYTES).read_to_vec()?;
                Ok(Response::builder().status(status).body(AsyncBody::from(bytes))?)
            })();
            let _ = tx.send(fetched);
        });
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err(anyhow::anyhow!("the fetch's thread went"))) })
    }
}
