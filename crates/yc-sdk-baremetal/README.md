# yc-sdk-baremetal

Yandex Cloud SDK for Rust: messages and clients of the `baremetal` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-baremetal
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_baremetal::v1alpha` | `v1alpha` | `ConfigurationClient`, `HardwarePoolClient`, `ImageClient`, `MountedImageClient`, `PrivateCloudConnectionClient`, `PrivateSubnetClient`, `PublicPrefixPoolClient`, `PublicSubnetClient`, `RentalPeriodClient`, `ServerClient`, `StandardImageClient`, `StorageClient`, `VrfClient`, `ZoneClient` |
| `yc_sdk_baremetal::v2` | `v2` | `BootImageClient`, `ConfigurationClient`, `HardwarePoolClient`, `ImageClient`, `PrivateCloudConnectionClient`, `PrivateSubnetClient`, `PublicPrefixPoolClient`, `PublicSubnetClient`, `RentalPeriodClient`, `ServerClient`, `VrfClient`, `ZoneClient` |
| `yc_sdk_baremetal::v2::extend` | `v2-extend` | `StacklandClusterClient`, `VirtualizationClusterClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
