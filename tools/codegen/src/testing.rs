//! Test helpers: the fixture protos in `tools/codegen/fixtures`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use prost_reflect::{DescriptorPool, FileDescriptor};

use crate::input;
use crate::layout::Loc;

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// All fixture protos.
pub fn pool() -> DescriptorPool {
    pool_with(&[]).unwrap()
}

/// All fixture protos plus `extra` files (path, content), written to a fresh temporary directory.
pub fn pool_with(extra: &[(&str, &str)]) -> Result<DescriptorPool, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "yc-sdk-codegen-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut files = input::proto_files(&fixtures()).unwrap();
    for (name, content) in extra {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        files.push(name.to_string());
    }
    let result = input::compile(&[dir.clone(), fixtures()], &files);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

pub fn groups(pool: &DescriptorPool) -> BTreeMap<Loc, Vec<FileDescriptor>> {
    crate::groups(pool).unwrap()
}
