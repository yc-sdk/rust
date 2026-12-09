//! The unary call path and call metadata.

use std::future::Future;

use http::uri::PathAndQuery;
use prost::bytes::{Buf, BufMut, Bytes};
use tokio::time::Instant;
use tonic::client::Grpc;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::metadata::{Ascii, MetadataKey, MetadataMap, MetadataValue};
use tonic::transport::Channel;
use tonic::{Request, Status, Streaming};
use tracing::{Instrument, Span};

use crate::__private::{CallOptions, RequestStream};
use crate::channels::Entry;
use crate::error::{CallInfo, api_deadline, api_error, api_internal};
use crate::retry;
use crate::telemetry;
use crate::{BoxStream, Code, Error, INTERNAL_TIMEOUT, Result, Sdk, stream};

/// Passes message bytes through as they are, both ways.
#[derive(Clone, Copy, Default)]
pub(crate) struct BytesCodec;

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

    fn encode(&mut self, item: Bytes, dst: &mut EncodeBuf<'_>) -> std::result::Result<(), Status> {
        dst.put(item);
        Ok(())
    }
}

impl Decoder for BytesCodec {
    type Item = Bytes;
    type Error = Status;

    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> std::result::Result<Option<Bytes>, Status> {
        Ok(Some(src.copy_to_bytes(src.remaining())))
    }
}

/// Where a call goes.
pub(crate) enum Route<'a> {
    /// Through the endpoint resolver.
    Resolve,
    /// To a known address.
    Direct { address: &'a str, discovery: bool },
}

/// Options of SDK-internal calls: only the default deadline.
pub(crate) fn internal_options() -> CallOptions {
    CallOptions {
        timeout: Some(INTERNAL_TIMEOUT),
        ..Default::default()
    }
}

/// Methods that must go without a token: asking for a token or an endpoint would loop otherwise.
pub(crate) fn needs_auth(path: &str) -> bool {
    !(path.starts_with("/yandex.cloud.endpoint.ApiEndpointService/")
        || path == "/yandex.cloud.iam.v1.IamTokenService/Create")
}

fn usage(m: String) -> Error {
    Error::Usage(m)
}

fn value(key: &str, v: &str) -> Result<MetadataValue<Ascii>> {
    MetadataValue::try_from(v).map_err(|_| usage(format!("invalid value of header {key:?}")))
}

fn id() -> MetadataValue<Ascii> {
    // A UUID is always a valid header value.
    MetadataValue::try_from(uuid::Uuid::new_v4().to_string()).expect("uuid is ASCII")
}

/// Layers 1-4 of the call metadata (design 4.2 p. 3); later layers override earlier ones.
pub(crate) fn build_metadata(
    base: &MetadataMap,
    o: &CallOptions,
    unary: bool,
) -> Result<MetadataMap> {
    let mut m = base.clone();
    for (k, v) in &o.headers {
        let key = k.to_ascii_lowercase();
        if key == "authorization" {
            continue;
        }
        if key.ends_with("-bin") {
            return Err(usage(format!(
                "header {key:?}: -bin (binary) keys are not supported"
            )));
        }
        let name = MetadataKey::<Ascii>::from_bytes(key.as_bytes())
            .map_err(|_| usage(format!("invalid header key {key:?}")))?;
        m.insert(name, value(&key, v)?);
    }
    for k in ["x-request-id", "x-client-trace-id"] {
        if !m.contains_key(k) {
            m.insert(k, id());
        }
    }
    if unary {
        match &o.idempotency_key {
            Some(k) => {
                m.insert("idempotency-key", value("idempotency-key", k)?);
            }
            None if !m.contains_key("idempotency-key") => {
                m.insert("idempotency-key", id());
            }
            None => {}
        }
    }
    Ok(m)
}

/// A transport failure after the handshake (e.g. the server rejects the client certificate once
/// TLS 1.3 is up) reaches tonic as `Unknown` with a source error; a status sent by a server has
/// none. gRPC maps such failures to `Unavailable`.
fn normalize(s: Status) -> Status {
    if s.code() == Code::Unknown && std::error::Error::source(&s).is_some() {
        Status::new(Code::Unavailable, s.message())
    } else {
        s
    }
}

/// What every call needs before the first byte goes out.
struct Prepared {
    deadline: Option<Instant>,
    metadata: MetadataMap,
    /// Known before anything can fail, so that every later error carries the request id.
    info: CallInfo,
    /// The span of the whole call.
    span: Span,
}

fn prepare(sdk: &Sdk, path: &'static str, o: &CallOptions, unary: bool) -> Result<Prepared> {
    let span = telemetry::rpc_span(path);
    let deadline = o.timeout.and_then(|t| Instant::now().checked_add(t)); // overflow: no deadline
    #[cfg_attr(not(feature = "opentelemetry"), allow(unused_mut))]
    let mut metadata = build_metadata(&sdk.0.headers, o, unary).inspect_err(|e| {
        telemetry::record_result(&span, code_of(e));
    })?;
    // The last layer of the metadata (design 4.2 p. 3).
    #[cfg(feature = "opentelemetry")]
    telemetry::inject(&span, &mut metadata);
    let request_id = metadata
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let info = CallInfo {
        method: path,
        endpoint: String::new(),
        request_id,
    };
    Ok(Prepared {
        deadline,
        metadata,
        info,
        span,
    })
}

/// The code a call ended with, for the span.
fn code_of(e: &Error) -> Code {
    match e {
        Error::Api(a) => a.code,
        _ => Code::Unknown,
    }
}

fn record<T>(span: &Span, r: &Result<T>) {
    telemetry::record_result(span, r.as_ref().err().map_or(Code::Ok, code_of));
}

/// Awaits `work` until the deadline, if there is one; `None` if it passed first.
async fn until<T>(deadline: Option<Instant>, work: impl Future<Output = T>) -> Option<T> {
    match deadline {
        Some(d) => tokio::time::timeout_at(d, work).await.ok(),
        None => Some(work.await),
    }
}

/// Resolves the endpoint and gets the token (into `metadata`); returns the channel.
async fn connect(
    sdk: &Sdk,
    path: &'static str,
    route: Route<'_>,
    p: &mut Prepared,
) -> Result<Entry> {
    let Prepared {
        metadata,
        info,
        span,
        ..
    } = p;
    let inner = &sdk.0;
    let (address, discovery) = match route {
        Route::Resolve => (inner.resolver.resolve(sdk, path).await?, false),
        Route::Direct { address, discovery } => (address.to_owned(), discovery),
    };
    telemetry::record_address(span, &address);
    info.endpoint = address;
    if needs_auth(path) {
        let token = inner.credentials.token(sdk).await?;
        let mut v =
            MetadataValue::try_from(format!("Bearer {token}")).map_err(|_| Error::Credentials {
                message: "the IAM token is not a valid header value".into(),
                source: None,
            })?;
        v.set_sensitive(true);
        metadata.insert("authorization", v);
    }
    inner.channels.get(&info.endpoint, discovery)
}

fn request<T>(msg: T, metadata: &MetadataMap, deadline: Option<Instant>) -> Request<T> {
    let mut req = Request::new(msg);
    *req.metadata_mut() = metadata.clone();
    if let Some(d) = deadline {
        req.set_timeout(d.saturating_duration_since(Instant::now()));
    }
    req
}

/// tonic reports its own timeout as `Cancelled`.
fn map_status(s: Status, deadline: Option<Instant>) -> Status {
    match deadline {
        Some(d) if s.code() == Code::Cancelled && Instant::now() >= d => {
            Status::new(Code::DeadlineExceeded, "deadline exceeded")
        }
        _ => normalize(s),
    }
}

/// Sends one unary call with an already encoded body; returns the raw response.
///
/// The deadline covers everything: resolving, the token, every attempt and the pauses between.
pub(crate) async fn unary_raw(
    sdk: &Sdk,
    path: &'static str,
    body: Bytes,
    o: CallOptions,
    route: Route<'_>,
) -> Result<(Bytes, CallInfo)> {
    let mut p = prepare(sdk, path, &o, true)?;
    let (span, deadline) = (p.span.clone(), p.deadline);
    let work = attempts(sdk, path, body, route, &mut p);
    let r = match until(deadline, work.instrument(span.clone())).await {
        Some(r) => r.map(|bytes| (bytes, p.info)),
        None => Err(api_deadline(&p.info)),
    };
    record(&span, &r);
    r
}

async fn attempts(
    sdk: &Sdk,
    path: &'static str,
    body: Bytes,
    route: Route<'_>,
    p: &mut Prepared,
) -> Result<Bytes> {
    let entry = connect(sdk, path, route, p).await?;
    let (metadata, deadline) = (&p.metadata, p.deadline);
    let grpc = entry.grpc();
    let attempt = || {
        let mut grpc = grpc.clone();
        let req = request(body.clone(), metadata, deadline);
        async move {
            grpc.ready().await.map_err(|e| {
                Status::new(Code::Unavailable, format!("channel is not ready: {e}"))
            })?;
            grpc.unary(req, PathAndQuery::from_static(path), BytesCodec)
                .await
                .map(|r| r.into_inner())
                .map_err(|s| map_status(s, deadline))
        }
    };
    retry::run(sdk.0.retry.get(path), &entry.budget, attempt)
        .await
        .map_err(|s| api_error(&s, &p.info, None))
}

/// Opens a streaming call: a single attempt under the deadline, never retried.
async fn open<T, Fut>(
    sdk: &Sdk,
    path: &'static str,
    p: &mut Prepared,
    call: impl FnOnce(Grpc<Channel>, MetadataMap, Option<Instant>) -> Fut,
) -> Result<T>
where
    Fut: Future<Output = std::result::Result<T, Status>>,
{
    let (span, deadline) = (p.span.clone(), p.deadline);
    let work = async {
        let entry = connect(sdk, path, Route::Resolve, p).await?;
        let mut grpc = entry.grpc();
        grpc.ready()
            .await
            .map_err(|e| Status::new(Code::Unavailable, format!("channel is not ready: {e}")))
            .map_err(|s| api_error(&s, &p.info, None))?;
        call(grpc, p.metadata.clone(), p.deadline)
            .await
            .map_err(|s| api_error(&map_status(s, p.deadline), &p.info, None))
    };
    let r = until(deadline, work.instrument(span.clone()))
        .await
        .unwrap_or_else(|| Err(api_deadline(&p.info)));
    if r.is_err() {
        record(&span, &r);
    }
    r
}

/// Reads a response stream until it ends, fails or the deadline passes; after that it is over.
fn read<Res: prost::Message + Default + Send + 'static>(
    rs: Streaming<Bytes>,
    headers: MetadataMap,
    p: Prepared,
) -> BoxStream<Res> {
    struct Reader {
        rs: Streaming<Bytes>,
        headers: MetadataMap,
        deadline: Option<Instant>,
        info: CallInfo,
        /// Lives as long as the stream: closes when it ends, fails or is dropped.
        span: Span,
    }
    let reader = Reader {
        rs,
        headers,
        deadline: p.deadline,
        info: p.info,
        span: p.span,
    };
    stream::unfold(Some(reader), |r| async move {
        let mut r = r?;
        let next = until(r.deadline, r.rs.message().instrument(r.span.clone())).await;
        let item = match next {
            None => Err(api_deadline(&r.info)),
            Some(Ok(None)) => {
                telemetry::record_result(&r.span, Code::Ok);
                return None;
            }
            Some(Ok(Some(b))) => match decode::<Res>(b, &r.info) {
                Ok(m) => return Some((Ok(m), Some(r))),
                Err(e) => Err(e),
            },
            Some(Err(s)) => Err(api_error(
                &map_status(s, r.deadline),
                &r.info,
                Some(&r.headers),
            )),
        };
        if let Err(e) = &item {
            telemetry::record_result(&r.span, code_of(e));
        }
        Some((item, None))
    })
}

pub(crate) async fn server_streaming<
    Req: prost::Message,
    Res: prost::Message + Default + Send + 'static,
>(
    sdk: &Sdk,
    path: &'static str,
    req: &Req,
    o: CallOptions,
) -> Result<BoxStream<Res>> {
    let mut p = prepare(sdk, path, &o, false)?;
    let body = Bytes::from(req.encode_to_vec());
    let res = open(sdk, path, &mut p, |mut grpc, md, d| async move {
        grpc.server_streaming(
            request(body, &md, d),
            PathAndQuery::from_static(path),
            BytesCodec,
        )
        .await
    })
    .await?;
    let headers = res.metadata().clone();
    Ok(read(res.into_inner(), headers, p))
}

pub(crate) async fn bidi<
    Req: prost::Message + Send + 'static,
    Res: prost::Message + Default + Send + 'static,
>(
    sdk: &Sdk,
    path: &'static str,
    reqs: Option<RequestStream<Req>>,
    o: CallOptions,
) -> Result<BoxStream<Res>> {
    let mut p = prepare(sdk, path, &o, false)?;
    let reqs = stream::encode(reqs.unwrap_or_else(stream::empty));
    let res = open(sdk, path, &mut p, |mut grpc, md, d| async move {
        grpc.streaming(
            request(reqs, &md, d),
            PathAndQuery::from_static(path),
            BytesCodec,
        )
        .await
    })
    .await?;
    let headers = res.metadata().clone();
    Ok(read(res.into_inner(), headers, p))
}

pub(crate) async fn client_streaming<
    Req: prost::Message + Send + 'static,
    Res: prost::Message + Default,
>(
    sdk: &Sdk,
    path: &'static str,
    reqs: Option<RequestStream<Req>>,
    o: CallOptions,
) -> Result<Res> {
    let mut p = prepare(sdk, path, &o, false)?;
    let reqs = stream::encode(reqs.unwrap_or_else(stream::empty));
    let res = open(sdk, path, &mut p, |mut grpc, md, d| async move {
        grpc.client_streaming(
            request(reqs, &md, d),
            PathAndQuery::from_static(path),
            BytesCodec,
        )
        .await
    })
    .await?;
    let r = decode(res.into_inner(), &p.info);
    record(&p.span, &r);
    r
}

pub(crate) fn decode<Res: prost::Message + Default>(bytes: Bytes, info: &CallInfo) -> Result<Res> {
    Res::decode(bytes)
        .map_err(|e| api_internal(info, format!("failed to decode the response: {e}")))
}

pub(crate) async fn unary<Req: prost::Message, Res: prost::Message + Default>(
    sdk: &Sdk,
    path: &'static str,
    req: &Req,
    o: CallOptions,
    route: Route<'_>,
) -> Result<(Res, CallInfo)> {
    let (bytes, info) = unary_raw(sdk, path, Bytes::from(req.encode_to_vec()), o, route).await?;
    let res = decode(bytes, &info)?;
    Ok((res, info))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::__private::CallOptions;
    use crate::Error;
    use tonic::metadata::MetadataMap;

    fn opts(headers: &[(&str, &str)]) -> CallOptions {
        CallOptions {
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    fn base() -> MetadataMap {
        let mut m = MetadataMap::new();
        m.insert("x-a", "1".parse().unwrap());
        m
    }

    fn get<'a>(m: &'a MetadataMap, k: &str) -> Option<&'a str> {
        m.get(k).map(|v| v.to_str().unwrap())
    }

    fn assert_uuid_v4(s: &str) {
        let u = uuid::Uuid::parse_str(s).unwrap();
        assert_eq!(u.get_version_num(), 4);
    }

    #[test]
    fn layers_override_in_order() {
        let m = build_metadata(&base(), &opts(&[("X-A", "2")]), true).unwrap();
        assert_eq!(get(&m, "x-a"), Some("2"));
    }

    #[test]
    fn authorization_is_dropped() {
        let m = build_metadata(&base(), &opts(&[("Authorization", "Bearer evil")]), true).unwrap();
        assert!(m.get("authorization").is_none());
    }

    #[test]
    fn bad_call_headers_are_usage() {
        for h in [("bad key", "v"), ("x-a", "a\nb"), ("x-a-bin", "v")] {
            let e = build_metadata(&base(), &opts(&[h]), true).unwrap_err();
            assert!(matches!(e, Error::Usage(_)), "{h:?}: {e:?}");
        }
    }

    #[test]
    fn ids_generated_unless_given() {
        let m = build_metadata(&MetadataMap::new(), &opts(&[]), true).unwrap();
        for k in ["x-request-id", "x-client-trace-id", "idempotency-key"] {
            assert_uuid_v4(get(&m, k).unwrap());
        }
        let m = build_metadata(&MetadataMap::new(), &opts(&[("x-request-id", "r")]), true).unwrap();
        assert_eq!(get(&m, "x-request-id"), Some("r"));
    }

    #[test]
    fn idempotency_precedence() {
        let mut o = opts(&[("idempotency-key", "h")]);
        o.idempotency_key = Some("k".into());
        let m = build_metadata(&MetadataMap::new(), &o, true).unwrap();
        assert_eq!(get(&m, "idempotency-key"), Some("k"));
        let m = build_metadata(
            &MetadataMap::new(),
            &opts(&[("idempotency-key", "h")]),
            true,
        )
        .unwrap();
        assert_eq!(get(&m, "idempotency-key"), Some("h"));
        let m = build_metadata(&MetadataMap::new(), &opts(&[]), false).unwrap();
        assert!(m.get("idempotency-key").is_none());
    }

    #[test]
    fn transport_unknown_becomes_unavailable() {
        let sent = normalize(Status::new(Code::Unknown, "server says"));
        assert_eq!(sent.code(), Code::Unknown);
        let io = normalize(Status::from_error(Box::new(std::io::Error::other("x"))));
        assert_eq!(io.code(), Code::Unavailable);
        let other = normalize(Status::new(Code::Internal, "i"));
        assert_eq!(other.code(), Code::Internal);
    }

    #[test]
    fn unauthenticated_methods() {
        assert!(!needs_auth(
            "/yandex.cloud.endpoint.ApiEndpointService/List"
        ));
        assert!(!needs_auth("/yandex.cloud.endpoint.ApiEndpointService/Get"));
        assert!(!needs_auth("/yandex.cloud.iam.v1.IamTokenService/Create"));
        assert!(needs_auth(
            "/yandex.cloud.iam.v1.IamTokenService/CreateForServiceAccount"
        ));
        assert!(needs_auth("/yandex.cloud.compute.v1.InstanceService/Get"));
    }
}
