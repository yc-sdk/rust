//! Cargo features and dependencies of a crate from the type references of its groups (spec §3.4).

use std::collections::{BTreeMap, BTreeSet};

use prost_reflect::{FileDescriptor, MessageDescriptor};

use crate::layout::{Loc, crate_name, feature};
use crate::model::{CallKind, Payload, ServiceModel, field_message};
use crate::types::TypeIndex;

const WRAPPERS_AND_EMPTY: &[&str] = &[
    "Empty",
    "DoubleValue",
    "FloatValue",
    "Int64Value",
    "UInt64Value",
    "Int32Value",
    "UInt32Value",
    "BoolValue",
    "StringValue",
    "BytesValue",
];

/// Full names of all types referenced by the files of a group and by its clients.
pub fn refs(files: &[FileDescriptor], services: &[ServiceModel]) -> BTreeSet<String> {
    fn message(m: &MessageDescriptor, out: &mut BTreeSet<String>) {
        for field in m.fields() {
            match field.kind() {
                prost_reflect::Kind::Message(t) if t.is_map_entry() => message(&t, out),
                prost_reflect::Kind::Message(t) => {
                    out.insert(t.full_name().to_string());
                }
                prost_reflect::Kind::Enum(t) => {
                    out.insert(t.full_name().to_string());
                }
                _ => {}
            }
        }
        for nested in m.child_messages() {
            message(&nested, out);
        }
    }
    let mut out = BTreeSet::new();
    for file in files {
        for m in file.messages() {
            message(&m, &mut out);
        }
    }
    for service in services {
        for method in &service.methods {
            out.insert(method.desc.input().full_name().to_string());
            out.insert(method.desc.output().full_name().to_string());
            // Builder setters name the types of the request's fields (map values included).
            for field in method.desc.input().fields() {
                match field.kind() {
                    prost_reflect::Kind::Enum(t) => {
                        out.insert(t.full_name().to_string());
                    }
                    _ => {
                        if let Some(t) = field_message(&field) {
                            out.insert(t.full_name().to_string());
                        }
                    }
                }
            }
            if let Some(paging) = &method.paging {
                out.insert(paging.item.clone());
            }
            if let CallKind::Operation { metadata, response } = &method.kind {
                for payload in [metadata, response] {
                    match payload {
                        Payload::Message(name) => {
                            out.insert(name.clone());
                        }
                        Payload::Any => {
                            out.insert("google.protobuf.Any".to_string());
                        }
                        Payload::Unit => {}
                    }
                }
            }
        }
    }
    out
}

/// Groups referenced from `loc` (itself excluded); a reference to a type without a place is an error.
pub fn deps(
    loc: &Loc,
    refs: &BTreeSet<String>,
    index: &TypeIndex,
) -> Result<BTreeSet<Loc>, String> {
    let mut out = BTreeSet::new();
    for name in refs.iter().filter(|n| !n.starts_with("google.protobuf.")) {
        let target = index
            .loc(name)
            .ok_or_else(|| format!("{loc}: type `{name}` has no place in the layout"))?;
        if target != loc {
            out.insert(target.clone());
        }
    }
    Ok(out)
}

/// The generated code mentions `::prost_types` (wrappers and `Empty` map to primitives and `()`).
pub fn uses_prost_types(refs: &BTreeSet<String>) -> bool {
    refs.iter().any(|n| {
        n.strip_prefix("google.protobuf.")
            .is_some_and(|t| !WRAPPERS_AND_EMPTY.contains(&t))
    })
}

/// What a group contributes to its crate manifest.
pub struct GroupDeps {
    pub loc: Loc,
    pub deps: BTreeSet<Loc>,
    pub uses_core: bool,
    pub uses_prost_types: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dependency {
    pub optional: bool,
    /// Features of a non-optional dependency.
    pub features: BTreeSet<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Feature → what it enables; `default` is all of them.
    pub features: BTreeMap<String, BTreeSet<String>>,
    /// Area crates by crate name.
    pub deps: BTreeMap<String, Dependency>,
    pub uses_core: bool,
    pub uses_prost_types: bool,
}

/// Manifest of the area crate `krate` from its groups.
pub fn manifest(krate: &str, groups: &[GroupDeps]) -> Result<Manifest, String> {
    let own: BTreeSet<&[String]> = groups.iter().map(|g| g.loc.module.as_slice()).collect();
    let mut m = Manifest::default();
    // Crates required by the (ungated) crate root.
    for g in groups.iter().filter(|g| g.loc.module.is_empty()) {
        for d in g.deps.iter().filter(|d| !d.is_core()) {
            if d.krate == krate {
                return Err(format!(
                    "{}: the crate root refers to the feature-gated module {d}",
                    g.loc
                ));
            }
            let dep = m.deps.entry(crate_name(&d.krate)).or_default();
            dep.features.extend(d.feature());
        }
    }
    for g in groups {
        m.uses_core |= g.uses_core || g.deps.iter().any(Loc::is_core);
        m.uses_prost_types |= g.uses_prost_types;
        let Some(name) = g.loc.feature() else {
            continue;
        };
        let mut enables = BTreeSet::new();
        let ancestor = (1..g.loc.module.len())
            .rev()
            .map(|i| &g.loc.module[..i])
            .find(|a| own.contains(a));
        enables.extend(ancestor.map(feature));
        for d in g.deps.iter().filter(|d| !d.is_core()) {
            if d.krate == krate {
                enables.extend(d.feature());
                continue;
            }
            let dep_name = crate_name(&d.krate);
            let dep = m
                .deps
                .entry(dep_name.clone())
                .or_insert_with(|| Dependency {
                    optional: true,
                    ..Default::default()
                });
            if dep.optional {
                enables.insert(format!("dep:{dep_name}"));
            }
            enables.extend(d.feature().map(|f| format!("{dep_name}/{f}")));
        }
        m.features.insert(name, enables);
    }
    Ok(m)
}

/// `cfg` predicate for the declaration of module `m` of an area crate: its own feature, or for a
/// container without protos the features of its descendants (`any(...)` only if there are several).
pub fn module_cfg(own: &BTreeSet<Vec<String>>, m: &[String]) -> String {
    if own.contains(m) {
        return format!("feature = \"{}\"", feature(m));
    }
    let features: Vec<String> = own
        .iter()
        .filter(|o| o.starts_with(m))
        .map(|o| format!("feature = \"{}\"", feature(o)))
        .collect();
    match features.as_slice() {
        [one] => one.clone(),
        many => format!("any({})", many.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(module: &[&str], deps: &[Loc]) -> GroupDeps {
        GroupDeps {
            loc: Loc::new("a", module),
            deps: deps.iter().cloned().collect(),
            uses_core: false,
            uses_prost_types: false,
        }
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn features_and_deps() {
        let groups = [
            group(&[], &[Loc::new("b", &["v1"]), Loc::new("", &["operation"])]),
            group(
                &["v1"],
                &[
                    Loc::new("a", &[]),
                    Loc::new("c", &[]),
                    Loc::new("b", &["v2"]),
                ],
            ),
            group(&["v1", "x", "y"], &[Loc::new("c", &["v1"])]),
            group(&["v2"], &[Loc::new("a", &["v1"])]),
        ];
        let m = manifest("a", &groups).unwrap();
        assert_eq!(m.features["v1"], set(&["dep:yc-sdk-c", "yc-sdk-b/v2"]));
        // Nearest ancestor with protos: `v1`, not the container `v1::x`.
        assert_eq!(
            m.features["v1-x-y"],
            set(&["dep:yc-sdk-c", "v1", "yc-sdk-c/v1"])
        );
        assert_eq!(m.features["v2"], set(&["v1"]));
        assert!(!m.features.contains_key(""));
        assert_eq!(
            m.deps["yc-sdk-b"],
            Dependency {
                optional: false,
                features: set(&["v1"])
            }
        );
        assert_eq!(
            m.deps["yc-sdk-c"],
            Dependency {
                optional: true,
                features: set(&[])
            }
        );
        assert!(m.uses_core && !m.uses_prost_types);
    }

    #[test]
    fn root_referring_to_gated_module_is_an_error() {
        let groups = [group(&[], &[Loc::new("a", &["v1"])]), group(&["v1"], &[])];
        assert!(
            manifest("a", &groups)
                .unwrap_err()
                .contains("feature-gated")
        );
    }

    #[test]
    fn cfg_of_modules_and_containers() {
        let own: BTreeSet<Vec<String>> =
            [vec!["v1"], vec!["mdb", "pg", "v1"], vec!["mdb", "my", "v1"]]
                .iter()
                .map(|m| m.iter().map(|s| s.to_string()).collect())
                .collect();
        let m = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(module_cfg(&own, &m(&["v1"])), "feature = \"v1\"");
        assert_eq!(
            module_cfg(&own, &m(&["mdb", "pg"])),
            "feature = \"mdb-pg-v1\""
        );
        assert_eq!(
            module_cfg(&own, &m(&["mdb"])),
            "any(feature = \"mdb-my-v1\", feature = \"mdb-pg-v1\")"
        );
    }

    #[test]
    fn prost_types_only_for_real_wkt() {
        assert!(!uses_prost_types(&set(&[
            "google.protobuf.Int64Value",
            "google.protobuf.Empty",
            "a.B"
        ])));
        assert!(uses_prost_types(&set(&["google.protobuf.Timestamp"])));
        assert!(uses_prost_types(&set(&["google.protobuf.Any"])));
    }
}
