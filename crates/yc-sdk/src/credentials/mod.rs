//! Credentials: where IAM tokens come from.

mod metadata;
mod service_account;

use crate::{Error, Result};
use metadata::MetadataUrl;
use service_account::ServiceAccountKey;
use std::fmt;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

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
        let Error::Credentials {
            source: Some(source),
            ..
        } = err
        else {
            panic!("{err:?}")
        };
        // `source` is an `Arc<dyn Error>`: look through it to the io::Error.
        let source: &(dyn std::error::Error + 'static) = &*source;
        assert!(source.is::<std::io::Error>());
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
}
