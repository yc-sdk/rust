//! Reading the protos: the file list and the descriptor pool.

use std::path::{Path, PathBuf};

use prost_reflect::DescriptorPool;

/// All `.proto` files under `root/yandex`, as paths relative to `root` with `/`, sorted.
pub fn proto_files(root: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    walk(root, &root.join("yandex"), &mut files)?;
    files.sort();
    Ok(files)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            walk(root, &path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "proto") {
            let rel = path.strip_prefix(root).expect("walk stays under root");
            let rel = rel
                .to_str()
                .ok_or_else(|| format!("{}: not UTF-8", path.display()))?;
            out.push(rel.replace('\\', "/"));
        }
    }
    Ok(())
}

/// Compiles `files` with source info and all imports (well-known types are built into protox).
pub fn compile(includes: &[PathBuf], files: &[String]) -> Result<DescriptorPool, String> {
    let mut compiler = protox::Compiler::new(includes).map_err(|e| e.to_string())?;
    compiler.include_source_info(true).include_imports(true);
    compiler.open_files(files).map_err(|e| e.to_string())?;
    Ok(compiler.descriptor_pool())
}
