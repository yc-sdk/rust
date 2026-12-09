//! Endpoint resolution: overrides, static map and discovery.

mod data;

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::call::{self, Route, internal_options};
use crate::endpoint::{ListApiEndpointsRequest, ListApiEndpointsResponse};
use crate::single_flight::SingleFlight;
use crate::{Error, Result, Sdk};

type Ids = Arc<HashMap<String, String>>;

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

pub(crate) struct Resolver {
    pub(crate) discovery_url: String,
    pub(crate) overrides: BTreeMap<String, String>,
    pub(crate) map: &'static [(&'static str, &'static str)],
    pub(crate) snapshot: &'static [(&'static str, &'static str)],
    pub(crate) fallback: bool,
    /// Endpoint id -> address; filled once for the life of the `Sdk`.
    cache: Mutex<Option<Ids>>,
    flight: SingleFlight<Ids>,
    warned: AtomicBool,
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

impl Resolver {
    pub fn new(discovery_url: String, overrides: BTreeMap<String, String>) -> Resolver {
        Resolver {
            fallback: discovery_url == DEFAULT_DISCOVERY_URL,
            discovery_url,
            overrides,
            map: data::MAP,
            snapshot: data::SNAPSHOT,
            cache: Mutex::new(None),
            flight: SingleFlight::new(),
            warned: AtomicBool::new(false),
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

    /// Boxed: the explicit `Send` type breaks the auto-trait cycle resolve -> spawned discovery
    /// -> unary -> connect -> resolve.
    pub fn resolve<'a>(
        &'a self,
        sdk: &'a Sdk,
        path: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(self.resolve_inner(sdk, path))
    }

    async fn resolve_inner(&self, sdk: &Sdk, path: &str) -> Result<String> {
        match self.target(path) {
            Some(Target::Address(a)) => Ok(a),
            Some(Target::Id(id)) => {
                let cached = self.cache.lock().unwrap().clone();
                let ids = match cached {
                    Some(ids) => ids,
                    None => {
                        // The task owns the discovery, so dropping this future (deadline,
                        // cancellation) does not cancel the shared `List` request.
                        debug_assert!(std::ptr::eq(self, &sdk.0.resolver));
                        let s = sdk.clone();
                        tokio::spawn(async move {
                            let r = &s.0.resolver;
                            r.flight.run(|| r.discover(&s)).await
                        })
                        .await
                        .map_err(|e| {
                            Error::endpoint(format!("endpoint discovery task failed: {e}"), None)
                        })??
                    }
                };
                ids.get(&id).cloned().ok_or_else(|| {
                    // `warned` is set exactly when the snapshot replaced a failed discovery.
                    let source = if self.warned.load(Ordering::Relaxed) {
                        "the built-in snapshot (discovery failed)".to_owned()
                    } else {
                        format!("the discovery response from {}", self.discovery_url)
                    };
                    Error::endpoint(
                        format!(
                            "endpoint id {id:?} is not in {source}; \
                             set `endpoint_override` for this service"
                        ),
                        None,
                    )
                })
            }
            None => Err(no_endpoint(
                path.trim_start_matches('/')
                    .split('/')
                    .next()
                    .unwrap_or(path),
            )),
        }
    }

    /// Asks the discovery service (or, by default, the snapshot) and caches the answer.
    async fn discover(&self, sdk: &Sdk) -> Result<Ids> {
        // Checked again inside the flight: a run may have finished since the caller looked.
        if let Some(ids) = self.cache.lock().unwrap().clone() {
            return Ok(ids);
        }
        // `Box::pin` breaks the async type cycle resolve -> unary -> resolve; the direct route
        // never resolves again.
        let listed = Box::pin(call::unary::<_, ListApiEndpointsResponse>(
            sdk,
            "/yandex.cloud.endpoint.ApiEndpointService/List",
            &ListApiEndpointsRequest::default(),
            internal_options(),
            Route::Direct {
                address: &self.discovery_url,
                discovery: true,
            },
        ))
        .await;
        let ids: HashMap<String, String> = match listed {
            Ok((res, _)) => res
                .endpoints
                .into_iter()
                .map(|e| (e.id, e.address))
                .collect(),
            Err(e) if self.fallback => {
                if !self.warned.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        target: "yc_sdk",
                        error = %e,
                        "endpoint discovery failed, using the built-in endpoint snapshot"
                    );
                }
                self.snapshot
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            }
            Err(e) => {
                return Err(Error::endpoint(
                    format!("endpoint discovery at {} failed", self.discovery_url),
                    Some(e),
                ));
            }
        };
        let ids = Arc::new(ids);
        *self.cache.lock().unwrap() = Some(ids.clone());
        Ok(ids)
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

    #[tokio::test]
    async fn fallback_uses_snapshot_and_warns_once() {
        use std::sync::Mutex;
        #[derive(Clone)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Buf(Arc::default());
        let b = buf.clone();
        let sub = tracing_subscriber::fmt()
            .with_writer(move || b.clone())
            .with_ansi(false)
            .finish();
        let _g = tracing::subscriber::set_default(sub);

        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("localhost:{port}");
        let mut retry = crate::RetryConfig::default();
        retry.methods.insert(
            "yandex.cloud.endpoint.ApiEndpointService".into(),
            crate::MethodRetry {
                max_attempts: Some(1),
                ..Default::default()
            },
        );
        let mut sdk = Sdk::builder()
            .credentials(crate::iam_token("t"))
            .discovery_url(&url)
            .retry(retry)
            .build()
            .unwrap();
        // Discovery runs on the resolver inside the `Sdk`, so point that one at the fakes.
        let r = &mut Arc::get_mut(&mut sdk.0).unwrap().resolver;
        r.fallback = true;
        r.map = &[("x.p", "pid")];
        r.snapshot = &[("pid", "p.host:443")];
        for _ in 0..2 {
            assert_eq!(
                sdk.0.resolver.resolve(&sdk, "/x.p.v1.S/M").await.unwrap(),
                "p.host:443"
            );
        }
        let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(log.matches("WARN").count(), 1, "{log}");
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
