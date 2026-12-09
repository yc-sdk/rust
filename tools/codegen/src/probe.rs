//! Endpoint probe, pure logic: status classifier, per-service verdict, method pick, report.

use prost_reflect::{MethodDescriptor, ServiceDescriptor};
use tonic::Code;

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
}
