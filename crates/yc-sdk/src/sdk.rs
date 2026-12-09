//! `Sdk`, its builder and config validation.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use tonic::metadata::{Ascii, MetadataKey, MetadataMap, MetadataValue};

use crate::channels::Channels;
use crate::credentials::TokenSource;
use crate::endpoints::{DEFAULT_DISCOVERY_URL, Resolver};
use crate::retry::Policies;
use crate::{Credentials, Error, Result, RetryConfig, default_credentials};

/// TLS settings; both fields are PEM.
#[derive(Clone, Debug, Default)]
pub struct TlsConfig {
    /// Trusted roots. When set, they replace the built-in public roots.
    pub root_certs: Option<Vec<u8>>,
    /// Client certificate for mTLS.
    pub client_identity: Option<Identity>,
}

/// A client certificate chain and its private key, both PEM.
#[derive(Clone, Default)]
pub struct Identity {
    /// Certificate chain, PEM.
    pub cert: Vec<u8>,
    /// Private key, PEM.
    pub key: Vec<u8>,
}

// The key is never printed.
impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity").finish_non_exhaustive()
    }
}

/// Channel options; `None` keeps the tonic default.
#[derive(Clone, Debug, Default)]
pub struct TransportOptions {
    /// Largest message accepted from the server, in bytes.
    pub max_receive_message_size: Option<usize>,
    /// Largest message sent to the server, in bytes.
    pub max_send_message_size: Option<usize>,
    /// Interval between HTTP/2 keep-alive pings.
    pub http2_keep_alive_interval: Option<Duration>,
    /// How long to wait for a keep-alive ping acknowledgement.
    pub keep_alive_timeout: Option<Duration>,
    /// Whether to send keep-alive pings on idle connections.
    pub keep_alive_while_idle: Option<bool>,
    /// Timeout of establishing a connection.
    pub connect_timeout: Option<Duration>,
    /// Whether to set `TCP_NODELAY`.
    pub tcp_nodelay: Option<bool>,
}

/// Entry point of the SDK: configuration, credentials and connections shared by all clients.
#[derive(Clone)]
pub struct Sdk(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    /// Lower-case, validated keys.
    pub headers: MetadataMap,
    pub retry: Policies,
    pub poll_interval: Duration,
    pub resolver: Resolver,
    pub credentials: TokenSource,
    pub channels: Channels,
}

impl fmt::Debug for Sdk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let i = &self.0;
        let names: Vec<&str> = i
            .headers
            .keys()
            .map(|k| match k {
                tonic::metadata::KeyRef::Ascii(k) => k.as_str(),
                tonic::metadata::KeyRef::Binary(k) => k.as_str(),
            })
            .collect();
        f.debug_struct("Sdk")
            .field("discovery_url", &i.resolver.discovery_url)
            .field("overrides", &i.resolver.overrides)
            .field("headers", &names)
            .field("credentials", &i.credentials)
            .finish_non_exhaustive()
    }
}

impl Sdk {
    /// Starts configuring an `Sdk`.
    pub fn builder() -> SdkBuilder {
        SdkBuilder::default()
    }
}

/// Collects settings; all checks run in [`SdkBuilder::build`].
pub struct SdkBuilder {
    credentials: Option<Credentials>,
    discovery_url: String,
    overrides: BTreeMap<String, String>,
    tls: TlsConfig,
    transport: TransportOptions,
    headers: Vec<(String, String)>,
    retry: RetryConfig,
    poll_interval: Duration,
}

impl Default for SdkBuilder {
    fn default() -> Self {
        SdkBuilder {
            credentials: None,
            discovery_url: DEFAULT_DISCOVERY_URL.to_owned(),
            overrides: BTreeMap::new(),
            tls: TlsConfig::default(),
            transport: TransportOptions::default(),
            headers: Vec::new(),
            retry: RetryConfig::default(),
            poll_interval: Duration::from_secs(1),
        }
    }
}

impl SdkBuilder {
    /// Default: [`default_credentials`].
    pub fn credentials(mut self, c: impl Into<Credentials>) -> Self {
        self.credentials = Some(c.into());
        self
    }

    /// `host:port` of the endpoint discovery service.
    pub fn discovery_url(mut self, url: impl Into<String>) -> Self {
        self.discovery_url = url.into();
        self
    }

    /// Pins a service (`yandex.cloud.compute`) or a method prefix to `host:port`.
    pub fn endpoint_override(
        mut self,
        name: impl Into<String>,
        address: impl Into<String>,
    ) -> Self {
        self.overrides.insert(name.into(), address.into());
        self
    }

    /// Sets the TLS configuration of all channels.
    pub fn tls(mut self, tls: TlsConfig) -> Self {
        self.tls = tls;
        self
    }

    /// Sets channel options (message sizes, keep-alive, timeouts).
    pub fn transport(mut self, t: TransportOptions) -> Self {
        self.transport = t;
        self
    }

    /// Adds a header sent with every call; a later call with the same key wins.
    pub fn header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((key.into(), value.into()));
        self
    }

    /// Sets the retry policy.
    pub fn retry(mut self, r: RetryConfig) -> Self {
        self.retry = r;
        self
    }

    /// Pause between polls of a long-running operation.
    pub fn poll_interval(mut self, d: Duration) -> Self {
        self.poll_interval = d;
        self
    }

    /// Validates the configuration. Needs neither network nor a tokio runtime.
    pub fn build(self) -> Result<Sdk> {
        split_address(&self.discovery_url)
            .map_err(|e| cfg(format!("discovery_url {:?}: {e}", self.discovery_url)))?;
        for (k, v) in &self.overrides {
            if k.split('.').any(str::is_empty) {
                return Err(cfg(format!(
                    "endpoint override key {k:?}: segments between dots must not be empty"
                )));
            }
            split_address(v).map_err(|e| cfg(format!("endpoint override {k:?}: {v:?}: {e}")))?;
        }
        let mut headers = MetadataMap::new();
        for (k, v) in &self.headers {
            let key = k.to_ascii_lowercase();
            if key == "authorization" {
                return Err(cfg("header authorization is set by the SDK".into()));
            }
            if key.ends_with("-bin") {
                return Err(cfg(format!(
                    "header {key:?}: -bin (binary) keys are not supported"
                )));
            }
            let name = MetadataKey::<Ascii>::from_bytes(key.as_bytes())
                .map_err(|_| cfg(format!("invalid header key {key:?}")))?;
            let value = MetadataValue::try_from(v.as_str())
                .map_err(|_| cfg(format!("invalid value of header {key:?}")))?;
            headers.insert(name, value);
        }
        let retry = Policies::new(&self.retry)?;
        if let Some(roots) = &self.tls.root_certs {
            check_certs(roots, "root_certs")?;
        }
        if let Some(id) = &self.tls.client_identity {
            check_certs(&id.cert, "client_identity.cert")?;
            PrivateKeyDer::from_pem_slice(&id.key).map_err(|e| {
                cfg(format!(
                    "client_identity.key: no valid private key in PEM: {e}"
                ))
            })?;
        }
        let credentials = self.credentials.unwrap_or_else(default_credentials);
        Ok(Sdk(Arc::new(Inner {
            headers,
            retry,
            poll_interval: self.poll_interval,
            resolver: Resolver::new(self.discovery_url, self.overrides),
            credentials: TokenSource::new(&credentials),
            channels: Channels::new(self.tls, self.transport, self.retry.throttling),
        })))
    }
}

fn cfg(m: String) -> Error {
    Error::Config(m)
}

fn check_certs(pem: &[u8], what: &str) -> Result<()> {
    let mut n = 0;
    for c in CertificateDer::pem_slice_iter(pem) {
        c.map_err(|e| cfg(format!("{what}: invalid PEM: {e}")))?;
        n += 1;
    }
    if n == 0 {
        return Err(cfg(format!("{what}: no certificates in PEM")));
    }
    Ok(())
}

/// Splits `host:port`: no scheme, numeric port.
pub(crate) fn split_address(s: &str) -> std::result::Result<(&str, u16), String> {
    let bad = || format!("address must be host:port without a scheme, got {s:?}");
    let (host, port) = s.rsplit_once(':').ok_or_else(bad)?;
    if host.is_empty() || host.contains(['/', ':']) {
        return Err(bad());
    }
    let port = port.parse().map_err(|_| bad())?;
    Ok((host, port))
}
