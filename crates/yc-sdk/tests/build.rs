use std::collections::HashMap;
use std::time::Duration;

use yc_sdk::{
    Error, Identity, MethodRetry, RetryConfig, Sdk, SdkBuilder, Throttling, TlsConfig,
    TransportOptions, iam_token,
};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/tls/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn base() -> SdkBuilder {
    Sdk::builder().credentials(iam_token("secret-token"))
}

fn config_err(b: SdkBuilder) -> String {
    match b.build().unwrap_err() {
        Error::Config(m) => m,
        e => panic!("{e:?}"),
    }
}

#[test]
fn builds_without_runtime() {
    base().build().unwrap();
    base()
        .discovery_url("localhost:8443")
        .endpoint_override("yandex.cloud.compute", "localhost:9000")
        .tls(TlsConfig {
            root_certs: Some(fixture("ca.pem")),
            client_identity: Some(Identity {
                cert: fixture("client.pem"),
                key: fixture("client.key"),
            }),
        })
        .transport(TransportOptions {
            max_receive_message_size: Some(1 << 20),
            tcp_nodelay: Some(true),
            ..Default::default()
        })
        .header("X-A", "v")
        .retry(RetryConfig {
            throttling: Throttling::Persistent,
            methods: HashMap::from([("yandex.cloud.compute.v1.X".into(), MethodRetry::default())]),
        })
        .poll_interval(Duration::from_secs(2))
        .build()
        .unwrap();
}

#[test]
fn rejects_bad_addresses() {
    for a in [
        "https://api.cloud.yandex.net:443",
        "api.cloud.yandex.net",
        "host:port",
        "host:99999",
        ":443",
    ] {
        assert!(config_err(base().discovery_url(a)).contains(a), "{a}");
        assert!(
            config_err(base().endpoint_override("yandex.cloud.compute", a)).contains(a),
            "{a}"
        );
    }
}

#[test]
fn rejects_bad_override_keys() {
    for k in ["", ".yandex", "yandex.", "yandex..cloud"] {
        config_err(base().endpoint_override(k, "host:443"));
    }
}

#[test]
fn header_rules() {
    assert!(config_err(base().header("Authorization", "x")).contains("authorization"));
    assert!(config_err(base().header("x-a-bin", "x")).contains("-bin"));
    config_err(base().header("bad key", "x"));
    config_err(base().header("x-a", "a\nb"));
    assert!(format!("{:?}", base().header("X-A", "secret-v").build().unwrap()).contains("x-a"));
}

#[test]
fn retry_is_validated() {
    config_err(base().retry(RetryConfig {
        methods: HashMap::from([("Service".into(), MethodRetry::default())]),
        ..Default::default()
    }));
}

#[test]
fn tls_pem_is_validated() {
    let roots = |b: &[u8]| TlsConfig {
        root_certs: Some(b.to_vec()),
        client_identity: None,
    };
    config_err(base().tls(roots(b"garbage")));
    config_err(base().tls(roots(&fixture("server.key"))));
    config_err(base().tls(TlsConfig {
        root_certs: None,
        client_identity: Some(Identity {
            cert: fixture("client.pem"),
            key: b"garbage".to_vec(),
        }),
    }));
}

#[test]
fn debug_hides_secrets() {
    let sdk = base().header("x-a", "secret-v").build().unwrap();
    let d = format!("{sdk:?}");
    for want in ["api.cloud.yandex.net:443", "x-a", "IamToken"] {
        assert!(d.contains(want), "{d}");
    }
    for no in ["secret-v", "secret-token"] {
        assert!(!d.contains(no), "{d}");
    }
    let id = Identity {
        cert: fixture("client.pem"),
        key: b"PRIVATE".to_vec(),
    };
    assert!(!format!("{id:?}").contains("PRIVATE"));
}
