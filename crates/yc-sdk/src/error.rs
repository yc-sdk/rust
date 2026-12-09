use std::fmt;
use std::sync::Arc;

use prost::Message;
use prost_types::Any;

use crate::google::rpc;

pub use tonic::Code;

type Source = Arc<dyn std::error::Error + Send + Sync>;

/// An error returned by the SDK.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Error {
    /// The server answered with a gRPC error status.
    Api(Box<ApiError>),
    /// A credentials provider failed to produce a token.
    Credentials {
        /// Human-readable description.
        message: String,
        /// The underlying error, if any.
        source: Option<Source>,
    },
    /// A long-running operation finished with an error.
    Operation(Box<OperationError>),
    /// A field marked `(yandex.cloud.required)` in the API is not set.
    MissingRequiredField {
        /// Full proto name of the message, e.g. `yandex.cloud.compute.v1.GetInstanceRequest`.
        message: &'static str,
        /// Proto name of the field, e.g. `instance_id`.
        field: &'static str,
    },
    /// Invalid SDK configuration.
    Config(String),
    /// A service endpoint could not be resolved.
    Endpoint {
        /// Human-readable description.
        message: String,
        /// The underlying error, if any.
        source: Option<Source>,
    },
    /// The SDK was used incorrectly.
    Usage(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api(e) => write!(f, "{e}"),
            Error::Credentials { message, .. } | Error::Endpoint { message, .. } => {
                f.write_str(message)
            }
            Error::Operation(e) => write!(f, "{e}"),
            Error::MissingRequiredField { message, field } => {
                write!(f, "required field `{field}` of `{message}` is not set")
            }
            Error::Config(m) | Error::Usage(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Credentials { source, .. } | Error::Endpoint { source, .. } => source
                .as_deref()
                .map(|e| e as &(dyn std::error::Error + 'static)),
            _ => None,
        }
    }
}

impl Error {
    /// Wraps an error of a custom credentials provider into [`Error::Credentials`].
    pub fn credentials(source: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        let source: Box<dyn std::error::Error + Send + Sync> = source.into();
        Error::Credentials {
            message: source.to_string(),
            source: Some(Arc::from(source)),
        }
    }

    /// `Credentials` as is, anything else wrapped with `self` as the source.
    #[cfg_attr(not(test), allow(dead_code))] // used from Task 6
    pub(crate) fn into_credentials(self) -> Error {
        match self {
            e @ Error::Credentials { .. } => e,
            e => Error::Credentials {
                message: e.to_string(),
                source: Some(Arc::new(e)),
            },
        }
    }

    pub(crate) fn endpoint(message: impl Into<String>, source: Option<Error>) -> Error {
        Error::Endpoint {
            message: message.into(),
            source: source.map(|e| Arc::new(e) as Source),
        }
    }
}

/// `Result` with [`Error`] as the default error type.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// A gRPC error status returned by the server.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ApiError {
    /// gRPC status code.
    pub code: Code,
    /// Status message.
    pub message: String,
    /// Raw `google.rpc.Status` details.
    pub details: Vec<Any>,
    /// Request id sent with the call.
    pub request_id: String,
    /// Value of `x-server-trace-id`, if the server sent it.
    pub server_trace_id: Option<String>,
    /// Full method name, `/pkg.Service/Method`.
    pub method: String,
    /// Endpoint the call went to, `host:port`.
    pub endpoint: String,
}

impl ApiError {
    /// Details of the well-known `google.rpc` types; unknown and broken ones are skipped.
    pub fn decoded(&self) -> Vec<ErrorDetail> {
        decode_details(&self.details)
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {:?}: {} (request id: {})",
            self.method, self.code, self.message, self.request_id
        )
    }
}

/// A long-running operation that finished with an error.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct OperationError {
    /// Status code of the operation error.
    pub code: Code,
    /// Status message.
    pub message: String,
    /// Raw `google.rpc.Status` details.
    pub details: Vec<Any>,
    /// Id of the operation.
    pub operation_id: String,
}

impl OperationError {
    /// Details of the well-known `google.rpc` types; unknown and broken ones are skipped.
    pub fn decoded(&self) -> Vec<ErrorDetail> {
        decode_details(&self.details)
    }
}

impl fmt::Display for OperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "operation {} failed: {:?}: {}",
            self.operation_id, self.code, self.message
        )
    }
}

/// A decoded `google.rpc` error detail.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[allow(missing_docs)]
pub enum ErrorDetail {
    ErrorInfo(rpc::ErrorInfo),
    RetryInfo(rpc::RetryInfo),
    DebugInfo(rpc::DebugInfo),
    QuotaFailure(rpc::QuotaFailure),
    PreconditionFailure(rpc::PreconditionFailure),
    BadRequest(rpc::BadRequest),
    RequestInfo(rpc::RequestInfo),
    ResourceInfo(rpc::ResourceInfo),
    Help(rpc::Help),
    LocalizedMessage(rpc::LocalizedMessage),
}

fn decode_details(details: &[Any]) -> Vec<ErrorDetail> {
    fn d<T: Default + prost::Name>(a: &Any, f: fn(T) -> ErrorDetail) -> Option<ErrorDetail> {
        a.to_msg::<T>().ok().map(f)
    }
    details
        .iter()
        .filter_map(|a| {
            let name = a.type_url.rsplit('/').next()?;
            match name {
                "google.rpc.ErrorInfo" => d(a, ErrorDetail::ErrorInfo),
                "google.rpc.RetryInfo" => d(a, ErrorDetail::RetryInfo),
                "google.rpc.DebugInfo" => d(a, ErrorDetail::DebugInfo),
                "google.rpc.QuotaFailure" => d(a, ErrorDetail::QuotaFailure),
                "google.rpc.PreconditionFailure" => d(a, ErrorDetail::PreconditionFailure),
                "google.rpc.BadRequest" => d(a, ErrorDetail::BadRequest),
                "google.rpc.RequestInfo" => d(a, ErrorDetail::RequestInfo),
                "google.rpc.ResourceInfo" => d(a, ErrorDetail::ResourceInfo),
                "google.rpc.Help" => d(a, ErrorDetail::Help),
                "google.rpc.LocalizedMessage" => d(a, ErrorDetail::LocalizedMessage),
                _ => None,
            }
        })
        .collect()
}

/// What is known about a call when an error is built.
#[derive(Clone, Debug, Default)]
#[cfg_attr(not(test), allow(dead_code))] // used from Task 9
pub(crate) struct CallInfo {
    pub method: &'static str,
    pub endpoint: String,
    pub request_id: String,
}

const TRACE_HEADER: &str = "x-server-trace-id";

#[cfg_attr(not(test), allow(dead_code))] // used from Task 9
pub(crate) fn api_error(
    status: &tonic::Status,
    info: &CallInfo,
    headers: Option<&tonic::metadata::MetadataMap>,
) -> Error {
    let trace = |m: &tonic::metadata::MetadataMap| {
        m.get(TRACE_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let details = rpc::Status::decode(status.details())
        .map(|s| s.details)
        .unwrap_or_default();
    Error::Api(Box::new(ApiError {
        code: status.code(),
        message: status.message().to_owned(),
        details,
        request_id: info.request_id.clone(),
        server_trace_id: trace(status.metadata()).or_else(|| headers.and_then(trace)),
        method: info.method.to_owned(),
        endpoint: info.endpoint.clone(),
    }))
}

fn api(code: Code, message: String, info: &CallInfo) -> Error {
    Error::Api(Box::new(ApiError {
        code,
        message,
        details: Vec::new(),
        request_id: info.request_id.clone(),
        server_trace_id: None,
        method: info.method.to_owned(),
        endpoint: info.endpoint.clone(),
    }))
}

#[cfg_attr(not(test), allow(dead_code))] // used from Task 9
pub(crate) fn api_internal(info: &CallInfo, message: impl Into<String>) -> Error {
    api(Code::Internal, message.into(), info)
}

#[cfg_attr(not(test), allow(dead_code))] // used from Task 9
pub(crate) fn api_deadline(info: &CallInfo) -> Error {
    api(Code::DeadlineExceeded, "deadline exceeded".into(), info)
}

/// Fills method, endpoint and request id of an `Api` error that has none yet.
#[cfg_attr(not(test), allow(dead_code))] // used from Task 9
pub(crate) fn with_call(mut e: Error, info: &CallInfo) -> Error {
    if let Error::Api(a) = &mut e
        && a.method.is_empty()
    {
        a.method = info.method.to_owned();
        a.endpoint = info.endpoint.clone();
        a.request_id = info.request_id.clone();
    }
    e
}

#[cfg_attr(not(test), allow(dead_code))] // used from Task 12
pub(crate) fn operation_error(status: rpc::Status, operation_id: &str) -> Error {
    Error::Operation(Box::new(OperationError {
        code: Code::from(status.code),
        message: status.message,
        details: status.details,
        operation_id: operation_id.to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_message_and_field() {
        let e = Error::MissingRequiredField {
            message: "yandex.cloud.demo.v1.GetWidgetRequest",
            field: "widget_id",
        };
        assert_eq!(
            e.to_string(),
            "required field `widget_id` of `yandex.cloud.demo.v1.GetWidgetRequest` is not set"
        );
    }

    use tonic::metadata::MetadataMap;

    fn info() -> CallInfo {
        CallInfo {
            method: "/a.S/M",
            endpoint: "h:443".into(),
            request_id: "rid".into(),
        }
    }
    fn any_garbage(type_url: &str) -> Any {
        Any {
            type_url: type_url.into(),
            value: vec![0xff, 0xff],
        }
    }
    fn status_with(details: Vec<Any>, md: MetadataMap) -> tonic::Status {
        let st = rpc::Status {
            code: 5,
            message: "nf".into(),
            details,
        };
        tonic::Status::with_details_and_metadata(
            Code::NotFound,
            "nf",
            st.encode_to_vec().into(),
            md,
        )
    }
    fn api_of(e: Error) -> Box<ApiError> {
        let Error::Api(e) = e else { panic!("not Api") };
        e
    }

    #[test]
    fn status_maps_to_api_error() {
        let details = vec![
            Any::from_msg(&rpc::ErrorInfo {
                reason: "R".into(),
                ..Default::default()
            })
            .unwrap(),
            any_garbage("type.googleapis.com/x.Unknown"),
        ];
        let mut md = MetadataMap::new();
        md.insert("x-server-trace-id", "st".parse().unwrap());
        let e = api_of(api_error(&status_with(details, md), &info(), None));
        assert_eq!(
            (
                e.code,
                &*e.message,
                &*e.request_id,
                &*e.method,
                &*e.endpoint
            ),
            (Code::NotFound, "nf", "rid", "/a.S/M", "h:443")
        );
        assert_eq!(e.server_trace_id.as_deref(), Some("st"));
        assert_eq!(e.details.len(), 2);
        assert!(matches!(e.decoded().as_slice(), [ErrorDetail::ErrorInfo(i)] if i.reason == "R"));
    }

    #[test]
    fn server_trace_id_falls_back_to_headers() {
        let mut h = MetadataMap::new();
        h.insert("x-server-trace-id", "h-st".parse().unwrap());
        let e = api_of(api_error(
            &status_with(vec![], MetadataMap::new()),
            &info(),
            Some(&h),
        ));
        assert_eq!(e.server_trace_id.as_deref(), Some("h-st"));
        let mut md = MetadataMap::new();
        md.insert("x-server-trace-id", "st".parse().unwrap());
        let e = api_of(api_error(&status_with(vec![], md), &info(), Some(&h)));
        assert_eq!(e.server_trace_id.as_deref(), Some("st"));
    }

    #[test]
    fn garbage_details_are_dropped() {
        let s = tonic::Status::with_details(Code::NotFound, "nf", vec![0xff; 3].into());
        let e = api_of(api_error(&s, &info(), None));
        assert!(e.details.is_empty());
        assert_eq!(
            (e.code, &*e.message, &*e.request_id),
            (Code::NotFound, "nf", "rid")
        );
    }

    #[test]
    fn decoded_skips_broken_known_types() {
        let e = api_of(api_error(
            &status_with(
                vec![any_garbage("type.googleapis.com/google.rpc.ErrorInfo")],
                MetadataMap::new(),
            ),
            &info(),
            None,
        ));
        assert_eq!(e.details.len(), 1);
        assert!(e.decoded().is_empty());
    }

    #[test]
    fn every_error_detail_decodes() {
        fn a<T: prost::Name + Default>() -> Any {
            Any::from_msg(&T::default()).unwrap()
        }
        let e = api_of(api_error(
            &status_with(
                vec![
                    a::<rpc::ErrorInfo>(),
                    a::<rpc::RetryInfo>(),
                    a::<rpc::DebugInfo>(),
                    a::<rpc::QuotaFailure>(),
                    a::<rpc::PreconditionFailure>(),
                    a::<rpc::BadRequest>(),
                    a::<rpc::RequestInfo>(),
                    a::<rpc::ResourceInfo>(),
                    a::<rpc::Help>(),
                    a::<rpc::LocalizedMessage>(),
                ],
                MetadataMap::new(),
            ),
            &info(),
            None,
        ));
        use ErrorDetail::*;
        assert!(matches!(
            e.decoded().as_slice(),
            [
                ErrorInfo(_),
                RetryInfo(_),
                DebugInfo(_),
                QuotaFailure(_),
                PreconditionFailure(_),
                BadRequest(_),
                RequestInfo(_),
                ResourceInfo(_),
                Help(_),
                LocalizedMessage(_)
            ]
        ));
    }

    #[test]
    fn operation_error_from_status() {
        let s = rpc::Status {
            code: 9,
            message: "m".into(),
            details: vec![],
        };
        let Error::Operation(o) = operation_error(s, "op1") else {
            panic!()
        };
        assert_eq!(
            (o.code, &*o.message, &*o.operation_id),
            (Code::FailedPrecondition, "m", "op1")
        );
    }

    #[test]
    fn with_call_fills_only_empty_api() {
        let e = with_call(api_internal(&CallInfo::default(), "x"), &info());
        assert_eq!(api_of(e).method, "/a.S/M");
        let e = with_call(Error::Usage("u".into()), &info());
        assert!(matches!(e, Error::Usage(m) if m == "u"));
    }

    #[test]
    fn deadline_error() {
        let e = api_of(api_deadline(&info()));
        assert_eq!(
            (e.code, &*e.message),
            (Code::DeadlineExceeded, "deadline exceeded")
        );
    }

    #[test]
    fn credentials_helper_keeps_source() {
        use std::error::Error as _;
        let e = Error::credentials(std::io::Error::other("boom"));
        assert!(e.to_string().contains("boom"));
        assert_eq!(e.source().unwrap().to_string(), "boom");
        assert!(
            e.source()
                .unwrap()
                .downcast_ref::<std::io::Error>()
                .is_some()
        );
    }

    #[test]
    fn into_credentials_wraps_others() {
        use std::error::Error as _;
        let e = Error::Usage("x".into()).into_credentials();
        assert!(matches!(e, Error::Credentials { .. }));
        assert_eq!(e.source().unwrap().to_string(), "x");
        let c = Error::Credentials {
            message: "c".into(),
            source: None,
        }
        .into_credentials();
        assert!(matches!(c, Error::Credentials { message, .. } if message == "c"));
    }

    #[test]
    fn endpoint_helper_keeps_source() {
        use std::error::Error as _;
        let e = Error::endpoint("no such service", Some(Error::Usage("inner".into())));
        assert_eq!(e.to_string(), "no such service");
        assert_eq!(e.source().unwrap().to_string(), "inner");
    }

    #[test]
    fn error_is_clone_send_sync() {
        fn f<T: Clone + Send + Sync + 'static>() {}
        f::<Error>();
    }
}
