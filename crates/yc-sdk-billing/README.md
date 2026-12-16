# yc-sdk-billing

Yandex Cloud SDK for Rust: messages and clients of the `billing` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-billing
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_billing::usage_records::v1` | `usage_records-v1` | `ConsumptionCoreClient`, `MetadataClient`, `PeriodicReportClient`, `SingleReportClient` |
| `yc_sdk_billing::v1` | `v1` | `BillingAccountClient`, `BudgetClient`, `CustomerClient`, `ProductPublicClient`, `ServiceClient`, `SkuClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
