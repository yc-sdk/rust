//! Endpoint data formats (`overrides.json`, harvest snapshot) and the go-sdk map parser.

use std::collections::{BTreeMap, BTreeSet};

use prost_reflect::{DescriptorPool, ServiceDescriptor};
use serde::{Deserialize, Serialize};

/// Hand-maintained `overrides.json`.
#[derive(Serialize, Debug, Default, Clone)]
pub struct Overrides {
    pub prefixes: BTreeMap<String, String>,
    pub unreachable: BTreeMap<String, String>,
}

/// Harvest result: go-sdk prefix map plus the endpoint snapshot (id -> `host:port`).
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Harvested {
    pub map: BTreeMap<String, String>,
    pub snapshot: BTreeMap<String, String>,
}

/// Pretty JSON with a trailing newline.
pub fn to_json<T: Serialize>(v: &T) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("map of strings serializes");
    s.push('\n');
    s
}

fn is_id(v: &str) -> bool {
    !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn is_host_port(v: &str) -> bool {
    v.rsplit_once(':')
        .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok())
}

/// Parses and validates `overrides.json`; `methods` are full `pkg.Service.Method` names.
pub fn parse_overrides(text: &str, methods: &BTreeSet<String>) -> Result<Overrides, String> {
    let raw: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut problems = Vec::new();
    for k in raw
        .keys()
        .filter(|k| !matches!(k.as_str(), "prefixes" | "unreachable"))
    {
        problems.push(format!("unknown section `{k}`"));
    }
    for s in ["prefixes", "unreachable"] {
        if !raw.contains_key(s) {
            problems.push(format!("missing section `{s}`"));
        }
    }
    if text != to_json(&raw) {
        problems.push(
            "not in canonical form (sorted keys, 2-space indent, trailing newline)".to_string(),
        );
    }
    for (section, entries) in &raw {
        for key in entries.keys().filter(|k| methods.contains(*k)) {
            problems.push(format!("`{key}` in `{section}`: method-level key"));
        }
    }
    for (key, v) in raw.get("prefixes").into_iter().flatten() {
        if !is_id(v) && !is_host_port(v) {
            problems.push(format!(
                "`{key}`: value `{v}` is neither an endpoint id ([a-z0-9-]+) nor host:port"
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let mut raw = raw;
    Ok(Overrides {
        prefixes: raw.remove("prefixes").unwrap_or_default(),
        unreachable: raw.remove("unreachable").unwrap_or_default(),
    })
}

pub fn parse_harvested(text: &str) -> Result<Harvested, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// Extracts `protoreflect.FullName("prefix"): "id"` rules from go-sdk `dynamic_endpoints.go`.
pub fn parse_go_map(source: &str) -> Result<BTreeMap<String, String>, String> {
    const MARK: &str = "protoreflect.FullName(\"";
    let mut map = BTreeMap::new();
    for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
        let Some((_, rest)) = line.split_once(MARK) else {
            continue;
        };
        let Some((key, rest)) = rest.split_once("\")") else {
            continue;
        };
        let Some((_, rest)) = rest.split_once(':') else {
            continue;
        };
        let Some((_, rest)) = rest.split_once('"') else {
            continue;
        };
        let Some((value, _)) = rest.split_once('"') else {
            continue;
        };
        map.insert(key.to_string(), value.to_string());
    }
    if map.is_empty() {
        return Err("dynamic_endpoints.go: no prefix rules matched, format changed?".to_string());
    }
    Ok(map)
}

/// Services of files routed into crates, minus `yandex.cloud.endpoint` (discovery is not resolved), by full name.
pub fn services(pool: &DescriptorPool) -> Result<Vec<ServiceDescriptor>, String> {
    let mut out: Vec<ServiceDescriptor> = crate::groups(pool)?
        .into_values()
        .flatten()
        .flat_map(|f| f.services().collect::<Vec<_>>())
        .filter(|s| s.package_name() != "yandex.cloud.endpoint")
        .collect();
    out.sort_by(|a, b| a.full_name().cmp(b.full_name()));
    Ok(out)
}

/// `"{service}.{method}"` for every method.
pub fn method_names(services: &[ServiceDescriptor]) -> BTreeSet<String> {
    services
        .iter()
        .flat_map(|s| {
            s.methods()
                .map(|m| format!("{}.{}", s.full_name(), m.name()))
        })
        .collect()
}

/// Longest rule matching `name` on segment boundaries.
pub fn longest<'a>(name: &str, rules: &'a BTreeMap<String, String>) -> Option<(&'a str, &'a str)> {
    let mut cur = name;
    loop {
        if let Some((k, v)) = rules.get_key_value(cur) {
            return Some((k, v));
        }
        cur = cur.rsplit_once('.')?.0;
    }
}

/// True when `service` is covered by an `unreachable` prefix.
pub fn is_unreachable(service: &str, o: &Overrides) -> bool {
    longest(service, &o.unreachable).is_some()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub prefix: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    Address { rule: Rule, address: String },
    Failed { rule: Option<Rule>, reason: String },
}

/// Overrides first, then the go-sdk map; an id must be in the snapshot.
pub fn resolve(service: &str, o: &Overrides, h: &Harvested) -> Resolved {
    let Some((prefix, value)) = longest(service, &o.prefixes).or_else(|| longest(service, &h.map))
    else {
        return Resolved::Failed {
            rule: None,
            reason: "no rule".to_string(),
        };
    };
    let rule = Rule {
        prefix: prefix.to_string(),
        value: value.to_string(),
    };
    if value.contains(':') {
        return Resolved::Address {
            address: value.to_string(),
            rule,
        };
    }
    match h.snapshot.get(value) {
        Some(address) => Resolved::Address {
            address: address.clone(),
            rule,
        },
        None => Resolved::Failed {
            reason: format!("id \"{value}\" is not in snapshot"),
            rule: Some(rule),
        },
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EndpointData {
    pub map: BTreeMap<String, String>,
    pub snapshot: BTreeMap<String, String>,
}

/// Resolve gate and map folding (spec section 5, items 4-5).
pub fn build(services: &[String], o: &Overrides, h: &Harvested) -> Result<EndpointData, String> {
    let mut errors = Vec::new();
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let mut dead = Vec::new();
    for s in services {
        match resolve(s, o, h) {
            Resolved::Address { rule, .. } => {
                map.insert(rule.prefix, rule.value);
            }
            Resolved::Failed { rule, reason } => {
                if is_unreachable(s, o) {
                    dead.push((s, rule));
                } else {
                    errors.push(format!("{s}: {reason}"));
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(format!(
            "endpoint resolve gate failed:\n{}\nadd a rule to tools/codegen/endpoints/overrides.json (prefixes) or list the service in unreachable",
            errors.join("\n")
        ));
    }
    // A dead rule stays when the runtime prefix walk would otherwise land on a parent rule.
    let working = map.clone();
    for (s, rule) in dead {
        if let (Some(r), Some(_)) = (rule, longest(s, &working)) {
            map.insert(r.prefix, r.value);
        }
    }
    let snapshot = map
        .values()
        .filter_map(|v| h.snapshot.get_key_value(v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(EndpointData { map, snapshot })
}

/// Text of `data.rs` (before rustfmt).
pub fn emit(data: &EndpointData) -> String {
    let mut out = String::from(
        "// @generated by yc-sdk-codegen from tools/codegen/endpoints/*.json. Do not edit.\n\
         //! Static endpoint data: proto prefix -> endpoint id | `host:port`, and the discovery snapshot.\n\
         //! Both slices are sorted by key (binary search).\n",
    );
    for (name, entries) in [("MAP", &data.map), ("SNAPSHOT", &data.snapshot)] {
        out += &format!("\npub(crate) static {name}: &[(&str, &str)] = &[\n");
        for (k, v) in entries {
            out += &format!("({k:?}, {v:?}),\n");
        }
        out += "];\n";
    }
    out
}

/// Text of `data.rs` from the two committed JSON files, behind the resolve gate.
pub fn generate(pool: &DescriptorPool, overrides: &str, harvested: &str) -> Result<String, String> {
    let services = services(pool)?;
    let o = parse_overrides(overrides, &method_names(&services))
        .map_err(|e| format!("tools/codegen/endpoints/overrides.json: {e}"))?;
    let h = parse_harvested(harvested)
        .map_err(|e| format!("tools/codegen/endpoints/harvested.json: {e}"))?;
    let names: Vec<String> = services.iter().map(|s| s.full_name().to_string()).collect();
    Ok(emit(&build(&names, &o, &h)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_names_the_bad_file() {
        let pool = crate::testing::pool();
        let e = generate(
            &pool,
            "{\n  \"prefixes\": {},\n  \"unreachable\": {}\n}\n",
            "{",
        )
        .unwrap_err();
        assert!(
            e.starts_with("tools/codegen/endpoints/harvested.json: "),
            "{e}"
        );
        let e = generate(&pool, "{", "{\"map\": {}, \"snapshot\": {}}").unwrap_err();
        assert!(
            e.starts_with("tools/codegen/endpoints/overrides.json: "),
            "{e}"
        );
    }

    const GO: &str = r#"
var endpoints = map[protoreflect.FullName]string{
	protoreflect.FullName("yandex.cloud.compute"):                      "compute",
	// a comment
	// protoreflect.FullName("yandex.cloud.dead"): "dead",
	protoreflect.FullName("yandex.cloud.kms.v1.SymmetricCryptoService"): "kms-crypto", // trailing
}
"#;

    #[test]
    fn go_map_parses_aligned_lines() {
        let m = parse_go_map(GO).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m["yandex.cloud.compute"], "compute");
        assert_eq!(
            m["yandex.cloud.kms.v1.SymmetricCryptoService"],
            "kms-crypto"
        );
    }

    #[test]
    fn go_map_without_rules_is_error() {
        let e = parse_go_map("package endpoints\n").unwrap_err();
        assert!(
            e.contains("no prefix rules matched, format changed?"),
            "{e}"
        );
    }

    #[test]
    fn overrides_valid() {
        let text = "{\n  \"prefixes\": {\n    \"a.b\": \"id-1\",\n    \"a.c\": \"h.example:443\"\n  },\n  \"unreachable\": {\n    \"a.d\": \"why\"\n  }\n}\n";
        let o = parse_overrides(text, &BTreeSet::new()).unwrap();
        assert_eq!(o.prefixes["a.c"], "h.example:443");
        assert_eq!(to_json(&o), text);
    }

    #[test]
    fn overrides_report_every_problem_at_once() {
        let methods = BTreeSet::from(["a.v1.S.Get".to_string()]);
        let text = r#"{"prefixes": {"z": "x", "a.v1.S.Get": "id", "b": "Bad Value", "c": "h:port"}, "unreachable": {}, "extra": {}}"#;
        let e = parse_overrides(text, &methods).unwrap_err();
        for needle in ["extra", "canonical", "a.v1.S.Get", "Bad Value", "h:port"] {
            assert!(e.contains(needle), "{needle} missing in: {e}");
        }
    }

    #[test]
    fn overrides_missing_section_is_named() {
        let e = parse_overrides("{\n  \"prefixes\": {}\n}\n", &BTreeSet::new()).unwrap_err();
        assert!(e.contains("unreachable"), "{e}");
        assert!(
            parse_overrides("{}\n", &BTreeSet::new())
                .unwrap_err()
                .contains("prefixes")
        );
    }

    #[test]
    fn harvested_round_trips() {
        let h = Harvested {
            map: BTreeMap::from([("a".into(), "x".into())]),
            snapshot: BTreeMap::from([("x".into(), "x.host:443".into())]),
        };
        assert_eq!(parse_harvested(&to_json(&h)).unwrap().snapshot, h.snapshot);
    }

    #[test]
    fn committed_overrides_are_valid() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/endpoints/overrides.json");
        parse_overrides(&std::fs::read_to_string(path).unwrap(), &BTreeSet::new()).unwrap();
    }

    fn m(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn names(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn longest_matches_on_segment_boundary() {
        let r = m(&[("a.b", "x"), ("a", "y")]);
        assert_eq!(longest("a.b.C", &r), Some(("a.b", "x")));
        assert_eq!(longest("a.bc.C", &r), Some(("a", "y")));
        assert_eq!(longest("z.C", &r), None);
    }

    #[test]
    fn services_skip_endpoint_package() {
        let pool = crate::testing::pool_with(&[(
            "yandex/cloud/endpoint/api_endpoint_service.proto",
            "syntax = \"proto3\"; package yandex.cloud.endpoint; message E {} service ApiEndpointService { rpc List(E) returns (E); }",
        )])
        .unwrap();
        let s: Vec<String> = services(&pool)
            .unwrap()
            .iter()
            .map(|s| s.full_name().to_string())
            .collect();
        assert!(!s.iter().any(|n| n.starts_with("yandex.cloud.endpoint.")));
        assert!(!s.is_empty());
        assert!(s.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn short_override_beats_deep_go_rule() {
        let o = Overrides {
            prefixes: m(&[("p.ai", "ai-fm")]),
            ..Default::default()
        };
        let h = Harvested {
            map: m(&[("p.ai.v1", "typo")]),
            snapshot: m(&[("ai-fm", "fm:443")]),
        };
        let d = build(&names(&["p.ai.v1.S"]), &o, &h).unwrap();
        assert_eq!(d.map, m(&[("p.ai", "ai-fm")]));
        assert_eq!(d.snapshot, m(&[("ai-fm", "fm:443")]));
    }

    #[test]
    fn deep_override_lives_next_to_parent_go_rule() {
        let o = Overrides {
            prefixes: m(&[("p.x.v1.Events", "ev")]),
            ..Default::default()
        };
        let h = Harvested {
            map: m(&[("p.x", "x")]),
            snapshot: m(&[("ev", "ev:443"), ("x", "x:443")]),
        };
        let d = build(&names(&["p.x.v1.Events", "p.x.v1.Other"]), &o, &h).unwrap();
        assert_eq!(d.map, m(&[("p.x", "x"), ("p.x.v1.Events", "ev")]));
    }

    #[test]
    fn address_rule_skips_snapshot() {
        let o = Overrides {
            prefixes: m(&[("p.s", "s.host:443")]),
            ..Default::default()
        };
        let d = build(&names(&["p.s.v3.S"]), &o, &Harvested::default()).unwrap();
        assert_eq!(d.map, m(&[("p.s", "s.host:443")]));
        assert!(d.snapshot.is_empty());
    }

    #[test]
    fn unreachable_with_working_rule_stays_in_map() {
        let o = Overrides {
            unreachable: m(&[("p.a.v1alpha", "why")]),
            ..Default::default()
        };
        let h = Harvested {
            map: m(&[("p.a", "a")]),
            snapshot: m(&[("a", "a:443")]),
        };
        assert_eq!(
            build(&names(&["p.a.v1alpha.S"]), &o, &h).unwrap().map,
            m(&[("p.a", "a")])
        );
    }

    #[test]
    fn gate_lists_every_failure() {
        let h = Harvested {
            map: m(&[("p.dead", "gone")]),
            ..Default::default()
        };
        let e = build(&names(&["p.none.S", "p.dead.S"]), &Overrides::default(), &h).unwrap_err();
        assert!(e.contains("p.none.S: no rule"), "{e}");
        assert!(
            e.contains(r#"p.dead.S: id "gone" is not in snapshot"#),
            "{e}"
        );
        assert!(e.contains("tools/codegen/endpoints/overrides.json"), "{e}");
    }

    #[test]
    fn unreachable_without_working_rule_is_left_out() {
        let o = Overrides {
            unreachable: m(&[("p.dead", "why")]),
            ..Default::default()
        };
        let h = Harvested {
            map: m(&[("p.dead", "gone")]),
            ..Default::default()
        };
        let d = build(&names(&["p.dead.v1.S"]), &o, &h).unwrap();
        assert!(d.map.is_empty() && d.snapshot.is_empty());
    }

    #[test]
    fn dead_rule_kept_when_parent_rule_would_catch_it() {
        let o = Overrides {
            unreachable: m(&[("p.dead", "why")]),
            ..Default::default()
        };
        let h = Harvested {
            map: m(&[("p", "pid"), ("p.dead", "gone")]),
            snapshot: m(&[("pid", "p:443")]),
        };
        let d = build(&names(&["p.live.S", "p.dead.S"]), &o, &h).unwrap();
        assert_eq!(d.map, m(&[("p", "pid"), ("p.dead", "gone")]));
        assert_eq!(d.snapshot, m(&[("pid", "p:443")]));
    }

    #[test]
    fn unused_rules_and_ids_are_dropped() {
        let h = Harvested {
            map: m(&[("p.a", "a"), ("p.unused", "u")]),
            snapshot: m(&[("a", "a:443"), ("u", "u:443"), ("z", "z:443")]),
        };
        let d = build(&names(&["p.a.S"]), &Overrides::default(), &h).unwrap();
        assert_eq!(d.map, m(&[("p.a", "a")]));
        assert_eq!(d.snapshot, m(&[("a", "a:443")]));
    }

    #[test]
    fn emit_is_sorted_and_deterministic() {
        let d = EndpointData {
            map: m(&[("b.x", "b"), ("a.x", "a")]),
            snapshot: m(&[("b", "b:443"), ("a", "a:443")]),
        };
        let text = emit(&d);
        assert!(text.starts_with(
            "// @generated by yc-sdk-codegen from tools/codegen/endpoints/*.json. Do not edit.\n"
        ));
        assert!(text.find(r#"("a.x", "a")"#).unwrap() < text.find(r#"("b.x", "b")"#).unwrap());
        assert!(text.contains("pub(crate) static MAP: &[(&str, &str)] = &["));
        assert!(text.contains("pub(crate) static SNAPSHOT: &[(&str, &str)] = &["));
        assert_eq!(text, emit(&d));
    }
}
