mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use yc_sdk::__private::{CallOptions, Client};
use yc_sdk::Error;
use yc_sdk::iam::v1::create_iam_token_request::Identity;
use yc_sdk::iam::v1::{CreateIamTokenRequest, CreateIamTokenResponse};
use yc_sdk::service_account_key;

const CREATE: &str = "/yandex.cloud.iam.v1.IamTokenService/Create";
const KEY_JSON: &[u8] = include_bytes!("fixtures/sa/sa-key.json");
const SA_PUBLIC_DER: &[u8] = include_bytes!("fixtures/sa/sa-public.der");

fn b64url_decode(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => panic!("not base64url"),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn verify_jwt(jwt: &str) {
    let [h, c, s]: [&str; 3] = jwt.split('.').collect::<Vec<_>>().try_into().unwrap();
    let header: serde_json::Value = serde_json::from_slice(&b64url_decode(h)).unwrap();
    let claims: serde_json::Value = serde_json::from_slice(&b64url_decode(c)).unwrap();
    assert_eq!(header["kid"], "test-key-id");
    assert_eq!(header["alg"], "PS256");
    assert_eq!(claims["iss"], "test-sa-id");
    assert_eq!(
        claims["aud"],
        "https://iam.api.cloud.yandex.net/iam/v1/tokens"
    );
    assert_eq!(
        claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap(),
        3600
    );
    ring::signature::UnparsedPublicKey::new(
        &ring::signature::RSA_PSS_2048_8192_SHA256,
        SA_PUBLIC_DER,
    )
    .verify(format!("{h}.{c}").as_bytes(), &b64url_decode(s))
    .expect("bad signature");
}

fn in_one_hour() -> prost_types::Timestamp {
    let secs = SystemTime::now()
        .checked_add(Duration::from_secs(3600))
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    prost_types::Timestamp {
        seconds: secs as i64,
        nanos: 0,
    }
}

async fn echo_call(sdk: &yc_sdk::Sdk) -> Result<Echo, Error> {
    Client::new(sdk, SERVICE)
        .unwrap()
        .unary(ECHO, Echo { text: "x".into() }, CallOptions::default())
        .await
}

#[tokio::test]
async fn service_account_key_exchange() {
    let creates = Arc::new(AtomicUsize::new(0));
    let n = creates.clone();
    let fake = Fake::builder()
        .unary(CREATE, move |call| {
            n.fetch_add(1, SeqCst);
            assert!(call.headers.get("authorization").is_none());
            let req: CreateIamTokenRequest = decode(&call.body[0]);
            let Some(Identity::Jwt(jwt)) = req.identity else {
                panic!("no jwt")
            };
            verify_jwt(&jwt);
            let r = reply(&CreateIamTokenResponse {
                iam_token: "sa-token".into(),
                expires_at: Some(in_one_hour()),
            });
            async move { r }
        })
        .unary(ECHO, |call| {
            let r = reply(&Echo {
                text: call
                    .headers
                    .get("authorization")
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .into(),
            });
            async move { r }
        })
        .start()
        .await;
    let sdk = fake
        .sdk()
        .credentials(service_account_key(KEY_JSON).unwrap())
        .build()
        .unwrap();
    for _ in 0..2 {
        assert_eq!(echo_call(&sdk).await.unwrap().text, "Bearer sa-token");
    }
    assert_eq!(creates.load(SeqCst), 1);
}

#[tokio::test]
async fn missing_expires_at_is_credentials_error() {
    let fake = Fake::builder()
        .unary(CREATE, |_| async {
            reply(&CreateIamTokenResponse {
                iam_token: "sa-token".into(),
                expires_at: None,
            })
        })
        .unary(ECHO, |_| async { reply(&Echo::default()) })
        .start()
        .await;
    let sdk = fake
        .sdk()
        .credentials(service_account_key(KEY_JSON).unwrap())
        .build()
        .unwrap();
    let e = echo_call(&sdk).await.unwrap_err();
    assert!(matches!(e, Error::Credentials { .. }), "{e:?}");
}
