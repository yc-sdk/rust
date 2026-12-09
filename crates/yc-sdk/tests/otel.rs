#![cfg(feature = "opentelemetry")]
// Its own test binary: it sets the global propagator.

mod common;

use common::*;
use opentelemetry::trace::{TraceContextExt, TracerProvider};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;
use yc_sdk::__private::{CallOptions, Client};

async fn traceparent(
    with_layer: bool,
    filter_sdk: bool,
) -> (Option<String>, Option<(String, String)>) {
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    let fake = Fake::builder()
        .unary(ECHO, |_| async { reply(&Echo { text: "ok".into() }) })
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    let provider = SdkTracerProvider::builder().build();
    let layer =
        with_layer.then(|| tracing_opentelemetry::layer().with_tracer(provider.tracer("t")));
    // Users may filter the SDK's own spans out (target `yc_sdk`).
    let filter =
        tracing_subscriber::filter::filter_fn(move |m| !(filter_sdk && m.target() == "yc_sdk"));
    let _g = tracing::subscriber::set_default(
        tracing_subscriber::registry().with(layer.with_filter(filter)),
    );
    let parent = tracing::info_span!("parent");
    let ids = with_layer.then(|| {
        let c = parent.context();
        let s = c.span();
        let sc = s.span_context();
        (sc.trace_id().to_string(), sc.span_id().to_string())
    });
    let c = Client::new(&sdk, SERVICE).unwrap();
    tracing::Instrument::instrument(
        c.unary::<_, Echo>(ECHO, Echo { text: "x".into() }, CallOptions::default()),
        parent,
    )
    .await
    .unwrap();
    let h = fake.calls(ECHO)[0]
        .headers
        .get("traceparent")
        .map(|v| v.to_str().unwrap().to_owned());
    (h, ids)
}

#[tokio::test]
async fn traceparent_matches_call_span() {
    let (h, ids) = traceparent(true, false).await;
    let (trace, parent_span) = ids.unwrap();
    let parts: Vec<_> = h
        .expect("no traceparent")
        .split('-')
        .map(str::to_owned)
        .collect();
    assert_eq!(parts[1], trace);
    assert_ne!(parts[2], parent_span);
}

#[tokio::test]
async fn no_otel_layer_no_header() {
    assert!(traceparent(false, false).await.0.is_none());
}

#[tokio::test]
async fn filtered_sdk_span_still_propagates_caller_trace() {
    let (h, ids) = traceparent(true, true).await;
    let (trace, parent_span) = ids.unwrap();
    let parts: Vec<_> = h
        .expect("no traceparent")
        .split('-')
        .map(str::to_owned)
        .collect();
    assert_eq!(parts[1], trace);
    assert_eq!(parts[2], parent_span);
}
