//! Credentials: where IAM tokens come from.

mod metadata;
mod service_account;

use crate::single_flight::SingleFlight;
use crate::{Error, Result, Sdk};
use metadata::MetadataUrl;
use service_account::ServiceAccountKey;
use std::fmt;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// A source of IAM tokens implemented by the user.
///
/// The SDK does not cache tokens of a custom provider.
pub trait CredentialsProvider: Send + Sync {
    /// Returns an IAM token.
    fn get_token(&self) -> impl Future<Output = Result<String>> + Send;
}

/// Object-safe wrapper around [`CredentialsProvider`].
pub(crate) trait DynProvider: Send + Sync {
    fn get_token(&self) -> Pin<Box<dyn Future<Output = Result<String>> + Send + '_>>;
}

impl<T: CredentialsProvider> DynProvider for T {
    fn get_token(&self) -> Pin<Box<dyn Future<Output = Result<String>> + Send + '_>> {
        Box::pin(CredentialsProvider::get_token(self))
    }
}

/// Description of a credentials source; token state lives in the `Sdk`, not here.
///
/// Create one with [`iam_token`], [`service_account_key`], [`metadata_service`],
/// [`default_credentials`] or from a [`CredentialsProvider`] via `Into`.
#[derive(Clone)]
pub struct Credentials(pub(crate) Kind);

#[derive(Clone)]
pub(crate) enum Kind {
    IamToken(String),
    ServiceAccountKey(Arc<ServiceAccountKey>),
    Metadata(MetadataUrl),
    Default,
    Custom(Arc<dyn DynProvider>),
}

// Shows only the kind of the source: never a token or key material.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Kind::IamToken(_) => "IamToken",
            Kind::ServiceAccountKey(_) => "ServiceAccountKey",
            Kind::Metadata(_) => "Metadata",
            Kind::Default => "Default",
            Kind::Custom(_) => "Custom",
        })
    }
}

impl<T: CredentialsProvider + 'static> From<T> for Credentials {
    fn from(provider: T) -> Self {
        Credentials(Kind::Custom(Arc::new(provider)))
    }
}

/// An IAM token is used while it has more than this left.
const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub(crate) struct Token {
    pub value: String,
    pub expires_at: SystemTime,
}

// Never prints the token value.
impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Token")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Cached token of a refreshable source (service account key, metadata service).
pub(crate) struct TokenCache {
    current: Mutex<Option<Token>>,
    flight: SingleFlight<Token>,
}

impl TokenCache {
    pub fn new() -> Self {
        TokenCache {
            current: Mutex::new(None),
            flight: SingleFlight::new(),
        }
    }

    /// Returns the cached token while it is fresh, otherwise refreshes it (one refresh at a
    /// time). A failed refresh falls back to the current token if it has not expired yet.
    pub async fn get<F, Fut>(&self, refresh: F) -> Result<String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Token>>,
    {
        let current = self.current.lock().unwrap().clone();
        if let Some(t) = &current
            && SystemTime::now() + REFRESH_MARGIN < t.expires_at
        {
            return Ok(t.value.clone());
        }
        let refreshed = self
            .flight
            .run(|| async {
                let r = match tokio::time::timeout(crate::INTERNAL_TIMEOUT, refresh()).await {
                    Ok(r) => r.map_err(Error::into_credentials),
                    Err(_) => Err(Error::Credentials {
                        message: "IAM token refresh timed out".into(),
                        source: None,
                    }),
                }?;
                *self.current.lock().unwrap() = Some(r.clone());
                Ok(r)
            })
            .await;
        match refreshed {
            Ok(t) => Ok(t.value),
            // Re-read: a concurrent refresh may have replaced the token meanwhile.
            Err(e) => match self.current.lock().unwrap().clone().or(current) {
                Some(t) if SystemTime::now() < t.expires_at => {
                    tracing::warn!(
                        error = %e,
                        "IAM token refresh failed, using the current token until it expires"
                    );
                    Ok(t.value)
                }
                _ => Err(e),
            },
        }
    }
}

/// How a cached source gets a new token.
pub(crate) enum Refresh {
    ServiceAccount(Arc<ServiceAccountKey>),
    Metadata(MetadataUrl),
}

type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The default-credentials chain: the first source that works is pinned for the life of the `Sdk`.
pub(crate) struct DefaultChain {
    env: EnvFn,
    metadata: MetadataUrl,
    pinned: tokio::sync::OnceCell<TokenSource>,
}

impl DefaultChain {
    pub fn from_env() -> DefaultChain {
        DefaultChain::new(
            |k| std::env::var(k).ok(),
            MetadataUrl::parse(metadata::DEFAULT_METADATA_URL)
                .expect("the default metadata URL is valid"),
        )
    }

    pub(crate) fn new(
        env: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
        metadata: MetadataUrl,
    ) -> DefaultChain {
        DefaultChain {
            env: Arc::new(env),
            metadata,
            pinned: tokio::sync::OnceCell::new(),
        }
    }

    /// Env token, then key file (both by valid configuration), then the metadata service
    /// (only after it has returned a token).
    pub(crate) async fn pick(&self, sdk: &Sdk) -> Result<TokenSource> {
        let var = |k: &str| self.env.as_ref()(k).filter(|v| !v.is_empty());
        let mut reasons = Vec::new();
        match var("YC_IAM_TOKEN") {
            Some(t) => return Ok(TokenSource::Static(t)),
            None => reasons.push("YC_IAM_TOKEN is not set".to_string()),
        }
        match var("YC_SERVICE_ACCOUNT_KEY_FILE") {
            Some(path) => match service_account_key_file(&path) {
                Ok(c) => return Ok(TokenSource::new(&c)),
                Err(e) => reasons.push(format!("YC_SERVICE_ACCOUNT_KEY_FILE is invalid: {e}")),
            },
            None => reasons.push("YC_SERVICE_ACCOUNT_KEY_FILE is not set".to_string()),
        }
        let md = TokenSource::new(&Credentials(Kind::Metadata(self.metadata.clone())));
        match md.token(sdk).await {
            Ok(_) => return Ok(md),
            Err(e) => reasons.push(e.to_string()),
        }
        Err(Error::Credentials {
            message: format!("no credentials found: {}", reasons.join("; ")),
            source: None,
        })
    }

    pub async fn token(&self, sdk: &Sdk) -> Result<String> {
        let src = self.pinned.get_or_try_init(|| self.pick(sdk)).await?;
        Box::pin(src.token(sdk)).await
    }
}

/// Token state of one `Credentials` inside an `Sdk`.
// One value per credentials in an `Sdk`: the size difference does not matter.
#[allow(clippy::large_enum_variant)]
pub(crate) enum TokenSource {
    Static(String),
    Cached { refresh: Refresh, cache: TokenCache },
    Custom(Arc<dyn DynProvider>),
    Default(Box<DefaultChain>),
}

// Shows only the kind of the source, like `Credentials`.
impl fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TokenSource::Static(_) => "IamToken",
            TokenSource::Cached {
                refresh: Refresh::ServiceAccount(_),
                ..
            } => "ServiceAccountKey",
            TokenSource::Cached {
                refresh: Refresh::Metadata(_),
                ..
            } => "Metadata",
            TokenSource::Custom(_) => "Custom",
            TokenSource::Default(_) => "Default",
        })
    }
}

impl TokenSource {
    pub fn new(c: &Credentials) -> TokenSource {
        let cached = |refresh| TokenSource::Cached {
            refresh,
            cache: TokenCache::new(),
        };
        match &c.0 {
            Kind::IamToken(t) => TokenSource::Static(t.clone()),
            Kind::ServiceAccountKey(k) => cached(Refresh::ServiceAccount(k.clone())),
            Kind::Metadata(u) => cached(Refresh::Metadata(u.clone())),
            Kind::Custom(p) => TokenSource::Custom(p.clone()),
            Kind::Default => TokenSource::Default(Box::new(DefaultChain::from_env())),
        }
    }

    pub async fn token(&self, sdk: &Sdk) -> Result<String> {
        match self {
            TokenSource::Static(t) => Ok(t.clone()),
            TokenSource::Cached { refresh, cache } => {
                cache
                    .get(|| async {
                        match refresh {
                            Refresh::Metadata(url) => metadata::fetch(url).await,
                            Refresh::ServiceAccount(k) => {
                                Box::pin(service_account::exchange(sdk, k)).await
                            }
                        }
                    })
                    .await
            }
            TokenSource::Custom(p) => p.get_token().await.map_err(Error::into_credentials),
            TokenSource::Default(chain) => Box::pin(chain.token(sdk)).await,
        }
    }
}

/// A ready IAM token, returned as is, without caching.
pub fn iam_token(token: impl Into<String>) -> Credentials {
    Credentials(Kind::IamToken(token.into()))
}

/// A service account authorized key (the JSON file from `yc iam key create`), checked right away.
pub fn service_account_key(json: impl AsRef<[u8]>) -> Result<Credentials> {
    Ok(Credentials(Kind::ServiceAccountKey(Arc::new(
        ServiceAccountKey::parse(json.as_ref())?,
    ))))
}

/// Like [`service_account_key`], reading the JSON from a file (synchronously).
pub fn service_account_key_file(path: impl AsRef<Path>) -> Result<Credentials> {
    let path = path.as_ref();
    let json = std::fs::read(path).map_err(|e| Error::Credentials {
        message: format!(
            "cannot read service account key file {}: {e}",
            path.display()
        ),
        source: Some(Arc::new(e)),
    })?;
    service_account_key(json)
}

/// The instance metadata service at the default address.
pub fn metadata_service() -> Credentials {
    Credentials(Kind::Metadata(
        MetadataUrl::parse(metadata::DEFAULT_METADATA_URL)
            .expect("the default metadata URL is valid"),
    ))
}

/// The metadata service at `url`, which must look like `http://host[:port]/path`.
pub fn metadata_service_at(url: &str) -> Result<Credentials> {
    Ok(Credentials(Kind::Metadata(MetadataUrl::parse(url)?)))
}

/// The chain `YC_IAM_TOKEN`, `YC_SERVICE_ACCOUNT_KEY_FILE`, metadata service,
/// resolved on the first token request.
pub fn default_credentials() -> Credentials {
    Credentials(Kind::Default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn key_file_errors() {
        let err = service_account_key_file("/nonexistent").err().unwrap();
        assert!(matches!(err, Error::Credentials { .. }));
        assert!(
            std::error::Error::source(&err)
                .unwrap()
                .is::<std::io::Error>()
        );
    }

    #[test]
    fn credentials_debug_hides_secrets() {
        let d = format!("{:?}", iam_token("secret-1"));
        assert!(d.contains("IamToken") && !d.contains("secret-1"), "{d}");
    }

    #[test]
    fn custom_provider_converts() {
        struct P;
        impl CredentialsProvider for P {
            async fn get_token(&self) -> crate::Result<String> {
                Ok("p".into())
            }
        }
        let _: Credentials = P.into();
    }

    // ---- token cache and token source ----
    use crate::Sdk;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::{Duration, SystemTime};

    fn tok(v: &str, ttl: Duration) -> Token {
        Token {
            value: v.into(),
            expires_at: SystemTime::now() + ttl,
        }
    }

    #[tokio::test]
    async fn fresh_token_is_cached() {
        let cache = TokenCache::new();
        let n = AtomicUsize::new(0);
        for _ in 0..2 {
            let v = cache
                .get(|| async {
                    n.fetch_add(1, SeqCst);
                    Ok(tok("t", Duration::from_secs(3600)))
                })
                .await
                .unwrap();
            assert_eq!(v, "t");
        }
        assert_eq!(n.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn token_inside_margin_is_used_then_refreshed() {
        let cache = TokenCache::new();
        let n = AtomicUsize::new(0);
        for want in ["t1", "t2"] {
            let v = cache
                .get(|| async {
                    let i = n.fetch_add(1, SeqCst) + 1;
                    Ok(tok(&format!("t{i}"), Duration::from_secs(60)))
                })
                .await
                .unwrap();
            assert_eq!(v, want);
        }
        assert_eq!(n.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn concurrent_gets_share_one_refresh() {
        let cache = TokenCache::new();
        let n = AtomicUsize::new(0);
        let one = || async {
            cache
                .get(|| async {
                    n.fetch_add(1, SeqCst);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Ok(tok("shared", Duration::from_secs(3600)))
                })
                .await
        };
        let rs = futures_join(16, one).await;
        assert!(rs.iter().all(|r| r.as_deref().unwrap() == "shared"));
        assert_eq!(n.load(SeqCst), 1);
    }

    // Polls `n` futures concurrently on the current task (no futures-util).
    async fn futures_join<F, Fut, T>(n: usize, f: F) -> Vec<T>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = T>,
    {
        let mut futs: Vec<Pin<Box<Fut>>> = (0..n).map(|_| Box::pin(f())).collect();
        let mut out: Vec<Option<T>> = (0..n).map(|_| None).collect();
        std::future::poll_fn(|cx| {
            let mut pending = false;
            for (fut, slot) in futs.iter_mut().zip(out.iter_mut()) {
                if slot.is_none() {
                    match fut.as_mut().poll(cx) {
                        std::task::Poll::Ready(v) => *slot = Some(v),
                        std::task::Poll::Pending => pending = true,
                    }
                }
            }
            if pending {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        })
        .await;
        out.into_iter().map(Option::unwrap).collect()
    }

    #[tokio::test]
    async fn waiters_share_the_error() {
        let cache = TokenCache::new();
        let n = AtomicUsize::new(0);
        let rs = futures_join(8, || {
            cache.get(|| async {
                n.fetch_add(1, SeqCst);
                tokio::time::sleep(Duration::from_millis(30)).await;
                Err(Error::Usage("nope".into()))
            })
        })
        .await;
        assert!(
            rs.iter()
                .all(|r| matches!(r, Err(Error::Credentials { .. })))
        );
        assert_eq!(n.load(SeqCst), 1);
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
    async fn alive_token_survives_failed_refresh() {
        let buf = Buf(Arc::default());
        let b = buf.clone();
        let sub = tracing_subscriber::fmt()
            .with_writer(move || b.clone())
            .with_ansi(false)
            .finish();
        let _g = tracing::subscriber::set_default(sub);
        let cache = TokenCache::new();
        cache
            .get(|| async { Ok(tok("old", Duration::from_secs(120))) })
            .await
            .unwrap();
        let v = cache
            .get(|| async { Err(Error::Usage("boom".into())) })
            .await
            .unwrap();
        assert_eq!(v, "old");
        let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(log.matches("IAM token refresh failed").count(), 1, "{log}");
        assert!(log.contains("WARN") && !log.contains("old"), "{log}");
    }

    #[tokio::test]
    async fn expired_token_and_failed_refresh_is_error() {
        use std::error::Error as _;
        let cache = TokenCache::new();
        cache
            .get(|| async {
                Ok(Token {
                    value: "dead".into(),
                    expires_at: SystemTime::now() - Duration::from_secs(1),
                })
            })
            .await
            .unwrap();
        let e = cache
            .get(|| async { Err(Error::Usage("boom".into())) })
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Credentials { .. }));
        assert_eq!(e.source().unwrap().to_string(), "boom");
    }

    #[tokio::test]
    async fn cancelled_owner_does_not_break_waiters() {
        let cache = Arc::new(TokenCache::new());
        let c = cache.clone();
        let owner = tokio::spawn(async move { c.get(std::future::pending::<Result<Token>>).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        let c = cache.clone();
        let second = tokio::spawn(async move {
            c.get(|| async { Ok(tok("second", Duration::from_secs(3600))) })
                .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        owner.abort();
        assert_eq!(second.await.unwrap().unwrap(), "second");
    }

    #[tokio::test]
    async fn custom_provider_errors_become_credentials() {
        use std::error::Error as _;
        struct P(bool);
        impl CredentialsProvider for P {
            async fn get_token(&self) -> Result<String> {
                Err(if self.0 {
                    Error::credentials("own")
                } else {
                    Error::Usage("x".into())
                })
            }
        }
        let sdk = Sdk::builder().credentials(iam_token("x")).build().unwrap();
        let src = TokenSource::new(&P(false).into());
        let e = src.token(&sdk).await.unwrap_err();
        assert!(matches!(e, Error::Credentials { .. }));
        assert_eq!(e.source().unwrap().to_string(), "x");
        let src = TokenSource::new(&P(true).into());
        let e = src.token(&sdk).await.unwrap_err();
        assert!(matches!(&e, Error::Credentials { message, .. } if message == "own"));
        assert_eq!(format!("{src:?}"), "Custom");
    }

    // ---- default chain ----
    use super::metadata::test_support::{Fake, Resp};
    use std::collections::HashMap;

    const KEY_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sa/sa-key.json");
    const MD_OK: &str = r#"{"access_token":"m1","expires_in":3600,"token_type":"Bearer"}"#;
    type Env = Arc<Mutex<HashMap<String, String>>>;

    fn env(vars: &[(&str, &str)]) -> Env {
        Arc::new(Mutex::new(
            vars.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ))
    }

    fn chain(e: &Env, md: &Fake) -> DefaultChain {
        let e = e.clone();
        DefaultChain::new(
            move |k| e.lock().unwrap().get(k).cloned(),
            MetadataUrl::parse(&md.url("/t")).unwrap(),
        )
    }

    fn test_sdk() -> Sdk {
        Sdk::builder().credentials(iam_token("x")).build().unwrap()
    }

    #[tokio::test]
    async fn env_token_wins() {
        let md = Fake::start(vec![]).await;
        let e = env(&[
            ("YC_IAM_TOKEN", "e1"),
            ("YC_SERVICE_ACCOUNT_KEY_FILE", KEY_FILE),
        ]);
        let src = chain(&e, &md).pick(&test_sdk()).await.unwrap();
        assert!(matches!(&src, TokenSource::Static(t) if t == "e1"));
        assert_eq!(md.count(), 0);
    }

    #[tokio::test]
    async fn key_file_is_second() {
        let md = Fake::start(vec![]).await;
        let e = env(&[("YC_SERVICE_ACCOUNT_KEY_FILE", KEY_FILE)]);
        let src = chain(&e, &md).pick(&test_sdk()).await.unwrap();
        assert!(matches!(
            src,
            TokenSource::Cached {
                refresh: Refresh::ServiceAccount(_),
                ..
            }
        ));
        assert_eq!(md.count(), 0);
    }

    #[tokio::test]
    async fn invalid_key_file_falls_through() {
        let md = Fake::start(vec![Resp::Http(200, MD_OK)]).await;
        let e = env(&[("YC_SERVICE_ACCOUNT_KEY_FILE", "/nonexistent")]);
        let src = chain(&e, &md).pick(&test_sdk()).await.unwrap();
        assert!(matches!(
            src,
            TokenSource::Cached {
                refresh: Refresh::Metadata(_),
                ..
            }
        ));
    }

    #[tokio::test]
    async fn all_failed_lists_reasons() {
        let md = Fake::start(vec![Resp::Http(404, "no")]).await;
        let e = env(&[]);
        let err = chain(&e, &md).pick(&test_sdk()).await.err().unwrap();
        assert!(matches!(err, Error::Credentials { .. }));
        let m = err.to_string();
        for want in [
            "no credentials found: ",
            "YC_IAM_TOKEN is not set",
            "YC_SERVICE_ACCOUNT_KEY_FILE is not set",
            "metadata service:",
        ] {
            assert!(m.contains(want), "{m}");
        }
    }

    #[tokio::test]
    async fn source_is_pinned() {
        let md = Fake::start(vec![]).await;
        let e = env(&[("YC_IAM_TOKEN", "e1")]);
        let c = chain(&e, &md);
        let sdk = test_sdk();
        assert_eq!(c.token(&sdk).await.unwrap(), "e1");
        e.lock().unwrap().insert("YC_IAM_TOKEN".into(), "e2".into());
        assert_eq!(c.token(&sdk).await.unwrap(), "e1");
    }

    #[tokio::test]
    async fn failure_is_retried_next_call() {
        let md = Fake::start(vec![Resp::Http(404, "no"), Resp::Http(200, MD_OK)]).await;
        let e = env(&[]);
        let c = chain(&e, &md);
        let sdk = test_sdk();
        assert!(c.token(&sdk).await.is_err());
        assert_eq!(c.token(&sdk).await.unwrap(), "m1");
    }

    #[tokio::test]
    async fn static_source_returns_token_and_hides_it() {
        let src = TokenSource::new(&iam_token("secret-2"));
        assert_eq!(
            src.token(&Sdk::builder().credentials(iam_token("x")).build().unwrap())
                .await
                .unwrap(),
            "secret-2"
        );
        assert_eq!(format!("{src:?}"), "IamToken");
        let d = format!("{:?}", tok("secret-3", Duration::from_secs(1)));
        assert!(!d.contains("secret-3"), "{d}");
    }
}
