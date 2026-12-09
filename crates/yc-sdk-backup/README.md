# yc-sdk-backup

Yandex Cloud SDK for Rust: messages and clients of the `backup` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-backup
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_backup::v1` | `v1` | `BackupClient`, `PolicyClient`, `ProviderClient`, `ResourceClient`, `SetupClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
