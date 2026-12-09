//! Endpoint data formats (`overrides.json`, harvest snapshot) and the go-sdk map parser.

use std::collections::{BTreeMap, BTreeSet};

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

fn is_host_port(v: &str) -> bool {
    v.rsplit_once(':')
        .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok())
}

/// Parses and validates `overrides.json`; `methods` are full `pkg.Service.Method` names.
pub fn parse_overrides(text: &str, methods: &BTreeSet<String>) -> Result<Overrides, String> {
    let raw: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(text).map_err(|e| format!("overrides.json: {e}"))?;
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
    serde_json::from_str(text).map_err(|e| format!("harvest snapshot: {e}"))
}

/// Extracts `protoreflect.FullName("prefix"): "id"` rules from go-sdk `dynamic_endpoints.go`.
pub fn parse_go_map(source: &str) -> Result<BTreeMap<String, String>, String> {
    const MARK: &str = "protoreflect.FullName(\"";
    let mut map = BTreeMap::new();
    for line in source.lines() {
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

#[cfg(test)]
mod tests {
    use super::*;

    const GO: &str = r#"
var endpoints = map[protoreflect.FullName]string{
	protoreflect.FullName("yandex.cloud.compute"):                      "compute",
	// a comment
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
}
