//! The quickstart in both READMEs is examples/src/bin/quickstart.rs verbatim.

const QUICKSTART: &str = include_str!("../../../examples/src/bin/quickstart.rs");

#[test]
fn readmes_contain_quickstart() {
    for (path, text) in [
        ("README.md", include_str!("../../../README.md")),
        ("crates/yc-sdk/README.md", include_str!("../README.md")),
    ] {
        assert!(
            text.contains(QUICKSTART),
            "{path} must contain examples/src/bin/quickstart.rs verbatim"
        );
    }
}
