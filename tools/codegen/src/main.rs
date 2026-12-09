use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => match yc_sdk_codegen::run(&root, env!("CARGO_PKG_VERSION")) {
            Ok(files) => {
                eprintln!("yc-sdk-codegen: wrote {files} files");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("yc-sdk-codegen: {e}");
                ExitCode::FAILURE
            }
        },
        ["harvest"] => match yc_sdk_codegen::harvest::harvest(&root) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(e) => {
                eprintln!("yc-sdk-codegen: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: yc-sdk-codegen [harvest]");
            ExitCode::from(2)
        }
    }
}
