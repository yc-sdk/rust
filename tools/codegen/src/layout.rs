//! Where each proto file goes: crate and module (spec §3.1–3.2).

use std::fmt;

use crate::names;

/// A generation group: a crate and a module inside it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Loc {
    /// Area (`compute` for `yc-sdk-compute`); empty for the core crate `yc-sdk`.
    pub krate: String,
    /// Module path as directory names (`["v1", "instancegroup"]`); empty for the crate root.
    pub module: Vec<String>,
}

impl Loc {
    pub fn new(krate: &str, module: &[&str]) -> Loc {
        Loc {
            krate: krate.to_string(),
            module: module.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn is_core(&self) -> bool {
        self.krate.is_empty()
    }

    /// `yc-sdk-compute`, `yc-sdk`.
    pub fn crate_name(&self) -> String {
        crate_name(&self.krate)
    }

    /// Feature gating the module; `None` for the core crate and crate roots.
    pub fn feature(&self) -> Option<String> {
        (!self.is_core() && !self.module.is_empty()).then(|| feature(&self.module))
    }

    /// Absolute Rust path of the module: `crate::v1` inside the same area crate, `::yc_sdk_compute::v1`
    /// from another crate, `::yc_sdk::operation` for core (generated code always names core `::yc_sdk`).
    pub fn rust_path(&self, from_crate: &str) -> String {
        let mut path = if !self.is_core() && self.krate == from_crate {
            "crate".to_string()
        } else {
            format!("::{}", self.crate_name().replace('-', "_"))
        };
        for segment in &self.module {
            path.push_str("::");
            path.push_str(&module_segment(segment));
        }
        path
    }
}

impl fmt::Display for Loc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.crate_name())?;
        for segment in &self.module {
            write!(f, "::{segment}")?;
        }
        Ok(())
    }
}

pub fn crate_name(krate: &str) -> String {
    if krate.is_empty() {
        "yc-sdk".to_string()
    } else {
        format!("yc-sdk-{krate}")
    }
}

/// Feature name of a module: segments joined with `-`.
pub fn feature(module: &[String]) -> String {
    module.join("-")
}

/// A directory name as a Rust module name: keywords become raw identifiers (`r#type`).
pub fn module_segment(dir: &str) -> String {
    names::sanitize(dir)
}

/// Places a proto file; `None` for files that are not generated.
///
/// `has_definitions`: the file defines at least one message, enum or service.
pub fn place(file: &str, has_definitions: bool) -> Result<Option<Loc>, String> {
    let skipped = ["google/protobuf/", "google/api/", "yandex/cloud/api/"];
    if skipped.iter().any(|p| file.starts_with(p)) || file == "yandex/cloud/validation.proto" {
        return Ok(None);
    }
    let mut dirs: Vec<&str> = file.split('/').collect();
    let name = dirs.pop().unwrap_or_default();
    for dir in &dirs {
        let valid = dir
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && dir.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid || matches!(*dir, "crate" | "self" | "super" | "Self") {
            return Err(format!("{file}: directory `{dir}` cannot be a Rust module"));
        }
    }
    let loc = match dirs.as_slice() {
        ["google", "rpc" | "type", ..] => Loc::new("", &dirs),
        ["yandex", "cloud", "operation" | "endpoint", rest @ ..] => {
            Loc::new("", &[&dirs[2..3], rest].concat())
        }
        ["yandex", "cloud", "iam", "v1"] if name == "iam_token_service.proto" => {
            Loc::new("", &["iam", "v1"])
        }
        ["yandex", "cloud", area, rest @ ..] => Loc::new(area, rest),
        _ => return Err(format!("{file}: path is outside the layout rules")),
    };
    Ok(has_definitions.then_some(loc))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(file: &str) -> Loc {
        place(file, true).unwrap().unwrap()
    }

    #[test]
    fn areas_and_roots() {
        assert_eq!(
            placed("yandex/cloud/compute/v1/instance.proto"),
            Loc::new("compute", &["v1"])
        );
        assert_eq!(
            placed("yandex/cloud/compute/v1/instancegroup/x.proto"),
            Loc::new("compute", &["v1", "instancegroup"])
        );
        assert_eq!(
            placed("yandex/cloud/iam/subject.proto"),
            Loc::new("iam", &[])
        );
        assert_eq!(
            placed("yandex/cloud/ai/stt/v3/stt.proto"),
            Loc::new("ai", &["stt", "v3"])
        );
    }

    #[test]
    fn core() {
        assert_eq!(
            placed("google/rpc/status.proto"),
            Loc::new("", &["google", "rpc"])
        );
        assert_eq!(
            placed("google/type/dayofweek.proto"),
            Loc::new("", &["google", "type"])
        );
        assert_eq!(
            placed("yandex/cloud/operation/operation.proto"),
            Loc::new("", &["operation"])
        );
        assert_eq!(
            placed("yandex/cloud/endpoint/api_endpoint.proto"),
            Loc::new("", &["endpoint"])
        );
        assert_eq!(
            placed("yandex/cloud/iam/v1/iam_token_service.proto"),
            Loc::new("", &["iam", "v1"])
        );
        assert_eq!(
            placed("yandex/cloud/iam/v1/user.proto"),
            Loc::new("iam", &["v1"])
        );
    }

    #[test]
    fn skipped() {
        for file in [
            "google/protobuf/timestamp.proto",
            "google/api/annotations.proto",
            "yandex/cloud/api/operation.proto",
            "yandex/cloud/validation.proto",
        ] {
            assert_eq!(place(file, true).unwrap(), None, "{file}");
        }
        assert_eq!(
            place("yandex/cloud/operation/package_options.proto", false).unwrap(),
            None
        );
    }

    #[test]
    fn errors() {
        assert!(
            place("yandex/cloud/demo/crate/x.proto", true)
                .unwrap_err()
                .contains("`crate`")
        );
        assert!(place("yandex/cloud/demo/1x/x.proto", true).is_err());
        assert!(
            place("google/longrunning/operations.proto", true)
                .unwrap_err()
                .contains("outside")
        );
        assert!(place("yandex/x.proto", true).is_err());
    }

    #[test]
    fn names_and_paths() {
        let loc = Loc::new("compute", &["v1", "instancegroup"]);
        assert_eq!(loc.crate_name(), "yc-sdk-compute");
        assert_eq!(loc.feature().as_deref(), Some("v1-instancegroup"));
        assert_eq!(loc.rust_path("compute"), "crate::v1::instancegroup");
        assert_eq!(loc.rust_path("vpc"), "::yc_sdk_compute::v1::instancegroup");
        assert_eq!(loc.to_string(), "yc-sdk-compute::v1::instancegroup");
        assert_eq!(Loc::new("iam", &[]).feature(), None);
        let core = Loc::new("", &["google", "type"]);
        assert_eq!(core.feature(), None);
        assert_eq!(core.rust_path(""), "::yc_sdk::google::r#type");
        assert_eq!(core.rust_path("compute"), "::yc_sdk::google::r#type");
    }
}
