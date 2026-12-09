# yc-sdk-dataproc

Yandex Cloud SDK for Rust: messages and clients of the `dataproc` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-dataproc
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_dataproc::manager::v1` | `manager-v1` | `JobClient`, `DataprocManagerClient` |
| `yc_sdk_dataproc::v1` | `v1` | `ClusterClient`, `JobClient`, `ResourcePresetClient`, `SubclusterClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
