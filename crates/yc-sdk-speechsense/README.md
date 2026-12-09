# yc-sdk-speechsense

Yandex Cloud SDK for Rust: messages and clients of the `speechsense` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-speechsense
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_speechsense::v1` | `v1` | `AssistantsClient`, `ClassifiersClient`, `ProjectClient`, `TalkClient` |
| `yc_sdk_speechsense::v1::analysis` | `v1-analysis` |  |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
