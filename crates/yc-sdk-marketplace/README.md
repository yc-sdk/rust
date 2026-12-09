# yc-sdk-marketplace

Yandex Cloud SDK for Rust: messages and clients of the `marketplace` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-marketplace
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_marketplace::licensemanager::saas::v1` | `licensemanager-saas-v1` | `InstanceClient`, `LockClient` |
| `yc_sdk_marketplace::licensemanager::v1` | `licensemanager-v1` | `InstanceClient`, `LockClient` |
| `yc_sdk_marketplace::metering::v1` | `metering-v1` | `ImageProductUsageClient`, `ProductUsageClient` |
| `yc_sdk_marketplace::pim::v1::saas` | `pim-v1-saas` | `ProductInstanceClient` |
| `yc_sdk_marketplace::stacklandlicenseapi::v1` | `stacklandlicenseapi-v1` | `LicenseServerClient` |
| `yc_sdk_marketplace::v1::metering` | `v1-metering` | `ImageProductUsageClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
