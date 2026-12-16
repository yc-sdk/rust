# yc-sdk-cloudrouter

Yandex Cloud SDK for Rust: messages and clients of the `cloudrouter` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-cloudrouter
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_cloudrouter::v1` | `v1` | `RoutingInstanceClient`, `ZonalShiftClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
