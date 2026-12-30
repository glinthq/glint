//! GPUI's HTTP client: what loads an `https://` image of a Markdown preview or an
//! extension's page. Nothing else asks it for anything: a picture in text that somebody
//! else wrote, such as an agent's reply, is a link (`glint_ui::markdown`).
//!
//! It is built on the workspace's `ureq` with the system's trusted certificates,
//! as the updater is. Each request runs on a thread of its own, so a slow server
//! holds no executor thread, and the future GPUI awaits is woken when it is done.
//! No tokio.

use std::future::Future;
use std::io::Read as _;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use gpui_kit::http_client::http::HeaderValue;
use gpui_kit::http_client::{AsyncBody, HttpClient, Request, Response, Url};

/// The most an image download may be.
pub const MAX_BODY: u64 = 20 * 1024 * 1024;

/// GPUI's HTTP client (see the module docs).
pub struct Client {
    agent: ureq::Agent,
    user_agent: HeaderValue,
}

impl Client {
    /// A client that identifies itself as Glint.
    pub fn new() -> Self {
        use ureq::tls::{RootCerts, TlsConfig};
        let user_agent = format!("Glint/{}", env!("CARGO_PKG_VERSION"));
        let agent = ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .user_agent(user_agent.as_str())
            .timeout_resolve(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            // A status is an answer, not an error: GPUI reads it.
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            agent,
            user_agent: HeaderValue::from_str(&user_agent)
                .unwrap_or_else(|_| HeaderValue::from_static("Glint")),
        }
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

/// Runs `request` with `agent`: a GET of its URI, the body read up to [`MAX_BODY`].
fn fetch(agent: &ureq::Agent, request: &Request<AsyncBody>) -> anyhow::Result<Response<AsyncBody>> {
    if request.method() != gpui_kit::http_client::Method::GET {
        anyhow::bail!("only GET requests are made, not {}", request.method());
    }
    let uri = request.uri().to_string();
    let mut response = agent
        .get(&uri)
        .call()
        .map_err(|error| anyhow::anyhow!("{uri}: {error}"))?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|error| anyhow::anyhow!("{uri}: {error}"))?;
    let mut builder = Response::builder().status(status);
    if let Some(kind) = response.headers().get("content-type")
        && let Ok(kind) = kind.to_str()
    {
        builder = builder.header("content-type", kind);
    }
    Ok(builder.body(AsyncBody::from(body))?)
}

/// What a request's thread hands back, and who waits for it.
struct Slot<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

/// A value another thread is producing.
struct Pending<T>(Arc<Mutex<Slot<T>>>);

impl<T> Future for Pending<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match slot.value.take() {
            Some(value) => Poll::Ready(value),
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Response<AsyncBody>>> + Send + 'static>> {
        let slot = Arc::new(Mutex::new(Slot {
            value: None,
            waker: None,
        }));
        let agent = self.agent.clone();
        let done = slot.clone();
        let spawned = std::thread::Builder::new()
            .name("glint-http".into())
            .spawn(move || {
                let result = fetch(&agent, &request);
                let mut slot = done.lock().unwrap_or_else(|e| e.into_inner());
                slot.value = Some(result);
                if let Some(waker) = slot.waker.take() {
                    waker.wake();
                }
            });
        if let Err(error) = spawned {
            return Box::pin(
                async move { Err(anyhow::anyhow!("no thread for the request: {error}")) },
            );
        }
        Box::pin(Pending(slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;

    /// A server on 127.0.0.1 that answers one request with `status` and `body`.
    fn serve_once(status: &'static str, body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            // The request line and headers, up to the empty line.
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let mut stream = reader.into_inner();
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: image/png\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            ).ok();
            stream.write_all(body).ok();
        });
        format!("http://{address}/badge.png")
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        struct Thread(std::thread::Thread);
        impl std::task::Wake for Thread {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Thread(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
            std::thread::park_timeout(Duration::from_millis(50));
        }
    }

    /// The body of a response this client made: always in memory.
    fn body_of(response: Response<AsyncBody>) -> Vec<u8> {
        use gpui_kit::http_client::Inner;
        match response.into_body().0 {
            Inner::Bytes(cursor) => cursor.into_inner().to_vec(),
            Inner::Empty | Inner::AsyncReader(_) => Vec::new(),
        }
    }

    /// A picture comes with its type, a status is an answer that GPUI reads and not a broken
    /// connection, and where nobody listens there is an error.
    #[test]
    fn a_fetch_gives_the_answer_or_an_error() {
        let get = |url: &str| block_on(Client::new().get(url, AsyncBody::empty(), true));
        for (status, code, body) in [
            ("200 OK", 200, &b"\x89PNG"[..]),
            ("404 Not Found", 404, &b""[..]),
        ] {
            let answer = get(&serve_once(status, body)).expect(status);
            assert_eq!(answer.status().as_u16(), code);
            let kind = answer
                .headers()
                .get("content-type")
                .and_then(|kind| kind.to_str().ok());
            assert_eq!(kind, Some("image/png"), "{status}");
            assert_eq!(body_of(answer), body, "{status}");
        }
        // Nobody listens on the port a closed listener had.
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("port")
            .port();
        let answer = get(&format!("http://127.0.0.1:{port}/x.png"));
        assert!(answer.is_err(), "nobody listens there");
    }
}
