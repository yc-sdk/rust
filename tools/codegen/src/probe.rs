//! Endpoint probe: status classifier, per-service verdict, method pick, report, and the
//! unauthenticated network probe with its gate.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use prost_reflect::{MethodDescriptor, ServiceDescriptor};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tonic::client::Grpc;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::codegen::Bytes;
use tonic::codegen::http::uri::PathAndQuery;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use tonic::{Code, Request, Status};

use crate::endpoints::{Harvested, Overrides, Resolved, is_host_port, is_unreachable, resolve};

/// Probe deadline: longer than the gateway's own 10 s backend timeout, so its `UNAVAILABLE` arrives.
pub const TIMEOUT: Duration = Duration::from_secs(15);
/// Pauses between retries of a client-side failure.
pub const DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
pub const PARALLEL: usize = 16;

/// What one status means for the probed address.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Absent,
    Retry,
    Inconclusive,
    Present,
}

/// The origin goes first: tonic reports client-side transport errors as `UNKNOWN`/`INTERNAL` too.
pub fn classify(code: Code, from_server: bool) -> Outcome {
    match (code, from_server) {
        (Code::Unimplemented, _) => Outcome::Absent,
        (_, false) => Outcome::Retry,
        (Code::Unavailable | Code::DeadlineExceeded | Code::Internal | Code::Unknown, true) => {
            Outcome::Inconclusive
        }
        (_, true) => Outcome::Present,
    }
}

/// Final result of probing one address (after retries).
#[derive(Debug)]
pub enum Probe {
    Present(Code),
    Absent,
    Inconclusive(Code),
    Network(String),
}

#[derive(Debug)]
pub enum Verdict {
    Ok,
    Warn(String),
    Fail(String),
}

pub fn decide(address: &str, probe: &Probe, unreachable: bool) -> Verdict {
    match probe {
        Probe::Present(_) if !unreachable => Verdict::Ok,
        Probe::Present(code) => Verdict::Warn(format!(
            "{address} → {}: answers, remove it from unreachable",
            code_name(*code)
        )),
        Probe::Absent if !unreachable => Verdict::Fail(format!("{address} → UNIMPLEMENTED")),
        Probe::Network(err) if !unreachable => Verdict::Fail(format!("{address}: {err}")),
        Probe::Absent | Probe::Network(_) => Verdict::Ok,
        Probe::Inconclusive(code) => {
            Verdict::Warn(format!("{address} → {} (inconclusive)", code_name(*code)))
        }
    }
}

/// The gRPC name of a status code.
pub fn code_name(code: Code) -> &'static str {
    match code {
        Code::Ok => "OK",
        Code::Cancelled => "CANCELLED",
        Code::Unknown => "UNKNOWN",
        Code::InvalidArgument => "INVALID_ARGUMENT",
        Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
        Code::NotFound => "NOT_FOUND",
        Code::AlreadyExists => "ALREADY_EXISTS",
        Code::PermissionDenied => "PERMISSION_DENIED",
        Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
        Code::FailedPrecondition => "FAILED_PRECONDITION",
        Code::Aborted => "ABORTED",
        Code::OutOfRange => "OUT_OF_RANGE",
        Code::Unimplemented => "UNIMPLEMENTED",
        Code::Internal => "INTERNAL",
        Code::Unavailable => "UNAVAILABLE",
        Code::DataLoss => "DATA_LOSS",
        Code::Unauthenticated => "UNAUTHENTICATED",
    }
}

/// The first unary method in declaration order, else the first method.
pub fn pick_method(service: &ServiceDescriptor) -> Option<MethodDescriptor> {
    service
        .methods()
        .find(|m| !m.is_client_streaming() && !m.is_server_streaming())
        .or_else(|| service.methods().next())
}

/// Passes raw message bytes through; the probe sends empty messages and ignores replies.
#[derive(Clone, Copy, Default)]
pub struct BytesCodec;

impl Codec for BytesCodec {
    type Encode = Bytes;
    type Decode = Bytes;
    type Encoder = BytesCodec;
    type Decoder = BytesCodec;

    fn encoder(&mut self) -> Self::Encoder {
        BytesCodec
    }

    fn decoder(&mut self) -> Self::Decoder {
        BytesCodec
    }
}

impl Encoder for BytesCodec {
    type Item = Bytes;
    type Error = Status;

    fn encode(&mut self, item: Bytes, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        use prost_reflect::bytes::BufMut;
        dst.put(item);
        Ok(())
    }
}

impl Decoder for BytesCodec {
    type Item = Bytes;
    type Error = Status;

    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Bytes>, Status> {
        use prost_reflect::bytes::Buf;
        Ok(Some(src.copy_to_bytes(src.remaining())))
    }
}

#[derive(Clone, Copy)]
pub enum Transport {
    Tls,
    Plain,
}

/// One call's status and whether the server (not the client) produced it.
#[derive(Debug)]
pub struct Answer {
    pub code: Code,
    pub from_server: bool,
    pub message: String,
}

/// A status the server sent keeps the response headers in its metadata; client-side errors
/// (refused connection, DNS, TLS, deadline) have none (spec section 6, verified by the
/// `origin_tells_server_status_from_connection_error` test). Limit: tonic strips `grpc-status`
/// and `grpc-message` from the metadata, and HTTP-mapped statuses (a bare 502/503) carry none,
/// so a server error sent as headers plus a key-less trailers frame, or a bare HTTP 503, reads
/// as client-side and ends as a retry, then `network`.
pub fn from_server(status: &Status) -> bool {
    !status.metadata().is_empty()
}

pub struct Prober {
    transport: Transport,
    timeout: Duration,
    delays: Vec<Duration>,
    channels: Mutex<HashMap<String, Result<Channel, String>>>,
    /// At most `PARALLEL` calls in flight, across services and candidate probes.
    in_flight: Semaphore,
}

impl Prober {
    pub fn new(transport: Transport, timeout: Duration, delays: Vec<Duration>) -> Prober {
        Prober {
            transport,
            timeout,
            delays,
            channels: Mutex::default(),
            in_flight: Semaphore::new(PARALLEL),
        }
    }

    /// The channel for `host:port`, built once per address. Never connects here.
    pub fn channel(&self, address: &str) -> Result<Channel, String> {
        let mut cache = self.channels.lock().unwrap();
        cache
            .entry(address.to_string())
            .or_insert_with(|| self.build(address))
            .clone()
    }

    fn build(&self, address: &str) -> Result<Channel, String> {
        if !is_host_port(address) {
            return Err(format!("\"{address}\" is not host:port"));
        }
        let scheme = match self.transport {
            Transport::Tls => "https",
            Transport::Plain => "http",
        };
        let mut endpoint = Endpoint::from_shared(format!("{scheme}://{address}"))
            .map_err(|e| format!("{address}: {e}"))?;
        if let Transport::Tls = self.transport {
            endpoint = endpoint
                .tls_config(ClientTlsConfig::new().with_webpki_roots())
                .map_err(|e| format!("{address}: {e}"))?;
        }
        Ok(endpoint.connect_lazy())
    }

    /// One call without credentials, under the probe deadline.
    pub async fn attempt(&self, address: &str, method: &MethodDescriptor) -> Answer {
        let client_side = |code, message: String| Answer {
            code,
            from_server: false,
            message,
        };
        let channel = match self.channel(address) {
            Ok(c) => c,
            Err(e) => return client_side(Code::Unavailable, e),
        };
        let path = format!("/{}/{}", method.parent_service().full_name(), method.name());
        let Ok(path) = PathAndQuery::try_from(path) else {
            return client_side(Code::Unavailable, "invalid method path".into());
        };
        let call = async {
            let mut grpc = Grpc::new(channel);
            grpc.ready()
                .await
                .map_err(|e| Status::unavailable(format!("channel is not ready: {e}")))?;
            let once = || Request::new(Bytes::new());
            match (method.is_client_streaming(), method.is_server_streaming()) {
                (false, false) => grpc.unary(once(), path, BytesCodec).await.map(drop),
                (false, true) => {
                    let mut s = grpc.server_streaming(once(), path, BytesCodec).await?;
                    s.get_mut().message().await.map(drop)
                }
                (true, false) => {
                    let reqs = Request::new(tokio_stream::once(Bytes::new()));
                    grpc.client_streaming(reqs, path, BytesCodec)
                        .await
                        .map(drop)
                }
                (true, true) => {
                    let reqs = Request::new(tokio_stream::once(Bytes::new()));
                    let mut s = grpc.streaming(reqs, path, BytesCodec).await?;
                    s.get_mut().message().await.map(drop)
                }
            }
        };
        // The wait for a permit is outside the deadline.
        let _permit = self
            .in_flight
            .acquire()
            .await
            .expect("semaphore is never closed");
        match tokio::time::timeout(self.timeout, call).await {
            Err(_) => client_side(Code::DeadlineExceeded, "probe deadline exceeded".into()),
            Ok(Ok(())) => Answer {
                code: Code::Ok,
                from_server: true,
                message: String::new(),
            },
            Ok(Err(s)) => Answer {
                code: s.code(),
                from_server: from_server(&s),
                message: s.message().to_string(),
            },
        }
    }

    /// Calls until the answer is conclusive; a client-side failure is retried after `delays`
    /// (when `retries`), then reported as `Network`.
    pub async fn probe(&self, address: &str, method: &MethodDescriptor, retries: bool) -> Probe {
        let mut next = 0;
        loop {
            let a = self.attempt(address, method).await;
            match classify(a.code, a.from_server) {
                Outcome::Absent => return Probe::Absent,
                Outcome::Present => return Probe::Present(a.code),
                Outcome::Inconclusive => return Probe::Inconclusive(a.code),
                Outcome::Retry if retries && next < self.delays.len() => {
                    tokio::time::sleep(self.delays[next]).await;
                    next += 1;
                }
                Outcome::Retry => {
                    return Probe::Network(format!("{} {}", code_name(a.code), a.message));
                }
            }
        }
    }
}

/// Probes every service and collects the verdicts; rows are ordered by service name.
pub async fn gate(
    prober: Arc<Prober>,
    services: &[ServiceDescriptor],
    o: &Overrides,
    h: &Harvested,
) -> Report {
    let (o, h) = (Arc::new(o.clone()), Arc::new(h.clone()));
    let mut tasks = JoinSet::new();
    for service in services {
        let (service, prober, o, h) = (service.clone(), prober.clone(), o.clone(), h.clone());
        tasks.spawn(async move {
            let name = service.full_name().to_string();
            let verdict = judge(&prober, &service, &o, &h).await;
            (name, verdict)
        });
    }
    let mut verdicts = BTreeMap::new();
    while let Some(done) = tasks.join_next().await {
        let (name, verdict) = done.expect("probe task does not panic");
        verdicts.insert(name, verdict);
    }
    let mut report = Report::default();
    for (name, verdict) in verdicts {
        report.add(&name, verdict);
    }
    report
}

async fn judge(
    prober: &Arc<Prober>,
    service: &ServiceDescriptor,
    o: &Overrides,
    h: &Harvested,
) -> Verdict {
    let name = service.full_name();
    let unreachable = is_unreachable(name, o);
    let Some(method) = pick_method(service) else {
        return Verdict::Fail("no methods to probe".into());
    };
    let verdict = match resolve(name, o, h) {
        Resolved::Failed { .. } if unreachable => return Verdict::Ok,
        Resolved::Failed { reason, .. } => Verdict::Fail(reason),
        Resolved::Address { address, .. } => {
            let probe = prober.probe(&address, &method, true).await;
            match decide(&address, &probe, unreachable) {
                v @ Verdict::Fail(_) if matches!(probe, Probe::Absent) => v,
                v => return v,
            }
        }
    };
    let Verdict::Fail(reason) = verdict else {
        unreachable!("only fails get candidates")
    };
    let candidates = candidates(prober, &method, o, h).await;
    Verdict::Fail(if candidates.is_empty() {
        reason
    } else {
        format!("{reason}\n     candidates: {}", candidates.join(", "))
    })
}

/// Addresses (snapshot and static prefix targets) where the method is present, one attempt each.
async fn candidates(
    prober: &Arc<Prober>,
    method: &MethodDescriptor,
    o: &Overrides,
    h: &Harvested,
) -> Vec<String> {
    let mut ids: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, address) in &h.snapshot {
        ids.entry(address).or_default().push(id);
    }
    for value in o.prefixes.values().filter(|v| v.contains(':')) {
        ids.entry(value).or_default();
    }
    let mut tasks = JoinSet::new();
    for (address, ids) in ids {
        let (prober, method, address) = (prober.clone(), method.clone(), address.to_string());
        let target = if ids.is_empty() {
            "address".to_string()
        } else {
            format!("id {}", ids.join(","))
        };
        tasks.spawn(async move {
            match prober.probe(&address, &method, false).await {
                Probe::Present(code) => Some(format!("{address} ({}) → {target}", code_name(code))),
                _ => None,
            }
        });
    }
    let mut found = BTreeSet::new();
    while let Some(done) = tasks.join_next().await {
        found.extend(done.expect("candidate task does not panic"));
    }
    found.into_iter().collect()
}

#[derive(Default)]
pub struct Report {
    pub ok: usize,
    pub warn: Vec<String>,
    pub fail: Vec<String>,
}

impl Report {
    pub fn add(&mut self, service: &str, v: Verdict) {
        match v {
            Verdict::Ok => self.ok += 1,
            Verdict::Warn(r) => self.warn.push(format!("{service}: {r}")),
            Verdict::Fail(r) => self.fail.push(format!("{service}: {r}")),
        }
    }

    pub fn passed(&self) -> bool {
        self.fail.is_empty()
    }

    pub fn summary(&self) -> String {
        let mut s = format!(
            "probe: {} ok, {} warn, {} fail\n",
            self.ok,
            self.warn.len(),
            self.fail.len()
        );
        for w in &self.warn {
            s += &format!("WARN {w}\n");
        }
        for f in &self.fail {
            s += &format!("FAIL {f}\n");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoints::{Harvested, Overrides};
    use crate::testing::grpc_server;
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;

    pub(crate) const KINDS: &str = r#"syntax = "proto3"; package t; message M {}
service Mixed { rpc Watch(M) returns (stream M); rpc Get(M) returns (M); }
service StreamsOnly { rpc Watch(M) returns (stream M); rpc Push(stream M) returns (M); }
service Unary { rpc Get(M) returns (M); }
service ServerStream { rpc Watch(M) returns (stream M); }
service ClientStream { rpc Push(stream M) returns (M); }
service Bidi { rpc Chat(stream M) returns (stream M); }
"#;

    #[test]
    fn classify_follows_the_table() {
        use Code::*;
        for from_server in [true, false] {
            assert_eq!(classify(Unimplemented, from_server), Outcome::Absent);
        }
        for code in [
            Unavailable,
            DeadlineExceeded,
            Internal,
            Unknown,
            Unauthenticated,
        ] {
            assert_eq!(classify(code, false), Outcome::Retry, "{code:?}");
        }
        for code in [Unavailable, DeadlineExceeded, Internal, Unknown] {
            assert_eq!(classify(code, true), Outcome::Inconclusive, "{code:?}");
        }
        for code in [
            Ok,
            Unauthenticated,
            InvalidArgument,
            NotFound,
            PermissionDenied,
        ] {
            assert_eq!(classify(code, true), Outcome::Present, "{code:?}");
        }
    }

    #[test]
    fn decide_follows_the_table() {
        let a = "h:443";
        assert!(matches!(
            decide(a, &Probe::Present(Code::Unauthenticated), false),
            Verdict::Ok
        ));
        assert!(
            matches!(decide(a, &Probe::Present(Code::Unauthenticated), true), Verdict::Warn(w) if w.contains("remove it from unreachable"))
        );
        assert!(
            matches!(decide(a, &Probe::Absent, false), Verdict::Fail(f) if f == "h:443 → UNIMPLEMENTED")
        );
        assert!(matches!(decide(a, &Probe::Absent, true), Verdict::Ok));
        assert!(
            matches!(decide(a, &Probe::Network("refused".into()), false), Verdict::Fail(f) if f.contains("refused"))
        );
        assert!(matches!(
            decide(a, &Probe::Network("refused".into()), true),
            Verdict::Ok
        ));
        for u in [true, false] {
            assert!(
                matches!(decide(a, &Probe::Inconclusive(Code::Internal), u), Verdict::Warn(w) if w.contains("INTERNAL"))
            );
        }
    }

    #[test]
    fn pick_method_prefers_first_unary() {
        let pool = crate::testing::pool_with(&[("t/kinds.proto", KINDS)]).unwrap();
        let svc = |n: &str| pool.get_service_by_name(n).unwrap();
        assert_eq!(pick_method(&svc("t.Mixed")).unwrap().name(), "Get");
        assert_eq!(pick_method(&svc("t.StreamsOnly")).unwrap().name(), "Watch");
    }

    #[test]
    fn report_counts_and_summary() {
        let mut r = Report::default();
        r.add("s.A", Verdict::Ok);
        r.add("s.B", Verdict::Warn("w".into()));
        assert!(r.passed());
        r.add("s.C", Verdict::Fail("f".into()));
        assert!(!r.passed());
        let s = r.summary();
        assert!(s.starts_with("probe: 1 ok, 1 warn, 1 fail"));
        assert!(s.contains("WARN s.B: w") && s.contains("FAIL s.C: f"));
    }

    fn plain() -> Arc<Prober> {
        Arc::new(Prober::new(
            Transport::Plain,
            Duration::from_secs(2),
            vec![Duration::ZERO; 3],
        ))
    }

    fn closed_port() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    }

    fn pool() -> prost_reflect::DescriptorPool {
        crate::testing::pool_with(&[("t/kinds.proto", KINDS)]).unwrap()
    }

    fn first_method(svc: &str) -> MethodDescriptor {
        pool()
            .get_service_by_name(svc)
            .unwrap()
            .methods()
            .next()
            .unwrap()
    }

    fn codes(pairs: &[(&str, i32)]) -> HashMap<String, i32> {
        pairs.iter().map(|(p, c)| (p.to_string(), *c)).collect()
    }

    #[tokio::test]
    async fn origin_tells_server_status_from_connection_error() {
        let (addr, _s) = grpc_server(codes(&[("/t.Unary/Get", 16)])).await;
        let get = first_method("t.Unary");
        let a = plain().attempt(&addr, &get).await;
        assert_eq!((a.code, a.from_server), (Code::Unauthenticated, true));
        assert!(!plain().attempt(&closed_port(), &get).await.from_server);
    }

    #[tokio::test]
    async fn all_call_kinds_are_present() {
        let paths = [
            "/t.Unary/Get",
            "/t.ServerStream/Watch",
            "/t.ClientStream/Push",
            "/t.Bidi/Chat",
        ];
        let (addr, _s) = grpc_server(paths.iter().map(|p| (p.to_string(), 16)).collect()).await;
        for svc in ["t.Unary", "t.ServerStream", "t.ClientStream", "t.Bidi"] {
            let m = first_method(svc);
            assert!(
                matches!(
                    plain().probe(&addr, &m, false).await,
                    Probe::Present(Code::Unauthenticated)
                ),
                "{svc}"
            );
        }
    }

    #[tokio::test]
    async fn black_hole_ends_at_timeout() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hole = l.local_addr().unwrap().to_string();
        let _keep = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok(c) = l.accept().await {
                held.push(c);
            }
        });
        let p = Prober::new(
            Transport::Plain,
            Duration::from_millis(200),
            vec![Duration::ZERO; 3],
        );
        let t = std::time::Instant::now();
        assert!(matches!(
            p.probe(&hole, &first_method("t.Unary"), true).await,
            Probe::Network(m) if m.contains("DEADLINE_EXCEEDED")
        ));
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn malformed_address_is_network() {
        let get = first_method("t.Unary");
        for bad in ["no-port", "::::", ""] {
            assert!(
                matches!(plain().probe(bad, &get, false).await, Probe::Network(_)),
                "{bad}"
            );
        }
    }

    /// Server A answers nothing (UNIMPLEMENTED); B answers per `b_codes`.
    async fn gate_run(
        b_codes: &[(&str, i32)],
        rules: &[(&str, &str)],
        unreachable: &[&str],
    ) -> (Report, String, String) {
        let (a, _sa) = grpc_server(HashMap::new()).await;
        let (b, _sb) = grpc_server(codes(b_codes)).await;
        let mut o = Overrides::default();
        for k in unreachable {
            o.unreachable.insert(k.to_string(), "test".to_string());
        }
        let h = Harvested {
            map: rules
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            snapshot: BTreeMap::from([("a-id".into(), a.clone()), ("b-id".into(), b.clone())]),
        };
        let pool = pool();
        let services: Vec<_> = ["t.Unary", "t.ServerStream"]
            .iter()
            .map(|n| pool.get_service_by_name(n).unwrap())
            .collect();
        let r = gate(plain(), &services, &o, &h).await;
        (r, a, b)
    }

    #[tokio::test]
    async fn gate_absent_fails_with_candidate() {
        let (r, a, b) = gate_run(
            &[("/t.Unary/Get", 16)],
            &[("t.Unary", "a-id"), ("t.ServerStream", "b-id")],
            &[],
        )
        .await;
        // t.ServerStream: B answers UNIMPLEMENTED (not in codes) -> also absent.
        let f = r.fail.iter().find(|f| f.starts_with("t.Unary")).unwrap();
        assert!(f.contains(&format!("{a} → UNIMPLEMENTED")), "{f}");
        assert!(
            f.contains(&format!("candidates: {b} (UNAUTHENTICATED) → id b-id")),
            "{f}"
        );
    }

    #[tokio::test]
    async fn gate_unreachable_absent_is_ok() {
        let (r, ..) = gate_run(
            &[("/t.Unary/Get", 16), ("/t.ServerStream/Watch", 16)],
            &[("t.Unary", "a-id"), ("t.ServerStream", "b-id")],
            &["t.Unary"],
        )
        .await;
        assert_eq!(r.ok, 2, "{}", r.summary());
        assert!(r.passed());
    }

    #[tokio::test]
    async fn gate_unreachable_present_warns() {
        let (r, ..) = gate_run(
            &[("/t.Unary/Get", 16), ("/t.ServerStream/Watch", 16)],
            &[("t.Unary", "b-id"), ("t.ServerStream", "b-id")],
            &["t.Unary"],
        )
        .await;
        assert_eq!((r.ok, r.warn.len()), (1, 1), "{}", r.summary());
        assert!(r.passed());
    }

    #[tokio::test]
    async fn gate_server_internal_and_unavailable_warn() {
        let (r, ..) = gate_run(
            &[("/t.Unary/Get", 13), ("/t.ServerStream/Watch", 14)],
            &[("t.Unary", "b-id"), ("t.ServerStream", "b-id")],
            &[],
        )
        .await;
        assert_eq!(r.warn.len(), 2, "{}", r.summary());
        assert!(r.passed());
    }

    #[tokio::test]
    async fn gate_unresolvable_fails_with_candidate() {
        let (r, _, b) = gate_run(
            &[("/t.Unary/Get", 16), ("/t.ServerStream/Watch", 16)],
            &[("t.ServerStream", "b-id")],
            &[],
        )
        .await;
        assert_eq!(r.fail.len(), 1, "{}", r.summary());
        let f = &r.fail[0];
        assert!(
            f.contains("no rule") && f.contains(&format!("candidates: {b} (UNAUTHENTICATED)")),
            "{f}"
        );
    }

    #[tokio::test]
    async fn gate_closed_port_fails_unless_unreachable() {
        let closed = closed_port();
        let pool = pool();
        let services = vec![pool.get_service_by_name("t.Unary").unwrap()];
        let h = Harvested {
            map: BTreeMap::from([("t.Unary".to_string(), closed.clone())]),
            snapshot: BTreeMap::new(),
        };
        let r = gate(plain(), &services, &Overrides::default(), &h).await;
        assert!(
            r.fail.len() == 1 && r.fail[0].contains(&closed),
            "{}",
            r.summary()
        );
        let mut o = Overrides::default();
        o.unreachable.insert("t.Unary".into(), "why".into());
        let r = gate(plain(), &services, &o, &h).await;
        assert!(r.passed() && r.ok == 1, "{}", r.summary());
    }
}
