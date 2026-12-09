mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use common::*;
use tonic::Status;
use yc_sdk::__private::{CallOptions, Client};
use yc_sdk::{Code, Error, MethodRetry, RetryConfig, Throttling};

fn echo(text: &str) -> Echo {
    Echo { text: text.into() }
}

fn api(e: Error) -> Box<yc_sdk::ApiError> {
    match e {
        Error::Api(a) => a,
        e => panic!("not an API error: {e:?}"),
    }
}

/// A fake whose `ECHO` answers with `script[n]` on the n-th call and `Unavailable` after the end.
async fn scripted(script: Vec<fn() -> Reply>) -> (Fake, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let k = n.clone();
    let fake = Fake::builder()
        .unary(ECHO, move |_| {
            let i = k.fetch_add(1, SeqCst);
            let r = script
                .get(i)
                .map_or_else(|| Err(Status::unavailable("down")), |f| f());
            async move { r }
        })
        .start()
        .await;
    (fake, n)
}

fn ok() -> Reply {
    reply(&echo("ok"))
}
fn unavailable() -> Reply {
    Err(Status::unavailable("down"))
}

async fn call(sdk: &yc_sdk::Sdk, o: CallOptions) -> Result<Echo, Error> {
    Client::new(sdk, SERVICE)
        .unwrap()
        .unary(ECHO, echo("x"), o)
        .await
}

fn method(f: impl FnOnce(&mut MethodRetry)) -> MethodRetry {
    let mut m = MethodRetry {
        initial_backoff: Some(Duration::from_millis(1)),
        max_backoff: Some(Duration::from_millis(1)),
        ..Default::default()
    };
    f(&mut m);
    m
}

fn config(throttling: Throttling, methods: &[(&str, MethodRetry)]) -> RetryConfig {
    RetryConfig {
        throttling,
        methods: methods
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect::<HashMap<_, _>>(),
    }
}

#[tokio::test]
async fn same_ids_on_every_attempt() {
    let (fake, n) = scripted(vec![unavailable, unavailable, ok]).await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    assert_eq!(call(&sdk, CallOptions::default()).await.unwrap().text, "ok");
    assert_eq!(n.load(SeqCst), 3);
    let calls = fake.calls(ECHO);
    for k in [
        "x-request-id",
        "x-client-trace-id",
        "idempotency-key",
        "authorization",
    ] {
        let v = calls[0].headers.get(k).unwrap();
        assert!(calls.iter().all(|c| c.headers.get(k).unwrap() == v), "{k}");
    }
}

#[tokio::test]
async fn retries_only_listed_codes() {
    let (fake, n) = scripted(vec![|| Err(Status::internal("x")), ok]).await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    let e = call(&sdk, CallOptions::default()).await.unwrap_err();
    assert_eq!(api(e).code, Code::Internal);
    assert_eq!(n.load(SeqCst), 1);

    let internal = || Err(Status::internal("x"));
    let (fake, n) = scripted(vec![internal, internal, ok]).await;
    let m = method(|m| m.codes = Some(vec![Code::Internal]));
    let cfg = config(Throttling::Temporary, &[(SERVICE, m)]);
    let sdk = fake.sdk().retry(cfg).build().unwrap();
    assert_eq!(call(&sdk, CallOptions::default()).await.unwrap().text, "ok");
    assert_eq!(n.load(SeqCst), 3);
}

#[tokio::test]
async fn method_key_beats_service_key() {
    let (fake, n) = scripted(vec![]).await;
    let cfg = config(
        Throttling::Persistent,
        &[
            (SERVICE, method(|m| m.max_attempts = Some(2))),
            (
                "yandex.cloud.test.v1.TestService/Echo",
                method(|m| m.max_attempts = Some(3)),
            ),
        ],
    );
    let sdk = fake.sdk().retry(cfg).build().unwrap();
    let e = call(&sdk, CallOptions::default()).await.unwrap_err();
    assert_eq!(api(e).code, Code::Unavailable);
    assert_eq!(n.load(SeqCst), 3);
}

#[tokio::test]
async fn max_attempts_one_disables_retries() {
    let (fake, n) = scripted(vec![]).await;
    let cfg = config(
        Throttling::Persistent,
        &[(SERVICE, method(|m| m.max_attempts = Some(1)))],
    );
    let sdk = fake.sdk().retry(cfg).build().unwrap();
    call(&sdk, CallOptions::default()).await.unwrap_err();
    assert_eq!(n.load(SeqCst), 1);
}

fn pushback(ms: &'static str) -> Status {
    let mut s = Status::unavailable("down");
    s.metadata_mut()
        .insert("grpc-retry-pushback-ms", ms.parse().unwrap());
    s
}

#[tokio::test]
async fn pushback_is_honored() {
    let (fake, n) = scripted(vec![|| Err(pushback("50")), ok]).await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    let t = Instant::now();
    call(&sdk, CallOptions::default()).await.unwrap();
    assert!(t.elapsed() >= Duration::from_millis(50));
    assert_eq!(n.load(SeqCst), 2);

    let (fake, n) = scripted(vec![|| Err(pushback("-1")), ok]).await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    call(&sdk, CallOptions::default()).await.unwrap_err();
    assert_eq!(n.load(SeqCst), 1);
}

#[tokio::test]
async fn budget_limits_attempts() {
    for (t, calls) in [(Throttling::Temporary, 3), (Throttling::Persistent, 10)] {
        let (fake, n) = scripted(vec![]).await;
        let cfg = config(t, &[(SERVICE, method(|m| m.max_attempts = Some(10)))]);
        let sdk = fake.sdk().retry(cfg).build().unwrap();
        call(&sdk, CallOptions::default()).await.unwrap_err();
        assert_eq!(n.load(SeqCst), calls, "{t:?}");
    }
}

#[derive(Clone)]
struct Buf(Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn connection_refused_is_retried() {
    let buf = Buf(Arc::default());
    let b = buf.clone();
    let sub = tracing_subscriber::fmt()
        .with_writer(move || b.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .finish();
    let _g = tracing::subscriber::set_default(sub);
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let fake = Fake::builder().start().await;
    let sdk = fake
        .sdk()
        .endpoint_override("yandex", format!("localhost:{port}"))
        .retry(fast_retry())
        .build()
        .unwrap();
    let e = call(&sdk, CallOptions::default()).await.unwrap_err();
    assert_eq!(api(e).code, Code::Unavailable);
    let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert_eq!(log.matches("retrying").count(), 2, "{log}");
}

async fn sleeper(pushback_ms: Option<&'static str>) -> Fake {
    Fake::builder()
        .unary(ECHO, move |_| async move {
            match pushback_ms {
                Some(ms) => Err(pushback(ms)),
                None => {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    ok()
                }
            }
        })
        .start()
        .await
}

fn timeout(ms: u64) -> CallOptions {
    CallOptions {
        timeout: Some(Duration::from_millis(ms)),
        ..Default::default()
    }
}

#[tokio::test]
async fn timeout_is_deadline_exceeded() {
    let fake = sleeper(None).await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    let t = Instant::now();
    let e = api(call(&sdk, timeout(200)).await.unwrap_err());
    assert_eq!(e.code, Code::DeadlineExceeded);
    assert!(t.elapsed() < Duration::from_secs(1));
    assert!(!e.request_id.is_empty());
}

#[tokio::test]
async fn pushback_does_not_outlive_deadline() {
    let fake = sleeper(Some("10000")).await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    let t = Instant::now();
    let e = api(call(&sdk, timeout(300)).await.unwrap_err());
    assert_eq!(e.code, Code::DeadlineExceeded);
    assert!(t.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn user_request_id_in_error() {
    let (fake, n) = scripted(vec![unavailable, unavailable, || {
        Err(Status::not_found("nope"))
    }])
    .await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    let o = CallOptions {
        headers: vec![("x-request-id".into(), "my-rid".into())],
        ..Default::default()
    };
    let e = api(call(&sdk, o).await.unwrap_err());
    assert_eq!(n.load(SeqCst), 3);
    for c in fake.calls(ECHO) {
        assert_eq!(c.headers.get("x-request-id").unwrap(), "my-rid");
    }
    assert_eq!(e.code, Code::NotFound);
    assert_eq!(e.request_id, "my-rid");
}

#[tokio::test]
async fn huge_timeout_does_not_panic() {
    let fake = Fake::builder()
        .unary(ECHO, |_| async { reply(&Echo { text: "ok".into() }) })
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    let o = CallOptions {
        timeout: Some(Duration::MAX),
        ..Default::default()
    };
    call(&sdk, o).await.unwrap();
}
