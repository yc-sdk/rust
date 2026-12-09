//! Endpoint resolution: overrides, static map and (later) discovery.

mod data;

use std::collections::BTreeMap;

use crate::{Error, Result, Sdk};

pub(crate) const DEFAULT_DISCOVERY_URL: &str = "api.cloud.yandex.net:443";

const ENDPOINT_PACKAGE: &str = "yandex.cloud.endpoint";

/// What the static rules resolved a method to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A ready `host:port`.
    Address(String),
    /// An endpoint id, to be looked up through discovery.
    Id(String),
}

// used from Tasks 7, 8, 10
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Resolver {
    pub(crate) discovery_url: String,
    pub(crate) overrides: BTreeMap<String, String>,
    pub(crate) map: &'static [(&'static str, &'static str)],
    #[allow(dead_code)] // used from Task 10
    pub(crate) snapshot: &'static [(&'static str, &'static str)],
    #[allow(dead_code)] // used from Task 10
    pub(crate) fallback: bool,
}

/// `name`, then `name` without its last segment, and so on up to the first segment.
fn prefixes(name: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(name), |n| n.rsplit_once('.').map(|(head, _)| head))
}

fn no_endpoint(service: &str) -> Error {
    Error::endpoint(
        format!(
            r#"no endpoint for {service}: set Sdk::builder().endpoint_override("{service}", "host:port")"#
        ),
        None,
    )
}

// used from Tasks 7, 8, 10
#[cfg_attr(not(test), allow(dead_code))]
impl Resolver {
    pub fn new(discovery_url: String, overrides: BTreeMap<String, String>) -> Resolver {
        Resolver {
            fallback: discovery_url == DEFAULT_DISCOVERY_URL,
            discovery_url,
            overrides,
            map: data::MAP,
            snapshot: data::SNAPSHOT,
        }
    }

    /// Steps 0-2 of the algorithm; `path` is `/pkg.Service/Method`.
    pub fn target(&self, path: &str) -> Option<Target> {
        self.target_of(&path.trim_start_matches('/').replacen('/', ".", 1))
    }

    fn target_of(&self, name: &str) -> Option<Target> {
        if name == ENDPOINT_PACKAGE || name.starts_with("yandex.cloud.endpoint.") {
            return Some(Target::Address(self.discovery_url.clone()));
        }
        // Longest matching override: the walk goes from the longest prefix down.
        if let Some(addr) = prefixes(name).find_map(|p| self.overrides.get(p)) {
            return Some(Target::Address(addr.clone()));
        }
        let value = prefixes(name).find_map(|p| {
            self.map
                .binary_search_by_key(&p, |(k, _)| k)
                .ok()
                .map(|i| self.map[i].1)
        })?;
        Some(if value.contains(':') {
            Target::Address(value.to_owned())
        } else {
            Target::Id(value.to_owned())
        })
    }

    /// Fail-fast check of a service name (no network).
    pub fn check_service(&self, service: &str) -> Result<()> {
        if self.target_of(service).is_some() {
            return Ok(());
        }
        // A method-level key (`<service>.<Method>`) is enough too.
        let dotted = format!("{service}.");
        let has_method_key = self
            .overrides
            .keys()
            .map(String::as_str)
            .chain(self.map.iter().map(|(k, _)| *k))
            .any(|k| k.starts_with(&dotted));
        if has_method_key {
            Ok(())
        } else {
            Err(no_endpoint(service))
        }
    }

    #[allow(dead_code)] // used from Task 8
    pub async fn resolve(&self, _sdk: &Sdk, path: &str) -> Result<String> {
        match self.target(path) {
            Some(Target::Address(a)) => Ok(a),
            Some(Target::Id(_)) => todo!("Task 10: discovery"),
            None => Err(no_endpoint(
                path.trim_start_matches('/')
                    .split('/')
                    .next()
                    .unwrap_or(path),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver(
        map: &'static [(&'static str, &'static str)],
        overrides: &[(&str, &str)],
    ) -> Resolver {
        let mut r = Resolver::new(
            "disc:443".into(),
            overrides
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        r.map = map;
        r
    }

    fn addr(s: &str) -> Option<Target> {
        Some(Target::Address(s.into()))
    }

    fn id(s: &str) -> Option<Target> {
        Some(Target::Id(s.into()))
    }

    #[test]
    fn data_is_sorted() {
        for d in [data::MAP, data::SNAPSHOT] {
            assert!(d.windows(2).all(|w| w[0].0 < w[1].0));
        }
    }

    #[test]
    fn prefix_matches_on_segment_boundary() {
        let r = resolver(&[], &[("yandex.cloud.compute", "a:1")]);
        assert_eq!(r.target("/yandex.cloud.compute.v1.S/M"), addr("a:1"));
        assert_eq!(r.target("/yandex.cloud.computex.v1.S/M"), None);
    }

    #[test]
    fn longest_override_wins() {
        let r = resolver(
            &[],
            &[
                ("yandex", "a:1"),
                ("yandex.cloud.kms.v1.SymmetricCryptoService", "b:2"),
            ],
        );
        assert_eq!(
            r.target("/yandex.cloud.kms.v1.SymmetricCryptoService/Encrypt"),
            addr("b:2")
        );
        assert_eq!(r.target("/yandex.cloud.kms.v1.Other/M"), addr("a:1"));
    }

    #[test]
    fn map_prefix_walk() {
        let r = resolver(
            &[
                ("x.p", "id-p"),
                ("x.p.v1.S", "s.host:443"),
                ("x.p.v1.S.Special", "id-m"),
            ],
            &[],
        );
        assert_eq!(r.target("/x.p.v1.S/Special"), id("id-m"));
        assert_eq!(r.target("/x.p.v1.S/Get"), addr("s.host:443"));
        assert_eq!(r.target("/x.p.v1.T/Get"), id("id-p"));
        assert_eq!(r.target("/y.q.S/M"), None);
    }

    #[test]
    fn endpoint_service_goes_to_discovery_url() {
        let r = resolver(&[], &[("yandex", "a:1")]);
        assert_eq!(
            r.target("/yandex.cloud.endpoint.ApiEndpointService/List"),
            addr("disc:443")
        );
    }

    #[test]
    fn check_service_fail_fast() {
        let r = resolver(
            &[("x.p", "id-p"), ("x.q.v1.U.Get", "id-u")],
            &[("z.v1.W.Do", "h:1")],
        );
        assert!(r.check_service("x.p.v1.S").is_ok());
        assert!(r.check_service("x.q.v1.U").is_ok());
        assert!(r.check_service("z.v1.W").is_ok());
        let e = r.check_service("yandex.cloud.nope.v1.S").unwrap_err();
        assert!(e.to_string().contains(r#"no endpoint for yandex.cloud.nope.v1.S: set Sdk::builder().endpoint_override("yandex.cloud.nope.v1.S", "host:port")"#));
    }
}
