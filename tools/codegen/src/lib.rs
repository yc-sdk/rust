//! Generator of the `yc-sdk-*` crates from the cloudapi protos (spec: subproject 2).

pub mod client;
pub mod endpoints;
pub mod features;
pub mod harvest;
pub mod input;
pub mod layout;
pub mod model;
pub mod names;
pub mod probe;
pub mod scaffold;
#[cfg(test)]
mod testing;
pub mod types;
pub mod validate;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use prost_reflect::{DescriptorPool, FileDescriptor};

use crate::features::GroupDeps;
use crate::layout::{Loc, module_segment};
use crate::scaffold::{HEADER, ModuleInfo};
use crate::types::TypeIndex;

/// Generates everything from `root/cloudapi` into `root/crates`; returns the number of files written.
pub fn run(root: &Path, version: &str) -> Result<usize, String> {
    let pool = compile_cloudapi(root)?;
    let read = |name: &str| fs::read_to_string(root.join(name)).map_err(|e| format!("{name}: {e}"));
    let inputs = Inputs {
        version,
        license: &read("LICENSE")?,
        notice: &read("NOTICE")?,
    };
    let mut output = generate(&pool, &inputs)?;
    // Hand-written file made generated; `write` overwrites it, `rustfmt` formats it.
    output.insert(
        "crates/yc-sdk/src/endpoints/data.rs".into(),
        endpoints::generate(
            &pool,
            &read("tools/codegen/endpoints/overrides.json")?,
            &read("tools/codegen/endpoints/harvested.json")?,
        )?,
    );
    write(root, &output)?;
    rustfmt(root, &output)?;
    Ok(output.len())
}

/// Compiles all protos of `root/cloudapi` (plus `google/rpc/error_details.proto`).
pub fn compile_cloudapi(root: &Path) -> Result<DescriptorPool, String> {
    let cloudapi = root.join("cloudapi");
    let mut files = input::proto_files(&cloudapi)?;
    // No Yandex proto imports it, but core needs it for `ErrorDetail`.
    files.push("google/rpc/error_details.proto".into());
    input::compile(
        &[cloudapi.clone(), cloudapi.join("third_party/googleapis")],
        &files,
    )
}

/// What goes into every crate besides the protos.
pub struct Inputs<'a> {
    pub version: &'a str,
    pub license: &'a str,
    pub notice: &'a str,
}

/// Generated files by path relative to the workspace root (before rustfmt).
pub fn generate(
    pool: &DescriptorPool,
    inputs: &Inputs,
) -> Result<BTreeMap<String, String>, String> {
    let groups = groups(pool)?;
    let index = TypeIndex::new(&groups);
    let ext = model::Ext::from_pool(pool)?;
    let validated = model::validated(pool, &ext);
    let mut out = BTreeMap::new();
    let mut crates: BTreeMap<String, Vec<Group>> = BTreeMap::new();
    let mut core_clients: BTreeMap<Loc, Vec<String>> = BTreeMap::new();
    for (loc, files) in &groups {
        let services = model::services(files, &ext, pool)?;
        let refs = features::refs(files, &services);
        let deps = features::deps(loc, &refs, &index)?;
        if let Some(d) = loc
            .is_core()
            .then(|| deps.iter().find(|d| !d.is_core()))
            .flatten()
        {
            return Err(format!("{loc}: core refers to the area crate group {d}"));
        }
        let mut code = types::generate_group(loc, files, &index)?;
        let impls = validate::emit(files, loc, &index, &ext, &validated)?;
        code += &impls;
        let ctx = client::Ctx {
            loc,
            index: &index,
            validated: &validated,
        };
        let mut clients = Vec::new();
        for service in &services {
            let module = names::client_module(service.desc.name());
            let name = names::client_name(service.desc.name());
            out.insert(
                client_file(loc, &module),
                format!("{HEADER}{}", client::emit(service, &ctx)?),
            );
            code += &client::doc(&service.desc.parent_file(), service.desc.path());
            code += &format!("pub mod {module};\npub use {module}::{name};\n");
            clients.push(name);
        }
        // `yc_sdk_iam::v1` also exposes what core generates from the same directory.
        let twin = Loc {
            krate: String::new(),
            module: [vec![loc.krate.clone()], loc.module.clone()].concat(),
        };
        let reexport = !loc.is_core() && groups.contains_key(&twin);
        if reexport {
            // Groups are visited in `Loc` order, so the core twin is already done.
            clients.extend(core_clients[&twin].iter().cloned());
            code += &format!("pub use {}::*;\n", twin.rust_path(""));
        }
        let deps = GroupDeps {
            loc: loc.clone(),
            deps,
            uses_core: !services.is_empty() || !impls.is_empty() || reexport,
            uses_prost_types: features::uses_prost_types(&refs),
        };
        if loc.is_core() {
            core_clients.insert(loc.clone(), clients.clone());
        }
        crates.entry(loc.krate.clone()).or_default().push(Group {
            deps,
            code,
            clients,
        });
    }
    for (krate, groups) in &crates {
        emit_crate(krate, groups, inputs, &mut out)?;
    }
    Ok(out)
}

/// Files of the pool by group, files of a group sorted by name.
pub fn groups(pool: &DescriptorPool) -> Result<BTreeMap<Loc, Vec<FileDescriptor>>, String> {
    let mut groups: BTreeMap<Loc, Vec<FileDescriptor>> = BTreeMap::new();
    for file in pool.files() {
        let has_definitions =
            file.messages().len() + file.enums().len() + file.services().len() > 0;
        if let Some(loc) = layout::place(file.name(), has_definitions)? {
            groups.entry(loc).or_default().push(file);
        }
    }
    for files in groups.values_mut() {
        files.sort_by(|a, b| a.name().cmp(b.name()));
    }
    Ok(groups)
}

struct Group {
    deps: GroupDeps,
    code: String,
    clients: Vec<String>,
}

fn src_dir(krate: &str) -> String {
    if krate.is_empty() {
        "crates/yc-sdk/src/generated".to_string()
    } else {
        format!("crates/yc-sdk-{krate}/src")
    }
}

fn module_file(krate: &str, module: &[String]) -> String {
    match (krate.is_empty(), module.is_empty()) {
        (true, true) => format!("{}/mod.rs", src_dir(krate)),
        (false, true) => format!("{}/lib.rs", src_dir(krate)),
        _ => format!("{}/{}/mod.rs", src_dir(krate), module.join("/")),
    }
}

fn client_file(loc: &Loc, client_module: &str) -> String {
    let mut parts = vec![src_dir(&loc.krate)];
    parts.extend(loc.module.iter().cloned());
    parts.push(format!("{client_module}.rs"));
    parts.join("/")
}

fn emit_crate(
    krate: &str,
    groups: &[Group],
    inputs: &Inputs,
    out: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let own: BTreeSet<Vec<String>> = groups.iter().map(|g| g.deps.loc.module.clone()).collect();
    let all: BTreeSet<Vec<String>> = own
        .iter()
        .flat_map(|m| (0..=m.len()).map(|i| m[..i].to_vec()))
        .collect();
    for module in &all {
        let mut code = match (krate.is_empty(), module.is_empty()) {
            (true, true) => scaffold::core_header(),
            (false, true) => scaffold::lib_header(),
            _ => HEADER.to_string(),
        };
        if let Some(group) = groups.iter().find(|g| &g.deps.loc.module == module) {
            code += &group.code;
        }
        for child in all
            .iter()
            .filter(|c| c.len() == module.len() + 1 && c.starts_with(module))
        {
            if !krate.is_empty() {
                code += &format!("#[cfg({})]\n", features::module_cfg(&own, child));
            }
            code += &format!(
                "pub mod {};\n",
                module_segment(child.last().expect("child is not the root"))
            );
        }
        out.insert(module_file(krate, module), code);
    }
    if krate.is_empty() {
        return Ok(());
    }
    let deps: Vec<GroupDeps> = groups
        .iter()
        .map(|g| GroupDeps {
            loc: g.deps.loc.clone(),
            deps: g.deps.deps.clone(),
            uses_core: g.deps.uses_core,
            uses_prost_types: g.deps.uses_prost_types,
        })
        .collect();
    let manifest = features::manifest(krate, &deps)?;
    let dir = format!("crates/yc-sdk-{krate}");
    out.insert(
        format!("{dir}/Cargo.toml"),
        scaffold::cargo_toml(krate, &manifest, inputs.version),
    );
    let modules: Vec<ModuleInfo> = groups
        .iter()
        .map(|g| ModuleInfo {
            path: g
                .deps
                .loc
                .rust_path("")
                .trim_start_matches("::")
                .to_string(),
            feature: g.deps.loc.feature(),
            clients: g.clients.clone(),
        })
        .collect();
    out.insert(
        format!("{dir}/README.md"),
        scaffold::readme(krate, &modules),
    );
    out.insert(format!("{dir}/LICENSE"), inputs.license.to_string());
    out.insert(format!("{dir}/NOTICE"), inputs.notice.to_string());
    Ok(())
}

/// Replaces the generator-owned directories with `output`.
pub fn write(root: &Path, output: &BTreeMap<String, String>) -> Result<(), String> {
    let err = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let crates = root.join("crates");
    for entry in fs::read_dir(&crates).map_err(|e| err(&crates, e))? {
        let path = entry.map_err(|e| err(&crates, e))?.path();
        let generated_crate = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("yc-sdk-"));
        if generated_crate && path.is_dir() {
            fs::remove_dir_all(&path).map_err(|e| err(&path, e))?;
        }
    }
    let core = crates.join("yc-sdk/src/generated");
    if core.exists() {
        fs::remove_dir_all(&core).map_err(|e| err(&core, e))?;
    }
    for (rel, content) in output {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("file has a parent")).map_err(|e| err(&path, e))?;
        fs::write(&path, content).map_err(|e| err(&path, e))?;
    }
    Ok(())
}

/// Formats the generated `.rs` files with rustfmt (edition 2024, like `cargo fmt`).
pub fn rustfmt(root: &Path, output: &BTreeMap<String, String>) -> Result<(), String> {
    let files: Vec<&String> = output.keys().filter(|p| p.ends_with(".rs")).collect();
    for chunk in files.chunks(200) {
        let status = Command::new("rustfmt")
            .args(["--edition", "2024"])
            .args(chunk)
            .current_dir(root)
            .status()
            .map_err(|e| format!("rustfmt: {e}"))?;
        if !status.success() {
            return Err(format!("rustfmt failed: {status}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output() -> BTreeMap<String, String> {
        let inputs = Inputs {
            version: "1.2.3",
            license: "LICENSE text",
            notice: "NOTICE text",
        };
        generate(&testing::pool(), &inputs).unwrap()
    }

    #[test]
    fn fixture_groups() {
        let groups = testing::groups(&testing::pool());
        let keys: Vec<String> = groups.keys().map(Loc::to_string).collect();
        assert_eq!(
            keys,
            [
                "yc-sdk::google::type",
                "yc-sdk::iam::v1",
                "yc-sdk::operation",
                "yc-sdk-demo",
                "yc-sdk-demo::container::v2",
                "yc-sdk-demo::split::a",
                "yc-sdk-demo::split::b",
                "yc-sdk-demo::stt::v3",
                "yc-sdk-demo::v1",
                "yc-sdk-demo::v1::sub",
                "yc-sdk-iam",
                "yc-sdk-iam::v1",
                "yc-sdk-other::v1",
            ]
        );
        let files = |loc: Loc| {
            groups[&loc]
                .iter()
                .map(|f| f.name().to_string())
                .collect::<Vec<_>>()
        };
        // `package_options.proto` defines nothing and is skipped.
        assert_eq!(
            files(Loc::new("", &["operation"])),
            [
                "yandex/cloud/operation/operation.proto",
                "yandex/cloud/operation/operation_service.proto"
            ]
        );
        // `iam/v1` is split between core and `yc-sdk-iam`.
        assert_eq!(
            files(Loc::new("", &["iam", "v1"])),
            ["yandex/cloud/iam/v1/iam_token_service.proto"]
        );
        assert_eq!(
            files(Loc::new("iam", &["v1"])),
            ["yandex/cloud/iam/v1/user.proto"]
        );
    }

    #[test]
    fn files() {
        let out = output();
        let demo = [
            "Cargo.toml",
            "LICENSE",
            "NOTICE",
            "README.md",
            "src/container/mod.rs",
            "src/container/v2/mod.rs",
            "src/lib.rs",
            "src/split/a/mod.rs",
            "src/split/b/mod.rs",
            "src/split/mod.rs",
            "src/stt/mod.rs",
            "src/stt/v3/mod.rs",
            "src/stt/v3/recognizer_client.rs",
            "src/v1/mod.rs",
            "src/v1/paging_cases_client.rs",
            "src/v1/sub/mod.rs",
            "src/v1/sub/thing_client.rs",
            "src/v1/widget_client.rs",
        ]
        .map(|f| format!("crates/yc-sdk-demo/{f}"));
        let iam = [
            "Cargo.toml",
            "LICENSE",
            "NOTICE",
            "README.md",
            "src/lib.rs",
            "src/v1/mod.rs",
        ]
        .map(|f| format!("crates/yc-sdk-iam/{f}"));
        let other = [
            "Cargo.toml",
            "LICENSE",
            "NOTICE",
            "README.md",
            "src/lib.rs",
            "src/v1/gadget_client.rs",
            "src/v1/mod.rs",
        ]
        .map(|f| format!("crates/yc-sdk-other/{f}"));
        let core = [
            "google/mod.rs",
            "google/type/mod.rs",
            "iam/mod.rs",
            "iam/v1/iam_token_client.rs",
            "iam/v1/mod.rs",
            "mod.rs",
            "operation/mod.rs",
            "operation/operation_client.rs",
        ]
        .map(|f| format!("crates/yc-sdk/src/generated/{f}"));
        let expected: Vec<String> = [&demo[..], &iam, &other, &core].concat();
        assert_eq!(out.keys().cloned().collect::<Vec<_>>(), expected);
        for (path, code) in out.iter().filter(|(p, _)| p.ends_with(".rs")) {
            assert!(code.starts_with(HEADER), "{path}");
        }
        assert_eq!(out["crates/yc-sdk-demo/LICENSE"], "LICENSE text");
        assert_eq!(out["crates/yc-sdk-demo/NOTICE"], "NOTICE text");
    }

    #[test]
    fn module_files() {
        let out = output();
        let lib = &out["crates/yc-sdk-demo/src/lib.rs"];
        assert!(lib.starts_with(&scaffold::lib_header()), "{lib}");
        assert!(lib.contains(
            "#![doc = include_str!(\"../README.md\")]\n#![allow(clippy::doc_lazy_continuation,"
        ));
        assert!(
            lib.contains("pub struct Tag {"),
            "the root group lives in lib.rs"
        );
        assert!(
            lib.contains("#[cfg(feature = \"container-v2\")]\npub mod container;\n"),
            "{lib}"
        );
        assert!(
            lib.contains(
                "#[cfg(any(feature = \"split-a\", feature = \"split-b\"))]\npub mod split;\n"
            ),
            "{lib}"
        );
        assert!(
            lib.contains("#[cfg(feature = \"v1\")]\npub mod v1;\n"),
            "{lib}"
        );
        let v1 = &out["crates/yc-sdk-demo/src/v1/mod.rs"];
        assert!(v1.contains("/// Manages widgets.\npub mod widget_client;\npub use widget_client::WidgetClient;\n"), "{v1}");
        assert!(
            v1.contains("#[cfg(feature = \"v1-sub\")]\npub mod sub;\n"),
            "{v1}"
        );
        assert!(
            v1.contains("impl ::yc_sdk::__private::Validate for Widget {"),
            "{v1}"
        );
        let iam_v1 = &out["crates/yc-sdk-iam/src/v1/mod.rs"];
        assert!(
            iam_v1.contains("pub struct User {")
                && iam_v1.contains("pub use ::yc_sdk::iam::v1::*;\n"),
            "{iam_v1}"
        );
        let core = &out["crates/yc-sdk/src/generated/mod.rs"];
        assert!(core.starts_with(&scaffold::core_header()), "{core}");
        assert!(
            core.ends_with("pub mod google;\npub mod iam;\npub mod operation;\n"),
            "{core}"
        );
        assert!(out["crates/yc-sdk/src/generated/google/mod.rs"].ends_with("pub mod r#type;\n"));
        assert!(
            out["crates/yc-sdk/src/generated/operation/mod.rs"]
                .contains("pub use operation_client::OperationClient;")
        );
        assert!(
            out["crates/yc-sdk/src/generated/iam/v1/mod.rs"]
                .contains("pub use iam_token_client::IamTokenClient;")
        );
    }

    #[test]
    fn readme_lists_clients_reexported_from_core() {
        let out = output();
        let readme = &out["crates/yc-sdk-iam/README.md"];
        assert!(
            readme.contains("| `yc_sdk_iam::v1` | `v1` | `IamTokenClient` |\n"),
            "{readme}"
        );
    }

    #[test]
    fn manifests() {
        let out = output();
        let demo = &out["crates/yc-sdk-demo/Cargo.toml"];
        for expected in [
            "default = [\"container-v2\", \"split-a\", \"split-b\", \"stt-v3\", \"v1\", \"v1-sub\"]\n",
            "\"split-b\" = [\"split-a\"]\n",
            "\"v1\" = []\n",
            "\"v1-sub\" = [\"v1\"]\n",
            "prost-types.workspace = true\n",
            "yc-sdk = { path = \"../yc-sdk\", version = \"=1.2.3\" }\n",
            // The crate root refers to `yc_sdk_iam::v1`: a non-optional dependency with the feature.
            "yc-sdk-iam = { path = \"../yc-sdk-iam\", version = \"=1.2.3\", default-features = false, features = [\"v1\"] }\n",
        ] {
            assert!(demo.contains(expected), "missing:\n{expected}\nin:\n{demo}");
        }
        let other = &out["crates/yc-sdk-other/Cargo.toml"];
        assert!(
            other.contains(
                "\"v1\" = [\"dep:yc-sdk-demo\", \"dep:yc-sdk-iam\", \"yc-sdk-demo/v1\"]\n"
            ),
            "{other}"
        );
        assert!(other.contains("yc-sdk-demo = { path = \"../yc-sdk-demo\", version = \"=1.2.3\", default-features = false, optional = true }\n"), "{other}");
        // The builder of `GadgetService.Reschedule` names `::prost_types::Timestamp` from the
        // `demo` request, though no proto of `other` does.
        assert!(
            other.contains("yc-sdk = {") && other.contains("prost-types.workspace = true\n"),
            "{other}"
        );
        let iam = &out["crates/yc-sdk-iam/Cargo.toml"];
        assert!(iam.contains("yc-sdk = {"), "{iam}");
        let readme = &out["crates/yc-sdk-demo/README.md"];
        assert!(readme.contains("cargo add yc-sdk yc-sdk-demo"), "{readme}");
        assert!(
            readme.contains("| `yc_sdk_demo::v1` | `v1` | `PagingCasesClient`, `WidgetClient` |\n"),
            "{readme}"
        );
        assert!(readme.contains("| `yc_sdk_demo` | — |  |\n"), "{readme}");
    }

    #[test]
    fn unplaced_reference_is_an_error() {
        // A message in a skipped directory used as a field type.
        let pool = testing::pool_with(&[
            ("yandex/cloud/api/extra.proto", "syntax = \"proto3\";\npackage yandex.cloud.api;\nmessage Extra {}\n"),
            (
                "yandex/cloud/bad/v1/bad.proto",
                "syntax = \"proto3\";\npackage yandex.cloud.bad.v1;\nimport \"yandex/cloud/api/extra.proto\";\nmessage M { yandex.cloud.api.Extra e = 1; }\n",
            ),
        ])
        .unwrap();
        let inputs = Inputs {
            version: "1.2.3",
            license: "",
            notice: "",
        };
        let err = generate(&pool, &inputs).unwrap_err();
        assert!(
            err.contains("yandex.cloud.api.Extra") && err.contains("no place"),
            "{err}"
        );
    }

    #[test]
    fn core_referring_to_an_area_crate_is_an_error() {
        let pool = testing::pool_with(&[(
            "yandex/cloud/operation/bad.proto",
            "syntax = \"proto3\";\npackage yandex.cloud.operation;\nimport \"yandex/cloud/demo/v1/widget.proto\";\nmessage M { yandex.cloud.demo.v1.Widget w = 1; }\n",
        )])
        .unwrap();
        let inputs = Inputs {
            version: "1.2.3",
            license: "",
            notice: "",
        };
        let err = generate(&pool, &inputs).unwrap_err();
        assert!(
            err.contains("yc-sdk::operation") && err.contains("yc-sdk-demo::v1"),
            "{err}"
        );
    }

    #[test]
    fn write_replaces_generated_directories() {
        let root =
            std::env::temp_dir().join(format!("yc-sdk-codegen-write-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, content) in [
            ("crates/yc-sdk/src/lib.rs", "hand-written"),
            ("crates/yc-sdk/src/generated/stale.rs", ""),
            ("crates/yc-sdk-stale/Cargo.toml", ""),
        ] {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), content).unwrap();
        }
        let output = BTreeMap::from([(
            "crates/yc-sdk-new/src/lib.rs".to_string(),
            "new".to_string(),
        )]);
        write(&root, &output).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("crates/yc-sdk/src/lib.rs")).unwrap(),
            "hand-written"
        );
        assert!(!root.join("crates/yc-sdk/src/generated").exists());
        assert!(!root.join("crates/yc-sdk-stale").exists());
        assert_eq!(
            fs::read_to_string(root.join("crates/yc-sdk-new/src/lib.rs")).unwrap(),
            "new"
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
