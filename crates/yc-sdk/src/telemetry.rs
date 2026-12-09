//! A `tracing` span per call and, with the `opentelemetry` feature, trace context propagation.

use tracing::Span;
use tracing::field::Empty;

use crate::Code;
use crate::sdk::split_address;

/// The span of one call: covers resolving, the token, every attempt and (for streams) the reads.
pub(crate) fn rpc_span(path: &'static str) -> Span {
    let name = path.trim_start_matches('/');
    let (service, method) = name.split_once('/').unwrap_or((name, ""));
    tracing::info_span!(
        target: "yc_sdk",
        "rpc",
        otel.name = name,
        otel.kind = "client",
        rpc.system = "grpc",
        rpc.service = service,
        rpc.method = method,
        server.address = Empty,
        server.port = Empty,
        rpc.grpc.status_code = Empty,
        otel.status_code = Empty,
    )
}

pub(crate) fn record_address(span: &Span, address: &str) {
    if let Ok((host, port)) = split_address(address) {
        span.record("server.address", host);
        span.record("server.port", port);
    }
}

pub(crate) fn record_result(span: &Span, code: Code) {
    span.record("rpc.grpc.status_code", code as i64);
    if code != Code::Ok {
        span.record("otel.status_code", "ERROR");
    }
}

/// Puts the OTel context of `span` into `md` with the application's global propagator. Without
/// an OTel layer the context is empty and nothing is added.
#[cfg(feature = "opentelemetry")]
pub(crate) fn inject(span: &Span, md: &mut tonic::metadata::MetadataMap) {
    use tonic::metadata::{MetadataKey, MetadataValue};
    use tracing_opentelemetry::OpenTelemetrySpanExt;

    struct Injector<'a>(&'a mut tonic::metadata::MetadataMap);
    impl opentelemetry::propagation::Injector for Injector<'_> {
        fn set(&mut self, key: &str, value: String) {
            if let (Ok(k), Ok(v)) = (
                MetadataKey::from_bytes(key.as_bytes()),
                MetadataValue::try_from(value),
            ) {
                self.0.insert(k, v);
            }
        }
    }
    use opentelemetry::trace::TraceContextExt;
    // The `yc_sdk` span may be filtered out: then fall back to the caller's span, then to the
    // plain OTel context.
    let has_span = |c: &opentelemetry::Context| c.span().span_context().is_valid();
    let mut cx = span.context();
    if !has_span(&cx) {
        cx = Span::current().context();
    }
    if !has_span(&cx) {
        cx = opentelemetry::Context::current();
    }
    opentelemetry::global::get_text_map_propagator(|p| p.inject_context(&cx, &mut Injector(md)));
}
