//! Metadata service endpoint: URL parsing only (the HTTP fetch lives with the token source).

use crate::{Error, Result};

pub(crate) const DEFAULT_METADATA_URL: &str =
    "http://169.254.169.254/computeMetadata/v1/instance/service-accounts/default/token";

#[derive(Clone, Debug)]
pub(crate) struct MetadataUrl {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl MetadataUrl {
    /// Accepts only `http://host[:port][/path]`; the port defaults to 80, the path to `/`.
    pub fn parse(url: &str) -> Result<MetadataUrl> {
        let bad = || {
            Error::Config(format!(
                "invalid metadata URL {url:?}: expected http://host[:port][/path]"
            ))
        };
        let rest = url.strip_prefix("http://").ok_or_else(bad)?;
        let (authority, path) = match rest.find('/') {
            Some(i) => rest.split_at(i),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().map_err(|_| bad())?),
            None => (authority, 80),
        };
        if host.is_empty() {
            return Err(bad());
        }
        Ok(MetadataUrl {
            host: host.into(),
            port,
            path: path.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn metadata_url_rules() {
        let u = MetadataUrl::parse("http://127.0.0.1:8080/t").unwrap();
        assert_eq!(
            (u.host.as_str(), u.port, u.path.as_str()),
            ("127.0.0.1", 8080, "/t")
        );
        let u = MetadataUrl::parse("http://h").unwrap();
        assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("h", 80, "/"));
        for bad in ["https://h/t", "h/t", "http://:80/t"] {
            assert!(
                matches!(MetadataUrl::parse(bad), Err(Error::Config(_))),
                "{bad}"
            );
        }
        MetadataUrl::parse(DEFAULT_METADATA_URL).unwrap();
    }
}
