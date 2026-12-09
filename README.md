# yc-sdk/rust

Evergreen Yandex Cloud SDK for Rust: one crate per service area, generated from
[yandex-cloud/cloudapi](https://github.com/yandex-cloud/cloudapi). Work in progress, not published yet.

## Development

Requires stable Rust; the minimum supported Rust version (MSRV) is 1.98.

```sh
git clone --recurse-submodules https://github.com/yc-sdk/rust.git
cd rust
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The `crates/yc-sdk-*` crates and `crates/yc-sdk/src/generated/` are generated from `cloudapi/` by
`tools/codegen`. After changing the generator or moving the submodule, regenerate and commit the
result:

```sh
cargo run -p yc-sdk-codegen
cargo check   # any cargo command: brings Cargo.lock in line with the regenerated manifests
```

Commit `Cargo.lock` with the output; CI runs with `--locked`. The generator deletes and rewrites
`crates/yc-sdk-*/` and `crates/yc-sdk/src/generated/`: the `yc-sdk-` prefix is reserved for generated
crates.

## License

MIT, see [LICENSE](LICENSE). Generated code includes material from cloudapi, see [NOTICE](NOTICE); the google::* modules of yc-sdk are also under Apache-2.0, see [LICENSE-APACHE](LICENSE-APACHE).
