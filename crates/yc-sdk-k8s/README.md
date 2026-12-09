# yc-sdk-k8s

Yandex Cloud SDK for Rust: messages and clients of the `k8s` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-k8s
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_k8s::marketplace::v1` | `marketplace-v1` | `HelmReleaseClient` |
| `yc_sdk_k8s::v1` | `v1` | `ClusterClient`, `NodeGroupClient`, `ResourcePresetClient`, `VersionClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
