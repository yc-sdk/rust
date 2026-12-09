//! Service account authorized key: parsing and the PS256 JWT for the IAM token exchange.

use super::Token;
use crate::call::{self, Route, internal_options};
use crate::iam::v1::create_iam_token_request::Identity;
use crate::iam::v1::{CreateIamTokenRequest, CreateIamTokenResponse};
use crate::{Error, Result, Sdk};
use rustls::SignatureScheme;
use rustls::pki_types::PrivateKeyDer;
use rustls::pki_types::pem::PemObject;
use serde::Deserialize;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const AUDIENCE: &str = "https://iam.api.cloud.yandex.net/iam/v1/tokens";

pub(crate) struct ServiceAccountKey {
    pub id: String,
    pub service_account_id: String,
    signer: Box<dyn rustls::sign::Signer>,
}

#[derive(Deserialize)]
struct RawKey {
    #[serde(default)]
    id: String,
    #[serde(default)]
    service_account_id: String,
    #[serde(default)]
    private_key: String,
}

fn invalid(
    message: impl Into<String>,
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
) -> Error {
    Error::Credentials {
        message: format!("invalid service account key: {}", message.into()),
        source,
    }
}

impl ServiceAccountKey {
    pub fn parse(json: &[u8]) -> Result<ServiceAccountKey> {
        let raw: RawKey = serde_json::from_slice(json)
            .map_err(|e| {
            // Neither `{e}` nor a `source`: serde repeats the whole offending string value, and a
            // double-encoded key file would put the PEM into the message.
            invalid(
                format!(
                    "not valid JSON ({:?} error at line {}, column {})",
                    e.classify(),
                    e.line(),
                    e.column()
                ),
                None,
            )
        })?;
        for (name, value) in [
            ("id", &raw.id),
            ("service_account_id", &raw.service_account_id),
            ("private_key", &raw.private_key),
        ] {
            if value.is_empty() {
                return Err(invalid(format!("field `{name}` is empty or missing"), None));
            }
        }
        // The PEM parser skips the `PLEASE DO NOT REMOVE THIS LINE!` prefix line on its own.
        let der = PrivateKeyDer::from_pem_slice(raw.private_key.as_bytes())
            .map_err(|e| invalid(format!("cannot parse private_key: {e}"), Some(Arc::new(e))))?;
        let key = rustls::crypto::ring::sign::any_supported_type(&der)
            .map_err(|e| invalid(format!("unsupported private_key: {e}"), Some(Arc::new(e))))?;
        let signer = key
            .choose_scheme(&[SignatureScheme::RSA_PSS_SHA256])
            .ok_or_else(|| invalid("private_key is not an RSA key", None))?;
        Ok(ServiceAccountKey {
            id: raw.id,
            service_account_id: raw.service_account_id,
            signer,
        })
    }

    /// A PS256 JWT for the IAM token exchange, valid for one hour from `now`.
    pub fn jwt(&self, now: SystemTime) -> Result<String> {
        let iat = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let header = serde_json::json!({"typ": "JWT", "alg": "PS256", "kid": self.id});
        let claims = serde_json::json!({
            "iss": self.service_account_id, "aud": AUDIENCE, "iat": iat, "exp": iat + 3600,
        });
        let input = format!(
            "{}.{}",
            base64url(header.to_string().as_bytes()),
            base64url(claims.to_string().as_bytes())
        );
        let sig = self
            .signer
            .sign(input.as_bytes())
            .map_err(|e| Error::Credentials {
                message: format!("cannot sign JWT: {e}"),
                source: Some(Arc::new(e)),
            })?;
        Ok(format!("{input}.{}", base64url(&sig)))
    }
}

/// Exchanges the key for an IAM token: a JWT sent to `IamTokenService/Create` without a token.
pub(crate) async fn exchange(sdk: &Sdk, key: &ServiceAccountKey) -> Result<Token> {
    let jwt = key.jwt(SystemTime::now())?;
    let req = CreateIamTokenRequest {
        identity: Some(Identity::Jwt(jwt)),
    };
    let (res, _): (CreateIamTokenResponse, _) = call::unary(
        sdk,
        "/yandex.cloud.iam.v1.IamTokenService/Create",
        &req,
        internal_options(),
        Route::Resolve,
    )
    .await?;
    let invalid = |m: &str| Error::Credentials {
        message: format!("invalid IAM token response: {m}"),
        source: None,
    };
    let expires_at = res
        .expires_at
        .ok_or_else(|| invalid("expires_at is missing"))?;
    Ok(Token {
        value: res.iam_token,
        expires_at: SystemTime::try_from(expires_at).map_err(|_| invalid("bad expires_at"))?,
    })
}

/// RFC 4648 section 5, without padding.
pub(crate) fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use serde_json::{Value, json};
    use std::time::{Duration, UNIX_EPOCH};

    const KEY_JSON: &[u8] = include_bytes!("../../tests/fixtures/sa/sa-key.json");
    const SA_PUBLIC_DER: &[u8] = include_bytes!("../../tests/fixtures/sa/sa-public.der");
    const PKCS1: &str = include_str!("../../tests/fixtures/sa/sa-pkcs1.pem");
    const EC: &str = include_str!("../../tests/fixtures/sa/ec-key.pem");

    fn key_json(private_key: &str) -> Vec<u8> {
        json!({"id": "test-key-id", "service_account_id": "test-sa-id", "private_key": private_key})
            .to_string()
            .into_bytes()
    }

    fn b64url_decode(s: &str) -> Vec<u8> {
        let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
        for c in s.bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'-' => 62,
                b'_' => 63,
                _ => panic!("bad char"),
            };
            acc = acc << 6 | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        out
    }

    fn json_of(s: &str) -> Value {
        serde_json::from_slice(&b64url_decode(s)).unwrap()
    }

    #[test]
    fn base64url_vectors() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn parses_key_with_prefix_line() {
        let k = ServiceAccountKey::parse(KEY_JSON).unwrap();
        assert_eq!(
            (k.id.as_str(), k.service_account_id.as_str()),
            ("test-key-id", "test-sa-id")
        );
    }

    #[test]
    fn parses_pkcs1() {
        ServiceAccountKey::parse(&key_json(PKCS1)).unwrap();
    }

    #[test]
    fn rejects_bad_keys() {
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (b"not json".to_vec(), "not valid JSON"),
            (
                json!({"id": "", "service_account_id": "s", "private_key": PKCS1})
                    .to_string()
                    .into_bytes(),
                "field `id` is empty",
            ),
            (
                json!({"id": "i", "private_key": PKCS1})
                    .to_string()
                    .into_bytes(),
                "field `service_account_id`",
            ),
            (key_json("garbage"), "cannot parse private_key"),
            (key_json(EC), "not an RSA key"),
        ];
        for (input, text) in cases {
            let err = ServiceAccountKey::parse(&input).err().expect("must fail");
            assert!(matches!(err, Error::Credentials { .. }), "{err:?}");
            assert!(err.to_string().contains(text), "{err}");
        }
    }

    #[test]
    fn double_encoded_key_does_not_leak() {
        let inner = String::from_utf8(KEY_JSON.to_vec()).unwrap();
        assert!(inner.contains("BEGIN"));
        let double = serde_json::to_vec(&inner).unwrap();
        let err = ServiceAccountKey::parse(&double).err().unwrap();
        assert!(matches!(err, Error::Credentials { .. }));
        for text in [format!("{err}"), format!("{err:?}")] {
            assert!(!text.contains("BEGIN"), "{text}");
        }
    }

    #[test]
    fn jwt_header_claims_and_signature() {
        let key = ServiceAccountKey::parse(KEY_JSON).unwrap();
        let jwt = key
            .jwt(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        let [h, c, s]: [&str; 3] = jwt.split('.').collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(
            json_of(h),
            json!({"typ": "JWT", "alg": "PS256", "kid": "test-key-id"})
        );
        assert_eq!(
            json_of(c),
            json!({"iss": "test-sa-id", "aud": "https://iam.api.cloud.yandex.net/iam/v1/tokens", "iat": 1_700_000_000, "exp": 1_700_003_600})
        );
        ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PSS_2048_8192_SHA256,
            SA_PUBLIC_DER,
        )
        .verify(format!("{h}.{c}").as_bytes(), &b64url_decode(s))
        .unwrap();
    }
}
