# yc-sdk-iot

Yandex Cloud SDK for Rust: messages and clients of the `iot` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-iot
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_iot::broker::v1` | `broker-v1` | `BrokerDataClient`, `BrokerClient` |
| `yc_sdk_iot::devices::v1` | `devices-v1` | `DeviceDataClient`, `DeviceClient`, `RegistryDataClient`, `RegistryClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
