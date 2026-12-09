use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match yc_sdk_codegen::run(&root, env!("CARGO_PKG_VERSION")) {
        Ok(files) => {
            eprintln!("yc-sdk-codegen: wrote {files} files");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("yc-sdk-codegen: {e}");
            ExitCode::FAILURE
        }
    }
}
