# yc-sdk-compute

Yandex Cloud SDK for Rust: messages and clients of the `compute` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-compute
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_compute::v1` | `v1` | `DiskPlacementGroupClient`, `DiskClient`, `DiskTypeClient`, `FilesystemClient`, `GpuClusterClient`, `HostGroupClient`, `HostTypeClient`, `ImageClient`, `InstanceClient`, `MaintenanceClient`, `PlacementGroupClient`, `ReservedInstancePoolClient`, `SnapshotScheduleClient`, `SnapshotClient`, `ZoneClient` |
| `yc_sdk_compute::v1::instancegroup` | `v1-instancegroup` | `InstanceGroupClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
