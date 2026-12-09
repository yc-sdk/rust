//! Generator of the `yc-sdk-*` crates from the cloudapi protos (spec: subproject 2).

pub mod client;
pub mod features;
pub mod input;
pub mod layout;
pub mod model;
pub mod names;
pub mod scaffold;
#[cfg(test)]
mod testing;
pub mod types;
pub mod validate;

use std::collections::BTreeMap;

use prost_reflect::{DescriptorPool, FileDescriptor};

use crate::layout::Loc;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
