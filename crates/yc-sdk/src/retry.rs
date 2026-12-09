//! Retry policies, the per-channel retry budget and the attempt loop (gRPC A6 semantics).

use std::collections::HashMap;
use std::future::Future;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Mutex;
use std::time::Duration;

use crate::{Code, Error, Result};

/// Retry settings of an `Sdk`: the budget kind and per-service or per-method overrides.
///
/// `methods` keys are `"pkg.Service"` or `"pkg.Service/Method"`; fields left `None` fall back to
/// the service entry, then to the defaults (4 attempts, `Unavailable`, 100 ms to 20 s backoff).
#[derive(Clone, Debug, Default)]
pub struct RetryConfig {
    /// Size of the retry budget of a channel.
    pub throttling: Throttling,
    /// Overrides by `"pkg.Service"` or `"pkg.Service/Method"`.
    pub methods: HashMap<String, MethodRetry>,
}

/// Size of the retry budget of a channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Throttling {
    /// 6 tokens: retries stop after a few consecutive failures.
    #[default]
    Temporary,
    /// 100 tokens: retries survive long failure streaks.
    Persistent,
}

/// Per-service or per-method override of the retry policy.
#[derive(Clone, Debug, Default)]
pub struct MethodRetry {
    /// Total attempts, the first one included.
    pub max_attempts: Option<u32>,
    /// Status codes that are retried.
    pub codes: Option<Vec<Code>>,
    /// Pause before the first retry.
    pub initial_backoff: Option<Duration>,
    /// Upper bound of the pause between retries.
    pub max_backoff: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Policy {
    pub max_attempts: u32,
    pub codes: Vec<Code>,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            max_attempts: 4,
            codes: vec![Code::Unavailable],
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(20),
        }
    }
}

pub(crate) struct Policies {
    default: Policy,
    by_key: HashMap<String, Policy>,
}

fn bad(key: &str, what: &str) -> Error {
    Error::Config(format!("retry config for {key:?}: {what}"))
}

fn valid_key(key: &str) -> bool {
    let (service, method) = match key.split_once('/') {
        Some((s, m)) => (s, Some(m)),
        None => (key, None),
    };
    let segments: Vec<&str> = service.split('.').collect();
    segments.len() >= 2
        && segments.iter().all(|s| !s.is_empty())
        && method.is_none_or(|m| !m.is_empty() && !m.contains('/'))
}

fn apply(p: &mut Policy, m: &MethodRetry) {
    if let Some(v) = m.max_attempts {
        p.max_attempts = v;
    }
    if let Some(v) = &m.codes {
        p.codes = v.clone();
    }
    if let Some(v) = m.initial_backoff {
        p.initial_backoff = v;
    }
    if let Some(v) = m.max_backoff {
        p.max_backoff = v;
    }
}

impl Policies {
    pub fn new(config: &RetryConfig) -> Result<Policies> {
        let default = Policy::default();
        let mut by_key = HashMap::new();
        // Services first, so that a method entry can start from its merged service policy.
        let mut keys: Vec<&String> = config.methods.keys().collect();
        keys.sort_by_key(|k| k.contains('/'));
        for key in keys {
            if !valid_key(key) {
                return Err(bad(
                    key,
                    "key must be `pkg.Service` or `pkg.Service/Method`",
                ));
            }
            let mut p = match key.split_once('/') {
                Some((service, _)) => by_key.get(service).unwrap_or(&default).clone(),
                None => default.clone(),
            };
            apply(&mut p, &config.methods[key]);
            if p.max_attempts == 0 {
                return Err(bad(key, "max_attempts must be at least 1"));
            }
            if p.codes.is_empty() {
                return Err(bad(key, "codes must not be empty"));
            }
            if p.initial_backoff.is_zero() || p.max_backoff.is_zero() {
                return Err(bad(key, "backoff must be positive"));
            }
            if p.initial_backoff > p.max_backoff {
                return Err(bad(key, "initial_backoff must not exceed max_backoff"));
            }
            by_key.insert(key.clone(), p);
        }
        Ok(Policies { default, by_key })
    }

    /// Policy for a gRPC path `"/pkg.Service/Method"`: method entry, then service, then default.
    pub fn get(&self, path: &str) -> &Policy {
        let key = path.strip_prefix('/').unwrap_or(path);
        let service = key.split_once('/').map_or(key, |(s, _)| s);
        self.by_key
            .get(key)
            .or_else(|| self.by_key.get(service))
            .unwrap_or(&self.default)
    }
}

/// Retry token bucket of a channel (gRPC A6 "Retry Throttling").
pub(crate) struct Budget {
    tokens: Mutex<f64>,
    max: f64,
}

const TOKEN_RATIO: f64 = 0.1;

impl Budget {
    pub fn new(t: Throttling) -> Budget {
        let max = match t {
            Throttling::Temporary => 6.0,
            Throttling::Persistent => 100.0,
        };
        Budget {
            tokens: Mutex::new(max),
            max,
        }
    }

    pub fn on_success(&self) {
        let mut t = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        *t = (*t + TOKEN_RATIO).min(self.max);
    }

    /// Records a failure; returns whether a retry is still allowed.
    pub fn on_failure(&self) -> bool {
        let mut t = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        *t = (*t - 1.0).max(0.0);
        *t > self.max / 2.0
    }
}

/// Pause before the `n`-th retry (`n >= 1`): random in `[0, min(initial * 2^(n-1), max)]`.
fn backoff(policy: &Policy, n: u32) -> Duration {
    let cap = policy
        .initial_backoff
        .saturating_mul(1u32.checked_shl(n - 1).unwrap_or(u32::MAX))
        .min(policy.max_backoff);
    // ponytail: RandomState as the jitter source; good enough for backoff, use a real RNG if jitter quality ever matters
    let r = RandomState::new().build_hasher().finish();
    cap.mul_f64(r as f64 / u64::MAX as f64)
}

const PUSHBACK: &str = "grpc-retry-pushback-ms";

/// Runs `attempt` until it succeeds or the policy, the budget or a pushback stops it.
pub(crate) async fn run<T, F, Fut>(
    policy: &Policy,
    budget: &Budget,
    mut attempt: F,
) -> std::result::Result<T, tonic::Status>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<T, tonic::Status>>,
{
    let mut n = 1;
    loop {
        let status = match attempt().await {
            Ok(v) => {
                budget.on_success();
                return Ok(v);
            }
            Err(s) => s,
        };
        if !policy.codes.contains(&status.code()) {
            return Err(status);
        }
        let allowed = budget.on_failure();
        if n >= policy.max_attempts || !allowed {
            return Err(status);
        }
        let delay = match status.metadata().get(PUSHBACK) {
            None => backoff(policy, n),
            Some(v) => match v.to_str().ok().and_then(|s| s.parse::<i32>().ok()) {
                Some(ms) if ms >= 0 => Duration::from_millis(ms as u64),
                _ => return Err(status),
            },
        };
        tracing::debug!(target: "yc_sdk", attempt = n, code = ?status.code(), delay_ms = delay.as_millis() as u64, "retrying");
        tokio::time::sleep(delay).await;
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;
    use tonic::Status;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }
    fn mr() -> MethodRetry {
        MethodRetry::default()
    }
    impl MethodRetry {
        fn attempts(mut self, n: u32) -> Self {
            self.max_attempts = Some(n);
            self
        }
        fn codes<const N: usize>(mut self, c: [Code; N]) -> Self {
            self.codes = Some(c.to_vec());
            self
        }
    }
    fn cfg<const N: usize>(m: [(&str, MethodRetry); N]) -> RetryConfig {
        RetryConfig {
            throttling: Throttling::Temporary,
            methods: m.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        }
    }
    fn fast() -> Policy {
        Policy {
            initial_backoff: ms(1),
            max_backoff: ms(1),
            ..Policy::default()
        }
    }
    fn fast_n(n: u32) -> Policy {
        Policy {
            max_attempts: n,
            ..fast()
        }
    }

    #[test]
    fn merges_default_service_method() {
        let p = Policies::new(&cfg([
            ("a.S", mr().attempts(6)),
            ("a.S/M", mr().codes([Code::Internal])),
        ]))
        .unwrap();
        assert_eq!(
            p.get("/a.S/M"),
            &Policy {
                max_attempts: 6,
                codes: vec![Code::Internal],
                initial_backoff: ms(100),
                max_backoff: secs(20)
            }
        );
        assert_eq!(p.get("/a.S/N").codes, [Code::Unavailable]);
        assert_eq!(p.get("/a.S/N").max_attempts, 6);
        assert_eq!(p.get("/b.T/M").max_attempts, 4);
    }

    #[test]
    fn rejects_invalid_config() {
        let bad_cfgs = [
            cfg([("S", mr())]),
            cfg([("a..S", mr())]),
            cfg([("a.S/", mr())]),
            cfg([("a.S/M/x", mr())]),
            cfg([("a.S", mr().attempts(0))]),
            cfg([("a.S", mr().codes([]))]),
            cfg([(
                "a.S",
                MethodRetry {
                    initial_backoff: Some(ms(0)),
                    ..mr()
                },
            )]),
            cfg([(
                "a.S",
                MethodRetry {
                    max_backoff: Some(ms(0)),
                    ..mr()
                },
            )]),
            cfg([(
                "a.S",
                MethodRetry {
                    initial_backoff: Some(secs(2)),
                    max_backoff: Some(secs(1)),
                    ..mr()
                },
            )]),
        ];
        for c in bad_cfgs {
            assert!(matches!(Policies::new(&c), Err(Error::Config(_))), "{c:?}");
        }
    }

    #[test]
    fn backoff_is_jittered_and_capped() {
        let p = Policy::default();
        let mut first = std::collections::HashSet::new();
        for n in 1..=20u32 {
            let cap = (ms(100) * 2u32.saturating_pow(n - 1)).min(secs(20));
            for _ in 0..100 {
                let b = backoff(&p, n);
                assert!(b <= cap, "n={n} {b:?} > {cap:?}");
                if n == 1 {
                    first.insert(b);
                }
            }
        }
        assert!(first.len() > 1);
    }

    #[test]
    fn budget_throttles_at_half() {
        let b = Budget::new(Throttling::Temporary);
        assert_eq!(
            [b.on_failure(), b.on_failure(), b.on_failure()],
            [true, true, false]
        );
        let b = Budget::new(Throttling::Persistent);
        assert!((0..49).all(|_| b.on_failure()));
        assert!(!b.on_failure());
    }

    /// Runs `run` over scripted outcomes; returns the result and the number of calls.
    async fn scripted(
        policy: &Policy,
        budget: &Budget,
        script: Vec<std::result::Result<i32, Status>>,
    ) -> (std::result::Result<i32, Status>, usize) {
        let calls = AtomicUsize::new(0);
        let script = Mutex::new(script.into_iter());
        let r = run(policy, budget, || {
            calls.fetch_add(1, Ordering::SeqCst);
            let next = script.lock().unwrap().next().expect("script exhausted");
            async move { next }
        })
        .await;
        (r, calls.load(Ordering::SeqCst))
    }
    fn unavailable() -> Vec<std::result::Result<i32, Status>> {
        (0..100).map(|_| Err(Status::unavailable("x"))).collect()
    }

    #[tokio::test]
    async fn run_retries_listed_codes() {
        let s = vec![
            Err(Status::unavailable("x")),
            Err(Status::unavailable("x")),
            Ok(7),
        ];
        let (r, calls) = scripted(&fast(), &Budget::new(Throttling::Persistent), s).await;
        assert_eq!(r.unwrap(), 7);
        assert_eq!(calls, 3);
    }

    #[tokio::test]
    async fn run_stops_on_unlisted_code() {
        let s = vec![Err(Status::internal("x"))];
        let (r, calls) = scripted(&fast(), &Budget::new(Throttling::Persistent), s).await;
        assert_eq!(r.unwrap_err().code(), Code::Internal);
        assert_eq!(calls, 1);
    }

    #[tokio::test]
    async fn run_respects_max_attempts() {
        let (r, calls) = scripted(
            &fast_n(2),
            &Budget::new(Throttling::Persistent),
            unavailable(),
        )
        .await;
        assert_eq!(r.unwrap_err().code(), Code::Unavailable);
        assert_eq!(calls, 2);
    }

    #[tokio::test]
    async fn run_stops_when_budget_is_low() {
        let (_, calls) = scripted(
            &fast_n(10),
            &Budget::new(Throttling::Temporary),
            unavailable(),
        )
        .await;
        assert_eq!(calls, 3);
        let (_, calls) = scripted(
            &fast_n(10),
            &Budget::new(Throttling::Persistent),
            unavailable(),
        )
        .await;
        assert_eq!(calls, 10);
    }

    fn with_pushback(v: &str) -> Status {
        let mut s = Status::unavailable("x");
        s.metadata_mut().insert(PUSHBACK, v.parse().unwrap());
        s
    }

    #[tokio::test]
    async fn run_honors_pushback() {
        let start = Instant::now();
        let s = vec![Err(with_pushback("30")), Ok(1)];
        let (r, calls) = scripted(&fast(), &Budget::new(Throttling::Persistent), s).await;
        assert!(r.is_ok());
        assert_eq!(calls, 2);
        assert!(start.elapsed() >= ms(30));
        for bad in ["-1", "abc"] {
            let s = vec![Err(with_pushback(bad)), Ok(1)];
            let (r, calls) = scripted(&fast(), &Budget::new(Throttling::Persistent), s).await;
            assert!(r.is_err());
            assert_eq!(calls, 1, "{bad}");
        }
    }

    // gRPC A6, Retry Throttling: "Every failed RPC will decrement the token_count by 1" and
    // "Every successful RPC will increment the token_count by tokenRatio". "The only RPCs that
    // are counted as failures for the throttling policy are RPCs that fail with a status code
    // that qualifies as a retryable status code or a non-fatal status code, or that receive a
    // pushback response indicating not to retry." So a non-retryable code is not a failure and
    // leaves the count alone; only an OK adds tokenRatio (capped at maxTokens); a retryable
    // code, including on the last attempt, and a "don't retry" pushback each cost one token.
    #[tokio::test]
    async fn budget_boundary_matches_a6() {
        let tokens = |b: &Budget| *b.tokens.lock().unwrap();
        let b = Budget::new(Throttling::Temporary);
        let _ = scripted(&fast(), &b, vec![Err(Status::internal("x"))]).await;
        assert_eq!(tokens(&b), 6.0);
        let _ = scripted(&fast(), &b, vec![Err(Status::unavailable("x")), Ok(1)]).await;
        assert!((tokens(&b) - 5.1).abs() < 1e-9);
        let _ = scripted(&fast_n(1), &b, vec![Err(Status::unavailable("x"))]).await;
        assert!((tokens(&b) - 4.1).abs() < 1e-9);
        let _ = scripted(&fast(), &b, vec![Err(with_pushback("-1"))]).await;
        assert!((tokens(&b) - 3.1).abs() < 1e-9);
        let b = Budget::new(Throttling::Temporary);
        b.on_success();
        assert_eq!(tokens(&b), 6.0);
    }
}
