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

## License

MIT, see [LICENSE](LICENSE). Generated code includes material from cloudapi, see [NOTICE](NOTICE).
