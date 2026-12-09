mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tonic::Status;
use tracing_subscriber::fmt::format::FmtSpan;
use yc_sdk::__private::{CallOptions, Client};

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Buf {
    fn capture(&self) -> tracing::subscriber::DefaultGuard {
        let b = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || b.clone())
                .with_ansi(false)
                .with_span_events(FmtSpan::CLOSE)
                .with_max_level(tracing::Level::DEBUG)
                .finish(),
        )
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

async fn echo(sdk: &yc_sdk::Sdk) -> Result<Echo, yc_sdk::Error> {
    Client::new(sdk, SERVICE)
        .unwrap()
        .unary(ECHO, Echo { text: "x".into() }, CallOptions::default())
        .await
}

#[tokio::test]
async fn span_has_rpc_attributes() {
    let buf = Buf::default();
    let _g = buf.capture();
    let fake = Fake::builder()
        .unary(ECHO, |_| async { reply(&Echo { text: "ok".into() }) })
        .start()
        .await;
    echo(&fake.sdk().build().unwrap()).await.unwrap();
    let port = fake.addr.rsplit_once(':').unwrap().1;
    let log = buf.text();
    for want in [
        "rpc{".to_string(),
        "yc_sdk".to_string(),
        r#"otel.name="yandex.cloud.test.v1.TestService/Echo""#.to_string(),
        r#"otel.kind="client""#.to_string(),
        r#"rpc.system="grpc""#.to_string(),
        r#"rpc.service="yandex.cloud.test.v1.TestService""#.to_string(),
        r#"rpc.method="Echo""#.to_string(),
        r#"server.address="localhost""#.to_string(),
        format!("server.port={port}"),
        "rpc.grpc.status_code=0".to_string(),
    ] {
        assert!(log.contains(&want), "{want} not in {log}");
    }
    assert!(!log.contains("otel.status_code"), "{log}");
}

#[tokio::test]
async fn failed_call_marks_error() {
    let buf = Buf::default();
    let _g = buf.capture();
    let fake = Fake::builder()
        .unary(ECHO, |_| async { Err(Status::not_found("nope")) })
        .start()
        .await;
    echo(&fake.sdk().build().unwrap()).await.unwrap_err();
    let log = buf.text();
    assert!(log.contains("rpc.grpc.status_code=5"), "{log}");
    assert!(log.contains(r#"otel.status_code="ERROR""#), "{log}");
}

#[tokio::test]
async fn prepare_error_marks_span() {
    let buf = Buf::default();
    let _g = buf.capture();
    let fake = Fake::builder().start().await;
    let sdk = fake.sdk().build().unwrap();
    let o = CallOptions {
        headers: vec![("bad header\n".into(), "v".into())],
        ..Default::default()
    };
    Client::new(&sdk, SERVICE)
        .unwrap()
        .unary::<_, Echo>(ECHO, Echo { text: "x".into() }, o)
        .await
        .unwrap_err();
    let log = buf.text();
    assert!(log.contains(r#"otel.status_code="ERROR""#), "{log}");
    assert!(log.contains("rpc.grpc.status_code="), "{log}");
}

#[tokio::test]
async fn retries_stay_in_one_span() {
    let buf = Buf::default();
    let _g = buf.capture();
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let fake = Fake::builder()
        .unary(ECHO, move |_| {
            let first = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
            async move {
                if first {
                    Err(Status::unavailable("down"))
                } else {
                    reply(&Echo { text: "ok".into() })
                }
            }
        })
        .start()
        .await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    echo(&sdk).await.unwrap();
    let log = buf.text();
    assert_eq!(log.matches("close").count(), 1, "{log}");
    let retry = log.lines().find(|l| l.contains("retrying")).expect(&log);
    assert!(retry.contains("rpc{"), "{log}");
}

#[tokio::test]
async fn no_secrets_in_traces() {
    let buf = Buf::default();
    let _g = buf.capture();
    let fake = Fake::builder()
        .unary(ECHO, |_| async { Err(Status::unavailable("down")) })
        .start()
        .await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    echo(&sdk).await.unwrap_err();
    let log = buf.text();
    assert!(!log.is_empty());
    assert!(!log.contains("test-token"), "{log}");
}
