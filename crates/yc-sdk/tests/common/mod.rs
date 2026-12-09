//! Shared by every integration test: a fake gRPC server over TLS and test messages.
#![allow(dead_code)]

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use prost::bytes::{Buf, BufMut, Bytes};
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::metadata::MetadataMap;
use tonic::server::{Grpc, UnaryService};
use tonic::service::Routes;
use tonic::transport::{Certificate, Identity, Server, ServerTlsConfig};
use tonic::{Request, Status};
use yc_sdk::{MethodRetry, RetryConfig, SdkBuilder, TlsConfig, iam_token};

pub const SERVICE: &str = "yandex.cloud.test.v1.TestService";
pub const ECHO: &str = "/yandex.cloud.test.v1.TestService/Echo";

#[derive(Clone, PartialEq, prost::Message)]
pub struct Echo {
    #[prost(string, tag = "1")]
    pub text: String,
}

impl prost::Name for Echo {
    const NAME: &'static str = "Echo";
    const PACKAGE: &'static str = "yandex.cloud.test.v1";
}

pub type Reply = Result<tonic::Response<Bytes>, Status>;

/// A request as the fake server saw it.
#[derive(Clone)]
pub struct Call {
    pub path: String,
    pub headers: MetadataMap,
    /// All messages of the request.
    pub body: Vec<Bytes>,
}

#[derive(Clone, Copy, Default)]
struct BytesCodec;

impl Codec for BytesCodec {
    type Encode = Bytes;
    type Decode = Bytes;
    type Encoder = BytesCodec;
    type Decoder = BytesCodec;

    fn encoder(&mut self) -> Self::Encoder {
        BytesCodec
    }

    fn decoder(&mut self) -> Self::Decoder {
        BytesCodec
    }
}

impl Encoder for BytesCodec {
    type Item = Bytes;
    type Error = Status;

    fn encode(&mut self, item: Bytes, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        dst.put(item);
        Ok(())
    }
}

impl Decoder for BytesCodec {
    type Item = Bytes;
    type Error = Status;

    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Bytes>, Status> {
        Ok(Some(src.copy_to_bytes(src.remaining())))
    }
}

type BoxFuture = Pin<Box<dyn Future<Output = Reply> + Send>>;
type UnaryHandler = Arc<dyn Fn(Call) -> BoxFuture + Send + Sync>;

#[derive(Clone)]
enum Handler {
    Unary(UnaryHandler),
}

type CallLog = Arc<Mutex<HashMap<String, Vec<Call>>>>;

#[derive(Clone)]
struct FakeService {
    handlers: Arc<HashMap<String, Handler>>,
    log: CallLog,
}

struct UnaryAdapter {
    path: String,
    handler: UnaryHandler,
    log: CallLog,
}

impl UnaryService<Bytes> for UnaryAdapter {
    type Response = Bytes;
    type Future = BoxFuture;

    fn call(&mut self, req: Request<Bytes>) -> BoxFuture {
        let call = Call {
            path: self.path.clone(),
            headers: req.metadata().clone(),
            body: vec![req.into_inner()],
        };
        self.log
            .lock()
            .unwrap()
            .entry(self.path.clone())
            .or_default()
            .push(call.clone());
        (self.handler)(call)
    }
}

impl tower::Service<http::Request<axum::body::Body>> for FakeService {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: http::Request<axum::body::Body>) -> Self::Future {
        let path = req.uri().path().to_owned();
        let handler = self.handlers.get(&path).cloned();
        let log = self.log.clone();
        Box::pin(async move {
            Ok(match handler {
                None => Status::unimplemented(format!("no handler for {path}")).into_http(),
                Some(Handler::Unary(handler)) => {
                    Grpc::new(BytesCodec)
                        .unary(UnaryAdapter { path, handler, log }, req)
                        .await
                }
            })
        })
    }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/tls/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

pub struct Fake {
    /// `localhost:PORT`
    pub addr: String,
    log: CallLog,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct FakeBuilder {
    handlers: HashMap<String, Handler>,
    client_cert: bool,
}

impl Fake {
    pub fn builder() -> FakeBuilder {
        FakeBuilder {
            handlers: HashMap::new(),
            client_cert: false,
        }
    }

    /// Requests received on `path`, in order.
    pub fn calls(&self, path: &str) -> Vec<Call> {
        self.log
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .unwrap_or_default()
    }

    /// An `Sdk` that trusts the fake's CA and sends everything to it.
    pub fn sdk(&self) -> SdkBuilder {
        self.sdk_no_overrides()
            .endpoint_override("yandex", &self.addr)
    }

    pub fn sdk_no_overrides(&self) -> SdkBuilder {
        yc_sdk::Sdk::builder()
            .discovery_url(&self.addr)
            .credentials(iam_token("test-token"))
            .tls(TlsConfig {
                root_certs: Some(fixture("ca.pem")),
                client_identity: None,
            })
    }
}

impl FakeBuilder {
    pub fn unary<F, Fut>(mut self, path: &str, f: F) -> Self
    where
        F: Fn(Call) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Reply> + Send + 'static,
    {
        let h: UnaryHandler = Arc::new(move |c| Box::pin(f(c)));
        self.handlers.insert(path.to_owned(), Handler::Unary(h));
        self
    }

    /// Clients without a certificate signed by the test CA are rejected.
    pub fn require_client_cert(mut self) -> Self {
        self.client_cert = true;
        self
    }

    pub async fn start(self) -> Fake {
        let mut tls = ServerTlsConfig::new().identity(Identity::from_pem(
            fixture("server.pem"),
            fixture("server.key"),
        ));
        if self.client_cert {
            tls = tls.client_ca_root(Certificate::from_pem(fixture("ca.pem")));
        }
        let log = CallLog::default();
        let svc = FakeService {
            handlers: Arc::new(self.handlers),
            log: log.clone(),
        };
        let routes = Routes::from(axum::Router::new().fallback_service(svc));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("localhost:{}", listener.local_addr().unwrap().port());
        let server = Server::builder()
            .tls_config(tls)
            .unwrap()
            .add_routes(routes)
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener));
        let task = tokio::spawn(async move {
            let _ = server.await;
        });
        Fake { addr, log, task }
    }
}

pub fn reply<M: prost::Message>(m: &M) -> Reply {
    Ok(tonic::Response::new(Bytes::from(m.encode_to_vec())))
}

pub fn decode<M: prost::Message + Default>(b: &Bytes) -> M {
    M::decode(b.clone()).unwrap()
}

/// 1 ms backoff for `SERVICE`.
pub fn fast_retry() -> RetryConfig {
    let mut r = RetryConfig::default();
    r.methods.insert(
        SERVICE.to_owned(),
        MethodRetry {
            initial_backoff: Some(std::time::Duration::from_millis(1)),
            max_backoff: Some(std::time::Duration::from_millis(1)),
            ..Default::default()
        },
    );
    r
}

/// Asserts that `s` is a valid UUID of version 4.
pub fn uuid_v4(s: &str) {
    let b = s.as_bytes();
    let ok = b.len() == 36
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && b.iter()
            .enumerate()
            .all(|(i, c)| [8, 13, 18, 23].contains(&i) || c.is_ascii_hexdigit())
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B');
    assert!(ok, "not a UUID v4: {s}");
}
