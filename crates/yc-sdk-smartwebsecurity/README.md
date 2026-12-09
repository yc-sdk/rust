# yc-sdk-smartwebsecurity

Yandex Cloud SDK for Rust: messages and clients of the `smartwebsecurity` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-smartwebsecurity
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_smartwebsecurity::v1` | `v1` | `SecurityProfileClient` |
| `yc_sdk_smartwebsecurity::v1::advanced_rate_limiter` | `v1-advanced_rate_limiter` | `AdvancedRateLimiterProfileClient` |
| `yc_sdk_smartwebsecurity::v1::custom_page` | `v1-custom_page` | `CustomPageClient` |
| `yc_sdk_smartwebsecurity::v1::load_balancer` | `v1-load_balancer` | `DomainClient`, `LoadBalancerClient` |
| `yc_sdk_smartwebsecurity::v1::match_list` | `v1-match_list` | `MatchListClient` |
| `yc_sdk_smartwebsecurity::v1::waf` | `v1-waf` | `RuleSetDescriptorClient`, `WafProfileClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
