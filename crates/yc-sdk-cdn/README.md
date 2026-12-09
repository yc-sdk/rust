# yc-sdk-cdn

Yandex Cloud SDK for Rust: messages and clients of the `cdn` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-cdn
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_cdn::v1` | `v1` | `CacheClient`, `OriginGroupClient`, `OriginClient`, `ProviderClient`, `RawLogsClient`, `ResourceClient`, `ResourceRulesClient`, `ShieldingClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
