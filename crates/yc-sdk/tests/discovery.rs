mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use common::*;
use tonic::Status;
use yc_sdk::__private::{CallOptions, Client};
use yc_sdk::{Error, MethodRetry, RetryConfig, Sdk};

use yc_sdk::endpoint::{ApiEndpoint, ListApiEndpointsResponse};
use yc_sdk::iam::v1::{CreateIamTokenRequest, CreateIamTokenResponse};

const LIST: &str = "/yandex.cloud.endpoint.ApiEndpointService/List";
const CREATE: &str = "/yandex.cloud.iam.v1.IamTokenService/Create";

/// A fake that lists `iam` (unless `empty`) and serves `IamTokenService/Create`.
async fn fake(empty: bool, fail_first: usize) -> Fake {
    fake_with(empty, fail_first, Duration::ZERO).await
}

/// Like `fake(false, 0)`, but `List` answers only after `delay`.
async fn slow_fake(delay: Duration) -> Fake {
    fake_with(false, 0, delay).await
}

async fn fake_with(empty: bool, fail_first: usize, delay: Duration) -> Fake {
    let n = Arc::new(AtomicUsize::new(0));
    let fake = Arc::new(tokio::sync::OnceCell::<String>::new());
    let addr = fake.clone();
    let f = Fake::builder()
        .unary(LIST, move |_| {
            let first = n.fetch_add(1, SeqCst) < fail_first;
            let addr = addr.get().cloned().unwrap_or_default();
            async move {
                tokio::time::sleep(delay).await;
                if first {
                    return Err(Status::unavailable("down"));
                }
                let endpoints = if empty {
                    vec![]
                } else {
                    vec![ApiEndpoint {
                        id: "iam".into(),
                        address: addr,
                    }]
                };
                reply(&ListApiEndpointsResponse {
                    endpoints,
                    ..Default::default()
                })
            }
        })
        .unary(CREATE, |_| async {
            reply(&CreateIamTokenResponse {
                iam_token: "t".into(),
                ..Default::default()
            })
        })
        .start()
        .await;
    fake.set(f.addr.clone()).unwrap();
    f
}

fn sdk(f: &Fake) -> Sdk {
    let mut r = RetryConfig::default();
    r.methods.insert(
        "yandex.cloud.endpoint.ApiEndpointService".into(),
        MethodRetry {
            max_attempts: Some(1),
            ..Default::default()
        },
    );
    f.sdk_no_overrides().retry(r).build().unwrap()
}

async fn create(sdk: &Sdk) -> Result<CreateIamTokenResponse, Error> {
    create_with(sdk, CallOptions::default()).await
}

async fn create_within(sdk: &Sdk, t: Duration) -> Result<CreateIamTokenResponse, Error> {
    let opts = CallOptions {
        timeout: Some(t),
        ..Default::default()
    };
    create_with(sdk, opts).await
}

async fn create_with(sdk: &Sdk, opts: CallOptions) -> Result<CreateIamTokenResponse, Error> {
    Client::new(sdk, "yandex.cloud.iam.v1.IamTokenService")
        .unwrap()
        .unary::<CreateIamTokenRequest, CreateIamTokenResponse>(
            CREATE,
            CreateIamTokenRequest::default(),
            opts,
        )
        .await
}

#[tokio::test]
async fn discovery_survives_caller_deadline() {
    let f = slow_fake(Duration::from_millis(300)).await;
    let sdk = sdk(&f);
    assert!(
        create_within(&sdk, Duration::from_millis(50))
            .await
            .is_err()
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    create(&sdk).await.unwrap();
    assert_eq!(f.calls(LIST).len(), 1);
}

#[tokio::test]
async fn short_deadlines_share_one_discovery() {
    let f = slow_fake(Duration::from_millis(300)).await;
    let sdk = sdk(&f);
    let (a, b) = tokio::join!(
        create_within(&sdk, Duration::from_millis(50)),
        create_within(&sdk, Duration::from_millis(50)),
    );
    assert!(a.is_err() && b.is_err());
    tokio::time::sleep(Duration::from_millis(400)).await;
    create(&sdk).await.unwrap();
    assert_eq!(f.calls(LIST).len(), 1);
}

#[tokio::test]
async fn dropped_caller_does_not_cancel_discovery() {
    let f = slow_fake(Duration::from_millis(300)).await;
    let sdk = sdk(&f);
    let s = sdk.clone();
    let task = tokio::spawn(async move { create(&s).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    task.abort();
    tokio::time::sleep(Duration::from_millis(400)).await;
    create(&sdk).await.unwrap();
    assert_eq!(f.calls(LIST).len(), 1);
}

#[tokio::test]
async fn id_resolves_via_discovery() {
    let f = fake(false, 0).await;
    let sdk = sdk(&f);
    assert_eq!(create(&sdk).await.unwrap().iam_token, "t");
    let calls = f.calls(LIST);
    assert_eq!(calls.len(), 1);
    assert!(calls[0].headers.get("authorization").is_none());
}

#[tokio::test]
async fn discovery_is_single_flight() {
    let f = fake(false, 0).await;
    let sdk = sdk(&f);
    let rs = futures_join(&sdk).await;
    assert!(rs.iter().all(Result::is_ok));
    assert_eq!(f.calls(LIST).len(), 1);
}

async fn futures_join(sdk: &Sdk) -> Vec<Result<CreateIamTokenResponse, Error>> {
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let sdk = sdk.clone();
            tokio::spawn(async move { create(&sdk).await })
        })
        .collect();
    let mut out = vec![];
    for h in handles {
        out.push(h.await.unwrap());
    }
    out
}

#[tokio::test]
async fn discovery_result_is_cached() {
    let f = fake(false, 0).await;
    let sdk = sdk(&f);
    create(&sdk).await.unwrap();
    create(&sdk).await.unwrap();
    assert_eq!(f.calls(LIST).len(), 1);
}

#[tokio::test]
async fn custom_discovery_failure_is_not_cached() {
    use std::error::Error as _;
    let f = fake(false, 1).await;
    let sdk = sdk(&f);
    let e = create(&sdk).await.unwrap_err();
    assert!(matches!(e, Error::Endpoint { .. }), "{e:?}");
    assert!(e.source().is_some());
    create(&sdk).await.unwrap();
    assert_eq!(f.calls(LIST).len(), 2);
}

#[tokio::test]
async fn missing_id_is_endpoint_error() {
    let f = fake(true, 0).await;
    let sdk = sdk(&f);
    let e = create(&sdk).await.unwrap_err();
    assert!(matches!(e, Error::Endpoint { .. }), "{e:?}");
    assert_eq!(
        e.to_string(),
        format!(
            r#"endpoint id "iam" is not in the discovery response from {}; set `endpoint_override` for this service"#,
            f.addr
        )
    );
}
