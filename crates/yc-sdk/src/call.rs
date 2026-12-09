//! The unary call path and call metadata.

use http::uri::PathAndQuery;
use prost::bytes::{Buf, BufMut, Bytes};
use tokio::time::Instant;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::metadata::{Ascii, MetadataKey, MetadataMap, MetadataValue};
use tonic::{Request, Status};

use crate::__private::CallOptions;
use crate::error::{CallInfo, api_deadline, api_error, api_internal};
use crate::retry;
use crate::{Code, Error, INTERNAL_TIMEOUT, Result, Sdk};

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
    // used from Tasks 10-11 (discovery, token exchange)
    #[allow(dead_code)]
    Direct { address: &'a str, discovery: bool },
}

/// Options of SDK-internal calls: only the default deadline.
// used from Tasks 10-11 (discovery, token exchange)
#[allow(dead_code)]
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
    let inner = &sdk.0;
    let deadline = o.timeout.map(|t| Instant::now() + t);
    let mut metadata = build_metadata(&inner.headers, &o, true)?;
    // Known before anything can fail, so that every later error carries it.
    let request_id = metadata
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut info = CallInfo {
        method: path,
        endpoint: String::new(),
        request_id,
    };
    let work = attempts(sdk, path, body, route, &mut metadata, deadline, &mut info);
    let res = match deadline {
        Some(d) => tokio::time::timeout_at(d, work).await,
        None => Ok(work.await),
    };
    match res {
        Ok(r) => r.map(|bytes| (bytes, info)),
        Err(_) => Err(api_deadline(&info)),
    }
}

async fn attempts(
    sdk: &Sdk,
    path: &'static str,
    body: Bytes,
    route: Route<'_>,
    metadata: &mut MetadataMap,
    deadline: Option<Instant>,
    info: &mut CallInfo,
) -> Result<Bytes> {
    let inner = &sdk.0;
    let (address, discovery) = match route {
        Route::Resolve => (inner.resolver.resolve(sdk, path).await?, false),
        Route::Direct { address, discovery } => (address.to_owned(), discovery),
    };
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
    let entry = inner.channels.get(&info.endpoint, discovery)?;
    let grpc = entry.grpc();
    let attempt = || {
        let mut grpc = grpc.clone();
        let mut req = Request::new(body.clone());
        *req.metadata_mut() = metadata.clone();
        if let Some(d) = deadline {
            req.set_timeout(d.saturating_duration_since(Instant::now()));
        }
        async move {
            grpc.ready().await.map_err(|e| {
                Status::new(Code::Unavailable, format!("channel is not ready: {e}"))
            })?;
            grpc.unary(req, PathAndQuery::from_static(path), BytesCodec)
                .await
                .map(|r| r.into_inner())
                .map_err(|s| match deadline {
                    // tonic reports its own timeout as `Cancelled`.
                    Some(d) if s.code() == Code::Cancelled && Instant::now() >= d => {
                        Status::new(Code::DeadlineExceeded, "deadline exceeded")
                    }
                    _ => normalize(s),
                })
        }
    };
    retry::run(inner.retry.get(path), &entry.budget, attempt)
        .await
        .map_err(|s| api_error(&s, info, None))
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
