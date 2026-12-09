# yc-sdk-loadtesting

Yandex Cloud SDK for Rust: messages and clients of the `loadtesting` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-loadtesting
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_loadtesting::agent::v1` | `agent-v1` | `AgentRegistrationClient`, `AgentClient`, `JobClient`, `MonitoringClient`, `TestClient`, `TrailClient` |
| `yc_sdk_loadtesting::api::v1` | `api-v1` | `AgentClient`, `ConfigClient`, `RegressionDashboardClient`, `ReportClient`, `TestClient` |
| `yc_sdk_loadtesting::api::v1::agent` | `api-v1-agent` |  |
| `yc_sdk_loadtesting::api::v1::common` | `api-v1-common` |  |
| `yc_sdk_loadtesting::api::v1::config` | `api-v1-config` |  |
| `yc_sdk_loadtesting::api::v1::regression` | `api-v1-regression` |  |
| `yc_sdk_loadtesting::api::v1::report` | `api-v1-report` |  |
| `yc_sdk_loadtesting::api::v1::report::table` | `api-v1-report-table` |  |
| `yc_sdk_loadtesting::api::v1::test` | `api-v1-test` |  |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
