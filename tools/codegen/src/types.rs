//! Index of generated types and the prost-build call per group (spec §3.3).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use prost_build::Module;
use prost_reflect::{FileDescriptor, MessageDescriptor};

use crate::layout::Loc;
use crate::names::{to_snake, to_upper_camel};

/// Every message and enum of the generated groups, nested ones included (map entries excluded).
pub struct TypeIndex {
    /// Full proto name (no leading dot) → group and the chain of proto names from the top-level type.
    types: BTreeMap<String, (Loc, Vec<String>)>,
}

impl TypeIndex {
    pub fn new(groups: &BTreeMap<Loc, Vec<FileDescriptor>>) -> TypeIndex {
        let mut types = BTreeMap::new();
        for (loc, files) in groups {
            for file in files {
                for message in file.messages() {
                    add_message(&mut types, loc, &[], &message);
                }
                for e in file.enums() {
                    types.insert(
                        e.full_name().to_string(),
                        (loc.clone(), vec![e.name().to_string()]),
                    );
                }
            }
        }
        TypeIndex { types }
    }

    /// Group of a generated type.
    pub fn loc(&self, full: &str) -> Option<&Loc> {
        self.types.get(full).map(|(loc, _)| loc)
    }

    /// Rust path of a type as seen from code in group `from`, `supers` modules below the group module.
    ///
    /// Types of the same group get a relative path (`super::` × `supers`), others an absolute one.
    /// Well-known types follow prost: `Empty` → `()`, wrappers → primitives, others → `::prost_types`.
    pub fn path(&self, full: &str, from: &Loc, supers: usize) -> Result<String, String> {
        if let Some(name) = full.strip_prefix("google.protobuf.") {
            return Ok(wkt_path(name));
        }
        let (loc, chain) = self.get(full)?;
        let (last, parents) = chain.split_last().expect("chain is never empty");
        let mut segments: Vec<String> = parents.iter().map(|p| to_snake(p)).collect();
        segments.push(to_upper_camel(last));
        Ok(self.prefix(loc, from, supers) + &segments.join("::"))
    }

    /// Rust path of the module prost generates for the nested types of a message
    /// (`super::create_instance_request`): oneof enums live there.
    pub fn scope(&self, full: &str, from: &Loc, supers: usize) -> Result<String, String> {
        let (loc, chain) = self.get(full)?;
        let segments: Vec<String> = chain.iter().map(|p| to_snake(p)).collect();
        Ok(self.prefix(loc, from, supers) + &segments.join("::"))
    }

    /// `extern_path` entries for prost: every type outside the group, at its absolute path.
    pub fn extern_paths(&self, group: &Loc) -> Vec<(String, String)> {
        self.types
            .iter()
            .filter(|(_, (loc, _))| loc != group)
            .map(|(full, _)| {
                (
                    format!(".{full}"),
                    self.path(full, group, 0).expect("indexed type"),
                )
            })
            .collect()
    }

    fn get(&self, full: &str) -> Result<&(Loc, Vec<String>), String> {
        self.types
            .get(full)
            .ok_or_else(|| format!("type `{full}` has no place in the layout"))
    }

    fn prefix(&self, loc: &Loc, from: &Loc, supers: usize) -> String {
        if loc == from {
            "super::".repeat(supers)
        } else {
            loc.rust_path(&from.krate) + "::"
        }
    }
}

fn add_message(
    types: &mut BTreeMap<String, (Loc, Vec<String>)>,
    loc: &Loc,
    parents: &[String],
    message: &MessageDescriptor,
) {
    if message.is_map_entry() {
        return;
    }
    let mut chain = parents.to_vec();
    chain.push(message.name().to_string());
    for nested in message.child_messages() {
        add_message(types, loc, &chain, &nested);
    }
    for e in message.child_enums() {
        let mut enum_chain = chain.clone();
        enum_chain.push(e.name().to_string());
        types.insert(e.full_name().to_string(), (loc.clone(), enum_chain));
    }
    types.insert(message.full_name().to_string(), (loc.clone(), chain));
}

fn wkt_path(name: &str) -> String {
    let primitive = match name {
        "Empty" => "()",
        "DoubleValue" => "f64",
        "FloatValue" => "f32",
        "Int64Value" => "i64",
        "UInt64Value" => "u64",
        "Int32Value" => "i32",
        "UInt32Value" => "u32",
        "BoolValue" => "bool",
        "StringValue" => "::std::string::String",
        "BytesValue" => "::std::vec::Vec<u8>",
        _ => return format!("::prost_types::{}", to_upper_camel(name)),
    };
    primitive.to_string()
}

/// Runs prost-build for one group and returns its code.
///
/// The group's files go under the module label "own"; their transitive imports go under
/// "discard" (prost needs them in its message graph; that output is thrown away).
pub fn generate_group(
    loc: &Loc,
    files: &[FileDescriptor],
    index: &TypeIndex,
) -> Result<String, String> {
    let mut config = prost_build::Config::new();
    config.enable_type_names();
    for (proto, rust) in index.extern_paths(loc) {
        config.extern_path(proto, rust);
    }
    let own = Module::from_parts(["own"]);
    let discard = Module::from_parts(["discard"]);
    let own_names: BTreeSet<&str> = files.iter().map(|f| f.name()).collect();
    let mut imports = BTreeMap::new();
    let mut stack: Vec<FileDescriptor> = files.iter().flat_map(|f| f.dependencies()).collect();
    while let Some(file) = stack.pop() {
        if own_names.contains(file.name()) || imports.contains_key(file.name()) {
            continue;
        }
        stack.extend(file.dependencies());
        imports.insert(file.name().to_string(), file);
    }
    let mut requests: Vec<_> = files
        .iter()
        .map(|f| (own.clone(), f.file_descriptor_proto().clone()))
        .collect();
    requests.extend(
        imports
            .values()
            .map(|f| (discard.clone(), f.file_descriptor_proto().clone())),
    );
    let mut output = config
        .generate(requests)
        .map_err(|e| format!("{loc}: prost-build: {e}"))?;
    let defines_types = files
        .iter()
        .any(|f| f.messages().len() + f.enums().len() > 0);
    match output.remove(&own) {
        Some(code) => Ok(fence_indented_docs(&code)),
        None if !defines_types => Ok(String::new()),
        None => Err(format!("{loc}: prost-build produced no output")),
    }
}

/// Wraps indented code blocks of `///` docs in ```` ```text ````: rustdoc would compile them as
/// Rust doctests (googleapis comments carry JSON examples).
fn fence_indented_docs(code: &str) -> String {
    // (indent before `///`, text after `///`) of a doc line.
    fn split(line: &str) -> Option<(&str, &str)> {
        let rest = line.trim_start();
        let text = rest.strip_prefix("///")?;
        Some((&line[..line.len() - rest.len()], text))
    }
    let indented = |l: &str| split(l).is_some_and(|(_, t)| t.starts_with("     "));
    let blank = |l: &str| split(l).is_some_and(|(_, t)| t.trim().is_empty());
    let lines: Vec<&str> = code.lines().collect();
    let mut out = String::with_capacity(code.len());
    let mut open = false;
    for (i, line) in lines.iter().enumerate() {
        let prev_blank = i > 0 && blank(lines[i - 1]);
        if !open && indented(line) && prev_blank {
            let (ind, _) = split(line).unwrap();
            writeln!(out, "{ind}/// ```text").unwrap();
            open = true;
        } else if open && !indented(line) {
            // Blank lines between indented lines stay inside the block.
            let mut j = i;
            while j < lines.len() && blank(lines[j]) {
                j += 1;
            }
            if !(j > i && j < lines.len() && indented(lines[j])) {
                let (ind, _) = split(line).unwrap_or(("", ""));
                writeln!(out, "{ind}/// ```").unwrap();
                open = false;
            }
        }
        writeln!(out, "{line}").unwrap();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn index() -> (BTreeMap<Loc, Vec<FileDescriptor>>, TypeIndex) {
        let groups = testing::groups(&testing::pool());
        let index = TypeIndex::new(&groups);
        (groups, index)
    }

    #[test]
    fn indented_docs_are_fenced() {
        let code = "/// A.\n///\n///      { \"a\": 1\n///\n///        \"b\": 2 }\n///\n/// B.\npub struct X;\n";
        assert_eq!(
            fence_indented_docs(code),
            "/// A.\n///\n/// ```text\n///      { \"a\": 1\n///\n///        \"b\": 2 }\n/// ```\n///\n/// B.\npub struct X;\n"
        );
    }

    #[test]
    fn paths() {
        let (_, index) = index();
        let v1 = Loc::new("demo", &["v1"]);
        assert_eq!(
            index.path("yandex.cloud.demo.v1.Widget", &v1, 0).unwrap(),
            "Widget"
        );
        assert_eq!(
            index
                .path("yandex.cloud.demo.v1.Widget.Color", &v1, 1)
                .unwrap(),
            "super::widget::Color"
        );
        assert_eq!(
            index.path("yandex.cloud.demo.Tag", &v1, 0).unwrap(),
            "crate::Tag"
        );
        assert_eq!(
            index
                .path(
                    "yandex.cloud.demo.v1.Widget.Part",
                    &Loc::new("other", &["v1"]),
                    0
                )
                .unwrap(),
            "::yc_sdk_demo::v1::widget::Part"
        );
        assert_eq!(
            index.path("google.type.DayOfWeek", &v1, 0).unwrap(),
            "::yc_sdk::google::r#type::DayOfWeek"
        );
        assert_eq!(
            index.path("google.protobuf.Timestamp", &v1, 0).unwrap(),
            "::prost_types::Timestamp"
        );
        assert_eq!(
            index.path("google.protobuf.Int64Value", &v1, 0).unwrap(),
            "i64"
        );
        assert_eq!(index.path("google.protobuf.Empty", &v1, 0).unwrap(), "()");
        assert_eq!(
            index
                .scope("yandex.cloud.demo.v1.CreateWidgetRequest", &v1, 1)
                .unwrap(),
            "super::create_widget_request"
        );
        // One package in two directories: split by directory, not by package.
        let b = Loc::new("demo", &["split", "b"]);
        assert_eq!(
            index
                .path("yandex.cloud.demo.split.X.Inner", &b, 0)
                .unwrap(),
            "crate::split::a::x::Inner"
        );
        assert!(
            index
                .path("yandex.cloud.nope.Thing", &v1, 0)
                .unwrap_err()
                .contains("no place")
        );
    }

    #[test]
    fn map_entries_are_not_types() {
        let (_, index) = index();
        assert!(
            index
                .loc("yandex.cloud.demo.v1.Widget.LabelsEntry")
                .is_none()
        );
        assert!(index.loc("yandex.cloud.demo.v1.Widget.Part").is_some());
    }

    #[test]
    fn prost_output_uses_extern_paths() {
        let (groups, index) = index();
        let b = Loc::new("demo", &["split", "b"]);
        let code = generate_group(&b, &groups[&b], &index).unwrap();
        assert!(code.contains("pub struct Y"), "{code}");
        assert!(code.contains("crate::split::a::x::Inner"), "{code}");
        assert!(!code.contains("pub struct X"), "{code}");
        let v1 = Loc::new("demo", &["v1"]);
        let code = generate_group(&v1, &groups[&v1], &index).unwrap();
        assert!(code.contains("impl ::prost::Name for Widget"), "{code}");
        assert!(
            code.contains("::yc_sdk::google::r#type::DayOfWeek"),
            "{code}"
        );
        assert!(
            code.contains("::core::option::Option<::prost_types::Timestamp>"),
            "{code}"
        );
    }
}
