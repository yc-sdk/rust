//! Metadata service: endpoint URL and the token request over HTTP/1.1.

use super::Token;
use crate::{Error, Result};
use http_body_util::{BodyExt, Empty};
use hyper::Request;
use hyper_util::rt::TokioIo;
use prost::bytes::Bytes;
use serde::Deserialize;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
use std::time::{Duration, SystemTime};
use tokio::net::TcpStream;

const ATTEMPTS: usize = 5;
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(1);
const FIRST_PAUSE: Duration = Duration::from_millis(100);

pub(crate) const DEFAULT_METADATA_URL: &str =
    "http://169.254.169.254/computeMetadata/v1/instance/service-accounts/default/token";

#[derive(Clone, Debug)]
pub(crate) struct MetadataUrl {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl MetadataUrl {
    /// Accepts only `http://host[:port][/path]`; the port defaults to 80, the path to `/`.
    pub fn parse(url: &str) -> Result<MetadataUrl> {
        let bad = || {
            Error::Config(format!(
                "invalid metadata URL {url:?}: expected http://host[:port][/path]"
            ))
        };
        let rest = url.strip_prefix("http://").ok_or_else(bad)?;
        let (authority, path) = match rest.find('/') {
            Some(i) => rest.split_at(i),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().map_err(|_| bad())?),
            None => (authority, 80),
        };
        if host.is_empty() {
            return Err(bad());
        }
        Ok(MetadataUrl {
            host: host.into(),
            port,
            path: path.into(),
        })
    }
}

/// Why one attempt failed: transient errors are retried, fatal ones are not.
enum Failure {
    Transient(String),
    Fatal(String),
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
}

/// Requests a token from the metadata service: up to 5 attempts, pauses 100/200/400/800 ms
/// after network errors, timeouts (1 s per attempt) and 5xx; 4xx and bad JSON fail at once.
pub(crate) async fn fetch(url: &MetadataUrl) -> Result<Token> {
    let mut pause = FIRST_PAUSE;
    for attempt in 1..=ATTEMPTS {
        let failure = match tokio::time::timeout(ATTEMPT_TIMEOUT, attempt_once(url)).await {
            Ok(Ok(token)) => return Ok(token),
            Ok(Err(f)) => f,
            Err(_) => Failure::Transient("request timed out".into()),
        };
        match failure {
            Failure::Transient(m) if attempt < ATTEMPTS => {
                tracing::debug!(attempt, error = %m, "metadata service request failed, retrying");
                tokio::time::sleep(pause).await;
                pause *= 2;
            }
            Failure::Transient(m) | Failure::Fatal(m) => {
                return Err(Error::Credentials {
                    message: format!("metadata service: {m}"),
                    source: None,
                });
            }
        }
    }
    unreachable!("the last attempt always returns")
}

async fn attempt_once(url: &MetadataUrl) -> std::result::Result<Token, Failure> {
    let transient = |e: &dyn std::fmt::Display| Failure::Transient(e.to_string());
    let stream = TcpStream::connect((url.host.as_str(), url.port))
        .await
        .map_err(|e| transient(&e))?;
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake::<_, Empty<Bytes>>(TokioIo::new(stream))
            .await
            .map_err(|e| transient(&e))?;
    let req = Request::get(url.path.as_str())
        .header("Host", format!("{}:{}", url.host, url.port))
        .header("Metadata-Flavor", "Google")
        .body(Empty::new())
        .map_err(|e| Failure::Fatal(format!("cannot build request: {e}")))?;
    let work = async {
        let resp = sender.send_request(req).await.map_err(|e| transient(&e))?;
        let status = resp.status();
        let body = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| transient(&e))?
            .to_bytes();
        Ok::<_, Failure>((status, body))
    };
    // The connection is driven next to the request, without a spawned task.
    let mut work = pin!(work);
    let mut conn = pin!(conn);
    let mut conn_done = false;
    let (status, body) = poll_fn(|cx| {
        if !conn_done && let Poll::Ready(r) = conn.as_mut().poll(cx) {
            conn_done = true;
            if let Err(e) = r {
                return Poll::Ready(Err(transient(&e)));
            }
        }
        work.as_mut().poll(cx)
    })
    .await?;
    if status.is_server_error() {
        return Err(Failure::Transient(format!("HTTP status {status}")));
    }
    if !status.is_success() {
        return Err(Failure::Fatal(format!("HTTP status {status}")));
    }
    let r: TokenResponse = serde_json::from_slice(&body)
        .map_err(|e| {
        // Not `{e}`: serde repeats a string value in full, and that could be the token.
        Failure::Fatal(format!(
            "invalid token response ({:?} error at line {}, column {})",
            e.classify(),
            e.line(),
            e.column()
        ))
    })?;
    // `expires_in` comes from a user-configurable server: no panic on overflow.
    let expires_at = SystemTime::now()
        .checked_add(Duration::from_secs(r.expires_in))
        .ok_or_else(|| Failure::Fatal("invalid token response: expires_in is too large".into()))?;
    Ok(Token {
        value: r.access_token,
        expires_at,
    })
}

/// A fake metadata server for tests, also used by the default-credentials chain tests.
#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Clone)]
    pub(crate) enum Resp {
        Http(u16, &'static str),
        Hang,
    }

    struct State {
        queue: Mutex<VecDeque<Resp>>,
        count: AtomicUsize,
        last_head: Mutex<String>,
    }

    pub(crate) struct Fake {
        port: u16,
        state: Arc<State>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl Fake {
        /// Answers requests with `responses` in order; an exhausted queue answers 500.
        pub async fn start(responses: Vec<Resp>) -> Fake {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let state = Arc::new(State {
                queue: Mutex::new(responses.into()),
                count: AtomicUsize::new(0),
                last_head: Mutex::new(String::new()),
            });
            let st = state.clone();
            let task = tokio::spawn(async move {
                loop {
                    let (mut sock, _) = listener.accept().await.unwrap();
                    let st = st.clone();
                    tokio::spawn(async move {
                        let mut head = Vec::new();
                        let mut chunk = [0u8; 1024];
                        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                            match sock.read(&mut chunk).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => head.extend_from_slice(&chunk[..n]),
                            }
                        }
                        st.count.fetch_add(1, SeqCst);
                        *st.last_head.lock().unwrap() = String::from_utf8_lossy(&head).into();
                        let resp = st.queue.lock().unwrap().pop_front();
                        match resp.unwrap_or(Resp::Http(500, "")) {
                            Resp::Hang => std::future::pending::<()>().await,
                            Resp::Http(code, body) => {
                                let out = format!(
                                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                );
                                let _ = sock.write_all(out.as_bytes()).await;
                            }
                        }
                    });
                }
            });
            Fake { port, state, task }
        }

        pub fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }

        pub fn count(&self) -> usize {
            self.state.count.load(SeqCst)
        }

        pub fn last_head(&self) -> String {
            self.state.last_head.lock().unwrap().clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn metadata_url_rules() {
        let u = MetadataUrl::parse("http://127.0.0.1:8080/t").unwrap();
        assert_eq!(
            (u.host.as_str(), u.port, u.path.as_str()),
            ("127.0.0.1", 8080, "/t")
        );
        let u = MetadataUrl::parse("http://h").unwrap();
        assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("h", 80, "/"));
        for bad in ["https://h/t", "h/t", "http://:80/t"] {
            assert!(
                matches!(MetadataUrl::parse(bad), Err(Error::Config(_))),
                "{bad}"
            );
        }
        MetadataUrl::parse(DEFAULT_METADATA_URL).unwrap();
    }

    // ---- fetch ----
    use super::test_support::{Fake, Resp};
    use std::time::{Duration, Instant, SystemTime};

    const OK: &str = r#"{"access_token":"m1","expires_in":3600,"token_type":"Bearer"}"#;

    #[tokio::test]
    async fn fetches_token_and_expiry() {
        let f = Fake::start(vec![Resp::Http(200, OK)]).await;
        let t = fetch(&MetadataUrl::parse(&f.url("/tok/path")).unwrap())
            .await
            .unwrap();
        assert_eq!(t.value, "m1");
        let ttl = t
            .expires_at
            .duration_since(SystemTime::now())
            .unwrap()
            .as_secs();
        assert!((3595..=3600).contains(&ttl), "{ttl}");
        let head = f.last_head();
        assert!(head.starts_with("GET /tok/path HTTP/1.1"), "{head}");
        assert!(
            head.to_lowercase().contains("metadata-flavor: google"),
            "{head}"
        );
    }

    #[tokio::test]
    async fn retries_5xx() {
        let f = Fake::start(vec![
            Resp::Http(500, ""),
            Resp::Http(503, ""),
            Resp::Http(200, OK),
        ])
        .await;
        fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
            .await
            .unwrap();
        assert_eq!(f.count(), 3);
    }

    #[tokio::test]
    async fn gives_up_after_five() {
        let f = Fake::start(vec![Resp::Http(500, ""); 5]).await;
        let e = fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Credentials { .. }));
        assert_eq!(f.count(), 5);
    }

    #[tokio::test]
    async fn retries_timeout() {
        let f = Fake::start(vec![Resp::Hang, Resp::Http(200, OK)]).await;
        let start = Instant::now();
        fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
            .await
            .unwrap();
        assert!(start.elapsed() >= Duration::from_secs(1));
        assert_eq!(f.count(), 2);
    }

    #[tokio::test]
    async fn no_retry_on_4xx() {
        let f = Fake::start(vec![Resp::Http(404, "no")]).await;
        assert!(
            fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
                .await
                .is_err()
        );
        assert_eq!(f.count(), 1);
    }

    #[tokio::test]
    async fn invalid_json_is_error() {
        for body in ["{}", r#"{"access_token":1,"expires_in":"x"}"#] {
            let f = Fake::start(vec![Resp::Http(200, body)]).await;
            assert!(
                fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
                    .await
                    .is_err()
            );
            assert_eq!(f.count(), 1);
        }
    }

    #[tokio::test]
    async fn bare_string_token_does_not_leak() {
        let f = Fake::start(vec![Resp::Http(200, r#""s3cret-token-value""#)]).await;
        let e = fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
            .await
            .unwrap_err();
        for text in [format!("{e}"), format!("{e:?}")] {
            assert!(!text.contains("s3cret"), "{text}");
        }
    }

    #[tokio::test]
    async fn huge_expires_in_is_error_without_panic() {
        let body = r#"{"access_token":"m1","expires_in":18446744073709551615}"#;
        let f = Fake::start(vec![Resp::Http(200, body)]).await;
        assert!(
            fetch(&MetadataUrl::parse(&f.url("/t")).unwrap())
                .await
                .is_err()
        );
        assert_eq!(f.count(), 1);
    }
}
