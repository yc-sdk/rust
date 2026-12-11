# yc-sdk/rust

Evergreen Yandex Cloud SDK for Rust: one crate per service area, generated from
[yandex-cloud/cloudapi](https://github.com/yandex-cloud/cloudapi).

## Quickstart

```sh
cargo add yc-sdk yc-sdk-vpc futures-util
cargo add tokio --features macros,rt-multi-thread
```

```rust
use futures_util::StreamExt;
use yc_sdk::Sdk;
use yc_sdk_vpc::v1::NetworkClient;

#[tokio::main]
async fn main() -> yc_sdk::Result<()> {
    let folder_id = std::env::var("YC_FOLDER_ID").expect("set YC_FOLDER_ID");
    // Credentials: YC_IAM_TOKEN, YC_SERVICE_ACCOUNT_KEY_FILE or the metadata service.
    let sdk = Sdk::builder().build()?;
    let networks = NetworkClient::new(&sdk)?;
    let mut list = networks.list().folder_id(folder_id).items();
    while let Some(network) = list.next().await {
        let network = network?;
        println!("{} {}", network.id, network.name);
    }
    Ok(())
}
```

Run it with a folder ID and credentials, for example
`YC_FOLDER_ID=<folder-id> YC_IAM_TOKEN=$(yc iam create-token) cargo run`. Each service area is its
own crate (`yc-sdk-compute`, `yc-sdk-iam`, ...) with a client per API service.

## Versioning

All crates share one version and stay on 0.x: the SDK is generated from someone else's API, so it
makes no API stability promise. A release with a breaking change, usually from a change in the
cloudapi protos, bumps the minor version (`0.x` → `0.(x+1)`); any other release bumps the patch.
Depend on `"0.x"` and `cargo update` takes only compatible releases.

Additions to the protos are compatible: a new field in a message or a new enum value ships in a
patch release. Build messages with `..Default::default()` and keep a `_` arm when you match on an
enum, and `cargo update` will not break your build.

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

`examples/` is a standalone cargo project (its own `[workspace]`) that builds against the packages
exactly as crates.io will serve them. To check it the way a consumer sees it, then run a scenario
against the packaged crates (`YC_FOLDER_ID` and credentials as in Quickstart):

```sh
d=$(mktemp -d)
sh .github/scripts/consumer.sh "$d"
cargo run --manifest-path examples/Cargo.toml --config "$d/patch.toml" --bin quickstart
```

## Releasing

See [RELEASING.md](RELEASING.md).

## License

MIT, see [LICENSE](LICENSE). Generated code includes material from cloudapi, see [NOTICE](NOTICE); the google::* modules of yc-sdk are also under Apache-2.0, see [LICENSE-APACHE](LICENSE-APACHE).
