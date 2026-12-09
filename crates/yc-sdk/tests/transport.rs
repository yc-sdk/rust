mod common;

use common::*;
use yc_sdk::__private::{CallOptions, Client};
use yc_sdk::{Code, Error, TlsConfig, TransportOptions};

const LIST: &str = "/yandex.cloud.endpoint.ApiEndpointService/List";
const CREATE: &str = "/yandex.cloud.iam.v1.IamTokenService/Create";

fn echo(text: &str) -> Echo {
    Echo { text: text.into() }
}

fn api(e: Error) -> Box<yc_sdk::ApiError> {
    match e {
        Error::Api(a) => a,
        e => panic!("not an API error: {e:?}"),
    }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/tls/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[tokio::test]
async fn unary_sends_token_headers_and_ids() {
    let fake = Fake::builder()
        .unary(ECHO, |c| async move { reply(&decode::<Echo>(&c.body[0])) })
        .start()
        .await;
    let sdk = fake.sdk().header("X-A", "1").build().unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let o = CallOptions {
        headers: vec![("x-b".into(), "2".into())],
        ..Default::default()
    };
    let r: Echo = c.unary(ECHO, echo("hi"), o).await.unwrap();
    assert_eq!(r.text, "hi");
    let h = &fake.calls(ECHO)[0].headers;
    assert_eq!(h.get("x-a").unwrap(), "1");
    assert_eq!(h.get("x-b").unwrap(), "2");
    assert_eq!(h.get("authorization").unwrap(), "Bearer test-token");
    for k in ["x-request-id", "x-client-trace-id", "idempotency-key"] {
        uuid_v4(h.get(k).unwrap().to_str().unwrap());
    }
}

#[tokio::test]
async fn unauthenticated_methods_send_no_token() {
    let fake = Fake::builder()
        .unary(LIST, |c| async move { reply(&decode::<Echo>(&c.body[0])) })
        .unary(
            CREATE,
            |c| async move { reply(&decode::<Echo>(&c.body[0])) },
        )
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    for (service, path) in [
        ("yandex.cloud.endpoint.ApiEndpointService", LIST),
        ("yandex.cloud.iam.v1.IamTokenService", CREATE),
    ] {
        let c = Client::new(&sdk, service).unwrap();
        let _: Echo = c
            .unary(path, echo("x"), CallOptions::default())
            .await
            .unwrap();
        let calls = fake.calls(path);
        assert_eq!(calls.len(), 1);
        assert!(calls[0].headers.get("authorization").is_none(), "{path}");
    }
}

#[tokio::test]
async fn api_error_carries_call_fields() {
    let fake = Fake::builder()
        .unary(ECHO, |_| async {
            let info = yc_sdk::google::rpc::RequestInfo {
                request_id: "ri".into(),
                ..Default::default()
            };
            let status = yc_sdk::google::rpc::Status {
                code: 5,
                message: "nf".into(),
                details: vec![prost_types::Any::from_msg(&info).unwrap()],
            };
            let mut md = tonic::metadata::MetadataMap::new();
            md.insert("x-server-trace-id", "st".parse().unwrap());
            Err(tonic::Status::with_details_and_metadata(
                tonic::Code::NotFound,
                "nf",
                prost::bytes::Bytes::from(prost::Message::encode_to_vec(&status)),
                md,
            ))
        })
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let e = c
        .unary::<_, Echo>(ECHO, echo("x"), CallOptions::default())
        .await
        .unwrap_err();
    let a = api(e);
    assert_eq!(a.code, Code::NotFound);
    assert_eq!(a.message, "nf");
    assert!(!a.decoded().is_empty());
    let sent = fake.calls(ECHO)[0]
        .headers
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(a.request_id, sent);
    assert_eq!(a.method, ECHO);
    assert_eq!(a.endpoint, fake.addr);
    assert_eq!(a.server_trace_id.as_deref(), Some("st"));
}

#[tokio::test]
async fn undecodable_response_is_internal() {
    let fake = Fake::builder()
        .unary(ECHO, |_| async {
            Ok(tonic::Response::new(prost::bytes::Bytes::from_static(&[
                0xff, 0xff,
            ])))
        })
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let e = c
        .unary::<_, Echo>(ECHO, echo("x"), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(api(e).code, Code::Internal);
}

#[tokio::test]
async fn connection_refused_is_unavailable() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let fake = Fake::builder().start().await;
    let sdk = fake
        .sdk()
        .endpoint_override("yandex", format!("localhost:{port}"))
        .build()
        .unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let e = c
        .unary::<_, Echo>(ECHO, echo("x"), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(api(e).code, Code::Unavailable);
}

#[tokio::test]
async fn mtls_client_identity() {
    let fake = Fake::builder()
        .unary(ECHO, |c| async move { reply(&decode::<Echo>(&c.body[0])) })
        .require_client_cert()
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let e = c
        .unary::<_, Echo>(ECHO, echo("x"), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(api(e).code, Code::Unavailable);

    let sdk = fake
        .sdk()
        .tls(TlsConfig {
            root_certs: Some(fixture("ca.pem")),
            client_identity: Some(yc_sdk::Identity {
                cert: fixture("client.pem"),
                key: fixture("client.key"),
            }),
        })
        .build()
        .unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let r: Echo = c
        .unary(ECHO, echo("x"), CallOptions::default())
        .await
        .unwrap();
    assert_eq!(r.text, "x");
}

#[tokio::test]
async fn max_receive_message_size_applies() {
    let fake = Fake::builder()
        .unary(ECHO, |_| async { reply(&echo(&"a".repeat(1024))) })
        .start()
        .await;
    let sdk = fake
        .sdk()
        .transport(TransportOptions {
            max_receive_message_size: Some(16),
            ..Default::default()
        })
        .build()
        .unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    let e = c
        .unary::<_, Echo>(ECHO, echo("x"), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(api(e).code, Code::OutOfRange);
}

#[test]
fn client_new_without_runtime_and_fail_fast() {
    let sdk = yc_sdk::Sdk::builder()
        .credentials(yc_sdk::iam_token("t"))
        .endpoint_override("yandex", "localhost:1")
        .build()
        .unwrap();
    assert!(Client::new(&sdk, SERVICE).is_ok());

    let sdk = yc_sdk::Sdk::builder()
        .credentials(yc_sdk::iam_token("t"))
        .build()
        .unwrap();
    let e = Client::new(&sdk, "yandex.cloud.nope.v1.S").unwrap_err();
    assert!(matches!(e, Error::Endpoint { .. }));
    assert!(e.to_string().contains(
        r#"no endpoint for yandex.cloud.nope.v1.S: set Sdk::builder().endpoint_override("yandex.cloud.nope.v1.S", "host:port")"#
    ));
}
