# yc-sdk

Core of the Yandex Cloud SDK for Rust: `Sdk`, credentials, gRPC transport with retries, errors,
long-running operations, pagination and endpoint resolution. It is shared by the generated
`yc-sdk-*` service crates, which hold the typed clients. The core also contains the generated
common types: `yandex.cloud.operation`, `yandex.cloud.endpoint`, `google.rpc` and others.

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

See the [repository](https://github.com/yc-sdk/rust) for details.

## Credentials

Pass any of these to `Sdk::builder().credentials(...)`; the default is `default_credentials()`.

- `iam_token(token)`: a ready IAM token, used as is.
- `service_account_key(json)` and `service_account_key_file(path)`: an authorized key of a service
  account; the SDK exchanges it for an IAM token and caches the token.
- `metadata_service()` and `metadata_service_at(url)`: the instance metadata service.
- `default_credentials()`: the chain `YC_IAM_TOKEN`, `YC_SERVICE_ACCOUNT_KEY_FILE`, metadata service; the first source that
  works is pinned for the life of the `Sdk`.

To get tokens from elsewhere, implement the `CredentialsProvider` trait; the SDK does not cache
tokens of a custom provider.

## One `Sdk` per tokio runtime

Create one `Sdk` per tokio runtime and clone it: a clone is cheap (`Arc` inside). The `Sdk` owns the state that
clients share: the cache of gRPC channels (one per address), the cache of endpoint discovery and
the cached IAM token. Several `Sdk` values mean several connections, repeated discovery requests
and repeated token exchanges. The SDK has no timers or background refresh; its only background work of its own is the endpoint discovery request, which runs to completion even if the call that started it is cancelled. Each gRPC channel has
a tonic connection task that lives on the runtime where the channel was first used, as long as the
`Sdk` lives, and a cached channel does not survive that runtime. Dropping the last copy releases
everything, once any discovery in flight finishes (at most 30 s).

## Endpoints

Each service is resolved to an address: first by `endpoint_override(prefix, "host:port")`
(the longest matching proto prefix wins), then through the static map, then through the
`yandex.cloud.endpoint.ApiEndpointService` at `discovery_url` (default `api.cloud.yandex.net:443`).
Discovery results are cached for the lifetime of the `Sdk`. Use the overrides for tests, proxies
and private installations.

## Features

- `opentelemetry` (off by default): injects the OpenTelemetry context of the call span into the
  request metadata with the application's global propagator. The versions of `opentelemetry` and
  `tracing-opentelemetry` must match the ones the application uses; updating them in the SDK is a
  breaking change and bumps the minor version.

## License

MIT AND Apache-2.0: MIT, see LICENSE; the google::* modules are generated from googleapis and are also under Apache-2.0, see LICENSE-APACHE. Includes material from [cloudapi](https://github.com/yandex-cloud/cloudapi), see NOTICE.
